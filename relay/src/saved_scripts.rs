//! Scripts an account keeps to use again, on whatever it signs in with.
//!
//! They're sealed before they get here, name and all, with a key that comes
//! from the account's identity key (client-core/src/saved.rs and
//! dashboard/src/scripts/saved.ts). The relay sees how many there are, how
//! long, and when each was saved.
//!
//! They change nothing on any machine, so they need no fresh second factor:
//! running one does.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::AppState;
use crate::auth::{self, CurrentUser};
use crate::db;
use crate::error::ApiError;

/// How many an account can have, and how much they can come to.
pub const MAX_SCRIPTS: i64 = 200;
pub const MAX_BYTES: i64 = 2 * 1024 * 1024;
/// A script of 64 KB, what goes with it and the seal.
const MAX_SEALED: usize = 68 * 1024;
const MAX_ID: usize = 64;

pub struct Row {
    pub id: String,
    pub version: i64,
    pub sealed: Vec<u8>,
}

/// What came of saving one.
#[derive(Debug, PartialEq, Eq)]
pub enum Saved {
    /// And its version now.
    Done(i64),
    /// Another device saved or removed it meanwhile.
    Changed,
    Full,
}

#[derive(Serialize)]
pub struct ScriptView {
    id: String,
    version: i64,
    sealed: String,
}

pub async fn list(State(state): State<AppState>, current: CurrentUser) -> Result<Json<Vec<ScriptView>>, ApiError> {
    let user_id = current.user.id;
    let rows = state.db.call(move |conn| db::saved_scripts(conn, user_id)).await?;
    let view = |row: Row| ScriptView { id: row.id, version: row.version, sealed: BASE64.encode(row.sealed) };
    Ok(Json(rows.into_iter().map(view).collect()))
}

#[derive(Deserialize)]
pub struct Save {
    sealed: String,
    /// The version it was made from; none for a new one.
    replaces: Option<i64>,
}

pub async fn save(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<String>,
    Json(body): Json<Save>,
) -> Result<Json<Value>, ApiError> {
    if !is_id(&id) {
        return Err(ApiError::bad_request("invalid id"));
    }
    let sealed = BASE64.decode(&body.sealed).map_err(|_| ApiError::bad_request("invalid script"))?;
    if sealed.is_empty() || sealed.len() > MAX_SEALED {
        return Err(ApiError::bad_request("a saved script can be 64 KB at most"));
    }
    let user_id = current.user.id;
    let saved = state
        .db
        .call(move |conn| db::save_script(conn, user_id, &id, &sealed, body.replaces, auth::now()))
        .await?;
    match saved {
        Saved::Done(version) => Ok(Json(json!({ "version": version }))),
        Saved::Changed => Err(ApiError::Conflict("it was changed on another device meanwhile".into())),
        Saved::Full => Err(ApiError::bad_request(format!(
            "an account can keep {MAX_SCRIPTS} scripts, {} MB in all: remove some first",
            MAX_BYTES / 1024 / 1024
        ))),
    }
}

/// Also when it's gone already.
pub async fn remove(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let user_id = current.user.id;
    state.db.call(move |conn| db::remove_saved_script(conn, user_id, &id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

fn is_id(id: &str) -> bool {
    (1..=MAX_ID).contains(&id.len()) && id.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_plain() {
        assert!(is_id("0a1b-2C_"));
        for bad in ["", "a b", "a/b", "é", &"a".repeat(MAX_ID + 1)] {
            assert!(!is_id(bad), "{bad}");
        }
    }
}
