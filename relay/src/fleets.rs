//! Each top fleet's list of changes, which says who may do what on its
//! machines (client/src/fleet.rs). People sign them on their own devices and
//! machines check them again: the relay keeps the lists, hands them out, and
//! refuses what nobody would take.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, PoisonError};

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use hawk_client::fleet::{Fleet, Kind, Permissions, Place, Refused};
use hawk_client::statement::Signed;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::auth::{self, CurrentUser, SteppedUp};
use crate::db;
use crate::error::ApiError;

/// How far ahead of the relay's clock whoever signs may be. No further: the
/// next change can't be from before.
const AHEAD: i64 = 5 * 60;
/// Those who read a list go through all of it.
const MAX_CHANGES: u64 = 20_000;

/// The fleets as of their newest change, so that a list isn't gone through
/// again each time. Used with the database at hand, which has one user at a
/// time: the two don't come apart.
#[derive(Clone, Default)]
pub struct Fleets(Arc<Mutex<HashMap<String, Arc<Fleet>>>>);

/// Why a change isn't kept.
#[derive(Debug, PartialEq, Eq)]
pub enum Problem {
    /// There's no such fleet, as far as they may know.
    Missing,
    /// It's signed by somebody else than whoever sends it.
    NotTheirs,
    /// They have a fleet already.
    Another,
    Ahead,
    Full,
    Refused(Refused),
}

impl From<Problem> for ApiError {
    fn from(problem: Problem) -> Self {
        match problem {
            Problem::Missing => Self::NotFound,
            Problem::NotTheirs => Self::bad_request("it isn't signed with your account's key"),
            Problem::Another => Self::Conflict("you have a fleet already".into()),
            Problem::Ahead => Self::bad_request("this device's clock is ahead: set it right and try again"),
            Problem::Full => Self::bad_request("this fleet has had as many changes as it can"),
            Problem::Refused(Refused::Order) => Self::Conflict("the fleet was changed meanwhile".into()),
            Problem::Refused(Refused::NotAllowed) => Self::Forbidden,
            Problem::Refused(Refused::Unfit) => {
                Self::bad_request("it's about something that isn't there any more, or is there already")
            }
            Problem::Refused(Refused::Unknown) => Self::bad_request("update the relay first: it doesn't know this change"),
            Problem::Refused(Refused::Malformed | Refused::Signature) => Self::bad_request("invalid change"),
        }
    }
}

/// What someone may do on a machine, right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Access {
    pub fleet: String,
    pub owner: bool,
    pub permissions: Permissions,
    /// When the last of it ends; None if it doesn't.
    pub until: Option<i64>,
    /// All of it ends when they leave.
    pub once: bool,
}

/// Whoever sends a change.
pub struct Sender {
    /// Base64.
    pub key: String,
    pub email: String,
}

type Kept = rusqlite::Result<Result<Arc<Fleet>, Problem>>;

impl Fleets {
    /// None if there's no such fleet.
    pub fn get(&self, conn: &Connection, id: &str) -> rusqlite::Result<Option<Arc<Fleet>>> {
        if let Some(fleet) = self.cached().get(id) {
            return Ok(Some(Arc::clone(fleet)));
        }
        let (fleet, refused) = Fleet::read(&changes(conn, id, 0)?);
        if let Some(why) = refused {
            tracing::error!(fleet = id, %why, "relay: a kept change doesn't hold; what follows it is ignored");
        }
        let Some(fleet) = fleet.map(Arc::new) else { return Ok(None) };
        self.cached().insert(id.to_owned(), Arc::clone(&fleet));
        Ok(Some(fleet))
    }

    /// Keeps a new fleet, of whoever signed its first change.
    pub fn create(&self, conn: &Connection, sender: &Sender, first: &Signed, now: i64) -> Kept {
        let fleet = match Fleet::start(first) {
            Ok(fleet) => fleet,
            Err(why) => return Ok(Err(Problem::Refused(why))),
        };
        if fleet.owner != sender.key || fleet.owner_address != sender.email {
            return Ok(Err(Problem::NotTheirs));
        }
        if fleet.time > now + AHEAD {
            return Ok(Err(Problem::Ahead));
        }
        let taken = conn
            .query_row("SELECT 1 FROM fleets WHERE id = ?1 OR owner_key = ?2", params![fleet.id, fleet.owner], |_| Ok(()))
            .optional()?;
        if taken.is_some() {
            return Ok(Err(Problem::Another));
        }
        let tx = conn.unchecked_transaction()?;
        tx.execute("INSERT INTO fleets (id, owner_key) VALUES (?1, ?2)", params![fleet.id, fleet.owner])?;
        keep(&tx, &fleet, first)?;
        tx.commit()?;
        Ok(Ok(self.remember(fleet)))
    }

    /// Keeps the next change of a fleet, if whoever signed it may make it.
    pub fn add(&self, conn: &Connection, sender: &Sender, id: &str, change: &Signed, now: i64) -> Kept {
        let Some(fleet) = self.get(conn, id)?.filter(|fleet| people(fleet).contains(sender.key.as_str())) else {
            return Ok(Err(Problem::Missing));
        };
        if fleet.number >= MAX_CHANGES {
            return Ok(Err(Problem::Full));
        }
        let by = hawk_client::statement::parse(&change.statement, "hawk-fleet-v1")
            .and_then(|fields| fields.get("by").map(|by| *by == sender.key));
        if by == Some(false) {
            return Ok(Err(Problem::NotTheirs));
        }
        let mut fleet = Fleet::clone(&fleet);
        if let Err(why) = fleet.add(change) {
            return Ok(Err(Problem::Refused(why)));
        }
        if fleet.time > now + AHEAD {
            return Ok(Err(Problem::Ahead));
        }
        let tx = conn.unchecked_transaction()?;
        keep(&tx, &fleet, change)?;
        tx.commit()?;
        Ok(Ok(self.remember(fleet)))
    }

    /// The machines this person (their key, base64) has any access to, by id.
    pub fn access(&self, conn: &Connection, person: &str, now: i64) -> rusqlite::Result<HashMap<String, Access>> {
        let mut all = HashMap::new();
        for id in ids_for(conn, person)? {
            let Some(fleet) = self.get(conn, &id)? else { continue };
            let used = used(conn, &id)?;
            all.extend(fleet.machines.keys().filter_map(|machine| {
                Some((machine.clone(), access(&fleet, person, machine, now, &used)?))
            }));
        }
        Ok(all)
    }

    /// They left: the shares that were for this visit had it. Whether there
    /// were any.
    pub fn left(&self, conn: &Connection, person: &str, machine: &str, now: i64) -> rusqlite::Result<bool> {
        let place = Place::Machine(machine.to_owned());
        let mut any = false;
        for id in ids_for(conn, person)? {
            let Some(fleet) = self.get(conn, &id)? else { continue };
            for (share, group, _) in fleet.through(person, &place, now, &used(conn, &id)?) {
                if let Kind::Share { once: Some(once) } = group.kind {
                    conn.execute(
                        "INSERT INTO fleet_used (fleet_id, share, once) VALUES (?1, ?2, ?3)",
                        params![id, share, sql(once)],
                    )?;
                    any = true;
                }
            }
        }
        Ok(any)
    }

    fn remember(&self, fleet: Fleet) -> Arc<Fleet> {
        let fleet = Arc::new(fleet);
        self.cached().insert(fleet.id.clone(), Arc::clone(&fleet));
        fleet
    }

    fn cached(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<Fleet>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// None if they have none.
fn access(fleet: &Fleet, person: &str, machine: &str, now: i64, used: &BTreeSet<(String, u64)>) -> Option<Access> {
    let fleet_id = fleet.id.clone();
    if person == fleet.owner {
        let permissions = Permissions::everything();
        return Some(Access { fleet: fleet_id, owner: true, permissions, until: None, once: false });
    }
    let place = Place::Machine(machine.to_owned());
    let through: Vec<_> = fleet.through(person, &place, now, used).collect();
    let ends: Option<Vec<i64>> = through.iter().map(|(_, _, member)| member.until).collect();
    (!through.is_empty()).then(|| Access {
        fleet: fleet_id,
        owner: false,
        permissions: through.iter().map(|(_, group, _)| &group.permissions).collect(),
        until: ends.and_then(|ends| ends.into_iter().max()),
        once: through.iter().all(|(_, group, _)| matches!(group.kind, Kind::Share { once: Some(_) })),
    })
}

/// The shares for one visit that had it.
fn used(conn: &Connection, id: &str) -> rusqlite::Result<BTreeSet<(String, u64)>> {
    conn.prepare_cached("SELECT share, once FROM fleet_used WHERE fleet_id = ?1")?
        .query_map([id], |row| Ok((row.get(0)?, row.get::<_, i64>(1)?.unsigned_abs())))?
        .collect()
}

/// The keys of everyone it's about, its owner's too.
fn people(fleet: &Fleet) -> BTreeSet<&str> {
    let members = fleet.groups.values().flat_map(|group| group.people.keys());
    members.chain([&fleet.owner]).map(String::as_str).collect()
}

/// `change` is what made `fleet` what it is.
fn keep(conn: &Connection, fleet: &Fleet, change: &Signed) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO fleet_changes (fleet_id, number, statement, signature) VALUES (?1, ?2, ?3, ?4)",
        params![fleet.id, sql(fleet.number), change.statement, change.signature],
    )?;
    let known: BTreeSet<String> = conn
        .prepare_cached("SELECT person FROM fleet_people WHERE fleet_id = ?1")?
        .query_map([&fleet.id], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    let now = people(fleet);
    for gone in known.iter().filter(|person| !now.contains(person.as_str())) {
        conn.execute("DELETE FROM fleet_people WHERE fleet_id = ?1 AND person = ?2", params![fleet.id, gone])?;
    }
    for new in now.into_iter().filter(|person| !known.contains(*person)) {
        conn.execute("INSERT INTO fleet_people (fleet_id, person) VALUES (?1, ?2)", params![fleet.id, new])?;
    }
    Ok(())
}

/// SQLite has no unsigned numbers.
fn sql(number: u64) -> i64 {
    i64::try_from(number).unwrap_or(i64::MAX)
}

/// Those after the first `after`, in order.
fn changes(conn: &Connection, id: &str, after: u64) -> rusqlite::Result<Vec<Signed>> {
    conn.prepare_cached(
        "SELECT statement, signature FROM fleet_changes WHERE fleet_id = ?1 AND number > ?2 ORDER BY number",
    )?
    .query_map(params![id, sql(after)], |row| Ok(Signed { statement: row.get(0)?, signature: row.get(1)? }))?
    .collect()
}

/// The fleets that are about this person.
fn ids_for(conn: &Connection, person: &str) -> rusqlite::Result<Vec<String>> {
    conn.prepare_cached("SELECT fleet_id FROM fleet_people WHERE person = ?1 ORDER BY fleet_id")?
        .query_map([person], |row| row.get(0))?
        .collect()
}

async fn sender(state: &AppState, current: &CurrentUser) -> Result<Sender, ApiError> {
    let user_id = current.user.id;
    let key = state.db.call(move |conn| db::user_key(conn, user_id)).await?;
    let key = key.ok_or_else(|| ApiError::Conflict("set up your account's key first: log out and in again".into()))?;
    Ok(Sender { key: BASE64.encode(key.public_key), email: current.user.email.clone() })
}

#[derive(Serialize)]
pub struct FleetView {
    id: String,
    /// Of its newest change.
    number: u64,
}

impl From<&Fleet> for FleetView {
    fn from(fleet: &Fleet) -> Self {
        Self { id: fleet.id.clone(), number: fleet.number }
    }
}

/// The caller's own, and those they have access to something in.
pub async fn list(State(state): State<AppState>, current: CurrentUser) -> Result<Json<Vec<FleetView>>, ApiError> {
    let sender = sender(&state, &current).await?;
    let fleets = state.fleets.clone();
    let mine = state
        .db
        .call(move |conn| {
            let mut mine = Vec::new();
            for id in ids_for(conn, &sender.key)? {
                mine.extend(fleets.get(conn, &id)?.map(|fleet| FleetView::from(&*fleet)));
            }
            Ok(mine)
        })
        .await?;
    Ok(Json(mine))
}

/// An account's device does this by itself, so it takes no fresh factor:
/// there's nothing in a new fleet to reach.
pub async fn create(
    State(state): State<AppState>,
    current: CurrentUser,
    Json(first): Json<Signed>,
) -> Result<Json<FleetView>, ApiError> {
    let sender = sender(&state, &current).await?;
    let fleets = state.fleets.clone();
    let fleet = state.db.call(move |conn| fleets.create(conn, &sender, &first, auth::now())).await??;
    Ok(Json(FleetView::from(&*fleet)))
}

#[derive(Deserialize)]
pub struct After {
    #[serde(default)]
    after: u64,
}

pub async fn read(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<String>,
    Query(from): Query<After>,
) -> Result<Json<Vec<Signed>>, ApiError> {
    let sender = sender(&state, &current).await?;
    let found = state
        .db
        .call(move |conn| {
            let theirs = ids_for(conn, &sender.key)?.contains(&id);
            theirs.then(|| changes(conn, &id, from.after)).transpose()
        })
        .await?;
    found.map(Json).ok_or(ApiError::NotFound)
}

pub async fn change(
    State(state): State<AppState>,
    SteppedUp(current): SteppedUp,
    Path(id): Path<String>,
    Json(change): Json<Signed>,
) -> Result<StatusCode, ApiError> {
    let sender = sender(&state, &current).await?;
    let fleets = state.fleets.clone();
    state.db.call(move |conn| fleets.add(conn, &sender, &id, &change, auth::now())).await??;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use hawk_client::account::Identity;
    use hawk_client::crypto::to_base64;
    use hawk_client::fleet;

    use super::*;

    const NOW: i64 = 1_000_000;

    struct Person {
        identity: Identity,
        sender: Sender,
    }

    fn person(email: &str) -> Person {
        let identity = Identity::generate();
        let key = to_base64(identity.public_key());
        Person { identity, sender: Sender { key, email: email.into() } }
    }

    impl Person {
        fn first(&self, id: &str, now: i64) -> Signed {
            self.identity.sign(fleet::create(id, &self.sender.key, &self.sender.email, "Home", now))
        }

        fn next(&self, fleet: &Fleet, now: i64, kind: &str, fields: &[(&str, &str)]) -> Signed {
            self.identity.sign(fleet.next(&self.sender.key, now, kind, fields))
        }

        fn share(&self, fleet: &Fleet, with: &Person, permissions: &str) -> Signed {
            self.share_until(fleet, with, permissions, "-", "0")
        }

        fn share_until(&self, fleet: &Fleet, with: &Person, permissions: &str, until: &str, once: &str) -> Signed {
            let machine = &fleet.machines["m1"].key;
            self.next(fleet, NOW, "share", &[
                ("id", "s1"),
                ("machine", "m1"),
                ("key", machine),
                ("person", &with.sender.key),
                ("address", &with.sender.email),
                ("permissions", permissions),
                ("from", "-"),
                ("until", until),
                ("once", once),
            ])
        }
    }

    /// Runs `test` on an empty database.
    async fn with_db(test: impl FnOnce(&Connection, &Fleets) + Send + 'static) {
        let db = db::Db::open_in_memory();
        db.call(move |conn| {
            test(conn, &Fleets::default());
            Ok(())
        })
        .await
        .unwrap();
    }

    /// Kim's, with one machine.
    fn home(conn: &Connection, fleets: &Fleets, kim: &Person) -> Arc<Fleet> {
        let fleet = fleets.create(conn, &kim.sender, &kim.first("home", NOW), NOW).unwrap().unwrap();
        let machine = to_base64(Identity::generate().public_key());
        let add = kim.next(&fleet, NOW, "add-machine", &[("id", "m1"), ("key", &machine), ("into", "home")]);
        fleets.add(conn, &kim.sender, "home", &add, NOW).unwrap().unwrap()
    }

    #[tokio::test]
    async fn a_list_is_kept_and_read_back() {
        with_db(|conn, fleets| {
            let (kim, ana) = (person("kim@example.com"), person("ana@example.com"));
            let fleet = home(conn, fleets, &kim);
            assert_eq!(ids_for(conn, &ana.sender.key).unwrap(), Vec::<String>::new());

            let shared = fleets.add(conn, &kim.sender, "home", &kim.share(&fleet, &ana, "screen.watch"), NOW);
            let shared = shared.unwrap().unwrap();
            assert_eq!(ids_for(conn, &ana.sender.key).unwrap(), ["home"]);
            assert_eq!(changes(conn, "home", 0).unwrap().len(), 3);
            assert_eq!(changes(conn, "home", 2).unwrap().len(), 1);
            // As it is after a restart.
            assert_eq!(Fleets::default().get(conn, "home").unwrap().unwrap(), shared);

            let gone = kim.next(&shared, NOW, "remove-group", &[("id", "s1")]);
            fleets.add(conn, &kim.sender, "home", &gone, NOW).unwrap().unwrap();
            assert_eq!(ids_for(conn, &ana.sender.key).unwrap(), Vec::<String>::new());
            assert_eq!(ids_for(conn, &kim.sender.key).unwrap(), ["home"]);
        })
        .await;
    }

    #[tokio::test]
    async fn access_ends_when_it_was_said_to() {
        with_db(|conn, fleets| {
            let (kim, ana) = (person("kim@example.com"), person("ana@example.com"));
            let fleet = home(conn, fleets, &kim);
            let reaches = |who: &Person, now| fleets.access(conn, &who.sender.key, now).unwrap().remove("m1");
            assert!(reaches(&kim, NOW).is_some_and(|access| access.owner && access.permissions.has("files.get")));
            assert_eq!(reaches(&ana, NOW), None);

            let until = (NOW + 60).to_string();
            let share = kim.share_until(&fleet, &ana, "screen.watch", &until, "0");
            let fleet = fleets.add(conn, &kim.sender, "home", &share, NOW).unwrap().unwrap();
            let access = reaches(&ana, NOW).unwrap();
            assert!(access.permissions.has("screen.watch") && !access.permissions.has("files.get"));
            assert_eq!((access.owner, access.until, access.once), (false, Some(NOW + 60), false));
            assert_eq!(reaches(&ana, NOW + 60), None);
            assert!(!fleets.left(conn, &ana.sender.key, "m1", NOW).unwrap(), "it isn't for one visit");
            assert!(reaches(&ana, NOW).is_some());

            let share = kim.share_until(&fleet, &ana, "screen.watch", "-", "1");
            let fleet = fleets.add(conn, &kim.sender, "home", &share, NOW).unwrap().unwrap();
            assert!(reaches(&ana, NOW).unwrap().once);
            assert!(fleets.left(conn, &ana.sender.key, "m1", NOW).unwrap());
            assert_eq!(reaches(&ana, NOW), None);
            assert!(!fleets.left(conn, &ana.sender.key, "m1", NOW).unwrap(), "only once");
            let share = kim.share_until(&fleet, &ana, "screen.watch", "-", "1");
            fleets.add(conn, &kim.sender, "home", &share, NOW).unwrap().unwrap();
            assert!(reaches(&ana, NOW).is_some(), "given again");
        })
        .await;
    }

    #[tokio::test]
    async fn what_nobody_would_take_isnt_kept() {
        with_db(|conn, fleets| {
            let (kim, ana) = (person("kim@example.com"), person("ana@example.com"));
            let refused = |kept: Kept| kept.unwrap().unwrap_err();
            let first = kim.first("home", NOW);
            assert_eq!(refused(fleets.create(conn, &ana.sender, &first, NOW)), Problem::NotTheirs);
            assert_eq!(refused(fleets.create(conn, &kim.sender, &first, NOW - AHEAD - 1)), Problem::Ahead);
            let fleet = home(conn, fleets, &kim);
            assert_eq!(refused(fleets.create(conn, &kim.sender, &kim.first("two", NOW), NOW)), Problem::Another);
            // Someone else's, under a name that's taken.
            assert_eq!(refused(fleets.create(conn, &ana.sender, &ana.first("home", NOW), NOW)), Problem::Another);

            let share = kim.share(&fleet, &ana, "screen.watch");
            // To a stranger it isn't there.
            assert_eq!(refused(fleets.add(conn, &ana.sender, "home", &share, NOW)), Problem::Missing);
            assert_eq!(refused(fleets.add(conn, &kim.sender, "none", &share, NOW)), Problem::Missing);
            let fleet = fleets.add(conn, &kim.sender, "home", &share, NOW).unwrap().unwrap();
            // Again, or as someone who is in it by now.
            assert_eq!(refused(fleets.add(conn, &kim.sender, "home", &share, NOW)), Problem::Refused(Refused::Order));
            let rename = |who: &Person, now| who.next(&fleet, now, "rename-fleet", &[("id", "home"), ("name", "Mine")]);
            assert_eq!(refused(fleets.add(conn, &ana.sender, "home", &rename(&kim, NOW), NOW)), Problem::NotTheirs);
            assert_eq!(
                refused(fleets.add(conn, &ana.sender, "home", &rename(&ana, NOW), NOW)),
                Problem::Refused(Refused::NotAllowed)
            );
            assert_eq!(
                refused(fleets.add(conn, &kim.sender, "home", &rename(&kim, NOW + AHEAD + 1), NOW)),
                Problem::Ahead
            );

            // None of it left anything behind.
            assert_eq!(changes(conn, "home", 0).unwrap().len(), 3);
            assert_eq!(fleets.get(conn, "home").unwrap().unwrap(), fleet);
        })
        .await;
    }
}
