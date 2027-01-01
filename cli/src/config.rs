//! A machine's settings, as it describes them: what each can be, who decides
//! it and what to heed. The machine checks every change itself; what's checked
//! here is for a quick answer. As dashboard/src/machineConfig.ts and
//! dashboard/src/plainSettings.ts: change them together.

use std::collections::BTreeMap;

use hawk_client::recommended::{CHOICES, Said, looser};
use serde_json::{Map, Value, json};

use crate::machines::clean;

/// The few that matter first, in plain words, by what they're about.
const PLAIN: [(&str, &[(&str, &str)]); 3] = [
    (
        "What it allows",
        &[
            ("shell.enabled", "As whoever is signed in there"),
            ("shell.system", "With full control of the computer: SYSTEM on Windows, root on Linux"),
            ("files.enabled", "In and out of its drop folder"),
            ("displays.shareable", "Those that viewers can see"),
            ("clipboard.mode", "What's copied there"),
            ("audio.enabled", "What it plays, sent with the picture"),
        ],
    ),
    (
        "Changes from afar",
        &[
            ("remote.loosen", "What lets people do more, once it's off"),
            ("remote.access", "For someone who is given access, or more of it"),
        ],
    ),
    ("Updates", &[("update.policy", "Only those signed by Hawk install")]),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Flag,
    Number,
    Choice,
    Text,
}

#[derive(Debug, Clone)]
pub struct Setting {
    pub key: String,
    pub kind: Kind,
    description: String,
    choices: Vec<String>,
    min: i64,
    max: i64,
    unit: String,
    /// It takes effect at once; otherwise when the agent next starts.
    live: bool,
    locked: bool,
    /// The fleet that decides it: it's changed there.
    fleet: Option<String>,
    /// What it can't be given from here.
    refused: Vec<Value>,
    pub value: Value,
}

#[derive(Debug, Clone, Default)]
pub struct Config {
    /// Of the file they came from: a change names it.
    version: String,
    pub settings: Vec<Setting>,
    pub writable: bool,
    pub error: String,
}

/// What's changed here and not sent yet, by key.
pub type Draft = BTreeMap<String, Value>;

/// One line of the list.
#[derive(Debug, PartialEq, Eq)]
pub enum Line {
    Title(String),
    /// By its place in [`Config::settings`].
    Setting(usize),
}

fn setting(raw: &Value) -> Option<Setting> {
    let text = |name: &str| raw[name].as_str().unwrap_or_default();
    let list = |name: &str| raw[name].as_array().cloned().unwrap_or_default();
    let value = raw["value"].clone();
    let kind = match text("type") {
        "boolean" if value.is_boolean() => Kind::Flag,
        "integer" if value.is_i64() => Kind::Number,
        "choice" if value.is_string() => Kind::Choice,
        "text" if value.is_string() => Kind::Text,
        _ => return None,
    };
    Some(Setting {
        key: raw["key"].as_str()?.to_owned(),
        kind,
        description: clean(text("description")),
        choices: list("choices").iter().filter_map(|one| one.as_str().map(str::to_owned)).collect(),
        min: raw["min"].as_i64().unwrap_or(0),
        max: raw["max"].as_i64().unwrap_or(0),
        unit: clean(text("unit")),
        live: text("apply") == "live",
        // Anything unclear is read-only: the machine would refuse it anyway.
        locked: raw["locked"] != json!(false),
        fleet: raw["fleet"].as_str().map(clean),
        refused: list("refused"),
        value,
    })
}

/// A value as [`Said`] has it.
fn plainly(value: &Value) -> String {
    value.as_str().map_or_else(|| value.to_string(), str::to_owned)
}

/// A setting of a fleet: "Terminals: on".
pub fn setting_words(key: &str, value: &str) -> String {
    let known = CHOICES.iter().find(|choice| choice.key == key);
    known.map_or_else(|| clean(&format!("{key}: {value}")), |choice| clean(&format!("{}: {}", choice.label, choice.name_of(value))))
}

fn words_for(key: &str) -> Option<&'static str> {
    PLAIN.iter().flat_map(|(_, all)| *all).find(|(known, _)| *known == key).map(|(_, hint)| *hint)
}

impl Setting {
    pub fn label(&self) -> String {
        let known = CHOICES.iter().find(|choice| choice.key == self.key).map(|choice| choice.label);
        let known = known.or_else(|| (self.key == "audio.enabled").then_some("Sound"));
        known.map_or_else(|| clean(&self.key), str::to_owned)
    }

    /// What it's for.
    pub fn about(&self) -> String {
        words_for(&self.key).map_or_else(|| self.description.clone(), str::to_owned)
    }

    /// "On", "262144 bytes", "(empty)".
    pub fn shown(&self, value: &Value) -> String {
        let text = plainly(value);
        if let Some(choice) = CHOICES.iter().find(|choice| choice.key == self.key) {
            let name = choice.name_of(&text);
            return if name == "off" { "Never".into() } else { clean(name) };
        }
        match (self.kind, text.as_str()) {
            (Kind::Flag, "true") => "On".into(),
            (Kind::Flag, _) => "Off".into(),
            (Kind::Number, _) if !self.unit.is_empty() => format!("{text} {}", self.unit),
            (_, "") => "(empty)".into(),
            _ => clean(&text),
        }
    }

    fn others(&self) -> Vec<Value> {
        match self.kind {
            Kind::Flag => vec![json!(true), json!(false)],
            Kind::Choice => self.choices.iter().map(|one| json!(one)).collect(),
            Kind::Number | Kind::Text => Vec::new(),
        }
    }

    /// What it can be from here, what it is among them.
    fn options(&self) -> Vec<Value> {
        let mut all = self.others();
        all.retain(|one| *one == self.value || !self.refused.contains(one));
        all
    }

    /// Whether there's nothing to change it to from here.
    pub fn is_fixed(&self) -> bool {
        let stuck = matches!(self.kind, Kind::Flag | Kind::Choice) && self.options().iter().all(|one| *one == self.value);
        self.locked || self.fleet.is_some() || stuck
    }

    /// The one after `value`, of those it can be.
    pub fn after(&self, value: &Value) -> Option<Value> {
        let all = self.options();
        let at = all.iter().position(|one| one == value).map_or(0, |at| at + 1);
        all.get(at % all.len().max(1)).cloned()
    }

    /// What was typed for it, or why it can't be that.
    pub fn read(&self, typed: &str) -> Result<Value, String> {
        if self.kind == Kind::Number {
            let number = typed.trim().parse::<i64>().ok().filter(|number| (self.min..=self.max).contains(number));
            return number.map(|number| json!(number)).ok_or_else(|| format!("A whole number from {} to {}.", self.min, self.max));
        }
        // A tab is all the machine takes below a space.
        let fits = typed.len() <= 1024 && !typed.chars().any(|one| one.is_ascii_control() && one != '\t');
        if fits { Ok(json!(typed)) } else { Err("One line, at most 1024 bytes.".into()) }
    }

    /// Whether only someone at the machine could undo a change to this.
    fn is_one_way(&self, value: &Value) -> bool {
        *value != self.value && self.refused.contains(&self.value) && !self.refused.contains(value)
    }
}

impl Config {
    /// As the machine sent it.
    pub fn read(header: &Value) -> Option<Self> {
        Some(Self {
            version: header["version"].as_str()?.to_owned(),
            settings: header["settings"].as_array()?.iter().filter_map(setting).collect(),
            writable: header["writable"] == json!(true),
            error: clean(header["error"].as_str().unwrap_or_default()),
        })
    }

    pub fn now<'a>(&self, draft: &'a Draft, setting: &'a Setting) -> &'a Value {
        draft.get(&setting.key).unwrap_or(&setting.value)
    }

    /// The plain ones first, and the rest as the config file has them.
    pub fn lines(&self, draft: &Draft) -> Vec<Line> {
        let find = |key: &str| self.settings.iter().position(|setting| setting.key == key);
        // As the system says nothing where there are no terminals.
        let terminals = find("shell.enabled").is_some_and(|at| *self.now(draft, &self.settings[at]) == json!(true));
        let mut lines = Vec::new();
        for (title, all) in PLAIN {
            let there: Vec<_> =
                all.iter().filter(|(key, _)| terminals || *key != "shell.system").filter_map(|(key, _)| find(key)).collect();
            if !there.is_empty() {
                lines.push(Line::Title(title.into()));
                lines.extend(there.into_iter().map(Line::Setting));
            }
        }
        let rest: Vec<_> =
            self.settings.iter().enumerate().filter(|(_, setting)| words_for(&setting.key).is_none()).map(|(at, _)| at).collect();
        if !rest.is_empty() {
            lines.push(Line::Title("The rest, as its config file has it".into()));
            lines.extend(rest.into_iter().map(Line::Setting));
        }
        lines
    }

    /// Who decides it, if that isn't whoever looks.
    pub fn decided_by(&self, setting: &Setting) -> Option<String> {
        if let Some(fleet) = &setting.fleet {
            return Some(format!("Set by {fleet}: it's changed on the dashboard's Fleets page."));
        }
        if setting.locked {
            return Some("Only someone at the machine can change it.".into());
        }
        if !self.writable {
            return Some("You can see it, not change it.".into());
        }
        if !setting.is_fixed() {
            return None;
        }
        let waits = self.settings.iter().any(|one| one.key == "remote.loosen" && one.value == json!("wait"));
        let fleet = waits && setting.key != "update.policy" && !setting.key.starts_with("remote.");
        Some(if fleet { "Its fleet can change it, or someone at the machine." } else { "Only someone at the machine can change it." }.into())
    }

    /// What to heed about it as it's drafted.
    pub fn warning(&self, setting: &Setting, draft: &Draft, relay: &Said) -> Option<String> {
        let value = self.now(draft, setting);
        if setting.is_one_way(value) {
            return Some(format!("From here you can't set it back to \"{}\".", setting.shown(&setting.value)));
        }
        // What a fleet decides was agreed to there.
        if setting.fleet.is_some() {
            return None;
        }
        let now: Said = self.settings.iter().map(|one| (one.key.clone(), plainly(self.now(draft, one)))).collect();
        let more = looser(&now, relay).into_iter().find(|more| more.key == setting.key)?;
        let who = if more.by_relay { "Your relay" } else { "Hawk" };
        Some(format!("{} {who} recommends \"{}\".", more.opens, setting.shown(&json!(more.recommended))))
    }

    /// Leaves out what the machine has by now.
    pub fn tidy(&self, draft: &mut Draft) {
        draft.retain(|key, value| {
            self.settings.iter().any(|setting| setting.key == *key && setting.value != *value && !setting.is_fixed())
        });
    }

    /// For the person to agree to: each change, and what to heed about it.
    pub fn in_words(&self, draft: &Draft, relay: &Said) -> Vec<String> {
        let changed = self.settings.iter().filter(|setting| draft.contains_key(&setting.key));
        let one = |setting: &Setting| {
            let (from, to) = (setting.shown(&setting.value), setting.shown(self.now(draft, setting)));
            let heed = self.warning(setting, draft, relay).map(|warning| format!("  {warning}"));
            std::iter::once(format!("{}: {from} → {to}", setting.label())).chain(heed).collect::<Vec<_>>()
        };
        changed.flat_map(one).collect()
    }

    /// The change, for the machine.
    pub fn change(&self, draft: &Draft) -> String {
        json!({ "version": self.version, "changes": draft.clone().into_iter().collect::<Map<_, _>>() }).to_string()
    }

    /// Whether all of these are so there; then, whether some count only once
    /// its agent starts again.
    pub fn has(&self, sent: &Draft) -> Option<bool> {
        let of = |key: &String| self.settings.iter().find(|setting| setting.key == *key);
        let all = sent.iter().all(|(key, value)| of(key).is_some_and(|setting| setting.value == *value));
        all.then(|| sent.keys().filter_map(of).any(|setting| !setting.live))
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn example() -> Value {
        let flag = |key: &str, value: bool, refused: Value| {
            json!({ "key": key, "type": "boolean", "description": "It's on or off", "choices": [], "min": 0, "max": 0, "unit": "",
                "apply": "live", "locked": false, "fleet": null, "refused": refused, "value": value, "default": false })
        };
        let other = |key: &str, more: Value| {
            let mut all = flag(key, false, json!([]));
            all.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            all
        };
        json!({ "version": "v1", "writable": true, "saved": false, "error": "", "settings": [
            other("stream.fps", json!({ "type": "integer", "min": 1, "max": 60, "unit": "pictures a second", "value": 30, "apply": "restart" })),
            flag("shell.enabled", true, json!([true])),
            flag("shell.system", false, json!([true])),
            flag("files.enabled", false, json!([])),
            other("clipboard.mode", json!({ "type": "choice", "choices": ["off", "pull", "sync"], "value": "pull", "refused": ["sync"] })),
            other("remote.loosen", json!({ "type": "choice", "choices": ["auto", "wait", "machine"], "value": "wait", "fleet": "Paris" })),
            other("update.policy", json!({ "type": "choice", "choices": ["off", "notify", "auto"], "value": "notify" })),
            other("shell.command", json!({ "type": "text", "value": "", "locked": true })),
            json!({ "key": "from.later", "type": "colour", "value": 3 }),
        ] })
    }

    fn at<'a>(config: &'a Config, key: &str) -> &'a Setting {
        config.settings.iter().find(|setting| setting.key == key).unwrap()
    }

    #[test]
    fn the_plain_ones_come_first() {
        let config = Config::read(&example()).unwrap();
        let shown = |draft: &Draft| -> Vec<String> {
            let line = |line: Line| match line {
                Line::Title(title) => format!("# {}", title.split([',', ' ']).next().unwrap()),
                Line::Setting(at) => config.settings[at].label(),
            };
            config.lines(draft).into_iter().map(line).collect()
        };
        let all = [
            "# What", "Terminals and scripts", "Terminals as System", "Files", "Clipboard", "# Changes", "Turning these on from afar",
            "# Updates", "New versions of Hawk", "# The", "stream.fps", "shell.command",
        ];
        assert_eq!(shown(&Draft::new()), all);
        let off = Draft::from([("shell.enabled".into(), json!(false))]);
        assert!(!shown(&off).contains(&"Terminals as System".to_owned()));
    }

    #[test]
    fn only_what_can_be_had_from_here() {
        let config = Config::read(&example()).unwrap();
        let clipboard = at(&config, "clipboard.mode");
        assert_eq!(clipboard.after(&json!("pull")), Some(json!("off")));
        assert_eq!(clipboard.after(&json!("off")), Some(json!("pull")));
        assert_eq!(at(&config, "files.enabled").after(&json!(false)), Some(json!(true)));
        let fixed: Vec<_> = config.settings.iter().filter(|setting| setting.is_fixed()).map(|setting| setting.key.as_str()).collect();
        assert_eq!(fixed, ["shell.system", "remote.loosen", "shell.command"]);
        let by = |key| config.decided_by(at(&config, key));
        assert_eq!(by("shell.system").unwrap(), "Its fleet can change it, or someone at the machine.");
        assert!(by("remote.loosen").unwrap().starts_with("Set by Paris"));
        assert!(by("shell.command").unwrap().starts_with("Only someone"));
        assert_eq!(by("files.enabled"), None);
        let fps = at(&config, "stream.fps");
        assert_eq!(fps.read(" 24 "), Ok(json!(24)));
        assert!(fps.read("61").unwrap_err().contains("from 1 to 60") && fps.read("x").is_err());
        assert!(at(&config, "shell.command").read("a\x1bb").is_err());
        let names = [("update.policy", "off"), ("update.policy", "notify"), ("clipboard.mode", "sync")];
        let names = names.map(|(key, value)| at(&config, key).shown(&json!(value)));
        assert_eq!(names, ["Never", "When you say so", "Every copy is sent"]);
        assert_eq!(fps.shown(&json!(30)), "30 pictures a second");
    }

    #[test]
    fn what_to_heed() {
        let config = Config::read(&example()).unwrap();
        let relay = Said::new();
        let draft = Draft::from([("shell.enabled".into(), json!(false)), ("files.enabled".into(), json!(true)), ("stream.fps".into(), json!(24))]);
        let words = config.in_words(&draft, &relay);
        assert_eq!(words[0], "stream.fps: 30 pictures a second → 24 pictures a second");
        assert_eq!(words[1..3], ["Terminals and scripts: On → Off", "  From here you can't set it back to \"On\"."]);
        assert_eq!(words[3], "Files: Off → On");
        assert!(words[4].contains("put files on this computer") && words[4].ends_with("Hawk recommends \"Off\"."), "{words:?}");
        let change: Value = serde_json::from_str(&config.change(&draft)).unwrap();
        assert_eq!(change, json!({ "version": "v1", "changes": { "shell.enabled": false, "files.enabled": true, "stream.fps": 24 } }));
        assert_eq!(config.has(&draft), None);
        assert_eq!(config.has(&Draft::from([("files.enabled".into(), json!(false))])), Some(false));
        assert_eq!(config.has(&Draft::from([("stream.fps".into(), json!(30))])), Some(true));
        // Of what was drafted, what the machine has by now isn't a change.
        let mut draft = Draft::from([("files.enabled".into(), json!(false)), ("stream.fps".into(), json!(24)), ("gone".into(), json!(1))]);
        config.tidy(&mut draft);
        assert_eq!(draft.into_keys().collect::<Vec<_>>(), ["stream.fps"]);
    }
}
