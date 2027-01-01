//! What there is to allow on a machine, as people are shown it, and the
//! ready-made sets. As dashboard/src/permissions.ts and
//! app/lib/permissions.dart: change them together.

use std::collections::BTreeSet;

use hawk_client::fleet::Permissions;
use hawk_client::protocol::Machine;

use crate::machines::clean;

/// By name: `screen.watch`, `terminal.open@user`.
pub type Ticks = BTreeSet<String>;

/// The part of a machine it's about, for those without it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Any,
    Screen,
    Files,
    Shell,
    Health,
}

/// What they're for: one machine, by what it has, or a group.
#[derive(Clone, Copy)]
pub enum Where<'a> {
    Machine(&'a Machine),
    /// With what's of use on a whole fleet only, if it covers one.
    Group { fleets: bool },
}

impl<'a> From<&'a Machine> for Where<'a> {
    fn from(machine: &'a Machine) -> Self {
        Self::Machine(machine)
    }
}

impl Where<'_> {
    fn has(self, part: Part) -> bool {
        let Self::Machine(machine) = self else { return true };
        match part {
            Part::Any => true,
            Part::Screen => machine.has_screen(),
            Part::Files => machine.has_files(),
            Part::Shell => machine.has_shell(),
            Part::Health => machine.has_metrics(),
        }
    }

    fn is_wide(self) -> bool {
        matches!(self, Self::Group { fleets: true })
    }
}

struct Known {
    id: &'static str,
    label: &'static str,
    hint: &'static str,
    /// What it's no use without.
    needs: &'static str,
    /// If that's another than its section's.
    part: Part,
    /// Of no use on one machine alone.
    wide: bool,
}

const fn one(id: &'static str, label: &'static str, hint: &'static str, needs: &'static str) -> Known {
    Known { id, label, hint, needs, part: Part::Any, wide: false }
}

const fn wide(id: &'static str, label: &'static str, hint: &'static str, needs: &'static str) -> Known {
    Known { wide: true, ..one(id, label, hint, needs) }
}

const KNOWN: [(&str, Part, &[Known]); 6] = [
    (
        "Screen",
        Part::Screen,
        &[
            one("screen.watch", "Watch the screen", "", ""),
            one("screen.sound", "Sound", "Hear it, and choose the output", "screen.watch"),
            one("screen.control", "Mouse and keyboard", "In practice nearly all the signed-in user can do, files and a terminal included", "screen.watch"),
            one("screen.sas", "Ctrl+Alt+Del", "On Windows", "screen.watch"),
            one("clipboard.read", "Read the clipboard", "Text and pictures", "screen.watch"),
            one("clipboard.paste", "Paste into it", "Text and pictures", "screen.watch"),
            Known {
                part: Part::Files,
                ..one("files.drop", "Drop files on the screen", "Where the pointer is: the desktop, an open folder, a program", "files.send@user")
            },
        ],
    ),
    (
        "Terminal and scripts",
        Part::Shell,
        &[
            one("terminal.keep", "Leave terminals running", "And come back to them", ""),
            one("scripts.wait", "Scripts for when it's off", "They wait, and run later", ""),
            one("scripts.schedule", "Schedules", "Have scripts run again and again", ""),
        ],
    ),
    (
        "Health",
        Part::Health,
        &[
            one("health.numbers", "Numbers", "Processor, memory, disks and network, live", ""),
            one("health.history", "History", "The same over time", "health.numbers"),
            one("health.processes", "Processes", "See what's running", ""),
            one("health.hardware", "Hardware", "The model, disks and graphics card", ""),
            one("health.programs", "Installed programs", "", ""),
            one("alerts.see", "See alerts", "What's watched, and what happened", ""),
        ],
    ),
    (
        "Power",
        Part::Any,
        &[
            one("power.lock", "Lock", "", ""),
            one("power.sign-out", "Sign out", "Closes what's open", ""),
            one("power.restart", "Restart", "", ""),
            one("power.sleep", "Sleep and hibernate", "It may not come back by itself", ""),
            one("power.shut-down", "Shut down", "It may not come back by itself", ""),
        ],
    ),
    (
        "The machine",
        Part::Any,
        &[
            one("config.see", "See its config", "", ""),
            one("config.change", "Change its config", "", "config.see"),
            one("config.loosen", "Loosen settings", "Turn on terminals, files and what else lets people do more, where the machine allows it", "config.change"),
            one("alerts.change", "Change alerts", "What's watched, and who is told", "alerts.see"),
            one("machine.update", "Update the agent", "", ""),
            one("machine.rename", "Rename", "", ""),
        ],
    ),
    (
        "The fleet",
        Part::Any,
        &[
            one("viewers.see", "See who is connected", "", ""),
            one("activity.see", "See activity", "What was done, and by whom", ""),
            one("access.see", "See who has access", "People, groups and what they may do", ""),
            one("access.share", "Share one machine", "With one person, at most what they have themselves", "access.see"),
            wide("access.people", "Put people in groups", "And take them out. Only in groups with nothing more than they have", "access.see"),
            wide("access.groups", "Change groups", "Make them, what they may do and what they cover", "access.see"),
            wide(
                "access.own",
                "Own permissions only",
                "Say which groups from above reach a machine or a fleet inside. Only groups with nothing more than they have",
                "access.see",
            ),
            wide("machines.add", "Add machines", "", ""),
            wide("machines.move", "Move machines", "Between fleets, with this on both sides", ""),
            one("machines.remove", "Remove machines", "", ""),
            wide("fleets.create", "Create fleets inside", "And rename them", ""),
            wide("fleets.remove", "Remove fleets", "Once empty", ""),
        ],
    ),
];

/// Done as one of the computer's accounts, which is part of its name:
/// `terminal.open@user`. What they need is as the same, but for processes.
const AS_ACCOUNT: [Known; 6] = [
    Known { part: Part::Shell, ..one("terminal.open", "Terminal", "", "") },
    Known { part: Part::Shell, ..one("scripts.run", "Run scripts", "The same as a terminal", "") },
    Known { part: Part::Files, ..one("files.see", "See the drop folder", "", "") },
    Known { part: Part::Files, ..one("files.get", "Get files", "Out of the drop folder", "files.see") },
    Known { part: Part::Files, ..one("files.send", "Send files", "Into the drop folder", "") },
    Known { part: Part::Health, ..one("health.end", "End processes", "Those of the account", "health.processes") },
];

const SIGNED_IN: &str = "user";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tick {
    pub id: String,
    pub label: &'static str,
    pub hint: &'static str,
    needs: String,
}

pub struct Section {
    pub name: String,
    pub hint: &'static str,
    pub ticks: Vec<Tick>,
}

/// An account by its name.
fn named(whose: &str) -> Option<&str> {
    whose.strip_prefix("account:")
}

fn account_ticks(whose: &str, fits: impl Fn(Part) -> bool) -> Vec<Tick> {
    let there = |known: &&Known| match whose {
        "system" => known.part != Part::Files,
        "password" => known.id != "health.end",
        _ => true,
    };
    let tick = |known: &Known| {
        let any = whose == "system" && known.id == "health.end";
        Tick {
            id: format!("{}@{whose}", known.id),
            label: if any { "End any process" } else { known.label },
            hint: if any { "The computer's own too" } else { known.hint },
            needs: if matches!(known.needs, "" | "health.processes") { known.needs.to_owned() } else { format!("{}@{whose}", known.needs) },
        }
    };
    AS_ACCOUNT.iter().filter(there).filter(|known| fits(known.part)).map(tick).collect()
}

fn plain(known: &Known) -> Tick {
    Tick { id: known.id.into(), label: known.label, hint: known.hint, needs: known.needs.into() }
}

/// What there is to tick. `names` are the
/// accounts there are ticks for by name.
pub fn sections<'a>(on: impl Into<Where<'a>>, names: &BTreeSet<String>) -> Vec<Section> {
    let on = on.into();
    let fits = |part: Part| on.has(part);
    let of_all = KNOWN.iter().filter(|(_, part, _)| fits(*part)).map(|(name, _, all)| Section {
        name: (*name).into(),
        hint: "",
        ticks: all.iter().filter(|known| (on.is_wide() || !known.wide) && fits(known.part)).map(plain).collect(),
    });
    let about = |name: &str, hint, whose: &str| Section { name: name.into(), hint, ticks: account_ticks(whose, fits) };
    let by_name = names.iter().map(|name| {
        about(
            &format!("As {}", clean(name)),
            "Signed in or not. On Linux, one with sudo and no password is as good as root",
            &format!("account:{name}"),
        )
    });
    let mut all: Vec<Section> = of_all.collect();
    all.push(about("As the signed-in user", "Whoever is at the computer, with all their files", SIGNED_IN));
    all.extend(by_name);
    all.extend([
        about(
            "As any account, with its password",
            "Those they know the password of, on a domain too. The computer checks it each time they come. Not for schedules",
            "password",
        ),
        about("As any account", "Every person's, without their password. On Linux, one with sudo and no password is as good as root", "any"),
        about(
            "As System",
            "Root on Linux, where the machine allows it. It can't be fully taken back: they could leave themselves another way in",
            "system",
        ),
    ]);
    all.retain(|section| !section.ticks.is_empty());
    all
}

/// Why a name can't be added, if so.
pub fn name_problem(name: &str) -> Option<&'static str> {
    if ["root", "system", "nt authority\\system"].contains(&name.to_lowercase().as_str()) {
        return Some("That's System, which has ticks of its own.");
    }
    // They go in a list with commas, sealed as text of so many bytes.
    let bad = name.is_empty() || name.len() > 200 || name.chars().any(|one| one == ',' || one.is_control());
    bad.then_some("No account is called that.")
}

const VIEW: &[&str] = &["screen.watch", "screen.sound", "clipboard.read"];
const FILES: &[&str] = &["files.see@user", "files.get@user", "files.send@user"];
const CONTROL: &[&str] = &[
    "screen.control",
    "screen.sas",
    "clipboard.paste",
    "files.drop",
    "power.lock",
    "power.sign-out",
    "power.restart",
    "power.sleep",
    "power.shut-down",
    "config.see",
];
const TERMINAL: &[&str] = &["terminal.open@user", "terminal.keep", "scripts.run@user", "scripts.wait"];
const HEALTH: &[&str] = &["health.numbers", "health.history", "health.processes", "health.hardware", "health.programs", "alerts.see"];
const REST: &[&str] = &["scripts.schedule", "health.end@user", "alerts.change", "machine.update", "machine.rename"];
/// What a later Hawk adds is in this too.
const EVERYTHING: &[&str] = &["*", "*@any", "*@system"];

pub struct Set {
    /// For `hawk share --may`.
    pub name: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
    /// What it's nothing without.
    part: Part,
    of: &'static [&'static [&'static str]],
}

pub const SETS: [Set; 6] = [
    Set { name: "watch", label: "Can watch", hint: "The screen and its sound, and copying from it", part: Part::Screen, of: &[VIEW] },
    Set {
        name: "control",
        label: "Can control",
        hint: "That, with mouse and keyboard, files and power",
        part: Part::Screen,
        of: &[VIEW, CONTROL, FILES],
    },
    Set {
        name: "terminal",
        label: "Terminal only",
        hint: "Terminals, scripts and files, without the screen",
        part: Part::Any,
        of: &[TERMINAL, FILES],
    },
    Set { name: "health", label: "Health only", hint: "How it's doing, and its alerts", part: Part::Any, of: &[HEALTH] },
    Set {
        name: "full",
        label: "Full control",
        hint: "All it takes to use it and look after it, as whoever is signed in",
        part: Part::Any,
        of: &[VIEW, CONTROL, FILES, TERMINAL, HEALTH, REST],
    },
    Set {
        name: "everything",
        label: "Everything",
        hint: "As any account and as System too, with its settings and who else gets in",
        part: Part::Any,
        of: &[EVERYTHING],
    },
];

impl Set {
    pub fn all(&self) -> Ticks {
        self.of.iter().copied().flatten().map(|id| (*id).to_owned()).collect()
    }
}

/// The sets there are for it, without what it doesn't have.
pub fn sets<'a>(on: impl Into<Where<'a>>) -> Vec<(&'static Set, Ticks)> {
    let on = on.into();
    let there: Ticks = sections(on, &BTreeSet::new()).into_iter().flat_map(|section| section.ticks).map(|tick| tick.id).collect();
    let fitting = |set: &'static Set| {
        let mut all = set.all();
        all.retain(|id| id.starts_with('*') || there.contains(id));
        (set, all)
    };
    SETS.iter().filter(|set| on.has(set.part)).map(fitting).filter(|(_, all)| !all.is_empty()).collect()
}

pub fn permissions(ticks: &Ticks) -> Permissions {
    let text = ticks.iter().map(String::as_str).collect::<Vec<_>>().join(",");
    Permissions::parse(&text).unwrap_or_default()
}

pub fn ticks(permissions: &Permissions) -> Ticks {
    permissions.iter().map(str::to_owned).collect()
}

/// What's chosen at first, for somebody who has `most` to give: nothing that
/// opens a terminal.
pub fn first<'a>(on: impl Into<Where<'a>>, most: &Permissions) -> Ticks {
    let fits = |(_, all): &(&Set, Ticks)| {
        let all = permissions(all);
        !all.has_as_any("terminal.open") && most.includes(&all)
    };
    sets(on).into_iter().find(fits).map(|(_, all)| all).unwrap_or_default()
}

/// Every one there is, each by itself.
fn each(ticks: &Ticks) -> Ticks {
    let ids = |whose: &str| account_ticks(whose, |_| true).into_iter().map(|tick| tick.id);
    let mut all = Ticks::new();
    for id in ticks {
        match id.split_once('@') {
            None if id == "*" => all.extend(KNOWN.iter().flat_map(|(.., all)| *all).map(|known| known.id.to_owned())),
            Some(("*", "*")) => all.extend(ids("any").chain(ids("system"))),
            Some(("*", whose)) => all.extend(ids(whose)),
            _ => {
                all.insert(id.clone());
            }
        }
    }
    all
}

/// The one of that name, whatever the machine.
fn find(id: &str) -> Option<Tick> {
    match id.split_once('@') {
        None => KNOWN.iter().flat_map(|(.., all)| *all).find(|known| known.id == id).map(plain),
        Some((_, whose)) if !matches!(whose, "user" | "password" | "any" | "system") && named(whose).is_none_or(str::is_empty) => None,
        Some((_, whose)) => account_ticks(whose, |_| true).into_iter().find(|tick| tick.id == id),
    }
}

fn needs(id: &str) -> Option<String> {
    find(id).map(|tick| tick.needs).filter(|needs| !needs.is_empty())
}

pub fn has(ticks: &Ticks, id: &str) -> bool {
    permissions(ticks).has(id)
}

/// Whether it's had only because "any account" is: it goes with that tick.
pub fn implied(ticks: &Ticks, id: &str) -> bool {
    id.contains('@') && has(ticks, id) && !each(ticks).contains(id)
}

/// With a tick changed, and what goes with it: "Mouse and keyboard" ticks
/// "Watch the screen", and goes when that does.
pub fn ticked(ticks: &Ticks, id: &str, on: bool) -> Ticks {
    let mut all = each(ticks);
    if on == all.contains(id) {
        return ticks.clone();
    }
    if on {
        let mut next = Some(id.to_owned());
        while let Some(id) = next {
            next = needs(&id);
            if !has(&all, &id) {
                all.insert(id);
            }
        }
        return all;
    }
    let unmet = |all: &Ticks, id: &str| needs(id).is_some_and(|needs| !has(all, &needs));
    // Those that did without before still do.
    let kept: Vec<String> = all.iter().filter(|one| !unmet(&all, one)).cloned().collect();
    all.remove(id);
    loop {
        let gone: Vec<&String> = kept.iter().filter(|one| all.contains(*one) && unmet(&all, one)).collect();
        if gone.is_empty() {
            return all;
        }
        for one in gone {
            all.remove(one);
        }
    }
}

/// The names there's something of among these.
pub fn accounts(ticks: &Ticks) -> BTreeSet<String> {
    ticks.iter().filter_map(|id| named(id.split_once('@')?.1)).map(str::to_owned).collect()
}

const PARTS: [(&str, &[&str]); 7] = [
    ("Screen", &["screen", "clipboard"]),
    ("Files", &["files"]),
    ("Terminal and scripts", &["terminal", "scripts"]),
    ("Health", &["health", "alerts.see"]),
    ("Power", &["power"]),
    ("The machine", &["config", "machine.", "alerts.change"]),
    ("The fleet", &["viewers", "activity", "access", "machines", "fleets"]),
];

/// In a word or two: the set it is, or the parts there's something of.
pub fn summary<'a>(ticks: &Ticks, on: impl Into<Where<'a>>) -> String {
    let whole = SETS.iter().find(|set| set.all() == *ticks);
    let set = whole.or_else(|| sets(on).into_iter().find(|(_, all)| all == ticks).map(|(set, _)| set));
    if let Some(set) = set {
        return set.label.into();
    }
    if ticks.contains("*@*") {
        return "Owner".into();
    }
    let all = each(ticks);
    let some = |names: &[&str]| all.iter().any(|id| names.iter().any(|name| id.starts_with(name)));
    let parts: Vec<_> = PARTS.iter().filter(|(_, names)| some(names)).map(|(part, _)| *part).collect();
    if parts.is_empty() {
        return "None".into();
    }
    let has_as = |whose: &str| all.iter().any(|id| id.split_once('@').is_some_and(|(_, one)| one == whose));
    // As the signed-in user goes without saying.
    let mut others: Vec<String> = accounts(&all).iter().map(|name| clean(name)).collect();
    let kinds = [("password", "any account with its password"), ("any", "any account"), ("system", "System")];
    others.extend(kinds.iter().filter(|(whose, _)| has_as(whose)).map(|(_, name)| (*name).to_owned()));
    let parts = if parts.len() == PARTS.len() { "A bit of everything".into() } else { parts.join(", ") };
    if others.is_empty() {
        return parts;
    }
    format!("{parts} ({}as {})", if has_as(SIGNED_IN) { "also " } else { "" }, others.join(", "))
}

/// What's typed after `--may`: a set's name, or those to tick with commas
/// between them. What they need comes along.
pub fn parse<'a>(text: &str, on: impl Into<Where<'a>>) -> Result<Ticks, String> {
    let on = on.into();
    if let Some(set) = SETS.iter().find(|set| set.name == text.trim()) {
        let there = sets(on).into_iter().find(|(one, _)| one.name == set.name);
        let name = if let Where::Machine(machine) = on { clean(&machine.name) } else { "a group".into() };
        return there.map(|(_, all)| all).ok_or_else(|| format!("{name} has nothing of \"{}\"", set.label));
    }
    let mut all = Ticks::new();
    for id in text.split(',').map(str::trim).filter(|id| !id.is_empty()) {
        let bad_name = id.split_once('@').and_then(|(_, whose)| named(whose)).and_then(name_problem);
        if find(id).is_none() || bad_name.is_some() {
            let names = SETS.map(|set| set.name).join(", ");
            let plain: Vec<_> = KNOWN.iter().flat_map(|(.., all)| *all).filter(|known| on.is_wide() || !known.wide).map(|known| known.id).collect();
            let accounts: Vec<_> = AS_ACCOUNT.iter().map(|known| known.id).collect();
            return Err(format!(
                "there's nothing called {id} to allow. It's one of {names}; or some of these, with commas between them: {}; \
                 or of these, with @user, @account:NAME, @password, @any or @system after them: {}",
                plain.join(", "),
                accounts.join(", ")
            ));
        }
        all = ticked(&all, id, true);
    }
    if all.is_empty() { Err("say what they may do after --may".into()) } else { Ok(all) }
}

#[cfg(test)]
mod tests {
    use hawk_client::may;

    use super::*;
    use crate::machines::tests::machine;

    fn of(ids: &[&str]) -> Ticks {
        ids.iter().map(|id| (*id).to_owned()).collect()
    }

    fn set(name: &str) -> Ticks {
        SETS.iter().find(|set| set.name == name).unwrap().all()
    }

    fn without_screen() -> Machine {
        let mut server = machine("server", true);
        server.features = Some(["shell", "files", "metrics", "config"].map(str::to_owned).to_vec());
        server
    }

    #[test]
    fn theyre_the_ones_machines_go_by() {
        let plain = KNOWN.iter().flat_map(|(.., all)| *all).map(|known| (known.id, false));
        let all: BTreeSet<_> = plain.chain(AS_ACCOUNT.iter().map(|known| (known.id, true))).collect();
        assert_eq!(all, BTreeSet::from(may::ALL));
        for set in &SETS {
            assert!(set.all().iter().all(|id| id.starts_with('*') || find(id).is_some()), "{}", set.name);
            assert_eq!(permissions(&set.all()).iter().count(), set.all().len(), "{}", set.name);
        }
        for id in each(&set("everything")) {
            assert!(has(&set("everything"), &id) && needs(&id).is_none_or(|needs| find(&needs).is_some()), "{id}");
        }
    }

    #[test]
    fn a_tick_brings_what_it_needs_and_takes_along_what_needs_it() {
        assert_eq!(ticked(&of(&[]), "screen.control", true), of(&["screen.control", "screen.watch"]));
        assert_eq!(ticked(&of(&[]), "files.drop", true), of(&["files.drop", "files.send@user"]));
        assert_eq!(ticked(&of(&["screen.watch", "screen.control", "power.lock"]), "screen.watch", false), of(&["power.lock"]));
        let less = ticked(&set("everything"), "machine.rename", false);
        assert!(!less.contains("*") && !has(&less, "machine.rename") && has(&less, "terminal.open@system"));
        assert_eq!(ticked(&set("everything"), "machine.rename", true), set("everything"));
    }

    #[test]
    fn accounts_are_ticked_each_by_itself() {
        let some = ticked(&of(&["terminal.open@user"]), "files.get@account:web", true);
        assert_eq!(some, of(&["terminal.open@user", "files.get@account:web", "files.see@account:web"]));
        assert_eq!(accounts(&some), BTreeSet::from(["web".into()]));
        let pc = machine("PC", true);
        let names: Vec<_> = sections(&pc, &accounts(&some)).into_iter().map(|section| section.name).collect();
        let as_whom = ["As the signed-in user", "As web", "As any account, with its password", "As any account", "As System"];
        assert_eq!(names[6..], as_whom);
        let any = of(&["files.see@any"]);
        assert!(implied(&any, "files.see@account:web") && !implied(&any, "files.see@any") && !implied(&any, "files.see@system"));
        let both = ticked(&any, "files.get@account:web", true);
        assert_eq!(both, of(&["files.see@any", "files.get@account:web"]));
        assert_eq!(ticked(&both, "files.see@any", false), of(&[]));
        assert_eq!(ticked(&of(&[]), "health.end@account:web", true), of(&["health.end@account:web", "health.processes"]));
        let system: Vec<_> = account_ticks("system", |_| true).into_iter().map(|tick| tick.id).collect();
        assert_eq!(system, ["terminal.open@system", "scripts.run@system", "health.end@system"]);
        assert!(["kim", "CORP\\helper desk"].iter().all(|name| name_problem(name).is_none()));
        assert!(["", "root", "System", "NT AUTHORITY\\SYSTEM", "a,b", "a\nb"].iter().all(|name| name_problem(name).is_some()));
    }

    #[test]
    fn in_a_word_or_two() {
        let (pc, server) = (machine("PC", true), without_screen());
        for set in &SETS {
            assert_eq!(summary(&set.all(), &pc), set.label);
        }
        for (set, all) in sets(&server) {
            assert_eq!(summary(&all, &server), set.label);
        }
        let said = |ids: &[&str]| summary(&of(ids), &pc);
        assert_eq!(said(&["screen.watch", "power.lock"]), "Screen, Power");
        assert_eq!(said(&["*", "*@*"]), "Owner");
        assert_eq!(said(&[]), "None");
        assert_eq!(said(&["terminal.open@account:web", "files.see@account:web"]), "Files, Terminal and scripts (as web)");
        assert_eq!(
            said(&["terminal.open@user", "scripts.run@any", "terminal.open@system"]),
            "Terminal and scripts (also as any account, System)"
        );
    }

    #[test]
    fn what_fits_the_machine_and_who_gives_it() {
        let (pc, server) = (machine("PC", true), without_screen());
        let names: Vec<_> = sets(&server).iter().map(|(set, _)| set.name).collect();
        assert_eq!(names, ["terminal", "health", "full", "everything"]);
        let all = Permissions::everything();
        assert_eq!((first(&pc, &all), first(&server, &all)), (set("watch"), set("health")));
        assert_eq!(first(&pc, &permissions(&set("health"))), set("health"));
        assert_eq!(first(&pc, &permissions(&of(&["power.lock"]))), of(&[]));
        assert_eq!(parse("watch", &pc), Ok(set("watch")));
        assert!(parse("watch", &server).unwrap_err().contains("nothing of"));
        assert_eq!(parse("screen.control, terminal.open@account:web", &pc), Ok(of(&["screen.control", "screen.watch", "terminal.open@account:web"])));
        for bad in ["", "screen", "terminal.open", "terminal.open@", "files.see@system", "terminal.open@account:root"] {
            assert!(parse(bad, &pc).is_err(), "{bad}");
        }
    }
}
