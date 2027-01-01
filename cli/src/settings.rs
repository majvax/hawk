//! What a fleet can say of its machines' settings, in words. The machines
//! have the last word on each: one they don't know, or a value they don't
//! take, changes nothing there. As dashboard/src/fleetSettings.ts: change them
//! together.

use std::collections::{BTreeMap, BTreeSet};

use hawk_client::fleet::{Fleet, SecondPerson, Setting, Settings};
use hawk_client::recommended::{PROFILES, Profile, Said, looser};

use crate::groups::counted;
use crate::machines::clean;

pub struct FleetSetting {
    pub key: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
    /// As in the list, each with its name, the one that lets people do the
    /// most first.
    pub values: &'static [(&'static str, &'static str)],
    /// The value that lets people do more than the others: machines take it
    /// only if they were set up to.
    pub looser: Option<&'static str>,
    /// Machines keep it once they've heard it, whatever the fleet says later:
    /// only someone at each of them sets it back.
    pub for_good: bool,
}

const ON_OFF: &[(&str, &str)] = &[("true", "On"), ("false", "Off")];

const fn plain(key: &'static str, label: &'static str, hint: &'static str, values: &'static [(&'static str, &'static str)]) -> FleetSetting {
    FleetSetting { key, label, hint, values, looser: None, for_good: false }
}

const fn opens(key: &'static str, label: &'static str, hint: &'static str) -> FleetSetting {
    FleetSetting { looser: Some("true"), ..plain(key, label, hint, ON_OFF) }
}

const fn for_good(key: &'static str, label: &'static str, hint: &'static str, values: &'static [(&'static str, &'static str)]) -> FleetSetting {
    FleetSetting { for_good: true, ..plain(key, label, hint, values) }
}

pub const SETTINGS: &[(&str, &[FleetSetting])] = &[
    (
        "Terminal and scripts",
        &[
            opens("shell.enabled", "Terminals", ""),
            opens("scripts.enabled", "Scripts", "Where terminals are on"),
            opens("shell.system", "As System", "Terminals and scripts with full control of the computer; root on Linux"),
            plain(
                "shell.keep_minutes",
                "Left running",
                "How long a terminal goes on without anyone",
                &[("10080", "A week"), ("1440", "A day"), ("480", "8 hours"), ("60", "An hour"), ("0", "Not at all")],
            ),
        ],
    ),
    (
        "Files",
        &[
            opens("files.enabled", "Files", "In and out of the drop folder"),
            plain(
                "files.max_size",
                "The largest file",
                "",
                &[("68719476736", "64 GB"), ("10737418240", "10 GB"), ("1073741824", "1 GB"), ("104857600", "100 MB")],
            ),
        ],
    ),
    (
        "Screen",
        &[
            FleetSetting {
                looser: Some("all"),
                ..plain("displays.shareable", "Displays", "", &[("all", "All"), ("primary", "Only the primary one")])
            },
            plain(
                "stream.quality",
                "Quality",
                "Until a viewer picks another",
                &[("auto", "Auto"), ("max", "Max"), ("high", "High"), ("balanced", "Balanced"), ("low", "Low")],
            ),
            plain("audio.enabled", "Sound", "On Windows", ON_OFF),
            plain(
                "clipboard.mode",
                "Clipboard",
                "On Windows",
                &[("sync", "Every copy is sent to viewers"), ("pull", "Paste in, and read when asked"), ("off", "Off")],
            ),
            plain("clipboard.images", "Copied pictures", "On Windows", ON_OFF),
        ],
    ),
    (
        "Health",
        &[
            plain("metrics.enabled", "Health", "Numbers, history and alerts", ON_OFF),
            plain("metrics.history_days", "History", "", &[("90", "90 days"), ("30", "30 days"), ("7", "7 days"), ("1", "A day")]),
        ],
    ),
    (
        "Who decides",
        &[
            for_good("update.policy", "New versions of Hawk", "On Windows", &[("notify", "Someone installs them"), ("off", "None")]),
            for_good(
                "remote.loosen",
                "Letting people do more",
                "Terminals, files, System and every display",
                &[("wait", "By its fleet, after a wait"), ("machine", "Only at the machine")],
            ),
            for_good(
                "remote.access",
                "New access counts",
                "For people who are given something new, not when it's taken away",
                &[("wait", "After a wait"), ("accept", "Once accepted at the machine")],
            ),
            for_good(
                "remote.wait_hours",
                "The wait",
                "Where something waits; those who could stop it are told at once",
                &[("24", "A day"), ("72", "3 days"), ("168", "A week")],
            ),
        ],
    ),
];

pub fn all() -> impl Iterator<Item = &'static FleetSetting> {
    SETTINGS.iter().flat_map(|(_, all)| *all)
}

pub fn find(key: &str) -> Option<&'static FleetSetting> {
    all().find(|setting| setting.key == key)
}

pub fn value_name(key: &str, value: &str) -> String {
    let known = find(key).and_then(|setting| setting.values.iter().find(|(one, _)| *one == value));
    known.map_or_else(|| clean(value), |(_, name)| (*name).to_owned())
}

/// "Terminals on", "Quality “Low”".
pub fn words(key: &str, value: &str) -> String {
    let label = find(key).map_or_else(|| clean(key), |setting| setting.label.to_owned());
    match value_name(key, value).as_str() {
        name @ ("On" | "Off") => format!("{label} {}", name.to_lowercase()),
        name => format!("{label} “{name}”"),
    }
}

/// Those it says that this `hawk` doesn't know; they stay as they are.
pub fn others(settings: &Settings) -> Vec<String> {
    settings.iter().filter(|(key, _)| find(key).is_none()).map(|(key, one)| clean(&format!("{key} = {}", one.value))).collect()
}

/// With one changed. None says nothing of it.
pub fn with(settings: &Settings, key: &str, value: Option<&str>) -> Settings {
    let looser = find(key).and_then(|setting| setting.looser);
    settings.with(key, value.map(|value| Setting { value: value.to_owned(), looser: looser == Some(value) }))
}

/// What the fleets above say of it, the nearest first, and which.
pub fn inherited(fleet: &Fleet, id: &str, key: &str) -> Option<(String, String)> {
    fleet.upwards(id).skip(1).find_map(|(_, inner)| Some((inner.settings.get(key)?.value.clone(), clean(&inner.name))))
}

/// How many machines go by what this fleet says of it: not those in a fleet
/// inside that says something itself.
fn reached_by(fleet: &Fleet, id: &str, key: &str) -> usize {
    let goes_by = |into: &str| {
        let nearest = fleet.upwards(into).find(|(at, inner)| *at == id || inner.settings.get(key).is_some());
        nearest.is_some_and(|(at, _)| at == id)
    };
    fleet.machines.values().filter(|machine| goes_by(&machine.fleet)).count()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Heed {
    Nothing,
    /// It can let people do more.
    Looser,
    ForGood,
}

/// Said before it's signed, a line for each change: "Terminals on, for 500
/// machines."
pub fn said_of(fleet: &Fleet, id: &str, before: &Settings, after: &Settings) -> Vec<(String, Heed)> {
    let known: BTreeSet<&str> = before.iter().chain(after.iter()).map(|(key, _)| key).collect();
    let ordered = all().map(|setting| setting.key).filter(|key| known.contains(key));
    let keys = ordered.chain(known.iter().copied().filter(|key| find(key).is_none()));
    let one = |key: &str| {
        let count = counted(reached_by(fleet, id, key), "machine", "machines");
        if let Some(setting) = after.get(key) {
            let heed = match find(key) {
                _ if setting.looser => Heed::Looser,
                Some(known) if known.for_good => Heed::ForGood,
                _ => Heed::Nothing,
            };
            return (format!("{}, for {count}.", words(key, &setting.value)), heed);
        }
        let then = inherited(fleet, id, key)
            .map_or_else(|| "each machine's own".into(), |(value, from)| format!("what {from} says ({})", value_name(key, &value)));
        // It may have held them back.
        let held = before.get(key).is_some_and(|one| !one.looser) && find(key).is_some_and(|known| known.looser.is_some());
        let label = find(key).map_or_else(|| clean(key), |setting| setting.label.to_owned());
        (format!("{label}: {then}, for {count}."), if held { Heed::Looser } else { Heed::Nothing })
    };
    keys.filter(|key| before.get(key) != after.get(key)).map(one).collect()
}

/// The same with what to heed, for the person to agree to.
pub fn in_words(said: &[(String, Heed)]) -> Vec<String> {
    let mut lines: Vec<String> = said.iter().map(|(text, _)| text.clone()).collect();
    if said.iter().any(|(_, heed)| *heed == Heed::Looser) {
        lines.push("This can let people do more. Machines that keep that to themselves don't take it, and those that wait do later.".into());
    }
    let kept: Vec<_> = said.iter().filter(|(_, heed)| *heed == Heed::ForGood).collect();
    if !kept.is_empty() {
        lines.push("The machines keep what's under \"Who decides\": going back takes someone at each of them.".into());
    }
    lines
}

/// What a fleet can say of a profile. Not what its machines would keep for
/// good, unless being strict about that is what the profile is for.
fn said_in(profile: &Profile, relay: &Said) -> BTreeMap<String, String> {
    let own = profile.own(relay);
    let strict = |key: &str, value: &str| looser(&Said::from([(key.to_owned(), value.to_owned())]), &Said::new()).is_empty();
    let mut all = profile.settings(relay);
    all.retain(|key, value| {
        let known = find(key).filter(|setting| setting.values.iter().any(|(one, _)| one == value));
        known.is_some_and(|setting| !setting.for_good || own.contains_key(key) && strict(key, value))
    });
    all
}

/// With all of it said, over what was.
pub fn with_profile(settings: &Settings, profile: &Profile, relay: &Said) -> Settings {
    said_in(profile, relay).iter().fold(settings.clone(), |all, (key, value)| with(&all, key, Some(value)))
}

/// The profile they're as, if they say all of it.
pub fn profile_said(settings: &Settings, relay: &Said) -> Option<&'static Profile> {
    let all = PROFILES.iter().map(|profile| (profile, said_in(profile, relay)));
    let fits = all.filter(|(_, said)| said.iter().all(|(key, value)| settings.get(key).is_some_and(|one| one.value == *value)));
    // The one that says the most, and of those the first.
    fits.rev().max_by_key(|(_, said)| said.len()).map(|(profile, _)| profile)
}

/// From how many machines on a change is large, to choose from.
pub const LARGE: [u64; 6] = [1, 2, 10, 50, 100, 500];
/// After how many hours the owner can go ahead alone.
pub const ALONE: [i64; 3] = [24, 72, 168];

pub fn hours_text(hours: i64) -> String {
    let (count, one, many) = if hours % 24 == 0 { (hours / 24, "day", "days") } else { (hours, "hour", "hours") };
    counted(usize::try_from(count).unwrap_or(0), one, many)
}

pub fn from_text(machines: u64) -> String {
    if machines == 1 { "For any machine".into() } else { format!("From {machines} machines") }
}

pub fn rule_text(second: Option<SecondPerson>) -> String {
    let Some(second) = second else { return "One person is enough for anything they may do.".into() };
    let from = if second.machines == 1 { "any machine".into() } else { format!("{} machines or more", second.machines) };
    format!(
        "A second person has to agree when a setting lets people do more, when somebody gets access to {from}, and when they get a say in who has it. The owner can go ahead alone after {}.",
        hours_text(second.hours)
    )
}

pub fn rule_fields(second: Option<SecondPerson>) -> Vec<(&'static str, String)> {
    let said = |number: Option<String>| number.unwrap_or_else(|| "-".into());
    vec![
        ("machines", said(second.map(|second| second.machines.to_string()))),
        ("hours", said(second.map(|second| second.hours.to_string()))),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::groups::tests::company;

    fn parse(text: &str) -> Settings {
        Settings::parse(text).unwrap()
    }

    #[test]
    fn the_dashboard_has_the_same() {
        let theirs = include_str!("../../dashboard/src/fleetSettings.ts");
        let table = theirs.split_once("FLEET_SETTINGS").unwrap().1.split_once("\n];").unwrap().0;
        assert_eq!(table.matches("key: \"").count(), all().count());
        assert_eq!(table.matches("forGood: true").count(), all().filter(|one| one.for_good).count());
        for setting in all() {
            let own = table.split_once(&format!("key: \"{}\"", setting.key)).unwrap_or_else(|| panic!("no {}", setting.key)).1;
            let own = own.split("key: \"").next().unwrap();
            assert!(own.contains(&format!("label: \"{}\"", setting.label)), "{}", setting.key);
            assert!(setting.hint.is_empty() != own.contains(&format!("hint: \"{}\"", setting.hint)), "{}", setting.key);
            assert_eq!(setting.looser.is_some(), own.contains("looser: "), "{}", setting.key);
            if setting.values != ON_OFF {
                assert!(setting.values.iter().all(|(value, name)| own.contains(&format!("[\"{value}\", \"{name}\"]"))), "{}", setting.key);
            }
        }
    }

    #[test]
    fn what_a_change_comes_to() {
        let (all, ..) = company();
        let fleet = &all.lists[0].fleet;
        let says = |id: &str, before: &str, after: &str| said_of(fleet, id, &parse(before), &parse(after));
        assert_eq!(says("top", "", "+shell.enabled=true"), [("Terminals on, for 2 machines.".into(), Heed::Looser)]);
        assert_eq!(
            says("paris", "files.enabled=false,stream.quality=low", "remote.loosen=machine"),
            [
                ("Files: each machine's own, for 1 machine.".into(), Heed::Looser),
                ("Quality: each machine's own, for 1 machine.".into(), Heed::Nothing),
                ("Letting people do more “Only at the machine”, for 1 machine.".into(), Heed::ForGood),
            ]
        );
        assert_eq!(says("top", "new.thing=1", "new.thing=1"), []);
        assert_eq!(others(&parse("new.thing=1,files.enabled=false")), ["new.thing = 1"]);
        let lines = in_words(&says("top", "", "+shell.enabled=true,remote.loosen=machine"));
        assert!(lines.len() == 4 && lines[3].contains("each of them"), "{lines:?}");
    }

    #[test]
    fn what_they_are_for() {
        let (none, relay) = (Settings::default(), Said::new());
        let personal = with_profile(&none, Profile::named("personal").unwrap(), &relay);
        assert_eq!(personal.get("shell.enabled"), Some(&Setting { value: "true".into(), looser: true }));
        // What machines would keep stays theirs, but for what it's for.
        assert!(personal.get("remote.loosen").is_none() && personal.get("update.policy").is_none());
        let family = with_profile(&none, Profile::named("family").unwrap(), &relay);
        assert_eq!(family.get("remote.access").map(|one| one.value.as_str()), Some("wait"));
        assert_eq!(profile_said(&personal, &relay).map(|one| one.name), Some("personal"));
        assert_eq!(profile_said(&family, &relay).map(|one| one.name), Some("family"));
        assert_eq!(profile_said(&none, &relay), None);
    }

    #[test]
    fn the_rule() {
        assert!(rule_text(None).contains("One person is enough"));
        let text = rule_text(Some(SecondPerson { machines: 10, hours: 72 }));
        assert!(text.contains("10 machines or more") && text.ends_with("after 3 days."), "{text}");
        assert_eq!(rule_fields(None)[0].1, "-");
    }
}
