//! This machine's own settings, `config.toml`: what viewers may do here,
//! whatever the relay says. Those who may can change most of them from the
//! dashboard too, sealed end to end, or for the whole fleet it's in, whose
//! signed list says so (client/src/fleet.rs). What the fleet says counts more
//! than the file.
//!
//! From afar they can always be made stricter. What lets people do more is for
//! the machine to allow: `[[remote]] loosen`, which only someone here can turn on.
//! It can also have it wait a while first, as it can with people who are given
//! something new here (access.rs). `[[locked]]` keeps a setting to the machine
//! altogether.
//!
//! The file, its rules and what the dashboard is sent are
//! agent/windows/service/config.hpp's and config_sync.hpp's: change them together.
//! A setting is one entry in [`SETTINGS`], and nothing else.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::time::Duration;

use hawk_client::api::RelayAddress;
use hawk_client::crypto::{sha256, to_base64};
use hawk_client::fleet::Inner;
use hawk_client::recommended::{CHOICES, Said};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table};

use crate::screen::clipboard::MOST_TEXT;
use crate::state::write;

/// A path or a command line.
const MAX_TEXT: usize = 1024;
const LOCKED: &str = "locked";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Value {
    Flag(bool),
    Number(u64),
    Text(String),
}

enum Kind {
    Flag(bool),
    Number { default: u64, min: u64, max: u64, unit: &'static str },
    Choice { default: &'static str, of: &'static [&'static str] },
    Text { check: fn(&str) -> Result<(), &'static str> },
}

/// Who can change it from afar, and to what.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Afar {
    /// Whoever may change the config.
    Any,
    /// Except to its loosest value, which lets people do more: that takes
    /// [`LOOSEN`], and that they may.
    Stricter,
    /// Only to a choice further on, or a higher number, and never back.
    Onwards,
    /// Nobody, unless `[[locked]]` leaves it out.
    None,
}

struct Setting {
    /// The table, a dot, the key.
    key: &'static str,
    kind: Kind,
    description: &'static str,
    /// Takes effect at once, rather than when the agent next starts.
    live: bool,
    afar: Afar,
    /// What it is when its table makes no sense, where the default would
    /// allow more than was meant.
    broken: Option<Value>,
}

/// Whether what lets people do more can be turned on from afar.
const LOOSEN: &str = "remote.loosen";

/// The same for people who are given something new.
const ACCESS: &str = "remote.access";
const WAIT: &str = "remote.wait_hours";

const HERE: &str = "machine";

/// hawk-setup reads it, and the two after it, in the file.
const CHANNEL: &str = "update.channel";

/// When something new from afar counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Takes {
    Now,
    /// Once it's been here for a while, for whoever could stop it.
    Later,
    /// Once someone at the machine says so.
    Here,
}

/// That, for each thing it's about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Terms {
    pub access: Takes,
    /// `Here` is never, for those: they're this machine's own to say then.
    pub looser: Takes,
    /// How long later is (s).
    pub wait: i64,
}

/// What a machine's fleets say of its settings.
#[derive(Debug, Default, Clone)]
pub struct Above {
    /// The one it's in first, then the one that's in, and so on.
    pub fleets: Vec<Inner>,
    /// The looser settings that haven't been here for long.
    pub new: BTreeSet<String>,
}

const QUALITIES: &[&str] = &["auto", "low", "balanced", "high", "max"];

/// In the order the dashboard shows them, a table at a time.
const SETTINGS: &[Setting] = &[
    Setting {
        key: "clipboard.mode",
        kind: Kind::Choice { default: "pull", of: &["off", "pull", "sync"] },
        description: "What viewers may do with this machine's clipboard: off, pull (paste in, and read it when asked) \
                      or sync (pull, plus every copy here is sent to them).",
        live: true,
        afar: Afar::Any,
        broken: Some(Value::Text(String::new())), // which is off
    },
    Setting {
        key: "clipboard.max_size",
        kind: Kind::Number { default: MOST_TEXT as u64, min: 1, max: MOST_TEXT as u64, unit: "bytes" },
        description: "The most text taken or sent at once.",
        live: true,
        afar: Afar::Any,
        broken: None,
    },
    Setting {
        key: "clipboard.images",
        kind: Kind::Flag(true),
        description: "Pictures too, not only text: copied images go as PNG, up to 8 MB each, the same ways text does.",
        live: true,
        afar: Afar::Any,
        broken: None,
    },
    Setting {
        key: "audio.enabled",
        kind: Kind::Flag(true),
        description: "Send what this computer plays to everyone watching who may hear it, with the picture.",
        live: true,
        afar: Afar::Any,
        broken: Some(Value::Flag(false)),
    },
    Setting {
        key: "stream.quality",
        kind: Kind::Choice { default: "auto", of: QUALITIES },
        description: "How the picture is encoded until a viewer with control picks otherwise: auto (follows the \
                      connection), low (1 Mbps, 30 fps), balanced (4 Mbps), high (8 Mbps) or max (16 Mbps).",
        live: true,
        afar: Afar::Any,
        broken: None,
    },
    Setting {
        key: "displays.shareable",
        kind: Kind::Choice { default: "all", of: &["all", "primary"] },
        description: "Which screens viewers can see and choose from: all, or only the primary one. The others aren't \
                      even listed.",
        live: true,
        afar: Afar::Stricter,
        broken: Some(Value::Text(String::new())), // which isn't "all"
    },
    Setting {
        key: "files.enabled",
        kind: Kind::Flag(false),
        description: "File transfer into and out of the drop folder, for those who may.",
        live: true,
        afar: Afar::Stricter,
        broken: Some(Value::Flag(false)),
    },
    Setting {
        key: "files.drop_dir",
        kind: Kind::Text { check: folder },
        description: "Where files land and are fetched from. Empty: Hawk, in the downloads of the account it's done as.",
        live: true,
        afar: Afar::None,
        broken: None,
    },
    Setting {
        key: "files.max_size",
        kind: Kind::Number { default: 1 << 30, min: 1, max: 64 << 30, unit: "bytes" },
        description: "The largest file sent either way.",
        live: true,
        afar: Afar::Any,
        broken: None,
    },
    Setting {
        key: "shell.enabled",
        kind: Kind::Flag(false),
        description: "Terminals as whoever is signed in, for those who may open them.",
        live: true,
        afar: Afar::Stricter,
        broken: Some(Value::Flag(false)),
    },
    Setting {
        key: "shell.command",
        kind: Kind::Text { check: any },
        description: "What a shell runs when none of the installed ones is chosen. Empty: the account's login shell.",
        live: true,
        afar: Afar::None,
        broken: None,
    },
    Setting {
        key: "shell.system",
        kind: Kind::Flag(false),
        description: "Terminals and scripts as root too, for those who may.",
        live: true,
        afar: Afar::Stricter,
        broken: Some(Value::Flag(false)),
    },
    Setting {
        key: "shell.keep_minutes",
        kind: Kind::Number { default: 480, min: 0, max: 7 * 24 * 60, unit: "minutes" },
        description: "How long a shell keeps running after its viewer leaves, to come back to. 0 ends it at once.",
        live: true,
        afar: Afar::Any,
        broken: None,
    },
    Setting {
        key: "scripts.enabled",
        kind: Kind::Flag(true),
        description: "Scripts sent from the dashboard, for those who may run them. Off wherever \
                      shell.enabled is.",
        live: true,
        afar: Afar::Stricter,
        broken: Some(Value::Flag(false)),
    },
    Setting {
        key: "metrics.enabled",
        kind: Kind::Flag(true),
        description: "Sample this machine's health and keep its history here, for the Analytics tab.",
        live: true,
        afar: Afar::Any,
        broken: None,
    },
    Setting {
        key: "metrics.history_days",
        kind: Kind::Number { default: 7, min: 1, max: 90, unit: "days" },
        description: "How long the history is kept.",
        live: true,
        afar: Afar::Any,
        broken: None,
    },
    Setting {
        key: "update.policy",
        kind: Kind::Choice { default: "notify", of: &["auto", "notify", "off"] },
        description: "New versions of Hawk: auto (installed as they come), notify (whoever may installs them from the \
                      dashboard) or off. Only someone at the machine can set it back.",
        live: true,
        afar: Afar::Onwards,
        broken: None,
    },
    Setting {
        key: "update.check_hours",
        kind: Kind::Number { default: 24, min: 1, max: 30 * 24, unit: "hours" },
        description: "How often to look for one.",
        live: true,
        afar: Afar::Any,
        broken: None,
    },
    Setting {
        key: CHANNEL,
        kind: Kind::Choice { default: "", of: &["stable", "beta"] },
        description: "Stable or beta releases. Unset: the channel this build came from.",
        live: true,
        afar: Afar::Any,
        broken: None,
    },
    Setting {
        key: "update.manifest_url",
        kind: Kind::Text { check: any },
        description: "Where releases are announced. Empty: the feed this build came from.",
        live: true,
        afar: Afar::None,
        broken: None,
    },
    Setting {
        key: "update.public_key",
        kind: Kind::Text { check: any },
        description: "The key releases are signed with. Empty: the one this build trusts.",
        live: true,
        afar: Afar::None,
        broken: None,
    },
    Setting {
        key: "relay.url",
        kind: Kind::Text { check: relay },
        description: "The relay this machine connects to.",
        live: false,
        afar: Afar::None,
        broken: None,
    },
    Setting {
        key: LOOSEN,
        kind: Kind::Choice { default: HERE, of: &["auto", "wait", HERE] },
        description: "Whether what lets people do more (terminals, files, every screen) can be turned on from afar \
                      too: auto, wait (only by its fleet, and after wait_hours) or only at the machine. Only someone \
                      at the machine can set it back.",
        live: true,
        afar: Afar::Onwards,
        broken: None,
    },
    Setting {
        key: ACCESS,
        kind: Kind::Choice { default: "auto", of: &["auto", "wait", "accept"] },
        description: "When someone who is given access here, or more of it, has it: auto (at once), wait (after \
                      wait_hours) or accept (once someone at the machine accepts it). Only someone at the machine \
                      can set it back.",
        live: true,
        afar: Afar::Onwards,
        broken: Some(Value::Text(String::new())), // which is none of them, so as strict as can be
    },
    Setting {
        key: WAIT,
        kind: Kind::Number { default: 24, min: 1, max: 30 * 24, unit: "hours" },
        description: "How long that is. Only someone at the machine can make it shorter.",
        live: true,
        afar: Afar::Onwards,
        broken: None,
    },
];

fn any(_: &str) -> Result<(), &'static str> {
    Ok(())
}

/// One the user can name, never one relative to wherever this runs.
fn folder(path: &str) -> Result<(), &'static str> {
    let good = path.is_empty() || path.starts_with('/') || path.starts_with("~/");
    if good { Ok(()) } else { Err("has to start with / or ~/") }
}

fn relay(url: &str) -> Result<(), &'static str> {
    let good = url.is_empty() || (url.starts_with("wss://") || url.starts_with("ws://")) && RelayAddress::parse(url).is_ok();
    if good { Ok(()) } else { Err("isn't an address that starts with wss://") }
}

impl Setting {
    fn default(&self) -> Value {
        match self.kind {
            Kind::Flag(default) => Value::Flag(default),
            Kind::Number { default, .. } => Value::Number(default),
            Kind::Choice { default, .. } => Value::Text(default.to_owned()),
            Kind::Text { .. } => Value::Text(String::new()),
        }
    }

    /// As a fleet's list has it, or as strict as it gets if that makes no sense.
    /// None if it doesn't matter then.
    fn read(&self, said: &str) -> Option<Value> {
        self.parse(said).or_else(|| self.strictest())
    }

    fn parse(&self, said: &str) -> Option<Value> {
        let value = match self.kind {
            Kind::Flag(_) => said.parse().ok().map(Value::Flag),
            Kind::Number { .. } => said.parse().ok().map(Value::Number),
            Kind::Choice { .. } | Kind::Text { .. } => Some(Value::Text(said.to_owned())),
        };
        value.filter(|value| self.check(value).is_ok())
    }

    /// Whether it lets people do more than its other values.
    fn is_loose(&self, value: &Value) -> bool {
        self.afar == Afar::Stricter
            && match self.kind {
                Kind::Choice { of, .. } => *value == Value::Text(of[0].to_owned()),
                _ => *value == Value::Flag(true),
            }
    }

    fn strictest(&self) -> Option<Value> {
        match (self.afar, &self.kind) {
            (Afar::Stricter, Kind::Choice { of, .. }) => of.last().map(|last| Value::Text((*last).to_owned())),
            (Afar::Stricter, _) => Some(Value::Flag(false)),
            _ => None,
        }
    }

    /// How far on a choice is, or a number. Something else is as far as it goes.
    fn place(&self, value: &Value) -> u64 {
        match (&self.kind, value) {
            (Kind::Choice { of, .. }, Value::Text(text)) => of.iter().position(|choice| choice == text).unwrap_or(of.len()) as u64,
            (Kind::Number { .. }, Value::Number(number)) => *number,
            _ => u64::MAX,
        }
    }

    fn table(&self) -> &'static str {
        self.key.split_once('.').expect("every key has a table").0
    }

    fn name(&self) -> &'static str {
        self.key.split_once('.').expect("every key has a table").1
    }

    /// Why it can't be this, if so.
    fn check(&self, value: &Value) -> Result<(), String> {
        let key = self.key;
        match (&self.kind, value) {
            (Kind::Flag(_), Value::Flag(_)) => Ok(()),
            (Kind::Flag(_), _) => Err(format!("{key} is on or off")),
            (Kind::Number { min, max, .. }, Value::Number(number)) if (min..=max).contains(&number) => Ok(()),
            (Kind::Number { min, max, .. }, _) => Err(format!("{key} must be a whole number from {min} to {max}")),
            (Kind::Choice { of, .. }, Value::Text(text)) if of.contains(&text.as_str()) => Ok(()),
            (Kind::Choice { of, .. }, _) => Err(format!("{key} must be one of {}", of.join(", "))),
            // As TOML has it: no control character but a tab.
            (Kind::Text { check }, Value::Text(text))
                if text.len() <= MAX_TEXT && !text.bytes().any(|c| c < b' ' && c != b'\t' || c == 0x7f) =>
            {
                check(text).map_err(|why| format!("{key} {why}"))
            }
            (Kind::Text { .. }, _) => Err(format!("{key} must be one line of at most {MAX_TEXT} bytes")),
        }
    }
}

fn find(key: &str) -> Option<&'static Setting> {
    SETTINGS.iter().find(|setting| setting.key == key)
}

/// What viewers may have of the clipboard, unless it's off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Clipboard {
    /// Every copy is sent to them.
    pub sync: bool,
    pub pictures: bool,
    /// In bytes.
    pub most_text: usize,
}

/// What's done about new versions of Hawk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewVersions {
    Install,
    /// Said, to whoever may install them.
    Tell,
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Updates {
    pub new_versions: NewVersions,
    /// How often it's looked for one.
    pub every: Duration,
}

/// See [`Config::parts`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parts {
    pub shells: bool,
    pub scripts: bool,
    /// Where they are, and how large they may be.
    pub files: Option<(String, u64)>,
    pub clipboard: Option<Clipboard>,
    pub history_days: Option<u32>,
}

/// What the file says, with defaults for what it leaves out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    values: BTreeMap<&'static str, Value>,
    /// None for each setting's own.
    locked: Option<Vec<String>>,
    /// Something is wrong with the file, so nothing in it can be loosened. What
    /// its fleet makes stricter still holds.
    mistaken: bool,
    /// The settings its fleet decides, each with the name of the one that says it.
    fleets: BTreeMap<&'static str, String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            values: SETTINGS.iter().map(|setting| (setting.key, setting.default())).collect(),
            locked: None,
            mistaken: false,
            fleets: BTreeMap::new(),
        }
    }
}

impl Config {
    fn flag(&self, key: &str) -> bool {
        self.values[key] == Value::Flag(true)
    }

    fn number(&self, key: &str) -> u64 {
        if let Value::Number(number) = self.values[key] { number } else { 0 }
    }

    fn text(&self, key: &str) -> &str {
        if let Value::Text(text) = &self.values[key] { text } else { "" }
    }

    pub fn quality(&self) -> &str {
        self.text("stream.quality")
    }

    /// The settings [`crate::unix`] asks about, as they are.
    pub fn chosen(&self) -> Said {
        let text = |value: &Value| match value {
            Value::Flag(flag) => flag.to_string(),
            Value::Number(number) => number.to_string(),
            Value::Text(text) => text.clone(),
        };
        CHOICES.iter().filter_map(|choice| Some((choice.key.to_owned(), text(self.values.get(choice.key)?)))).collect()
    }

    /// The fleets that decide some of them, by setting.
    pub fn by_fleets(&self) -> BTreeMap<String, String> {
        self.fleets.iter().map(|(key, name)| ((*key).to_owned(), name.clone())).collect()
    }

    pub fn only_primary(&self) -> bool {
        self.text("displays.shareable") != "all"
    }

    pub fn clipboard(&self) -> Option<Clipboard> {
        let sync = match self.text("clipboard.mode") {
            "sync" => true,
            "pull" => false,
            _ => return None,
        };
        let most_text = usize::try_from(self.number("clipboard.max_size")).unwrap_or(MOST_TEXT);
        Some(Clipboard { sync, pictures: self.flag("clipboard.images"), most_text })
    }

    /// Whether viewers hear what it plays.
    pub fn sound(&self) -> bool {
        self.flag("audio.enabled")
    }

    pub fn files(&self) -> bool {
        self.flag("files.enabled")
    }

    /// As it's written: files.rs has what it means.
    pub fn drop_folder(&self) -> &str {
        self.text("files.drop_dir")
    }

    pub fn max_file_size(&self) -> u64 {
        self.number("files.max_size")
    }

    pub fn shells(&self) -> bool {
        self.flag("shell.enabled")
    }

    /// None for the login shell.
    pub fn shell_command(&self) -> Option<&str> {
        Some(self.text("shell.command").trim()).filter(|command| !command.is_empty())
    }

    pub fn root_shells(&self) -> bool {
        self.shells() && self.flag("shell.system")
    }

    pub fn keep_minutes(&self) -> u64 {
        self.number("shell.keep_minutes")
    }

    pub fn scripts(&self) -> bool {
        self.shells() && self.flag("scripts.enabled")
    }

    /// None when it isn't to measure itself.
    pub fn history_days(&self) -> Option<u32> {
        self.flag("metrics.enabled").then(|| self.number("metrics.history_days").try_into().unwrap_or(1))
    }

    pub fn updates(&self) -> Updates {
        let new_versions = match self.text("update.policy") {
            "auto" => NewVersions::Install,
            "off" => NewVersions::Off,
            _ => NewVersions::Tell,
        };
        Updates { new_versions, every: Duration::from_secs(self.number("update.check_hours") * 3600) }
    }

    /// What the agent has running because of it.
    pub fn parts(&self) -> Parts {
        Parts {
            shells: self.shells(),
            scripts: self.scripts(),
            files: self.files().then(|| (self.drop_folder().to_owned(), self.max_file_size())),
            clipboard: self.clipboard(),
            history_days: self.history_days(),
        }
    }

    /// Goes by these from now on, whatever the file says.
    pub fn hold(&mut self, changes: &BTreeMap<String, Value>) {
        for (key, value) in changes {
            self.values.extend(find(key).map(|setting| (setting.key, value.clone())));
        }
    }

    pub fn relay(&self) -> Option<RelayAddress> {
        Some(self.text("relay.url")).filter(|url| !url.is_empty()).and_then(|url| RelayAddress::parse(url).ok())
    }

    /// What it goes by, with what its fleets say.
    pub fn within(&self, above: &Above) -> Self {
        let mut config = self.clone();
        for fleet in &above.fleets {
            for (key, said) in fleet.settings.iter() {
                let theirs = |setting: &&Setting| matches!(setting.afar, Afar::Any | Afar::Stricter) && setting.key != CHANNEL;
                let Some(setting) = find(key).filter(theirs) else { continue };
                if config.fleets.contains_key(setting.key) || (!self.mistaken && self.is_locked(setting)) {
                    continue;
                }
                let Some(mut value) = setting.read(&said.value) else { continue };
                if setting.is_loose(&value) {
                    if !said.looser {
                        value = setting.strictest().expect("it has a looser one");
                    } else if match self.terms().looser {
                        Takes::Now => false,
                        Takes::Later => above.new.contains(key),
                        Takes::Here => true,
                    } {
                        // Its own stands, and what's further up has no say.
                        config.fleets.insert(setting.key, String::new());
                        continue;
                    }
                }
                config.values.insert(setting.key, value);
                config.fleets.insert(setting.key, fleet.name.clone());
            }
        }
        config.fleets.retain(|_, name| !name.is_empty());
        config
    }

    /// When what's new from afar counts.
    pub fn terms(&self) -> Terms {
        let takes = |key| match find(key).expect("it's a setting").place(&self.values[key]) {
            0 => Takes::Now,
            1 => Takes::Later,
            _ => Takes::Here,
        };
        let wait = i64::try_from(self.number(WAIT)).unwrap_or(i64::MAX).saturating_mul(3600);
        Terms { access: takes(ACCESS), looser: if self.mistaken { Takes::Here } else { takes(LOOSEN) }, wait }
    }

    /// What its fleets make stricter for good: see [`Afar::Onwards`].
    pub fn onwards(&self, above: &Above) -> BTreeMap<String, Value> {
        let mut changes = BTreeMap::new();
        for (key, said) in above.fleets.iter().flat_map(|fleet| fleet.settings.iter()) {
            let Some(setting) = find(key).filter(|setting| setting.afar == Afar::Onwards) else { continue };
            let Some(value) = setting.parse(&said.value) else { continue };
            let now = changes.get(key).unwrap_or(&self.values[setting.key]);
            if !self.is_locked(setting) && setting.place(&value) > setting.place(now) {
                changes.insert(key.to_owned(), value);
            }
        }
        changes
    }

    /// Whether someone from afar can't make it this, as it is.
    fn refuses(&self, setting: &Setting, may_loosen: bool, value: &Value) -> bool {
        match setting.afar {
            Afar::Stricter => setting.is_loose(value) && !(may_loosen && self.terms().looser == Takes::Now),
            Afar::Onwards => setting.place(value) < setting.place(&self.values[setting.key]),
            Afar::Any | Afar::None => false,
        }
    }

    /// Those of a few that it does, to say so beforehand.
    fn refused(&self, setting: &Setting, may_loosen: bool) -> Vec<Value> {
        let all = match setting.kind {
            Kind::Flag(_) => vec![Value::Flag(true), Value::Flag(false)],
            Kind::Choice { of, .. } => of.iter().map(|choice| Value::Text((*choice).to_owned())).collect(),
            _ => Vec::new(),
        };
        all.into_iter().filter(|value| self.refuses(setting, may_loosen, value)).collect()
    }

    /// Whether the dashboard may only read it. A list that locks shells locks
    /// scripts too, and one that locks what a shell is, root's.
    fn is_locked(&self, setting: &Setting) -> bool {
        let Some(locked) = &self.locked else { return setting.afar == Afar::None };
        let listed = |key: &str| locked.iter().any(|name| name == key);
        listed(setting.key)
            || match setting.key {
                "scripts.enabled" => listed("shell.enabled"),
                "shell.system" => listed("shell.enabled") || listed("shell.command"),
                _ => false,
            }
    }

    fn lock_all(&mut self) {
        self.mistaken = true;
        self.locked = Some(SETTINGS.iter().map(|setting| setting.key.to_owned()).collect());
    }

    /// As little as anything could have meant.
    fn broken() -> Self {
        let mut config = Self::default();
        for setting in SETTINGS {
            config.values.extend(setting.broken.clone().map(|value| (setting.key, value)));
        }
        config.lock_all();
        config
    }

    /// The first thing wrong with it, if anything is.
    fn parse(text: &str) -> Result<Self, String> {
        let (config, wrong) = Self::read(&document(text)?);
        wrong.into_iter().next().map_or(Ok(config), |(_, why)| Err(why))
    }

    /// And the tables with something wrong, which are as if broken.
    fn read(document: &DocumentMut) -> (Self, Vec<(String, String)>) {
        let mut config = Self::default();
        let mut wrong = Vec::new();
        for (name, item) in document.iter() {
            if let Err(why) = config.read_table(name, item) {
                for setting in SETTINGS.iter().filter(|setting| setting.table() == name) {
                    let value = setting.broken.clone().unwrap_or_else(|| setting.default());
                    config.values.insert(setting.key, value);
                }
                if name == LOCKED || !SETTINGS.iter().any(|setting| setting.table() == name) {
                    config.lock_all();
                }
                wrong.push((name.to_owned(), why));
            }
        }
        (config, wrong)
    }

    fn read_table(&mut self, name: &str, item: &Item) -> Result<(), String> {
        if name != LOCKED && !SETTINGS.iter().any(|setting| setting.table() == name) {
            return Err(format!("[[{name}]] isn't one of its tables"));
        }
        let tables = item.as_array_of_tables().ok_or_else(|| format!("{name} has to be written [[{name}]]"))?;
        if tables.len() > 1 {
            return Err(format!("there's more than one [[{name}]] table"));
        }
        for (key, item) in tables.iter().flat_map(Table::iter) {
            if (name, key) == (LOCKED, "keys") {
                self.locked = Some(locked_keys(item)?);
                continue;
            }
            let full = format!("{name}.{key}");
            let setting = find(&full).ok_or_else(|| format!("there's no setting {full}"))?;
            let value = value_of(item).ok_or_else(|| format!("{full} isn't a single value"))?;
            setting.check(&value)?;
            self.values.insert(setting.key, value);
        }
        Ok(())
    }
}

/// Only names of settings: a typo would otherwise unlock what it meant to
/// lock, unnoticed.
fn locked_keys(item: &Item) -> Result<Vec<String>, String> {
    let keys = item.as_array().ok_or("locked.keys isn't a list")?;
    let read = |key: &toml_edit::Value| {
        let key = key.as_str().ok_or("locked.keys has something that isn't text")?;
        find(key).map(|_| key.to_owned()).ok_or_else(|| format!("locked names {key:?}, which isn't a setting"))
    };
    keys.iter().map(read).collect()
}

fn value_of(item: &Item) -> Option<Value> {
    if let Some(flag) = item.as_bool() {
        return Some(Value::Flag(flag));
    }
    match item.as_integer() {
        Some(number) => u64::try_from(number).ok().map(Value::Number),
        None => item.as_str().map(|text| Value::Text(text.to_owned())),
    }
}

fn document(text: &str) -> Result<DocumentMut, String> {
    text.parse().map_err(|error| format!("it doesn't parse: {error}"))
}

/// Puts it in its table, leaving everything else as it was written, with the
/// note after the value.
fn set(document: &mut DocumentMut, setting: &Setting, value: &Value) -> Result<(), String> {
    let item = document.entry(setting.table()).or_insert_with(|| {
        let mut tables = ArrayOfTables::new();
        tables.push(Table::new());
        Item::ArrayOfTables(tables)
    });
    let table = item.as_array_of_tables_mut().and_then(|tables| tables.get_mut(0));
    let table = table.ok_or_else(|| format!("{} is written in a way this can't edit", setting.key))?;
    let mut value = match value {
        Value::Flag(flag) => toml_edit::Value::from(*flag),
        Value::Number(number) => i64::try_from(*number).map_err(|_| format!("{} is too large", setting.key))?.into(),
        Value::Text(text) => text.as_str().into(),
    };
    if let Some(old) = table.get(setting.name()).and_then(Item::as_value) {
        value.decor_mut().clone_from(old.decor());
    }
    table.insert(setting.name(), Item::Value(value));
    Ok(())
}

/// What a change is made against: an edit made on the machine meanwhile is
/// never overwritten unseen.
fn version(text: &str) -> String {
    to_base64(&sha256(text.as_bytes())[..16])
}

#[derive(Deserialize)]
struct Change {
    version: String,
    changes: BTreeMap<String, Value>,
}

/// Who makes a change, from afar.
#[derive(Clone, Copy)]
pub struct Editor<'a> {
    /// They have that permission too.
    pub may_loosen: bool,
    /// What it goes by now, its fleets counted.
    pub running: &'a Config,
}

/// The text with these changes: each one they may make, and the whole result
/// one it would start with. With nobody, it's this machine's own change.
fn edit(text: &str, changes: &BTreeMap<String, Value>, by: Option<Editor>) -> Result<(String, Config), String> {
    let mut edited = document(text)?;
    let before = Config::parse(text)?;
    if changes.is_empty() {
        return Err("nothing to change".to_owned());
    }
    let mut meant = before.clone();
    for (key, value) in changes {
        let setting = find(key).ok_or_else(|| format!("there's no setting {key}"))?;
        if before.is_locked(setting) {
            return Err(format!("{key} is locked: only someone at the machine can change it"));
        }
        setting.check(value)?;
        if let Some(Editor { may_loosen, running }) = by {
            if let Some(fleet) = running.fleets.get(setting.key) {
                return Err(format!("{key} is set by the fleet {fleet}: change it there"));
            }
            if *value != before.values[setting.key] && before.refuses(setting, may_loosen, value) {
                return Err(match (setting.afar, before.terms().looser) {
                    (Afar::Stricter, Takes::Now) => format!("you may not let people do more on this machine, as {key} would"),
                    (Afar::Stricter, Takes::Later) => {
                        format!("this machine waits before {key} can be that: set it in the settings of its fleet")
                    }
                    _ => format!("{key} can only be changed to that at the machine"),
                });
            }
        }
        set(&mut edited, setting, value)?;
        meant.values.insert(setting.key, value.clone());
    }
    let edited = edited.to_string();
    // What was meant to change did, and nothing else.
    if Config::parse(&edited)? != meant {
        return Err("it's written in a way this can't edit; change it on the machine".to_owned());
    }
    Ok((edited, meant))
}

/// What a new machine's says before its owner changes anything.
const NEW: &str = r#"# Hawk machine settings. Changes take effect when the agent restarts:
#   sudo systemctl restart hawk-agent
# Only root can change this file, and nothing on the relay can widen what
# it allows.

# Shells, and scripts, for whoever is given them, as the accounts of this computer
# they're given. Off unless turned on here.
[[shell]]
enabled = false
command = ""         # empty: the account's login shell
system = false       # as root too, for those who may

# Files, in and out of one folder, as the accounts they're given. Off unless turned on here.
[[files]]
enabled = false
drop_dir = ""        # empty: Hawk, in the account's downloads

# New versions of Hawk.
#   policy: "notify" (whoever may installs them from the dashboard), "auto" (installed as
#     they come) or "off"
[[update]]
policy = "notify"

# What can be done here from afar. Turning something off, or taking it away, always can.
#   loosen: turning on shells, files and the rest that lets people do more: "auto", "wait"
#     (this machine's fleet can, after wait_hours) or "machine" (only here).
#   access: when people who are given something new here have it: "auto" (at once), "wait"
#     (after wait_hours) or "accept" (once it's accepted here: sudo hawk-agent waiting).
[[remote]]
loosen = "machine"
access = "auto"
wait_hours = 24
"#;

/// What was said while setting it up; the rest stays as it is.
#[derive(Debug, Default)]
pub struct Wanted {
    pub relay: Option<RelayAddress>,
    /// By its keys (client/src/recommended.rs).
    pub settings: Said,
}

/// Where it is.
#[derive(Debug, Clone)]
pub struct ConfigFile(pub PathBuf);

impl ConfigFile {
    /// None when there's no file. Someone else's could turn the shells on, so
    /// it's not to be trusted.
    fn text(&self) -> Result<Option<String>, String> {
        let about = match fs::metadata(&self.0) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            about => about.map_err(|error| error.to_string())?,
        };
        let ours = about.uid() == 0 || about.uid() == rustix::process::geteuid().as_raw();
        if !ours || about.mode() & 0o022 != 0 {
            return Err("someone else can write to it".to_owned());
        }
        fs::read_to_string(&self.0).map(Some).map_err(|error| error.to_string())
    }

    /// A mistake never opens up more than the defaults: its table is off, or
    /// everything when nothing can be made of the file.
    pub fn load(&self) -> Config {
        let path = self.0.display();
        let read = self.text().and_then(|text| document(&text.unwrap_or_default()));
        let (config, wrong) = match &read {
            Ok(document) => Config::read(document),
            Err(why) => {
                tracing::error!("config: ignoring {path}, so shells are off: {why}");
                return Config::broken();
            }
        };
        for (table, why) in wrong {
            tracing::error!("config: ignoring [[{table}]] until {path} is fixed: {why}");
        }
        config
    }

    /// What a machine being set up is to have in it. For [`Self::save`].
    pub fn set_up(&self, wanted: &Wanted) -> Result<String, String> {
        let failed = |why: String| format!("{}: {why}", self.0.display());
        let text = self.text().map_err(failed)?.unwrap_or_else(|| NEW.to_owned());
        let mut document = document(&text).map_err(failed)?;
        let mut change = |setting: &Setting, value: &Value| set(&mut document, setting, value).map_err(failed);
        if let Some(relay) = &wanted.relay {
            change(find("relay.url").expect("it's a setting"), &Value::Text(relay.machine_socket()))?;
        }
        for (key, said) in &wanted.settings {
            let setting = find(key).ok_or_else(|| failed(format!("there's no setting {key}")))?;
            change(setting, &setting.parse(said).ok_or_else(|| failed(format!("{key} can't be {said}")))?)?;
        }
        let text = document.to_string();
        Config::parse(&text).map_err(failed)?;
        Ok(text)
    }

    /// Whether there's none yet.
    pub fn is_new(&self) -> bool {
        matches!(self.text(), Ok(None))
    }

    pub fn save(&self, text: &str) -> Result<(), String> {
        if let Some(folder) = self.0.parent() {
            fs::create_dir_all(folder).map_err(|error| format!("{}: {error}", folder.display()))?;
        }
        write(&self.0, text.as_bytes())
    }

    /// Makes the change somebody asked for, if it's against the file as it is
    /// and its rules allow it. What went wrong, or the file as it's read now.
    pub fn change(&self, asked: &[u8], by: Editor) -> Result<Config, String> {
        let change: Change = serde_json::from_slice(asked).map_err(|_| "the change couldn't be read")?;
        let text = self.text()?.unwrap_or_default();
        if change.version != version(&text) {
            return Err("the config changed on the machine since you loaded it; here it is as it is now".to_owned());
        }
        let (text, config) = edit(&text, &change.changes, Some(by))?;
        self.save(&text)?;
        Ok(config)
    }

    /// Makes what [`Config::onwards`] said so for good.
    pub fn tighten(&self, changes: &BTreeMap<String, Value>) -> Result<Config, String> {
        let (text, config) = edit(&self.text()?.unwrap_or_default(), changes, None)?;
        self.save(&text)?;
        Ok(config)
    }

    /// The file as it is now, for a viewer who `writable` says may change it, and
    /// what its fleets say.
    pub fn shown(
        &self,
        above: &Above,
        (writable, may_loosen): (bool, bool),
        saved: bool,
        error: &str,
    ) -> Vec<u8> {
        let read = self.text().map(Option::unwrap_or_default).and_then(|text| Ok((version(&text), Config::parse(&text)?)));
        let (version, config, error) = match read {
            Ok((version, config)) => (version, Some(config), error.to_owned()),
            Err(why) if error.is_empty() => (String::new(), None, format!("the machine's config: {why}; fix it there")),
            Err(_) => (String::new(), None, error.to_owned()),
        };
        let config = config.map(|config| config.within(above));
        let settings: Vec<Json> =
            config.iter().flat_map(|config| SETTINGS.iter().map(|setting| view(setting, config, may_loosen))).collect();
        json!({ "version": version, "settings": settings, "writable": writable, "saved": saved, "error": error })
            .to_string()
            .into_bytes()
    }
}

fn view(setting: &Setting, config: &Config, may_loosen: bool) -> Json {
    let now = &config.values[setting.key];
    let (kind, choices, min, max, unit): (_, &[&str], _, _, _) = match setting.kind {
        Kind::Flag(_) => ("boolean", &[], 0, 0, ""),
        Kind::Number { min, max, unit, .. } => {
            ("integer", &[], if setting.afar == Afar::Onwards { setting.place(now) } else { min }, max, unit)
        }
        Kind::Choice { of, .. } => ("choice", of, 0, 0, ""),
        Kind::Text { .. } => ("text", &[], 0, 0, ""),
    };
    json!({
        "key": setting.key, "type": kind, "description": setting.description, "choices": choices,
        "min": min, "max": max, "unit": unit, "apply": if setting.live { "live" } else { "restart" },
        "locked": config.is_locked(setting), "value": now, "default": setting.default(),
        "fleet": config.fleets.get(setting.key), "refused": config.refused(setting, may_loosen),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::tests::Scratch;
    use hawk_client::fleet::Settings;
    use hawk_client::recommended::{looser, recommended};
    use std::os::unix::fs::PermissionsExt;

    fn file(name: &str, text: &str) -> (Scratch, ConfigFile) {
        let scratch = Scratch::new(name);
        fs::create_dir_all(&scratch.0).unwrap();
        let file = ConfigFile(scratch.0.join("config.toml"));
        write(&file.0, text.as_bytes()).unwrap();
        (scratch, file)
    }

    fn above(fleets: &[Inner]) -> Above {
        Above { fleets: fleets.to_vec(), new: BTreeSet::new() }
    }

    fn changes(changes: Json) -> BTreeMap<String, Value> {
        serde_json::from_value(changes).unwrap()
    }

    #[test]
    fn shells_are_off_until_they_are_turned_on() {
        let (_scratch, file) = file("config-defaults", "");
        fs::remove_file(&file.0).unwrap();
        let config = file.load();
        assert_eq!(config, Config::default());
        assert!(!config.shells() && !config.scripts() && !config.only_primary() && config.relay().is_none());
        assert_eq!((config.quality(), config.keep_minutes(), config.history_days()), ("auto", 480, Some(7)));

        let on = |key: &str| Said::from([(key.to_owned(), "true".to_owned())]);
        let set_up = |relay: &RelayAddress, settings| {
            let wanted = Wanted { relay: Some(relay.clone()), settings };
            file.save(&file.set_up(&wanted).unwrap()).unwrap();
            file.load()
        };
        let relay = RelayAddress::parse("relay.example.com:8443").unwrap();
        assert!(file.is_new());
        let new = set_up(&relay, recommended(&Said::new()));
        assert!(!file.is_new() && looser(&new.chosen(), &Said::new()).is_empty());
        assert!(!new.shells() && new.relay() == Some(relay.clone()));
        assert_eq!(new.clipboard(), Some(Clipboard { sync: false, pictures: true, most_text: 256 * 1024 }));
        assert!(!new.files() && new.drop_folder().is_empty() && new.max_file_size() == 1 << 30);
        assert!(set_up(&relay, on("shell.enabled")).scripts());
        assert!(file.set_up(&Wanted { settings: Said::from([("shell.enabled".into(), "?".into())]), ..Wanted::default() }).is_err());
        let files = Wanted { settings: on("files.enabled"), ..Wanted::default() };
        file.save(&file.set_up(&files).unwrap()).unwrap();
        assert!(file.load().files() && file.load().shells());
        // Enrolled again, without a word about shells: they stay as they are.
        let other = RelayAddress::parse("ws://localhost:8080").unwrap();
        let again = set_up(&other, Said::new());
        assert!(again.shells() && again.relay() == Some(other));
        assert!(file.load().shells() && !file.load().root_shells());
        let text = fs::read_to_string(&file.0).unwrap();
        assert!(text.contains("# empty: the account's login shell") && text.matches("[[relay]]").count() == 1, "{text}");
        assert_eq!(fs::metadata(&file.0).unwrap().mode() & 0o777, 0o600);
    }

    #[test]
    fn a_mistake_never_opens_up_more() {
        let good = "[[shell]]\nenabled = true\n[[displays]]\nshareable = \"all\"\n";
        let (_scratch, file) = file("config-mistakes", good);
        assert!(file.load().scripts());
        let load = |text: &str| {
            write(&file.0, text.as_bytes()).unwrap();
            file.load()
        };
        for shell in ["enabled = true\nkeep_minutes = 99999", "enabled = \"true\"", "enabled = true\nenable = 1",
                      "enabled = true\n[[shell]]\nenabled = true", "enabled = true\ncommand = 3",
                      "enabled = true\nsystem = 1", "enabled = true\nuser = \"root\""] {
            let config = load(&format!("[[metrics]]\nhistory_days = 9\n[[shell]]\n{shell}\n"));
            assert!(!config.shells() && !config.root_shells() && config.history_days() == Some(9), "{shell}");
        }
        assert!(!load("[shell]\nenabled = true\n").shells());
        assert!(load("[[files]]\nenabled = true\ndrop_dir = \"~/Inbox\"\n").files());
        for files in ["drop_dir = \"Inbox\"", "drop_dir = \"%USERPROFILE%\"", "max_size = 0", "max_size = 99999999999999"] {
            assert!(!load(&format!("[[files]]\nenabled = true\n{files}\n")).files(), "{files}");
        }
        assert!(!load("[[shell]]\nenabled = true\n[[scripts]]\nenabled = 1\n").scripts());
        assert!(load("[[displays]]\nshareable = \"some\"\n").only_primary());
        let sync = load("[[clipboard]]\nmode = \"sync\"\nmax_size = 9\nimages = false\n").clipboard();
        assert_eq!(sync, Some(Clipboard { sync: true, pictures: false, most_text: 9 }));
        for wrong in ["mode = \"on\"", "mode = \"sync\"\nmax_size = 262145", "images = 1"] {
            assert_eq!(load(&format!("[[clipboard]]\n{wrong}\n")).clipboard(), None, "{wrong}");
        }
        assert!(load("[[relay]]\nurl = \"https://relay.example.com\"\n").relay().is_none());
        // Nothing can be made of it, or of what it locks.
        let config = load("[[shell]\nenabled = true");
        assert!(!config.shells() && config.only_primary() && config.clipboard().is_none() && !config.sound());
        for text in ["[[locked]]\nkeys = [\"shel.enabled\"]", "[[locked]]\nkeys = \"shell.enabled\"", "[[shel]]\nenabled = true", "x"] {
            let config = load(text);
            assert!(SETTINGS.iter().all(|setting| config.is_locked(setting)), "{text}");
        }
        // Nor is it trusted once others can write to it.
        write(&file.0, good.as_bytes()).unwrap();
        fs::set_permissions(&file.0, fs::Permissions::from_mode(0o666)).unwrap();
        assert!(!file.load().shells());
        assert!(file.change(b"{}", Editor { may_loosen: true, running: &config }).is_err());
    }

    #[test]
    fn new_versions_are_told_of_until_it_says_otherwise() {
        let of = |text: &str| Config::read(&document(text).unwrap()).0.updates();
        let usual = Updates { new_versions: NewVersions::Tell, every: Duration::from_secs(24 * 3600) };
        assert_eq!(of(""), usual);
        assert_eq!(of(NEW), usual);
        let auto = of("[[update]]\npolicy = \"auto\"\ncheck_hours = 2\n");
        assert_eq!(auto, Updates { new_versions: NewVersions::Install, every: Duration::from_secs(2 * 3600) });
        for wrong in ["policy = \"yes\"", "policy = \"auto\"\ncheck_hours = 0", "policy = \"auto\"\nchannel = \"nightly\""] {
            assert_eq!(of(&format!("[[update]]\n{wrong}\n")), usual, "{wrong}");
        }
        // Its fleet can only make it stricter, and hawk-setup reads the rest in the file.
        let config = Config::parse("[[update]]\npolicy = \"notify\"\n").unwrap();
        let says = |settings: &str| above(&[fleet("Paris", settings)]);
        assert!(config.onwards(&says("update.policy=auto")).is_empty());
        assert_eq!(config.onwards(&says("update.policy=off")), changes(json!({ "update.policy": "off" })));
        let theirs = config.within(&says("update.channel=beta,update.check_hours=6,update.public_key=x"));
        assert_eq!(theirs.by_fleets().into_keys().collect::<Vec<_>>(), ["update.check_hours"]);
        assert_eq!(theirs.updates().every, Duration::from_secs(6 * 3600));
        // Nor can anyone say from afar whose releases it takes.
        let by = Some(Editor { may_loosen: true, running: &config });
        for change in [json!({ "update.public_key": "x" }), json!({ "update.manifest_url": "https://evil.example" }), json!({ "update.policy": "auto" })] {
            assert!(edit("", &changes(change), by).is_err());
        }
    }

    #[test]
    fn a_change_keeps_the_rest_of_the_file() {
        let text = "# mine\n[[metrics]]\nhistory_days = 30 # a month\n\n[[shell]] # careful\nenabled = false\n";
        let (edited, config) = edit(text, &changes(json!({ "metrics.history_days": 14, "stream.quality": "low" })), None).unwrap();
        assert_eq!(edited, text.replace("30", "14") + "\n[[stream]]\nquality = \"low\"\n");
        assert_eq!((config.history_days(), config.quality()), (Some(14), "low"));
        let quoted = edit("[[locked]]\nkeys = []\n", &changes(json!({ "shell.command": "tmux new -A -s \"a\\b\"" })), None);
        assert_eq!(quoted.unwrap().1.shell_command(), Some("tmux new -A -s \"a\\b\""));
    }

    #[test]
    fn only_what_is_not_locked_changes_and_only_to_what_it_can_be() {
        let running = Config::default();
        let by = Some(Editor { may_loosen: true, running: &running });
        let refused = |text: &str, change: Json| edit(text, &changes(change), by).unwrap_err();
        assert!(refused("", json!({ "relay.url": "wss://evil.example" })).contains("locked"));
        assert!(refused("", json!({ "metrics.history_days": 14, "shell.command": "sh" })).contains("locked"));
        // The machine's own list replaces that one.
        assert!(edit("[[locked]]\nkeys = []\n", &changes(json!({ "shell.command": "fish" })), by).is_ok());
        assert!(refused("[[locked]]\nkeys = [\"stream.quality\"]\n", json!({ "stream.quality": "low" })).contains("locked"));
        for change in [json!({ "scripts.enabled": true }), json!({ "shell.system": true })] {
            assert!(refused("[[locked]]\nkeys = [\"shell.enabled\"]\n", change).contains("locked"));
        }

        assert_eq!(refused("", json!({})), "nothing to change");
        for change in [json!({ "metrics.history_days": 0 }), json!({ "metrics.history_days": "9" }),
                       json!({ "metrics.enabled": 1 }), json!({ "stream.quality": "best" }), json!({ "locked.keys": "" }),
                       json!({ "stream.quality": "low", "nothing.here": true })] {
            refused("", change);
        }
        let open = "[[locked]]\nkeys = []\n";
        refused(open, json!({ "shell.command": "a\nb" }));
        refused(open, json!({ "shell.command": "a".repeat(1025) }));
        refused(open, json!({ "relay.url": "relay.example.com" }));
        assert!(refused("[[shell]]\nenabled = 2\n", json!({ "stream.quality": "low" })).contains("shell.enabled"));
    }

    fn fleet(name: &str, settings: &str) -> Inner {
        Inner { name: name.into(), parent: None, settings: Settings::parse(settings).unwrap(), own: None }
    }

    const AUTO: &str = "[[remote]]\nloosen = \"auto\"\n";

    #[test]
    fn stricter_from_anywhere_and_looser_if_the_machine_says_so() {
        let running = Config::default();
        let all = |may_loosen| Some(Editor { may_loosen, running: &running });
        let loose = [json!({ "shell.enabled": true }), json!({ "shell.system": true }), json!({ "files.enabled": true })];
        for change in loose {
            let change = changes(change);
            assert!(edit("", &change, all(true)).unwrap_err().contains("at the machine"));
            assert!(edit(AUTO, &change, all(false)).unwrap_err().contains("may not"));
            assert!(edit(AUTO, &change, all(true)).is_ok());
        }
        let on = "[[shell]]\nenabled = true\n[[displays]]\nshareable = \"all\"\n";
        let off = json!({ "shell.enabled": false, "scripts.enabled": false, "displays.shareable": "primary" });
        let (_, config) = edit(on, &changes(off), all(false)).unwrap();
        assert!(!config.shells() && !config.scripts() && config.only_primary());
        // What's on already can be sent along.
        assert!(edit(on, &changes(json!({ "shell.enabled": true, "stream.quality": "low" })), all(false)).is_ok());

        // And that itself only goes one way.
        let answer = |to: &str| changes(json!({ "remote.loosen": to }));
        let (text, _) = edit(AUTO, &answer(HERE), all(false)).unwrap();
        assert!(edit(&text, &answer("auto"), all(true)).unwrap_err().contains("at the machine"));
        // Not even together with it.
        let both = changes(json!({ "remote.loosen": "auto", "shell.enabled": true }));
        assert!(edit("", &both, all(true)).is_err());
    }

    #[test]
    fn its_fleet_counts_more_than_the_file() {
        let load = |text: &str, fleets: &[Inner]| Config::parse(text).unwrap().within(&above(fleets));
        let on = fleet("Paris", "+shell.enabled=true,+files.enabled=true,stream.quality=low,shell.keep_minutes=5");
        let config = load(AUTO, std::slice::from_ref(&on));
        assert!(config.shells() && config.files() && config.scripts() && !config.root_shells());
        assert_eq!((config.quality(), config.keep_minutes()), ("low", 5));
        // Where it isn't taken from afar, the rest still is.
        let config = load("", std::slice::from_ref(&on));
        assert!(!config.shells() && !config.files() && config.quality() == "low");
        assert!(load("[[shell]]\nenabled = true\n", std::slice::from_ref(&on)).shells(), "its own stands");

        // The nearest one's, and off always.
        let company = fleet("Company", "shell.enabled=false,files.enabled=false,metrics.enabled=false");
        let config = load(AUTO, &[on.clone(), company.clone()]);
        assert!(config.shells() && config.files() && config.history_days().is_none());
        assert_eq!((config.fleets["shell.enabled"].as_str(), config.fleets["metrics.enabled"].as_str()), ("Paris", "Company"));
        assert!(!load("[[shell]]\nenabled = true\n", std::slice::from_ref(&company)).shells());

        // What was signed without saying what it does is as strict as can be,
        // as is what nobody can read.
        for said in ["shell.enabled=true", "shell.enabled=yes", "+shell.enabled=yes"] {
            assert!(!load(&format!("{AUTO}[[shell]]\nenabled = true\n"), &[fleet("Paris", said)]).shells(), "{said}");
        }
        assert!(load(AUTO, &[fleet("Paris", "displays.shareable=some")]).only_primary());
        assert_eq!(load(AUTO, &[fleet("Paris", "stream.quality=best,made_later.x=1")]).quality(), "auto");

        // Kept at the machine, or only its own to say.
        let locked = format!("{AUTO}[[shell]]\nenabled = true\n[[locked]]\nkeys = [\"shell.enabled\"]\n");
        assert!(load(&locked, std::slice::from_ref(&company)).shells());
        assert!(load(AUTO, &[fleet("Paris", "relay.url=x")]).relay().is_none());
        // A mistake in the file doesn't keep the fleet from closing it.
        let (mistaken, _) = Config::read(&document(&format!("{AUTO}[[shell]]\nenabled = true\n[[x]]\n")).unwrap());
        assert!(mistaken.shells() && !mistaken.within(&above(&[company])).shells() && !mistaken.within(&above(&[on])).files());

        let shown = |by| view(find("shell.enabled").unwrap(), &load(AUTO, &[fleet("Paris", "shell.enabled=false")]), by);
        assert_eq!((&shown(true)["fleet"], &shown(true)["refused"]), (&json!("Paris"), &json!([])));
        assert_eq!(shown(false)["refused"], json!([true]));
        let running = load(AUTO, &[fleet("Paris", "stream.quality=low")]);
        let by = Some(Editor { may_loosen: true, running: &running });
        assert!(edit(AUTO, &changes(json!({ "stream.quality": "high" })), by).unwrap_err().contains("Paris"));
    }

    #[test]
    fn a_fleet_can_close_it_for_good() {
        let (_scratch, file) = file("config-onwards", AUTO);
        let onwards = |said: &str| file.load().onwards(&above(&[fleet("Paris", said), fleet("Company", "stream.quality=low")]));
        assert!(onwards("+remote.loosen=auto").is_empty() && onwards("remote.loosen=x").is_empty());
        let change = onwards("remote.loosen=machine");
        assert_eq!(file.tighten(&change).unwrap().terms().looser, Takes::Here);
        assert!(file.load().terms().looser == Takes::Here && onwards("remote.loosen=machine").is_empty() && onwards("+remote.loosen=auto").is_empty());
    }

    #[test]
    fn what_is_new_can_wait_here() {
        let load = |text: &str| Config::parse(text).unwrap();
        let day = 24 * 3600;
        assert_eq!(load("").terms(), Terms { access: Takes::Now, looser: Takes::Here, wait: day });
        let text = "[[remote]]\nloosen = \"wait\"\naccess = \"accept\"\nwait_hours = 2\n";
        assert_eq!(load(text).terms(), Terms { access: Takes::Here, looser: Takes::Later, wait: 7200 });
        // A mistake is as strict as can be.
        for wrong in ["access = \"never\"", "wait_hours = 0", "x = 1"] {
            let config = Config::read(&document(&format!("[[remote]]\n{wrong}\n")).unwrap()).0;
            assert_eq!((config.terms().access, config.terms().looser), (Takes::Here, Takes::Here), "{wrong}");
        }
        assert_eq!(Config::broken().terms().access, Takes::Here);

        // The fleet's looser settings wait, the others don't.
        let paris = [fleet("Paris", "+shell.enabled=true,scripts.enabled=false")];
        let new = |keys: &[&str]| Above { fleets: paris.to_vec(), new: keys.iter().map(|key| (*key).to_owned()).collect() };
        let config = load(text).within(&new(&["shell.enabled", "scripts.enabled"]));
        assert!(!config.shells() && !config.flag("scripts.enabled") && !config.fleets.contains_key("shell.enabled"));
        assert!(load(text).within(&new(&[])).shells() && load(AUTO).within(&new(&["shell.enabled"])).shells());

        // Only its fleet can turn them on, so that everyone sees it coming.
        let running = Config::default();
        let by = Some(Editor { may_loosen: true, running: &running });
        assert!(edit(text, &changes(json!({ "shell.enabled": true })), by).unwrap_err().contains("fleet"));
        // It only gets longer from afar.
        assert!(edit(text, &changes(json!({ "remote.wait_hours": 1 })), by).unwrap_err().contains("at the machine"));
        assert!(edit(text, &changes(json!({ "remote.wait_hours": 3 })), by).is_ok());
        assert!(edit(text, &changes(json!({ "remote.access": "wait" })), by).is_err());
        let onwards = |said| load(text).onwards(&above(&[fleet("Paris", said)]));
        assert!(onwards("remote.wait_hours=1,remote.access=auto,remote.loosen=auto").is_empty());
        assert_eq!(onwards("remote.wait_hours=72,remote.loosen=machine").len(), 2);
        let shown = view(find(WAIT).unwrap(), &load(text), true);
        assert_eq!((&shown["min"], &shown["max"], &shown["refused"]), (&json!(2), &json!(720), &json!([])));
        assert_eq!(view(find(LOOSEN).unwrap(), &load(text), true)["refused"], json!(["auto"]));
    }

    #[test]
    fn a_change_is_against_the_file_as_it_was_shown() {
        let (_scratch, file) = file("config-change", "[[stream]]\nquality = \"high\"\n");
        let read = |shown: &[u8]| serde_json::from_slice::<Json>(shown).unwrap();
        let show = |saved, error: &str| read(&file.shown(&Above::default(), (false, false), saved, error));
        let shown = show(false, "");
        assert_eq!((&shown["writable"], &shown["saved"], &shown["error"]), (&json!(false), &json!(false), &json!("")));
        let settings = shown["settings"].as_array().unwrap();
        assert_eq!(settings.len(), SETTINGS.len());
        let quality = settings.iter().find(|setting| setting["key"] == "stream.quality").unwrap();
        assert_eq!((&quality["value"], &quality["default"], &quality["apply"]), (&json!("high"), &json!("auto"), &json!("live")));

        let ask = json!({ "version": shown["version"], "changes": { "stream.quality": "low" } }).to_string();
        let running = Config::default();
        let by = Editor { may_loosen: false, running: &running };
        assert_eq!(file.change(ask.as_bytes(), by).unwrap().quality(), "low");
        let why = file.change(ask.as_bytes(), by).unwrap_err();
        assert!(why.contains("changed on the machine"));
        let quality = |shown: &Json| shown["settings"].as_array().unwrap().iter().find(|one| one["key"] == "stream.quality").unwrap()["value"].clone();
        assert_eq!(quality(&show(false, &why)), "low");
    }
}
