//! What a machine should allow until whoever has it wants more: Hawk's own
//! recommendation, with what a relay recommends on top. Setup starts from it,
//! and a machine's page shows where it's looser.
//!
//! A relay can only recommend something stricter than Hawk does. Otherwise a
//! dishonest one could talk people into opening their computers: whoever reads
//! its answer passes over the rest ([`stricter`]).
//!
//! dashboard/src/recommended.ts and app/lib/recommended.dart have the same
//! table: `tests/recommended.json` holds all of them to it. hawk-setup reads
//! this file as its own, so it only takes the standard library.

use std::collections::BTreeMap;

pub struct Choice {
    /// As in the machine's config: the table, a dot, the key.
    pub key: &'static str,
    pub label: &'static str,
    /// The loosest first.
    pub values: &'static [Value],
    /// What Hawk recommends.
    pub hawk: &'static str,
}

pub struct Value {
    /// As in the machine's config.
    pub value: &'static str,
    pub name: &'static str,
    /// What it lets someone do that the next one doesn't; empty for the last.
    pub opens: &'static str,
}

/// Values by their keys.
pub type Said = BTreeMap<String, String>;

const fn value(value: &'static str, name: &'static str, opens: &'static str) -> Value {
    Value { value, name, opens }
}

pub const CHOICES: &[Choice] = &[
    Choice {
        key: "shell.enabled",
        label: "Terminals and scripts",
        values: &[
            value("true", "On", "Anyone who gets into your Hawk account can run programs here."),
            value("false", "Off", ""),
        ],
        hawk: "false",
    },
    Choice {
        key: "shell.system",
        label: "Terminals as System",
        values: &[
            value("true", "On", "Anyone who gets into your Hawk account can take over this whole computer, every account on it included."),
            value("false", "Off", ""),
        ],
        hawk: "false",
    },
    Choice {
        key: "files.enabled",
        label: "Files",
        values: &[
            value("true", "On", "Anyone who gets into your Hawk account can put files on this computer, and take those in its Hawk folder."),
            value("false", "Off", ""),
        ],
        hawk: "false",
    },
    Choice {
        key: "displays.shareable",
        label: "Screens",
        values: &[
            value("all", "All of them", "Whoever watches can see every screen, not only the main one."),
            value("primary", "Only the main one", ""),
        ],
        hawk: "all",
    },
    Choice {
        key: "clipboard.mode",
        label: "Clipboard",
        values: &[
            value("sync", "Every copy is sent", "Whoever is connected gets everything you copy here, passwords too."),
            value("pull", "Read when asked", "Whoever is connected can read what you last copied here."),
            value("off", "Off", ""),
        ],
        hawk: "pull",
    },
    Choice {
        key: "update.policy",
        label: "New versions of Hawk",
        values: &[
            value("auto", "By themselves", "New versions install without asking you. Only those signed by Hawk do."),
            value("notify", "When you say so", ""),
        ],
        hawk: "notify",
    },
    Choice {
        key: "remote.loosen",
        label: "Turning these on from afar",
        values: &[
            value("auto", "At once", "Anyone who gets into your Hawk account can turn on terminals, files and the rest, with nobody at this computer."),
            value("wait", "After a wait", "This computer's fleet can turn on terminals, files and the rest a day later, with nobody at this computer."),
            value("machine", "Never", ""),
        ],
        hawk: "machine",
    },
    Choice {
        key: "remote.access",
        label: "New access counts",
        values: &[
            value("auto", "At once", "Someone who is given access here has it before anyone can stop it."),
            value("wait", "After a wait", "Someone who is given access here has it a day later, unless it's stopped."),
            value("accept", "Once accepted", ""),
        ],
        hawk: "auto",
    },
];

/// What a machine is for: it fills its settings in, and is nothing more. The
/// machine only ever knows of the settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Profile {
    /// For a command line.
    pub name: &'static str,
    pub label: &'static str,
    pub about: &'static str,
    /// Where it's otherwise than Hawk recommends.
    pub values: &'static [(&'static str, &'static str)],
}

pub const PROFILES: &[Profile] = &[
    Profile {
        name: "recommended",
        label: "Recommended",
        about: "Its screen, mouse and keyboard, and little else.",
        values: &[],
    },
    Profile {
        name: "personal",
        label: "Personal",
        about: "Your own computer: its terminals and files too.",
        values: &[("shell.enabled", "true"), ("files.enabled", "true")],
    },
    Profile {
        name: "server",
        label: "Server",
        about: "One with nobody at it: terminals as System and files too, and its fleet can turn on more, a day later.",
        values: &[("shell.enabled", "true"), ("shell.system", "true"), ("files.enabled", "true"), ("remote.loosen", "wait")],
    },
    Profile {
        name: "family",
        label: "Family PC",
        about: "Someone else's, that you help with: as recommended, but it updates by itself, and people you share it with wait a day.",
        values: &[("update.policy", "auto"), ("remote.access", "wait")],
    },
];

impl Profile {
    pub fn named(name: &str) -> Option<&'static Self> {
        PROFILES.iter().find(|one| one.name == name)
    }

    /// What it says itself. Where that's stricter than Hawk, a relay may be
    /// stricter still.
    pub fn own(&self, relay: &Said) -> Said {
        let value = |(key, value): &(&str, &str)| {
            let choice = CHOICES.iter().find(|choice| choice.key == *key)?;
            let mut at = choice.place(value)?;
            if at > choice.hawk() {
                at = at.max(choice.recommended(relay));
            }
            Some(((*key).to_owned(), choice.values[at].value.to_owned()))
        };
        self.values.iter().filter_map(value).collect()
    }

    /// Every setting: the rest is as recommended.
    pub fn settings(&self, relay: &Said) -> Said {
        recommended(relay).into_iter().chain(self.own(relay)).collect()
    }
}

/// Something that lets people do more than is recommended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Looser {
    pub key: &'static str,
    pub label: &'static str,
    pub name: &'static str,
    pub opens: &'static str,
    /// The value that is recommended.
    pub recommended: &'static str,
    /// By the relay, and not by Hawk.
    pub by_relay: bool,
}

impl Choice {
    fn place(&self, value: &str) -> Option<usize> {
        self.values.iter().position(|one| one.value == value)
    }

    /// "Off": what a value is called.
    pub fn name_of<'a>(&self, value: &'a str) -> &'a str {
        self.place(value).map_or(value, |at| self.values[at].name)
    }

    fn hawk(&self) -> usize {
        self.place(self.hawk).expect("it's one of them")
    }

    /// Where the recommended value is.
    fn recommended(&self, relay: &Said) -> usize {
        relay.get(self.key).and_then(|said| self.place(said)).unwrap_or(0).max(self.hawk())
    }
}

/// Whether there's such a setting with such a value.
pub fn can_be(key: &str, value: &str) -> bool {
    CHOICES.iter().any(|choice| choice.key == key && choice.place(value).is_some())
}

/// Of what a relay recommends, what counts.
pub fn stricter(relay: &Said) -> Said {
    let counts = |choice: &&Choice| choice.recommended(relay) > choice.hawk();
    let own = |choice: &Choice| (choice.key.to_owned(), choice.values[choice.recommended(relay)].value.to_owned());
    CHOICES.iter().filter(counts).map(own).collect()
}

/// Every setting as it's recommended.
pub fn recommended(relay: &Said) -> Said {
    CHOICES
        .iter()
        .map(|choice| (choice.key.to_owned(), choice.values[choice.recommended(relay)].value.to_owned()))
        .collect()
}

/// Where `now` lets people do more. What it leaves out doesn't.
pub fn looser(now: &Said, relay: &Said) -> Vec<Looser> {
    let shells = now.get("shell.enabled").is_some_and(|on| on == "true");
    let all = CHOICES.iter().filter(|choice| shells || choice.key != "shell.system");
    let looser = |choice: &'static Choice| {
        let recommended = choice.recommended(relay);
        let value = &choice.values[now.get(choice.key).and_then(|now| choice.place(now)).filter(|at| *at < recommended)?];
        Some(Looser {
            key: choice.key,
            label: choice.label,
            name: value.name,
            opens: value.opens,
            recommended: choice.values[recommended].value,
            by_relay: recommended > choice.hawk(),
        })
    };
    all.filter_map(looser).collect()
}

/// What a machine allows, a line for each, with the fleet that decides it where
/// one does (`by`, by setting).
pub fn in_lines(now: &Said, by: &BTreeMap<String, String>) -> Vec<String> {
    let terminals = now.get("shell.enabled").is_some_and(|on| on == "true");
    let all = CHOICES.iter().filter(|choice| terminals || choice.key != "shell.system");
    let line = |choice: &Choice| {
        let by = by.get(choice.key).map(|fleet| format!(" (set by {fleet})")).unwrap_or_default();
        Some(format!("{}: {}{by}", choice.label, choice.name_of(now.get(choice.key)?)))
    };
    all.filter_map(line).collect()
}

#[cfg(test)]
mod tests {
    use serde_json::Value as Json;

    use super::*;

    #[test]
    fn who_decides_is_said() {
        let pairs = |all: &[(&str, &str)]| all.iter().map(|(key, value)| ((*key).to_owned(), (*value).to_owned())).collect();
        let now = pairs(&[("shell.enabled", "true"), ("shell.system", "true"), ("files.enabled", "false")]);
        let by = pairs(&[("shell.enabled", "Paris")]);
        let lines = ["Terminals and scripts: On (set by Paris)", "Terminals as System: On", "Files: Off"];
        assert_eq!(in_lines(&now, &by), lines);
        // As System takes terminals.
        let now = pairs(&[("shell.enabled", "false"), ("shell.system", "true")]);
        assert_eq!(in_lines(&now, &by), ["Terminals and scripts: Off (set by Paris)"]);
    }

    #[test]
    fn as_the_dashboard_and_the_app_have_it() {
        let examples: Json = serde_json::from_str(include_str!("../tests/recommended.json")).unwrap();
        let text = |json: &Json| json.as_str().unwrap().to_owned();
        let said = |json: &Json| -> Said { json.as_object().unwrap().iter().map(|(key, value)| (key.clone(), text(value))).collect() };
        let choices = examples["choices"].as_array().unwrap();
        assert_eq!(choices.len(), CHOICES.len());
        for (choice, theirs) in CHOICES.iter().zip(choices) {
            assert_eq!([choice.key, choice.label, choice.hawk], ["key", "label", "hawk"].map(|name| theirs[name].as_str().unwrap()));
            let values: Vec<_> = choice.values.iter().map(|one| [one.value, one.name, one.opens]).collect();
            assert_eq!(serde_json::to_value(values).unwrap(), theirs["values"], "{}", choice.key);
        }
        for case in examples["cases"].as_array().unwrap() {
            let (name, relay) = (&case["name"], said(&case["relay"]));
            assert_eq!(stricter(&relay), said(&case["counts"]), "{name}");
            let now: Said = recommended(&Said::new()).into_iter().chain(said(&case["now"])).collect();
            let found = looser(&now, &relay).into_iter().map(|one| serde_json::json!([one.key, one.recommended, one.by_relay]));
            assert_eq!(Json::Array(found.collect()), case["looser"], "{name}");
        }
        let profiles = examples["profiles"].as_array().unwrap();
        assert_eq!(profiles.len(), PROFILES.len());
        for (one, theirs) in PROFILES.iter().zip(profiles) {
            assert_eq!([one.name, one.label, one.about], ["name", "label", "about"].map(|name| theirs[name].as_str().unwrap()));
            let values: Said = one.values.iter().map(|(key, value)| ((*key).to_owned(), (*value).to_owned())).collect();
            assert!(values.iter().all(|(key, value)| can_be(key, value)));
            assert_eq!(values, said(&theirs["values"]), "{}", one.name);
        }
        for case in examples["profileCases"].as_array().unwrap() {
            let profile = Profile::named(case["profile"].as_str().unwrap()).unwrap();
            assert_eq!(profile.settings(&said(&case["relay"])), said(&case["settings"]), "{}", case["name"]);
        }
    }
}
