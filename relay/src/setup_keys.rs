//! Machines that add themselves, with the enrolment key in their setup file
//! (client/src/enrollment.rs). The fleet's list says which keys there are and
//! what for. The machine signs the change that adds it with the key, and the
//! relay keeps that as it keeps those that people sign.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::Json;
use axum::extract::{Path, State};
use hawk_client::fleet::{Fleet, Place};
use hawk_client::may;
use hawk_client::statement::Signed;
use rusqlite::Connection;
use serde::Serialize;

use crate::AppState;
use crate::api;
use crate::audit::Client;
use crate::auth::{self, CurrentUser};
use crate::db::{self, MachineAuth, NewMachine};
use crate::error::ApiError;
use crate::fleets::{self, Done, Joining, Problem};

/// How long a machine waits for those before it. Then it connects again.
const TURN_TIMEOUT: Duration = Duration::from_secs(120);
/// How often it signs again within its turn, because somebody changed the
/// fleet meanwhile.
pub const TRIES: usize = 10;

/// A change follows the newest one, so of several machines at once only the first
/// one's is taken. They're added one after the other: 500 that sign again each
/// time one of them got in would take 125,000 signatures.
#[derive(Clone, Default)]
pub struct Turns(Arc<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>>);

pub type Turn = tokio::sync::OwnedMutexGuard<()>;

impl Turns {
    fn of(&self, fleet: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut turns = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        // Nobody waits for those.
        turns.retain(|_, turn| Arc::strong_count(turn) > 1);
        Arc::clone(turns.entry(fleet.to_owned()).or_default())
    }

    /// None if somebody has it.
    pub fn take(&self, fleet: &str) -> Option<Turn> {
        self.of(fleet).try_lock_owned().ok()
    }

    /// None if it takes too long.
    pub async fn wait(&self, fleet: &str) -> Option<Turn> {
        tokio::time::timeout(TURN_TIMEOUT, self.of(fleet).lock_owned()).await.ok()
    }
}

/// Whether the fleet has this key (base64), and it still adds machines: whoever
/// made it and whoever has the fleet can use the relay as well.
pub fn works(conn: &Connection, fleet: &Fleet, key: &str, now: i64) -> rusqlite::Result<bool> {
    let Some((_, found)) = fleet.working_key(key, now.max(fleet.time)) else { return Ok(false) };
    let people = [found.by.as_str(), fleet.owner.as_str()];
    let users = db::users_with_keys(conn, people)?;
    Ok(people.iter().all(|person| users.contains_key(*person)))
}

/// Why a machine isn't added.
#[derive(Debug)]
pub enum Refused {
    /// Something came first: it signs again.
    Again,
    /// The fleet's owner has as many as they may.
    Full,
    No(Problem),
}

/// A machine that proved it holds its own key and the enrolment key.
pub struct Newcomer {
    pub fleet: String,
    /// The enrolment key's public half (base64).
    pub with: String,
    pub id: String,
    pub hostname: String,
    pub public_key: Vec<u8>,
    pub key_storage: String,
    pub features: Option<String>,
}

/// Adds it by the change it signed, and tells everyone.
pub async fn add(
    state: &AppState,
    newcomer: &Arc<Newcomer>,
    change: Signed,
    client: &Client,
) -> Result<Result<MachineAuth, Refused>, rusqlite::Error> {
    let (fleets, limits, limited) = (state.fleets.clone(), Arc::clone(&state.limits), state.settings.now());
    let (new, signed, now) = (Arc::clone(newcomer), change.clone(), auth::now());
    let added = state
        .db
        .call(move |conn| {
            let Some(before) = fleets.get(conn, &new.fleet)? else { return Ok(Err(Refused::No(Problem::Missing))) };
            if !works(conn, &before, &new.with, now)? {
                return Ok(Err(Refused::No(Problem::Missing)));
            }
            if limits.room_for_machine(conn, &limited, &new.fleet)?.is_err() {
                return Ok(Err(Refused::Full));
            }
            let key = crate::fleets::to_base64(&new.public_key);
            let joining = Joining { with: &new.with, id: &new.id, key: &key };
            let users = db::users_with_keys(conn, fleets::people(&before))?;
            let by = before.working_key(&new.with, now.max(before.time)).map(|(_, key)| (key.by.clone(), key.name.clone()));
            let ids = by.and_then(|(by, name)| Some((*users.get(&by)?, *users.get(&before.owner)?, name)));
            let Some((by, owner_id, name)) = ids else { return Ok(Err(Refused::No(Problem::Missing))) };
            // Without the change it's nobody's, and with the next one it's gone.
            let machine = NewMachine {
                code_hash: None,
                binding: None,
                public_id: &new.id,
                hostname: &new.hostname,
                public_key: &new.public_key,
                key_storage: &new.key_storage,
                features: new.features.as_deref(),
            };
            let after = match fleets.join(conn, &joining, &new.fleet, &signed, now, || {
                db::insert_machine(conn, &machine, owner_id, &new.fleet, now)
            })? {
                Ok(after) => after,
                Err(Problem::Refused(hawk_client::fleet::Refused::Order)) => return Ok(Err(Refused::Again)),
                Err(problem) => return Ok(Err(Refused::No(problem))),
            };
            let events = vec![fleets::enrolled_with(&new.id, &new.hostname, &name, owner_id)];
            let done = Done { before, after, gone: Vec::new(), users, events, notices: Vec::new() };
            Ok(Ok((done, by, MachineAuth { public_id: new.id.clone(), owner_id })))
        })
        .await?;
    match added {
        Ok((done, by, machine)) => {
            fleets::tell(state, done, &change, by, client).await?;
            Ok(Ok(machine))
        }
        Err(why) => Ok(Err(why)),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Setup {
    /// What a machine should pin the relay's TLS key to; None without TLS.
    relay_pin: Option<String>,
}

/// What a setup file has besides its key, for whoever may add machines to some
/// of the fleet and has room for them.
pub async fn setup(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<String>,
) -> Result<Json<Setup>, ApiError> {
    if !api::email_verified(&state, current.account) {
        return Err(ApiError::Conflict("confirm your email address first: check your inbox".into()));
    }
    let (fleets, limits, limited, user_id) = (state.fleets.clone(), state.limits.clone(), state.settings.now(), current.user.id);
    let room = state
        .db
        .call(move |conn| {
            let (key, fleet) = (db::user_key(conn, user_id)?, fleets.get(conn, &id)?);
            let Some((key, fleet)) = key.zip(fleet) else { return Ok(None) };
            let key = crate::fleets::to_base64(&key.public_key);
            let may_add = |inner: &String| fleet.permissions(&key, &Place::Fleet(inner.clone()), auth::now()).has(may::MACHINES_ADD);
            if !fleet.fleets.keys().any(may_add) {
                return Ok(None);
            }
            limits.room_for_machine(conn, &limited, &id).map(Some)
        })
        .await?;
    room.ok_or(ApiError::NotFound)?.map_err(ApiError::Conflict)?;
    Ok(Json(Setup { relay_pin: state.relay_pin.clone() }))
}
