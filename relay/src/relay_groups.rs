//! Who may run this relay, and which part of it: groups of accounts, each
//! with permissions (see docs/roadmap/024-fleets-and-permissions.md). None of
//! them reaches a machine: that takes its fleet, which people sign and the
//! machine checks (crate::fleets).
//!
//! Nobody gives, changes or takes away more than they have, or acts on the
//! account of someone who has more. And somebody always has everything, or
//! nobody could put a mistake right without the server's terminal.
//!
//! What the permissions are called comes from here: the dashboard and the app
//! show what they're sent.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::admin::Actor;
use crate::audit::{Client, Details, Kind};
use crate::auth::{self, Operator};
use crate::db;
use crate::error::ApiError;
use crate::mfa::notify;

macro_rules! permissions {
    ($($name:ident = $id:literal, $part:literal, $label:literal, $needs:expr;)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Permission { $($name,)* }

        impl Permission {
            const ALL: &[Self] = &[$(Self::$name,)*];

            pub fn id(self) -> &'static str {
                self.about().id
            }

            fn about(self) -> About {
                match self {
                    $(Self::$name => About { id: $id, part: $part, label: $label, needs: $needs },)*
                }
            }
        }
    };
}

/// One of them, as it's shown.
#[derive(Serialize)]
pub struct About {
    id: &'static str,
    part: &'static str,
    label: &'static str,
    /// The one it's no use without.
    #[serde(serialize_with = "by_id")]
    needs: Option<Permission>,
}

#[allow(clippy::ref_option)]
fn by_id<S: serde::Serializer>(needs: &Option<Permission>, to: S) -> Result<S::Ok, S::Error> {
    needs.map(Permission::id).serialize(to)
}

permissions! {
    AccountsSee = "accounts.see", "Accounts", "See them", None;
    AccountsInvite = "accounts.invite", "Accounts", "Invite people", None;
    AccountsApprove = "accounts.approve", "Accounts", "Approve or refuse those who ask to join", None;
    AccountsDisable = "accounts.disable", "Accounts", "Disable and enable them", Some(Self::AccountsSee);
    AccountsMfa = "accounts.two-factor", "Accounts", "Reset their two-factor", Some(Self::AccountsSee);
    AccountsNetworks = "accounts.networks", "Accounts", "Lift their limits on addresses", Some(Self::AccountsSee);
    AccountsLimits = "accounts.limits", "Accounts", "Give an account limits of its own", Some(Self::AccountsSee);
    ActivitySee = "activity.see", "Activity", "See sign-ins, and what's done on the relay itself", None;
    ActivityActions = "activity.actions", "Activity", "See what's done on machines, if the settings show it", Some(Self::ActivitySee);
    ActivityMachines = "activity.machines", "Activity", "See names of machines and which are online, if the settings show them", None;
    SettingsSee = "settings.see", "Settings", "See them", None;
    SettingsJoining = "settings.joining", "Settings", "Change who can join", Some(Self::SettingsSee);
    SettingsSecurity = "settings.security", "Settings", "Change security: two-factor for everyone, and which addresses may connect", Some(Self::SettingsSee);
    SettingsMachines = "settings.machines", "Settings", "Change what new machines are recommended", Some(Self::SettingsSee);
    SettingsOperators = "settings.operators", "Settings", "Change what those who run the relay see of machines", Some(Self::SettingsSee);
    SettingsLimits = "settings.limits", "Settings", "Change each account's limits", Some(Self::SettingsSee);
    SettingsAlerts = "settings.alerts", "Settings", "Change where alerts may go", Some(Self::SettingsSee);
    SettingsKeeping = "settings.keeping", "Settings", "Change how long activity and backups are kept", Some(Self::SettingsSee);
    RelayStatus = "relay.status", "The relay itself", "See its version, address, certificate and backups, and how much it does", None;
    RelayBackup = "relay.backup", "The relay itself", "Back it up now", None;
    GroupsSee = "groups.see", "Groups", "See them, and who is in them", None;
    GroupsPeople = "groups.people", "Groups", "Put people in them, and take them out", Some(Self::GroupsSee);
    GroupsChange = "groups.change", "Groups", "Make, change and remove them", Some(Self::GroupsSee);
}

/// Everything, with whatever a later Hawk adds.
const EVERYTHING: &str = "*";
const MAX_GROUPS: u32 = 100;
const MAX_NAME: usize = 64;

/// What somebody, or a group, may do here.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Powers(u32);

impl Powers {
    pub const EVERYTHING: Self = Self(u32::MAX);

    const fn of(permission: Permission) -> Self {
        Self(1 << permission as u32)
    }

    pub fn may(self, permission: Permission) -> bool {
        self.covers(Self::of(permission))
    }

    pub fn covers(self, other: Self) -> bool {
        other.0 & !self.0 == 0
    }

    pub fn is_none(self) -> bool {
        self == Self::default()
    }

    fn with(self, permission: Permission) -> Self {
        let needed = permission.about().needs.map_or(0, |needs| Self::of(needs).0);
        Self(self.0 | Self::of(permission).0 | needed)
    }

    /// As they're kept, those of several groups joined by commas. One that
    /// isn't known gives nothing.
    pub fn read(kept: &str) -> Self {
        kept.split(',').fold(Self::default(), |powers, id| match Permission::ALL.iter().find(|one| one.id() == id) {
            _ if id == EVERYTHING => Self::EVERYTHING,
            Some(permission) => powers.with(*permission),
            None => powers,
        })
    }

    pub fn names(self) -> Vec<&'static str> {
        if self == Self::EVERYTHING {
            return vec![EVERYTHING];
        }
        Permission::ALL.iter().filter(|one| self.may(**one)).map(|one| one.id()).collect()
    }
}

/// For a query on users as `u`.
pub const POWERS_SQL: &str = "(SELECT group_concat(g.permissions) FROM relay_group_members m
    JOIN relay_groups g ON g.id = m.group_id WHERE m.user_id = u.id)";

/// The column [`POWERS_SQL`] gives.
pub fn powers_from(row: &rusqlite::Row<'_>, column: usize) -> rusqlite::Result<Powers> {
    Ok(row.get::<_, Option<String>>(column)?.map_or(Powers::default(), |kept| Powers::read(&kept)))
}

fn powers_of(conn: &Connection, user: i64) -> rusqlite::Result<Option<Powers>> {
    let sql = format!("SELECT {POWERS_SQL} FROM users u WHERE u.id = ?1");
    conn.query_row(&sql, [user], |row| powers_from(row, 0)).optional()
}

/// Whether someone who can sign in has everything.
pub fn somebody_has_everything(conn: &Connection) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM relay_group_members m JOIN relay_groups g ON g.id = m.group_id
                          JOIN users u ON u.id = m.user_id
                         WHERE g.permissions = '*' AND NOT u.disabled AND u.joining IS NULL)",
        [],
        |row| row.get(0),
    )
}

/// For the first account, and those made with an admin's invite.
pub fn give_everything(conn: &Connection, user: i64) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO relay_group_members (group_id, user_id)
         SELECT id, ?1 FROM relay_groups WHERE permissions = '*' ORDER BY id LIMIT 1",
        [user],
    )?;
    Ok(())
}

/// Refuses acting on the account of someone who may do more: disabling an
/// administrator, or taking their second factor away.
pub fn check_reach(conn: &Connection, powers: Powers, user: i64) -> rusqlite::Result<Result<(), ApiError>> {
    Ok(match powers_of(conn, user)? {
        None => Err(ApiError::NotFound),
        Some(theirs) if powers.covers(theirs) => Ok(()),
        Some(_) => Err(ApiError::Refused("that account may do more on this relay than yours".into())),
    })
}

struct Group {
    name: String,
    powers: Powers,
}

fn find(conn: &Connection, id: i64) -> rusqlite::Result<Option<Group>> {
    conn.query_row("SELECT name, permissions FROM relay_groups WHERE id = ?1", [id], |row| {
        Ok(Group { name: row.get(0)?, powers: Powers::read(&row.get::<_, String>(1)?) })
    })
    .optional()
}

/// By its name, for the terminal.
pub fn find_by_name(conn: &Connection, name: &str) -> rusqlite::Result<Option<i64>> {
    conn.query_row("SELECT id FROM relay_groups WHERE name = ?1 COLLATE NOCASE", [name], |row| row.get(0)).optional()
}

/// Makes a change that leaves somebody with everything, or none at all.
pub async fn change<T: Send + 'static>(
    state: &AppState,
    act: impl FnOnce(&Connection) -> rusqlite::Result<Result<T, ApiError>> + Send + 'static,
) -> Result<T, ApiError> {
    state
        .db
        .call(move |conn| {
            let tx = conn.unchecked_transaction()?;
            let before = somebody_has_everything(&tx)?;
            let done = act(&tx)?;
            if done.is_err() {
                return Ok(done);
            }
            if before && !somebody_has_everything(&tx)? {
                return Ok(Err(ApiError::bad_request("somebody has to be left who may do everything")));
            }
            tx.commit()?;
            Ok(done)
        })
        .await?
}

fn more_than_yours() -> ApiError {
    ApiError::Refused("that group may do more on this relay than you".into())
}

/// The group, if somebody with these may touch it.
fn within(conn: &Connection, powers: Powers, id: i64) -> rusqlite::Result<Result<Group, ApiError>> {
    Ok(match find(conn, id)? {
        None => Err(ApiError::NotFound),
        Some(group) if powers.covers(group.powers) => Ok(group),
        Some(_) => Err(more_than_yours()),
    })
}

macro_rules! or_return {
    ($result:expr) => {
        match $result {
            Ok(value) => value,
            Err(error) => return Ok(Err(error)),
        }
    };
}

/// What a group is to be.
#[derive(Debug, Clone, Deserialize)]
pub struct Wanted {
    name: String,
    permissions: Vec<String>,
}

impl Wanted {
    fn check(self, by: Powers) -> Result<Group, ApiError> {
        let name = self.name.trim().to_owned();
        if name.is_empty() || name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
            return Err(ApiError::bad_request(format!("a group's name has 1 to {MAX_NAME} characters")));
        }
        let known = |id: &String| id == EVERYTHING || Permission::ALL.iter().any(|one| one.id() == id);
        if let Some(unknown) = self.permissions.iter().find(|id| !known(id)) {
            return Err(ApiError::bad_request(format!("there's no permission {unknown:?}")));
        }
        let powers = Powers::read(&self.permissions.join(","));
        if powers.is_none() {
            return Err(ApiError::bad_request("tick something it may do"));
        }
        if !by.covers(powers) {
            return Err(ApiError::Refused("you can only give what you have yourself".into()));
        }
        Ok(Group { name, powers })
    }
}

fn details(group: &Group) -> Details {
    Details { permissions: Some(group.powers.names().join(",")), ..Details::name(&group.name) }
}

/// Makes one, or changes `id`.
pub async fn save(state: &AppState, actor: Actor<'_>, id: Option<i64>, wanted: Wanted) -> Result<i64, ApiError> {
    let powers = actor.powers();
    let group = wanted.check(powers)?;
    let about = details(&group);
    let id_now = change(state, move |conn| {
        if find_by_name(conn, &group.name)?.is_some_and(|other| Some(other) != id) {
            return Ok(Err(ApiError::Conflict("there's a group of that name".into())));
        }
        let kept = group.powers.names().join(",");
        let Some(id) = id else {
            let count: u32 = conn.query_row("SELECT COUNT(*) FROM relay_groups", [], |row| row.get(0))?;
            if count >= MAX_GROUPS {
                return Ok(Err(ApiError::bad_request(format!("a relay has at most {MAX_GROUPS} groups"))));
            }
            conn.execute("INSERT INTO relay_groups (name, permissions) VALUES (?1, ?2)", params![group.name, kept])?;
            return Ok(Ok(conn.last_insert_rowid()));
        };
        or_return!(within(conn, powers, id)?);
        conn.execute("UPDATE relay_groups SET name = ?1, permissions = ?2 WHERE id = ?3", params![group.name, kept, id])?;
        Ok(Ok(id))
    })
    .await?;
    let kind = if id.is_some() { Kind::RelayGroupChanged } else { Kind::RelayGroupCreated };
    state.audit.record(actor.event(kind, about));
    Ok(id_now)
}

pub async fn remove(state: &AppState, actor: Actor<'_>, id: i64) -> Result<(), ApiError> {
    let powers = actor.powers();
    let group = change(state, move |conn| {
        let group = or_return!(within(conn, powers, id)?);
        conn.execute("DELETE FROM relay_groups WHERE id = ?1", [id])?;
        Ok(Ok(group))
    })
    .await?;
    state.audit.record(actor.event(Kind::RelayGroupRemoved, Details::name(group.name)));
    Ok(())
}

/// Puts someone in a group, or takes them out. Both need all it may do: or
/// somebody who only looks after people could take the administrators out.
pub async fn set_member(state: &AppState, actor: Actor<'_>, id: i64, user: i64, member: bool) -> Result<(), ApiError> {
    let powers = actor.powers();
    let (group, email, changed) = change(state, move |conn| {
        let group = or_return!(within(conn, powers, id)?);
        let Some(email) = db::user_email(conn, user)? else { return Ok(Err(ApiError::NotFound)) };
        if member && db::joining(conn, user)?.0 {
            return Ok(Err(ApiError::bad_request("they asked to join and nobody has approved it yet")));
        }
        let sql = if member {
            "INSERT INTO relay_group_members (group_id, user_id) VALUES (?1, ?2) ON CONFLICT DO NOTHING"
        } else {
            "DELETE FROM relay_group_members WHERE group_id = ?1 AND user_id = ?2"
        };
        let changed = conn.execute(sql, [id, user])? > 0;
        Ok(Ok((group, email, changed)))
    })
    .await?;
    if changed {
        let kind = if member { Kind::RelayGroupJoined } else { Kind::RelayGroupLeft };
        state.audit.record(actor.event(kind, details(&group)).about(user));
        let what = if member { "put in" } else { "taken out of" };
        notify(state, &email, &format!("Your account was {what} the group “{}”, of those who run this relay.", group.name));
    }
    Ok(())
}

// ---- over HTTP ---------------------------------------------------------------

#[derive(Serialize)]
pub struct Person {
    id: i64,
    email: String,
}

#[derive(Serialize)]
pub struct GroupView {
    pub id: i64,
    pub name: String,
    pub permissions: Vec<&'static str>,
    pub people: Vec<Person>,
}

impl GroupView {
    pub fn emails(&self) -> Vec<String> {
        self.people.iter().map(|person| person.email.clone()).collect()
    }
}

pub fn all(conn: &Connection) -> rusqlite::Result<Vec<GroupView>> {
    let mut groups: Vec<GroupView> = conn
        .prepare("SELECT id, name, permissions FROM relay_groups ORDER BY id")?
        .query_map([], |row| {
            let permissions = Powers::read(&row.get::<_, String>(2)?).names();
            Ok(GroupView { id: row.get(0)?, name: row.get(1)?, permissions, people: Vec::new() })
        })?
        .collect::<Result<_, _>>()?;
    let mut statement = conn.prepare(
        "SELECT m.group_id, u.id, u.email FROM relay_group_members m JOIN users u ON u.id = m.user_id ORDER BY u.email",
    )?;
    let people = statement.query_map([], |row| Ok((row.get(0)?, Person { id: row.get(1)?, email: row.get(2)? })))?;
    for found in people {
        let (id, person): (i64, _) = found?;
        if let Some(group) = groups.iter_mut().find(|group| group.id == id) {
            group.people.push(person);
        }
    }
    Ok(groups)
}

#[derive(Serialize)]
pub struct Groups {
    /// All there are, in the order they're shown.
    permissions: Vec<About>,
    groups: Vec<GroupView>,
}

async fn answer(state: &AppState) -> Result<Json<Groups>, ApiError> {
    let groups = state.db.call(|conn| all(conn)).await?;
    Ok(Json(Groups { permissions: Permission::ALL.iter().map(|one| one.about()).collect(), groups }))
}

pub async fn list(State(state): State<AppState>, operator: Operator) -> Result<Json<Groups>, ApiError> {
    operator.may(Permission::GroupsSee)?;
    answer(&state).await
}

pub async fn create(
    State(state): State<AppState>,
    client: Client,
    operator: Operator,
    Json(wanted): Json<Wanted>,
) -> Result<Json<Groups>, ApiError> {
    save(&state, operator.acting(Permission::GroupsChange, &client)?, None, wanted).await?;
    answer(&state).await
}

pub async fn update(
    State(state): State<AppState>,
    client: Client,
    operator: Operator,
    Path(id): Path<i64>,
    Json(wanted): Json<Wanted>,
) -> Result<Json<Groups>, ApiError> {
    save(&state, operator.acting(Permission::GroupsChange, &client)?, Some(id), wanted).await?;
    answer(&state).await
}

pub async fn delete(
    State(state): State<AppState>,
    client: Client,
    operator: Operator,
    Path(id): Path<i64>,
) -> Result<Json<Groups>, ApiError> {
    remove(&state, operator.acting(Permission::GroupsChange, &client)?, id).await?;
    answer(&state).await
}

#[derive(Deserialize)]
pub struct Newcomer {
    email: String,
}

pub async fn add_person(
    State(state): State<AppState>,
    client: Client,
    operator: Operator,
    Path(id): Path<i64>,
    Json(body): Json<Newcomer>,
) -> Result<Json<Groups>, ApiError> {
    let actor = operator.acting(Permission::GroupsPeople, &client)?;
    let email = auth::normalize_email(&body.email).ok_or_else(|| ApiError::bad_request("that isn't an email address"))?;
    let found = state.db.call(move |conn| db::find_user_by_email(conn, &email)).await?;
    let user = found.ok_or_else(|| ApiError::bad_request("there's no account with that address here"))?.user.id;
    set_member(&state, actor, id, user, true).await?;
    answer(&state).await
}

pub async fn remove_person(
    State(state): State<AppState>,
    client: Client,
    operator: Operator,
    Path((id, user)): Path<(i64, i64)>,
) -> Result<StatusCode, ApiError> {
    set_member(&state, operator.acting(Permission::GroupsPeople, &client)?, id, user, false).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::admin;
    use crate::audit::tests::{current, test_state};

    /// Accounts 1 to 4: the first may do everything.
    async fn state() -> (AppState, tokio::sync::mpsc::Receiver<crate::audit::Event>) {
        let (state, events) = test_state();
        let seed = |conn: &Connection| {
            for id in 1..=4 {
                conn.execute(
                    "INSERT INTO users (id, email, password_hash, created_at) VALUES (?1, ?2, 'x', 0)",
                    params![id, format!("user{id}@example.com")],
                )?;
            }
            give_everything(conn, 1)
        };
        state.db.call(seed).await.unwrap();
        (state, events)
    }

    /// As a request of theirs finds them now.
    async fn operator(state: &AppState, id: i64) -> Operator {
        let mut user = current(id, false);
        user.user.powers = state.db.call(move |conn| powers_of(conn, id)).await.unwrap().unwrap();
        Operator(user)
    }

    fn wanted(name: &str, permissions: &[&str]) -> Wanted {
        Wanted { name: name.into(), permissions: permissions.iter().map(|&id| id.to_owned()).collect() }
    }

    fn refused<T>(done: Result<T, ApiError>) -> bool {
        matches!(done, Err(ApiError::Refused(_) | ApiError::Forbidden))
    }

    #[test]
    fn permissions_add_up_and_bring_what_they_need() {
        let two = Powers::read("accounts.two-factor,groups.people,gone.since");
        assert_eq!(two.names(), ["accounts.see", "accounts.two-factor", "groups.see", "groups.people"]);
        assert!(Powers::read("").is_none() && Powers::read("accounts.invite,*") == Powers::EVERYTHING);
        assert!(Powers::EVERYTHING.covers(two) && !two.covers(Powers::EVERYTHING));
        // Everything is more than each there is now: what comes later is in it.
        let each: Vec<_> = Permission::ALL.iter().map(|one| one.id()).collect();
        assert!(!Powers::read(&each.join(",")).covers(Powers::EVERYTHING));
        assert!(Permission::ALL.len() < 32);
    }

    #[tokio::test]
    async fn nobody_gives_or_takes_more_than_they_have() {
        let (state, mut events) = state().await;
        let client = Client::default();
        let boss = operator(&state, 1).await;
        let boss = boss.acting(Permission::GroupsChange, &client).unwrap();
        let desk = save(&state, boss, None, wanted(" Desk ", &["accounts.two-factor", "groups.people"])).await.unwrap();
        let hosts = save(&state, boss, None, wanted("Hosts", &["groups.change", "accounts.invite"])).await.unwrap();
        assert!(matches!(save(&state, boss, None, wanted("desk", &["*"])).await, Err(ApiError::Conflict(_))));
        for bad in [wanted("", &["*"]), wanted("x", &[]), wanted("x", &["screen.watch"])] {
            assert!(matches!(save(&state, boss, None, bad).await, Err(ApiError::BadRequest(_))));
        }
        set_member(&state, boss, desk, 2, true).await.unwrap();
        set_member(&state, boss, hosts, 3, true).await.unwrap();
        let kinds: Vec<_> = std::iter::from_fn(|| events.try_recv().ok()).map(|event| event.kind).collect();
        assert_eq!(kinds, [Kind::RelayGroupCreated, Kind::RelayGroupCreated, Kind::RelayGroupJoined, Kind::RelayGroupJoined]);

        // Who looks after people puts them where they are themselves.
        let two = operator(&state, 2).await;
        assert!(refused(two.acting(Permission::GroupsChange, &client)));
        let two = two.acting(Permission::GroupsPeople, &client).unwrap();
        set_member(&state, two, desk, 4, true).await.unwrap();
        assert!(refused(set_member(&state, two, 1, 2, true).await) && refused(set_member(&state, two, 1, 1, false).await));
        assert!(refused(set_member(&state, two, hosts, 2, true).await));

        // Who makes groups, only from what they have; nor can they weaken another.
        let three = operator(&state, 3).await;
        assert!(refused(three.acting(Permission::GroupsPeople, &client)));
        let three = three.acting(Permission::GroupsChange, &client).unwrap();
        save(&state, three, None, wanted("Friends", &["accounts.invite"])).await.unwrap();
        assert!(refused(save(&state, three, None, wanted("More", &["accounts.disable"])).await));
        assert!(refused(save(&state, three, Some(desk), wanted("Desk", &["accounts.invite"])).await));
        assert!(refused(save(&state, three, Some(hosts), wanted("Hosts", &["*"])).await));
        assert!(refused(remove(&state, three, 1).await) && refused(remove(&state, three, desk).await));

        // Nor does the account of someone with more give in to them.
        assert!(refused(admin::reset_mfa(&state, two, 1).await) && refused(admin::reset_mfa(&state, two, 3).await));
        admin::reset_mfa(&state, two, 4).await.unwrap();
        assert!(refused(admin::set_user_disabled(&state, two, 1, true).await));
    }

    #[tokio::test]
    async fn somebody_always_has_everything() {
        let (state, _events) = state().await;
        let left = |done: Result<(), ApiError>| matches!(done, Err(ApiError::BadRequest(why)) if why.contains("everything"));
        let terminal = Actor::Terminal;
        assert!(left(set_member(&state, terminal, 1, 1, false).await) && left(remove(&state, terminal, 1).await));
        assert!(left(save(&state, terminal, Some(1), wanted("Administrators", &["accounts.see"])).await.map(|_| ())));
        assert!(left(admin::set_user_disabled(&state, terminal, 1, true).await));
        assert!(operator(&state, 1).await.0.user.powers == Powers::EVERYTHING, "nothing was half done");

        // It needn't be the group that was there first.
        let ours = save(&state, terminal, None, wanted("Ours", &["*"])).await.unwrap();
        set_member(&state, terminal, ours, 2, true).await.unwrap();
        remove(&state, terminal, 1).await.unwrap();
        assert!(operator(&state, 1).await.0.user.powers.is_none());
        assert!(left(admin::set_user_disabled(&state, terminal, 2, true).await));
    }
}
