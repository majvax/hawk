//! Fleets, and the machines in them: making and renaming them, moving
//! machines, and what they say of their machines' settings. The commands, and
//! what the screen needs to know too.

use std::io::IsTerminal;
use std::process::ExitCode;

use clap::Subcommand;
use hawk_client::fleet::{Fleet, Place, SecondPerson, Settings};
use hawk_client::fleets::{List, new_id};
use hawk_client::may;
use hawk_client::protocol::Machine;
use hawk_client::recommended::{Profile, Said, stricter};
use serde_json::{Value, json};

use crate::groups::{self, All, Ask, can, columns, counted, holds, look, may_make, name_of, sure, top_name, tree};
use crate::link::Link;
use crate::machines::{clean, find};
use crate::settings::{self, SETTINGS};
use crate::{add, hand_over, own, printed, times};

/// What it takes for a fleet to be of any use to someone here.
const USES: [&str; 6] =
    [may::ACCESS_SEE, may::MACHINES_ADD, may::MACHINES_MOVE, may::FLEETS_CREATE, may::FLEETS_REMOVE, may::CONFIG_CHANGE];

/// Those to show someone, each followed by those inside it: its id, its name,
/// how deep it is, and how many machines are in it and in those.
pub fn shown(fleet: &Fleet, me: &str) -> Vec<(String, String, usize, usize)> {
    let of_use = |id: &str| USES.iter().any(|one| holds(fleet, me, &Place::Fleet(id.to_owned()), one));
    let mut all: Vec<_> = tree(fleet).into_iter().filter(|(id, ..)| of_use(id)).collect();
    let top = all.iter().map(|(_, _, depth, _)| *depth).min().unwrap_or(0);
    all.iter_mut().for_each(|(_, _, depth, _)| *depth -= top);
    all
}

/// "Example Ltd / Paris".
pub fn path(fleet: &Fleet, id: &str) -> String {
    let mut names: Vec<_> = fleet.upwards(id).map(|(_, inner)| clean(&inner.name)).collect();
    names.reverse();
    names.join(" / ")
}

pub fn name(fleet: &Fleet, id: &str) -> String {
    fleet.fleets.get(id).map(|inner| clean(&inner.name)).unwrap_or_default()
}

pub fn settings_of(fleet: &Fleet, id: &str) -> Settings {
    fleet.fleets.get(id).map(|inner| inner.settings.clone()).unwrap_or_default()
}

/// Its own machines, by name: not those of the fleets inside.
pub fn machines_in<'a>(fleet: &'a Fleet, id: &str, machines: &[Machine]) -> Vec<(&'a str, String)> {
    let here = fleet.machines.iter().filter(|(_, machine)| machine.fleet == id);
    let mut all: Vec<_> = here.map(|(id, _)| (id.as_str(), groups::machine_name(machines, id))).collect();
    all.sort_by_key(|(_, name)| name.to_lowercase());
    all
}

/// Where someone may move a machine to.
pub fn targets(fleet: &Fleet, me: &str, machine: &str) -> Vec<String> {
    let into = tree(fleet).into_iter().map(|(id, ..)| id);
    into.filter(|into| can(may_make(fleet, me, "move-machine", &[("id", machine.to_owned()), ("into", into.clone())]))).collect()
}

pub fn may_rename(fleet: &Fleet, me: &str, id: &str) -> bool {
    can(may_make(fleet, me, "rename-fleet", &[("id", id.to_owned()), ("name", "x".into())]))
}

/// Who gets to it by being in a group, and who doesn't any more, once it's
/// moved.
pub fn moved_text(fleet: &Fleet, machine: &str, into: &str) -> String {
    let (here, there) = (Place::Machine(machine.to_owned()), Place::Fleet(into.to_owned()));
    let Some(known) = fleet.machines.get(machine) else { return String::new() };
    let (mut lost, mut new) = (Vec::new(), Vec::new());
    for (id, group) in &fleet.groups {
        let let_in = known.own.as_ref().is_none_or(|kept| kept.contains(id));
        let (before, after) =
            (fleet.reaches(id, &group.covers, &here), group.covers.contains(&here) || let_in && fleet.reaches(id, &group.covers, &there));
        let name = name_of(group);
        match (before, after) {
            _ if name.is_empty() => {}
            (true, false) => lost.push(name),
            (false, true) => new.push(name),
            _ => {}
        }
    }
    let (reach, one) = (|all: &[String]| if all.len() == 1 { "reaches" } else { "reach" }, |all: &[String]| groups::listed(all));
    let said = match (&new[..], &lost[..]) {
        ([], []) => "The same people reach it there.".into(),
        (new, []) => format!("{} {} it there.", one(new), reach(new)),
        ([], lost) => format!("{} no longer {} it.", one(lost), reach(lost)),
        (new, lost) => format!("{} {} it there, and {} no longer.", one(new), reach(new), one(lost)),
    };
    format!("{said} It counts at once, and its settings come from {} then.", name(fleet, into))
}

pub fn change(fleet: &Fleet, kind: &'static str, fields: Vec<(&'static str, String)>, done: String) -> Ask {
    Ask::Change { fleet: fleet.id.clone(), kind, fields, done }
}

pub fn make(fleet: &Fleet, parent: &str, wanted: &str) -> Ask {
    let done = format!("{} is made, in {}.", clean(wanted), name(fleet, parent));
    change(fleet, "add-fleet", vec![("id", new_id()), ("name", wanted.into()), ("parent", parent.into())], done)
}

pub fn rename(fleet: &Fleet, id: &str, wanted: &str) -> Ask {
    let done = format!("{} is called {} now.", name(fleet, id), clean(wanted));
    change(fleet, "rename-fleet", vec![("id", id.into()), ("name", wanted.into())], done)
}

pub fn remove(fleet: &Fleet, id: &str) -> Ask {
    change(fleet, "remove-fleet", vec![("id", id.into())], format!("{} is removed.", name(fleet, id)))
}

pub fn move_machine(fleet: &Fleet, id: &str, called: &str, into: &str) -> Ask {
    change(fleet, "move-machine", vec![("id", id.into()), ("into", into.into())], format!("{called} is in {} now.", name(fleet, into)))
}

pub fn remove_machine(fleet: &Fleet, id: &str, called: &str) -> Ask {
    change(fleet, "remove-machine", vec![("id", id.into())], format!("{called} is removed."))
}

pub fn save(fleet: &Fleet, id: &str, wanted: &Settings) -> Ask {
    change(fleet, "settings", vec![("id", id.into()), ("settings", wanted.to_string())], format!("The settings of {} are saved.", name(fleet, id)))
}

pub fn set_rule(fleet: &Fleet, rule: Option<SecondPerson>) -> Ask {
    change(fleet, "second-person", settings::rule_fields(rule), "The rule for large changes is saved.".into())
}

pub const REMOVING: &str = "It's disconnected and everyone's access to it ends. It needs a new code to come back.";

/// `hawk fleet …`.
#[derive(Subcommand)]
pub enum Task {
    /// Show what's in a fleet, and what it says of its machines' settings
    Show {
        fleet: String,
        /// For programs to read
        #[arg(long)]
        json: bool,
    },
    /// Make a fleet inside another
    New {
        /// What it's called, such as Paris
        name: String,
        /// Inside which. Your own top fleet if left out
        #[arg(long = "in", value_name = "FLEET")]
        inside: Option<String>,
    },
    /// Rename a fleet
    Rename { fleet: String, name: String },
    /// Remove a fleet that has nothing in it any more
    Remove {
        fleet: String,
        /// Without asking
        #[arg(long)]
        yes: bool,
    },
    /// Set something for all its machines, those added later included
    ///
    /// `hawk fleet set Paris terminals=on`, for example. With nothing after the
    /// =, each machine goes by its own again. Without any, it lists all there are.
    Set {
        fleet: String,
        #[arg(value_name = "SETTING=VALUE")]
        values: Vec<String>,
        /// Fills several in, for what they're for: recommended, personal, server or family
        #[arg(long = "for", value_name = "WHAT", value_parser = add::profiles())]
        profile: Option<&'static Profile>,
        /// Without asking
        #[arg(long)]
        yes: bool,
    },
    /// Let only its own groups reach a fleet or a machine, and not those from above
    ///
    /// Groups that cover what it's in don't reach it then, nor do those made
    /// later. Its owner always does, and its settings still come from above.
    OwnOnly(own::Wanted),
    /// Offer a top fleet to its next owner, or take that back
    HandOver(hand_over::Give),
    /// Take over a fleet that's offered to you
    TakeOver {
        fleet: String,
        /// Without asking
        #[arg(long)]
        yes: bool,
    },
    /// Turn down a fleet that's offered to you
    Decline { fleet: String },
    /// Say when a large change takes a second person
    SecondPerson {
        /// A top fleet
        fleet: String,
        /// From how many machines on
        #[arg(long, value_name = "MACHINES", required_unless_present = "off", conflicts_with = "off")]
        from: Option<u64>,
        /// How long the owner waits to go ahead alone, like 1d, 3d or 1w
        #[arg(long, value_name = "TIME", default_value = "1d")]
        alone_after: String,
        /// One person is enough again
        #[arg(long)]
        off: bool,
    },
}

/// A fleet by its name, or its whole one where several have that.
pub fn called<'a>(all: &'a All, wanted: &str) -> Result<(&'a Fleet, String), String> {
    let found = groups::named(all, wanted, &[]);
    match &found[..] {
        [(fleet, Place::Fleet(id), _)] => Ok((fleet, id.clone())),
        [] => Err(format!("there's no fleet called {wanted}: `hawk fleets` lists them")),
        _ => {
            let list: String = found.iter().map(|(.., whole)| format!("\n  {whole}")).collect();
            Err(format!("several fleets are called {wanted}. Say which by its whole name:{list}"))
        }
    }
}

/// `hawk fleets`.
pub async fn list(link: &mut Link, as_json: bool) -> Result<ExitCode, String> {
    let all = look(link).await?;
    if as_json {
        let me = &all.me;
        let of = |list: &List| shown(&list.fleet, me).into_iter().map(|(id, ..)| to_json(&list.fleet, &id, me)).collect::<Vec<_>>();
        return printed(&all.lists.iter().flat_map(of).collect());
    }
    let mut rows = vec![["FLEET", "MACHINES", "SETTINGS", "OWNER"].map(str::to_owned).to_vec()];
    for fleet in all.lists.iter().map(|list| &list.fleet) {
        rows.extend(shown(fleet, &all.me).into_iter().map(|(id, name, depth, count)| {
            let set = settings_of(fleet, &id).iter().count();
            let set = if set == 0 { "-".into() } else { format!("{set} set") };
            vec![format!("{}{name}", "  ".repeat(depth)), count.to_string(), set, clean(&fleet.owner_address)]
        }));
    }
    let notices = hand_over::notices(&all);
    if rows.len() > 1 {
        crate::print(&columns(&rows));
    } else if notices.is_empty() {
        eprintln!("No fleets yet: `hawk add` makes one with your first machine.");
    }
    notices.iter().for_each(|one| eprintln!("{one}"));
    Ok(ExitCode::SUCCESS)
}

/// Its own settings, and how many machines are in it and in those inside.
fn to_json(fleet: &Fleet, id: &str, me: &str) -> Value {
    let inside = tree(fleet).into_iter().find(|(one, ..)| one == id).map_or(0, |(.., count)| count);
    let values = |settings: &Settings| settings.iter().map(|(key, one)| (key.to_owned(), json!(one.value))).collect::<Value>();
    json!({
        "id": id, "name": name(fleet, id), "path": path(fleet, id), "inside": fleet.fleets.get(id).and_then(|one| one.parent.as_ref()),
        "owner": clean(&fleet.owner_address), "mine": fleet.owner == me, "machines": inside, "settings": values(&settings_of(fleet, id)),
    })
}

/// With the machines right in it, and what holds for them.
fn show_json(fleet: &Fleet, id: &str, me: &str, machines: &[Machine]) -> Value {
    let mut all = to_json(fleet, id, me);
    all["machinesHere"] = machines_in(fleet, id, machines).into_iter().map(|(id, name)| json!({ "id": id, "name": name })).collect();
    let here = settings_of(fleet, id);
    let from = |key: &str| if here.get(key).is_some() { None } else { settings::inherited(fleet, id, key).map(|(_, from)| from) };
    all["settingsInForce"] = fleet.settings(id).iter().map(|(key, one)| (key.to_owned(), json!({ "value": one.value, "from": from(key) }))).collect();
    all
}

fn show(fleet: &Fleet, id: &str, me: &str, machines: &[Machine]) -> String {
    let inside = tree(fleet).into_iter().find(|(one, ..)| one == id).map_or(0, |(.., count)| count);
    let mut text = format!("{}: {}\n", path(fleet, id), counted(inside, "machine", "machines"));
    if id == fleet.id {
        text += &format!("\nOwner\n  {}\n", if fleet.owner == me { "you".into() } else { clean(&fleet.owner_address) });
    }
    let indent = |line: &str| format!("  {line}\n");
    let own = machines_in(fleet, id, machines);
    if !own.is_empty() {
        text += "\nMachines\n";
        text.extend(own.iter().map(|(_, name)| indent(name)));
    }
    // What holds for its machines, and where that's from.
    let (here, whole) = (settings_of(fleet, id), fleet.settings(id));
    let rows: Vec<_> = whole
        .iter()
        .map(|(key, one)| {
            let from = if here.get(key).is_some() { None } else { settings::inherited(fleet, id, key) };
            vec![format!("  {}", settings::words(key, &one.value)), from.map(|(_, from)| format!("from {from}")).unwrap_or_default()]
        })
        .collect();
    text += "\nSettings\n";
    text += &if rows.is_empty() { indent("None: each machine has its own") } else { columns(&rows) };
    if let Some(own) = own::text(fleet, &Place::Fleet(id.to_owned())) {
        text += &format!("\nGroups that reach it\n  {own}\n");
    }
    let only: Vec<_> = own.iter().filter_map(|(id, name)| Some(format!("  {name}: {}\n", own::text(fleet, &Place::Machine((*id).to_owned()))?))).collect();
    if !only.is_empty() {
        text += &format!("\nMachines with permissions of their own\n{}", only.concat());
    }
    if id == fleet.id && holds(fleet, me, &Place::Fleet(id.to_owned()), may::ACCESS_SEE) {
        text += &format!("\nLarge changes\n  {}\n", settings::rule_text(fleet.second));
    }
    text
}

/// What can be set, for who asks or has it wrong.
fn choices() -> String {
    let mut text = String::new();
    for (title, all) in SETTINGS {
        text += &format!("{title}\n");
        for one in *all {
            let values: Vec<_> = one.values.iter().map(|(_, name)| name.to_lowercase()).collect();
            text += &format!("  {} ({})  {}\n", one.label, one.key, values.join(", "));
        }
    }
    text
}

/// "terminals=on", by its label or its key.
fn read(text: &str) -> Result<(&'static str, Option<&'static str>), String> {
    let tidy = |text: &str| text.trim().to_lowercase().replace('-', " ");
    let (key, value) = text.split_once('=').ok_or_else(|| format!("{text} has no =: it's like terminals=on"))?;
    let known = settings::all().find(|one| one.key == key.trim() || tidy(one.label) == tidy(key));
    let known = known.ok_or_else(|| format!("there's no setting called {key}. These are:\n{}", choices()))?;
    if value.trim().is_empty() {
        return Ok((known.key, None));
    }
    let found = known.values.iter().find(|(one, name)| *one == value.trim() || tidy(name) == tidy(value));
    let names = || known.values.iter().map(|(_, name)| name.to_lowercase()).collect::<Vec<_>>().join(", ");
    found.map(|(value, _)| (known.key, Some(*value))).ok_or_else(|| format!("{} can't be {value}: it's one of {}", known.label, names()))
}

/// Said before it's signed; `yes` to whatever it asks.
pub async fn agreed(text: &[String], question: &str, yes: bool) -> Result<(), String> {
    eprintln!("{}", text.join("\n"));
    if !yes && !std::io::stdin().is_terminal() {
        return Err("nothing was changed: it takes --yes where nobody can be asked".into());
    }
    sure(question, yes).await
}

pub async fn one(link: &mut Link, task: Task) -> Result<ExitCode, String> {
    let all = look(link).await?;
    let ask = match task {
        Task::Show { fleet, json } => {
            let (fleet, id) = called(&all, &fleet)?;
            if json {
                return printed(&show_json(fleet, &id, &all.me, &link.machines));
            }
            crate::print(&show(fleet, &id, &all.me, &link.machines));
            return Ok(ExitCode::SUCCESS);
        }
        Task::New { name, inside } => {
            let (fleet, parent) = match inside {
                Some(inside) => called(&all, &inside)?,
                None => {
                    let own = all.lists.iter().map(|list| &list.fleet).find(|fleet| fleet.owner == all.me);
                    own.map(|fleet| (fleet, fleet.id.clone())).ok_or("you have no fleet of your own yet: say inside which with --in")?
                }
            };
            make(fleet, &parent, named(&name)?)
        }
        Task::Rename { fleet, name } => {
            let (fleet, id) = called(&all, &fleet)?;
            rename(fleet, &id, named(&name)?)
        }
        Task::Remove { fleet, yes } => {
            let (fleet, id) = called(&all, &fleet)?;
            if id == fleet.id {
                return Err("it's the top fleet, which stays".into());
            }
            if fleet.machines.values().any(|one| one.fleet == id) || fleet.fleets.values().any(|one| one.parent.as_ref() == Some(&id)) {
                return Err(format!("{} isn't empty: move what's in it first", name(fleet, &id)));
            }
            sure(&format!("Remove {}?", path(fleet, &id)), yes).await?;
            remove(fleet, &id)
        }
        Task::Set { values, profile: None, .. } if values.is_empty() => {
            crate::print(&choices());
            return Ok(ExitCode::SUCCESS);
        }
        Task::Set { fleet, values, profile, yes } => {
            let (fleet, id) = called(&all, &fleet)?;
            let before = settings_of(fleet, &id);
            let mut after = before.clone();
            if let Some(profile) = profile {
                after = settings::with_profile(&after, profile, &recommended(&link.api).await);
            }
            for value in &values {
                let (key, value) = read(value)?;
                after = settings::with(&after, key, value);
            }
            let said = settings::said_of(fleet, &id, &before, &after);
            if said.is_empty() {
                return Err("that's what it says already".into());
            }
            if may_make(fleet, &all.me, "settings", &[("id", id.clone()), ("settings", after.to_string())]).is_err_and(|why| !can(Err(why))) {
                return Err("you can't: letting people do more takes \"Loosen settings\" there, and the rest \"Change its config\"".into());
            }
            agreed(&settings::in_words(&said), &format!("Save this for {}?", name(fleet, &id)), yes).await?;
            save(fleet, &id, &after)
        }
        Task::SecondPerson { fleet, from, alone_after, off } => {
            let (fleet, id) = called(&all, &fleet)?;
            if id != fleet.id {
                return Err(format!("it's for a whole top fleet: that's {}", top_name(fleet)));
            }
            let hours = times::duration(&alone_after)? / 3600;
            if !(1..=720).contains(&hours) {
                return Err("the owner can wait from an hour to 30 days".into());
            }
            let rule = from.filter(|_| !off).map(|machines| SecondPerson { machines: machines.max(1), hours });
            eprintln!("{}", settings::rule_text(rule));
            set_rule(fleet, rule)
        }
        Task::OwnOnly(wanted) => return own::run(link, &all, &wanted).await,
        Task::HandOver(wanted) => return hand_over::gives(link, &all, wanted).await,
        Task::TakeOver { fleet, yes } => return hand_over::takes(link, &all, &fleet, yes).await,
        Task::Decline { fleet } => return hand_over::declines(link, &all, &fleet).await,
    };
    say(link, ask).await
}

pub async fn say(link: &mut Link, ask: Ask) -> Result<ExitCode, String> {
    let (_, said) = groups::done(link, ask).await?;
    eprintln!("{said}");
    Ok(ExitCode::SUCCESS)
}

fn named(name: &str) -> Result<&str, String> {
    let name = name.trim();
    groups::name_problem(name).map_or(Ok(name), |why| Err(why.trim_end_matches('.').to_lowercase()))
}

/// What the relay recommends, if that's stricter than Hawk.
pub async fn recommended(api: &hawk_client::api::Api) -> Said {
    #[derive(serde::Deserialize)]
    struct Recommended {
        settings: Said,
    }
    // Without it, Hawk's own recommendations still fill them in.
    api.get("/api/recommended").await.map(|Recommended { settings }| stricter(&settings)).unwrap_or_default()
}

/// One machine, by its name.
#[derive(clap::Args)]
pub struct Move {
    machine: String,
    /// The fleet it goes in
    into: String,
}

#[derive(clap::Args)]
pub struct Rename {
    machine: String,
    /// As it's listed here. On its network it stays the same
    name: String,
}

#[derive(clap::Args)]
pub struct Remove {
    machine: String,
    /// Without asking
    #[arg(long)]
    yes: bool,
}

/// A machine, and the list it's in.
async fn on_list(link: &mut Link, wanted: &str) -> Result<(All, Machine), String> {
    let all = look(link).await?;
    Ok((all, find(&link.machines, wanted)?.clone()))
}

fn list_of<'a>(all: &'a All, machine: &Machine) -> Result<&'a Fleet, String> {
    let list = all.lists.iter().map(|list| &list.fleet).find(|fleet| fleet.machines.contains_key(&machine.id));
    list.ok_or_else(|| format!("{} isn't in a fleet yet: `hawk` alone can add it", clean(&machine.name)))
}

/// `hawk move`.
pub async fn goes(link: &mut Link, wanted: Move) -> Result<ExitCode, String> {
    let (all, machine) = on_list(link, &wanted.machine).await?;
    let fleet = list_of(&all, &machine)?;
    let (top, into) = called(&all, &wanted.into)?;
    let name_of_it = clean(&machine.name);
    if top.id != fleet.id {
        return Err(format!("{name_of_it} can only go to a fleet inside {}", top_name(fleet)));
    }
    if fleet.machines.get(&machine.id).is_some_and(|one| one.fleet == into) {
        return Err(format!("{name_of_it} is in {} already", name(fleet, &into)));
    }
    eprintln!("{}", moved_text(fleet, &machine.id, &into));
    say(link, move_machine(fleet, &machine.id, &name_of_it, &into)).await
}

/// `hawk rename`.
pub async fn renames(link: &mut Link, wanted: Rename) -> Result<ExitCode, String> {
    link.ready().await?;
    let machine = find(&link.machines, &wanted.machine)?.id.clone();
    say(link, Ask::Rename { machine, name: named(&wanted.name)?.to_owned() }).await
}

/// `hawk remove`.
pub async fn removes(link: &mut Link, wanted: Remove) -> Result<ExitCode, String> {
    let (all, machine) = on_list(link, &wanted.machine).await?;
    let called = clean(&machine.name);
    agreed(&[REMOVING.to_owned()], &format!("Remove {called}?"), wanted.yes).await?;
    if machine.fleet.is_none() {
        let done = add::do_it(&link.api, &link.identity, &link.email, &machine, None, &add::Doing::Remove, &link.seen).await;
        eprintln!("{}", done.map_err(|no| no.why)?);
        return Ok(ExitCode::SUCCESS);
    }
    say(link, remove_machine(list_of(&all, &machine)?, &machine.id, &called)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::groups::tests::company;

    #[test]
    fn what_is_in_a_fleet() {
        let (all, machines, kim) = company();
        let fleet = &all.lists[0].fleet;
        let text = show(fleet, "top", &all.me, &machines);
        assert!(text.starts_with("Company: 2 machines\n\nOwner\n  you\n\nMachines\n  PC\n") && text.contains("None: each"), "{text}");
        assert!(text.contains("access to any machine") && !show(fleet, "paris", &all.me, &machines).contains("Large changes"), "{text}");
        assert_eq!(shown(fleet, &all.me).len(), 2);
        assert!(shown(fleet, &kim).is_empty());
        assert_eq!(called(&all, "company / paris").unwrap().1, "paris");
        assert!(called(&all, "PC").is_err());
    }

    #[test]
    fn moving_a_machine() {
        let (all, ..) = company();
        let fleet = &all.lists[0].fleet;
        assert_eq!(targets(fleet, &all.me, "id-PC"), ["paris"]);
        assert!(moved_text(fleet, "id-PC", "paris").starts_with("Technicians reaches it there. It counts at once"));
        // It only lets Technicians in from above, who don't cover the top one.
        assert!(moved_text(fleet, "id-laptop", "top").starts_with("Technicians no longer reaches it."), "{}", moved_text(fleet, "id-laptop", "top"));
    }

    #[test]
    fn settings_as_typed() {
        assert_eq!(read("terminals=on"), Ok(("shell.enabled", Some("true"))));
        assert_eq!(read("shell.keep_minutes=a day"), Ok(("shell.keep_minutes", Some("1440"))));
        assert_eq!(read("left-running="), Ok(("shell.keep_minutes", None)));
        assert!(read("files").unwrap_err().contains("no ="));
        assert!(read("files=maybe").unwrap_err().contains("on, off"));
        assert!(read("doors=open").unwrap_err().contains("Who decides"));
    }
}
