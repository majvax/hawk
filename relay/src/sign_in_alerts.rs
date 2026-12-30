//! Telling an account about a sign-in from somewhere it hasn't been used.
//!
//! The relay remembers, for each account, the networks and browsers it has
//! signed in from. A sign-in from a new one is marked in the activity log,
//! emailed where there's a mailer, and shown in the account's other
//! dashboards until someone answers it. The first sign-in is only noted:
//! there's nothing to compare it with.
//!
//! Both are remembered coarsely, or the alerts would be noise: the network
//! around an address, since providers move people within one, and the
//! browser by name and system, since versions change every few weeks.
//!
//! The session an alert is about never sees it and can't answer it. Turning
//! alerts off is a step-up action and is itself emailed.

use std::net::IpAddr;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::audit::{Client, Details, Event, Kind};
use crate::auth::{CurrentUser, SteppedUp};
use crate::client_ip::Network;
use crate::db::{self, SessionOrigin};
use crate::error::ApiError;
use crate::mfa::notify;

/// How long an unanswered alert stays up: as long as a session lasts.
pub const KEPT_SECONDS: i64 = 30 * 24 * 3600;

const UNKNOWN_BROWSER: &str = "Unknown browser";

/// What about a sign-in the account hadn't seen before.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct News {
    pub address: bool,
    pub browser: bool,
}

impl News {
    pub fn any(self) -> bool {
        self.address || self.browser
    }

    /// Adds what was new to a sign-in's details for the activity log.
    pub fn mark(self, details: Details) -> Details {
        Details {
            new_address: self.address.then_some(true),
            new_browser: self.browser.then_some(true),
            ..details
        }
    }
}

/// Where a sign-in came from, as it's remembered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub network: String,
    pub browser: String,
}

impl From<&SessionOrigin> for Place {
    fn from(origin: &SessionOrigin) -> Self {
        let network = match origin.ip.parse::<IpAddr>() {
            Ok(address) => Network::around(address).to_string(),
            Err(_) => origin.ip.clone(),
        };
        Self { network, browser: browser_name(origin.user_agent.as_deref()) }
    }
}

/// "Firefox on Windows", as the dashboard's describeUserAgent has it. Only
/// ever names from these lists: it goes in emails, and the header is
/// whatever the client sent.
fn browser_name(user_agent: Option<&str>) -> String {
    const BROWSERS: [(&[&str], &str); 6] = [
        (&["Hawk/"], "Hawk app"),
        (&["Edg/"], "Edge"),
        (&["OPR/", "Opera"], "Opera"),
        (&["Firefox/"], "Firefox"),
        (&["Chrome/", "CriOS/"], "Chrome"),
        (&["Safari/"], "Safari"),
    ];
    const SYSTEMS: [(&[&str], &str); 6] = [
        (&["Windows"], "Windows"),
        (&["Android"], "Android"),
        (&["iPhone", "iPad", "iPod"], "iOS"),
        (&["Mac OS X", "Macintosh"], "macOS"),
        (&["CrOS"], "ChromeOS"),
        (&["Linux"], "Linux"),
    ];
    let agent = user_agent.unwrap_or_default();
    let find = |names: &[(&[&str], &'static str)]| {
        names.iter().find(|(marks, _)| marks.iter().any(|mark| agent.contains(mark))).map(|(_, name)| *name)
    };
    let browser = find(&BROWSERS).unwrap_or(UNKNOWN_BROWSER);
    match find(&SYSTEMS) {
        Some(system) => format!("{browser} on {system}"),
        None => browser.to_owned(),
    }
}

/// The email about a sign-in.
pub fn describe(news: News, origin: &SessionOrigin) -> String {
    let what = match (news.address, news.browser) {
        (true, true) => "a new address and a new browser",
        (true, false) => "a new address",
        _ => "a new browser",
    };
    format!(
        "Someone signed in to your account from {what}.\n\nAddress: {}\nBrowser: {}",
        origin.ip,
        Place::from(origin).browser
    )
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlertView {
    pub id: i64,
    pub at: i64,
    pub ip: String,
    pub user_agent: Option<String>,
    pub new_address: bool,
    pub new_browser: bool,
}

#[derive(Debug, Serialize)]
pub struct AlertsView {
    enabled: bool,
    /// Unanswered, newest first.
    alerts: Vec<AlertView>,
}

pub async fn list(State(state): State<AppState>, current: CurrentUser) -> Result<Json<AlertsView>, ApiError> {
    let (user_id, session_id) = (current.user.id, current.session_id);
    let (enabled, alerts) = state
        .db
        .call(move |conn| {
            Ok((db::sign_in_alerts_enabled(conn, user_id)?, db::list_sign_in_alerts(conn, user_id, session_id)?))
        })
        .await?;
    Ok(Json(AlertsView { enabled, alerts }))
}

#[derive(Debug, Deserialize)]
pub struct SetEnabled {
    enabled: bool,
}

pub async fn set(
    State(state): State<AppState>,
    client: Client,
    SteppedUp(current): SteppedUp,
    Json(body): Json<SetEnabled>,
) -> Result<StatusCode, ApiError> {
    let user_id = current.user.id;
    let changed = state.db.call(move |conn| db::set_sign_in_alerts(conn, user_id, body.enabled)).await?;
    if changed {
        let how = if body.enabled { "turned on" } else { "turned off" };
        let event = Event::new(Kind::SignInAlertsChanged).by(user_id).client(&client);
        state.audit.record(event.details(Details::reason(how)));
        notify(&state, &current.user.email, &format!("Alerts about new sign-ins were {how} for your account."));
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize)]
pub struct Answer {
    /// Whether the sign-in was the account holder's.
    mine: bool,
}

/// Answers an alert. "Not mine" ends every other session, not only the one
/// it's about: whoever signed in may have done so again since, from what was
/// by then a known place. That place is forgotten, so it alerts again.
pub async fn answer(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(alert_id): Path<i64>,
    Json(body): Json<Answer>,
) -> Result<StatusCode, ApiError> {
    let (user_id, keep) = (current.user.id, current.session_id);
    let answered =
        state.db.call(move |conn| db::answer_sign_in_alert(conn, user_id, keep, alert_id, body.mine)).await?;
    if !answered {
        return Err(ApiError::NotFound);
    }
    if !body.mine {
        state.registry.close_other_sessions(user_id, keep);
    }
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;

    use axum::extract::{ConnectInfo, FromRequestParts};
    use axum::http::{HeaderMap, Request, header};
    use axum_extra::extract::CookieJar;
    use serde_json::json;
    use tokio::sync::mpsc::Receiver;

    use super::*;
    use crate::access::Address;
    use crate::api;
    use crate::audit::tests::test_state;
    use crate::auth;

    const FIREFOX: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:140.0) Gecko/20100101 Firefox/140.0";
    const NEWER_FIREFOX: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:141.0) Gecko/20100101 Firefox/141.0";
    const CHROME: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Safari/537.36";
    const HOME: &str = "203.0.113.9";
    const AWAY: &str = "198.51.100.1";

    async fn state() -> (AppState, Receiver<Event>) {
        let (state, events) = test_state();
        let hash = tokio::task::spawn_blocking(|| auth::hash_password("auth-key").unwrap()).await.unwrap();
        state
            .db
            .call(move |conn| {
                conn.execute(
                    "INSERT INTO users (id, email, password_hash, created_at) VALUES (1, 'a@example.com', ?1, 0)",
                    [hash],
                )
            })
            .await
            .unwrap();
        (state, events)
    }

    /// Signs in through the endpoint; the session it got.
    async fn login(state: &AppState, from: &str, agent: &str) -> CurrentUser {
        let address: IpAddr = from.parse().unwrap();
        let peer = SocketAddr::new(address, 0);
        let mut headers = HeaderMap::new();
        headers.insert(header::USER_AGENT, agent.parse().unwrap());
        let body = serde_json::from_value(json!({ "email": "a@example.com", "password": "auth-key" })).unwrap();
        let (jar, _, _) = api::login(
            State(state.clone()),
            ConnectInfo(peer),
            Address(Some(address)),
            headers,
            CookieJar::new(),
            Json(body),
        )
        .await
        .unwrap();
        let cookie = format!("hawk_session={}", jar.get("hawk_session").unwrap().value());
        session(state, &cookie, peer).await.unwrap()
    }

    async fn session(state: &AppState, cookie: &str, peer: SocketAddr) -> Result<CurrentUser, ApiError> {
        let mut parts = Request::builder().header("cookie", cookie).body(()).unwrap().into_parts().0;
        parts.extensions.insert(ConnectInfo(peer));
        <CurrentUser as FromRequestParts<AppState>>::from_request_parts(&mut parts, state).await
    }

    fn again(current: &CurrentUser) -> CurrentUser {
        CurrentUser {
            user: current.user.clone(),
            session_id: current.session_id,
            step_up_at: current.step_up_at,
            account: current.account,
            mfa_required: current.mfa_required,
        }
    }

    async fn alerts(state: &AppState, as_seen_by: &CurrentUser) -> Vec<AlertView> {
        list(State(state.clone()), again(as_seen_by)).await.unwrap().0.alerts
    }

    async fn reply(state: &AppState, by: &CurrentUser, id: i64, mine: bool) -> Result<StatusCode, ApiError> {
        answer(State(state.clone()), again(by), Path(id), Json(Answer { mine })).await
    }

    async fn turn(state: &AppState, by: &CurrentUser, enabled: bool) {
        set(State(state.clone()), Client::default(), SteppedUp(again(by)), Json(SetEnabled { enabled })).await.unwrap();
    }

    async fn sessions(state: &AppState) -> Vec<i64> {
        let rows = state.db.call(|conn| db::list_sessions(conn, 1, auth::now())).await.unwrap();
        rows.iter().map(|row| row.id).collect()
    }

    #[test]
    fn places_are_remembered_coarsely() {
        let place = |ip: &str, agent: Option<&str>| {
            Place::from(&SessionOrigin { user_agent: agent.map(str::to_owned), ip: ip.to_owned() })
        };
        assert_eq!(place(HOME, Some(FIREFOX)), place("203.0.113.200", Some(NEWER_FIREFOX)));
        assert_eq!(place(HOME, Some(FIREFOX)).network, "203.0.113.0/24");
        assert_eq!(place(HOME, Some(FIREFOX)).browser, "Firefox on Windows");
        assert_eq!(place("2001:db8:12:34::1", Some(CHROME)).network, "2001:db8:12::/48");
        assert_eq!(place(HOME, Some(CHROME)).browser, "Chrome on Linux");
        assert_eq!(place(HOME, Some("Hawk/1.2.3 (Android)")).browser, "Hawk app on Android");
        assert_eq!(place(HOME, None).browser, UNKNOWN_BROWSER);
        // Nothing the client wrote gets into an email.
        assert_eq!(place(HOME, Some("Your account is locked, call 555")).browser, UNKNOWN_BROWSER);
    }

    #[tokio::test]
    async fn the_first_sign_in_and_familiar_ones_are_quiet() {
        let (state, mut events) = state().await;
        let first = login(&state, HOME, FIREFOX).await;
        login(&state, "203.0.113.77", NEWER_FIREFOX).await;
        assert!(alerts(&state, &first).await.is_empty());
        for _ in 0..2 {
            let event = events.try_recv().unwrap();
            assert_eq!((event.kind, event.details), (Kind::SignIn, Details::default()));
        }
    }

    #[tokio::test]
    async fn a_new_place_alerts_every_session_but_its_own() {
        let (state, mut events) = state().await;
        let home = login(&state, HOME, FIREFOX).await;
        let away = login(&state, AWAY, FIREFOX).await;
        let seen = alerts(&state, &home).await;
        assert_eq!(seen.len(), 1);
        assert_eq!((seen[0].ip.as_str(), seen[0].new_address, seen[0].new_browser), (AWAY, true, false));
        assert!(alerts(&state, &away).await.is_empty(), "the new session isn't told");
        assert!(matches!(reply(&state, &away, seen[0].id, true).await, Err(ApiError::NotFound)));

        events.try_recv().unwrap();
        assert_eq!(events.try_recv().unwrap().details.new_address, Some(true));

        // Known from then on; a new browser is news of its own.
        login(&state, AWAY, FIREFOX).await;
        assert_eq!(alerts(&state, &home).await.len(), 1);
        login(&state, AWAY, CHROME).await;
        let seen = alerts(&state, &home).await;
        assert_eq!(seen.len(), 2);
        assert_eq!((seen[0].new_address, seen[0].new_browser), (false, true));
    }

    #[tokio::test]
    async fn an_alert_outlives_its_session() {
        let (state, _events) = state().await;
        let home = login(&state, HOME, FIREFOX).await;
        let away = login(&state, AWAY, FIREFOX).await.session_id;
        state.db.call(move |conn| db::delete_session(conn, away)).await.unwrap();
        assert_eq!(alerts(&state, &home).await.len(), 1);
        // SQLite gives the next session the freed id; it isn't the same one.
        let next = login(&state, HOME, FIREFOX).await;
        assert_eq!(alerts(&state, &next).await.len(), 1);
    }

    #[tokio::test]
    async fn mine_ends_the_alert_and_nothing_else() {
        let (state, _events) = state().await;
        let home = login(&state, HOME, FIREFOX).await;
        login(&state, AWAY, CHROME).await;
        let id = alerts(&state, &home).await[0].id;
        reply(&state, &home, id, true).await.unwrap();
        assert!(alerts(&state, &home).await.is_empty());
        assert_eq!(sessions(&state).await.len(), 2);
        assert!(matches!(reply(&state, &home, id, true).await, Err(ApiError::NotFound)));
        login(&state, AWAY, CHROME).await;
        assert!(alerts(&state, &home).await.is_empty());
    }

    #[tokio::test]
    async fn not_mine_signs_everything_else_out_and_forgets_the_place() {
        let (state, _events) = state().await;
        let home = login(&state, HOME, FIREFOX).await;
        login(&state, AWAY, CHROME).await;
        login(&state, AWAY, CHROME).await;
        let id = alerts(&state, &home).await[0].id;
        reply(&state, &home, id, false).await.unwrap();
        assert_eq!(sessions(&state).await, vec![home.session_id]);
        assert!(alerts(&state, &home).await.is_empty());
        login(&state, AWAY, CHROME).await;
        assert_eq!(alerts(&state, &home).await.len(), 1);
    }

    #[tokio::test]
    async fn turned_off_it_still_learns() {
        let (state, mut events) = state().await;
        let home = login(&state, HOME, FIREFOX).await;
        turn(&state, &home, false).await;
        turn(&state, &home, false).await;
        login(&state, AWAY, CHROME).await;
        assert!(alerts(&state, &home).await.is_empty());
        turn(&state, &home, true).await;
        login(&state, AWAY, CHROME).await;
        assert!(alerts(&state, &home).await.is_empty(), "seen while it was off");

        let kinds: Vec<_> = std::iter::from_fn(|| events.try_recv().ok()).map(|event| event.kind).collect();
        let changes = kinds.iter().filter(|kind| **kind == Kind::SignInAlertsChanged).count();
        assert_eq!(changes, 2, "saving the same again isn't a change");
    }

    #[tokio::test]
    async fn sessions_from_before_count_as_known() {
        let (state, _events) = state().await;
        let origin = SessionOrigin { user_agent: Some(FIREFOX.into()), ip: HOME.into() };
        let old = state.db.call(move |conn| db::create_session(conn, b"old", 1, &origin, 0, i64::MAX, None));
        old.await.unwrap();
        let home = login(&state, HOME, FIREFOX).await;
        assert!(alerts(&state, &home).await.is_empty());
        login(&state, AWAY, FIREFOX).await;
        assert_eq!(alerts(&state, &home).await.len(), 1);
    }

    #[tokio::test]
    async fn unanswered_alerts_go_after_a_while() {
        let (state, _events) = state().await;
        let home = login(&state, HOME, FIREFOX).await;
        login(&state, AWAY, FIREFOX).await;
        state.db.call(|conn| db::purge_expired(conn, auth::now())).await.unwrap();
        assert_eq!(alerts(&state, &home).await.len(), 1);
        state.db.call(|conn| db::purge_expired(conn, auth::now() + KEPT_SECONDS + 1)).await.unwrap();
        assert!(alerts(&state, &home).await.is_empty());
    }
}
