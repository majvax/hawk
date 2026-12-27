//! Alerts on a phone with the app closed. The app keeps a small connection
//! here, with a token that's good for nothing but hearing them: no session,
//! no machines. What comes while the phone is away waits for it.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::http::{HeaderMap, header};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;
use tokio::time::{Instant, MissedTickBehavior};
use tracing::{debug, error, warn};

use crate::AppState;
use crate::audit::{Details, Event, Kind};
use crate::auth;
use crate::error::ApiError;

/// Often enough for a proxy that drops what's quiet for a minute.
const PING_EVERY: Duration = Duration::from_secs(50);
/// Two pings and a slow answer.
const GONE_AFTER: Duration = Duration::from_secs(130);
const LONGEST_ANSWER: usize = 256;
/// What waits for one phone, and for how long.
const MOST_WAITING: i64 = 20;
const WAITS: i64 = 7 * 86_400;

/// One alert, as the phone gets it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Told {
    /// Empty for a test.
    pub machine: String,
    pub title: String,
    pub text: String,
    /// Unix seconds.
    pub at: i64,
}

/// The phones that are connected, by their way's id. A phone that connects
/// again takes the place of its connection from before.
#[derive(Default)]
pub struct Phones(Mutex<HashMap<String, Arc<Notify>>>);

impl Phones {
    fn arrive(&self, way: &str) -> Arc<Notify> {
        let bell = Arc::new(Notify::new());
        let before = self.0.lock().unwrap_or_else(PoisonError::into_inner).insert(way.to_owned(), bell.clone());
        if let Some(before) = before {
            before.notify_one();
        }
        bell
    }

    fn is_current(&self, way: &str, bell: &Arc<Notify>) -> bool {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).get(way).is_some_and(|now| Arc::ptr_eq(now, bell))
    }

    fn leave(&self, way: &str, bell: &Arc<Notify>) {
        let mut phones = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if phones.get(way).is_some_and(|now| Arc::ptr_eq(now, bell)) {
            phones.remove(way);
        }
    }

    /// Something changed for this one: there's news, or it's been removed.
    pub fn ring(&self, way: &str) {
        if let Some(bell) = self.0.lock().unwrap_or_else(PoisonError::into_inner).get(way) {
            bell.notify_one();
        }
    }
}

fn context(way: &str) -> Vec<u8> {
    format!("alert for {way}").into_bytes()
}

/// Leaves it for the phone, and rings.
pub async fn tell(state: &AppState, way: &str, told: &Told) -> Result<(), String> {
    let json = serde_json::to_vec(told).map_err(|error| error.to_string())?;
    let (id, sealed) = (way.to_owned(), state.secret_key.seal(&json, &context(way)));
    state.db.call(move |conn| put(conn, &id, &sealed)).await.map_err(|error| {
        error!(%error, "keeping an alert for a phone failed");
        "this server couldn't keep it".to_owned()
    })?;
    state.alerts.phones.ring(way);
    Ok(())
}

fn put(conn: &Connection, way: &str, sealed: &[u8]) -> rusqlite::Result<()> {
    let now = auth::now();
    conn.execute("INSERT INTO alert_inbox (way_id, sealed, at) VALUES (?1, ?2, ?3)", params![way, sealed, now])?;
    conn.execute(
        "DELETE FROM alert_inbox WHERE way_id = ?1 AND (at < ?2 OR id NOT IN
           (SELECT id FROM alert_inbox WHERE way_id = ?1 ORDER BY id DESC LIMIT ?3))",
        params![way, now - WAITS, MOST_WAITING],
    )?;
    Ok(())
}

/// Its number, and the sealed [`Told`].
type Waiting = (i64, Vec<u8>);

/// What waits, past the last one sent. None if there's no such phone any more.
fn waiting(conn: &Connection, way: &str, after: i64) -> rusqlite::Result<Option<Vec<Waiting>>> {
    let listens = conn
        .query_row(
            "SELECT 1 FROM alert_ways w JOIN users u ON u.id = w.user_id WHERE w.id = ?1 AND u.disabled = 0",
            [way],
            |_| Ok(()),
        )
        .optional()?;
    if listens.is_none() {
        return Ok(None);
    }
    let mut statement =
        conn.prepare("SELECT id, sealed FROM alert_inbox WHERE way_id = ?1 AND id > ?2 AND at > ?3 ORDER BY id")?;
    let rows = statement.query_map(params![way, after, auth::now() - WAITS], |row| Ok((row.get(0)?, row.get(1)?)))?;
    rows.collect::<rusqlite::Result<_>>().map(Some)
}

/// The way whose phone has this token.
async fn way_of(state: &AppState, headers: &HeaderMap) -> Result<String, ApiError> {
    let token = headers.get(header::AUTHORIZATION).and_then(|value| value.to_str().ok()?.strip_prefix("Bearer "));
    let hash = auth::token_hash(token.ok_or(ApiError::Unauthorized)?);
    state
        .db
        .call(move |conn| {
            conn.query_row(
                "SELECT w.id FROM alert_ways w JOIN users u ON u.id = w.user_id
                  WHERE w.token_hash = ?1 AND u.disabled = 0",
                [hash],
                |row| row.get(0),
            )
            .optional()
        })
        .await?
        .ok_or(ApiError::Unauthorized)
}

/// `/v1/alerts`. Not for browsers: they can't send that header here.
pub async fn socket(ws: WebSocketUpgrade, State(state): State<AppState>, headers: HeaderMap) -> Response {
    match way_of(&state, &headers).await {
        Ok(way) => ws.max_message_size(LONGEST_ANSWER).on_upgrade(move |socket| async move {
            let bell = state.alerts.phones.arrive(&way);
            let why = serve(&state, socket, &way, &bell).await;
            debug!(%way, why, "a phone stopped listening for alerts");
            state.alerts.phones.leave(&way, &bell);
        }),
        Err(error) => error.into_response(),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Answer {
    /// It has shown this one.
    Got(i64),
    /// Its user signed out: it isn't to be told any more.
    Leave(bool),
}

async fn remove(state: &AppState, way: &str) -> Result<(), ApiError> {
    let id = way.to_owned();
    let removed = state
        .db
        .call(move |conn| {
            conn.query_row("DELETE FROM alert_ways WHERE id = ?1 RETURNING user_id, name", [id], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })
            .optional()
        })
        .await?;
    if let Some((user_id, name)) = removed {
        state.audit.record(Event::new(Kind::AlertWayRemoved).by(user_id).details(Details::name(name)));
    }
    Ok(())
}

async fn serve(state: &AppState, mut socket: WebSocket, way: &str, bell: &Arc<Notify>) -> &'static str {
    let mut every = tokio::time::interval_at(Instant::now() + PING_EVERY, PING_EVERY);
    every.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut heard = Instant::now();
    let mut sent = 0;
    // For what already waits.
    bell.notify_one();
    loop {
        tokio::select! {
            () = bell.notified() => {
                if !state.alerts.phones.is_current(way, bell) {
                    return "it connected again";
                }
                let (id, after) = (way.to_owned(), sent);
                let news = match state.db.call(move |conn| waiting(conn, &id, after)).await {
                    Ok(Some(news)) => news,
                    Ok(None) => {
                        let frame = CloseFrame { code: 1008, reason: "removed".into() };
                        let _ = socket.send(Message::Close(Some(frame))).await;
                        return "it was removed";
                    }
                    Err(error) => {
                        error!(%error, "reading what waits for a phone failed");
                        return "the database failed";
                    }
                };
                for (id, sealed) in news {
                    sent = id;
                    let told = state.secret_key.open(&sealed, &context(way));
                    let Some(told) = told.and_then(|json| serde_json::from_slice::<Told>(&json).ok()) else {
                        warn!(%way, "an alert that waited can't be read");
                        continue;
                    };
                    let message = serde_json::json!({ "id": id, "alert": told }).to_string();
                    if socket.send(Message::Text(message.into())).await.is_err() {
                        return "sending failed";
                    }
                }
            }
            message = socket.recv() => {
                let Some(Ok(message)) = message else { return "it left" };
                heard = Instant::now();
                let Message::Text(text) = message else { continue };
                let got = match serde_json::from_str(&text) {
                    Ok(Answer::Got(got)) => got,
                    Ok(Answer::Leave(true)) => {
                        if let Err(error) = remove(state, way).await {
                            error!(?error, "a phone that left couldn't be removed");
                        }
                        return "its user signed out";
                    }
                    _ => return "it made no sense",
                };
                let id = way.to_owned();
                let done = state.db.call(move |conn| {
                    conn.execute("DELETE FROM alert_inbox WHERE way_id = ?1 AND id = ?2", params![id, got])
                });
                if let Err(error) = done.await {
                    error!(%error, "an alert a phone has shown couldn't be let go");
                }
            }
            _ = every.tick() => {
                if heard.elapsed() > GONE_AFTER {
                    return "it went quiet";
                }
                if socket.send(Message::Ping(Bytes::new())).await.is_err() {
                    return "sending failed";
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::tests::test_state;

    async fn with_phone() -> AppState {
        let (state, _) = test_state();
        state
            .db
            .call(|conn| {
                conn.execute_batch(
                    "INSERT INTO users (id, email, password_hash, is_admin, created_at)
                     VALUES (1, 'you@example.com', 'x', 0, 0);
                     INSERT INTO alert_ways (id, user_id, kind, name, address, created_at)
                     VALUES ('phone', 1, 'app', 'Phone', x'', 0), ('tablet', 1, 'app', 'Tablet', x'', 0);",
                )
            })
            .await
            .unwrap();
        state
    }

    fn told(text: &str) -> Told {
        Told { machine: "m1".into(), title: "Desk".into(), text: text.into(), at: 1 }
    }

    async fn count(state: &AppState, way: &'static str) -> usize {
        state.db.call(move |conn| Ok(waiting(conn, way, 0)?.map_or(99, |news| news.len()))).await.unwrap()
    }

    #[tokio::test]
    async fn only_the_latest_wait() {
        let state = with_phone().await;
        tell(&state, "tablet", &told("hello")).await.unwrap();
        for number in 0..MOST_WAITING + 5 {
            tell(&state, "phone", &told(&number.to_string())).await.unwrap();
        }
        let news = state.db.call(|conn| waiting(conn, "phone", 0)).await.unwrap().unwrap();
        assert_eq!(news.len(), MOST_WAITING as usize);
        let first = state.secret_key.open(&news[0].1, &context("phone")).unwrap();
        assert_eq!(serde_json::from_slice::<Told>(&first).unwrap(), told("5"));
        assert_eq!(state.secret_key.open(&news[0].1, &context("tablet")), None);
        assert_eq!(count(&state, "tablet").await, 1);
        state.db.call(|conn| conn.execute("UPDATE alert_inbox SET at = at - ?1", [WAITS + 1])).await.unwrap();
        assert_eq!(count(&state, "phone").await, 0, "a week is enough");
    }

    #[tokio::test]
    async fn a_removed_phone_has_nothing_waiting() {
        let state = with_phone().await;
        tell(&state, "phone", &told("hello")).await.unwrap();
        state.db.call(|conn| conn.execute("DELETE FROM alert_ways WHERE id = 'phone'", [])).await.unwrap();
        assert_eq!(count(&state, "phone").await, 99);
        let left: i64 = state
            .db
            .call(|conn| conn.query_row("SELECT count(*) FROM alert_inbox", [], |row| row.get(0)))
            .await
            .unwrap();
        assert_eq!(left, 0);
    }

    #[tokio::test]
    async fn the_latest_connection_is_the_one() {
        let phones = Phones::default();
        let first = phones.arrive("phone");
        let second = phones.arrive("phone");
        first.notified().await;
        assert!(!phones.is_current("phone", &first));
        phones.leave("phone", &first);
        assert!(phones.is_current("phone", &second));
        phones.ring("phone");
        second.notified().await;
        phones.leave("phone", &second);
        assert!(!phones.is_current("phone", &second));
    }
}
