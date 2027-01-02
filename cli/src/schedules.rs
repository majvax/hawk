//! Scripts that run by themselves: `hawk schedule`. The machines keep them and
//! work out when each is due, by their own clocks
//! (agent/linux/src/schedule.rs), so each that's on is asked for its own.
//! dashboard/src/scripts/schedules.ts shows them the same way.

use std::collections::BTreeSet;
use std::process::ExitCode;
use std::time::Instant;

use hawk_client::crypto::random;
use hawk_client::may;
use hawk_client::protocol::Machine;
use hawk_client::results::Handed;
use serde_json::{Value, json};

use crate::groups::{columns, listed, sure};
use crate::history;
use crate::link::Link;
use crate::machines::{clean, find as machine_called};
use crate::results::{Outcome, summary};
use crate::run::{self, Chosen, Driver, MINUTES, Until, count, language_name};
use crate::runner::{Line, Runner, in_parts, op};
use crate::times;

/// What's asked for all of a machine's goes by this.
const ALL: &str = "schedules";
pub const HOURS_APART: [i8; 7] = [1, 2, 3, 4, 6, 8, 12];
pub const WEEK: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Every {
    /// How many apart, counted from midnight.
    Hours(i8),
    /// Of the week, Monday being 1.
    Days(BTreeSet<i8>),
    /// Of the month, or its last if it's shorter.
    Month(i8),
}

/// By the clock of each machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct When {
    pub every: Every,
    pub hour: i8,
    pub minute: i8,
}

impl Default for When {
    fn default() -> Self {
        Self { every: Every::Days((1..=7).collect()), hour: 3, minute: 0 }
    }
}

impl When {
    fn read(raw: &Value) -> Option<Self> {
        let number = |name: &str, otherwise| raw[name].as_i64().map_or(Some(otherwise), |one| i8::try_from(one).ok());
        let every = match raw["every"].as_str()? {
            "hours" => Every::Hours(number("hours", 1)?),
            "days" => Every::Days(raw["days"].as_array()?.iter().filter_map(|day| i8::try_from(day.as_i64()?).ok()).collect()),
            "month" => Every::Month(number("day", 1)?),
            _ => return None,
        };
        Some(Self { every, hour: number("hour", 0)?, minute: number("minute", 0)? })
    }

    fn to_json(&self) -> Value {
        let (every, hours, days, day) = match &self.every {
            Every::Hours(hours) => ("hours", *hours, BTreeSet::new(), 1),
            Every::Days(days) => ("days", 1, days.clone(), 1),
            Every::Month(day) => ("month", 1, BTreeSet::new(), *day),
        };
        json!({ "every": every, "hours": hours, "days": days, "day": day, "hour": self.hour, "minute": self.minute })
    }

    pub fn time(&self) -> String {
        format!("{:02}:{:02}", self.hour, self.minute)
    }

    /// For a list, where the rest wouldn't fit.
    pub fn short(&self) -> String {
        match &self.every {
            Every::Month(day) => format!("Day {day} each month at {}", self.time()),
            _ => self.words(),
        }
    }

    pub fn words(&self) -> String {
        let at = self.time();
        match &self.every {
            Every::Hours(1) => format!("Every hour, at :{:02}", self.minute),
            Every::Hours(hours) => format!("Every {hours} hours, from 00:{:02}", self.minute),
            Every::Month(day) => format!("On day {day} of the month{} at {at}", if *day > 28 { ", or its last," } else { "" }),
            Every::Days(days) => format!("{} at {at}", days_text(days)),
        }
    }
}

pub fn days_text(days: &BTreeSet<i8>) -> String {
    if days.len() == 7 {
        "Every day".into()
    } else if days.iter().eq(&[1, 2, 3, 4, 5]) {
        "Monday to Friday".into()
    } else {
        let named = (1..).zip(WEEK).filter(|(day, _)| days.contains(day)).map(|(_, name)| name);
        named.collect::<Vec<_>>().join(", ")
    }
}

/// "03:00", or for every few hours ":30", as the hour and the minute.
pub fn time(text: &str, every: &Every) -> Result<(i8, i8), String> {
    let hourly = matches!(every, Every::Hours(_));
    let read = || {
        let (hour, minute) = text.trim().split_once(':')?;
        let hour = if hourly && hour.is_empty() { 0 } else { hour.parse().ok()? };
        let fits = (0..if hourly { 1 } else { 24 }).contains(&hour) && minute.len() == 2;
        Some((hour, minute.parse().ok().filter(|minute| fits && (0..60).contains(minute))?))
    };
    read().ok_or_else(|| {
        if hourly { format!("{text} isn't a minute of the hour: type one like :30") } else { format!("{text} isn't a time: type one like 03:00") }
    })
}

fn every(text: &str, day: Option<i8>) -> Result<Every, String> {
    let text = text.trim().to_lowercase();
    let read = match text.as_str() {
        "day" => Some(Every::Days((1..=7).collect())),
        "weekday" => Some(Every::Days((1..=5).collect())),
        "month" => Some(Every::Month(day.unwrap_or(1))),
        "hour" => Some(Every::Hours(1)),
        text => match text.strip_suffix('h') {
            Some(hours) => hours.parse().ok().filter(|hours| HOURS_APART.contains(hours)).map(Every::Hours),
            None => {
                let number = |name: &str| (1..).zip(WEEK).find(|(_, day)| name.trim().get(..3) == Some(&day.to_lowercase())).map(|(day, _)| day);
                text.split(',').map(number).collect::<Option<BTreeSet<_>>>().map(Every::Days)
            }
        },
    };
    read.ok_or_else(|| format!("{text} isn't how often: type day, weekday, mon,thu, month, hour, or 2h, 3h, 4h, 6h, 8h or 12h"))
}

/// As one machine has it.
#[derive(Debug, Clone)]
pub struct Has {
    /// Its id, and its name.
    pub machine: String,
    pub name: String,
    pub plan: Plan,
    /// Unix milliseconds.
    pub next: Option<i64>,
    pub latest: Option<Latest>,
}

/// How it went the last time.
#[derive(Debug, Clone)]
pub struct Latest {
    /// The run's id, the same on every machine.
    pub run: String,
    /// Unix milliseconds.
    pub at: i64,
    pub outcome: Outcome,
}

impl Has {
    fn read(machine: &Machine, raw: &Value) -> Option<Self> {
        let text = |name: &str, otherwise: &str| raw[name].as_str().unwrap_or(otherwise).to_owned();
        let latest = history::outcome(machine, &raw["latest"]).map(|outcome| Latest {
            run: raw["latest"]["id"].as_str().unwrap_or_default().to_owned(),
            at: outcome.started.or(raw["latest"]["sent"].as_i64()).unwrap_or(0),
            outcome,
        });
        let plan = Plan {
            id: Some(raw["id"].as_str()?.to_owned()),
            name: text("name", "Script"),
            language: raw["language"].as_str().map(str::to_owned),
            minutes: raw["minutes"].as_u64().and_then(|minutes| u32::try_from(minutes).ok()).unwrap_or(MINUTES),
            account: text("account", "user"),
            when: When::read(&raw["when"])?,
            catch_up: raw["catch_up"] == true,
            paused: raw["paused"] == true,
            script: Text::From(machine.id.clone()),
            machines: Vec::new(),
            drop: Vec::new(),
        };
        Some(Self {
            machine: machine.id.clone(),
            name: machine.name.clone(),
            plan,
            next: raw["next"].as_i64(),
            latest,
        })
    }

    pub fn next(&self, now: i64) -> String {
        match self.next {
            _ if self.plan.paused => "paused".into(),
            Some(next) => times::shown(next / 1000, now),
            None => String::new(),
        }
    }

    pub fn last(&self, now: i64) -> String {
        let latest = self.latest.as_ref().map(|last| format!("{}, {}", last.outcome.title(), times::shown(last.at / 1000, now)));
        latest.unwrap_or_else(|| "hasn't run yet".into())
    }
}

/// Where a schedule's script is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Text {
    Is(String),
    /// On this machine, by its id.
    From(String),
}

/// What a schedule is to be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// None for a new one.
    pub id: Option<String>,
    pub name: String,
    /// What all of its machines run, if it's not said.
    pub language: Option<String>,
    pub minutes: u32,
    pub account: String,
    pub when: When,
    /// A turn that's missed while the machine is off runs once it's back.
    pub catch_up: bool,
    pub paused: bool,
    pub script: Text,
    /// Those it's for, by their ids, and those that lose it.
    pub machines: Vec<String>,
    pub drop: Vec<String>,
}

impl Plan {
    pub fn new(name: String, script: String, machines: Vec<String>) -> Self {
        Self {
            id: None,
            name,
            language: None,
            minutes: MINUTES,
            account: "user".into(),
            when: When::default(),
            catch_up: true,
            paused: false,
            script: Text::Is(script),
            machines,
            drop: Vec::new(),
        }
    }

    /// "shell, as system, for 10 minutes at most".
    pub fn terms(&self) -> String {
        let language = self.language.as_deref().map(|language| clean(language_name(language)));
        let account = match self.account.as_str() {
            "user" => None,
            account => Some(format!("as {}", clean(account.strip_prefix("account:").unwrap_or(account)))),
        };
        let minutes = if self.minutes == 1 { "for a minute at most".into() } else { format!("for {} minutes at most", self.minutes) };
        [language, account, Some(minutes)].into_iter().flatten().collect::<Vec<_>>().join(", ")
    }

    pub fn missed(&self) -> &'static str {
        if self.catch_up { "If a machine is off then, it runs once that's back." } else { "If a machine is off then, that turn is left out." }
    }

    /// Everything but where it is, to tell two machines' apart.
    fn is_as(&self, other: &Self) -> bool {
        let same = |one: &Self| Self { script: Text::From(String::new()), ..one.clone() };
        same(self) == same(other)
    }
}

/// The same schedule on its machines.
#[derive(Debug, Clone)]
pub struct Group {
    pub id: String,
    pub has: Vec<Has>,
}

impl Group {
    /// As the first of them has it.
    pub fn plan(&self) -> &Plan {
        &self.has[0].plan
    }

    /// The same, to change it on all of them.
    pub fn to_change(&self) -> Plan {
        Plan { machines: self.machines(), ..self.plan().clone() }
    }

    pub fn machines(&self) -> Vec<String> {
        self.has.iter().map(|has| has.machine.clone()).collect()
    }

    pub fn short(&self) -> String {
        clean(&self.id.chars().take(8).collect::<String>())
    }

    pub fn is_paused(&self) -> bool {
        self.has.iter().any(|has| has.plan.paused)
    }

    pub fn differs(&self, has: &Has) -> bool {
        !has.plan.is_as(self.plan())
    }

    pub fn on(&self) -> String {
        match &self.has[..] {
            [one] => clean(&one.name),
            [one, other] => format!("{}, {}", clean(&one.name), clean(&other.name)),
            all => count(all.len()),
        }
    }

    pub fn next(&self, now: i64) -> String {
        let soonest = self.has.iter().filter(|has| has.next.is_some()).min_by_key(|has| has.next);
        soonest.or(self.has.first()).map_or_else(String::new, |has| has.next(now))
    }

    pub fn last(&self) -> String {
        let ran: Vec<_> = self.has.iter().filter_map(|has| Some(has.latest.as_ref()?.outcome.clone())).collect();
        match &ran[..] {
            [] => String::new(),
            [one] => one.title(),
            all => summary(all),
        }
    }

    /// Its newest run, for what it printed. Machines of which one was off may
    /// not have had the same.
    pub fn newest(&self) -> Option<&Latest> {
        self.has.iter().filter_map(|has| has.latest.as_ref()).max_by_key(|last| last.at)
    }

    fn to_json(&self) -> Value {
        let plan = self.plan();
        let machine = |has: &Has| {
            let latest = has.latest.as_ref().map(|Latest { run, at, outcome }| {
                json!({ "run": run, "at": at, "state": outcome.phase.name(), "code": outcome.code, "message": outcome.message })
            });
            json!({ "id": has.machine, "machine": has.name, "paused": has.plan.paused, "next": has.next, "latest": latest, "differs": self.differs(has) })
        };
        json!({
            "schedule": self.id, "name": plan.name, "language": plan.language, "minutes": plan.minutes, "account": plan.account,
            "when": plan.when.to_json(), "missedRuns": plan.catch_up, "machines": self.has.iter().map(machine).collect::<Value>(),
        })
    }
}

/// What the machines that are on have, and which are off.
#[derive(Debug, Clone, Default)]
pub struct All {
    pub groups: Vec<Group>,
    pub off: Vec<String>,
    /// Those that are on but didn't say, with why.
    pub silent: Vec<String>,
}

pub fn may_schedule(machine: &Machine) -> bool {
    !machine.single_view && machine.fleet.is_some() && machine.permissions.has(may::SCRIPTS_SCHEDULE) && machine.permissions.has_as_any(may::SCRIPTS)
}

async fn ask(link: &mut Link, id: &str, questions: Vec<(&Machine, Vec<Line>)>) -> Result<Vec<(Outcome, Vec<Value>)>, String> {
    if questions.is_empty() {
        return Ok(Vec::new());
    }
    let followed = Driver::new(link, Runner::asking(id, questions, Instant::now()), Until::Left, Vec::new()).follow(false, false).await?;
    if followed.left { Err("it was interrupted: some machines may have been told".into()) } else { Ok(followed.runner.answers()) }
}

pub async fn look(link: &mut Link) -> Result<All, String> {
    link.ready().await?;
    let machines: Vec<Machine> = link.machines.iter().filter(|machine| may_schedule(machine)).cloned().collect();
    let off = machines.iter().filter(|machine| !machine.online).map(|machine| clean(&machine.name)).collect();
    let on: Vec<&Machine> = machines.iter().filter(|machine| history::may_ask(machine)).collect();
    let question = |machine| (machine, vec![(op::SCHEDULES, json!({ "id": ALL }), Vec::new())]);
    let told = ask(link, ALL, on.into_iter().map(question).collect()).await?;
    let silent = told.iter().filter_map(|(said, _)| Some(format!("{}: {}", clean(&said.machine), clean(said.message.as_ref()?)))).collect();
    Ok(All { groups: grouped(&machines, &told), off, silent })
}

/// The same for a command, which says at once who didn't answer.
async fn all_of(link: &mut Link) -> Result<All, String> {
    let all = look(link).await?;
    all.silent.iter().for_each(|one| eprintln!("{one}"));
    Ok(all)
}

fn grouped(machines: &[Machine], told: &[(Outcome, Vec<Value>)]) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for (said, schedules) in told {
        let Some(machine) = machines.iter().find(|machine| machine.id == said.id) else { continue };
        for has in schedules.iter().filter_map(|raw| Has::read(machine, raw)) {
            let id = has.plan.id.clone().unwrap_or_default();
            match groups.iter_mut().find(|group| group.id == id) {
                Some(group) => group.has.push(has),
                None => groups.push(Group { id, has: vec![has] }),
            }
        }
    }
    for group in &mut groups {
        group.has.sort_by_key(|has| has.name.to_lowercase());
    }
    groups.sort_by_key(|group| (group.plan().name.to_lowercase(), group.id.clone()));
    groups
}

/// By its name, or the start of its id.
fn find<'a>(all: &'a All, wanted: &str) -> Result<&'a Group, String> {
    let name = wanted.trim().to_lowercase();
    let mut found: Vec<_> = all.groups.iter().filter(|group| group.plan().name.to_lowercase() == name).collect();
    if found.is_empty() {
        found = all.groups.iter().filter(|group| !name.is_empty() && group.id.starts_with(&name)).collect();
    }
    match found[..] {
        [one] => Ok(one),
        [] => {
            let off = if all.off.is_empty() { String::new() } else { format!(", and {} {} off", listed(&all.off), if all.off.len() == 1 { "is" } else { "are" }) };
            Err(format!("no machine that's on has a schedule called {wanted}{off}: `hawk schedules` lists them"))
        }
        _ => {
            let list: String = found.iter().map(|group| format!("\n  {}  {}, on {}", group.short(), group.plan().when.words(), group.on())).collect();
            Err(format!("several schedules are called that. Say which by its id:{list}"))
        }
    }
}

/// A schedule's script, from a machine that has it.
async fn script_of(link: &mut Link, id: &str, machine: &str) -> Result<String, String> {
    let machine = link.machine(machine).cloned().ok_or("the machine that has its script is gone")?;
    let told = ask(link, id, vec![(&machine, vec![(op::SCRIPT, json!({ "id": id }), Vec::new())])]).await?;
    match told.into_iter().next() {
        Some((Outcome { message: Some(why), .. }, _)) => Err(format!("{}: {}", clean(&machine.name), clean(&why))),
        Some((said, _)) => String::from_utf8(said.output).map_err(|_| "its script isn't text".into()),
        None => Err("no machine has its script".into()),
    }
}

/// Why a machine can't be given any.
pub fn closed(machine: &Machine) -> Option<String> {
    if machine.single_view {
        Some("it was shared with you for one visit".into())
    } else if machine.fleet.is_some() && !may_schedule(machine) {
        Some("you may not schedule scripts on it".into())
    } else if !machine.online {
        Some("it's offline: it has to be on to be given a schedule, and runs it by itself from then on".into())
    } else {
        run::kinds(machine, None).err()
    }
}

/// Why a machine can't be given one like this.
pub fn unable(machine: &Machine, language: &str, account: &str) -> Option<String> {
    let has = |as_whom: &str| machine.permissions.has(&format!("{}@{as_whom}", may::SCRIPTS));
    if let Some(why) = closed(machine) {
        Some(why)
    } else if account.starts_with("account:") && !has(account) && has("password") {
        Some("it takes that account's password each time, so it can't run by itself".into())
    } else {
        run::unable(machine, run::kinds(machine, None), language, account)
    }
}

/// How it went on one machine.
pub struct Told {
    pub machine: String,
    pub done: Result<String, String>,
}

fn told(all: Vec<(Outcome, Vec<Value>)>, machines: &[Machine]) -> Vec<Told> {
    let now = crate::now();
    let one = |(said, list): (Outcome, Vec<Value>)| {
        let machine = machines.iter().find(|machine| machine.id == said.id);
        let has = list.first().and_then(|raw| Has::read(machine?, raw));
        let done = match (said.message, has) {
            (Some(why), _) => Err(clean(&why)),
            (None, Some(has)) if has.plan.paused => Ok("paused".into()),
            (None, Some(has)) => Ok(format!("next {}", has.next(now))),
            (None, None) => Ok("removed".into()),
        };
        Told { machine: clean(&said.machine), done }
    };
    all.into_iter().map(one).collect()
}

/// Gives it to its machines, and takes it from the others.
pub async fn save(link: &mut Link, plan: &Plan) -> Result<Vec<Told>, String> {
    link.ready().await?;
    let id = plan.id.clone().unwrap_or_else(|| random::<10>().iter().map(|byte| format!("{byte:02x}")).collect());
    let script = match &plan.script {
        Text::Is(script) => script.clone(),
        Text::From(machine) => script_of(link, &id, machine).await?,
    };
    run::fits(&script)?;
    let machines = link.machines.clone();
    let those = |ids: &[String]| machines.iter().filter(|machine| ids.contains(&machine.id)).collect::<Vec<_>>();
    let (wanted, gone) = (those(&plan.machines), those(&plan.drop));
    let language = match &plan.language {
        Some(language) => language.clone(),
        None => run::guessed(wanted.iter().map(|machine| machine.scripts.as_slice()))?.to_owned(),
    };
    let script = run::lines_for(&language, script);
    let keeps = run::keeps_copies(&link.api).await?;
    let (mut done, mut questions) = (Vec::new(), Vec::new());
    for machine in wanted {
        if let Some(why) = unable(machine, &language, &plan.account) {
            done.push(Told { machine: clean(&machine.name), done: Err(why) });
            continue;
        }
        let mut header = json!({
            "id": id, "name": plan.name, "language": language, "minutes": plan.minutes, "account": plan.account,
            "when": plan.when.to_json(), "catch_up": plan.catch_up, "paused": plan.paused, "length": script.len(),
        });
        if keeps {
            header["copy"] = json!(Handed::new(&link.identity, &machine.id));
        }
        questions.push((machine, in_parts(op::SCHEDULE, header, &script)));
    }
    questions.extend(gone.into_iter().map(|machine| (machine, vec![(op::UNSCHEDULE, json!({ "id": id }), Vec::new())])));
    done.extend(told(ask(link, &id, questions).await?, &machines));
    Ok(done)
}

/// The same of all of these machines.
async fn tell(link: &mut Link, id: &str, to: &[String], line: Line) -> Result<Vec<Told>, String> {
    let machines = link.machines.clone();
    let questions = machines.iter().filter(|machine| to.contains(&machine.id)).map(|machine| (machine, vec![line.clone()]));
    Ok(told(ask(link, id, questions.collect()).await?, &machines))
}

async fn pause(link: &mut Link, id: &str, paused: bool, machines: &[String]) -> Result<Vec<Told>, String> {
    tell(link, id, machines, (op::PAUSE, json!({ "id": id, "paused": paused }), Vec::new())).await
}

async fn remove(link: &mut Link, id: &str, machines: &[String]) -> Result<Vec<Told>, String> {
    tell(link, id, machines, (op::UNSCHEDULE, json!({ "id": id }), Vec::new())).await
}

/// What the screen has done, after which it's looked at again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    Look,
    Save(Box<Plan>),
    Pause { id: String, paused: bool, machines: Vec<String> },
    Remove { id: String, machines: Vec<String> },
}

pub async fn act(link: &mut Link, act: Act) -> Result<(Option<String>, All), String> {
    let (done, did) = match &act {
        Act::Look => (Vec::new(), None),
        Act::Save(plan) => (save(link, plan).await?, Some("Saved.")),
        Act::Pause { id, paused, machines } => {
            (pause(link, id, *paused, machines).await?, Some(if *paused { "Paused: it doesn't run until you resume it." } else { "It runs again." }))
        }
        Act::Remove { id, machines } => (remove(link, id, machines).await?, Some("Removed.")),
    };
    let problems: Vec<_> = done.iter().filter_map(|told| Some(format!("{}: {}", told.machine, told.done.as_ref().err()?))).collect();
    let note = match &problems[..] {
        [] => did.map(str::to_owned),
        [one] => Some(one.clone()),
        [one, others @ ..] => Some(format!("{one} (and {} more like that)", others.len())),
    };
    if let (Act::Save(_), Some(why), true) = (&act, &note, done.iter().all(|told| told.done.is_err())) {
        // Nobody has it, so there's nothing to look at, and it can be tried again.
        return Err(why.clone());
    }
    // Having done it counts, whether or not it can be seen right after.
    Ok((note, look(link).await?))
}

/// `hawk schedule`.
#[derive(clap::Subcommand)]
pub enum Task {
    /// Have a script run by itself on one machine, or many
    ///
    /// The machines keep it and run it by their own clocks, also while you're signed out or the relay is down.
    New(Box<New>),
    /// Show one: when it runs, how it went last on each machine, and its script
    Show {
        /// Its name, or its id as `hawk schedules` lists it
        schedule: String,
        /// For programs to read
        #[arg(long)]
        json: bool,
    },
    /// Change when it runs, its script or its machines
    Change(Box<Change>),
    /// Keep it, but don't run it
    Pause {
        /// Its name, or its id
        schedule: String,
    },
    /// Run one again that was paused
    Resume {
        /// Its name, or its id
        schedule: String,
    },
    /// Remove it from its machines
    Remove {
        /// Its name, or its id
        schedule: String,
        /// Don't ask first
        #[arg(short, long)]
        yes: bool,
    },
}

#[derive(clap::Args)]
pub struct New {
    #[command(flatten)]
    chosen: Chosen,
    /// How often: day, weekday, mon,thu, month, hour, or 2h, 3h, 4h, 6h, 8h or 12h
    #[arg(long)]
    every: String,
    /// When, by each machine's own clock; for every few hours, the minute, like :30 [default: 03:00, or :00]
    #[arg(long, value_name = "TIME")]
    at: Option<String>,
    /// For every month: on which day, or the last if it's shorter [default: 1]
    #[arg(long, value_parser = clap::value_parser!(i8).range(1..=31))]
    day: Option<i8>,
    /// What to call it, instead of the script's name
    #[arg(long)]
    name: Option<String>,
    /// Leave out a turn that comes while the machine is off, instead of running it once it's back
    #[arg(long)]
    skip_missed: bool,
}

#[derive(clap::Args)]
pub struct Change {
    /// Its name, or its id
    schedule: String,
    /// How often, as for a new one
    #[arg(long)]
    every: Option<String>,
    /// When, by each machine's own clock
    #[arg(long, value_name = "TIME")]
    at: Option<String>,
    /// For every month: on which day
    #[arg(long, value_parser = clap::value_parser!(i8).range(1..=31))]
    day: Option<i8>,
    /// Another name for it
    #[arg(long)]
    name: Option<String>,
    /// This file instead of its script ("-" reads it from stdin)
    #[arg(long, value_name = "FILE")]
    script: Option<String>,
    /// As whom: user (whoever is signed in there), system, or an account's name
    #[arg(long = "as", value_name = "ACCOUNT")]
    account: Option<String>,
    /// How long it may take on each
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..=1440))]
    minutes: Option<u32>,
    /// A turn that comes while the machine is off: run it once it's back, or skip it
    #[arg(long, value_parser = ["run", "skip"])]
    missed: Option<String>,
    /// This machine too
    #[arg(long, value_name = "MACHINE")]
    add: Vec<String>,
    /// Not this machine any more
    #[arg(long, value_name = "MACHINE")]
    drop: Vec<String>,
}

/// What's said of when it runs, over what it was.
fn when(before: When, often: Option<&str>, at: Option<&str>, day: Option<i8>) -> Result<When, String> {
    let often = often.map(|often| every(often, day)).transpose()?;
    let (was_hourly, mut when) = (matches!(before.every, Every::Hours(_)), before);
    when.every = match (often, day) {
        (Some(often), _) => often,
        (None, Some(day)) if matches!(when.every, Every::Month(_)) => Every::Month(day),
        (None, _) => when.every,
    };
    if day.is_some() && !matches!(when.every, Every::Month(_)) {
        return Err("--day goes with --every month".into());
    }
    let hourly = matches!(when.every, Every::Hours(_));
    if let Some(at) = at {
        (when.hour, when.minute) = time(at, &when.every)?;
    } else if hourly != was_hourly {
        (when.hour, when.minute) = (if hourly { 0 } else { 3 }, 0);
    }
    Ok(when)
}

/// How it went, and whether it did everywhere.
fn tell_all(all: &[Told]) -> ExitCode {
    for Told { machine, done } in all {
        eprintln!("{machine}: {}", done.as_ref().unwrap_or_else(|why| why));
    }
    if all.iter().all(|told| told.done.is_ok()) { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

/// `hawk schedules`.
pub async fn list(link: &mut Link, as_json: bool) -> Result<ExitCode, String> {
    let all = all_of(link).await?;
    if as_json {
        crate::print(&format!("{:#}\n", all.groups.iter().map(Group::to_json).collect::<Value>()));
        return Ok(ExitCode::SUCCESS);
    }
    if all.groups.is_empty() {
        eprintln!("None of the machines that are on has a schedule: `hawk schedule new` makes one.");
    } else {
        let now = crate::now();
        let mut rows = vec![["SCHEDULE", "NAME", "WHEN", "MACHINES", "NEXT", "LAST"].map(str::to_owned).to_vec()];
        rows.extend(all.groups.iter().map(|group| {
            vec![group.short(), clean(&group.plan().name), group.plan().when.words(), group.on(), group.next(now), group.last()]
        }));
        crate::print(&columns(&rows));
    }
    if !all.off.is_empty() {
        eprintln!("Off now, so what they have isn't here: {}.", listed(&all.off));
    }
    Ok(ExitCode::SUCCESS)
}

pub async fn one(link: &mut Link, task: Task) -> Result<ExitCode, String> {
    match task {
        Task::New(wanted) => new(link, *wanted).await,
        Task::Show { schedule, json } => show(link, &schedule, json).await,
        Task::Change(wanted) => change(link, *wanted).await,
        Task::Pause { schedule } => paused(link, &schedule, true).await,
        Task::Resume { schedule } => paused(link, &schedule, false).await,
        Task::Remove { schedule, yes } => {
            let all = all_of(link).await?;
            let group = find(&all, &schedule)?;
            sure(&format!("Remove {} from {}?", clean(&group.plan().name), group.on()), yes).await?;
            Ok(tell_all(&remove(link, &group.id, &group.machines()).await?))
        }
    }
}

async fn paused(link: &mut Link, schedule: &str, paused: bool) -> Result<ExitCode, String> {
    let all = all_of(link).await?;
    let group = find(&all, schedule)?;
    Ok(tell_all(&pause(link, &group.id, paused, &group.machines()).await?))
}

async fn new(link: &mut Link, mut wanted: New) -> Result<ExitCode, String> {
    let when = when(When::default(), Some(&wanted.every), wanted.at.as_deref(), wanted.day)?;
    let chosen = &mut wanted.chosen;
    let script = run::script(chosen, &link.api, &link.identity).await?;
    link.ready().await?;
    let machines = link.machines.clone();
    let targets = chosen.targets(&machines)?;
    let language = match chosen.language.clone().or(script.language) {
        Some(language) => language,
        None => run::guessed(targets.iter().map(|machine| machine.scripts.as_slice()))?.to_owned(),
    };
    let account = chosen.account(script.account);
    let able: Vec<_> = targets.iter().copied().filter(|machine| unable(machine, &language, &account).is_none()).collect();
    if !run::sure_of(chosen, "Schedule", &script.name, &able).await? {
        return Ok(ExitCode::FAILURE);
    }
    let plan = Plan {
        language: Some(language),
        minutes: chosen.minutes.or(script.minutes).unwrap_or(MINUTES),
        account,
        when,
        catch_up: !wanted.skip_missed,
        ..Plan::new(wanted.name.unwrap_or(script.name), script.text, targets.iter().map(|machine| machine.id.clone()).collect())
    };
    eprintln!("{}: {}, by each machine's own clock.", clean(&plan.name), plan.when.words());
    Ok(tell_all(&save(link, &plan).await?))
}

async fn change(link: &mut Link, wanted: Change) -> Result<ExitCode, String> {
    let script = wanted.script.as_deref().map(run::from_file).transpose()?;
    let all = all_of(link).await?;
    let group = find(&all, &wanted.schedule)?;
    let before = group.to_change();
    let mut plan = before.clone();
    plan.when = when(plan.when, wanted.every.as_deref(), wanted.at.as_deref(), wanted.day)?;
    plan.name = wanted.name.unwrap_or(plan.name);
    plan.minutes = wanted.minutes.unwrap_or(plan.minutes);
    plan.account = wanted.account.as_deref().map_or(plan.account, crate::shell::account);
    plan.catch_up = wanted.missed.map_or(plan.catch_up, |missed| missed == "run");
    if let Some(script) = script {
        plan.language = script.language.or(plan.language);
        plan.script = Text::Is(script.text);
    }
    for name in &wanted.add {
        let machine = &machine_called(&link.machines, name)?.id;
        if !plan.machines.contains(machine) {
            plan.machines.push(machine.clone());
        }
    }
    for name in &wanted.drop {
        let machine = machine_called(&link.machines, name)?;
        if !plan.machines.contains(&machine.id) {
            return Err(format!("{} doesn't have it", clean(&machine.name)));
        }
        plan.machines.retain(|id| *id != machine.id);
        plan.drop.push(machine.id.clone());
    }
    if plan.machines.is_empty() {
        return Err("no machine would have it any more: `hawk schedule remove` removes it".into());
    }
    if plan == before && group.has.iter().all(|has| !group.differs(has)) {
        return Err("nothing is different: `hawk schedule change --help` has what can be".into());
    }
    eprintln!("{}: {}, by each machine's own clock.", clean(&plan.name), plan.when.words());
    Ok(tell_all(&save(link, &plan).await?))
}

pub async fn show(link: &mut Link, schedule: &str, as_json: bool) -> Result<ExitCode, String> {
    let all = all_of(link).await?;
    let group = find(&all, schedule)?;
    let script = script_of(link, &group.id, &group.has[0].machine).await?;
    if as_json {
        let mut shown = group.to_json();
        shown["script"] = json!(script);
        crate::print(&format!("{shown:#}\n"));
        return Ok(ExitCode::SUCCESS);
    }
    let (plan, now) = (group.plan(), crate::now());
    let mut rows = vec![["MACHINE", "NEXT", "LAST"].map(str::to_owned).to_vec()];
    rows.extend(group.has.iter().map(|has| {
        let differs = if group.differs(has) { format!(", and differs: {}", has.plan.when.words()) } else { String::new() };
        vec![clean(&has.name), has.next(now), has.last(now) + &differs]
    }));
    let script: String = script.lines().map(|line| format!("{}\n", clean(&line.replace('\t', "    ")))).collect();
    crate::print(&format!("{}\n{}\n{}. {}\n\n{}\n{script}", clean(&plan.name), plan.when.words(), plan.terms(), plan.missed(), columns(&rows)));
    if let Some(Latest { run, .. }) = group.newest() {
        eprintln!("`hawk runs show {}` has what it printed the last time.", clean(run));
    }
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::machines::tests::machine;

    fn said(name: &str, id: &str, more: Value) -> (Outcome, Vec<Value>) {
        let mut raw = json!({
            "id": id, "name": "Backup", "language": "shell", "minutes": 5, "account": "system", "catch_up": true, "paused": false,
            "when": { "every": "days", "days": [1, 2, 3, 4, 5], "hour": 4, "minute": 5 }, "next": 20_000_000,
            "latest": { "id": "a-1", "state": "done", "code": 0, "sent": 7_000_000, "schedule": id },
        });
        raw.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        (Outcome::new(&machine(name, true), crate::results::Phase::Done), vec![raw])
    }

    /// One on two machines, and another.
    pub fn some() -> All {
        let machines = ["web", "db"].map(|name| machine(name, true));
        let failed = json!({ "latest": { "id": "a-1", "state": "done", "code": 2, "sent": 7_000_000 } });
        let monthly = json!({ "name": "Archive", "when": { "every": "month", "day": 31, "hour": 12 }, "paused": true, "latest": null });
        let told = [said("web", "aaaa1", json!({})), said("db", "aaaa1", failed), said("db", "bbbb2", monthly)];
        All { groups: grouped(&machines, &told), off: vec!["nas".into()], silent: Vec::new() }
    }

    #[test]
    fn when_it_runs_in_words() {
        let on = |every, hour, minute| When { every, hour, minute }.words();
        let days = |days: &[i8]| Every::Days(days.iter().copied().collect());
        assert_eq!(When::default().words(), "Every day at 03:00");
        assert_eq!(on(days(&[5, 1, 2, 3, 4]), 3, 5), "Monday to Friday at 03:05");
        assert_eq!(on(days(&[7, 3]), 3, 0), "Wed, Sun at 03:00");
        assert_eq!(on(Every::Hours(1), 0, 30), "Every hour, at :30");
        assert_eq!(on(Every::Hours(6), 0, 0), "Every 6 hours, from 00:00");
        assert_eq!(on(Every::Month(1), 3, 0), "On day 1 of the month at 03:00");
        assert_eq!(on(Every::Month(31), 3, 0), "On day 31 of the month, or its last, at 03:00");
    }

    #[test]
    fn when_it_runs_as_typed() {
        let typed = |often: &str, at: Option<&str>, day| when(When::default(), Some(often), at, day).map(|when| when.words());
        assert_eq!(typed("day", None, None).unwrap(), "Every day at 03:00");
        assert_eq!(typed("weekday", Some("7:30"), None).unwrap(), "Monday to Friday at 07:30");
        assert_eq!(typed("Thursday,mon", Some("23:59"), None).unwrap(), "Mon, Thu at 23:59");
        assert_eq!(typed("6h", Some(":15"), None).unwrap(), "Every 6 hours, from 00:15");
        assert_eq!(typed("hour", None, None).unwrap(), "Every hour, at :00");
        assert_eq!(typed("month", Some("00:00"), Some(31)).unwrap(), "On day 31 of the month, or its last, at 00:00");
        for (often, at, day) in [("5h", None, None), ("blue moon", None, None), ("", None, None), ("mon,", None, None), ("day", Some("24:00"), None),
            ("day", Some("3"), None), ("2h", Some("03:30"), None), ("day", Some("03:0"), None), ("day", None, Some(2)), ("é", None, None)] {
            assert!(typed(often, at, day).is_err(), "{often} {at:?} {day:?}");
        }
        // Over what it was.
        let monthly = when(When::default(), Some("month"), Some("12:30"), None).unwrap();
        assert_eq!(when(monthly.clone(), None, None, Some(9)).unwrap().words(), "On day 9 of the month at 12:30");
        assert_eq!(when(monthly.clone(), Some("day"), None, None).unwrap().words(), "Every day at 12:30");
        assert_eq!(when(monthly, Some("2h"), None, None).unwrap().words(), "Every 2 hours, from 00:00");
        for every in ["day", "mon", "month", "4h"] {
            let when = when(When::default(), Some(every), None, None).unwrap();
            assert_eq!(When::read(&when.to_json()), Some(when));
        }
        assert_eq!(When::read(&json!({ "every": "blue moon" })), None);
    }

    #[test]
    fn the_same_one_on_several_machines() {
        let all = some();
        let [archive, backup] = &all.groups[..] else { panic!("{all:?}") };
        assert_eq!((backup.on().as_str(), backup.last().as_str()), ("db, web", "1 failed, 1 done"));
        assert_eq!((archive.next(0).as_str(), archive.last().as_str(), archive.is_paused()), ("paused", "", true));
        assert_eq!(backup.plan().terms(), "shell, as system, for 5 minutes at most");
        assert_eq!(backup.plan().when.words(), "Monday to Friday at 04:05");
        assert!(backup.has.iter().all(|has| !backup.differs(has)));
        let mut other = backup.clone();
        other.has[1].plan.minutes = 6;
        assert!(other.differs(&other.has[1]));

        assert_eq!(find(&all, "backup").unwrap().id, "aaaa1");
        assert_eq!(find(&all, "bb").unwrap().plan().name, "Archive");
        assert!(find(&all, "nothing").unwrap_err().contains("nas is off"));
        let twice = All { groups: [all.groups.clone(), all.groups.clone()].concat(), ..All::default() };
        assert!(find(&twice, "Backup").unwrap_err().contains("several"));
    }

    #[test]
    fn why_a_machine_cant_have_it() {
        use hawk_client::fleet::Permissions;
        let has = |may: &str, online| {
            let mut pc = machine("PC", online);
            (pc.scripts, pc.permissions) = (vec!["shell".into()], Permissions::read(may).unwrap());
            pc
        };
        let every = "scripts.run@user,scripts.run@password,scripts.schedule";
        assert_eq!(unable(&has(every, true), "shell", "user"), None);
        assert!(unable(&has(every, false), "shell", "user").unwrap().contains("has to be on"));
        assert!(unable(&has("scripts.run@user", true), "shell", "user").unwrap().contains("may not schedule"));
        assert!(unable(&has(every, true), "shell", "account:kim").unwrap().contains("password each time"));
        assert!(unable(&has(every, true), "cmd", "user").unwrap().contains("Command Prompt"));
    }
}
