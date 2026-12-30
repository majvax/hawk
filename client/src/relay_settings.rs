//! The relay's settings: what they are, what each can be, and what they start
//! as on a relay for oneself, for the public or for a company. The relay keeps
//! and answers them (relay/src/settings.rs), and hawk-setup asks for them.
//!
//! What a relay starts as is only that: a way to fill in the settings. Nothing
//! asks for it afterwards, and every setting can be changed at any time.
//!
//! hawk-setup reads this file as its own, with `network` and `recommended`
//! beside it, so it takes nothing else of this crate.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

use crate::network::Network;
use crate::recommended::CHOICES;

pub const JOINING_WHO: &str = "joining.who";
pub const JOINING_CONFIRMED: &str = "joining.confirmed-email";
pub const TWO_FACTOR: &str = "security.two-factor";
pub const TRUSTED_BROWSERS: &str = "security.trusted-browsers";
pub const DENIED: &str = "security.denied-networks";
pub const DASHBOARD: &str = "security.dashboard-networks";
/// What those who run the relay see (crate::sight).
pub const SEE_MACHINES: &str = "operators.machines";
pub const SEE_ACTIONS: &str = "operators.actions";
pub const LIMIT_MACHINES: &str = "limits.machines";
pub const LIMIT_VIEWS: &str = "limits.views";
pub const LIMIT_BANDWIDTH: &str = "limits.bandwidth";
pub const LIMIT_RESULTS: &str = "limits.results";
pub const PRIVATE_ALERTS: &str = "alerts.private";
pub const ACTIVITY: &str = "keeping.activity";
pub const BACKUP_HOURS: &str = "keeping.backup-hours";
pub const BACKUPS: &str = "keeping.backups";
/// Then the key, as in a machine's config.
pub const RECOMMENDED: &str = "recommended.";

pub const ON: &str = "on";
pub const OFF: &str = "off";
/// In one list: they're checked on every request.
pub const MAX_NETWORKS: usize = 256;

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
    pub fn number(least: u32, most: u32, unit: &str, zero: Option<&str>) -> Self {
        Self::Number { least, most, unit: unit.to_owned(), zero: zero.map(str::to_owned) }
    }

    /// `text` as it's kept, or why it can't be.
    pub fn read(&self, text: &str) -> Result<String, String> {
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
    pub fn shown(&self, value: &str) -> String {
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

pub struct Setting {
    pub id: String,
    pub part: Part,
    pub label: &'static str,
    pub hint: &'static str,
    pub kind: Kind,
    /// Until somebody changes it, unless `env` says otherwise.
    pub hawk: String,
    pub env: Option<&'static str>,
    /// On a relay that starts as public, and as managed, when it isn't Hawk's
    /// own, which private has.
    public: Option<&'static str>,
    managed: Option<&'static str>,
}

impl Setting {
    fn public(self, value: &'static str) -> Self {
        Self { public: Some(value), ..self }
    }

    fn managed(self, value: &'static str) -> Self {
        Self { managed: Some(value), ..self }
    }

    /// What it is on a relay that starts as that. Custom says nothing.
    pub fn at(&self, start: Start) -> Option<&str> {
        match start {
            Start::Private => Some(&self.hawk),
            Start::Public => Some(self.public.unwrap_or(&self.hawk)),
            Start::Managed => Some(self.managed.unwrap_or(&self.hawk)),
            Start::Custom => None,
        }
    }

    /// Whether it isn't the same on every relay to begin with.
    pub fn varies(&self) -> bool {
        self.public.is_some() || self.managed.is_some()
    }

    /// For whoever has to answer it: what it can be.
    fn can_be(&self) -> String {
        match &self.kind {
            Kind::Switch => "on or off".to_owned(),
            Kind::Choice { options } => options.iter().map(|(value, _)| value.as_str()).collect::<Vec<_>>().join(", "),
            Kind::Number { least, most, unit, zero } => match zero {
                Some(zero) => format!("{least} to {most} {unit}, 0 for {:?}", zero.to_lowercase()),
                None => format!("{least} to {most} {unit}"),
            },
            Kind::Networks => "networks with commas between, or nothing".to_owned(),
        }
    }
}

/// What a relay is for: how its settings are filled in to begin with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    Private,
    Public,
    Managed,
    /// Nothing is filled in: each has to be answered.
    Custom,
}

impl Start {
    pub const ALL: [Self; 4] = [Self::Private, Self::Public, Self::Managed, Self::Custom];

    pub fn id(self) -> &'static str {
        match self {
            Self::Private => "private",
            Self::Public => "public",
            Self::Managed => "managed",
            Self::Custom => "custom",
        }
    }

    pub fn read(text: &str) -> Result<Self, String> {
        let text = text.trim().to_lowercase();
        let found = Self::ALL.into_iter().find(|start| start.id() == text);
        found.ok_or_else(|| format!("{text:?} isn't private, public, managed or custom"))
    }
}

/// Values by their settings' ids.
pub type Values = BTreeMap<String, String>;

/// `joining.who=approved; keeping.activity=365`, or one on each line.
pub fn read_list(text: &str) -> Result<Values, String> {
    let entries = text.split([';', '\n']).map(str::trim).filter(|entry| !entry.is_empty());
    let read = |entry: &str| match entry.split_once('=') {
        Some((id, value)) => Ok((id.trim().to_owned(), value.trim().to_owned())),
        None => Err(format!("{entry:?} isn't a setting, = and its value")),
    };
    entries.map(read).collect()
}

/// As [`read_list`] reads it.
pub fn write_list(values: &Values) -> String {
    values.iter().map(|(id, value)| format!("{id}={value}")).collect::<Vec<_>>().join("; ")
}

/// Every setting: those `given`, checked, and the rest as `start` has them.
/// With custom there is no rest: what's missing is the error.
pub fn fill(start: Start, given: &Values) -> Result<Values, String> {
    if let Some(unknown) = given.keys().find(|id| !ALL.iter().any(|setting| setting.id == **id)) {
        return Err(format!("there's no setting {unknown:?}"));
    }
    let (mut filled, mut missing) = (Values::new(), Vec::new());
    for setting in ALL.iter() {
        let value = match given.get(&setting.id) {
            Some(value) => setting.kind.read(value).map_err(|error| format!("{}: {error}", setting.id))?,
            None => match setting.at(start) {
                Some(value) => value.to_owned(),
                None => {
                    missing.push(format!("  {}  {}: {}", setting.id, setting.label, setting.can_be()));
                    continue;
                }
            },
        };
        filled.insert(setting.id.clone(), value);
    }
    if missing.is_empty() {
        return Ok(filled);
    }
    Err(format!("custom fills nothing in, and these still need a value:\n{}", missing.join("\n")))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Joining,
    Security,
    Machines,
    Operators,
    Limits,
    Alerts,
    Keeping,
}

impl Part {
    pub const ALL: [Self; 7] =
        [Self::Joining, Self::Security, Self::Machines, Self::Operators, Self::Limits, Self::Alerts, Self::Keeping];

    pub fn name(self) -> &'static str {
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

    pub fn about(self) -> &'static str {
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
}

pub static ALL: LazyLock<Vec<Setting>> = LazyLock::new(|| {
    let one = |id: &str, part, label, hint, kind, hawk: &str, env| Setting {
        id: id.to_owned(),
        part,
        label,
        hint,
        kind,
        hawk: hawk.to_owned(),
        env,
        public: None,
        managed: None,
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
        ).public("approved"),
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
        ).public("on").managed("on"),
        one(
            TRUSTED_BROWSERS,
            Part::Security,
            "Trust a browser for",
            "A trusted browser signs in without the second factor. Less applies to those already trusted.",
            Kind::Choice { options: days },
            "30",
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
        ).managed("on"),
        one(
            SEE_ACTIONS,
            Part::Operators,
            "What's done on machines",
            "In the activity: views, terminals, files, shares, and by whom. Never what was in them.",
            Kind::Switch,
            OFF,
            None,
        ).managed("on"),
        one(
            LIMIT_MACHINES,
            Part::Limits,
            "Machines",
            "In an account's fleet, whoever adds them. 0 for no limit.",
            Kind::number(0, 100_000, "machines", Some("No limit")),
            "0",
            None,
        ).public("10"),
        one(
            LIMIT_VIEWS,
            Part::Limits,
            "Machines open at once",
            "By one account, in all its tabs and apps. Numbers alone, as on the analytics page, don't count. 0 for no limit.",
            Kind::number(0, 10_000, "machines", Some("No limit")),
            "0",
            None,
        ).public("3"),
        one(
            LIMIT_BANDWIDTH,
            Part::Limits,
            "Bandwidth",
            "What an account sends and gets through this relay, all its views and files together. A picture on Auto \
             settles to it. 0 for no limit.",
            Kind::number(0, 100_000, "Mbit/s", Some("No limit")),
            "0",
            None,
        ).public("50"),
        one(
            LIMIT_RESULTS,
            Part::Limits,
            "Room for scripts' results",
            "The oldest make way. 0 keeps none.",
            Kind::number(0, 1_000_000, "MB", Some("Keeps none")),
            "64",
            Some("HAWK_RESULTS_MB"),
        ).public("16").managed("256"),
        one(
            PRIVATE_ALERTS,
            Part::Alerts,
            "Alerts to its own network",
            "And over plain http: your own ntfy, home automation. Every account can then make this relay call them.",
            Kind::Switch,
            OFF,
            Some("HAWK_ALERTS_PRIVATE"),
        ).managed("on"),
        one(
            ACTIVITY,
            Part::Keeping,
            "Activity",
            "0 keeps it for ever. Less deletes what's older, within the hour.",
            Kind::number(0, 36_500, "days", Some("For ever")),
            "90",
            Some("HAWK_AUDIT_RETENTION_DAYS"),
        ).managed("365"),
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
        ).managed("30"),
    ]);
    all
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_setting_can_be_what_it_starts_as() {
        for setting in ALL.iter() {
            for start in [Start::Private, Start::Public, Start::Managed] {
                let value = setting.at(start).unwrap();
                assert_eq!(setting.kind.read(value).as_deref(), Ok(value), "{} {start:?}", setting.id);
            }
            assert_eq!(setting.at(Start::Private), Some(&*setting.hawk));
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

    #[test]
    fn a_start_fills_in_what_nobody_gave() {
        let given = read_list("limits.machines = 25;\n security.denied-networks=10.0.0.0/8,192.0.2.7;").unwrap();
        let filled = fill(Start::Public, &given).unwrap();
        let get = |id: &str| filled[id].as_str();
        assert_eq!((get(JOINING_WHO), get(LIMIT_MACHINES), get(LIMIT_VIEWS)), ("approved", "25", "3"));
        assert_eq!(filled.len(), ALL.len());
        assert_eq!(read_list(&write_list(&filled)).as_ref(), Ok(&filled));
        assert_eq!(fill(Start::Managed, &Values::new()).unwrap()[SEE_MACHINES], ON);
        for wrong in ["limits.machines=many", "limits.cats=3"] {
            assert!(fill(Start::Public, &read_list(wrong).unwrap()).is_err(), "{wrong}");
        }
        assert!(read_list("limits.machines").is_err());
    }

    #[test]
    fn custom_takes_an_answer_to_each() {
        let mut given = fill(Start::Private, &Values::new()).unwrap();
        assert_eq!(fill(Start::Custom, &given).as_ref(), Ok(&given));
        given.remove(JOINING_WHO);
        given.remove(LIMIT_VIEWS);
        let missing = fill(Start::Custom, &given).unwrap_err();
        assert!(missing.contains("joining.who  Who can join: invited, approved, anyone"), "{missing}");
        assert!(missing.contains("limits.views  ") && missing.lines().count() == 3, "{missing}");
    }
}
