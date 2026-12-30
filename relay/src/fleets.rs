//! Each top fleet's list of changes, which says who may do what on its
//! machines (client/src/fleet.rs). People sign them on their own devices and
//! machines check them again: the relay keeps the lists, hands them out, and
//! refuses what nobody would take.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex, PoisonError};

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use hawk_client::fleet::{Fleet, Group, Kind, Own, Permissions, Place, Refused};
use hawk_client::may;
use hawk_client::statement::Signed;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::api;
use crate::audit::{Client, Details, Event, Kind as Audited};
use crate::auth::{self, CurrentUser, SteppedUp};
use crate::db;
use crate::error::ApiError;
use crate::fleet_notices::{self, Notice};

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
    /// They'd have more machines than an account may.
    NoRoom(String),
    /// They have a fleet already.
    Another,
    Ahead,
    /// A proposal from before now, whose wait would be over early.
    Behind,
    Full,
    Refused(Refused),
}

impl From<Problem> for ApiError {
    fn from(problem: Problem) -> Self {
        match problem {
            Problem::Missing => Self::NotFound,
            Problem::NotTheirs => Self::bad_request("it isn't signed with your account's key"),
            Problem::NoRoom(why) => Self::Conflict(why),
            Problem::Another => Self::Conflict("you have a fleet already".into()),
            Problem::Ahead => Self::bad_request("this device's clock is ahead: set it right and try again"),
            Problem::Behind => Self::bad_request("this device's clock is behind: set it right and try again"),
            Problem::Full => Self::bad_request("this fleet has had as many changes as it can"),
            Problem::Refused(Refused::Order) => Self::Conflict("the fleet was changed meanwhile".into()),
            Problem::Refused(Refused::NotAllowed) => Self::Forbidden,
            Problem::Refused(Refused::SecondPerson) => Self::bad_request("it takes a second person: propose it"),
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
    /// What gives it to them, as the log says it: `owner`, `share`, or the
    /// names of their groups.
    pub through: String,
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

/// A machine that adds itself.
pub struct Joining<'a> {
    /// The enrolment key's public half (base64).
    pub with: &'a str,
    /// What the relay calls the machine, and its key (base64).
    pub id: &'a str,
    pub key: &'a str,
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
    /// Gives back what the fleet is by it.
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
        if fleet.proposals.contains_key(&fleet.number) && fleet.time < now - AHEAD {
            return Ok(Err(Problem::Behind));
        }
        let tx = conn.unchecked_transaction()?;
        keep(&tx, &fleet, change)?;
        tx.commit()?;
        Ok(Ok(self.remember(fleet)))
    }

    /// The same for a machine that adds itself. `insert` puts it among the
    /// relay's machines, in the same transaction.
    pub fn join(
        &self,
        conn: &Connection,
        joining: &Joining,
        id: &str,
        change: &Signed,
        now: i64,
        insert: impl FnOnce() -> rusqlite::Result<()>,
    ) -> Kept {
        let Some(fleet) = self.get(conn, id)? else { return Ok(Err(Problem::Missing)) };
        if fleet.number >= MAX_CHANGES {
            return Ok(Err(Problem::Full));
        }
        let fields = hawk_client::statement::parse(&change.statement, "hawk-fleet-v1").unwrap_or_default();
        let wanted = [("change", "add-machine"), ("by", joining.with), ("id", joining.id), ("key", joining.key)];
        if wanted.iter().any(|(name, value)| fields.get(name) != Some(value)) {
            return Ok(Err(Problem::NotTheirs));
        }
        let mut fleet = Fleet::clone(&fleet);
        if let Err(why) = fleet.add(change) {
            return Ok(Err(Problem::Refused(why)));
        }
        // Whoever has the key signs whatever time they like, so one that's over
        // could go on.
        if fleet.time > now + AHEAD {
            return Ok(Err(Problem::Ahead));
        }
        if fleet.time < now - AHEAD {
            return Ok(Err(Problem::Behind));
        }
        let tx = conn.unchecked_transaction()?;
        insert()?;
        keep(&tx, &fleet, change)?;
        tx.commit()?;
        Ok(Ok(self.remember(fleet)))
    }

    /// The fleets that are about this person (their key, base64).
    pub fn of(&self, conn: &Connection, person: &str) -> rusqlite::Result<Vec<Membership>> {
        let mut all = Vec::new();
        for id in ids_for(conn, person)? {
            if let Some(fleet) = self.get(conn, &id)? {
                all.push(Membership { used: used(conn, &id)?, person: person.to_owned(), fleet });
            }
        }
        Ok(all)
    }

    /// Everyone whose access starts or ends after `after`, until `now`, in the
    /// fleets of those who were here since the relay started.
    pub fn due(&self, after: i64, now: i64) -> BTreeSet<String> {
        let due = |time: Option<i64>| time.is_some_and(|time| after < time && time <= now);
        let cached = self.cached();
        let groups = cached.values().flat_map(|fleet| fleet.groups.values());
        let members = groups.flat_map(|group| &group.people);
        members.filter(|(_, member)| due(member.from) || due(member.until)).map(|(person, _)| person.clone()).collect()
    }

    /// When the next one does.
    pub fn next_due(&self, now: i64) -> Option<i64> {
        let cached = self.cached();
        let groups = cached.values().flat_map(|fleet| fleet.groups.values());
        let times = groups.flat_map(|group| group.people.values()).flat_map(|member| [member.from, member.until]);
        times.flatten().filter(|time| *time > now).min()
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

/// A person in a fleet.
pub struct Membership {
    fleet: Arc<Fleet>,
    person: String,
    used: BTreeSet<(String, u64)>,
}

impl Membership {
    pub fn id(&self) -> &str {
        &self.fleet.id
    }

    pub fn has(&self, machine: &str) -> bool {
        self.fleet.machines.contains_key(machine)
    }

    /// Whatever they may do on it. None if that's nothing, or if the fleet's
    /// machine has another key (base64).
    pub fn access(&self, machine: &str, key: &str, now: i64) -> Option<Access> {
        let Self { fleet, person, used } = self;
        fleet.machines.get(machine).filter(|listed| listed.key == key)?;
        if *person == fleet.owner {
            return Some(Access {
                fleet: fleet.id.clone(),
                owner: true,
                through: "owner".into(),
                permissions: Permissions::everything(),
                until: None,
                once: false,
            });
        }
        let place = Place::Machine(machine.to_owned());
        let through: Vec<_> = fleet.through(person, &place, now, used).collect();
        let ends: Option<Vec<i64>> = through.iter().map(|(_, _, member)| member.until).collect();
        let name = |group: &Group| match &group.kind {
            Kind::Group { name } => name.clone(),
            Kind::Share { .. } => "share".into(),
        };
        (!through.is_empty()).then(|| Access {
            fleet: fleet.id.clone(),
            owner: false,
            through: through.iter().map(|(_, group, _)| name(group)).collect::<BTreeSet<_>>().into_iter().collect::<Vec<_>>().join(", "),
            permissions: through.iter().map(|(_, group, _)| &group.permissions).collect(),
            until: ends.and_then(|ends| ends.into_iter().max()),
            once: through.iter().all(|(_, group, _)| matches!(group.kind, Kind::Share { once: Some(_) })),
        })
    }
}

/// The shares for one visit that had it.
fn used(conn: &Connection, id: &str) -> rusqlite::Result<BTreeSet<(String, u64)>> {
    conn.prepare_cached("SELECT share, once FROM fleet_used WHERE fleet_id = ?1")?
        .query_map([id], |row| Ok((row.get(0)?, row.get::<_, i64>(1)?.unsigned_abs())))?
        .collect()
}

/// The keys of everyone it's about, its owner's too, and of who may be the
/// next.
pub fn people(fleet: &Fleet) -> BTreeSet<&str> {
    let members = fleet.groups.values().flat_map(|group| group.people.keys());
    let next = fleet.offer.as_ref().map(|offer| &offer.to);
    members.chain([&fleet.owner]).chain(next).map(String::as_str).collect()
}

/// `change` is what made `fleet` what it is.
fn keep(conn: &Connection, fleet: &Fleet, change: &Signed) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO fleet_changes (fleet_id, number, statement, signature) VALUES (?1, ?2, ?3, ?4)",
        params![fleet.id, sql(fleet.number), change.statement, change.signature],
    )?;
    conn.execute("UPDATE fleets SET owner_key = ?2 WHERE id = ?1 AND owner_key <> ?2", params![fleet.id, fleet.owner])?;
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
pub fn changes(conn: &Connection, id: &str, after: u64) -> rusqlite::Result<Vec<Signed>> {
    conn.prepare_cached(
        "SELECT statement, signature FROM fleet_changes WHERE fleet_id = ?1 AND number > ?2 ORDER BY number",
    )?
    .query_map(params![id, sql(after)], |row| Ok(Signed { statement: row.get(0)?, signature: row.get(1)? }))?
    .collect()
}

/// Those of a machine's fleet after the first `after`.
pub fn changes_for_machine(conn: &Connection, machine: &str, after: u64) -> rusqlite::Result<Vec<Signed>> {
    let fleet: Option<String> = conn
        .query_row("SELECT fleet_id FROM machines WHERE public_id = ?1", [machine], |row| row.get(0))
        .optional()?
        .flatten();
    fleet.map_or_else(|| Ok(Vec::new()), |fleet| changes(conn, &fleet, after))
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
    /// The caller owns it.
    mine: bool,
    /// The shares for one visit that had it, on machines they may share.
    used: Vec<String>,
}

impl FleetView {
    fn new(fleet: &Fleet, person: &str, used: BTreeSet<(String, u64)>) -> Self {
        let mine = fleet.owner == person;
        let may_share = |place: &Place| fleet.permissions(person, place, auth::now()).has(may::SHARE);
        let is_used = |share: &String, once: u64| {
            fleet.groups.get(share).is_some_and(|group| {
                matches!(group.kind, Kind::Share { once: Some(now) } if now == once) && group.covers.iter().all(may_share)
            })
        };
        let used = used.into_iter().filter(|(share, once)| is_used(share, *once)).map(|(share, _)| share).collect();
        Self { id: fleet.id.clone(), number: fleet.number, mine, used }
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
                if let Some(fleet) = fleets.get(conn, &id)? {
                    mine.push(FleetView::new(&fleet, &sender.key, used(conn, &id)?));
                }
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
    Ok(Json(FleetView::new(&fleet, &fleet.owner, BTreeSet::new())))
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
    client: Client,
    SteppedUp(current): SteppedUp,
    Path(id): Path<String>,
    Json(change): Json<Signed>,
) -> Result<StatusCode, ApiError> {
    let sender = sender(&state, &current).await?;
    let (fleets, signed, by_email) = (state.fleets.clone(), change.clone(), sender.email.clone());
    let (limits, limited, user_id) = (state.limits.clone(), state.settings.now(), current.user.id);
    let fields = hawk_client::statement::parse(&change.statement, "hawk-fleet-v1").unwrap_or_default();
    let takes_over = fields.get("change") == Some(&"take-over");
    if fields.get("change") == Some(&"add-key") && !api::email_verified(&state, current.account) {
        return Err(ApiError::Conflict("confirm your email address first: check your inbox".into()));
    }
    let done = state
        .db
        .call(move |conn| {
            let before = fleets.get(conn, &id)?;
            if takes_over && let Err(full) = limits.room_for_fleet(conn, &limited, (user_id, &sender.key), &id)? {
                return Ok(Err(Problem::NoRoom(full)));
            }
            let after = match fleets.add(conn, &sender, &id, &signed, auth::now())? {
                Ok(after) => after,
                Err(problem) => return Ok(Err(problem)),
            };
            let gone = db::follow_fleet(conn, &id, &after.owner, |machine| after.machines.contains_key(machine))?;
            let before = before.unwrap_or_else(|| Arc::clone(&after));
            if before.owner != after.owner {
                db::hand_over(conn, &id, &after.owner)?;
            }
            let users = db::users_with_keys(conn, people(&before).union(&people(&after)).copied())?;
            let mut events = events(conn, &before, &after, &users)?;
            events.extend(proposal_events(conn, &before, &after, &signed, &users)?);
            let mut notices = fleet_notices::loosened(conn, &before, &after, &by_email)?;
            notices.extend(fleet_notices::proposed(conn, &after, &by_email)?);
            notices.extend(fleet_notices::handed_over(conn, &before, &after)?);
            Ok(Ok(Done { before, after, gone, users, events, notices }))
        })
        .await??;
    tell(&state, done, &change, current.user.id, &client).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Has the machines and everyone it's about go by the fleet's newest change,
/// which is this account's, and writes down what's different.
pub async fn tell(state: &AppState, done: Done, change: &Signed, by: i64, client: &Client) -> rusqlite::Result<()> {
    let owner_id = done.users.get(&done.after.owner).copied();
    let owner = owner_id.unwrap_or(by);
    // The machines first: whoever has something new by it may ask them at
    // once. Those taken out too, which nobody else would tell.
    let taken_out = done.before.machines.keys().filter(|machine| !done.after.machines.contains_key(*machine));
    state.registry.fleet_changed(done.after.machines.keys().chain(taken_out), change, owner_id);
    for (machine, name) in &done.gone {
        state.registry.remove_machine(machine);
        let removed = Event::new(Audited::MachineRemoved).by(by).on(machine, Some(name.clone()), owner);
        state.audit.record(removed.client(client));
    }
    for user in done.users.values() {
        refresh(state, *user).await?;
    }
    for event in done.events {
        state.audit.record(event.by(by).client(client));
    }
    fleet_notices::tell(state, done.notices).await;
    state.shares_changed.notify_one();
    Ok(())
}

pub struct Done {
    pub before: Arc<Fleet>,
    pub after: Arc<Fleet>,
    /// Machines that aren't in it any more, with their names.
    pub gone: Vec<(String, String)>,
    /// Those it's about, or was, by key.
    pub users: HashMap<String, i64>,
    pub events: Vec<Event>,
    pub notices: Vec<Notice>,
}

/// A machine added itself with the key called `key`.
pub fn enrolled_with(machine: &str, name: &str, key: &str, owner: i64) -> Event {
    Event::new(Audited::MachineEnrolled).on(machine, Some(name.to_owned()), owner).details(Details::name(key))
}

pub fn to_base64(bytes: &[u8]) -> String {
    BASE64.encode(bytes)
}

/// What the log says is different: shares, and what [`fleet_events`] adds.
fn events(
    conn: &Connection,
    before: &Fleet,
    after: &Fleet,
    users: &HashMap<String, i64>,
) -> rusqlite::Result<Vec<Event>> {
    let mut events = Vec::new();
    let owner = users.get(&after.owner).copied().unwrap_or_default();
    let mut say = |kind, group: &Group, details: Details| -> rusqlite::Result<()> {
        let (Some(Place::Machine(machine)), Some(person)) = (group.covers.first(), group.people.keys().next()) else {
            return Ok(());
        };
        let mut event = Event::new(kind).on(machine, db::machine_name(conn, machine)?, owner).details(details);
        event.subject_id = users.get(person).copied();
        events.push(event);
        Ok(())
    };
    let is_share = |group: &&Group| matches!(group.kind, Kind::Share { .. });
    for (id, group) in &after.groups {
        if before.groups.get(id) != Some(group)
            && is_share(&group)
            && let Some(member) = group.people.values().next()
        {
            let details = Details {
                permissions: Some(group.permissions.iter().collect::<Vec<_>>().join(",")),
                starts_at: member.from,
                expires_at: member.until,
                single_view: matches!(group.kind, Kind::Share { once: Some(_) }).then_some(true),
                ..Details::default()
            };
            say(Audited::ShareGranted, group, details)?;
        }
    }
    for (id, group) in &before.groups {
        // With the machine gone, that says it.
        let machine_stays = group.covers.iter().all(|place| match place {
            Place::Machine(machine) => after.machines.contains_key(machine),
            Place::Fleet(_) => true,
        });
        if !after.groups.contains_key(id) && is_share(&group) && machine_stays {
            say(Audited::ShareRevoked, group, Details::default())?;
        }
    }
    fleet_events(conn, before, after, users, &mut events)?;
    events.extend(owner_event(before, after, users));
    Ok(events)
}

/// That it's held out, isn't any more, or was taken: with whoever that's for,
/// and in the end with who had it.
fn owner_event(before: &Fleet, after: &Fleet, users: &HashMap<String, i64>) -> Option<Event> {
    let (kind, other) = match (&before.offer, &after.offer) {
        _ if before.owner != after.owner => (Audited::FleetTakenOver, &before.owner),
        (was, Some(offer)) if was.as_ref() != Some(offer) => (Audited::FleetOffered, &offer.to),
        (Some(offer), None) => (Audited::OfferEnded, &offer.to),
        _ => return None,
    };
    let owner = users.get(&after.owner).copied().unwrap_or_default();
    let mut event = Event::new(kind).in_fleet_of(owner).details(Details::name(top_name(after)));
    event.subject_id = users.get(other).copied();
    Some(event)
}

pub fn top_name(fleet: &Fleet) -> &str {
    fleet.fleets.get(&fleet.id).map_or("", |top| &top.name)
}

/// And for what takes a second person, by the change that was made.
fn proposal_events(
    conn: &Connection,
    before: &Fleet,
    after: &Fleet,
    change: &Signed,
    users: &HashMap<String, i64>,
) -> rusqlite::Result<Vec<Event>> {
    let owner = users.get(&after.owner).copied().unwrap_or_default();
    let mut events = Vec::new();
    let fields = hawk_client::statement::parse(&change.statement, "hawk-fleet-v1").unwrap_or_default();
    let number = fields.get("proposal").and_then(|number| number.parse().ok()).unwrap_or(after.number);
    let kind = match fields.get("change") {
        Some(&"propose") => Some(Audited::ChangeProposed),
        Some(&"agree") => Some(Audited::ChangeAgreed),
        Some(&"drop") => Some(Audited::ProposalDropped),
        _ => None,
    };
    if let Some((kind, proposal)) = kind.zip(before.proposals.get(&number).or(after.proposals.get(&number))) {
        let get = |name: &str| proposal.fields.get(name).cloned();
        let group = get("group").and_then(|id| match &before.groups.get(&id)?.kind {
            Kind::Group { name } => Some(name.clone()),
            Kind::Share { .. } => None,
        });
        let fleet = || get("into").or(get("id")).and_then(|id| Some(before.fleets.get(&id)?.name.clone()));
        let place = match get("place").and_then(|place| Place::parse(&place)) {
            Some(Place::Fleet(id)) => before.fleets.get(&id).map(|fleet| fleet.name.clone()),
            Some(Place::Machine(id)) => db::machine_name(conn, &id)?,
            None => None,
        };
        let details = Details {
            name: get("name").or(group).or(place).or_else(fleet).or_else(|| Some(top_name(before).to_owned())),
            settings: get("settings"),
            permissions: get("permissions"),
            ..Details::default()
        };
        let mut event = Event::new(kind).in_fleet_of(owner).details(details);
        event.subject_id = users.get(&proposal.by).copied();
        events.push(event);
    }
    if before.second != after.second {
        let name = after.second.map_or("off".to_owned(), |second| {
            let from = if second.machines == 1 { "any machine".to_owned() } else { format!("from {} machines", second.machines) };
            format!("{from}, or the owner after {} hours", second.hours)
        });
        events.push(Event::new(Audited::SecondPersonChanged).in_fleet_of(owner).details(Details::name(&name)));
    }
    Ok(events)
}

/// "only its own, and Technicians".
fn own_text(own: &Own, fleet: &Fleet) -> String {
    let name = |id: &String| match &fleet.groups.get(id)?.kind {
        Kind::Group { name } => Some(name.as_str()),
        Kind::Share { .. } => None,
    };
    match own {
        None => "all from above".to_owned(),
        Some(kept) if kept.is_empty() => "only its own".to_owned(),
        Some(kept) => {
            let mut names: Vec<_> = kept.iter().filter_map(name).collect();
            names.sort_unstable();
            format!("only its own, and {}", names.join(", "))
        }
    }
}

/// Whether that was changed, and not only that a group it kept is gone.
fn is_other_own(before: &Own, after: &Own, fleet: &Fleet) -> bool {
    let still = |own: &Own| own.as_ref().map(|kept| kept.iter().filter(|id| fleet.groups.contains_key(*id)).cloned().collect::<Vec<_>>());
    still(before) != still(after)
}

/// The same for machines that moved, fleets inside, and groups with their people.
fn fleet_events(
    conn: &Connection,
    before: &Fleet,
    after: &Fleet,
    users: &HashMap<String, i64>,
    events: &mut Vec<Event>,
) -> rusqlite::Result<()> {
    let owner = users.get(&after.owner).copied().unwrap_or_default();
    let named = |kind, name: &str| Event::new(kind).in_fleet_of(owner).details(Details::name(name));
    for (id, machine) in &after.machines {
        if before.machines.get(id).is_some_and(|was| was.fleet != machine.fleet) {
            let into = after.fleets.get(&machine.fleet).map_or("", |fleet| &fleet.name);
            events.push(named(Audited::MachineMoved, into).on(id, db::machine_name(conn, id)?, owner));
        }
        if before.machines.get(id).is_some_and(|was| is_other_own(&was.own, &machine.own, after)) {
            let details = Details { value: Some(own_text(&machine.own, after)), ..Details::default() };
            let event = Event::new(Audited::OwnPermissionsChanged).details(details);
            events.push(event.on(id, db::machine_name(conn, id)?, owner));
        }
    }
    for (id, fleet) in &after.fleets {
        let Some(was) = before.fleets.get(id) else {
            events.push(named(Audited::FleetCreated, &fleet.name));
            continue;
        };
        if was.name != fleet.name {
            events.push(named(Audited::FleetRenamed, &fleet.name));
        }
        if was.settings != fleet.settings {
            let settings = Some(fleet.settings.to_string());
            let details = Details { settings, ..Details::name(&fleet.name) };
            events.push(named(Audited::FleetSettingsChanged, &fleet.name).details(details));
        }
        if is_other_own(&was.own, &fleet.own, after) {
            let details = Details { value: Some(own_text(&fleet.own, after)), ..Details::name(&fleet.name) };
            events.push(named(Audited::OwnPermissionsChanged, &fleet.name).details(details));
        }
    }
    for (_, key) in after.keys.iter().filter(|(id, _)| !before.keys.contains_key(*id)) {
        let details = Details { expires_at: Some(key.until), value: Some(key.machines.to_string()), ..Details::name(&key.name) };
        events.push(named(Audited::EnrollmentKeyMade, &key.name).details(details));
    }
    for (_, key) in before.keys.iter().filter(|(id, _)| !after.keys.contains_key(*id)) {
        events.push(named(Audited::EnrollmentKeyStopped, &key.name));
    }
    let fleets_gone = before.fleets.iter().filter(|(id, _)| !after.fleets.contains_key(*id));
    events.extend(fleets_gone.map(|(_, fleet)| named(Audited::FleetRemoved, &fleet.name)));

    let nobody = BTreeMap::new();
    for (id, group) in &after.groups {
        let Kind::Group { name } = &group.kind else { continue };
        let was = before.groups.get(id);
        let terms = |group: &Group| (group.kind.clone(), group.permissions.clone(), group.covers.clone());
        if was.map(terms) != Some(terms(group)) {
            let kind = if was.is_some() { Audited::GroupChanged } else { Audited::GroupCreated };
            let permissions = Some(group.permissions.to_string());
            events.push(named(kind, name).details(Details { permissions, ..Details::name(name) }));
        }
        let had = was.map_or(&nobody, |group| &group.people);
        for (person, member) in group.people.iter().filter(|(person, member)| had.get(*person) != Some(member)) {
            let details = Details { starts_at: member.from, expires_at: member.until, ..Details::name(name) };
            let mut event = named(Audited::GroupJoined, name).details(details);
            event.subject_id = users.get(person).copied();
            events.push(event);
        }
        for person in had.keys().filter(|person| !group.people.contains_key(*person)) {
            let mut event = named(Audited::GroupLeft, name);
            event.subject_id = users.get(person).copied();
            events.push(event);
        }
    }
    for (_, group) in before.groups.iter().filter(|(id, _)| !after.groups.contains_key(*id)) {
        if let Kind::Group { name } = &group.kind {
            events.push(named(Audited::GroupRemoved, name));
        }
    }
    Ok(())
}

/// Has the user's open dashboards go by what they may do now.
pub async fn refresh(state: &AppState, user_id: i64) -> rusqlite::Result<()> {
    if state.registry.has_dashboard(user_id) {
        let fleets = state.fleets.clone();
        let machines =
            state.db.call(move |conn| db::accessible_machines(conn, &fleets, user_id, auth::now())).await?;
        state.registry.set_access(user_id, machines);
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use hawk_client::account::Identity;
    use hawk_client::crypto::to_base64;
    use hawk_client::fleet;

    use super::*;

    const NOW: i64 = 1_000_000;

    pub(crate) const OWNER: &str = "owner";
    pub(crate) const VIEW: &str = "screen.watch,screen.sound,clipboard.read";
    pub(crate) const CONTROL: &str = "screen.watch,screen.sound,screen.control,screen.sas,clipboard.read,\
        clipboard.paste,files.see@user,files.get@user,files.send@user,files.drop,power.lock,power.sleep,\
        power.restart,config.see,health.end@user";
    pub(crate) const DEV: &str = "terminal.open@user,scripts.run@user,scripts.wait,files.see@user,files.get@user,\
        files.send@user,health.end@user";

    /// These permissions through a share, or everything for [`OWNER`].
    pub(crate) fn access(permissions: &str) -> Access {
        let owner = permissions == OWNER;
        Access {
            fleet: "home".into(),
            owner,
            through: if owner { "owner" } else { "share" }.into(),
            permissions: if owner { Permissions::everything() } else { Permissions::parse(permissions).unwrap() },
            until: None,
            once: false,
        }
    }

    pub(crate) struct Person {
        pub(crate) identity: Identity,
        pub(crate) sender: Sender,
    }

    pub(crate) fn person(email: &str) -> Person {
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

    /// Accounts 1 (Kim), 2 (Ana) and 3 (Sam), and Kim's fleet with these
    /// machines, enrolled and all. It starts at time 0.
    pub(crate) struct Home {
        pub(crate) fleets: Fleets,
        people: [Person; 3],
    }

    impl Home {
        pub(crate) fn new(conn: &Connection, machines: &[&str]) -> Self {
            let people = ["kim@example.com", "ana@example.com", "sam@example.com"].map(person);
            for (id, person) in (1..).zip(&people) {
                conn.execute(
                    "INSERT INTO users (id, email, password_hash, created_at, public_key, wrapped_key)
                     VALUES (?1, ?2, '', 0, ?3, x'')",
                    params![id, person.sender.email, person.identity.public_key()],
                )
                .unwrap();
            }
            let home = Self { fleets: Fleets::default(), people };
            let kim = &home.people[0];
            home.fleets.create(conn, &kim.sender, &kim.first("home", 0), 0).unwrap().unwrap();
            for machine in machines {
                let key = home.enroll(conn, machine);
                home.change(conn, "add-machine", &[("id", machine), ("key", &key), ("into", "home")]);
            }
            home
        }

        /// Its key (base64). It's Kim's, and not in the fleet yet.
        pub(crate) fn enroll(&self, conn: &Connection, machine: &str) -> String {
            let key = Identity::generate();
            conn.execute(
                "INSERT INTO machines (public_id, owner_id, name, hostname, key_fingerprint, public_key, fleet_id,
                                       enroll_code_hash, created_at)
                 VALUES (?1, 1, ?1, 'pc', ?2, ?2, 'home', x'01', 0)",
                params![machine, key.public_key()],
            )
            .unwrap();
            to_base64(key.public_key())
        }

        pub(crate) fn key(&self, user: usize) -> &[u8] {
            self.people[user - 1].identity.public_key()
        }

        /// By Kim, right away.
        pub(crate) fn change(&self, conn: &Connection, kind: &str, fields: &[(&str, &str)]) {
            let kim = &self.people[0];
            let change = kim.next(&self.fleets.get(conn, "home").unwrap().unwrap(), 0, kind, fields);
            let fleet = self.fleets.add(conn, &kim.sender, "home", &change, 0).unwrap().unwrap();
            db::follow_fleet(conn, "home", &fleet.owner, |machine| fleet.machines.contains_key(machine)).unwrap();
        }

        pub(crate) fn share(&self, conn: &Connection, machine: &str, user: usize, may: &str, until: Option<i64>) {
            let fleet = self.fleets.get(conn, "home").unwrap().unwrap();
            let with = &self.people[user - 1].sender;
            self.change(conn, "share", &[
                ("id", &format!("{machine}-{user}")),
                ("machine", machine),
                ("key", &fleet.machines[machine].key),
                ("person", &with.key),
                ("address", &with.email),
                ("permissions", may),
                ("from", "-"),
                ("until", &until.map_or_else(|| "-".to_owned(), |until| until.to_string())),
                ("once", "0"),
            ]);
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
            let machine = fleet.machines["m1"].key.clone();
            let reaches = |who: &Person, now| {
                let mut of = fleets.of(conn, &who.sender.key).unwrap().into_iter();
                of.find_map(|fleet| fleet.access("m1", &machine, now))
            };
            let other = &fleets.of(conn, &kim.sender.key).unwrap()[0];
            assert_eq!(other.access("m1", &ana.sender.key, NOW), None, "another machine under its id");
            assert!(reaches(&kim, NOW).is_some_and(|access| access.owner && access.permissions.has("files.get@user")));
            assert_eq!(reaches(&ana, NOW), None);

            let until = (NOW + 60).to_string();
            let share = kim.share_until(&fleet, &ana, "screen.watch", &until, "0");
            let fleet = fleets.add(conn, &kim.sender, "home", &share, NOW).unwrap().unwrap();
            let access = reaches(&ana, NOW).unwrap();
            assert!(access.permissions.has("screen.watch") && !access.permissions.has("files.get@user"));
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
    async fn a_machine_only_counts_in_the_fleet_it_was_enrolled_in() {
        with_db(|conn, _| {
            let home = Home::new(conn, &["m1"]);
            let sees = |user| {
                let machines = db::accessible_machines(conn, &home.fleets, user, 0).unwrap();
                machines.into_iter().map(|row| (row.public_id, row.owner_id, row.access)).collect::<Vec<_>>()
            };
            home.share(conn, "m1", 2, "screen.watch", None);
            let before = sees(2);
            assert_eq!(before.len(), 1);
            assert!(!before[0].2.as_ref().unwrap().owner);

            // Sam puts Kim's machine in a fleet of their own, and shares it.
            let sam = &home.people[2];
            let own = home.fleets.create(conn, &sam.sender, &sam.first("a-trap", 0), 0).unwrap().unwrap();
            let key = home.fleets.get(conn, "home").unwrap().unwrap().machines["m1"].key.clone();
            let add = sam.next(&own, 0, "add-machine", &[("id", "m1"), ("key", &key), ("into", "a-trap")]);
            let own = home.fleets.add(conn, &sam.sender, "a-trap", &add, 0).unwrap().unwrap();
            let share = sam.share(&own, &home.people[1], "*,*@any");
            home.fleets.add(conn, &sam.sender, "a-trap", &share, NOW).unwrap().unwrap();
            assert!(sees(3).is_empty());
            assert_eq!(sees(2), before);
            db::follow_fleet(conn, "a-trap", &sam.sender.key, |_| false).unwrap();
            assert_eq!(sees(1).len(), 1, "nor can it be removed from there");

            // Until Kim adds a new one, it's theirs alone to see and does nothing.
            home.enroll(conn, "m2");
            assert_eq!(sees(1)[1], ("m2".to_owned(), 1, None));
            assert_eq!(sees(2).len(), 1);
            // Under another key than it has, it's nobody's.
            home.change(conn, "add-machine", &[("id", "m2"), ("key", &key), ("into", "home")]);
            assert_eq!(sees(1).len(), 1);
            home.change(conn, "remove-machine", &[("id", "m1")]);
            assert!(sees(1).is_empty() && sees(2).is_empty());
            assert!(db::machine_name(conn, "m1").unwrap().is_none());
        })
        .await;
    }

    #[tokio::test]
    async fn a_group_reaches_what_it_covers_and_the_log_says_so() {
        with_db(|conn, _| {
            let home = Home::new(conn, &["m1", "m2"]);
            let (ana, sam) = (&home.people[1].sender, &home.people[2].sender);
            let users = HashMap::from([(home.people[0].sender.key.clone(), 1), (ana.key.clone(), 2), (sam.key.clone(), 3)]);
            let sees = |user| {
                let machines = db::accessible_machines(conn, &home.fleets, user, 0).unwrap();
                machines.into_iter().map(|row| (row.public_id, row.access.unwrap().through)).collect::<Vec<_>>()
            };
            // What a change by Kim adds to the log.
            let log = |kind: &str, fields: &[(&str, &str)]| {
                let before = home.fleets.get(conn, "home").unwrap().unwrap();
                home.change(conn, kind, fields);
                let after = home.fleets.get(conn, "home").unwrap().unwrap();
                let events = events(conn, &before, &after, &users).unwrap();
                assert!(events.iter().all(|event| event.owner_id == Some(1)));
                let told = events.into_iter().map(|event| {
                    (event.kind.as_str(), event.details.name.unwrap_or_default(), event.subject_id, event.machine_id)
                });
                told.collect::<Vec<_>>()
            };
            let said = |kind, name: &str, subject, machine: Option<&str>| {
                vec![(kind, name.to_owned(), subject, machine.map(str::to_owned))]
            };

            let paris = log("add-fleet", &[("id", "paris"), ("name", "Paris"), ("parent", "home")]);
            assert_eq!(paris, said("fleet_created", "Paris", None, None));
            let group = |may, covers| [("id", "it"), ("name", "Paris IT"), ("permissions", may), ("covers", covers)];
            assert_eq!(log("group", &group("screen.watch", "fleet:paris")), said("group_created", "Paris IT", None, None));
            let put = [("group", "it"), ("person", &*ana.key), ("address", &*ana.email), ("from", "-"), ("until", "-")];
            assert_eq!(log("put", &put), said("group_joined", "Paris IT", Some(2), None));
            assert!(sees(2).is_empty(), "there's nothing in it yet");
            assert_eq!(log("move-machine", &[("id", "m1"), ("into", "paris")]), said("machine_moved", "Paris", None, Some("m1")));
            assert_eq!(sees(2), [("m1".to_owned(), "Paris IT".to_owned())]);
            assert_eq!(log("group", &group("machines.add", "fleet:paris")), said("group_changed", "Paris IT", None, None));
            assert_eq!(
                log("rename-fleet", &[("id", "paris"), ("name", "Lyon")]),
                said("fleet_renamed", "Lyon", None, None)
            );
            assert_eq!(
                log("settings", &[("id", "paris"), ("settings", "+shell.enabled=true")]),
                said("fleet_settings_changed", "Lyon", None, None)
            );
            // Only permissions of its own.
            let own = |on, kept| [("place", "machine:m1"), ("on", on), ("kept", kept)];
            assert_eq!(log("own", &own("1", "")), said("own_permissions_changed", "", None, Some("m1")));
            assert!(sees(2).is_empty());
            assert_eq!(log("own", &own("1", "it")), said("own_permissions_changed", "", None, Some("m1")));
            assert_eq!(sees(2), [("m1".to_owned(), "Paris IT".to_owned())]);
            let fleet = [("place", "fleet:paris"), ("on", "1"), ("kept", "it")];
            assert_eq!(log("own", &fleet), said("own_permissions_changed", "Lyon", None, None));
            let now = home.fleets.get(conn, "home").unwrap().unwrap();
            assert_eq!(own_text(&now.fleets["paris"].own, &now), "only its own, and Paris IT");
            assert_eq!(log("take", &[("group", "it"), ("person", &ana.key)]), said("group_left", "Paris IT", Some(2), None));
            assert!(sees(2).is_empty());
            home.change(conn, "put", &put);
            assert_eq!(log("remove-group", &[("id", "it")]), said("group_removed", "Paris IT", None, None));
            assert!(sees(2).is_empty() && ids_for(conn, &ana.key).unwrap().is_empty());
        })
        .await;
    }

    #[tokio::test]
    async fn a_fleet_goes_to_whoever_takes_it() {
        with_db(|conn, _| {
            let home = Home::new(conn, &["m1", "m2"]);
            let [kim, ana, sam] = &home.people;
            let users: HashMap<_, _> = (1..).zip(&home.people).map(|(id, person)| (person.sender.key.clone(), id)).collect();
            let fleet = || home.fleets.get(conn, "home").unwrap().unwrap();
            // What it adds to the log, and who is told what.
            let make = |who: &Person, kind, fields: &[(&str, &str)]| {
                let before = fleet();
                let change = who.next(&before, NOW, kind, fields);
                home.fleets.add(conn, &who.sender, "home", &change, NOW).unwrap().map(|after| {
                    if before.owner != after.owner {
                        db::hand_over(conn, "home", &after.owner).unwrap();
                    }
                    let events = events(conn, &before, &after, &users).unwrap().into_iter();
                    let events: Vec<_> = events.map(|event| (event.kind, event.subject_id, event.owner_id)).collect();
                    (events, format!("{:?}", fleet_notices::handed_over(conn, &before, &after).unwrap()))
                })
            };
            let offer = |to: &Person, stays| {
                make(kim, "offer", &[("person", &to.sender.key), ("address", &to.sender.email), ("stays", stays)])
            };
            let sees = |user| db::accessible_machines(conn, &home.fleets, user, 0).unwrap().len();
            // Ana has one of her own already.
            home.fleets.create(conn, &ana.sender, &ana.first("anas", NOW), NOW).unwrap().unwrap();

            let (events, told) = offer(ana, "were").unwrap();
            assert_eq!(events, [(Audited::FleetOffered, Some(2), Some(1))]);
            assert!(told.contains("offers you the fleet Home, with 2 machines") && told.contains("to: {2}"), "{told}");
            assert!(told.contains("offered the fleet Home to ana@example.com") && told.contains("to: {1}"), "{told}");
            // They can read it, and that's all.
            assert_eq!(ids_for(conn, &ana.sender.key).unwrap(), ["anas", "home"]);
            assert_eq!((sees(1), sees(2)), (2, 0));
            assert_eq!(make(sam, "take-over", &[]), Err(Problem::Missing));
            assert_eq!(make(ana, "end-offer", &[]).unwrap().0, [(Audited::OfferEnded, Some(2), Some(1))]);
            assert_eq!(ids_for(conn, &ana.sender.key).unwrap(), ["anas"]);

            offer(ana, "were").unwrap();
            db::create_enrollment_code(conn, &[7; 32], 1, ("home", &[7; 32]), 0, i64::MAX).unwrap();
            assert_eq!(db::machines_owned(conn, &ana.sender.key, "home").unwrap(), 2);
            let (events, told) = make(ana, "take-over", &[]).unwrap();
            assert!(events.contains(&(Audited::FleetTakenOver, Some(1), Some(2))), "{events:?}");
            assert!(told.contains("ana@example.com owns the fleet Home now, and kim@example.com doesn't"), "{told}");
            assert!(told.contains("to: {1, 2}"), "{told}");
            assert_eq!((sees(1), sees(2)), (2, 2));
            let machine = db::machine_for_user(conn, &home.fleets, "m1", 1, 0).unwrap().unwrap();
            assert_eq!((machine.owner_id, machine.owner_email.as_str()), (2, "ana@example.com"));
            assert!(machine.access.is_some_and(|access| !access.owner && access.through == "Administrators"));
            assert_eq!(db::fleet_size(conn, "anas").unwrap(), Some((2, 2)), "they count together");
            assert!(db::enrollment_code_owner(conn, &[7; 32], 0).unwrap().is_none(), "a code from before is over");
            // Kim can have one of their own again.
            home.fleets.create(conn, &kim.sender, &kim.first("again", NOW), NOW).unwrap().unwrap();
            // As it is after a restart.
            assert_eq!(Fleets::default().get(conn, "home").unwrap().unwrap(), fleet());
        })
        .await;
    }

    /// Whoever enrolled it may leave, and the company's machine stays.
    #[tokio::test]
    async fn a_large_change_waits_for_a_second_person() {
        with_db(|conn, _| {
            let home = Home::new(conn, &["m1", "m2"]);
            let now = auth::now();
            let [kim, ana, _] = &home.people;
            let users: HashMap<_, _> = (1..).zip(&home.people).map(|(id, person)| (person.sender.key.clone(), id)).collect();
            let fleet = || home.fleets.get(conn, "home").unwrap().unwrap();
            let group = [("id", "all"), ("name", "IT"), ("permissions", "*,*@any"), ("covers", "fleet:home")];
            home.change(conn, "group", &group);
            home.change(conn, "put", &[
                ("group", "all"), ("person", &ana.sender.key), ("address", "ana@example.com"), ("from", "-"), ("until", "-"),
            ]);
            home.change(conn, "second-person", &[("machines", "2"), ("hours", "24")]);
            let make = |who: &Person, time, kind, fields: &[(&str, &str)]| {
                let change = who.next(&fleet(), time, kind, fields);
                let before = fleet();
                home.fleets.add(conn, &who.sender, "home", &change, now).unwrap().map(|after| {
                    let events = proposal_events(conn, &before, &after, &change, &users).unwrap();
                    let events: Vec<_> = events.into_iter().map(|event| (event.kind, event.subject_id)).collect();
                    (events, fleet_notices::proposed(conn, &after, &who.sender.email).unwrap())
                })
            };
            let looser = [("id", "home"), ("settings", "+shell.enabled=true")];
            let proposal = [&[("what", "settings")], &looser[..]].concat();
            assert_eq!(make(kim, now, "settings", &looser), Err(Problem::Refused(Refused::SecondPerson)));
            // Its wait would be over already.
            assert_eq!(make(kim, now - 86_400, "propose", &proposal), Err(Problem::Behind));
            let (events, notice) = make(kim, now, "propose", &proposal).unwrap();
            assert_eq!(events, [(Audited::ChangeProposed, Some(1))]);
            let notice = format!("{:?}", notice.unwrap());
            assert!(notice.contains("kim@example.com wants to turn on terminals in Home. It counts once"), "{notice}");
            assert!(notice.contains("goes ahead alone, from ") && notice.contains("to: {1, 2}"), "{notice}");

            let number = fleet().number.to_string();
            let about = [("proposal", number.as_str())];
            assert_eq!(make(kim, now, "agree", &about), Err(Problem::Refused(Refused::NotAllowed)));
            assert!(fleet().settings("home").is_empty());
            assert_eq!(make(ana, now, "agree", &about).unwrap(), (vec![(Audited::ChangeAgreed, Some(1))], None));
            assert_eq!(fleet().settings("home").to_string(), "+shell.enabled=true");

            let off = [("what", "second-person"), ("machines", "-"), ("hours", "-")];
            let (_, notice) = make(ana, now, "propose", &off).unwrap();
            assert!(!format!("{notice:?}").contains("goes ahead alone"), "only the owner does");
            let number = fleet().number.to_string();
            let dropped = make(kim, now, "drop", &[("proposal", &number)]).unwrap();
            assert_eq!(dropped, (vec![(Audited::ProposalDropped, Some(2))], None));
        })
        .await;
    }

    #[tokio::test]
    async fn a_machine_is_its_fleets_owners_whoever_adds_it() {
        with_db(|conn, _| {
            let home = Home::new(conn, &[]);
            let ana = &home.people[1];
            home.change(conn, "add-fleet", &[("id", "paris"), ("name", "Paris"), ("parent", "home")]);
            home.change(conn, "group", &[
                ("id", "it"),
                ("name", "Paris IT"),
                ("permissions", "machines.add,screen.watch"),
                ("covers", "fleet:paris"),
            ]);
            home.change(conn, "put", &[
                ("group", "it"),
                ("person", &ana.sender.key),
                ("address", &ana.sender.email),
                ("from", "-"),
                ("until", "-"),
            ]);
            let key = home.enroll(conn, "m1");
            conn.execute("UPDATE machines SET owner_id = 2", []).unwrap();
            let owners = |user| {
                let machines = db::accessible_machines(conn, &home.fleets, user, 0).unwrap();
                machines.into_iter().map(|row| (row.owner_id, row.access.is_some())).collect::<Vec<_>>()
            };
            assert_eq!((owners(1), owners(2)), (vec![], vec![(2, false)]));

            let fleet = home.fleets.get(conn, "home").unwrap().unwrap();
            let add = |into| ana.next(&fleet, 0, "add-machine", &[("id", "m1"), ("key", &key), ("into", into)]);
            let refused = home.fleets.add(conn, &ana.sender, "home", &add("home"), 0).unwrap().unwrap_err();
            assert_eq!(refused, Problem::Refused(Refused::NotAllowed), "only into theirs");
            let after = home.fleets.add(conn, &ana.sender, "home", &add("paris"), 0).unwrap().unwrap();
            db::follow_fleet(conn, "home", &after.owner, |machine| after.machines.contains_key(machine)).unwrap();
            assert_eq!((owners(1), owners(2)), (vec![(1, true)], vec![(1, true)]));
            conn.execute("UPDATE users SET disabled = 1 WHERE id = 2", []).unwrap();
            assert!(db::machine_key(conn, "m1").unwrap().is_some(), "it still connects");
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
