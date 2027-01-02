//! What's on a machine's page, as plain commands: how it's doing, what it's
//! made of, its settings, and what can be done to it.

use std::collections::BTreeMap;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

use clap::{Args, ValueEnum};
use hawk_client::fleet::Permissions;
use hawk_client::may;
use hawk_client::protocol::{Command, Machine, PowerAction, Wants};
use hawk_client::session::{Reply, Request};
use hawk_client::view::{ProcessEnded, Update, View};
use serde_json::{Value, json};

use crate::activity;
use crate::alerts::Alerts;
use crate::change::{Change, can, warning};
use crate::config::{Config, Draft, Line, Setting};
use crate::fleet::{agreed, recommended};
use crate::groups::columns;
use crate::health::{Health, Process};
use crate::link::{Heard, Link, State};
use crate::machines::{clean, find, size, to_json};
use crate::printed;
use crate::page::{Sort, facts_of, how_it_ended, percent, sort};
use crate::run::confirm;
use crate::times;

/// How long a machine gets to answer.
pub const PATIENCE: Duration = Duration::from_secs(10);
/// How long an update may take, which it downloads first.
const UPDATING: Duration = Duration::from_secs(600);
/// What a process takes is counted from one list to the next.
const BETWEEN: Duration = Duration::from_secs(1);

#[derive(Args)]
pub struct Look {
    /// The machine's name, or the start of it
    pub machine: String,
    /// For programs to read
    #[arg(long)]
    pub json: bool,
}

#[derive(Args)]
pub struct Processes {
    #[command(flatten)]
    look: Look,
    /// Which come first
    #[arg(long, value_enum, default_value = "cpu")]
    by: Sort,
}

#[derive(Args)]
pub struct Happened {
    #[command(flatten)]
    look: Look,
    /// How many of the last things that happened
    #[arg(long, value_name = "COUNT", default_value = "50", value_parser = clap::value_parser!(u16).range(1..=10_000))]
    last: u16,
}

#[derive(Args)]
pub struct Set {
    /// The machine's name, or the start of it
    machine: String,
    /// As `hawk settings` lists them
    #[arg(required = true, value_name = "SETTING=VALUE")]
    values: Vec<String>,
    /// Without asking
    #[arg(long)]
    yes: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum What {
    /// Its sign-in screen comes up, and the session waits behind it
    Lock,
    /// Sign out whoever is using it; unsaved work is lost
    SignOut,
    Sleep,
    Hibernate,
    /// Every app is closed, saved or not
    Restart,
    /// It stays off until someone turns it on
    ShutDown,
}

#[derive(Args)]
pub struct Power {
    /// The machine's name, or the start of it
    machine: String,
    #[arg(value_enum)]
    what: What,
    /// Without asking
    #[arg(long)]
    yes: bool,
}

#[derive(Args)]
pub struct End {
    /// The machine's name, or the start of it
    machine: String,
    /// Its number, as `hawk processes` lists it
    pid: u64,
    /// Without asking
    #[arg(long)]
    yes: bool,
}

/// The one they mean, in a fleet.
pub async fn named(link: &mut Link, name: &str) -> Result<Machine, String> {
    link.ready().await?;
    let machine = find(&link.machines, name)?;
    if machine.fleet.is_none() {
        return Err(format!("{} hasn't been added to a fleet yet: open it in `hawk` and press a", clean(&machine.name)));
    }
    Ok(machine.clone())
}

/// Why it can't be asked now, if so.
pub fn closed(machine: &Machine, may: &[&str]) -> Option<String> {
    let name = clean(&machine.name);
    if !may.iter().any(|one| machine.permissions.has(one) || machine.permissions.has_as_any(one)) {
        Some(format!("you may not do that on {name}"))
    } else if machine.single_view {
        Some(format!("{name} was shared with you for one visit, which this would use up"))
    } else if !machine.online {
        Some(format!("{name} is offline"))
    } else {
        None
    }
}

/// A machine that's asked something. Nobody there is told that someone watches.
pub struct Open<'a> {
    link: &'a mut Link,
    machine: Machine,
    name: String,
    may: Option<Permissions>,
    health: Health,
    config: Option<Config>,
    elevated: Option<bool>,
    ended: Option<ProcessEnded>,
    heard: bool,
    pub alerts: Alerts,
}

impl<'a> Open<'a> {
    pub async fn start(link: &'a mut Link, name: &str, may: &[&str]) -> Result<Self, String> {
        let machine = named(link, name).await?;
        if let Some(why) = closed(&machine, may) {
            return Err(why);
        }
        link.client.open(&machine.id, Wants::Numbers);
        let name = clean(&machine.name);
        let (health, mut alerts) = (Health::default(), Alerts::default());
        alerts.of(&machine);
        let mut open = Self { link, machine, name, may: None, health, config: None, elevated: None, ended: None, heard: false, alerts };
        open.until(PATIENCE, |now| now.may.is_some()).await?;
        // It goes by its fleet's list, whatever the relay thinks.
        let has = open.may.as_ref().is_some_and(|has| may.iter().any(|one| has.has(one) || has.has_as_any(one)));
        if has { Ok(open) } else { Err(format!("you may not do that on {}", open.name)) }
    }

    /// Until this is so.
    pub async fn until(&mut self, patience: Duration, so: impl Fn(&Self) -> bool) -> Result<(), String> {
        let end = tokio::time::Instant::now() + patience;
        while !so(self) {
            match tokio::time::timeout_at(end, self.link.next()).await {
                Ok(Heard::View(update)) => self.hear(update)?,
                Ok(Heard::Refused(why) | Heard::Over(why)) => return Err(why),
                Ok(_) => {
                    if let State::Lost(why) = &self.link.state {
                        return Err(why.clone());
                    }
                }
                Err(_) => {
                    let why = self.health.error.take();
                    return Err(why.map_or_else(|| format!("{} didn't answer", self.name), |why| format!("{}: {why}", self.name)));
                }
            }
        }
        Ok(())
    }

    fn hear(&mut self, update: Update) -> Result<(), String> {
        match update {
            Update::Accepted { permissions, answer } => {
                if answer.analytics {
                    self.health = Health::start(permissions.clone());
                }
                self.alerts.start(answer.analytics);
                self.may = Some(permissions);
            }
            Update::Elevated(elevated) => self.elevated = Some(elevated),
            Update::Message(Reply::Metrics, message) => {
                if !self.alerts.hear(&message) {
                    self.health.hear(&message);
                }
            }
            Update::Message(Reply::Config, message) => self.config = Config::read(&message.header).or(self.config.take()),
            Update::ProcessEnded(ended) => self.ended = Some(ended),
            Update::Pong(_) => self.heard = true,
            Update::Rejected(why) => return Err(why),
            Update::Ended => return Err(format!("the connection to {} was lost", self.name)),
            _ => {}
        }
        Ok(())
    }

    pub async fn act(&self, act: impl FnOnce(&mut View) -> Result<Command, hawk_client::session::SessionError> + Send + 'static) -> Result<(), String> {
        self.link.client.act(act).await.map_err(|_| format!("the connection to {} was lost", self.name))
    }

    /// Whether it tells anyone how it's doing.
    fn tells(&self) -> Result<(), String> {
        if self.health.tells() { Ok(()) } else { Err(format!("the settings of {} keep its numbers to itself", self.name)) }
    }

    async fn ask(&mut self, processes: Option<Duration>) -> Result<(), String> {
        for (op, header) in self.health.asks(Instant::now(), processes) {
            self.act(move |view| view.message(Request::Metrics, op, &header, &[])).await?;
        }
        Ok(())
    }

    async fn processes(&mut self) -> Result<Vec<Process>, String> {
        self.tells()?;
        self.ask(Some(BETWEEN)).await?;
        self.until(PATIENCE, |now| now.health.processes.is_some()).await?;
        Ok(self.health.processes.take().unwrap_or_default())
    }

    async fn settings(&mut self) -> Result<Config, String> {
        if !self.machine.has_config() {
            return Err(format!("{} doesn't show its settings", self.name));
        }
        self.act(|view| view.request(Request::ConfigGet, &[])).await?;
        self.until(PATIENCE, |now| now.config.is_some()).await?;
        Ok(self.config.clone().unwrap_or_default())
    }

    /// With a fresh code, where the account has a second factor.
    async fn elevate(&mut self) -> Result<(), String> {
        self.until(PATIENCE, |now| now.elevated.is_some()).await?;
        if self.elevated == Some(true) {
            return Ok(());
        }
        if !confirm(Arc::clone(&self.link.api)).await {
            return Err("nothing was changed: it takes a code from your authenticator app".into());
        }
        self.elevated = None;
        self.act(|view| Ok(Command::elevate(view.machine_id()))).await?;
        self.until(PATIENCE, |now| now.elevated.is_some()).await?;
        if self.elevated == Some(true) { Ok(()) } else { Err("nothing was changed: that code came too late".into()) }
    }

    /// Until what was sent has arrived: this program ends next.
    async fn arrived(&mut self) {
        if self.machine.ping {
            self.heard = false;
            let _ = self.act(|view| Ok(Command::ping(view.machine_id(), "arrived"))).await;
            // If it's gone by now, it was.
            let _ = self.until(PATIENCE, |now| now.heard).await;
        } else {
            tokio::time::sleep(BETWEEN).await;
        }
    }
}

// ---- looking --------------------------------------------------------------

/// `hawk show`. One that's off, or keeps its numbers to itself, still has a
/// name and a version.
pub async fn show(link: &mut Link, wanted: Look) -> Result<ExitCode, String> {
    let machine = named(link, &wanted.machine).await?;
    let sees = [may::NUMBERS, may::HARDWARE, may::PROGRAMS];
    let (health, why) = if machine.has_metrics() && closed(&machine, &sees).is_none() {
        let mut open = Open::start(link, &machine.id, &sees).await?;
        if open.health.tells() {
            let has = |one| open.may.as_ref().is_some_and(|has| has.has(one));
            let (numbers, inventory) = (has(may::NUMBERS), has(may::HARDWARE));
            open.ask(None).await?;
            open.until(PATIENCE, |now| (!numbers || now.health.now.is_some()) && (!inventory || now.health.inventory.is_some())).await?;
            (open.health, None)
        } else {
            (Health::default(), open.tells().err())
        }
    } else {
        (Health::default(), closed(&machine, &sees))
    };
    if wanted.json {
        return printed(&shown(&machine, &health));
    }
    let now = crate::now();
    let mut rows = vec![vec!["State".into(), crate::machines::state(&machine, now)]];
    if let Some(latest) = &health.now {
        let cores = if health.cores.is_empty() { String::new() } else { format!(" of {}", health.cores) };
        rows.push(vec!["Processor".into(), format!("{}{cores}", percent(latest.cpu))]);
        rows.push(vec!["Memory".into(), format!("{} of {}", size(latest.memory_used), size(latest.memory_total))]);
        rows.push(vec!["Network".into(), format!("{}/s in, {}/s out", size(latest.received), size(latest.sent))]);
    }
    rows.extend(facts_of(&health, &machine, now).into_iter().map(|(name, value)| vec![name, value]));
    crate::print(&format!("{}\n\n{}", clean(&machine.name), columns(&rows)));
    let made_of = health.inventory.iter().flat_map(|all| &all.facts);
    let rows: Vec<_> = made_of.map(|(name, lines)| vec![(*name).to_owned(), lines.join(", ")]).collect();
    if !rows.is_empty() {
        crate::print(&format!("\n{}", columns(&rows)));
    }
    if let Some(why) = why.filter(|_| machine.online) {
        eprintln!("{why}.");
    }
    Ok(ExitCode::SUCCESS)
}

/// As in `hawk machines --json`, with what it says itself. Sizes in bytes.
fn shown(machine: &Machine, health: &Health) -> Value {
    let mut all = to_json(std::slice::from_ref(machine))[0].take();
    all["numbers"] = health.now.as_ref().map_or(Value::Null, |now| {
        json!({
            "processor": now.cpu, "processorTemperature": now.cpu_temperature,
            "memoryUsed": now.memory_used, "memoryTotal": now.memory_total,
            "received": now.received, "sent": now.sent, "uptime": now.uptime,
            "volumes": now.volumes.iter().map(|(name, free, total)| json!({ "name": name, "free": free, "total": total })).collect::<Value>(),
            "graphics": now.graphics.iter().map(|(name, load, degrees)| json!({ "name": name, "load": load, "temperature": degrees })).collect::<Value>(),
        })
    });
    all["hardware"] = health.inventory.as_ref().map_or(Value::Null, |known| {
        known.facts.iter().map(|(name, lines)| (name.to_lowercase(), json!(lines))).collect::<BTreeMap<_, _>>().into_iter().collect()
    });
    all
}

/// `hawk processes`.
pub async fn processes(link: &mut Link, wanted: Processes) -> Result<ExitCode, String> {
    let mut open = Open::start(link, &wanted.look.machine, &[may::PROCESSES]).await?;
    open.processes().await?;
    tokio::time::sleep(BETWEEN).await;
    let all = open.processes().await?;
    let mut all: Vec<&Process> = all.iter().collect();
    sort(&mut all, wanted.by);
    if wanted.look.json {
        let one = |one: &&Process| {
            json!({ "pid": one.pid, "name": one.name, "user": one.user, "processor": one.cpu, "memory": one.memory, "startedAt": one.started / 1000 })
        };
        return printed(&all.iter().map(one).collect());
    }
    let mut rows = vec![["PID", "CPU", "MEMORY", "USER", "NAME"].map(str::to_owned).to_vec()];
    rows.extend(all.into_iter().map(|one| vec![one.pid.to_string(), format!("{:.1}%", one.cpu), size(one.memory), one.user.clone(), one.name.clone()]));
    crate::print(&columns(&rows));
    Ok(ExitCode::SUCCESS)
}

/// `hawk programs`.
pub async fn programs(link: &mut Link, wanted: Look) -> Result<ExitCode, String> {
    let mut open = Open::start(link, &wanted.machine, &[may::PROGRAMS]).await?;
    open.tells()?;
    open.ask(None).await?;
    open.until(PATIENCE, |now| now.health.inventory.is_some()).await?;
    let all = open.health.inventory.take().unwrap_or_default();
    if all.more > 0 {
        eprintln!("And {} more, which didn't fit in its answer.", all.more);
    }
    if wanted.json {
        let one = |one: &crate::health::Program| json!({ "name": one.name, "version": one.version, "about": one.about, "size": one.size });
        return printed(&all.programs.iter().map(one).collect());
    }
    let mut rows = vec![["NAME", "VERSION", "SIZE", "ABOUT"].map(str::to_owned).to_vec()];
    rows.extend(all.programs.into_iter().map(|one| vec![one.name, one.version, one.size.map(size).unwrap_or_default(), one.about]));
    crate::print(&columns(&rows));
    Ok(ExitCode::SUCCESS)
}

/// `hawk activity`, the newest first. The relay has it, so the machine may be off.
pub async fn activity(link: &mut Link, wanted: Happened) -> Result<ExitCode, String> {
    let machine = named(link, &wanted.look.machine).await?;
    let (mut all, mut before) = (Vec::new(), None);
    loop {
        let page = activity::load(&link.api, &machine.id, before).await?;
        all.extend(page.events);
        before = page.next;
        if before.is_none() || all.len() >= usize::from(wanted.last) {
            break;
        }
    }
    all.truncate(wanted.last.into());
    if wanted.look.json {
        return printed(&all.iter().map(activity::Happening::to_json).collect());
    }
    if all.is_empty() {
        eprintln!("Nothing that you may see happened on {}.", clean(&machine.name));
        return Ok(ExitCode::SUCCESS);
    }
    let now = crate::now();
    let mut rows = vec![["WHEN", "WHO", "WHAT", ""].map(str::to_owned).to_vec()];
    rows.extend(all.iter().map(|one| vec![times::shown(one.at, now), one.who(), one.label(), one.details()]));
    crate::print(&columns(&rows));
    Ok(ExitCode::SUCCESS)
}

/// `hawk settings`.
pub async fn settings(link: &mut Link, wanted: Look) -> Result<ExitCode, String> {
    let mut open = Open::start(link, &wanted.machine, &[may::CONFIG_SEE]).await?;
    let config = open.settings().await?;
    if wanted.json {
        let one = |one: &Setting| {
            let by = config.decided_by(one);
            json!({ "key": one.key, "name": one.label(), "value": one.value, "changeable": by.is_none(), "why": by, "options": one.choices_from_here() })
        };
        return printed(&config.settings.iter().map(one).collect());
    }
    crate::print(&list(&config));
    Ok(ExitCode::SUCCESS)
}

fn list(config: &Config) -> String {
    let none = Draft::new();
    let rows = config.lines(&none).into_iter().map(|line| match line {
        Line::Title(title) => vec![title],
        Line::Setting(at) => {
            let one = &config.settings[at];
            let label = Some(one.label()).filter(|label| *label != one.key).unwrap_or_default();
            vec![format!("  {}", one.key), one.shown(&one.value), label, config.decided_by(one).unwrap_or_default()]
        }
    });
    // A title is no column: it'd make the first as wide as it is.
    let (mut text, mut part) = (String::new(), Vec::new());
    let all: Vec<_> = rows.collect();
    let widths: Vec<usize> = (0..3).map(|at| all.iter().filter(|row| row.len() > 1).map(|row| row[at].chars().count()).max().unwrap_or(0)).collect();
    for row in all {
        if let [title] = &row[..] {
            part.push(format!("{}{title}\n", if part.is_empty() { "" } else { "\n" }));
            continue;
        }
        let cells = row.iter().zip(widths.iter().chain([&0])).map(|(cell, width)| format!("{cell:width$}  ")).collect::<String>();
        part.push(format!("{}\n", cells.trim_end()));
    }
    text.extend(part);
    text
}

// ---- changing -------------------------------------------------------------

/// "files.enabled=off", by its key or its name, and as it's shown or as the config file has it.
fn read(config: &Config, text: &str) -> Result<(String, Value), String> {
    let (key, value) = text.split_once('=').ok_or_else(|| format!("{text} has no =: it's like files.enabled=off"))?;
    let tidy = |text: &str| text.trim().to_lowercase().replace('-', " ");
    let found = config.settings.iter().find(|one| one.key == key.trim()).or_else(|| config.settings.iter().find(|one| tidy(&one.label()) == tidy(key)));
    let setting = found.ok_or_else(|| format!("it has no setting called {}: `hawk settings` lists them", clean(key)))?;
    let options = setting.choices_from_here();
    let plain = |one: &Value| one.as_str().map_or_else(|| one.to_string(), str::to_owned);
    let same = |one: &&Value| tidy(&plain(one)) == tidy(value) || tidy(&setting.shown(one)) == tidy(value);
    // A script that's run again changes nothing, whoever decides it.
    if same(&&setting.value) {
        return Ok((setting.key.clone(), setting.value.clone()));
    }
    if let Some(why) = config.decided_by(setting) {
        return Err(format!("{}: {}", setting.key, why.trim_end_matches('.')));
    }
    if options.is_empty() {
        return setting.read(value).map(|value| (setting.key.clone(), value)).map_err(|why| format!("{}: {}", setting.key, why.trim_end_matches('.')));
    }
    options.iter().find(same).map(|one| (setting.key.clone(), one.clone())).ok_or_else(|| {
        let names = options.iter().map(|one| setting.shown(one).to_lowercase()).collect::<Vec<_>>().join(", ");
        format!("{} can't be {} from here: it's one of {names}", setting.key, clean(value))
    })
}

/// `hawk set`.
pub async fn set(link: &mut Link, wanted: Set) -> Result<ExitCode, String> {
    let mut open = Open::start(link, &wanted.machine, &[may::CONFIG_SEE]).await?;
    let config = open.settings().await?;
    let mut draft = wanted.values.iter().map(|one| read(&config, one)).collect::<Result<Draft, _>>()?;
    config.tidy(&mut draft);
    if draft.is_empty() {
        eprintln!("That's what it's set to already.");
        return Ok(ExitCode::SUCCESS);
    }
    let relay = recommended(&open.link.api).await;
    agreed(&config.in_words(&draft, &relay), &format!("Save this on {}?", open.name), wanted.yes).await?;
    open.elevate().await?;
    // It tells of other changes, too: what was there before is no answer.
    open.config = None;
    let change = config.change(&draft);
    open.act(move |view| view.request(Request::ConfigSet, change.as_bytes())).await?;
    open.until(PATIENCE, |now| now.config.as_ref().is_some_and(|config| config.has(&draft).is_some() || !config.error.is_empty())).await?;
    let after = open.config.take().unwrap_or_default();
    let later = match after.has(&draft) {
        Some(true) => " Some of it counts once its agent starts again.",
        Some(false) => "",
        None => return Err(format!("not saved: {}", after.error)),
    };
    eprintln!("Saved.{later}");
    Ok(ExitCode::SUCCESS)
}

/// `hawk power`.
pub async fn power(link: &mut Link, wanted: Power) -> Result<ExitCode, String> {
    let machine = named(link, &wanted.machine).await?;
    let name = clean(&machine.name);
    let action = match wanted.what {
        What::Lock => PowerAction::Lock,
        What::SignOut => PowerAction::SignOut,
        What::Sleep => PowerAction::Sleep,
        What::Hibernate => PowerAction::Hibernate,
        What::Restart => PowerAction::Restart,
        What::ShutDown => PowerAction::ShutDown,
    };
    let Some((label, may)) = can(&machine, action) else {
        return Err(if machine.online { format!("{name} can't do that, or you may not have it do that") } else { format!("{name} is offline") });
    };
    let mut open = Open::start(link, &machine.id, &[may]).await?;
    let heed = warning(action);
    if !heed.is_empty() {
        agreed(&[heed.to_owned()], &format!("{label} {name}?"), wanted.yes).await?;
    }
    open.elevate().await?;
    open.act(move |view| view.power(action)).await?;
    open.arrived().await;
    eprintln!("{}", Change::Power(action).sent(&name).unwrap_or_default());
    Ok(ExitCode::SUCCESS)
}

/// `hawk end`.
pub async fn end(link: &mut Link, wanted: End) -> Result<ExitCode, String> {
    let mut open = Open::start(link, &wanted.machine, &[may::END_PROCESSES]).await?;
    if !open.machine.end_process {
        return Err(format!("{} can't end processes from here", open.name));
    }
    // Which one of that number it is now: by the time it's agreed to, another may have it.
    let all = open.processes().await?;
    let process = all.into_iter().find(|one| one.pid == wanted.pid).ok_or_else(|| format!("there's no process {} on {}", wanted.pid, open.name))?;
    let user = if process.user.is_empty() { String::new() } else { format!(", running as {}", process.user) };
    let about = format!("{} (process {}{user}). What it hasn't saved is lost.", process.name, process.pid);
    agreed(&[about], &format!("End it on {}?", open.name), wanted.yes).await?;
    open.elevate().await?;
    let target = json!({ "pid": process.pid, "started": process.started }).to_string();
    open.act(move |view| view.request(Request::EndProcess, target.as_bytes())).await?;
    open.until(PATIENCE, |now| now.ended.is_some()).await?;
    let ended = open.ended.take().unwrap_or_default();
    let said = how_it_ended(&ended);
    if ended.ended {
        eprintln!("{said}");
        Ok(ExitCode::SUCCESS)
    } else {
        Err(said)
    }
}

/// `hawk update web-1`. It takes no view, and no code: a machine only installs what Hawk signed.
pub async fn update(link: &mut Link, machine: &str, yes: bool) -> Result<ExitCode, String> {
    let machine = named(link, machine).await?;
    let name = clean(&machine.name);
    if !machine.permissions.has(may::UPDATE) {
        return Err(format!("you may not update {name}"));
    }
    let Some(version) = machine.update_available.clone() else {
        eprintln!("{name} has nothing newer to install: it has {}.", clean(machine.version.as_deref().unwrap_or("no version it told")));
        return Ok(ExitCode::SUCCESS);
    };
    if !machine.online {
        return Err(format!("{name} is offline"));
    }
    let about = format!("It has {}. Its agent restarts once the new one is installed.", clean(machine.version.as_deref().unwrap_or("an older one")));
    agreed(&[about], &format!("Install Hawk {} on {name}?", clean(&version)), yes).await?;
    link.client.install_update(&machine.id);
    eprintln!("{}", Change::Update.sent(&name).unwrap_or_default());
    let end = tokio::time::Instant::now() + UPDATING;
    let back = |link: &Link| link.machine(&machine.id).filter(|now| now.online && now.version.is_some() && now.version != machine.version).cloned();
    let updated = loop {
        if let Some(now) = back(link) {
            break now;
        }
        match tokio::time::timeout_at(end, link.next()).await {
            Ok(Heard::Over(why)) => return Err(why),
            Ok(_) => {}
            Err(_) => return Err(format!("{name} isn't back with it after ten minutes: `hawk activity` and its log may say why")),
        }
    };
    eprintln!("{name} has {} now.", clean(updated.version.as_deref().unwrap_or_default()));
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::tests::example;
    use crate::health::tests as health;
    use crate::machines::tests::machine;

    fn allowed(may: &str) -> Machine {
        let mut one = machine("web", true);
        one.permissions = Permissions::read(may).unwrap();
        one
    }

    #[test]
    fn what_it_says_for_programs() {
        let all = shown(&allowed(health::ALL), &health::example());
        assert_eq!((&all["name"], &all["online"]), (&json!("web"), &json!(true)));
        assert!(all["numbers"]["memoryTotal"].as_u64().is_some_and(|total| total > 0), "{all}");
        assert!(all["numbers"]["volumes"][0]["free"].is_u64(), "{all}");
        assert!(all["hardware"]["system"].is_array(), "{all}");
        // Nothing isn't the same as zero.
        let none = shown(&allowed("terminal.open@user"), &Health::default());
        assert!(none["numbers"].is_null() && none["hardware"].is_null());
    }

    #[test]
    fn who_cant_ask() {
        assert_eq!(closed(&allowed("health.processes"), &[may::PROCESSES]), None);
        assert!(closed(&allowed("health.numbers"), &[may::PROCESSES]).unwrap().contains("may not"));
        let mut once = allowed("health.processes");
        once.single_view = true;
        assert!(closed(&once, &[may::PROCESSES]).unwrap().contains("one visit"));
        let mut off = allowed("health.processes");
        off.online = false;
        assert!(closed(&off, &[may::PROCESSES]).unwrap().contains("offline"));
    }

    #[test]
    fn a_setting_as_its_typed() {
        let config = Config::read(&example()).unwrap();
        let free = |kind: fn(&Value) -> bool| config.settings.iter().find(|one| config.decided_by(one).is_none() && kind(&one.value)).unwrap();
        let flag = free(Value::is_boolean);
        for (typed, value) in [("on", true), ("OFF", false), ("true", true)] {
            if flag.choices_from_here().contains(&json!(value)) {
                assert_eq!(read(&config, &format!("{}={typed}", flag.key)), Ok((flag.key.clone(), json!(value))));
            }
        }
        assert!(read(&config, &format!("{}=perhaps", flag.key)).unwrap_err().contains("one of"));
        assert!(read(&config, "nothing=on").unwrap_err().contains("no setting"));
        assert!(read(&config, "on").unwrap_err().contains("no ="));
        let fixed = config.settings.iter().find(|one| config.decided_by(one).is_some()).unwrap();
        let other = if fixed.value == json!(true) { "off" } else { "on" };
        assert!(read(&config, &format!("{}={other}", fixed.key)).is_err());
        assert_eq!(read(&config, &format!("{}={}", fixed.key, fixed.shown(&fixed.value))), Ok((fixed.key.clone(), fixed.value.clone())));
        // Each by its key, so that it can be typed.
        let shown = list(&config);
        assert!(config.settings.iter().filter(|one| one.key != "shell.system").all(|one| shown.contains(&one.key)), "{shown}");
    }
}
