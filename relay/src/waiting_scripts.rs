//! Scripts for machines that are off, until they're back.
//!
//! The sender seals each for the machine and signs it (client's
//! waiting.rs), with a last day a week away at most. Here there's who left it,
//! for which machine, until when, and how long it is. The machine checks the
//! signature and that the sender still may, and remembers those it took: all
//! the relay can do is lose one or hold it back.
//!
//! A machine that takes them signs a mailbox, the key they're sealed for, and
//! hands it over as it connects. It gets what waits for it then, and what's
//! left while it's there right away. Each stays here until it says what came
//! of it; one it couldn't take stays a while longer, to say why.
//!
//! Leaving one is as much as a shell there, so it's for whoever may open one,
//! with a fresh second factor.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tracing::{error, info, warn};

use crate::AppState;
use crate::audit::{Client, Event, Kind};
use crate::auth::{self, CurrentUser, SteppedUp};
use crate::db::{self, Signed};
use crate::e2e;
use crate::error::ApiError;
use crate::protocol::{DeviceCommand, SignedView};

const MAILBOX_CONTEXT: &str = "hawk-mailbox-v1";
const WAITING_CONTEXT: &str = "hawk-waiting-v1";

/// As many of an account's as a machine lines up itself.
pub const MOST_FOR_A_MACHINE: i64 = 5;
/// The longest one waits, in seconds, and how far a sender's clock may be off.
const LONGEST: i64 = 7 * 24 * 60 * 60;
const CLOCKS: i64 = 60 * 60;
/// How long one that came to nothing is still listed.
pub const LISTED_AFTER: i64 = 7 * 24 * 60 * 60;

/// A script of 64 KB, what goes with it and the seal.
const MAX_SEALED: usize = 68 * 1024;
const MAX_ABOUT: usize = 2 * 1024;
const MAX_KEY: usize = 128;
const MAX_RUN: usize = 40;
const MAX_STATEMENT: usize = 1024;

/// Why a machine didn't take one; as in agent/linux/src/scripts.rs.
const PROBLEMS: [&str; 3] = ["unreadable", "refused", "expired"];

pub struct Waiting {
    pub run: String,
    pub signed: Signed,
    pub sealed: Vec<u8>,
    /// For the account to know it by, sealed; empty for none.
    pub key: Vec<u8>,
    pub about: Vec<u8>,
    pub until: i64,
}

pub struct Row {
    pub machine: String,
    pub run: String,
    pub key: Vec<u8>,
    pub about: Vec<u8>,
    pub until: i64,
    pub problem: Option<String>,
}

/// One on its way to its machine, and what lets its sender in.
pub struct Delivery {
    pub run: String,
    pub signed: Signed,
    pub sealed: Vec<u8>,
}

impl From<Delivery> for DeviceCommand {
    fn from(delivery: Delivery) -> Self {
        let SignedView { statement, signature } = SignedView::from(&delivery.signed);
        Self::WaitingScript { run: delivery.run, statement, signature, sealed: BASE64.encode(delivery.sealed) }
    }
}

/// The machine's mailbox, as it connected: keeps it, and hands over what
/// waits.
pub async fn on_mailbox(state: &AppState, machine_id: &str, connection: u64, statement: String, signature: &str) {
    let genuine = statement.len() <= MAX_STATEMENT
        && e2e::fields(&statement, MAILBOX_CONTEXT).is_some_and(|fields| fields.get("machine") == Some(&machine_id));
    let Some(signature) = BASE64.decode(signature).ok().filter(|_| genuine) else {
        warn!(%machine_id, "relay: a machine sent a mailbox that isn't one");
        return;
    };
    let takes = e2e::fields(&statement, MAILBOX_CONTEXT)
        .is_some_and(|fields| fields.get("scripts").is_some_and(|scripts| !scripts.is_empty()));
    let (fleets, machine) = (state.fleets.clone(), machine_id.to_owned());
    let signed = Signed { statement, signature };
    // From here on, so that one left right now isn't missed: the machine
    // knows it if it gets it twice.
    if takes {
        state.registry.open_mailbox(machine_id, connection);
    }
    let waiting = state
        .db
        .call(move |conn| {
            db::set_mailbox(conn, &machine, &signed)?;
            if takes { db::waiting_for_machine(conn, &fleets, &machine, None, auth::now()) } else { Ok(Vec::new()) }
        })
        .await;
    match waiting {
        Ok(waiting) => {
            for one in waiting {
                state.registry.hand_over(machine_id, one.into());
            }
        }
        Err(error) => error!(%error, "relay: loading a machine's waiting scripts failed"),
    }
}

/// The machine took it, or never will.
pub async fn on_done(state: &AppState, machine_id: &str, run: String, by: &str, problem: Option<String>) {
    let Ok(by) = BASE64.decode(by) else { return };
    let problem = problem.map(|told| PROBLEMS.into_iter().find(|known| **known == told).unwrap_or("refused"));
    info!(%machine_id, problem, "relay: a waiting script reached its machine");
    let machine = machine_id.to_owned();
    let done = state.db.call(move |conn| db::waiting_script_done(conn, &machine, &by, &run, problem)).await;
    if let Err(error) = done {
        error!(%error, "relay: letting go of a waiting script failed");
    }
}

#[derive(Serialize)]
pub struct MailboxView {
    machine: String,
    #[serde(flatten)]
    signed: SignedView,
}

#[derive(Serialize)]
pub struct WaitingView {
    machine: String,
    run: String,
    key: String,
    about: String,
    /// Unix seconds.
    until: i64,
    /// Why it came to nothing, if it did.
    problem: Option<String>,
}

#[derive(Serialize)]
pub struct Listed {
    /// Of the machines this account may leave scripts for.
    mailboxes: Vec<MailboxView>,
    scripts: Vec<WaitingView>,
}

pub async fn list(State(state): State<AppState>, current: CurrentUser) -> Result<Json<Listed>, ApiError> {
    let user_id = current.user.id;
    let now = auth::now();
    let fleets = state.fleets.clone();
    let (mailboxes, rows) = state
        .db
        .call(move |conn| {
            Ok((db::mailboxes(conn, &fleets, user_id, now)?, db::waiting_scripts(conn, &fleets, user_id, now)?))
        })
        .await?;
    let mailbox = |(machine, signed): (String, Signed)| MailboxView { machine, signed: SignedView::from(&signed) };
    let view = |row: Row| WaitingView {
        machine: row.machine,
        run: row.run,
        key: BASE64.encode(row.key),
        about: BASE64.encode(row.about),
        until: row.until,
        problem: row.problem.or_else(|| (row.until <= now).then(|| "expired".to_owned())),
    };
    Ok(Json(Listed {
        mailboxes: mailboxes.into_iter().map(mailbox).collect(),
        scripts: rows.into_iter().map(view).collect(),
    }))
}

#[derive(Deserialize)]
pub struct Leave {
    #[serde(flatten)]
    signed: SignedView,
    sealed: String,
    #[serde(default)]
    key: String,
    #[serde(default)]
    about: String,
}

/// Reads one, if it's what its sender signed: for this machine and run, with
/// these bytes, and a last day that isn't too far off.
fn read(body: &Leave, machine: &str, run: &str, viewer: &[u8], now: i64) -> Result<Waiting, &'static str> {
    const MALFORMED: &str = "the script isn't sealed and signed as it should be";
    let bytes = |text: &str, most: usize| BASE64.decode(text).ok().filter(|bytes| bytes.len() <= most).ok_or(MALFORMED);
    let sealed = bytes(&body.sealed, MAX_SEALED).map_err(|_| "a script can be 64 KB at most")?;
    let signed = Signed { statement: body.signed.statement.clone(), signature: bytes(&body.signed.signature, MAX_KEY)? };
    if !is_run(run) || signed.statement.len() > MAX_STATEMENT || !e2e::verify(viewer, &signed) {
        return Err(MALFORMED);
    }
    let fields = e2e::fields(&signed.statement, WAITING_CONTEXT).ok_or(MALFORMED)?;
    let says = |name, value: &str| fields.get(name).copied() == Some(value);
    if !says("machine", machine)
        || !says("viewer", &BASE64.encode(viewer))
        || !says("run", run)
        || !says("hash", &BASE64.encode(Sha256::digest(&sealed)))
    {
        return Err(MALFORMED);
    }
    let until: i64 = fields.get("not_after").and_then(|time| time.parse().ok()).ok_or(MALFORMED)?;
    if until <= now || until > now + LONGEST + CLOCKS {
        return Err("a script can wait a week at most; check this device's clock");
    }
    let (key, about) = (bytes(&body.key, MAX_KEY)?, bytes(&body.about, MAX_ABOUT)?);
    Ok(Waiting { run: run.to_owned(), signed, sealed, key, about, until })
}

pub async fn leave(
    State(state): State<AppState>,
    client: Client,
    SteppedUp(current): SteppedUp,
    Path((machine_id, run)): Path<(String, String)>,
    Json(body): Json<Leave>,
) -> Result<StatusCode, ApiError> {
    let (user_id, now) = (current.user.id, auth::now());
    let (fleets, id) = (state.fleets.clone(), machine_id.clone());
    let (machine, key) = state
        .db
        .call(move |conn| Ok((db::machine_for_user(conn, &fleets, &id, user_id, now)?, db::user_key(conn, user_id)?)))
        .await?;
    let machine = machine.ok_or(ApiError::NotFound)?;
    if !machine.may_leave_scripts() {
        return Err(ApiError::Forbidden);
    }
    let viewer = key.ok_or(ApiError::Forbidden)?.public_key;
    let waiting = read(&body, &machine_id, &run, &viewer, now).map_err(ApiError::bad_request)?;
    let (fleets, id) = (state.fleets.clone(), machine_id.clone());
    let kept = state
        .db
        .call(move |conn| {
            if !db::leave_script(conn, user_id, &id, &waiting, now)? {
                return Ok(None);
            }
            db::waiting_for_machine(conn, &fleets, &id, Some((user_id, &waiting.run)), now).map(Some)
        })
        .await?;
    let Some(kept) = kept else {
        return Err(ApiError::bad_request(format!(
            "{MOST_FOR_A_MACHINE} of your scripts wait for this machine already, and it takes no more"
        )));
    };
    // If it's back already.
    for one in kept {
        state.registry.hand_over(&machine_id, one.into());
    }
    state.audit.record(
        Event::new(Kind::ScriptLeft).by(user_id).on(&machine_id, Some(machine.name), machine.owner_id).client(&client),
    );
    Ok(StatusCode::NO_CONTENT)
}

/// Also when it's gone already.
pub async fn remove(
    State(state): State<AppState>,
    current: CurrentUser,
    Path((machine_id, run)): Path<(String, String)>,
) -> Result<StatusCode, ApiError> {
    let user_id = current.user.id;
    let (id, gone) = (machine_id.clone(), run.clone());
    let key = state
        .db
        .call(move |conn| {
            db::remove_waiting_script(conn, user_id, &id, &gone)?;
            db::user_key(conn, user_id)
        })
        .await?;
    // It may hold it, until it can run it.
    if let Some(key) = key {
        let by = BASE64.encode(key.public_key);
        state.registry.hand_over(&machine_id, DeviceCommand::WaitingScriptWithdrawn { run, by });
    }
    Ok(StatusCode::NO_CONTENT)
}

fn is_run(run: &str) -> bool {
    (1..=MAX_RUN).contains(&run.len()) && run.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}

#[cfg(test)]
mod tests {
    use ring::rand::SystemRandom;
    use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair};

    use super::*;

    #[test]
    fn only_what_its_sender_signed_is_kept() {
        let random = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &random).unwrap();
        let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, pkcs8.as_ref(), &random).unwrap();
        let viewer = pair.public_key().as_ref();
        let leave = |sealed: &[u8], until: i64| {
            let statement = format!(
                "{WAITING_CONTEXT}\nmachine=m1\nviewer={}\nrun=a-1\nhash={}\nissued=1\nnot_after={until}",
                BASE64.encode(viewer),
                BASE64.encode(Sha256::digest(sealed))
            );
            let signature = BASE64.encode(pair.sign(&random, statement.as_bytes()).unwrap());
            let signed = SignedView { statement, signature };
            Leave { signed, sealed: BASE64.encode(sealed), key: String::new(), about: String::new() }
        };
        let good = leave(b"sealed", 200);
        let kept = read(&good, "m1", "a-1", viewer, 100).unwrap();
        assert_eq!((kept.until, kept.sealed), (200, b"sealed".to_vec()));
        assert!(read(&good, "m2", "a-1", viewer, 100).is_err());
        assert!(read(&good, "m1", "a-2", viewer, 100).is_err());
        assert!(read(&good, "m1", "a-1", &[4; 65], 100).is_err());
        assert!(read(&Leave { sealed: BASE64.encode("other"), ..good }, "m1", "a-1", viewer, 100).is_err());
        // Over already, or far too long.
        assert!(read(&leave(b"sealed", 100), "m1", "a-1", viewer, 100).is_err());
        assert!(read(&leave(b"sealed", 100 + LONGEST), "m1", "a-1", viewer, 100).is_ok());
        assert!(read(&leave(b"sealed", 100 + 2 * LONGEST), "m1", "a-1", viewer, 100).is_err());
        assert!(read(&leave(&vec![0; MAX_SEALED + 1], 200), "m1", "a-1", viewer, 100).is_err());
    }
}
