//! This machine's own settings, `config.toml`: what viewers may do here,
//! whatever the relay says. Read as it starts. The owner can change those that
//! aren't locked from the dashboard too, sealed end to end; whatever widens
//! what the machine allows is locked unless `[[locked]]` says otherwise.
//!
//! The file, its rules and what the dashboard is sent are
//! agent/windows/service/config.hpp's and config_sync.hpp's: change them together.
//! A setting is one entry in [`SETTINGS`], and nothing else.

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;

use hawk_client::api::RelayAddress;
use hawk_client::crypto::{sha256, to_base64};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table};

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

struct Setting {
    /// The table, a dot, the key.
    key: &'static str,
    kind: Kind,
    description: &'static str,
    /// Takes effect at once, rather than when the agent next starts.
    live: bool,
    /// Only someone at the machine can change it.
    locked: bool,
    /// What it is when its table makes no sense, where the default would
    /// allow more than was meant.
    broken: Option<Value>,
}

const QUALITIES: &[&str] = &["auto", "low", "balanced", "high", "max"];

/// In the order the dashboard shows them, a table at a time.
const SETTINGS: &[Setting] = &[
    Setting {
        key: "stream.quality",
        kind: Kind::Choice { default: "auto", of: QUALITIES },
        description: "How the picture is encoded until a viewer with control picks otherwise: auto (follows the \
                      connection), low (1 Mbps, 30 fps), balanced (4 Mbps), high (8 Mbps) or max (16 Mbps).",
        live: true,
        locked: false,
        broken: None,
    },
    Setting {
        key: "displays.shareable",
        kind: Kind::Choice { default: "all", of: &["all", "primary"] },
        description: "Which screens viewers can see and choose from: all, or only the primary one. The others aren't \
                      even listed.",
        live: true,
        locked: true,
        broken: Some(Value::Text(String::new())), // which isn't "all"
    },
    Setting {
        key: "files.enabled",
        kind: Kind::Flag(false),
        description: "File transfer into and out of the drop folder, for the owner and for shares that control or have \
                      a terminal.",
        live: false,
        locked: true,
        broken: Some(Value::Flag(false)),
    },
    Setting {
        key: "files.drop_dir",
        kind: Kind::Text { check: folder },
        description: "Where files land and are fetched from. Empty: Hawk, in the signed-in user's downloads.",
        live: false,
        locked: true,
        broken: None,
    },
    Setting {
        key: "files.max_size",
        kind: Kind::Number { default: 1 << 30, min: 1, max: 64 << 30, unit: "bytes" },
        description: "The largest file sent either way.",
        live: false,
        locked: false,
        broken: None,
    },
    Setting {
        key: "shell.enabled",
        kind: Kind::Flag(false),
        description: "A shell for the owner and terminal-only shares, as whoever is signed in.",
        live: false,
        locked: true,
        broken: Some(Value::Flag(false)),
    },
    Setting {
        key: "shell.command",
        kind: Kind::Text { check: any },
        description: "What a shell runs when none of the installed ones is chosen. Empty: the user's login shell.",
        live: false,
        locked: true,
        broken: None,
    },
    Setting {
        key: "shell.user",
        kind: Kind::Text { check: user },
        description: "The user shells, scripts and files are for while nobody is signed in at the machine's screen, as \
                      on a server. Empty: nobody, so there are none then.",
        live: false,
        locked: true,
        broken: None,
    },
    Setting {
        key: "shell.system",
        kind: Kind::Flag(false),
        description: "Let the owner, and never a share, open shells and run scripts as root.",
        live: false,
        locked: true,
        broken: Some(Value::Flag(false)),
    },
    Setting {
        key: "shell.keep_minutes",
        kind: Kind::Number { default: 480, min: 0, max: 7 * 24 * 60, unit: "minutes" },
        description: "How long a shell keeps running after its viewer leaves, to come back to. 0 ends it at once.",
        live: false,
        locked: false,
        broken: None,
    },
    Setting {
        key: "scripts.enabled",
        kind: Kind::Flag(true),
        description: "Scripts sent from the dashboard, for the owner and shares with a shell. Off wherever \
                      shell.enabled is.",
        live: false,
        locked: true,
        broken: Some(Value::Flag(false)),
    },
    Setting {
        key: "metrics.enabled",
        kind: Kind::Flag(true),
        description: "Sample this machine's health and keep its history here, for the Analytics tab.",
        live: false,
        locked: false,
        broken: None,
    },
    Setting {
        key: "metrics.history_days",
        kind: Kind::Number { default: 7, min: 1, max: 90, unit: "days" },
        description: "How long the history is kept.",
        live: false,
        locked: false,
        broken: None,
    },
    Setting {
        key: "relay.url",
        kind: Kind::Text { check: relay },
        description: "The relay this machine connects to.",
        live: false,
        locked: true,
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

fn user(name: &str) -> Result<(), &'static str> {
    let good = name.len() <= 256 && !name.starts_with('-') && !name.contains([':', '/', ' ', '\t']);
    if good && !matches!(name, "root" | "0") { Ok(()) } else { Err("has to be a user's name, and not root") }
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

/// What the file says, with defaults for what it leaves out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    values: BTreeMap<&'static str, Value>,
    /// None for each setting's own.
    locked: Option<Vec<String>>,
}

impl Default for Config {
    fn default() -> Self {
        Self { values: SETTINGS.iter().map(|setting| (setting.key, setting.default())).collect(), locked: None }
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

    pub fn only_primary(&self) -> bool {
        self.text("displays.shareable") != "all"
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

    /// Who they're for while nobody is signed in.
    pub fn shell_user(&self) -> Option<&str> {
        Some(self.text("shell.user")).filter(|name| !name.is_empty())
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

    pub fn relay(&self) -> Option<RelayAddress> {
        Some(self.text("relay.url")).filter(|url| !url.is_empty()).and_then(|url| RelayAddress::parse(url).ok())
    }

    /// Takes what takes effect at once from a config just saved.
    pub fn take_live(&mut self, saved: &Self) {
        for setting in SETTINGS.iter().filter(|setting| setting.live) {
            self.values.insert(setting.key, saved.values[setting.key].clone());
        }
    }

    /// Whether the dashboard may only read it. A list that locks shells locks
    /// scripts too, and one that locks what a shell is, whose it is.
    fn is_locked(&self, setting: &Setting) -> bool {
        let Some(locked) = &self.locked else { return setting.locked };
        let listed = |key: &str| locked.iter().any(|name| name == key);
        listed(setting.key)
            || match setting.key {
                "scripts.enabled" => listed("shell.enabled"),
                "shell.system" | "shell.user" => listed("shell.enabled") || listed("shell.command"),
                _ => false,
            }
    }

    fn lock_all(&mut self) {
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

/// The text with these changes: each a setting that isn't locked, and the
/// whole result one it would start with.
fn edit(text: &str, changes: &BTreeMap<String, Value>) -> Result<(String, Config), String> {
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

# A shell, and scripts, for the owner and "terminal only" shares, as whoever is
# signed in at the screen. Off unless turned on here.
[[shell]]
enabled = false
command = ""         # empty: the user's login shell
user = ""            # whose they are while nobody is signed in, as on a server

# Files, in and out of one folder, as the same user. Off unless turned on here.
[[files]]
enabled = false
drop_dir = ""        # empty: Hawk, in the user's downloads
"#;

/// What was said while setting it up; the rest stays as it is.
#[derive(Debug, Default)]
pub struct Wanted {
    pub relay: Option<RelayAddress>,
    pub shells: Option<bool>,
    pub files: Option<bool>,
    pub user: Option<String>,
    /// Who is setting it up, for a file that names no user.
    pub installer: Option<String>,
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
        let unnamed = Config::read(&document).0.shell_user().is_none();
        let changes = [
            ("shell.enabled", wanted.shells.map(Value::Flag)),
            ("files.enabled", wanted.files.map(Value::Flag)),
            ("shell.user", wanted.user.clone().or_else(|| wanted.installer.clone().filter(|_| unnamed)).map(Value::Text)),
            ("relay.url", wanted.relay.as_ref().map(|relay| Value::Text(relay.machine_socket()))),
        ];
        for (key, value) in changes.into_iter().filter_map(|(key, value)| Some((key, value?))) {
            set(&mut document, find(key).expect("it's a setting"), &value).map_err(failed)?;
        }
        let text = document.to_string();
        Config::parse(&text).map_err(failed)?;
        Ok(text)
    }

    pub fn save(&self, text: &str) -> Result<(), String> {
        if let Some(folder) = self.0.parent() {
            fs::create_dir_all(folder).map_err(|error| format!("{}: {error}", folder.display()))?;
        }
        write(&self.0, text.as_bytes())
    }

    /// Makes the change the owner asked for, if it's against the file as it is
    /// and its rules allow it. What to answer, and the config if it changed.
    pub fn change(&self, asked: &[u8]) -> (Vec<u8>, Option<Config>) {
        let saved = || {
            let change: Change = serde_json::from_slice(asked).map_err(|_| "the change couldn't be read")?;
            let text = self.text()?.unwrap_or_default();
            if change.version != version(&text) {
                return Err("the config changed on the machine since you loaded it; here it is as it is now".to_owned());
            }
            let (text, config) = edit(&text, &change.changes)?;
            self.save(&text)?;
            Ok(config)
        };
        match saved() {
            Ok(config) => (self.shown(true, true, ""), Some(config)),
            Err(why) => (self.shown(true, false, &why), None),
        }
    }

    /// The file as it is now, for a viewer who `writable` says may change it.
    pub fn shown(&self, writable: bool, saved: bool, error: &str) -> Vec<u8> {
        let read = self.text().map(Option::unwrap_or_default).and_then(|text| Ok((version(&text), Config::parse(&text)?)));
        let (version, config, error) = match read {
            Ok((version, config)) => (version, Some(config), error.to_owned()),
            Err(why) if error.is_empty() => (String::new(), None, format!("the machine's config: {why}; fix it there")),
            Err(_) => (String::new(), None, error.to_owned()),
        };
        let settings: Vec<Json> =
            config.iter().flat_map(|config| SETTINGS.iter().map(|setting| view(setting, config))).collect();
        json!({ "version": version, "settings": settings, "writable": writable, "saved": saved, "error": error })
            .to_string()
            .into_bytes()
    }
}

fn view(setting: &Setting, config: &Config) -> Json {
    let (kind, choices, min, max, unit): (_, &[&str], _, _, _) = match setting.kind {
        Kind::Flag(_) => ("boolean", &[], 0, 0, ""),
        Kind::Number { min, max, unit, .. } => ("integer", &[], min, max, unit),
        Kind::Choice { of, .. } => ("choice", of, 0, 0, ""),
        Kind::Text { .. } => ("text", &[], 0, 0, ""),
    };
    json!({
        "key": setting.key, "type": kind, "description": setting.description, "choices": choices,
        "min": min, "max": max, "unit": unit, "apply": if setting.live { "live" } else { "restart" },
        "locked": config.is_locked(setting), "value": config.values[setting.key], "default": setting.default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::tests::Scratch;
    use std::os::unix::fs::PermissionsExt;

    fn file(name: &str, text: &str) -> (Scratch, ConfigFile) {
        let scratch = Scratch::new(name);
        fs::create_dir_all(&scratch.0).unwrap();
        let file = ConfigFile(scratch.0.join("config.toml"));
        write(&file.0, text.as_bytes()).unwrap();
        (scratch, file)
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

        let set_up = |relay: &RelayAddress, shells| {
            let wanted = Wanted { relay: Some(relay.clone()), shells, ..Wanted::default() };
            file.save(&file.set_up(&wanted).unwrap()).unwrap();
            file.load()
        };
        let relay = RelayAddress::parse("relay.example.com:8443").unwrap();
        let new = set_up(&relay, None);
        assert!(!new.shells() && new.relay() == Some(relay.clone()));
        assert!(!new.files() && new.drop_folder().is_empty() && new.max_file_size() == 1 << 30);
        assert!(set_up(&relay, Some(true)).scripts());
        let files = Wanted { files: Some(true), ..Wanted::default() };
        file.save(&file.set_up(&files).unwrap()).unwrap();
        assert!(file.load().files() && file.load().shells());
        // Enrolled again, without a word about shells: they stay as they are.
        let other = RelayAddress::parse("ws://localhost:8080").unwrap();
        let again = set_up(&other, None);
        assert!(again.shells() && again.relay() == Some(other));
        // Who installs it, unless it says someone or is told.
        for (user, installer, named) in [(None, "sam", "sam"), (None, "kim", "sam"), (Some("kim"), "sam", "kim")] {
            let wanted =
                Wanted { user: user.map(str::to_owned), installer: Some(installer.to_owned()), ..Wanted::default() };
            file.save(&file.set_up(&wanted).unwrap()).unwrap();
            assert_eq!(file.load().shell_user(), Some(named));
        }
        assert!(file.set_up(&Wanted { user: Some("root".into()), ..Wanted::default() }).is_err());
        assert!(file.load().shells() && !file.load().root_shells());
        let text = fs::read_to_string(&file.0).unwrap();
        assert!(text.contains("# empty: the user's login shell") && text.matches("[[relay]]").count() == 1, "{text}");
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
        assert!(load("[[relay]]\nurl = \"https://relay.example.com\"\n").relay().is_none());
        // Nothing can be made of it, or of what it locks.
        let config = load("[[shell]\nenabled = true");
        assert!(!config.shells() && config.only_primary());
        for text in ["[[locked]]\nkeys = [\"shel.enabled\"]", "[[locked]]\nkeys = \"shell.enabled\"", "[[shel]]\nenabled = true", "x"] {
            let config = load(text);
            assert!(SETTINGS.iter().all(|setting| config.is_locked(setting)), "{text}");
        }
        // Nor is it trusted once others can write to it.
        write(&file.0, good.as_bytes()).unwrap();
        fs::set_permissions(&file.0, fs::Permissions::from_mode(0o666)).unwrap();
        assert!(!file.load().shells());
        assert!(file.change(b"{}").1.is_none());
    }

    #[test]
    fn a_change_keeps_the_rest_of_the_file() {
        let text = "# mine\n[[metrics]]\nhistory_days = 30 # a month\n\n[[shell]] # careful\nenabled = false\n";
        let (edited, config) = edit(text, &changes(json!({ "metrics.history_days": 14, "stream.quality": "low" }))).unwrap();
        assert_eq!(edited, text.replace("30", "14") + "\n[[stream]]\nquality = \"low\"\n");
        assert_eq!((config.history_days(), config.quality()), (Some(14), "low"));
        let quoted = edit("[[locked]]\nkeys = []\n", &changes(json!({ "shell.command": "tmux new -A -s \"a\\b\"" })));
        assert_eq!(quoted.unwrap().1.shell_command(), Some("tmux new -A -s \"a\\b\""));
    }

    #[test]
    fn only_what_is_not_locked_changes_and_only_to_what_it_can_be() {
        let refused = |text: &str, change: Json| edit(text, &changes(change)).unwrap_err();
        for key in ["shell.enabled", "shell.system", "scripts.enabled", "files.enabled"] {
            assert!(refused("", json!({ key: true })).contains("locked"), "{key}");
        }
        assert!(refused("", json!({ "relay.url": "wss://evil.example" })).contains("locked"));
        assert!(refused("", json!({ "displays.shareable": "all" })).contains("locked"));
        assert!(refused("", json!({ "metrics.history_days": 14, "shell.command": "sh" })).contains("locked"));
        // The machine's own list replaces that one.
        assert!(edit("[[locked]]\nkeys = []\n", &changes(json!({ "shell.enabled": true }))).unwrap().1.shells());
        assert!(refused("[[locked]]\nkeys = [\"stream.quality\"]\n", json!({ "stream.quality": "low" })).contains("locked"));
        for change in [json!({ "scripts.enabled": true }), json!({ "shell.system": true }), json!({ "shell.user": "kim" })] {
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

    #[test]
    fn a_change_is_against_the_file_as_it_was_shown() {
        let (_scratch, file) = file("config-change", "[[stream]]\nquality = \"high\"\n");
        let read = |shown: &[u8]| serde_json::from_slice::<Json>(shown).unwrap();
        let shown = read(&file.shown(false, false, ""));
        assert_eq!((&shown["writable"], &shown["saved"], &shown["error"]), (&json!(false), &json!(false), &json!("")));
        let settings = shown["settings"].as_array().unwrap();
        assert_eq!(settings.len(), SETTINGS.len());
        assert_eq!((&settings[0]["value"], &settings[0]["default"], &settings[0]["apply"]), (&json!("high"), &json!("auto"), &json!("live")));

        let ask = json!({ "version": shown["version"], "changes": { "stream.quality": "low" } }).to_string();
        let (answer, config) = file.change(ask.as_bytes());
        let mut running = Config::default();
        running.take_live(&config.unwrap());
        assert_eq!((running.quality(), read(&answer)["saved"].as_bool()), ("low", Some(true)));
        let (answer, config) = file.change(ask.as_bytes());
        assert!(config.is_none() && read(&answer)["error"].as_str().unwrap().contains("changed on the machine"));
        assert_eq!(read(&answer)["settings"][0]["value"], "low");
    }
}
