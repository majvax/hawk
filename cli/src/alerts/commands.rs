//! The same as plain commands: `hawk alerts`, `hawk alert`, `hawk ways` and
//! `hawk way`. What's saved, and how, is the page's.

use std::io::IsTerminal;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

use clap::{Args, Subcommand, ValueEnum};
use hawk_client::api::Api;
use hawk_client::may;
use hawk_client::session::Request;
use serde_json::{Value, json};

use super::{Alerts, Ask, FIELDS, Kept, MOST_MINUTES, MOST_SECONDS, Offline, Rule, WAY_KINDS, Way, WayKind, Ways, ask, on_off, there, value, way_label};
use crate::account;
use crate::groups::{columns, sure};
use crate::link::Link;
use crate::machine::{Look, Open, PATIENCE, closed, named};
use crate::machines::clean;
use crate::printed;
use crate::run;
use crate::times;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum About {
    /// It lost its connection, or is off. This can be changed while it is
    Offline,
    Cpu,
    Memory,
    /// A drive has little room left
    Disk,
    /// Of its processor or a graphics card
    Temperature,
    /// Whether to say when one of these is over, but for offline, which has --back
    BackToNormal,
    /// The ways that only hear that the machine needs attention, not why
    WithoutDetails,
}

impl About {
    /// In the order of the rules.
    const RULES: [Self; 4] = [Self::Cpu, Self::Memory, Self::Disk, Self::Temperature];

    fn name(self) -> String {
        self.to_possible_value().map(|one| one.get_name().to_owned()).unwrap_or_default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Switch {
    On,
    Off,
}

#[derive(Args)]
pub struct Set {
    /// The machine's name, or the start of it
    machine: String,
    /// What it's about
    #[arg(value_enum)]
    about: About,
    /// The limit, in percent, or in °C for the temperature
    #[arg(long, value_name = "LIMIT", value_parser = limit)]
    over: Option<f64>,
    /// The same for a disk: how many percent of it are free
    #[arg(long, value_name = "LIMIT", value_parser = limit)]
    under: Option<f64>,
    /// For how long before it's told, like 30s, 5m or 2h
    #[arg(long = "for", value_name = "TIME", value_parser = time)]
    lasts: Option<u32>,
    /// A way to be told by, as `hawk ways` lists them. It can be there several times
    #[arg(long, value_name = "WAY")]
    tell: Vec<String>,
    /// A way not to be told by any more
    #[arg(long, value_name = "WAY")]
    dont_tell: Vec<String>,
    /// For offline: whether to say when it's back, too
    #[arg(long, value_enum)]
    back: Option<Switch>,
    /// Turn it on. A limit, a time or a way does that too
    #[arg(long, conflicts_with = "off")]
    on: bool,
    /// Turn it off, and keep the rest for later
    #[arg(long)]
    off: bool,
}

#[derive(Subcommand)]
pub enum Task {
    /// Add a way to be told
    Add {
        /// A phone adds itself, in Hawk's app
        #[arg(value_parser = WAY_KINDS.map(|kind| kind.name))]
        kind: String,
        /// Its address, or its number with the country. Asked for, or read from stdin, if it isn't here
        address: Option<String>,
        /// What you call it
        #[arg(long)]
        name: Option<String>,
    },
    /// Type in the code that was sent to a number
    Confirm {
        /// Its name, or the start of it
        way: String,
        code: String,
    },
    /// Send a test by it
    Test {
        /// Its name, or the start of it
        way: String,
    },
    /// Remove it, for all machines
    Remove {
        /// Its name, or the start of it
        way: String,
        /// Without asking
        #[arg(long)]
        yes: bool,
    },
}

fn limit(text: &str) -> Result<f64, String> {
    text.trim_end_matches('%').parse().map_err(|_| "it's a number, like 90".into())
}

fn time(text: &str) -> Result<u32, String> {
    let read = || {
        let (number, each) = [("s", 1), ("m", 60), ("h", 3600)].into_iter().find_map(|(unit, each)| Some((text.strip_suffix(unit)?, each)))?;
        number.parse::<u32>().ok()?.checked_mul(each)
    };
    read().ok_or_else(|| "it's like 30s, 5m or 2h".into())
}

/// By its name, its id, or the start of its name if no other has it.
fn called<'a>(ways: &'a Ways, name: &str) -> Result<&'a Way, String> {
    let wanted = name.trim().to_lowercase();
    let those = |test: &dyn Fn(&Way) -> bool| ways.ways.iter().filter(|way| test(way)).collect::<Vec<_>>();
    let exact = those(&|way| way.id == name || way.name.to_lowercase() == wanted);
    let found = if exact.is_empty() { those(&|way| way.name.to_lowercase().starts_with(&wanted)) } else { exact };
    match found[..] {
        [one] => Ok(one),
        [] => Err(format!("there's no way called {name}: `hawk ways` lists them")),
        _ => {
            let list: String = found.iter().map(|way| format!("\n  {}  {}  {}", way.id, clean(&way.name), about(way))).collect();
            Err(format!("{} ways are called that. Say which by its id:{list}", found.len()))
        }
    }
}

fn about(way: &Way) -> String {
    [Some(way_label(&way.kind)), way.host.as_deref().map(clean)].into_iter().flatten().collect::<Vec<_>>().join(", ")
}

// ---- a machine's ------------------------------------------------------------

fn to_json(alerts: &Alerts) -> Value {
    // Whose ways those are is the owner's business: not known isn't nobody.
    let names = |ids: &[String]| alerts.ways.as_ref().map(|_| ids.iter().filter_map(|id| alerts.name_of(id)).collect::<Vec<_>>());
    let mut all = json!({
        "offline": alerts.had.offline.as_ref().map(|rule| {
            json!({ "on": rule.enabled, "seconds": rule.seconds, "tells": names(&rule.tell), "back": rule.over })
        }),
        "backToNormal": alerts.had.rules.as_ref().map(|rules| rules.over),
        "withoutDetails": alerts.had.rules.as_ref().and_then(|rules| names(&rules.discreet)),
        "happened": alerts.had.rules.as_ref().map(|_| {
            alerts.log.iter().map(|entry| json!({ "at": entry.t / 1000, "message": entry.message })).collect::<Value>()
        }),
    });
    for (at, about) in About::RULES.into_iter().enumerate() {
        all[about.name()] = alerts.had.rules.as_ref().map_or(Value::Null, |rules| {
            let rule = rules.all()[at];
            let seconds = FIELDS[at].timed.then_some(rule.seconds);
            json!({ "on": rule.enabled, "limit": rule.limit, "seconds": seconds, "tells": names(&rule.tell) })
        });
    }
    all
}

fn list(alerts: &Alerts, now: i64) -> String {
    let mut rows = vec![["ALERT", "WHEN", "TELLS"].map(str::to_owned).to_vec()];
    if let Some(rule) = &alerts.had.offline {
        let when = if rule.enabled { format!("for {}", super::minutes(rule.seconds)) } else { on_off(false).to_lowercase() };
        rows.push(vec![About::Offline.name(), when, alerts.told(rule.enabled, &rule.tell)]);
    }
    if let Some(rules) = &alerts.had.rules {
        for ((about, field), rule) in About::RULES.into_iter().zip(&FIELDS).zip(rules.all()) {
            let when = if rule.enabled { format!("{} {}", field.side, value(rule, field)) } else { on_off(false) };
            rows.push(vec![about.name(), when.to_lowercase().replace("°c", "°C"), alerts.told(rule.enabled, &rule.tell)]);
        }
        rows.push(vec![About::BackToNormal.name(), on_off(rules.over).to_lowercase(), String::new()]);
        let names: Vec<_> = rules.discreet.iter().filter_map(|id| alerts.name_of(id)).collect();
        if !names.is_empty() {
            rows.push(vec![About::WithoutDetails.name(), String::new(), names.join(", ")]);
        }
    }
    let mut text = columns(&rows);
    if !alerts.log.is_empty() {
        let rows: Vec<_> = alerts.log.iter().map(|entry| vec![times::shown(entry.t / 1000, now), clean(&entry.message)]).collect();
        text += &format!("\n{}", columns(&rows));
    }
    text
}

/// What the relay keeps, where it's for them.
async fn look(api: &Api, machine: &str, alerts: &mut Alerts) -> Result<(), String> {
    if alerts.mine {
        alerts.answered(ask(api, machine, Ask::Look).await);
    }
    alerts.unread.take().map_or(Ok(()), Err)
}

impl Open<'_> {
    /// What the machine checks itself. None if it has that off.
    async fn rules(&mut self) -> Result<Option<()>, String> {
        if self.alerts.off {
            return Ok(None);
        }
        self.tell_alerts(true).await?;
        self.until(PATIENCE, |now| now.alerts.had.rules.is_some()).await.map(Some)
    }

    async fn tell_alerts(&mut self, open: bool) -> Result<(), String> {
        for (op, header) in self.alerts.says(open, Instant::now()) {
            self.act(move |view| view.message(Request::Metrics, op, &header, &[])).await?;
        }
        Ok(())
    }
}

/// `hawk alerts`.
pub async fn show(link: &mut Link, wanted: Look) -> Result<ExitCode, String> {
    let machine = named(link, &wanted.machine).await?;
    if !there(&machine) {
        return Err(format!("you may not see the alerts of {}", clean(&machine.name)));
    }
    let mut alerts = Alerts::default();
    alerts.of(&machine);
    let api = Arc::clone(&link.api);
    look(&api, &machine.id, &mut alerts).await?;
    let shut = closed(&machine, &[may::ALERTS_SEE]).filter(|_| !alerts.mine);
    if let Some(why) = shut {
        return Err(why);
    }
    if alerts.sees && alerts.online {
        let mut open = Open::start(link, &machine.id, &[may::ALERTS_SEE]).await?;
        open.rules().await?;
        let Alerts { had, draft, off, log, .. } = open.alerts;
        alerts = Alerts { had: Kept { offline: alerts.had.offline, ..had }, draft, off, log, ..alerts };
    }
    let missing = alerts.had.rules.is_none().then(|| alerts.no_rules());
    if let Some(why) = missing.filter(|_| !alerts.mine) {
        return Err(why.trim_end_matches('.').into());
    }
    if wanted.json {
        return printed(&to_json(&alerts));
    }
    crate::print(&list(&alerts, crate::now()));
    if let Some(why) = missing {
        eprintln!("{why}");
    }
    Ok(ExitCode::SUCCESS)
}

/// Changes what's there as they want it.
fn change(draft: &mut Kept, ways: Option<&Ways>, wanted: &Set) -> Result<(), String> {
    let name = wanted.about.name();
    let refuse = |given: bool, option: &str, instead: &str| if given { Err(format!("{name} takes no {option}{instead}")) } else { Ok(()) };
    let (about, lists) = (wanted.about, !wanted.tell.is_empty() || !wanted.dont_tell.is_empty());
    let field = About::RULES.iter().position(|one| *one == about).map(|at| (at, &FIELDS[at]));
    let (over, under) = field.map_or((false, false), |(_, field)| (field.side == "Over", field.side == "Under"));
    refuse(wanted.over.is_some() && !over, "--over", if under { ": a disk has --under" } else { "" })?;
    refuse(wanted.under.is_some() && !under, "--under", if over { ": it has --over" } else { "" })?;
    refuse(wanted.lasts.is_some() && about != About::Offline && !field.is_some_and(|(_, field)| field.timed), "--for", "")?;
    refuse(wanted.back.is_some() && about != About::Offline, "--back", "")?;
    refuse(lists && about == About::BackToNormal, "--tell", ": those who were told hear it")?;
    refuse((wanted.on || wanted.off) && about == About::WithoutDetails, "--on or --off", ": it has --tell and --dont-tell")?;
    let limit = wanted.over.or(wanted.under);
    if limit.is_none() && wanted.lasts.is_none() && wanted.back.is_none() && !lists && !wanted.on && !wanted.off {
        return Err(format!("say what to change about it: `hawk alert --help` lists that, and `hawk alerts {}` how it is", wanted.machine));
    }
    let tells = |ids: &mut Vec<String>| -> Result<(), String> {
        if !lists {
            return Ok(());
        }
        let ways = ways.ok_or("only its owner chooses who's told")?;
        for name in &wanted.tell {
            let way = called(ways, name)?;
            if !way.confirmed {
                return Err(format!("{0} waits for the code it was sent: `hawk way confirm {0} CODE`", clean(&way.name)));
            }
            if !ids.contains(&way.id) {
                ids.push(way.id.clone());
            }
        }
        for name in &wanted.dont_tell {
            let way = called(ways, name)?;
            ids.retain(|id| *id != way.id);
        }
        Ok(())
    };
    let turned = |now: bool| !wanted.off && (now || wanted.on || limit.is_some() || wanted.lasts.is_some() || !wanted.tell.is_empty());
    if about == About::Offline {
        let rule = draft.offline.as_mut().ok_or("only its owner is told that it's offline")?;
        if let Some(seconds) = wanted.lasts {
            if seconds % 60 != 0 || !(1..=MOST_MINUTES).contains(&(seconds / 60)) {
                return Err(format!("it's offline for 1 to {MOST_MINUTES} whole minutes before that's told"));
            }
            rule.seconds = seconds;
        }
        rule.over = wanted.back.map_or(rule.over, |back| back == Switch::On);
        rule.enabled = turned(rule.enabled);
        return tells(&mut rule.tell);
    }
    let rules = draft.rules.as_mut().ok_or("the machine didn't say what it has")?;
    let Some((at, field)) = field else {
        if about == About::BackToNormal {
            rules.over = wanted.on;
            return Ok(());
        }
        return tells(&mut rules.discreet);
    };
    let [cpu, memory, disk, temperature] = rules.all_mut();
    let rule = [cpu, memory, disk, temperature].into_iter().nth(at).ok_or("there's no such alert")?;
    if let Some(limit) = limit {
        if !(field.min..=field.max).contains(&limit) {
            return Err(format!("the limit of {name} is from {} to {}{}", field.min, field.max, field.unit));
        }
        rule.limit = limit;
    }
    if let Some(seconds) = wanted.lasts {
        if !(1..=MOST_SECONDS).contains(&seconds) {
            return Err(format!("{name} is over its limit for 1 second to an hour before that's told"));
        }
        rule.seconds = seconds;
    }
    rule.enabled = turned(rule.enabled);
    tells(&mut rule.tell)
}

/// Whether what was changed is on, and tells nobody.
fn silent(alerts: &Alerts, about: About) -> bool {
    let nobody = |enabled: bool, tell: &[String]| enabled && alerts.mine && !tell.iter().any(|id| alerts.name_of(id).is_some());
    if about == About::Offline {
        return alerts.had.offline.as_ref().is_some_and(|Offline { enabled, tell, .. }| nobody(*enabled, tell));
    }
    let at = About::RULES.iter().position(|one| *one == about);
    let rule = at.and_then(|at| Some(alerts.had.rules.as_ref()?.all()[at]));
    rule.is_some_and(|Rule { enabled, tell, .. }| nobody(*enabled, tell))
}

/// How saving it went.
fn ended(alerts: &mut Alerts) -> Result<String, String> {
    match alerts.note.take() {
        note if alerts.changed() => Err(note.unwrap_or_else(|| "not saved".into())),
        note => Ok(note.unwrap_or_else(|| "That's how it is already.".into())),
    }
}

/// `hawk alert`.
pub async fn set(link: &mut Link, wanted: Set) -> Result<ExitCode, String> {
    let machine = named(link, &wanted.machine).await?;
    let (name, api) = (clean(&machine.name), Arc::clone(&link.api));
    let mut alerts = Alerts::default();
    alerts.of(&machine);
    let offline = wanted.about == About::Offline;
    if if offline { !alerts.mine } else { !alerts.editable } {
        let why = if offline { "only its owner is told that it's offline" } else { "you may not change that" };
        return Err(if alerts.mine { format!("{name} can't check that") } else { format!("{name}: {why}") });
    }
    look(&api, &machine.id, &mut alerts).await?;
    if offline {
        // The relay has this one, so the machine may be off.
        change(&mut alerts.draft, alerts.ways.as_ref(), &wanted)?;
        alerts.save();
        for asked in alerts.asks(false) {
            alerts.answered(ask(&api, &machine.id, asked).await);
        }
    } else {
        let mut open = Open::start(link, &machine.id, &[may::ALERTS_CHANGE]).await?;
        open.alerts.ways = alerts.ways.take();
        if open.rules().await?.is_none() {
            return Err(format!("{name}: {}", open.alerts.no_rules().trim_end_matches('.')));
        }
        change(&mut open.alerts.draft, open.alerts.ways.as_ref(), &wanted)?;
        open.alerts.save();
        if open.alerts.saving.is_some() {
            open.tell_alerts(false).await?;
            open.until(PATIENCE, |now| now.alerts.saving.is_none()).await.map_err(|why| format!("{why}, so it may not have that"))?;
        }
        alerts = open.alerts;
    }
    eprintln!("{}", ended(&mut alerts)?);
    if silent(&alerts, wanted.about) {
        eprintln!("Nobody is told of it yet: --tell says who, from those that `hawk ways` lists.");
    }
    Ok(ExitCode::SUCCESS)
}

// ---- the ways ---------------------------------------------------------------

async fn all(api: &Api) -> Result<Ways, String> {
    api.get("/api/alert-ways").await.map_err(|why| clean(&why.to_string()))
}

/// With a fresh code, if it takes one. What's there after it.
async fn done(api: &Arc<Api>, what: Ask) -> Result<Option<Ways>, String> {
    loop {
        // None of these is about a machine.
        let answer = ask(api, "", what.clone()).await;
        match answer.no {
            None => return Ok(answer.ways),
            Some(_) if answer.code && run::confirm(Arc::clone(api)).await => {}
            Some(why) => return Err(why),
        }
    }
}

/// `hawk ways`.
pub async fn ways(as_json: bool) -> Result<ExitCode, String> {
    let all = all(&account::current().await?.api).await?;
    if as_json {
        let one = |way: &Way| {
            json!({ "id": way.id, "kind": way.kind, "name": way.name, "to": way.host, "confirmed": way.confirmed, "lastError": way.last_error })
        };
        return printed(&all.ways.iter().map(one).collect());
    }
    if all.ways.is_empty() {
        eprintln!("No ways to tell you yet: `hawk way add` adds one.");
        return Ok(ExitCode::SUCCESS);
    }
    let mut rows = vec![["NAME", "BY", ""].map(str::to_owned).to_vec()];
    rows.extend(all.ways.iter().map(|way| {
        let state = match &way.last_error {
            _ if !way.confirmed => "waits for its code".into(),
            Some(why) => format!("didn't get through: {}", clean(why)),
            None => String::new(),
        };
        vec![clean(&way.name), about(way), state]
    }));
    crate::print(&columns(&rows));
    Ok(ExitCode::SUCCESS)
}

/// Where it goes, which for some is a secret that's better not in a command.
fn address(kind: &WayKind, given: Option<String>) -> Result<String, String> {
    if kind.example.is_empty() {
        return if given.is_none() { Ok(String::new()) } else { Err("email goes to this account's own address, and no other".into()) };
    }
    let address = match given {
        Some(address) => address,
        None => {
            if std::io::stdin().is_terminal() {
                eprintln!("{} Like {}", kind.hint, kind.example);
            }
            account::ask(if kind.name == "sms" { "Its number" } else { "Its address" })?
        }
    };
    let address = address.trim();
    if address.is_empty() { Err("nothing was added: it needs an address".into()) } else { Ok(address.into()) }
}

/// `hawk way`.
pub async fn way(task: Task) -> Result<ExitCode, String> {
    let api = account::current().await?.api;
    let now = all(&api).await?;
    let said = match task {
        Task::Add { kind, address: given, name } => {
            let kind = now.offered().into_iter().find(|one| one.name == kind).ok_or_else(|| format!("this relay doesn't send any {kind}"))?;
            let address = address(kind, given)?;
            let name = name.unwrap_or_else(|| kind.label.into());
            let after = done(&api, Ask::Add { kind: kind.name, name: name.clone(), address }).await?;
            // The one that wasn't there before.
            let new = after.iter().flat_map(|after| &after.ways).find(|way| !now.ways.iter().any(|old| old.id == way.id));
            if let Some(way) = new.filter(|way| !way.confirmed) {
                eprintln!("A code was sent to it.");
                loop {
                    let Some(code) = run::ask("That code: ".into()).await.filter(|code| !code.is_empty()) else {
                        eprintln!("Added. It can be told once you type in its code: `hawk way confirm \"{}\" CODE`.", clean(&way.name));
                        return Ok(ExitCode::SUCCESS);
                    };
                    match done(&api, Ask::Confirm { id: way.id.clone(), code }).await {
                        Ok(_) => break,
                        Err(why) => eprintln!("{why}"),
                    }
                }
            }
            let name = clean(&name);
            format!("Added. `hawk way test \"{name}\"` tries it, and `hawk alert MACHINE cpu --tell \"{name}\"` uses it.")
        }
        Task::Confirm { way, code } => {
            done(&api, Ask::Confirm { id: called(&now, &way)?.id.clone(), code }).await?;
            "Confirmed: it can be told now.".into()
        }
        Task::Test { way } => {
            done(&api, Ask::Test(called(&now, &way)?.id.clone())).await?;
            "Sent. It should be there in a moment.".into()
        }
        Task::Remove { way, yes } => {
            let way = called(&now, &way)?;
            eprintln!("Nothing is told by {} any more, whichever machine it's about.", clean(&way.name));
            sure("Remove it?", yes).await?;
            done(&api, Ask::Remove(way.id.clone())).await?;
            "Removed.".into()
        }
    };
    eprintln!("{said}");
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use clap::Parser;
    use hawk_client::session::Message;

    use super::*;
    use crate::alerts::tests::{looked, rules, told};
    use crate::machines::tests::machine;

    #[derive(Parser)]
    struct Line {
        #[command(flatten)]
        set: Set,
    }

    fn owned() -> Alerts {
        let mut pc = machine("PC", true);
        pc.owner = true;
        pc.permissions = hawk_client::fleet::Permissions::read("alerts.see,alerts.change").unwrap();
        let mut alerts = Alerts::default();
        alerts.of(&pc);
        alerts.start(true);
        alerts.answered(looked());
        alerts.hear(&told(&rules()));
        alerts
    }

    fn typed(alerts: &mut Alerts, line: &str) -> Result<(), String> {
        let line = Line::try_parse_from(format!("alert|PC|{line}").split('|')).map_err(|why| why.to_string())?;
        change(&mut alerts.draft, alerts.ways.as_ref(), &line.set)
    }

    #[test]
    fn one_is_changed_and_the_rest_stays() {
        let mut alerts = owned();
        typed(&mut alerts, "memory|--over|85%|--for|5m|--tell|NTFY").unwrap();
        let (rules, had) = (alerts.draft.rules.clone().unwrap(), alerts.had.rules.clone().unwrap());
        assert_eq!(rules.memory, Rule { enabled: true, limit: 85.0, seconds: 300, tell: vec!["w2".into()] });
        assert_eq!((&rules.cpu, &rules.disk, rules.over), (&had.cpu, &had.disk, had.over));
        // Twice is the same as once, and one that's gone from the ways goes when it's saved.
        typed(&mut alerts, "memory|--tell|ntfy").unwrap();
        assert_eq!(alerts.draft.rules, Some(rules));
        typed(&mut alerts, "cpu|--off|--dont-tell|My ph").unwrap();
        let cpu = alerts.draft.rules.clone().unwrap().cpu;
        assert!(!cpu.enabled && cpu.limit == 90.0 && cpu.tell == ["gone"], "{cpu:?}");
        // Telling fewer doesn't turn it on.
        typed(&mut alerts, "cpu|--dont-tell|ntfy").unwrap();
        assert!(!alerts.draft.rules.as_ref().unwrap().cpu.enabled);
        typed(&mut alerts, "back-to-normal|--off").unwrap();
        typed(&mut alerts, "without-details|--tell|ntfy").unwrap();
        let rules = alerts.draft.rules.clone().unwrap();
        assert!(!rules.over && rules.discreet == ["w2"]);
        typed(&mut alerts, "offline|--for|2h|--back|off").unwrap();
        assert_eq!(alerts.draft.offline, Some(Offline { enabled: true, seconds: 7200, tell: vec!["w1".into()], over: false }));
    }

    #[test]
    fn what_makes_no_sense_changes_nothing() {
        let mut alerts = owned();
        for (line, why) in [
            ("cpu", "say what to change"),
            ("cpu|--under|10", "it has --over"),
            ("disk|--over|10", "--under"),
            ("disk|--under|10|--for|5m", "no --for"),
            ("cpu|--over|101", "from 1 to 100"),
            ("cpu|--over|nan", "from 1 to 100"),
            ("cpu|--over|lots", "a number"),
            ("cpu|--for|60", "like 30s"),
            ("cpu|--for|2h", "to an hour"),
            ("cpu|--for|4294967295h", "like 30s"),
            ("offline|--for|90s", "whole minutes"),
            ("offline|--for|25h", "whole minutes"),
            ("cpu|--back|on", "no --back"),
            ("cpu|--on|--off", "cannot be used"),
            ("cpu|--tell|Discord", "no way called"),
            ("cpu|--tell|Text", "waits for the code"),
            ("back-to-normal|--tell|ntfy", "no --tell"),
            ("without-details|--on", "--tell and"),
        ] {
            let said = typed(&mut alerts, line).expect_err(line);
            assert!(said.contains(why), "{line}: {said}");
        }
        // Theirs to change, but not whom it tells.
        alerts.ways = None;
        typed(&mut alerts, "cpu|--over|80").unwrap();
        assert!(typed(&mut alerts, "cpu|--tell|ntfy").unwrap_err().contains("only its owner"));
    }

    #[test]
    fn how_it_went_is_said() {
        let mut alerts = owned();
        assert!(ended(&mut alerts).unwrap().contains("already"));
        typed(&mut alerts, "cpu|--over|80").unwrap();
        alerts.save();
        let why = json!({ "message": "these alerts make no sense" });
        alerts.hear(&Message { op: crate::alerts::op::ERROR, header: why, data: Vec::new() });
        assert!(ended(&mut alerts).unwrap_err().contains("make no sense"));
        alerts.save();
        alerts.hear(&told(&json!(alerts.draft.rules)));
        assert_eq!(ended(&mut alerts).unwrap(), "Saved.");
    }

    #[test]
    fn whats_listed() {
        let mut alerts = owned();
        let shown = list(&alerts, 8_200);
        let line = |start: &str| shown.lines().find(|line| line.starts_with(start)).unwrap_or_default().split("  ").filter(|cell| !cell.is_empty()).map(str::trim).collect::<Vec<_>>();
        assert_eq!(line("offline"), ["offline", "for 5 min", "My phone"]);
        assert_eq!(line("cpu"), ["cpu", "over 90% for 60 s", "My phone"]);
        assert_eq!(line("memory"), ["memory", "off"]);
        assert_eq!(line("disk"), ["disk", "under 10%", "nobody yet"]);
        assert!(shown.contains("CPU over 90% (now 97%)"), "{shown}");
        let all = to_json(&alerts);
        assert_eq!(all["cpu"], json!({ "on": true, "limit": 90.0, "seconds": 60, "tells": ["My phone"] }));
        assert_eq!((&all["disk"]["seconds"], &all["happened"][0]["at"]), (&Value::Null, &json!(8000)));
        assert!(silent(&alerts, About::Disk) && !silent(&alerts, About::Cpu) && !silent(&alerts, About::Memory));
        // Somebody else's: not known isn't nobody.
        (alerts.ways, alerts.had.offline) = (None, None);
        let all = to_json(&alerts);
        assert!(all["offline"].is_null() && all["cpu"]["tells"].is_null() && all["cpu"]["on"] == true, "{all}");
    }

    #[test]
    fn a_way_by_its_name() {
        let ways = looked().ways.unwrap();
        assert_eq!(called(&ways, "my").unwrap().id, "w1");
        assert_eq!(called(&ways, "w3").unwrap().name, "Text");
        assert!(called(&ways, "").unwrap_err().contains("3 ways"));
        assert!(called(&ways, "pager").unwrap_err().contains("hawk ways"));
        assert_eq!(WAY_KINDS.iter().filter(|kind| address(kind, Some("a".into())).is_err()).count(), 1);
    }
}
