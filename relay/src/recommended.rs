//! What this relay recommends to whoever installs a machine for it, on top of
//! what Hawk does (client/src/recommended.rs). Its admin sets it. It's only
//! ever stricter: setup passes over the rest, whatever a relay answers.
//!
//! Anyone may ask: setup does before the machine is known here.

use axum::Json;
use axum::extract::State;
use hawk_client::recommended::{Said, stricter};
use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;

use crate::error::ApiError;
use crate::db;
use crate::AppState;

const SETTING: &str = "recommended";

#[derive(Serialize)]
pub struct Answer {
    settings: Said,
}

pub async fn get(State(state): State<AppState>) -> Result<Json<Answer>, ApiError> {
    Ok(Json(Answer { settings: state.db.call(|conn| read(conn)).await? }))
}

pub fn read(conn: &Connection) -> rusqlite::Result<Said> {
    let kept: Option<String> =
        conn.query_row("SELECT value FROM settings WHERE key = ?1", [SETTING], |row| row.get(0)).optional()?;
    Ok(kept.and_then(|kept| serde_json::from_str(&kept).ok()).map(|said| stricter(&said)).unwrap_or_default())
}

/// `said` instead of what it was, if all of it is stricter than Hawk's own.
pub fn check(said: &Said) -> Result<(), ApiError> {
    if stricter(said) == *said {
        return Ok(());
    }
    Err(ApiError::bad_request("a relay can only recommend something stricter than Hawk does"))
}

pub fn write(conn: &Connection, said: &Said) -> rusqlite::Result<()> {
    db::set_setting(conn, SETTING, &serde_json::to_string(said).expect("it's only text"))
}

/// For the activity log: "clipboard.mode=off,remote.access=wait".
pub fn text(said: &Said) -> String {
    said.iter().map(|(key, value)| format!("{key}={value}")).collect::<Vec<_>>().join(",")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_what_is_stricter_is_kept_and_answered() {
        let said = |all: &[(&str, &str)]| all.iter().map(|(key, value)| ((*key).to_owned(), (*value).to_owned())).collect::<Said>();
        let good = said(&[("remote.access", "wait"), ("clipboard.mode", "off")]);
        assert!(check(&good).is_ok() && check(&Said::new()).is_ok());
        for bad in [("shell.enabled", "true"), ("shell.enabled", "false"), ("remote.access", "auto"), ("other", "off")] {
            assert!(check(&said(&[bad])).is_err(), "{bad:?}");
        }
        let kept = db::Db::open_in_memory()
            .call(move |conn| {
                assert_eq!(read(conn)?, Said::new());
                write(conn, &good)?;
                let first = read(conn)?;
                assert_eq!(text(&first), "clipboard.mode=off,remote.access=wait");
                // Put there some other way.
                write(conn, &said(&[("remote.loosen", "auto"), ("remote.access", "accept")]))?;
                read(conn)
            })
            .await
            .unwrap();
        assert_eq!(text(&kept), "remote.access=accept");
    }
}
