//! Machines: codes to enroll them with, their names and tags, and what
//! happens as someone's access to one starts or ends. Who has any is in the
//! fleets' lists (fleets.rs).

use std::time::Duration;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use hawk_client::fleet::Place;
use hawk_client::may;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use tracing::{error, info};

use crate::AppState;
use crate::api;
use crate::audit::{Client, Details, Event, Kind};
use crate::auth::{self, CurrentUser, SteppedUp};
use crate::db;
use crate::error::ApiError;
use crate::fleets;
use crate::registry::ViewEnded;

const MAX_NAME_LEN: usize = 64;
const MAX_TAGS: usize = 12;
const MAX_TAG_LEN: usize = 32;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnrollmentRequest {
    /// Base64 SHA-256 of the code's canonical form. The code itself is made
    /// on the owner's device and never sent here: it keys the bindings
    /// that let the machine and the owner trust each other's keys.
    code_hash: String,
    /// The top fleet it goes in, and which fleet inside: that one itself, or
    /// one below. Where it ends up is in the change that adds it.
    fleet: String,
    into: String,
    /// The base64 HMAC of the top fleet's first change under the code.
    fleet_binding: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EnrollmentCode {
    expires_at: i64,
    /// What the machine should pin the relay's TLS key to; None without TLS.
    relay_pin: Option<String>,
}

/// Registers a one-time code that enrolls one machine under the caller's
/// account.
pub async fn create_enrollment_code(
    State(state): State<AppState>,
    SteppedUp(current): SteppedUp,
    Json(body): Json<EnrollmentRequest>,
) -> Result<Json<EnrollmentCode>, ApiError> {
    let invalid = || ApiError::bad_request("invalid enrollment code");
    let hash = BASE64.decode(&body.code_hash).map_err(|_| invalid())?;
    let binding = BASE64.decode(&body.fleet_binding).map_err(|_| invalid())?;
    if hash.len() != 32 || binding.len() != 32 {
        return Err(invalid());
    }
    if !api::email_verified(&state, current.account) {
        return Err(ApiError::Conflict("confirm your email address first: check your inbox".into()));
    }
    let owner_id = current.user.id;
    let (fleets, fleet, now) = (state.fleets.clone(), body.fleet, auth::now());
    let (id, into) = (fleet.clone(), Place::Fleet(body.into));
    let is_theirs = state
        .db
        .call(move |conn| {
            let (key, fleet) = (db::user_key(conn, owner_id)?, fleets.get(conn, &id)?);
            Ok(key.zip(fleet).is_some_and(|(key, fleet)| {
                let key = BASE64.encode(key.public_key);
                fleet.has(&into) && fleet.permissions(&key, &into, now).has(may::MACHINES_ADD)
            }))
        })
        .await?;
    if !is_theirs {
        return Err(ApiError::NotFound);
    }
    let (limits, limited, into) = (state.limits.clone(), state.settings.now(), fleet.clone());
    let room = state.db.call(move |conn| limits.room_for_machine(conn, &limited, &into)).await?;
    room.map_err(ApiError::Conflict)?;
    let expires_at = now + auth::ENROLLMENT_TTL.whole_seconds();
    state.db.call(move |conn| db::create_enrollment_code(conn, &hash, owner_id, (&fleet, &binding), now, expires_at)).await?;
    Ok(Json(EnrollmentCode { expires_at, relay_pin: state.relay_pin.clone() }))
}

#[derive(Deserialize)]
pub struct Rename {
    name: String,
}

pub async fn rename(
    State(state): State<AppState>,
    client: Client,
    SteppedUp(current): SteppedUp,
    Path(machine_id): Path<String>,
    Json(body): Json<Rename>,
) -> Result<StatusCode, ApiError> {
    let name = body.name.trim().to_owned();
    if name.is_empty() || name.chars().count() > MAX_NAME_LEN {
        return Err(ApiError::bad_request(format!("name must be 1 to {MAX_NAME_LEN} characters")));
    }
    let user_id = current.user.id;
    let (fleets, id, new_name) = (state.fleets.clone(), machine_id.clone(), name.clone());
    let owner_id = state
        .db
        .call(move |conn| {
            let machine = db::machine_for_user(conn, &fleets, &id, user_id, auth::now())?;
            let Some(machine) = machine.filter(|machine| machine.has_permission(may::RENAME)) else { return Ok(None) };
            db::rename_machine(conn, &id, &new_name)?;
            Ok(Some(machine.owner_id))
        })
        .await?
        .ok_or(ApiError::NotFound)?;
    state.registry.rename(&machine_id, &name);
    state.audit.record(
        Event::new(Kind::MachineRenamed)
            .by(user_id)
            .on(&machine_id, Some(name.clone()), owner_id)
            .client(&client)
            .details(Details::name(name)),
    );
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct Tags {
    tags: Vec<String>,
}

/// Without the blanks around and between, and each once, whatever its case.
fn tidy_tags(tags: &[String]) -> Result<Vec<String>, ApiError> {
    let mut tidy: Vec<String> = Vec::new();
    for tag in tags {
        let tag = tag.split_whitespace().collect::<Vec<_>>().join(" ");
        if tag.is_empty() || tag.chars().count() > MAX_TAG_LEN || tag.chars().any(char::is_control) {
            return Err(ApiError::bad_request(format!("a tag must be 1 to {MAX_TAG_LEN} characters")));
        }
        if !tidy.iter().any(|other| other.to_lowercase() == tag.to_lowercase()) {
            tidy.push(tag);
        }
    }
    if tidy.len() > MAX_TAGS {
        return Err(ApiError::bad_request(format!("a machine can have up to {MAX_TAGS} tags")));
    }
    Ok(tidy)
}

/// Sets the caller's own tags on a machine of theirs or shared with them.
/// They change nothing for anyone else, so they need no fresh second factor.
pub async fn tag(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(machine_id): Path<String>,
    Json(body): Json<Tags>,
) -> Result<StatusCode, ApiError> {
    let tags = tidy_tags(&body.tags)?;
    let (user_id, id, new) = (current.user.id, machine_id.clone(), tags.clone());
    let fleets = state.fleets.clone();
    if !state.db.call(move |conn| db::set_tags(conn, &fleets, &id, user_id, &new, auth::now())).await? {
        return Err(ApiError::NotFound);
    }
    state.registry.set_tags(user_id, &machine_id, &tags);
    Ok(StatusCode::NO_CONTENT)
}

/// Removes a machine the caller enrolled and didn't put in their fleet. From
/// there on it takes a change to the fleet.
pub async fn remove(
    State(state): State<AppState>,
    client: Client,
    SteppedUp(current): SteppedUp,
    Path(machine_id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let owner_id = current.user.id;
    let id = machine_id.clone();
    let name = state.db.call(move |conn| db::delete_new_machine(conn, &id, owner_id)).await?.ok_or(ApiError::NotFound)?;
    state.registry.remove_machine(&machine_id);
    let removed = Event::new(Kind::MachineRemoved).by(owner_id).on(&machine_id, Some(name), owner_id);
    state.audit.record(removed.client(&client));
    Ok(StatusCode::NO_CONTENT)
}

/// Has dashboards follow as access starts and ends by itself, cutting off
/// live viewers as when it's taken away. Sleeps until the next time that
/// happens, or until `shares_changed` says there may be an earlier one.
pub fn spawn_share_clock(state: AppState) {
    tokio::spawn(async move {
        // Dashboards opened before now know what it was then.
        let mut checked_until = auth::now();
        loop {
            let now = auth::now();
            if let Err(error) = follow_clock(&state, checked_until, now).await {
                error!(%error, "share clock: following what starts and ends failed");
            }
            checked_until = now;
            // At least a second, so a deadline within this second doesn't spin.
            let wait = state.fleets.next_due(now).map_or(3600, |deadline| (deadline - now).clamp(1, 3600));
            tokio::select! {
                () = tokio::time::sleep(Duration::from_secs(wait.unsigned_abs())) => {}
                () = state.shares_changed.notified() => {}
            }
        }
    });
}

async fn follow_clock(state: &AppState, after: i64, now: i64) -> Result<(), rusqlite::Error> {
    let due = state.fleets.due(after, now);
    let users = state.db.call(move |conn| db::users_with_keys(conn, due.iter().map(String::as_str))).await?;
    for user_id in users.into_values() {
        info!(user_id, "access started or ended");
        fleets::refresh(state, user_id).await?;
    }
    Ok(())
}

/// How long a viewer whose dashboard dropped has to come back before their
/// share for one visit counts as used: long enough for the dashboard to
/// reconnect and resume after a network blip.
const SINGLE_VIEW_GRACE: Duration = Duration::from_secs(60);

/// Uses up shares for one visit as it ends (see [`ViewEnded`]).
pub fn spawn_single_view_watch(state: AppState, mut ended: mpsc::UnboundedReceiver<ViewEnded>) {
    tokio::spawn(async move {
        while let Some(view) = ended.recv().await {
            let state = state.clone();
            tokio::spawn(async move {
                if !view.immediate {
                    tokio::time::sleep(SINGLE_VIEW_GRACE).await;
                    if state.registry.is_watching(view.user_id, &view.machine_id) {
                        return;
                    }
                }
                let (id, user_id) = (view.machine_id.clone(), view.user_id);
                let fleets = state.fleets.clone();
                let used = state.db.call(move |conn| {
                    let Some(key) = db::user_key(conn, user_id)? else { return Ok(false) };
                    fleets.left(conn, &BASE64.encode(key.public_key), &id, auth::now())
                });
                let followed = match used.await {
                    Ok(true) => {
                        info!(machine = %view.machine_id, user_id, "a share for one visit is used up");
                        fleets::refresh(&state, user_id).await
                    }
                    Ok(false) => Ok(()),
                    Err(error) => Err(error),
                };
                if let Err(error) = followed {
                    error!(%error, "using up a share for one visit failed");
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::limits;
    use crate::audit::tests::{current, test_state};
    use crate::fleets::tests::Home;

    /// A code is for a fleet where whoever makes it may add machines.
    #[tokio::test]
    async fn codes_are_for_those_who_may_add_machines_there() {
        let (mut state, _events) = test_state();
        let home = state.db.call(|conn| {
            let home = Home::new(conn, &[]);
            for id in ["paris", "lyon"] {
                home.change(conn, "add-fleet", &[("id", id), ("name", id), ("parent", "home")]);
            }
            let terms = [("id", "it"), ("name", "IT"), ("permissions", "machines.add"), ("covers", "fleet:paris")];
            home.change(conn, "group", &terms);
            let ana = BASE64.encode(home.key(2));
            let put = [("group", "it"), ("person", &*ana), ("address", "ana@example.com"), ("from", "-"), ("until", "-")];
            home.change(conn, "put", &put);
            Ok(home)
        });
        state.fleets = home.await.unwrap().fleets;
        let code = async |user: i64, into: &str| {
            let hash = BASE64.encode([u8::try_from(user).unwrap(); 32]);
            let (fleet, into) = ("home".to_owned(), into.to_owned());
            let body = EnrollmentRequest { code_hash: hash.clone(), fleet, into, fleet_binding: hash };
            create_enrollment_code(State(state.clone()), SteppedUp(current(user, false)), Json(body)).await.is_ok()
        };
        // Kim, whose fleet it is; Ana, in the group; and Sam, who isn't.
        assert_eq!((code(1, "home").await, code(1, "gone").await), (true, false));
        assert_eq!((code(2, "paris").await, code(2, "lyon").await, code(2, "home").await), (true, false, false));
        assert!(!code(3, "paris").await);
    }

    /// They count for whose fleet it is, whoever adds them.
    #[tokio::test]
    async fn no_code_for_more_machines_than_an_account_may_have() {
        let (mut state, _events) = test_state();
        let home = state.db.call(|conn| Ok(Home::new(conn, &["m1", "m2"])));
        state.fleets = home.await.unwrap().fleets;
        let code = async |state: &AppState| {
            let hash = BASE64.encode(auth::token_hash(&auth::random_token()));
            let (fleet, into) = ("home".to_owned(), "home".to_owned());
            let body = EnrollmentRequest { code_hash: hash.clone(), fleet, into, fleet_binding: hash };
            create_enrollment_code(State(state.clone()), SteppedUp(current(1, false)), Json(body)).await
        };
        // Two codes made while there's room for one: the second machine is late.
        state.settings = std::sync::Arc::new(crate::settings::Settings::of(&[(limits::MACHINES, "3")]));
        let codes = [[1_u8; 32], [2; 32]];
        for hash in codes {
            let (fleet, into) = ("home".to_owned(), "home".to_owned());
            let body = EnrollmentRequest { code_hash: BASE64.encode(hash), fleet, into, fleet_binding: BASE64.encode(hash) };
            let _ = create_enrollment_code(State(state.clone()), SteppedUp(current(1, false)), Json(body)).await.unwrap();
        }
        let (limits, now) = (state.limits.clone(), state.settings.now());
        let enrolled = state.db.call(move |conn| {
            let enroll = |hash: &[u8; 32]| {
                let id = format!("late-{}", hash[0]);
                let machine = db::NewMachine {
                    code_hash: Some(hash),
                    public_id: &id,
                    hostname: &id,
                    public_key: hash,
                    key_storage: "software",
                    binding: Some(hash),
                    features: None,
                };
                limits.enroll(conn, &now, &machine, auth::now()).unwrap().is_some_and(|enrolled| enrolled.is_some())
            };
            let enrolled = codes.each_ref().map(enroll);
            conn.execute("DELETE FROM machines WHERE public_id = 'late-1'", [])?;
            // The code is still good, once there's room.
            Ok((enrolled, enroll(&codes[1]), conn.execute("DELETE FROM machines WHERE public_id = 'late-2'", [])?))
        });
        assert_eq!(enrolled.await.unwrap(), ([true, false], true, 1));

        for (most, fits) in [("0", true), ("3", true), ("2", false), ("1", false)] {
            state.settings = std::sync::Arc::new(crate::settings::Settings::of(&[(limits::MACHINES, most)]));
            assert_eq!(code(&state).await.is_ok(), fits, "{most}");
        }
        let refused = code(&state).await;
        assert!(matches!(refused, Err(ApiError::Conflict(why)) if why.contains("has 2 machines") && why.contains("allows an account 1")));
        // Unless this one may.
        let own = [(limits::MACHINES.to_owned(), Some("5".to_owned()))].into();
        limits::change(&state, crate::admin::Actor::Terminal, 1, own).await.unwrap();
        assert!(code(&state).await.is_ok());
    }

    #[test]
    fn tags_are_tidied() {
        let tidy = |tags: &[&str]| tidy_tags(&tags.iter().map(|&tag| tag.to_owned()).collect::<Vec<_>>()).ok();
        assert_eq!(tidy(&["  Work ", "work", "Living   room"]).unwrap(), ["Work", "Living room"]);
        assert_eq!(tidy(&[]).unwrap(), Vec::<String>::new());
        assert!(tidy(&[" "]).is_none());
        assert!(tidy(&["a\u{7}b"]).is_none());
        assert!(tidy(&[&"é".repeat(MAX_TAG_LEN)]).is_some());
        assert!(tidy(&[&"é".repeat(MAX_TAG_LEN + 1)]).is_none());
        let many: Vec<String> = (0..=MAX_TAGS).map(|n| n.to_string()).collect();
        assert!(tidy_tags(&many).is_err());
        assert!(tidy_tags(&many[1..]).is_ok());
    }
}
