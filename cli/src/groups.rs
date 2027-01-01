//! Groups: people who may all do the same, on what the group covers; and
//! large changes, which wait for a second person. As dashboard/src/groups.ts
//! and proposals.ts: change them together.

use std::collections::BTreeSet;
use std::process::ExitCode;

use clap::Subcommand;
use hawk_client::api::Method;
use hawk_client::crypto::to_base64;
use hawk_client::fleet::{Fleet, Group, Kind, Member, Permissions, Place, Proposal, Refused, SecondPerson, Settings};
use hawk_client::fleets::{self, List, Made, new_id};
use hawk_client::may;
use hawk_client::protocol::Machine;
use serde_json::{Value, json};

use crate::link::Link;
use crate::machines::clean;
use crate::permissions::{Ticks, Where, accounts, parse, permissions, summary, ticks};
use crate::sharing::{No, Signer, check_limits, settle};
use crate::{fleet, now, printed, run, settings, setup_files, times};

pub type Covers = BTreeSet<Place>;

/// Whoever is put in a group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Who {
    Email(String),
    /// Who's in it already, by their key (base64).
    In { key: String, address: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    Look,
    /// Any change to a top fleet's list, with what to say once it's made.
    Change { fleet: String, kind: &'static str, fields: Vec<(&'static str, String)>, done: String },
    /// What a machine is called, which isn't the list's.
    Rename { machine: String, name: String },
    /// With the key they confirmed, if it isn't the one first seen.
    Put { fleet: String, group: String, who: Who, from: Option<i64>, until: Option<i64>, trust: Option<String> },
    /// Likewise. The top one, to its next owner.
    Offer { fleet: String, email: String, stays: bool, trust: Option<String> },
    /// From its owner, whose key is checked like that too.
    TakeOver { fleet: String, trust: Option<String> },
    /// A setup file for many machines.
    SetupFile(setup_files::File),
}

impl Ask {
    /// The same, with a key that they confirmed.
    #[must_use]
    pub fn trusting(mut self, key: Option<String>) -> Self {
        if let (Self::Put { trust, .. } | Self::Offer { trust, .. } | Self::TakeOver { trust, .. }, Some(_)) = (&mut self, &key) {
            *trust = key;
        }
        self
    }
}

/// Every top fleet there's a list of, this account's own first.
#[derive(Debug, Clone)]
pub struct All {
    pub lists: Vec<List>,
    /// This account's key (base64).
    pub me: String,
    /// Why one couldn't be read.
    pub failed: Option<String>,
}

pub struct Answer {
    pub ask: Ask,
    pub all: Option<All>,
    /// Somebody's address and key, seen for the first time or confirmed.
    pub met: Option<(String, String)>,
    /// What came of it, in words.
    pub done: Result<String, No>,
}

const PROPOSED: &str = "Proposed: it counts once a second person agrees to it.";

/// Does it, and reads the lists again. `known` are those read before.
pub async fn ask(mut signer: Signer, known: Vec<List>, ask: Ask) -> Answer {
    let mut met = None;
    let (all, done) = match act(&mut signer, known, &ask, &mut met).await {
        Ok((all, said)) => (Some(all), Ok(said)),
        Err(no) => (None, Err(no)),
    };
    Answer { ask, all, met, done }
}

async fn read(signer: &Signer, mut known: Vec<List>) -> Result<All, No> {
    let me = to_base64(signer.identity.public_key());
    let (mut lists, mut failed) = (Vec::new(), None);
    for entry in fleets::all(&signer.api).await? {
        let before = known.iter().position(|list| list.fleet.id == entry.id).map(|at| known.swap_remove(at));
        match fleets::read(&signer.api, &entry.id, before, signer.seen.get(&entry.id).copied().unwrap_or(0)).await {
            Ok(list) => lists.push(list),
            // It doesn't hide the others.
            Err(error) => failed = Some(clean(&error.to_string())),
        }
    }
    lists.sort_by_key(|list| (list.fleet.owner != me, top_name(&list.fleet).to_lowercase()));
    Ok(All { lists, me, failed })
}

async fn act(signer: &mut Signer, known: Vec<List>, ask: &Ask, met: &mut Option<(String, String)>) -> Result<(All, String), No> {
    let mut all = read(signer, known).await?;
    let (fleet, kind, fields, done) = match ask {
        Ask::Look => return Ok((all, String::new())),
        Ask::Change { fleet, kind, fields, done } => (fleet, *kind, fields.clone(), done.clone()),
        Ask::Rename { machine, name } => {
            signer.api.submit(Method::PATCH, &format!("/api/machines/{machine}"), &json!({ "name": name })).await?;
            return Ok((all, format!("It's called {} now.", clean(name))));
        }
        Ask::Put { fleet, group, who, from, until, trust } => {
            let (address, key) = match who {
                Who::In { key, address } => (address.clone(), key.clone()),
                Who::Email(email) => signer.person(email, trust.as_deref(), met).await?,
            };
            let list = all.lists.iter().find(|list| list.fleet.id == *fleet);
            if list.is_some_and(|list| list.fleet.owner == key) {
                return Err(No::Because("that's the fleet's owner, who may do everything already".into()));
            }
            let name = list.and_then(|list| list.fleet.groups.get(group)).map(name_of).unwrap_or_default();
            let done = format!("{} is in {name}, {}.", clean(&address), times::limits(*from, *until, false, now()));
            (fleet, "put", put_fields(group, &key, &address, *from, *until), done)
        }
        Ask::Offer { fleet, email, stays, trust } => {
            let (address, key) = signer.person(email, trust.as_deref(), met).await?;
            if key == all.me {
                return Err(No::Because("it's yours already".into()));
            }
            let done = format!("Offered to {}, who can take it over for 30 days. Nothing is different until they do.", clean(&address));
            let stays = if *stays { fleets::new_id() } else { String::new() };
            (fleet, "offer", vec![("person", key), ("address", address), ("stays", stays)], done)
        }
        Ask::TakeOver { fleet, trust } => {
            // The relay says whose it is, and it could be somebody else's.
            if let Some(list) = all.lists.iter().find(|list| list.fleet.id == *fleet) {
                signer.is_theirs(&list.fleet.owner_address, &list.fleet.owner, trust.as_deref(), met)?;
            }
            (fleet, "take-over", Vec::new(), "It's yours now.".to_owned())
        }
        Ask::SetupFile(file) => {
            let list = all.lists.iter_mut().find(|list| list.fleet.id == file.fleet);
            let list = list.ok_or_else(|| No::Because("that fleet isn't there any more".into()))?;
            let said = setup_files::make(signer, list, file).await?;
            return Ok((all, said));
        }
    };
    let list = all.lists.iter_mut().find(|list| list.fleet.id == *fleet).ok_or_else(|| No::Because("that fleet isn't there any more".into()))?;
    let fields: Vec<_> = fields.iter().map(|(name, value)| (*name, value.as_str())).collect();
    let made = fleets::change(&signer.api, &signer.identity, list, now(), kind, &fields).await?;
    Ok((all, if made == Made::Proposed { PROPOSED.into() } else { done }))
}

pub fn put_fields(group: &str, key: &str, address: &str, from: Option<i64>, until: Option<i64>) -> Vec<(&'static str, String)> {
    let time = |time: Option<i64>| time.map_or_else(|| "-".to_owned(), |time| time.to_string());
    vec![("group", group.into()), ("person", key.into()), ("address", address.into()), ("from", time(from)), ("until", time(until))]
}

/// What a group is, apart from who's in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Draft {
    pub name: String,
    pub covers: Covers,
    pub may: Ticks,
}

impl Draft {
    pub fn of(group: &Group) -> Self {
        Self { name: raw_name(group).to_owned(), covers: group.covers.clone(), may: ticks(&group.permissions) }
    }

    pub fn fields(&self, id: &str) -> Vec<(&'static str, String)> {
        let covers = self.covers.iter().map(ToString::to_string).collect::<Vec<_>>().join(",");
        vec![("id", id.into()), ("name", self.name.clone()), ("permissions", permissions(&self.may).to_string()), ("covers", covers)]
    }

    /// Why it can't be saved yet, if so.
    pub fn missing(&self) -> Option<&'static str> {
        if name_problem(&self.name).is_some() {
            Some("give it a name")
        } else if self.covers.is_empty() {
            Some("choose what it covers")
        } else if self.may.is_empty() {
            Some("choose what its people may do")
        } else {
            None
        }
    }
}

pub fn name_problem(name: &str) -> Option<&'static str> {
    let bad = name.trim().is_empty() || name.chars().count() > 60 || name.chars().any(char::is_control);
    bad.then_some("It takes a name of up to 60 letters.")
}

/// Whether someone may make this change, alone or with a second person.
pub fn may_make(fleet: &Fleet, me: &str, kind: &str, fields: &[(&'static str, String)]) -> Result<(), Refused> {
    let fields: Vec<_> = fields.iter().map(|(name, value)| (*name, value.as_str())).collect();
    fleet.allows(me, now().max(fleet.time), kind, &fields)
}

pub fn can(made: Result<(), Refused>) -> bool {
    matches!(made, Ok(()) | Err(Refused::SecondPerson))
}

/// Whether someone may put people in it, now at least.
pub fn may_put(fleet: &Fleet, me: &str, id: &str) -> bool {
    let soon = now().max(fleet.time) + 1;
    // Whose key it is doesn't matter: the owner is in no group.
    can(may_make(fleet, me, "put", &put_fields(id, &fleet.owner, "-", None, Some(soon))))
}

fn raw_name(group: &Group) -> &str {
    if let Kind::Group { name } = &group.kind { name } else { "" }
}

pub fn name_of(group: &Group) -> String {
    clean(raw_name(group))
}

pub fn top_name(fleet: &Fleet) -> String {
    fleet.fleets.get(&fleet.id).map(|inner| clean(&inner.name)).unwrap_or_default()
}

pub fn holds(fleet: &Fleet, me: &str, place: &Place, permission: &str) -> bool {
    fleet.permissions(me, place, now().max(fleet.time)).has(permission)
}

/// The groups whose people they may see, by name.
pub fn groups<'a>(fleet: &'a Fleet, me: &str) -> Vec<(&'a str, &'a Group)> {
    let seen: Vec<Place> = fleet.fleets.keys().map(|id| Place::Fleet(id.clone())).filter(|place| holds(fleet, me, place, may::ACCESS_SEE)).collect();
    let is_seen = |id: &str, group: &Group| {
        // One that covers single machines isn't any fleet's.
        seen.iter().any(|place| fleet.reaches(id, &group.covers, place)) || group.covers.iter().any(|place| holds(fleet, me, place, may::ACCESS_SEE))
    };
    let named = fleet.groups.iter().filter(|(_, group)| matches!(group.kind, Kind::Group { .. }));
    let mut all: Vec<_> = named.filter(|(id, group)| is_seen(id, group)).map(|(id, group)| (id.as_str(), group)).collect();
    all.sort_by_key(|(_, group)| name_of(group).to_lowercase());
    all
}

/// In what order people are shown.
pub fn people(group: &Group) -> Vec<(&String, &Member)> {
    let mut all: Vec<_> = group.people.iter().collect();
    all.sort_by(|(_, a), (_, b)| a.address.cmp(&b.address));
    all
}

/// Each fleet followed by those inside it, with how deep it is and how many
/// machines are in it and in those.
pub fn tree(fleet: &Fleet) -> Vec<(String, String, usize, usize)> {
    fn from(fleet: &Fleet, id: &str, depth: usize, all: &mut Vec<(String, String, usize, usize)>) {
        let Some(inner) = fleet.fleets.get(id) else { return };
        let count = fleet.machines.values().filter(|machine| fleet.upwards(&machine.fleet).any(|(above, _)| above == id)).count();
        all.push((id.to_owned(), clean(&inner.name), depth, count));
        let mut inside: Vec<_> = fleet.fleets.iter().filter(|(_, inner)| inner.parent.as_deref() == Some(id)).collect();
        inside.sort_by_key(|(_, inner)| inner.name.to_lowercase());
        for (id, _) in inside {
            from(fleet, id, depth + 1, all);
        }
    }
    let mut all = Vec::new();
    from(fleet, &fleet.id, 0, &mut all);
    all
}

pub fn machine_name(machines: &[Machine], id: &str) -> String {
    let known = machines.iter().find(|machine| machine.id == id).map(|machine| clean(&machine.name));
    known.unwrap_or_else(|| format!("Machine {}", id.chars().take(8).collect::<String>()))
}

pub fn place_name(fleet: &Fleet, place: &Place, machines: &[Machine]) -> String {
    match place {
        Place::Fleet(id) => fleet.fleets.get(id).map(|inner| clean(&inner.name)).unwrap_or_default(),
        Place::Machine(id) => machine_name(machines, id),
    }
}

pub fn counted(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

pub fn people_count(count: usize) -> String {
    counted(count, "person", "people")
}

/// "Paris, Lyon and 2 machines".
pub fn listed(all: &[String]) -> String {
    match all {
        [] => String::new(),
        [one] => one.clone(),
        [others @ .., last] => format!("{} and {last}", others.join(", ")),
    }
}

pub fn covers_text(fleet: &Fleet, covers: &Covers, machines: &[Machine]) -> String {
    let named = |place: &Place| place_name(fleet, place, machines);
    let (mut fleets, mut single): (Vec<_>, Vec<_>) = covers.iter().partition(|place| matches!(place, Place::Fleet(_)));
    fleets.sort_by_key(|place| named(place).to_lowercase());
    single.sort_by_key(|place| named(place).to_lowercase());
    let mut all: Vec<_> = fleets.into_iter().map(named).collect();
    if single.len() > 2 { all.push(format!("{} machines", single.len())) } else { all.extend(single.into_iter().map(named)) }
    listed(&all)
}

/// How many machines a group that covers this gets to. One that's new has no
/// id yet.
pub fn machines_of(fleet: &Fleet, id: &str, covers: &Covers) -> usize {
    fleet.machines.keys().filter(|machine| fleet.reaches(id, covers, &Place::Machine((*machine).clone()))).count()
}

/// Where it would get to, if that hadn't only permissions of its own.
pub fn kept_out(fleet: &Fleet, id: &str, covers: &Covers, machines: &[Machine]) -> Vec<String> {
    let inner = fleet.fleets.iter().filter_map(|(id, inner)| Some((Place::Fleet(id.clone()), inner.parent.clone()?)));
    let all = inner.chain(fleet.machines.iter().map(|(id, machine)| (Place::Machine(id.clone()), machine.fleet.clone())));
    let out = all.filter(|(place, above)| fleet.reaches(id, covers, &Place::Fleet(above.clone())) && !fleet.reaches(id, covers, place));
    let mut names: Vec<_> = out.map(|(place, _)| place_name(fleet, &place, machines)).collect();
    names.sort();
    names
}

/// What it comes to, in words, the most that can be done first.
fn phrases(may: &Permissions) -> Vec<String> {
    let named: Vec<String> = accounts(&ticks(may)).into_iter().map(|name| format!("account:{name}")).collect();
    let whose: Vec<&str> = ["system", "any", "password", "user"].into_iter().chain(named.iter().map(String::as_str)).collect();
    let called = |one: &str| match one {
        "system" => "System".to_owned(),
        "any" => "any account".into(),
        "password" => "any account they know the password of".into(),
        "user" => "the signed-in user".into(),
        named => clean(named.trim_start_matches("account:")),
    };
    let done_as = |name: &str| {
        let any = may.has(&format!("{name}@any"));
        let all = whose.iter().filter(|one| may.has(&format!("{name}@{one}")));
        // Files are never System's.
        let all = all.filter(|one| **one != "system" || !name.starts_with("files."));
        listed(&all.filter(|one| matches!(**one, "system" | "any") || !any).map(|one| called(one)).collect::<Vec<_>>())
    };
    // Those done as the same accounts are said together.
    let mut does: Vec<(String, Vec<String>)> = Vec::new();
    for (what, name) in [
        ("open a terminal", may::TERMINAL),
        ("run scripts", may::SCRIPTS),
        ("get files", may::FILES_GET),
        ("send files", may::FILES_SEND),
        ("end processes", may::END_PROCESSES),
    ] {
        let whom = done_as(name);
        if whom.is_empty() {
            continue;
        }
        match does.iter_mut().find(|(known, _)| *known == whom) {
            Some((_, all)) => all.push(what.into()),
            None => does.push((whom, vec![what.into()])),
        }
    }
    let some = |what: &'static str, names: &[&str]| names.iter().any(|name| may.has(name)).then_some(what);
    let screen = some("use the mouse and keyboard", &[may::CONTROL]).or_else(|| some("watch the screen", &[may::WATCH]));
    let config = some("change what the machines allow", &[may::CONFIG_LOOSEN]).or_else(|| some("change the config", &[may::CONFIG_CHANGE]));
    let rest = [
        screen,
        some("give others access", &[may::GROUPS, may::PEOPLE, may::SHARE, may::OWN]),
        some("add, move or remove machines", &[may::MACHINES_ADD, may::MACHINES_MOVE, may::MACHINES_REMOVE]),
        some("change the fleets inside", &[may::FLEETS_CREATE, may::FLEETS_REMOVE]),
        config,
        some("use the power menu", &[may::SHUT_DOWN, may::RESTART, may::SLEEP, may::SIGN_OUT, may::LOCK]),
        some("see who does what", &[may::ACTIVITY_SEE, may::VIEWERS_SEE, may::ACCESS_SEE]),
        some("see how it's doing", &[may::NUMBERS, may::PROCESSES, may::HARDWARE, may::PROGRAMS, may::ALERTS_SEE]),
        some("do what a later Hawk adds", &["*"]),
    ];
    let does = does.into_iter().map(|(whom, what)| format!("{} as {whom}", listed(&what)));
    does.chain(rest.into_iter().flatten().map(str::to_owned)).collect()
}

/// Said before it's signed: "This lets ana@example.com open a terminal as any
/// account on 14 machines."
pub fn said(who: &str, may: &Permissions, machines: usize) -> String {
    let (what, on) = (phrases(may), counted(machines, "machine", "machines"));
    if what.is_empty() { format!("This lets {who} see {on} in their list, and no more.") } else { format!("This lets {who} {} on {on}.", listed(&what)) }
}

/// What saving a group does.
pub fn said_of(fleet: &Fleet, id: &str, draft: &Draft) -> String {
    let count = fleet.groups.get(id).map_or(0, |group| group.people.len());
    let who = if count == 0 { "whoever is put in it".into() } else { people_count(count) };
    said(&who, &permissions(&draft.may), machines_of(fleet, id, &draft.covers))
}

/// Those to show someone: their own, those they've a say in, and all of them
/// to who may see who has access.
pub fn proposals<'a>(fleet: &'a Fleet, me: &str) -> Vec<(u64, &'a Proposal)> {
    let now = now();
    let sees = holds(fleet, me, &Place::Fleet(fleet.id.clone()), may::ACCESS_SEE);
    let shown = |(number, one): &(&u64, &Proposal)| now < one.ends() && (sees || fleet.may_drop(**number, me, now));
    fleet.proposals.iter().filter(shown).map(|(number, one)| (*number, one)).collect()
}

/// Whoever agrees to it signs what is said here.
pub fn proposal_text(fleet: &Fleet, proposal: &Proposal, machines: &[Machine]) -> String {
    let get = |name: &str| proposal.fields.get(name).map_or("", String::as_str);
    let fleet_name = |id: &str| fleet.fleets.get(id).map(|inner| clean(&inner.name)).unwrap_or_default();
    let given = Permissions::read(get("permissions")).unwrap_or_default();
    let address = clean(get("address"));
    let lasts = || {
        let time = |name: &str| get(name).parse().ok();
        format!("For how long: {}.", times::limits(time("from"), time("until"), get("once") == "1", now()))
    };
    match proposal.kind.as_str() {
        "settings" => {
            let before = fleet.fleets.get(get("id")).map(|inner| inner.settings.clone()).unwrap_or_default();
            let after = Settings::parse(get("settings")).unwrap_or_default();
            let set = after.iter().filter(|(key, one)| before.get(key) != Some(one)).map(|(key, one)| settings::words(key, &one.value));
            let gone = before.iter().filter(|(key, _)| after.get(key).is_none()).map(|(key, one)| format!("no longer {}", settings::words(key, &one.value)));
            format!("The settings of {}: {}.", fleet_name(get("id")), set.chain(gone).collect::<Vec<_>>().join("; "))
        }
        "move-machine" => {
            format!("Move {} to {}, whose settings let people do more.", machine_name(machines, get("id")), fleet_name(get("into")))
        }
        "own" => {
            let Some(place) = Place::parse(get("place")) else { return proposal.kind.clone() };
            let kept = get("kept").split(',').filter(|id| !id.is_empty()).map(str::to_owned).collect();
            let after = fleet.with_own(&place, (get("on") != "0").then_some(kept));
            let new = after.reaching(&place).filter(|(id, group)| !fleet.reaches(id, &group.covers, &place));
            let mut names: Vec<_> = new.map(|(_, group)| name_of(group)).collect();
            names.sort();
            let who = if names.is_empty() { "groups from above".into() } else { listed(&names) };
            format!("Let {who} reach {}, which has only permissions of its own.", place_name(fleet, &place, machines))
        }
        "group" => {
            let covers: Covers = get("covers").split(',').filter_map(Place::parse).collect();
            let who = people_count(fleet.groups.get(get("id")).map_or(0, |group| group.people.len()));
            let lets = said(&who, &given, machines_of(fleet, get("id"), &covers));
            format!("Change the group {}, for {}. {lets}", clean(get("name")), covers_text(fleet, &covers, machines))
        }
        "put" => {
            let Some(group) = fleet.groups.get(get("group")) else { return "Put someone in a group that's gone.".into() };
            let lets = said(&address, &group.permissions, machines_of(fleet, get("group"), &group.covers));
            format!("Put {address} in {}. {lets} {}", name_of(group), lasts())
        }
        "share" => format!("Share {} with {address}. {} {}", machine_name(machines, get("machine")), said(&address, &given, 1), lasts()),
        "offer" => {
            let machines = counted(fleet.machines.len(), "machine", "machines");
            let owner = clean(&fleet.owner_address);
            let then = if get("stays").is_empty() { "can't reach it any more" } else { "stays as an administrator, until the new owner says otherwise" };
            format!("Hand {} over to {address}, with {machines}. Once they take it, {owner} {then}.", top_name(fleet))
        }
        "second-person" => {
            let rule = get("machines").parse().ok().zip(get("hours").parse().ok());
            let rule = rule.map(|(machines, hours)| SecondPerson { machines, hours });
            format!("Change the rule for large changes. {}", settings::rule_text(rule))
        }
        // A newer Hawk's: nobody agrees to what they can't read.
        kind => format!("Something this hawk doesn't know: {}.", clean(kind)),
    }
}

/// Whose it is, and who can settle it.
pub fn proposal_by(fleet: &Fleet, me: &str, number: u64, proposal: &Proposal) -> String {
    if proposal.by != me {
        return format!("From {}, {}.", clean(fleet.address(&proposal.by).unwrap_or("someone who isn't in it any more")), times::shown(proposal.time, now()));
    }
    match fleet.alone_from(number).filter(|from| *from > now()) {
        Some(from) => format!("It's yours: somebody else has to agree, or you alone from {}.", times::shown(from, now())),
        None => "It's yours: somebody else who may do it has to agree.".into(),
    }
}

/// `hawk group …`.
#[derive(Subcommand)]
pub enum Task {
    /// Show who is in a group, what they may do and where
    Show {
        group: String,
        /// For programs to read
        #[arg(long)]
        json: bool,
    },
    /// Make a group
    New {
        /// What it's called, such as "Paris technicians"
        name: String,
        /// A fleet, with all that's in it, or a machine. It can be there several times
        #[arg(long, value_name = "NAME", required = true)]
        covers: Vec<String>,
        /// What they may do: watch, control, terminal, health, full or everything.
        /// Or each thing by its name, with commas
        #[arg(long, value_name = "WHAT")]
        may: String,
    },
    /// Change what a group is called, covers or may do
    Change {
        group: String,
        #[arg(long)]
        name: Option<String>,
        /// Instead of all it covers now
        #[arg(long, value_name = "NAME")]
        covers: Vec<String>,
        /// Instead of all they may do now
        #[arg(long, value_name = "WHAT")]
        may: Option<String>,
    },
    /// Remove a group, and with it what its people may do by it
    Remove {
        group: String,
        /// Without asking
        #[arg(long)]
        yes: bool,
    },
    /// Put someone in a group, or change for how long they're in it
    Put {
        group: String,
        /// Their account's email
        email: String,
        /// For how long, like 30m, 2h, 3d or 1w. Until they're taken out if left out
        #[arg(long = "for", value_name = "TIME", conflicts_with = "until")]
        lasts: Option<String>,
        /// Until when, like 18:00 or "2027-03-01 18:00"
        #[arg(long, value_name = "WHEN")]
        until: Option<String>,
        /// From when, if that's later
        #[arg(long, value_name = "WHEN")]
        from: Option<String>,
    },
    /// Take someone out of a group
    Take {
        group: String,
        /// Their account's email
        email: String,
    },
}

/// Which proposal.
#[derive(clap::Args)]
pub struct Settle {
    /// Its number, as `hawk proposals` lists it
    number: u64,
    /// Whose top fleet, if several have one of that number
    #[arg(long, value_name = "FLEET")]
    fleet: Option<String>,
    /// Without asking
    #[arg(long)]
    yes: bool,
}

/// Asks the person for what it takes, until it's done.
pub async fn done(link: &mut Link, mut wanted: Ask) -> Result<(All, String), String> {
    loop {
        let Answer { ask: asked, all, met, done } = ask(Signer::new(link), Vec::new(), wanted).await;
        link.learn_person(met);
        let trusted = match (done, all) {
            (Ok(said), Some(all)) => return Ok((all, said)),
            (Err(no), _) => settle(link, no).await?,
            (Ok(_), None) => return Err("the relay didn't say".into()),
        };
        wanted = asked.trusting(trusted);
    }
}

pub async fn look(link: &mut Link) -> Result<All, String> {
    // The machines' names are from there.
    link.ready().await?;
    let (all, _) = done(link, Ask::Look).await?;
    if let Some(why) = &all.failed {
        eprintln!("One fleet can't be read: {why}");
    }
    Ok(all)
}

pub async fn sure(question: &str, yes: bool) -> Result<(), String> {
    if yes || run::ask(format!("{question} Type yes: ")).await.as_deref() == Some("yes") { Ok(()) } else { Err("nothing was changed".into()) }
}

/// By its name, or its id.
fn find<'a>(all: &'a All, name: &str) -> Result<(&'a Fleet, &'a str, &'a Group), String> {
    let wanted = name.trim().to_lowercase();
    let every = all.lists.iter().flat_map(|list| groups(&list.fleet, &all.me).into_iter().map(|(id, group)| (&list.fleet, id, group)));
    let found: Vec<_> = every.filter(|(_, id, group)| *id == name || name_of(group).to_lowercase() == wanted).collect();
    match found[..] {
        [one] => Ok(one),
        [] => Err(format!("there's no group called {name}: `hawk groups` lists them")),
        _ => {
            let list: String = found.iter().map(|(fleet, id, _)| format!("\n  {id}  in {}", top_name(fleet))).collect();
            Err(format!("several groups are called that. Say which by its id:{list}"))
        }
    }
}

/// Every fleet and machine of this name, with its whole one. A fleet that is
/// wholly called that is the only one.
pub fn named<'a>(all: &'a All, name: &str, machines: &[Machine]) -> Vec<(&'a Fleet, Place, String)> {
    let tidy = |text: &str| text.split('/').map(str::trim).collect::<Vec<_>>().join(" / ").to_lowercase();
    let wanted = tidy(name);
    let mut found: Vec<(&Fleet, Place, String)> = Vec::new();
    for fleet in all.lists.iter().map(|list| &list.fleet) {
        for (id, last, _, _) in tree(fleet) {
            let whole = fleet::path(fleet, &id);
            if tidy(&whole) == wanted || tidy(&last) == wanted {
                found.push((fleet, Place::Fleet(id), whole));
            }
        }
        let called = fleet.machines.keys().filter(|id| machines.iter().any(|one| one.id == **id && (**id == name || tidy(&clean(&one.name)) == wanted)));
        found.extend(called.map(|id| (fleet, Place::Machine(id.clone()), format!("{id}, the machine"))));
    }
    if found.iter().filter(|(.., whole)| tidy(whole) == wanted).count() == 1 {
        found.retain(|(.., whole)| tidy(whole) == wanted);
    }
    found
}

/// What's named after `--covers`, and the top fleet that all of it is in.
fn find_covers<'a>(all: &'a All, names: &[String], machines: &[Machine]) -> Result<(&'a Fleet, Covers), String> {
    let mut covers: Option<(&Fleet, Covers)> = None;
    for name in names {
        let found = named(all, name, machines);
        let (fleet, place) = match &found[..] {
            [(fleet, place, _)] => (*fleet, place.clone()),
            [] => return Err(format!("there's no fleet or machine called {name}")),
            _ => {
                let list: String = found.iter().map(|(.., whole)| format!("\n  {whole}")).collect();
                return Err(format!("several are called {name}. Say which by its whole name, or a machine by its id:{list}"));
            }
        };
        let (top, covers) = covers.get_or_insert_with(|| (fleet, Covers::new()));
        if top.id != fleet.id {
            return Err(format!("a group can't cover both {} and {}", top_name(top), top_name(fleet)));
        }
        covers.insert(place);
    }
    covers.ok_or_else(|| "say what it covers after --covers".into())
}

fn on_all(covers: &Covers) -> Where<'static> {
    Where::Group { fleets: covers.iter().any(|place| matches!(place, Place::Fleet(_))) }
}

pub fn may_text(group: &Draft) -> String {
    summary(&group.may, on_all(&group.covers))
}

pub fn where_of(draft: &Draft) -> Where<'static> {
    on_all(&draft.covers)
}

/// As columns.
pub fn columns(rows: &[Vec<String>]) -> String {
    let widths: Vec<_> = (0..rows.first().map_or(0, Vec::len)).map(|at| rows.iter().map(|row| row[at].chars().count()).max().unwrap_or(0)).collect();
    let line = |row: &Vec<String>| row.iter().zip(&widths).map(|(cell, width)| format!("{cell:width$}  ")).collect::<String>();
    rows.iter().map(|row| format!("{}\n", line(row).trim_end())).collect()
}

/// `hawk groups`.
fn to_json(fleet: &Fleet, id: &str, group: &Group, machines: &[Machine]) -> Value {
    let covers = |place: &Place| {
        let (kind, id) = match place {
            Place::Fleet(id) => ("fleet", id),
            Place::Machine(id) => ("machine", id),
        };
        json!({ "kind": kind, "id": id, "name": place_name(fleet, place, machines) })
    };
    let person = |(_, one): (&String, &Member)| json!({ "email": clean(&one.address), "from": one.from, "until": one.until });
    json!({
        "id": id, "name": name_of(group), "fleet": top_name(fleet), "may": group.permissions.iter().collect::<Vec<_>>(),
        "covers": group.covers.iter().map(covers).collect::<Value>(), "machines": machines_of(fleet, id, &group.covers),
        "people": people(group).into_iter().map(person).collect::<Value>(),
    })
}

pub async fn list(link: &mut Link, as_json: bool) -> Result<ExitCode, String> {
    let all = look(link).await?;
    if as_json {
        let of = |fleet| groups(fleet, &all.me).into_iter().map(move |(id, group)| (fleet, id, group));
        let each = all.lists.iter().flat_map(|list| of(&list.fleet));
        return printed(&each.map(|(fleet, id, group)| to_json(fleet, id, group, &link.machines)).collect());
    }
    let mut rows = vec![["GROUP", "MAY", "COVERS", "PEOPLE", "FLEET"].map(str::to_owned).to_vec()];
    for fleet in all.lists.iter().map(|list| &list.fleet) {
        rows.extend(groups(fleet, &all.me).into_iter().map(|(_, group)| {
            let covers = covers_text(fleet, &group.covers, &link.machines);
            vec![name_of(group), may_text(&Draft::of(group)), covers, group.people.len().to_string(), top_name(fleet)]
        }));
    }
    if rows.len() == 1 {
        eprintln!("No groups yet: `hawk group new` makes one.");
    } else {
        crate::print(&columns(&rows));
    }
    Ok(ExitCode::SUCCESS)
}

fn show(fleet: &Fleet, id: &str, group: &Group, machines: &[Machine]) -> String {
    let draft = Draft::of(group);
    let on = counted(machines_of(fleet, id, &group.covers), "machine", "machines");
    let mut text = format!("{}\nMay:     {}\nCovers:  {} ({on})\n", name_of(group), may_text(&draft), covers_text(fleet, &group.covers, machines));
    let out = kept_out(fleet, id, &group.covers, machines);
    if !out.is_empty() {
        text += &format!("Except:  {}, with only permissions of their own\n", listed(&out));
    }
    let rows: Vec<_> = people(group).iter().map(|(_, one)| vec![format!("  {}", clean(&one.address)), times::limits(one.from, one.until, false, now())]).collect();
    text + "\n" + &if rows.is_empty() { "Nobody is in it.\n".into() } else { columns(&rows) }
}

pub async fn one(link: &mut Link, task: Task) -> Result<ExitCode, String> {
    let all = look(link).await?;
    let machines = link.machines.clone();
    let save = |fleet: &Fleet, id: String, draft: Draft, done: String| {
        if let Some(why) = draft.missing() {
            return Err(why.to_owned());
        }
        eprintln!("{}", said_of(fleet, &id, &draft));
        Ok(Ask::Change { fleet: fleet.id.clone(), kind: "group", fields: draft.fields(&id), done })
    };
    let ask = match task {
        Task::Show { group, json } => {
            let (fleet, id, group) = find(&all, &group)?;
            if json {
                return printed(&to_json(fleet, id, group, &machines));
            }
            crate::print(&show(fleet, id, group, &machines));
            return Ok(ExitCode::SUCCESS);
        }
        Task::New { name, covers, may } => {
            let (fleet, covers) = find_covers(&all, &covers, &machines)?;
            if groups(fleet, &all.me).iter().any(|(_, group)| name_of(group).eq_ignore_ascii_case(name.trim())) {
                return Err(format!("there's a group called {} already: `hawk group change` changes it", name.trim()));
            }
            let draft = Draft { may: parse(&may, on_all(&covers))?, name: name.trim().into(), covers };
            let done = format!("{} is made. `hawk group put` puts people in it.", clean(&draft.name));
            save(fleet, new_id(), draft, done)?
        }
        Task::Change { group, name, covers, may } => {
            let (fleet, id, group) = find(&all, &group)?;
            let had = Draft::of(group);
            let mut draft = had.clone();
            if !covers.is_empty() {
                let (top, covers) = find_covers(&all, &covers, &machines)?;
                if top.id != fleet.id {
                    return Err(format!("it can only cover what's in {}", top_name(fleet)));
                }
                draft.covers = covers;
            }
            if let Some(may) = may {
                draft.may = parse(&may, on_all(&draft.covers))?;
            }
            if let Some(name) = name {
                draft.name = name.trim().into();
            }
            if draft == had {
                return Err("that's what it is already: say what to change, with --name, --covers or --may".into());
            }
            let done = format!("{} is changed.", clean(&draft.name));
            save(fleet, id.to_owned(), draft, done)?
        }
        Task::Remove { group, yes } => {
            let (fleet, id, group) = find(&all, &group)?;
            sure(&format!("Remove {}, and take what it gives from {}?", name_of(group), people_count(group.people.len())), yes).await?;
            remove(fleet, id, group)
        }
        Task::Put { group, email, lasts, until, from } => {
            let (fleet, id, group) = find(&all, &group)?;
            let now = now();
            let (from, until) = times::read(from.as_deref(), lasts.as_deref(), until.as_deref(), now)?;
            check_limits(from, until, now)?;
            eprintln!("{}", said(&clean(&email), &group.permissions, machines_of(fleet, id, &group.covers)));
            Ask::Put { fleet: fleet.id.clone(), group: id.to_owned(), who: Who::Email(email), from, until, trust: None }
        }
        Task::Take { group, email } => {
            let (fleet, id, group) = find(&all, &group)?;
            let address = email.trim().to_lowercase();
            let found = group.people.iter().find(|(_, member)| member.address == address);
            let (key, member) = found.ok_or_else(|| format!("{address} isn't in {}", name_of(group)))?;
            take(fleet, id, group, key, member)
        }
    };
    let (_, said) = done(link, ask).await?;
    eprintln!("{said}");
    Ok(ExitCode::SUCCESS)
}

pub fn remove(fleet: &Fleet, id: &str, group: &Group) -> Ask {
    Ask::Change { fleet: fleet.id.clone(), kind: "remove-group", fields: vec![("id", id.to_owned())], done: format!("{} is removed.", name_of(group)) }
}

pub fn take(fleet: &Fleet, id: &str, group: &Group, key: &str, member: &Member) -> Ask {
    let done = format!("{} is out of {}.", clean(&member.address), name_of(group));
    Ask::Change { fleet: fleet.id.clone(), kind: "take", fields: vec![("group", id.to_owned()), ("person", key.to_owned())], done }
}

/// `hawk proposals`.
pub async fn proposed(link: &mut Link, as_json: bool) -> Result<ExitCode, String> {
    let all = look(link).await?;
    if as_json {
        let of = |fleet| proposals(fleet, &all.me).into_iter().map(move |(number, one)| (fleet, number, one));
        let one = |(fleet, number, one): (&Fleet, u64, &Proposal)| {
            json!({
                "number": number, "fleet": top_name(fleet), "kind": one.kind, "at": one.time, "ends": one.ends(), "by": fleet.address(&one.by).map(clean),
                "mine": one.by == all.me, "text": proposal_text(fleet, one, &link.machines),
            })
        };
        return printed(&all.lists.iter().flat_map(|list| of(&list.fleet)).map(one).collect());
    }
    let mut none = true;
    for fleet in all.lists.iter().map(|list| &list.fleet) {
        for (number, proposal) in proposals(fleet, &all.me) {
            none = false;
            let text = proposal_text(fleet, proposal, &link.machines);
            crate::print(&format!("{number}  {text}\n    {} In {}.\n", proposal_by(fleet, &all.me, number, proposal), top_name(fleet)));
        }
    }
    if none {
        eprintln!("Nothing waits for a second person.");
    }
    Ok(ExitCode::SUCCESS)
}

/// Agreeing to one, or dropping it.
pub fn settled(fleet: &Fleet, number: u64, agree: bool) -> Ask {
    let (kind, done) = if agree { ("agree", "Agreed: it counts now.") } else { ("drop", "It won't be done.") };
    Ask::Change { fleet: fleet.id.clone(), kind, fields: vec![("proposal", number.to_string())], done: done.into() }
}

/// `hawk agree`, and `hawk refuse`.
pub async fn answer(link: &mut Link, wanted: Settle, agree: bool) -> Result<ExitCode, String> {
    let all = look(link).await?;
    let here = |fleet: &&Fleet| wanted.fleet.as_ref().is_none_or(|name| top_name(fleet).to_lowercase() == name.trim().to_lowercase());
    let fleets = all.lists.iter().map(|list| &list.fleet).filter(here);
    let found: Vec<_> = fleets.flat_map(|fleet| proposals(fleet, &all.me).into_iter().map(move |(number, one)| (fleet, number, one))).collect();
    let found: Vec<_> = found.into_iter().filter(|(_, number, _)| *number == wanted.number).collect();
    let (fleet, number, proposal) = match found[..] {
        [one] => one,
        [] => return Err(format!("there's no proposal {}: `hawk proposals` lists them", wanted.number)),
        _ => return Err("several fleets have one of that number: say which with --fleet".into()),
    };
    if agree && !fleet.may_agree(number, &all.me, now()) {
        let whose = proposal_by(fleet, &all.me, number, proposal);
        return Err(if proposal.by == all.me { whose } else { "you couldn't make that change yourself, so you can't agree to it".into() });
    }
    if !agree && !fleet.may_drop(number, &all.me, now()) {
        return Err("you have no say in that".into());
    }
    eprintln!("{}\n{}", proposal_text(fleet, proposal, &link.machines), proposal_by(fleet, &all.me, number, proposal));
    sure(if agree { "Agree to it?" } else { "Turn it down?" }, wanted.yes).await?;
    let (_, said) = done(link, settled(fleet, number, agree)).await?;
    eprintln!("{said}");
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
pub mod tests {
    use hawk_client::account::Identity;
    use hawk_client::fleet::create;

    use super::*;
    use crate::machines::tests::machine;

    /// "Company", with Paris and its laptop, which only has permissions of
    /// its own; PC in the top one. Technicians cover Paris, IT the whole.
    /// Kim is in both; large changes take a second person.
    pub fn company() -> (All, [Machine; 2], String) {
        let me = Identity::generate();
        let key = |one: &Identity| to_base64(one.public_key());
        let (mine, kim) = (key(&me), key(&Identity::generate()));
        let mut all = vec![me.sign(create("top", &mine, "me@example.com", "Company", 0))];
        let mut add = |kind: &str, fields: &[(&str, &str)]| {
            let fleet = Fleet::read(&all).0.unwrap();
            all.push(me.sign(fleet.next(&mine, 1, kind, fields)));
            assert_eq!(Fleet::read(&all).1, None, "{kind}");
        };
        add("add-fleet", &[("id", "paris"), ("name", "Paris"), ("parent", "top")]);
        add("add-machine", &[("id", "id-PC"), ("key", &key(&Identity::generate())), ("into", "top")]);
        add("add-machine", &[("id", "id-laptop"), ("key", &key(&Identity::generate())), ("into", "paris")]);
        add("group", &[("id", "t"), ("name", "Technicians"), ("permissions", "terminal.open@user"), ("covers", "fleet:paris")]);
        add("group", &[("id", "it"), ("name", "IT"), ("permissions", "screen.watch"), ("covers", "fleet:top")]);
        for group in ["t", "it"] {
            add("put", &[("group", group), ("person", &kim), ("address", "kim@example.com"), ("from", "-"), ("until", "-")]);
        }
        add("own", &[("place", "machine:id-laptop"), ("on", "1"), ("kept", "t")]);
        add("second-person", &[("machines", "1"), ("hours", "24")]);
        let sam = key(&Identity::generate());
        add(
            "propose",
            &[("what", "put"), ("group", "t"), ("person", &sam), ("address", "sam@example.com"), ("from", "-"), ("until", "-")],
        );
        let lists = vec![List::read(&all).unwrap()];
        (All { lists, me: mine, failed: None }, [machine("PC", true), machine("laptop", true)], kim)
    }

    #[test]
    fn what_a_group_is() {
        let (all, machines, kim) = company();
        let fleet = &all.lists[0].fleet;
        let names = |me: &str| groups(fleet, me).iter().map(|(_, group)| name_of(group)).collect::<Vec<_>>();
        assert_eq!(names(&all.me), ["IT", "Technicians"]);
        assert!(names(&kim).is_empty());
        let (_, id, it) = find(&all, "it").unwrap();
        let text = show(fleet, id, it, &machines);
        assert!(text.contains("Covers:  Company (1 machine)") && text.contains("Except:  laptop") && text.contains("kim@example.com"), "{text}");
        assert!(find(&all, "nobody").is_err());
        let draft = Draft::of(it);
        assert!(can(may_make(fleet, &all.me, "group", &draft.fields("it"))));
        assert!(!can(may_make(fleet, &kim, "group", &draft.fields("it"))));
        assert!(may_put(fleet, &all.me, "it") && !may_put(fleet, &kim, "it"));
        assert_eq!(draft.missing(), None);
        assert!(Draft { name: " ".into(), ..draft.clone() }.missing().is_some() && Draft { covers: Covers::new(), ..draft }.missing().is_some());
        assert_eq!(tree(fleet), [("top".into(), "Company".into(), 0, 2), ("paris".into(), "Paris".into(), 1, 1)]);
    }

    #[test]
    fn what_it_covers_by_name() {
        let (all, machines, _) = company();
        let covers = |names: &[&str]| {
            let names: Vec<_> = names.iter().map(|name| (*name).to_owned()).collect();
            find_covers(&all, &names, &machines).map(|(fleet, covers)| covers_text(fleet, &covers, &machines))
        };
        assert_eq!(covers(&["paris", "PC"]), Ok("Paris and PC".into()));
        assert_eq!(covers(&["Company / Paris"]), Ok("Paris".into()));
        assert!(covers(&["Lyon"]).unwrap_err().contains("no fleet or machine"));
        assert!(covers(&[]).is_err());
    }

    #[test]
    fn in_a_sentence() {
        let says = |text: &str, machines| said("kim", &Permissions::parse(text).unwrap(), machines);
        assert_eq!(says("", 1), "This lets kim see 1 machine in their list, and no more.");
        assert_eq!(
            says("terminal.open@any,scripts.run@any,files.get@user,screen.watch,access.share", 14),
            "This lets kim open a terminal and run scripts as any account, get files as the signed-in user, watch the screen and give others access on 14 machines."
        );
        let all = says("*,*@any,*@system", 2);
        assert!(all.contains("open a terminal, run scripts and end processes as System and any account"), "{all}");
        assert!(all.contains("get files and send files as any account") && all.contains("a later Hawk"), "{all}");
        assert!(says("terminal.open@account:web", 1).contains("as web on"));
    }

    #[test]
    fn what_waits_for_a_second_person() {
        let (all, machines, kim) = company();
        let fleet = &all.lists[0].fleet;
        // It's from long ago, and over.
        assert!(proposals(fleet, &all.me).is_empty());
        let (number, proposal) = fleet.proposals.first_key_value().unwrap();
        let text = proposal_text(fleet, proposal, &machines);
        assert!(text.starts_with("Put sam@example.com in Technicians. This lets sam@example.com open a terminal"), "{text}");
        assert!(text.contains("on 1 machine.") && text.ends_with("until revoked."), "{text}");
        assert!(proposal_by(fleet, &all.me, *number, proposal).starts_with("It's yours"));
        assert!(proposal_by(fleet, &kim, *number, proposal).contains("me@example.com"));
        let other = |kind: &str, fields: &[(&str, &str)]| {
            let fields = fields.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect();
            proposal_text(fleet, &Proposal { by: kim.clone(), time: 0, kind: kind.into(), fields }, &machines)
        };
        assert_eq!(other("own", &[("place", "machine:id-laptop"), ("on", "0"), ("kept", "")]), "Let IT reach laptop, which has only permissions of its own.");
        assert_eq!(other("move-machine", &[("id", "id-PC"), ("into", "paris")]), "Move PC to Paris, whose settings let people do more.");
        let terminals = other("settings", &[("id", "paris"), ("settings", "+shell.enabled=true")]);
        assert!(terminals.contains("Paris: Terminals on"), "{terminals}");
        assert!(other("group", &[("id", "it"), ("name", "IT"), ("permissions", "*"), ("covers", "fleet:top")]).contains("lets 1 person"));
        assert!(other("offer", &[("address", "ana@example.com"), ("stays", "")]).contains("can't reach it any more"));
        assert!(other("second-person", &[("machines", "-"), ("hours", "-")]).contains("One person is enough"));
        assert!(other("something", &[]).contains("doesn't know"));
    }
}
