//! What a relay without accounts starts with (client/src/company.rs): whom the
//! first account is for, and the company whose fleet they make. The relay only
//! keeps that until their device has made it: a fleet is signed by people.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use hawk_client::company::{Company, FIRST_ADMIN, First, NAME, SITES};
use rusqlite::{Connection, OptionalExtension, params};
use tracing::warn;

use crate::AppState;
use crate::auth::{self, CurrentUser};
use crate::db::{self, Db};
use crate::error::ApiError;
use crate::mail::Mailer;

/// `env` reads the environment.
fn read(env: impl Fn(&str) -> Option<String>) -> Result<First, String> {
    let [name, sites, admin] = [NAME, SITES, FIRST_ADMIN].map(|name| env(name).unwrap_or_default());
    First::read(&name, &sites, &admin).map_err(|error| format!("{NAME}, {SITES} or {FIRST_ADMIN}: {error}"))
}

/// With no accounts yet, prints a one-time admin invite to the log. Only
/// someone who can read the server's output can claim the instance, so
/// there's no window where a stranger could register first. If it's said whom
/// it's for, they get it by email too, once, and it works for nobody else.
pub async fn invite_first(
    db: &Db,
    mailer: Option<&Mailer>,
    base_url: &str,
    env: impl Fn(&str) -> Option<String>,
) -> Result<(), String> {
    if db.call(db::user_count).await.map_err(|error| error.to_string())? > 0 {
        return Ok(());
    }
    let first = read(env)?;
    let token = auth::random_token();
    let (hash, by_mail, start) = (auth::token_hash(&token), mailer.is_some(), first.clone());
    let to_send = db.call(move |conn| invite(conn, &hash, &start, by_mail, auth::now())).await;
    let to_send = to_send.map_err(|error| error.to_string())?;
    let whose = first.admin.as_ref().map(|admin| format!(" for {admin}")).unwrap_or_default();
    warn!("no accounts yet. Create the admin account{whose} at: {base_url}/invite/{token}");
    if to_send && let (Some(mailer), Some(admin)) = (mailer, &first.admin) {
        mailer.send_first_invite(admin, first.company.as_ref().map(|company| &*company.name), &token);
    }
    Ok(())
}

/// Whether to send it too. One that was sent before still works, and is
/// enough; any other is replaced.
fn invite(conn: &Connection, hash: &[u8], first: &First, by_mail: bool, now: i64) -> rusqlite::Result<bool> {
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "DELETE FROM invites WHERE grants_admin = 1 AND used_by IS NULL
            AND NOT (mailed = 1 AND email IS ?1 AND expires_at > ?2)",
        params![first.admin, now],
    )?;
    let sent: bool =
        tx.query_row("SELECT EXISTS (SELECT 1 FROM invites WHERE mailed = 1 AND used_by IS NULL)", [], |row| row.get(0))?;
    let to_send = by_mail && first.admin.is_some() && !sent;
    let company = first.company.as_ref().map(|company| serde_json::to_string(company).unwrap_or_default());
    db::create_invite(&tx, hash, None, true, now, now + auth::INVITE_TTL.whole_seconds())?;
    tx.execute("UPDATE invites SET mailed = ?1 WHERE token_hash = ?2", params![to_send, hash])?;
    tx.execute(
        "UPDATE invites SET email = ?1, company = ?2 WHERE grants_admin = 1 AND used_by IS NULL",
        params![first.admin, company],
    )?;
    tx.commit()?;
    Ok(to_send)
}

/// The company the caller has still to make the fleet of.
pub async fn get(State(state): State<AppState>, current: CurrentUser) -> Result<Json<Option<Company>>, ApiError> {
    let user = current.user.id;
    let kept = state.db.call(move |conn| kept(conn, user)).await?;
    Ok(Json(kept.and_then(|company| serde_json::from_str(&company).ok())))
}

fn kept(conn: &Connection, user: i64) -> rusqlite::Result<Option<String>> {
    conn.query_row("SELECT company FROM invites WHERE used_by = ?1 AND company IS NOT NULL", [user], |row| row.get(0))
        .optional()
}

/// It's made, or they'd rather not.
pub async fn done(State(state): State<AppState>, current: CurrentUser) -> Result<StatusCode, ApiError> {
    let user = current.user.id;
    state.db.call(move |conn| conn.execute("UPDATE invites SET company = NULL WHERE used_by = ?1", [user])).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::{Value, json};

    use super::*;
    use crate::audit::tests::{current, test_state};
    use crate::joining::tests::sign_up;

    const BASE: &str = "https://relay.example.com";

    /// A relay nobody has an account on.
    async fn empty() -> AppState {
        let (state, _events) = test_state();
        state.db.call(|conn| conn.execute("DELETE FROM users", [])).await.unwrap();
        AppState { mailer: Some(Arc::new(Mailer::that_keeps_them())), ..state }
    }

    async fn start(state: &AppState, name: &'static str, admin: &'static str) -> Result<(), String> {
        let env = move |one: &str| match one {
            NAME => Some(name.to_owned()),
            SITES => Some("Paris, Lyon".to_owned()),
            FIRST_ADMIN => Some(admin.to_owned()),
            _ => None,
        };
        invite_first(&state.db, state.mailer.as_deref(), BASE, env).await
    }

    /// The invites in what was sent since, with whom to.
    fn sent(state: &AppState) -> Vec<(String, String)> {
        let sent = std::mem::take(&mut *state.mailer.as_ref().unwrap().sent.lock().unwrap());
        let invites = sent.into_iter().filter_map(|(to, _, body)| {
            let token = body.split_once("/invite/")?.1.split_whitespace().next()?;
            Some((to, token.to_owned()))
        });
        invites.collect()
    }

    async fn pending(state: &AppState) -> i64 {
        let count = "SELECT COUNT(*) FROM invites WHERE used_by IS NULL";
        state.db.call(move |conn| conn.query_row(count, [], |row| row.get(0))).await.unwrap()
    }

    async fn company(state: &AppState, user: i64) -> Value {
        let Json(company) = get(State(state.clone()), current(user, false)).await.unwrap();
        serde_json::to_value(company).unwrap()
    }

    #[tokio::test]
    async fn the_first_account_is_for_whom_it_says_and_has_the_company_to_make() {
        let state = empty().await;
        start(&state, "Example", "Kim@example.com").await.unwrap();
        let [(to, token)] = &sent(&state)[..] else { panic!("one invite") };
        assert_eq!(to, "kim@example.com");

        // Once is enough, and what was sent stays good. What it's for may
        // change until somebody uses it.
        start(&state, "Example Ltd", "kim@example.com").await.unwrap();
        assert_eq!((sent(&state).len(), pending(&state).await), (0, 2));

        let with = json!({ "token": token });
        let refused = sign_up(&state, "203.0.113.9", "lee@example.com", with.clone()).await;
        assert!(matches!(refused, Err(ApiError::BadRequest(why)) if why.contains("another address")));
        let (user, session) = sign_up(&state, "203.0.113.9", "kim@example.com", with).await.unwrap();
        assert!(session && user["relay"] == json!(["*"]));
        assert_eq!(pending(&state).await, 0, "the other link is gone");

        let id = user["id"].as_i64().unwrap();
        assert_eq!(company(&state, id).await, json!({ "name": "Example Ltd", "sites": ["Paris", "Lyon"] }));
        assert_eq!(company(&state, id + 1).await, Value::Null);
        // Nothing starts over with an account there, whatever it's told.
        start(&state, "", "nobody").await.unwrap();
        assert_eq!(pending(&state).await, 0);
        done(State(state.clone()), current(id, false)).await.unwrap();
        assert_eq!(company(&state, id).await, Value::Null);
    }

    #[tokio::test]
    async fn another_address_gets_a_link_of_its_own() {
        let state = empty().await;
        start(&state, "Example", "kim@example.com").await.unwrap();
        let old = sent(&state).remove(0).1;
        start(&state, "Example", "lee@example.com").await.unwrap();
        let new = sent(&state);
        assert_eq!((new.len(), &*new[0].0, pending(&state).await), (1, "lee@example.com", 1));
        let refused = sign_up(&state, "203.0.113.9", "kim@example.com", json!({ "token": old })).await;
        assert!(matches!(refused, Err(ApiError::BadRequest(why)) if why.contains("invalid or has expired")));

        // With no way to send it, the log has the only one.
        let state = AppState { mailer: None, ..empty().await };
        start(&state, "Example", "kim@example.com").await.unwrap();
        start(&state, "Example", "kim@example.com").await.unwrap();
        assert_eq!(pending(&state).await, 1);
        // What can't be stops the start, and says which variable.
        let error = start(&state, "", "kim@example.com").await.unwrap_err();
        assert!(error.contains(NAME) && error.contains("needs a name"), "{error}");
    }
}
