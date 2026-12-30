//! The relay's settings: what those who run it can change while it runs, in
//! the Admin tab, the app or `hawk-relay`. What it needs to start (its
//! address, certificate, folders, mail server) stays in its environment.
//!
//! All of them are in one table, [`ALL`] (client/src/relay_settings.rs): the
//! pages and the terminal draw what the relay answers, so a new one takes a
//! line there and nothing else. A setting nobody has changed is what the
//! environment says, or else Hawk's own. Changed ones are in the database's
//! `settings`, by their ids.
//!
//! None of them gives access to a machine, or moves one that's there.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use hawk_client::recommended::{CHOICES, Said};
use hawk_client::relay_settings::{self, ALL, DASHBOARD, DENIED, Kind, Part, RECOMMENDED, Setting, Start, Values};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, watch};
use tracing::{error, warn};

use crate::AppState;
use crate::access::{AccessLists, Address};
use crate::admin::Actor;
use crate::audit::{Client, Details};
use crate::auth::{self, Operator};
use crate::client_ip::Network;
use crate::db::{self, Db};
use crate::error::ApiError;
use crate::relay_groups::Permission;

pub use hawk_client::relay_settings::{
    ACTIVITY, BACKUP_HOURS, BACKUPS, JOINING_CONFIRMED, JOINING_WHO, ON, PRIVATE_ALERTS, SEE_ACTIONS, SEE_MACHINES,
    TRUSTED_BROWSERS, TWO_FACTOR,
};

/// What changing one of them takes.
fn permission(part: Part) -> Permission {
    match part {
        Part::Joining => Permission::SettingsJoining,
        Part::Security => Permission::SettingsSecurity,
        Part::Machines => Permission::SettingsMachines,
        Part::Operators => Permission::SettingsOperators,
        Part::Limits => Permission::SettingsLimits,
        Part::Alerts => Permission::SettingsAlerts,
        Part::Keeping => Permission::SettingsKeeping,
    }
}

/// Every setting, as it is now.
#[derive(Debug, Default)]
pub struct Now {
    /// All of [`ALL`].
    values: Values,
    /// Those somebody changed.
    changed: Values,
    /// Read once, for every request.
    pub access: AccessLists,
}

impl Now {
    fn new(starts: &Values, changed: Values) -> Self {
        let mut values = starts.clone();
        values.extend(changed.clone());
        let list = |id: &str| values.get(id).and_then(|list| Network::parse_list(Some(list)).ok()).unwrap_or_default();
        let access = AccessLists::new(list(DENIED), list(DASHBOARD));
        Self { values, changed, access }
    }

    pub fn get(&self, id: &str) -> &str {
        self.values.get(id).map_or("", String::as_str)
    }

    pub fn on(&self, id: &str) -> bool {
        self.get(id) == ON
    }

    pub fn number(&self, id: &str) -> u32 {
        self.get(id).parse().unwrap_or(0)
    }

    /// What setup is told: only what's stricter than Hawk's own.
    fn recommended(&self) -> Said {
        let said = |choice: &hawk_client::recommended::Choice| {
            let value = self.get(&format!("{RECOMMENDED}{}", choice.key));
            (!value.is_empty() && value != choice.hawk).then(|| (choice.key.to_owned(), value.to_owned()))
        };
        CHOICES.iter().filter_map(said).collect()
    }
}

/// What the relay is for ([`Start`]), and single settings. They only say what
/// each is until somebody changes it.
const START: &str = "HAWK_START";
const GIVEN: &str = "HAWK_SETTINGS";

pub struct Settings {
    /// What each is until somebody changes it.
    starts: Values,
    now: watch::Sender<Arc<Now>>,
    /// One change at a time: each is checked against how the others are.
    changing: Mutex<()>,
}

impl Settings {
    /// `env` reads the environment: a value there that can't be is an error,
    /// and the relay doesn't start.
    pub async fn load(db: &Db, env: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let env = |name: &str| env(name).filter(|value| !value.trim().is_empty());
        let named = |name: &'static str| move |error: String| format!("{name}: {error}");
        let mut start = env(START).map_or(Ok(Start::Private), |start| Start::read(&start)).map_err(named(START))?;
        let mut given = env(GIVEN).map_or_else(|| Ok(Values::new()), |given| relay_settings::read_list(&given)).map_err(named(GIVEN))?;
        // A variable of a setting's own counts before the list.
        for setting in ALL.iter() {
            if let Some((name, value)) = setting.env.and_then(|name| Some((name, env(name)?))) {
                given.insert(setting.id.clone(), setting.kind.read(&value).map_err(named(name))?);
            }
        }
        // Once it's in use, a Hawk that has other settings still starts.
        let in_use = db.call(|conn| Ok(db::user_count(conn)? > 0)).await.map_err(|error| error.to_string())?;
        if in_use {
            given.retain(|id, _| {
                let known = ALL.iter().any(|setting| setting.id == *id);
                if !known {
                    warn!(setting = id, "{GIVEN} has a setting this relay doesn't");
                }
                known
            });
            if start == Start::Custom && relay_settings::fill(start, &given).is_err() {
                warn!("{GIVEN} doesn't say every setting: the others are Hawk's own");
                start = Start::Private;
            }
        }
        let starts = relay_settings::fill(start, &given).map_err(named(GIVEN))?;
        let kept = db.call(kept).await.map_err(|error| error.to_string())?;
        let now = Arc::new(Now::new(&starts, kept));
        Ok(Self { starts, now: watch::Sender::new(now), changing: Mutex::default() })
    }

    pub fn now(&self) -> Arc<Now> {
        self.now.borrow().clone()
    }

    /// To hear of changes.
    pub fn watch(&self) -> watch::Receiver<Arc<Now>> {
        self.now.subscribe()
    }

    #[cfg(test)]
    pub fn of(changed: &[(&str, &str)]) -> Self {
        let starts = ALL.iter().map(|setting| (setting.id.clone(), setting.hawk.clone())).collect();
        let changed = changed.iter().map(|(id, value)| ((*id).to_owned(), (*value).to_owned())).collect();
        Self { now: watch::Sender::new(Arc::new(Now::new(&starts, changed))), starts, changing: Mutex::default() }
    }
}

/// Those that were changed. One that can't be read, from another version of
/// Hawk say, is as if it hadn't been.
fn kept(conn: &Connection) -> rusqlite::Result<Values> {
    let mut found = Values::new();
    for setting in ALL.iter() {
        let value: Option<String> =
            conn.query_row("SELECT value FROM settings WHERE key = ?1", [&setting.id], |row| row.get(0)).optional()?;
        match value.map(|value| setting.kind.read(&value)) {
            Some(Ok(value)) => _ = found.insert(setting.id.clone(), value),
            Some(Err(error)) => error!(setting = setting.id, %error, "a setting that can't be read isn't used"),
            None => {}
        }
    }
    Ok(found)
}

/// What to change: a value, or none for what it is until somebody changes it.
pub type Changes = BTreeMap<String, Option<String>>;

/// Changes all of them, or none. Whoever signed in can't shut out the
/// `address` they're at.
pub async fn change(state: &AppState, actor: Actor<'_>, address: Option<Address>, changes: Changes) -> Result<(), ApiError> {
    let settings = &state.settings;
    let _changing = settings.changing.lock().await;
    let before = settings.now();
    let mut changed = before.changed.clone();
    let mut to_keep = Vec::new();
    for (id, value) in changes {
        let setting = ALL.iter().find(|setting| setting.id == id);
        let setting = setting.ok_or_else(|| ApiError::bad_request(format!("there's no setting {id:?}")))?;
        if !actor.powers().may(permission(setting.part)) {
            return Err(ApiError::Forbidden);
        }
        let read = |value: String| setting.kind.read(&value).map_err(|error| ApiError::bad_request(format!("{}: {error}", setting.label)));
        let value = value.map(read).transpose()?;
        let same = changed.get(&id) == value.as_ref();
        match &value {
            Some(value) => _ = changed.insert(id.clone(), value.clone()),
            None => _ = changed.remove(&id),
        }
        if !same {
            to_keep.push((setting, value));
        }
    }
    if to_keep.is_empty() {
        return Ok(());
    }
    let after = Arc::new(Now::new(&settings.starts, changed));
    if after.access != before.access
        && let Some(address) = address
        && after.access.keeps_out(address)
    {
        return Err(ApiError::bad_request(match address.0 {
            Some(address) => format!("that would lock you out: it doesn't let in your own address, {address}"),
            None => "that would lock you out: this relay can't tell your address".to_owned(),
        }));
    }
    let events: Vec<_> = to_keep
        .iter()
        .map(|(setting, _)| {
            let name = format!("{}: {}", setting.part.name(), setting.label);
            let value = Some(setting.kind.shown(after.get(&setting.id)));
            actor.event(crate::audit::Kind::RelaySettingChanged, Details { value, ..Details::name(name) })
        })
        .collect();
    let trusted_days = i64::from(after.number(TRUSTED_BROWSERS));
    let now = auth::now();
    state
        .db
        .call(move |conn| {
            let tx = conn.unchecked_transaction()?;
            for (setting, value) in &to_keep {
                match value {
                    Some(value) => db::set_setting(&tx, &setting.id, value)?,
                    None => _ = tx.execute("DELETE FROM settings WHERE key = ?1", [&setting.id])?,
                }
            }
            db::shorten_trusted_devices(&tx, trusted_days, now)?;
            tx.commit()
        })
        .await?;
    let shut = after.access != before.access;
    settings.now.send_replace(Arc::clone(&after));
    for event in events {
        state.audit.record(event);
    }
    if shut {
        state.registry.close_refused(&after.access);
    }
    Ok(())
}

// ---- an account's own limits (crate::limits) ---------------------------------

/// Those there are, as they are for an account with these of its own: `start`
/// is everyone's.
pub fn limits(now: &Now, own: &Values) -> Vec<SettingView> {
    let limits = ALL.iter().filter(|setting| setting.part == Part::Limits);
    limits
        .map(|setting| {
            let relays = now.get(&setting.id);
            let value = own.get(&setting.id).map_or(relays, String::as_str);
            SettingView {
                id: setting.id.clone(),
                part: setting.part.name().to_owned(),
                label: setting.label.to_owned(),
                hint: setting.hint.to_owned(),
                kind: setting.kind.clone(),
                value: value.to_owned(),
                shown: setting.kind.shown(value),
                start: setting.kind.shown(relays),
                changed: own.contains_key(&setting.id),
                may: true,
            }
        })
        .collect()
}

/// A limit for one account; without a value, it's everyone's.
pub struct ReadLimit {
    pub id: String,
    pub value: Option<String>,
    pub label: &'static str,
    /// For people.
    pub shown: Option<String>,
}

pub fn read_limit(id: &str, value: Option<String>) -> Result<ReadLimit, ApiError> {
    let setting = ALL.iter().find(|setting| setting.part == Part::Limits && setting.id == id);
    let setting = setting.ok_or_else(|| ApiError::bad_request(format!("there's no limit {id:?}")))?;
    let read = |value: String| setting.kind.read(&value).map_err(|error| ApiError::bad_request(format!("{}: {error}", setting.label)));
    let value = value.map(read).transpose()?;
    let shown = value.as_deref().map(|value| setting.kind.shown(value));
    Ok(ReadLimit { id: setting.id.clone(), value, label: setting.label, shown })
}

// ---- for the pages and the terminal ------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingView {
    pub id: String,
    pub part: String,
    pub label: String,
    pub hint: String,
    pub kind: Kind,
    pub value: String,
    /// For people.
    pub shown: String,
    /// What it is until somebody changes it, for people.
    pub start: String,
    pub changed: bool,
    /// Whether whoever asked may change it.
    pub may: bool,
}

#[derive(Serialize)]
pub struct PartView {
    name: &'static str,
    about: &'static str,
}

#[derive(Serialize)]
pub struct View {
    parts: Vec<PartView>,
    settings: Vec<SettingView>,
    /// Where this was asked from, to put on a list.
    address: Option<String>,
}

pub fn all(settings: &Settings, may: impl Fn(Permission) -> bool) -> Vec<SettingView> {
    let now = settings.now();
    let view = |setting: &Setting| SettingView {
        id: setting.id.clone(),
        part: setting.part.name().to_owned(),
        label: setting.label.to_owned(),
        hint: setting.hint.to_owned(),
        kind: setting.kind.clone(),
        value: now.get(&setting.id).to_owned(),
        shown: setting.kind.shown(now.get(&setting.id)),
        start: setting.kind.shown(settings.starts.get(&setting.id).map_or("", String::as_str)),
        changed: now.changed.contains_key(&setting.id),
        may: may(permission(setting.part)),
    };
    ALL.iter().map(view).collect()
}

fn view(state: &AppState, operator: &Operator, address: Address) -> Json<View> {
    Json(View {
        parts: Part::ALL.map(|part| PartView { name: part.name(), about: part.about() }).into(),
        settings: all(&state.settings, |permission| operator.may(permission).is_ok()),
        address: address.0.map(|address| address.to_string()),
    })
}

pub async fn get(State(state): State<AppState>, address: Address, operator: Operator) -> Result<Json<View>, ApiError> {
    operator.may(Permission::SettingsSee)?;
    Ok(view(&state, &operator, address))
}

/// Requiring a second factor confines every account without one to setting
/// one up: whoever does needs one first, or they'd be confined too.
pub async fn set(
    State(state): State<AppState>,
    address: Address,
    client: Client,
    operator: Operator,
    Json(changes): Json<Changes>,
) -> Result<Json<View>, ApiError> {
    let actor = operator.acting(Permission::SettingsSee, &client)?;
    let on = |value: &Option<String>| value.as_deref().is_some_and(|value| Kind::Switch.read(value).as_deref() == Ok(ON));
    let requires = changes.get(TWO_FACTOR).is_some_and(on);
    if requires && !operator.0.account.mfa {
        return Err(ApiError::Conflict("set up a second factor on your own account first".into()));
    }
    change(&state, actor, Some(address), changes).await?;
    Ok(view(&state, &operator, address))
}

#[derive(Serialize)]
pub struct Recommended {
    settings: Said,
}

/// For setup, which passes over what's looser than Hawk's own whatever a
/// relay answers. Anyone may ask: it does before the machine is known here.
pub async fn recommended(State(state): State<AppState>) -> Json<Recommended> {
    Json(Recommended { settings: state.settings.now().recommended() })
}

#[cfg(test)]
mod tests {
    use hawk_client::recommended::stricter;

    use super::*;
    use crate::audit::tests::test_state;
    use crate::db::{AccountFlags, User};
    use crate::relay_groups::Powers;

    fn changes(all: &[(&str, Option<&str>)]) -> Changes {
        all.iter().map(|(id, value)| ((*id).to_owned(), value.map(str::to_owned))).collect()
    }

    fn at(address: &str) -> Address {
        Address(Some(address.parse().unwrap()))
    }

    #[test]
    fn a_browser_is_trusted_for_as_long_as_can_be() {
        let days = ALL.iter().find(|setting| setting.id == TRUSTED_BROWSERS).unwrap();
        assert_eq!(days.hawk, crate::trusted_devices::MAX_DAYS.to_string());
    }

    #[tokio::test]
    async fn the_environment_counts_until_somebody_changes_it() {
        let db = Db::open_in_memory();
        let env = |name: &str| (name == "HAWK_AUDIT_RETENTION_DAYS").then(|| "365".to_owned());
        assert_eq!(Settings::load(&db, env).await.unwrap().now().number(ACTIVITY), 365);
        db.call(|conn| db::set_setting(conn, ACTIVITY, "30")).await.unwrap();
        // One from some other version isn't used.
        db.call(|conn| db::set_setting(conn, BACKUPS, "plenty")).await.unwrap();
        let settings = Settings::load(&db, env).await.unwrap();
        assert_eq!((settings.now().number(ACTIVITY), settings.now().number(BACKUPS)), (30, 7));
        let wrong = Settings::load(&db, |name| (name == "HAWK_DENY_NETWORKS").then(|| "home".to_owned())).await;
        assert!(wrong.err().unwrap().starts_with("HAWK_DENY_NETWORKS: "));
    }

    #[tokio::test]
    async fn a_relay_starts_as_it_was_set_up() {
        let db = Db::open_in_memory();
        let load = async |all: &[(&str, &str)]| Settings::load(&db, |name| all.iter().find(|one| one.0 == name).map(|one| one.1.to_owned())).await;
        let settings = load(&[("HAWK_START", "public"), ("HAWK_SETTINGS", "limits.views=5; limits.results=1"), ("HAWK_RESULTS_MB", "2")]).await.unwrap();
        let now = settings.now();
        assert_eq!((now.get(JOINING_WHO), now.number("limits.views"), now.number("limits.results")), ("approved", 5, 2));
        // Nobody changed them: that's what they are here.
        assert!(!all(&settings, |_| true).iter().any(|one| one.changed));
        for wrong in [("HAWK_START", "secret"), ("HAWK_SETTINGS", "limits.cats=3"), ("HAWK_START", "custom")] {
            assert!(load(&[wrong]).await.err().unwrap().starts_with("HAWK_S"), "{wrong:?}");
        }
        // Once people use it, another Hawk's settings don't keep it from starting.
        db.call(|conn| conn.execute_batch("INSERT INTO users (email, password_hash, created_at) VALUES ('a@example.com', 'x', 0)")).await.unwrap();
        let settings = load(&[("HAWK_START", "custom"), ("HAWK_SETTINGS", "limits.cats=3; limits.views=5")]).await.unwrap();
        assert_eq!((settings.now().number("limits.views"), settings.now().get(JOINING_WHO)), (5, "invited"));
        assert!(load(&[("HAWK_SETTINGS", "limits.views=lots")]).await.is_err());
    }

    #[tokio::test]
    async fn a_change_is_kept_used_at_once_and_written_down() {
        let (state, mut events) = test_state();
        let set = |all: &[(&str, Option<&str>)]| change(&state, Actor::Terminal, None, changes(all));
        let mut heard = state.settings.watch();
        set(&[(ACTIVITY, Some("30")), (PRIVATE_ALERTS, Some("on"))]).await.unwrap();
        assert!(heard.has_changed().unwrap());
        heard.mark_unchanged();
        let now = state.settings.now();
        assert!(now.number(ACTIVITY) == 30 && now.on(PRIVATE_ALERTS));
        let again = Settings::load(&state.db, |_| None).await.unwrap();
        assert_eq!(again.now().number(ACTIVITY), 30);
        let said: Vec<_> = std::iter::from_fn(|| events.try_recv().ok()).map(|event| (event.details.name, event.details.value)).collect();
        assert!(said.contains(&(Some("Keeping: Activity".into()), Some("30 days".into()))), "{said:?}");
        // All or none, and nothing when nothing changes.
        assert!(set(&[(ACTIVITY, Some("60")), (BACKUPS, Some("0"))]).await.is_err());
        assert!(set(&[("keeping.secrets", Some("0"))]).await.is_err());
        set(&[(ACTIVITY, Some("30"))]).await.unwrap();
        assert!(!heard.has_changed().unwrap() && events.try_recv().is_err());
        // Back to how it started.
        set(&[(ACTIVITY, None)]).await.unwrap();
        assert_eq!(state.settings.now().number(ACTIVITY), 90);
        assert!(!all(&state.settings, |_| true).iter().any(|one| one.id == ACTIVITY && one.changed));
    }

    #[tokio::test]
    async fn each_part_takes_its_permission() {
        let (state, _events) = test_state();
        let by = |permissions: &str| User { id: 1, email: "a@example.com".into(), powers: Powers::read(permissions) };
        let client = Client::default();
        for setting in ALL.iter() {
            let change_it = |user: User, id: String| {
                let (state, client) = (&state, &client);
                async move {
                    change(state, Actor::Operator { user: &user, client }, None, [(id, None)].into()).await
                }
            };
            let part = permission(setting.part).id();
            assert!(change_it(by(part), setting.id.clone()).await.is_ok(), "{}", setting.id);
            let others: Vec<_> = Part::ALL.iter().map(|one| permission(*one).id()).filter(|id| *id != part).collect();
            assert!(matches!(change_it(by(&others.join(",")), setting.id.clone()).await, Err(ApiError::Forbidden)), "{}", setting.id);
        }
    }

    #[tokio::test]
    async fn nobody_shuts_themselves_out_but_the_terminal_can_undo_it() {
        let (state, _events) = test_state();
        let user = User { id: 1, email: "a@example.com".into(), powers: Powers::EVERYTHING };
        let client = Client::default();
        let actor = Actor::Operator { user: &user, client: &client };
        let here = at("192.0.2.7");
        let set = |id: &str, value: &str| change(&state, actor, Some(here), changes(&[(id, Some(value))]));
        for (id, value) in [(DENIED, "192.0.2.0/24"), (DASHBOARD, "10.0.0.0/8")] {
            assert!(matches!(set(id, value).await, Err(ApiError::BadRequest(error)) if error.contains("192.0.2.7")), "{id}");
        }
        let nowhere = change(&state, actor, Some(Address(None)), changes(&[(DENIED, Some("10.0.0.0/8"))])).await;
        assert!(nowhere.is_err());
        set(DASHBOARD, "192.0.2.0/24").await.unwrap();
        assert!(state.settings.now().access.keeps_out(at("203.0.113.9")));
        // Something else, from wherever they are.
        change(&state, actor, Some(at("203.0.113.9")), changes(&[(BACKUPS, Some("9"))])).await.unwrap();
        change(&state, Actor::Terminal, None, changes(&[(DASHBOARD, None)])).await.unwrap();
        assert!(!state.settings.now().access.keeps_out(at("203.0.113.9")));
    }

    #[tokio::test]
    async fn requiring_a_second_factor_takes_one() {
        let (state, _events) = test_state();
        let ask = |mfa: bool| {
            let current = auth::CurrentUser {
                user: User { id: 1, email: "a@example.com".into(), powers: Powers::EVERYTHING },
                session_id: 1,
                step_up_at: Some(auth::now()),
                account: AccountFlags { mfa, email_verified: true, passkeys: false },
            mfa_required: false,
            };
            set(State(state.clone()), at("192.0.2.7"), Client::default(), Operator(current), Json(changes(&[(TWO_FACTOR, Some(ON))])))
        };
        assert!(matches!(ask(false).await, Err(ApiError::Conflict(_))));
        let _ = ask(true).await.unwrap();
        assert!(state.settings.now().on(TWO_FACTOR));
    }

    #[tokio::test]
    async fn setup_is_only_told_what_is_stricter() {
        let (state, _events) = test_state();
        let set = |key: &str, value: &str| {
            change(&state, Actor::Terminal, None, changes(&[(&format!("{RECOMMENDED}{key}"), Some(value))]))
        };
        assert!(state.settings.now().recommended().is_empty());
        set("clipboard.mode", "off").await.unwrap();
        set("remote.access", "auto").await.unwrap(); // as Hawk does
        for (key, value) in [("clipboard.mode", "sync"), ("shell.enabled", "true"), ("other", "off")] {
            assert!(set(key, value).await.is_err(), "{key}");
        }
        let said = state.settings.now().recommended();
        assert_eq!(said, [("clipboard.mode".to_owned(), "off".to_owned())].into());
        assert_eq!(stricter(&said), said);
    }
}
