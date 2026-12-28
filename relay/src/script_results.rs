//! Copies of how scripts went, to read while the machines they ran on are
//! off.
//!
//! The machine seals them for the account that sent the script, or whose
//! schedule it was, with a key that account handed it (client's
//! results.rs). Here there's which run it was, on which machine, and how much
//! it printed. It's the machine that says whom a copy is for, so it's only
//! taken for an account that has access to that machine, and one machine only
//! gets part of an account's room.
//!
//! Reading them does nothing on any machine, so it needs no fresh second
//! factor.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::Serialize;
use serde_json::{Value, json};
use tracing::{error, info, warn};

use crate::AppState;
use crate::auth::{self, CurrentUser};
use crate::db;
use crate::error::ApiError;

/// As many as a machine keeps itself.
pub const MOST_OF_A_MACHINE: i64 = 100;
/// Of an account's room, what one machine can take: an eighth.
pub const SHARE_OF_A_MACHINE: i64 = 8;
/// All of an account's: the list of them goes out in one piece.
pub const MOST: i64 = 2000;
const DEFAULT_MEGABYTES: i64 = 64;

/// 256 KB of output, or what's known of a run, and the seal.
const MAX_OUTPUT: usize = 256 * 1024 + 64;
const MAX_ABOUT: usize = 8 * 1024;
const MAX_KEY: usize = 128;
const MAX_RUN: usize = 40;

pub struct Copy {
    pub run: String,
    pub key: Vec<u8>,
    pub about: Vec<u8>,
    pub output: Vec<u8>,
}

pub struct Row {
    pub machine: String,
    pub run: String,
    pub key: Vec<u8>,
    pub about: Vec<u8>,
    pub size: i64,
}

/// `HAWK_RESULTS_MB`: the room each account has, in bytes; 0 keeps none.
pub fn most_bytes(setting: Option<&str>) -> Result<i64, String> {
    let megabytes = match setting.map(str::trim).filter(|setting| !setting.is_empty()) {
        None => DEFAULT_MEGABYTES,
        Some(given) => given
            .parse::<u32>()
            .map_err(|_| format!("HAWK_RESULTS_MB: \"{given}\" isn't a number of megabytes (0 keeps no copies)"))?
            .into(),
    };
    Ok(megabytes * 1024 * 1024)
}

/// What a machine sent, as it came.
#[derive(Clone, Copy)]
pub struct Sent<'a> {
    pub to: &'a str,
    pub run: &'a str,
    pub key: &'a str,
    pub about: &'a str,
    pub output: &'a str,
}

impl Sent<'_> {
    /// The account's identity key, and the copy; None if it can't be one.
    fn read(&self) -> Option<(Vec<u8>, Copy)> {
        let bytes = |text: &str, most: usize| {
            let fits = text.len() <= most.div_ceil(3) * 4;
            fits.then(|| BASE64.decode(text).ok())?.filter(|bytes| bytes.len() <= most)
        };
        let run = is_run(self.run).then(|| self.run.to_owned())?;
        let copy = Copy {
            run,
            key: bytes(self.key, MAX_KEY)?,
            about: bytes(self.about, MAX_ABOUT)?,
            output: bytes(self.output, MAX_OUTPUT)?,
        };
        Some((bytes(self.to, MAX_KEY)?, copy))
    }
}

/// Whether the machine is done with it: it's kept, or never will be.
pub async fn on_result(state: &AppState, machine_id: &str, sent: &Sent<'_>) -> bool {
    let most = state.results_bytes;
    if most == 0 {
        return true;
    }
    let Some((to, copy)) = sent.read() else {
        warn!(%machine_id, "relay: a machine sent a copy of a script's results that isn't one");
        return true;
    };
    let (fleets, machine) = (state.fleets.clone(), machine_id.to_owned());
    match state.db.call(move |conn| db::keep_script_result(conn, &fleets, &machine, &to, &copy, most, auth::now())).await {
        Ok(true) => true,
        Ok(false) => {
            info!(%machine_id, "relay: a script's results are for an account without access to its machine");
            true
        }
        Err(error) => {
            error!(%error, "relay: keeping a script's results failed");
            false
        }
    }
}

#[derive(Serialize)]
pub struct ResultView {
    machine: String,
    run: String,
    key: String,
    about: String,
    /// Bytes of output, sealed.
    size: i64,
}

/// Not found when none are kept here, as on a relay from before them.
pub async fn list(State(state): State<AppState>, current: CurrentUser) -> Result<Json<Vec<ResultView>>, ApiError> {
    if state.results_bytes == 0 {
        return Err(ApiError::NotFound);
    }
    let (fleets, user_id) = (state.fleets.clone(), current.user.id);
    let rows = state.db.call(move |conn| db::script_results(conn, &fleets, user_id, auth::now())).await?;
    let view = |row: Row| ResultView {
        machine: row.machine,
        run: row.run,
        key: BASE64.encode(row.key),
        about: BASE64.encode(row.about),
        size: row.size,
    };
    Ok(Json(rows.into_iter().map(view).collect()))
}

pub async fn output(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((machine, run)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let (fleets, user_id) = (state.fleets.clone(), current.user.id);
    let output =
        state.db.call(move |conn| db::script_result_output(conn, &fleets, user_id, &machine, &run, auth::now())).await?;
    let output = output.ok_or(ApiError::NotFound)?;
    Ok(Json(json!({ "output": BASE64.encode(output) })))
}

/// Every machine's of this run. Also when they're gone already.
pub async fn remove(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(run): Path<String>,
) -> Result<StatusCode, ApiError> {
    let user_id = current.user.id;
    state.db.call(move |conn| db::remove_script_results(conn, user_id, &run)).await?;
    Ok(StatusCode::NO_CONTENT)
}

fn is_run(run: &str) -> bool {
    (1..=MAX_RUN).contains(&run.len()) && run.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn room_is_a_number_of_megabytes() {
        assert_eq!(most_bytes(None), Ok(64 * 1024 * 1024));
        assert_eq!(most_bytes(Some(" 2 ")), Ok(2 * 1024 * 1024));
        assert_eq!(most_bytes(Some("0")), Ok(0));
        assert!(most_bytes(Some("lots")).is_err() && most_bytes(Some("-1")).is_err());
    }

    #[test]
    fn only_what_can_be_a_copy_is_read() {
        let whole = BASE64.encode(vec![0; MAX_OUTPUT]);
        let sent = Sent { to: "AQ==", run: "a-1", key: "AQ==", about: "AQ==", output: &whole };
        assert_eq!(sent.read().unwrap().1.output.len(), MAX_OUTPUT);
        let longer = BASE64.encode(vec![0; MAX_OUTPUT + 1]);
        assert!(Sent { output: &longer, ..sent }.read().is_none());
        assert!(Sent { run: "a/b", ..sent }.read().is_none());
        assert!(Sent { key: "?", ..sent }.read().is_none());
    }
}
