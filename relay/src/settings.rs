//! The relay's settings: what those who run it can change while it runs, in
//! the Admin tab, the app or `hawk-relay`. What it needs to start (its
//! address, certificate, folders, mail server) stays in its environment.
//!
//! All of them are in one table, [`ALL`]: the pages and the terminal draw
//! what the relay answers, so a new one takes a line there and nothing else.
//! A setting nobody has changed is what the environment says, or else Hawk's
//! own. Changed ones are in the database's `settings`, by their ids.
//!
//! None of them gives access to a machine, or moves one that's there.

use std::collections::BTreeMap;
use std::sync::{Arc, LazyLock};

use axum::Json;
use axum::extract::State;
use hawk_client::recommended::{CHOICES, Said};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, watch};
use tracing::error;

use crate::AppState;
use crate::access::{AccessLists, Address};
use crate::admin::Actor;
use crate::audit::{Client, Details};
use crate::auth::{self, Operator};
use crate::client_ip::Network;
use crate::db::{self, Db};
use crate::error::ApiError;
use crate::limits::{self, RESULTS};
use crate::relay_groups::Permission;
use crate::trusted_devices;

pub const JOINING_WHO: &str = "joining.who";
pub const JOINING_CONFIRMED: &str = "joining.confirmed-email";
pub const TWO_FACTOR: &str = "security.two-factor";
pub const TRUSTED_BROWSERS: &str = "security.trusted-browsers";
const DENIED: &str = "security.denied-networks";
const DASHBOARD: &str = "security.dashboard-networks";
/// What those who run the relay see (crate::sight).
pub const SEE_MACHINES: &str = "operators.machines";
pub const SEE_ACTIONS: &str = "operators.actions";
pub const PRIVATE_ALERTS: &str = "alerts.private";
pub const ACTIVITY: &str = "keeping.activity";
pub const BACKUP_HOURS: &str = "keeping.backup-hours";
pub const BACKUPS: &str = "keeping.backups";
/// Then the key, as in a machine's config.
const RECOMMENDED: &str = "recommended.";

pub const ON: &str = "on";
const OFF: &str = "off";
/// In one list: they're checked on every request.
const MAX_NETWORKS: usize = 256;

/// What a setting can be.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Kind {
    Switch,
    /// Values and what they're called.
    Choice { options: Vec<(String, String)> },
    Number {
        least: u32,
        most: u32,
        unit: String,
        /// What 0 means, when it isn't a number like others.
        zero: Option<String>,
    },
    /// Addresses and networks, by commas.
    Networks,
}

impl Kind {
    fn number(least: u32, most: u32, unit: &str, zero: Option<&str>) -> Self {
        Self::Number { least, most, unit: unit.to_owned(), zero: zero.map(str::to_owned) }
    }

    /// `text` as it's kept, or why it can't be.
    fn read(&self, text: &str) -> Result<String, String> {
        let text = text.trim();
        match self {
            Self::Switch => match text.to_lowercase().as_str() {
                "on" | "1" | "true" | "yes" => Ok(ON.to_owned()),
                "off" | "0" | "false" | "no" | "" => Ok(OFF.to_owned()),
                _ => Err(format!("{text:?} is neither on nor off")),
            },
            Self::Choice { options } => match options.iter().find(|(value, _)| value == text) {
                Some((value, _)) => Ok(value.clone()),
                None => {
                    let values: Vec<_> = options.iter().map(|(value, _)| value.as_str()).collect();
                    Err(format!("{text:?} isn't one of {}", values.join(", ")))
                }
            },
            Self::Number { least, most, .. } => match text.parse::<u32>() {
                Ok(number) if (*least..=*most).contains(&number) => Ok(number.to_string()),
                _ => Err(format!("{text:?} isn't a number from {least} to {most}")),
            },
            Self::Networks => {
                let networks = Network::parse_list(Some(text))?;
                if networks.len() > MAX_NETWORKS {
                    return Err(format!("at most {MAX_NETWORKS} networks in a list"));
                }
                Ok(networks.iter().map(Network::to_string).collect::<Vec<_>>().join(", "))
            }
        }
    }

    /// For people: "90 days", "For ever".
    fn shown(&self, value: &str) -> String {
        match self {
            Self::Switch => if value == ON { "On" } else { "Off" }.to_owned(),
            Self::Choice { options } => {
                options.iter().find(|(one, _)| one == value).map_or(value, |(_, name)| name).to_owned()
            }
            Self::Number { zero: Some(zero), .. } if value == "0" => zero.clone(),
            // Not "1 Mbit/".
            Self::Number { unit, .. } if value == "1" && !unit.contains('/') => format!("1 {}", unit.strip_suffix('s').unwrap_or(unit)),
            Self::Number { unit, .. } => format!("{value} {unit}"),
            Self::Networks if value.is_empty() => "None".to_owned(),
            Self::Networks => value.to_owned(),
        }
    }
}

struct Setting {
    id: String,
    part: Part,
    label: &'static str,
    hint: &'static str,
    kind: Kind,
    /// Until somebody changes it, unless `env` says otherwise.
    hawk: String,
    env: Option<&'static str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Joining,
    Security,
    Machines,
    Operators,
    Limits,
    Alerts,
    Keeping,
}

impl Part {
    const ALL: [Self; 7] =
        [Self::Joining, Self::Security, Self::Machines, Self::Operators, Self::Limits, Self::Alerts, Self::Keeping];

    fn name(self) -> &'static str {
        match self {
            Self::Joining => "Joining",
            Self::Security => "Security",
            Self::Machines => "New machines",
            Self::Operators => "What operators see",
            Self::Limits => "Limits",
            Self::Alerts => "Alerts",
            Self::Keeping => "Keeping",
        }
    }

    fn about(self) -> &'static str {
        match self {
            Self::Joining => "Who can have an account on this relay. An invite link always works.",
            Self::Security => "Who may use this relay, and how they prove it's them.",
            Self::Machines => {
                "What setup recommends to whoever adds a machine to this relay. It can only be stricter than Hawk's \
                 own, they can still choose otherwise, and machines already here keep what they have."
            }
            Self::Operators => {
                "What this relay shows those who run it, of everyone's machines. It's a courtesy: whoever has the \
                 server can find out who connects to what, and when. Screens, files and what's typed can't be read \
                 there either way."
            }
            Self::Limits => {
                "What each account can take up. One can be given its own, under Users. A lower limit takes nothing \
                 away: nothing is added until there's room."
            }
            Self::Alerts => "Where this relay may send them.",
            Self::Keeping => "What's kept, and how long.",
        }
    }

    /// What changing it takes.
    fn permission(self) -> Permission {
        match self {
            Self::Joining => Permission::SettingsJoining,
            Self::Security => Permission::SettingsSecurity,
            Self::Machines => Permission::SettingsMachines,
            Self::Operators => Permission::SettingsOperators,
            Self::Limits => Permission::SettingsLimits,
            Self::Alerts => Permission::SettingsAlerts,
            Self::Keeping => Permission::SettingsKeeping,
        }
    }
}

static ALL: LazyLock<Vec<Setting>> = LazyLock::new(|| {
    let one = |id: &str, part, label, hint, kind, hawk: &str, env| Setting {
        id: id.to_owned(),
        part,
        label,
        hint,
        kind,
        hawk: hawk.to_owned(),
        env,
    };
    let days = [("0", "Never"), ("1", "1 day"), ("7", "7 days"), ("30", "30 days")];
    let days = days.map(|(value, name)| (value.to_owned(), name.to_owned())).to_vec();
    let who = [("invited", "Only who's invited"), ("approved", "Anyone, once approved"), ("anyone", "Anyone")];
    let who = who.map(|(value, name)| (value.to_owned(), name.to_owned())).to_vec();
    let mut all = vec![
        one(
            JOINING_WHO,
            Part::Joining,
            "Who can join",
            "Without an invite, people ask from the sign-in page. Those who ask are approved in the Admin tab.",
            Kind::Choice { options: who },
            "invited",
            None,
        ),
        one(
            JOINING_CONFIRMED,
            Part::Joining,
            "Confirmed email needed",
            "Before the first sign-in, with a link. Only if this relay has a mail server, and not for those who run it.",
            Kind::Switch,
            ON,
            None,
        ),
        one(
            TWO_FACTOR,
            Part::Security,
            "Two-factor for every account",
            "An account without it can only set it up after signing in. Yours needs it first.",
            Kind::Switch,
            OFF,
            None,
        ),
        one(
            TRUSTED_BROWSERS,
            Part::Security,
            "Trust a browser for",
            "A trusted browser signs in without the second factor. Less applies to those already trusted.",
            Kind::Choice { options: days },
            &trusted_devices::MAX_DAYS.to_string(),
            None,
        ),
        one(
            DENIED,
            Part::Security,
            "Addresses kept out",
            "Addresses or networks that can't use this relay at all, machines included.",
            Kind::Networks,
            "",
            Some("HAWK_DENY_NETWORKS"),
        ),
        one(
            DASHBOARD,
            Part::Security,
            "Only these may open the dashboard",
            "With none, every address may. Machines still connect from anywhere.",
            Kind::Networks,
            "",
            Some("HAWK_DASHBOARD_ALLOW_NETWORKS"),
        ),
    ];
    // Hawk's own, and what's stricter; the rest can't be recommended.
    for choice in CHOICES {
        let hawk = choice.values.iter().position(|one| one.value == choice.hawk).unwrap_or(0);
        let options: Vec<_> = choice.values[hawk..].iter().map(|one| (one.value.to_owned(), one.name.to_owned())).collect();
        if options.len() > 1 {
            let id = format!("{RECOMMENDED}{}", choice.key);
            all.push(one(&id, Part::Machines, choice.label, "", Kind::Choice { options }, choice.hawk, None));
        }
    }
    all.extend([
        one(
            SEE_MACHINES,
            Part::Operators,
            "Names of machines, and which are online",
            "With whose they are, and the version they run.",
            Kind::Switch,
            OFF,
            None,
        ),
        one(
            SEE_ACTIONS,
            Part::Operators,
            "What's done on machines",
            "In the activity: views, terminals, files, shares, and by whom. Never what was in them.",
            Kind::Switch,
            OFF,
            None,
        ),
        one(
            limits::MACHINES,
            Part::Limits,
            "Machines",
            "In an account's fleet, whoever adds them. 0 for no limit.",
            Kind::number(0, 100_000, "machines", Some("No limit")),
            "0",
            None,
        ),
        one(
            limits::VIEWS,
            Part::Limits,
            "Machines open at once",
            "By one account, in all its tabs and apps. Numbers alone, as on the analytics page, don't count. 0 for no limit.",
            Kind::number(0, 10_000, "machines", Some("No limit")),
            "0",
            None,
        ),
        one(
            limits::BANDWIDTH,
            Part::Limits,
            "Bandwidth",
            "What an account sends and gets through this relay, all its views and files together. A picture on Auto \
             settles to it. 0 for no limit.",
            Kind::number(0, 100_000, "Mbit/s", Some("No limit")),
            "0",
            None,
        ),
        one(
            RESULTS,
            Part::Limits,
            "Room for scripts' results",
            "The oldest make way. 0 keeps none.",
            Kind::number(0, 1_000_000, "MB", Some("Keeps none")),
            "64",
            Some("HAWK_RESULTS_MB"),
        ),
        one(
            PRIVATE_ALERTS,
            Part::Alerts,
            "To addresses in this relay's own network",
            "And over plain http: your own ntfy, home automation. Every account can then make this relay call them.",
            Kind::Switch,
            OFF,
            Some("HAWK_ALERTS_PRIVATE"),
        ),
        one(
            ACTIVITY,
            Part::Keeping,
            "Activity",
            "0 keeps it for ever. Less deletes what's older, within the hour.",
            Kind::number(0, 36_500, "days", Some("For ever")),
            "90",
            Some("HAWK_AUDIT_RETENTION_DAYS"),
        ),
        one(
            BACKUP_HOURS,
            Part::Keeping,
            "A backup every",
            "Once the server has a folder for them (HAWK_BACKUP_DIR).",
            Kind::number(1, 24 * 365, "hours", None),
            "24",
            Some("HAWK_BACKUP_INTERVAL"),
        ),
        one(
            BACKUPS,
            Part::Keeping,
            "Backups kept",
            "The newest ones. Fewer deletes the rest when the next is made.",
            Kind::number(1, 10_000, "backups", None),
            "7",
            Some("HAWK_BACKUP_KEEP"),
        ),
    ]);
    all
});

type Values = BTreeMap<String, String>;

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
        let mut starts = Values::new();
        for setting in ALL.iter() {
            let given = setting.env.and_then(|name| Some((name, env(name).filter(|value| !value.trim().is_empty())?)));
            let start = match given {
                Some((name, value)) => setting.kind.read(&value).map_err(|error| format!("{name}: {error}"))?,
                None => setting.hawk.clone(),
            };
            starts.insert(setting.id.clone(), start);
        }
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
        if !actor.powers().may(setting.part.permission()) {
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
        may: may(setting.part.permission()),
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
    fn every_setting_can_be_what_it_starts_as() {
        for setting in ALL.iter() {
            assert_eq!(setting.kind.read(&setting.hawk).as_ref(), Ok(&setting.hawk), "{}", setting.id);
            assert_eq!(ALL.iter().filter(|other| other.id == setting.id).count(), 1, "{}", setting.id);
        }
    }

    #[test]
    fn values_are_checked_and_said_in_words() {
        let days = Kind::number(0, 100, "days", Some("For ever"));
        assert_eq!(days.read(" 007 "), Ok("7".into()));
        assert!(days.read("101").is_err() && days.read("-1").is_err() && days.read("").is_err());
        assert_eq!(["0", "1", "2"].map(|value| days.shown(value)), ["For ever", "1 day", "2 days"]);
        assert_eq!(Kind::Switch.read("1"), Ok(ON.into()));
        assert!(Kind::Switch.read("maybe").is_err());
        assert_eq!(Kind::Networks.read("10.0.0.0/8,192.0.2.7"), Ok("10.0.0.0/8, 192.0.2.7".into()));
        assert!(Kind::Networks.read("10.0.0.1/8").is_err());
        assert!(Kind::Networks.read(&vec!["192.0.2.7"; MAX_NETWORKS + 1].join(",")).is_err());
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
            let part = setting.part.permission().id();
            assert!(change_it(by(part), setting.id.clone()).await.is_ok(), "{}", setting.id);
            let others: Vec<_> = Part::ALL.iter().map(|one| one.permission().id()).filter(|id| *id != part).collect();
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
                account: AccountFlags { mfa, email_verified: true, mfa_required: false, passkeys: false },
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
