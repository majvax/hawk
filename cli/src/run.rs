//! `hawk run`: a script on one machine or many, and what came of it.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

use hawk_client::account::Identity;
use hawk_client::api::{Api, ApiError};
use hawk_client::crypto::{from_base64, random};
use hawk_client::may;
use hawk_client::protocol::Machine;
use hawk_client::results::Handed;
use hawk_client::saved;
use hawk_client::waiting::Mailbox;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::time::sleep_until;

use crate::account;
use crate::history;
use crate::link::{Heard, Link, State};
use crate::machines::{clean, find};
use crate::progress::Progress;
use crate::results::{Bucket, Outcome, Phase, name_of, report, summary, to_json};
use crate::runner::{MAX_SCRIPT, Order, Runner, Said};

/// Under what the relay takes from one connection, over which it drops.
const BYTES_PER_SECOND: u64 = 512 * 1024;
/// One machine that's busy with another script: when it's worth saying.
const WORTH_SAYING: Duration = Duration::from_secs(3);

/// How long one may take, unless they say.
pub const MINUTES: u32 = 10;

/// The kinds, in the order they're tried.
pub const LANGUAGES: [(&str, &str); 4] =
    [("shell", "shell"), ("powershell", "Windows PowerShell"), ("pwsh", "PowerShell 7"), ("cmd", "Command Prompt")];

/// A script, and the machines it's for.
#[derive(Debug, Default, clap::Args)]
pub struct Chosen {
    /// The machines, by name or the start of one, then the script's file ("-" reads it from stdin)
    #[arg(value_name = "MACHINES… FILE")]
    words: Vec<String>,
    /// This instead of a file
    #[arg(short, long, conflicts_with = "saved")]
    command: Option<String>,
    /// A script you saved, instead of a file: `hawk scripts` lists them
    #[arg(long, value_name = "NAME")]
    saved: Option<String>,
    /// The machines with this tag too
    #[arg(long, value_name = "TAG")]
    tag: Vec<String>,
    /// Every machine you may run scripts on
    #[arg(long)]
    all: bool,
    /// As whom: user (whoever is signed in there), system, or an account's name
    #[arg(long = "as", value_name = "ACCOUNT")]
    account: Option<String>,
    /// What it's written in, if its name doesn't tell
    #[arg(long, value_parser = LANGUAGES.map(|(id, _)| id))]
    pub language: Option<String>,
    /// How long it may take on each [default: 10]
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..=1440))]
    pub minutes: Option<u32>,
    /// Don't ask first about the machines of --tag or --all
    #[arg(short, long)]
    yes: bool,
}

#[derive(Debug, Default, clap::Args)]
pub struct Wanted {
    #[command(flatten)]
    chosen: Chosen,
    /// Leave it on the relay for machines that are off, to run if they're back within this long: 1d, 3d or 1w
    #[arg(long, value_name = "TIME")]
    wait: Option<String>,
    /// Don't wait for the results: only until the machines have it
    #[arg(long)]
    detach: bool,
    /// For programs to read
    #[arg(long)]
    json: bool,
}

impl Chosen {
    /// Each once.
    pub fn targets<'a>(&self, machines: &'a [Machine]) -> Result<Vec<&'a Machine>, String> {
        targets(machines, &self.words, &self.tag, self.all)
    }

    /// As it goes to the machines. `saved` is the script's own, if it has one.
    pub fn account(&self, saved: Option<String>) -> String {
        self.account.as_deref().map(crate::shell::account).or(saved).unwrap_or_else(|| "user".into())
    }
}

impl Wanted {
    /// On these, by their ids.
    pub fn on(machines: Vec<String>, what: What, wait: Option<&str>) -> Self {
        let (command, saved) = match what {
            What::Command(text) => (Some(text), None),
            What::Saved(name) => (None, Some(name)),
        };
        let chosen = Chosen { words: machines, command, saved, ..Chosen::default() };
        Self { chosen, wait: wait.map(str::to_owned), ..Self::default() }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    Command(String),
    Saved(String),
}

/// One that the account keeps on the relay.
#[derive(Debug, Clone, Deserialize)]
pub struct Saved {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub minutes: Option<u32>,
    #[serde(default)]
    pub account: Option<String>,
    #[serde(skip)]
    pub script: String,
}

/// By name. What another key sealed isn't there.
pub async fn saved(api: &Api, identity: &Identity) -> Result<Vec<Saved>, String> {
    #[derive(Deserialize)]
    struct Row {
        id: String,
        sealed: String,
    }
    let rows: Vec<Row> = api.get("/api/account/scripts").await.map_err(|error| error.to_string())?;
    let open = |Row { id, sealed }| {
        let (header, script) = saved::open(identity, &id, &from_base64(&sealed).ok()?).ok()?;
        Some(Saved { script, ..serde_json::from_str(&header).ok()? })
    };
    let mut all: Vec<Saved> = rows.into_iter().filter_map(open).collect();
    all.sort_by_key(|saved| saved.name.to_lowercase());
    Ok(all)
}

pub fn language_name(id: &str) -> &str {
    LANGUAGES.iter().find(|(known, _)| *known == id).map_or(id, |(_, name)| name)
}

/// What to run, as far as it's known without the machines.
#[derive(Debug)]
pub struct Script {
    pub text: String,
    pub name: String,
    pub language: Option<String>,
    pub minutes: Option<u32>,
    pub account: Option<String>,
}

/// By the end of the file's name.
fn language_of(path: &str) -> Option<&'static str> {
    match path.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
        "sh" | "bash" | "py" | "pl" | "rb" => Some("shell"),
        "ps1" => Some("powershell"),
        "bat" | "cmd" => Some("cmd"),
        _ => None,
    }
}

async fn read(wanted: &mut Chosen, api: &Api, identity: &Identity) -> Result<Script, String> {
    if let Some(text) = wanted.command.take() {
        return Ok(Script { name: name_of(&text), text, language: None, minutes: None, account: None });
    }
    if let Some(name) = &wanted.saved {
        let mut all = saved(api, identity).await?;
        let at = all.iter().position(|saved| saved.name.to_lowercase() == name.to_lowercase());
        let at = at.ok_or_else(|| format!("you have no saved script called {name}: `hawk scripts` lists them"))?;
        let Saved { name, language, minutes, account, script } = all.swap_remove(at);
        return Ok(Script { text: script, name, language, minutes, account });
    }
    let path = wanted.words.pop().ok_or("say on which machines, and then the script's file. `hawk run --help` has more")?;
    from_file(&path).map_err(|why| format!("the script's file comes last, and {why}"))
}

/// Windows' own programs say at the start how a text is written, and
/// PowerShell's `>` writes two bytes for each character.
fn decoded(text: Vec<u8>) -> Option<String> {
    if let Some(wide) = text.strip_prefix(b"\xff\xfe") {
        let units: Vec<u16> = wide.as_chunks().0.iter().map(|unit| u16::from_le_bytes(*unit)).collect();
        return String::from_utf16(&units).ok();
    }
    let text = String::from_utf8(text).ok()?;
    Some(text.strip_prefix('\u{feff}').map(str::to_owned).unwrap_or(text))
}

/// As it's run in this language. To a shell on Linux, how Windows ends a line
/// is part of the last word.
pub fn lines_for(language: &str, script: String) -> String {
    if language == "shell" { script.replace("\r\n", "\n") } else { script }
}

/// A file, or stdin if it's "-".
pub fn from_file(path: &str) -> Result<Script, String> {
    let text = if path == "-" {
        let mut text = Vec::new();
        std::io::stdin().lock().read_to_end(&mut text).map(|_| text)
    } else {
        std::fs::read(path)
    };
    let text = text.map_err(|error| format!("{path} can't be read: {error}"))?;
    let text = decoded(text).ok_or_else(|| format!("{path} isn't text"))?;
    let name = std::path::Path::new(path).file_name().filter(|_| path != "-");
    let name = name.map_or_else(|| name_of(&text), |name| name.to_string_lossy().chars().take(60).collect());
    // Its first line says what runs it, and only there does that count.
    let language = if text.starts_with("#!") { Some("shell") } else { language_of(path) };
    Ok(Script { text, name, language: language.map(str::to_owned), minutes: None, account: None })
}

/// Those asked for, each once.
fn targets<'a>(machines: &'a [Machine], names: &[String], tags: &[String], all: bool) -> Result<Vec<&'a Machine>, String> {
    let mut found: Vec<&Machine> = Vec::new();
    for name in names {
        found.push(find(machines, name)?);
    }
    for tag in tags {
        let has = |machine: &&Machine| machine.tags.iter().flatten().any(|one| one.to_lowercase() == tag.to_lowercase());
        let before = found.len();
        found.extend(machines.iter().filter(has));
        if found.len() == before {
            return Err(format!("no machine has the tag {tag}"));
        }
    }
    if all {
        found.extend(machines.iter().filter(|machine| machine.permissions.has_as_any(may::SCRIPTS)));
    }
    let mut seen = HashSet::new();
    found.retain(|machine| seen.insert(&machine.id));
    if found.is_empty() { Err("say on which machines: by name, with --tag, or --all".into()) } else { Ok(found) }
}

/// The first kind that all of those run.
pub fn guessed<'a>(kinds: impl Iterator<Item = &'a [String]>) -> Result<&'static str, String> {
    let on: Vec<_> = kinds.filter(|kinds| !kinds.is_empty()).collect();
    let all = |id: &str| on.iter().all(|kinds| kinds.iter().any(|one| one == id));
    LANGUAGES.iter().map(|(id, _)| *id).find(|id| all(id)).ok_or_else(|| {
        "these machines run different kinds of script, so say which this is, with --language: the others won't get it".into()
    })
}

/// The kinds a machine runs, now or once it's back, or why it doesn't get
/// any. `boxes` is where to leave one for those that are off, if it may wait.
pub fn kinds<'a>(machine: &'a Machine, boxes: Option<&'a HashMap<String, Mailbox>>) -> Result<&'a [String], String> {
    if machine.fleet.is_none() {
        Err("it hasn't been added to a fleet yet".into())
    } else if !machine.permissions.has_as_any(may::SCRIPTS) {
        Err("you may not run scripts on it".into())
    } else if machine.online {
        Ok(&machine.scripts)
    } else if let Some(boxes) = boxes {
        if !machine.permissions.has(may::SCRIPTS_WAIT) {
            return Err("it's offline, and you may not leave scripts there for later".into());
        }
        boxes.get(&machine.id).map(|one| one.scripts.as_slice()).ok_or_else(|| "it's offline, and never said where to leave scripts for it".into())
    } else {
        Err("it's offline".into())
    }
}

/// Why a machine can't be sent it.
pub fn unable(machine: &Machine, kinds: Result<&[String], String>, language: &str, account: &str) -> Option<String> {
    let has = |permission: String| machine.permissions.has(&permission);
    let kinds = match kinds {
        Ok(kinds) => kinds,
        Err(why) => return Some(why),
    };
    if kinds.is_empty() {
        Some("scripts are off there".into())
    } else if !kinds.iter().any(|one| one == language) {
        Some(format!("it doesn't run {} scripts", language_name(language)))
    } else if has(format!("{}@{account}", may::SCRIPTS)) {
        None
    } else if account.starts_with("account:") && has(format!("{}@password", may::SCRIPTS)) {
        Some("it takes that account's password, which hawk can't send yet: use the dashboard".into())
    } else if account == "user" {
        Some("you may only run them as another account there: say which with --as".into())
    } else {
        Some("you may not run them as that account there".into())
    }
}

/// From the person, wherever the script came from. None if nobody is there.
pub async fn ask(question: String) -> Option<String> {
    tokio::task::spawn_blocking(move || crate::system::ask(&question)).await.ok()?
}

/// What to run, if machines take one like that.
pub async fn script(chosen: &mut Chosen, api: &Api, identity: &Identity) -> Result<Script, String> {
    let script = read(chosen, api, identity).await?;
    fits(&script.text).map(|()| script)
}

pub fn fits(script: &str) -> Result<(), String> {
    if script.trim().is_empty() {
        Err("the script is empty".into())
    } else if script.len() > MAX_SCRIPT {
        Err("the script is too long: machines take 64 KB".into())
    } else {
        Ok(())
    }
}

/// Whether the relay keeps copies of the results, for the dashboard and the
/// app too.
pub async fn keeps_copies(api: &Api) -> Result<bool, String> {
    match api.get::<Value>("/api/account/results").await {
        Ok(_) => Ok(true),
        Err(ApiError::Refused { .. }) => Ok(false),
        Err(error) => Err(error.to_string()),
    }
}

/// Names the machines of a tag, or all of them, before it's done. False if
/// they'd rather not.
pub async fn sure_of(chosen: &Chosen, does: &str, name: &str, able: &[&Machine]) -> Result<bool, String> {
    if !chosen.all && chosen.tag.is_empty() || chosen.yes || able.is_empty() {
        return Ok(true);
    }
    let names = able.iter().map(|machine| {
        let name = clean(&machine.name);
        if machine.online { name } else { format!("{name} (off, once it's back)") }
    });
    let question = format!("{does} {} on {}: {}? [y/N] ", clean(name), count(able.len()), names.collect::<Vec<_>>().join(", "));
    let answer = ask(question).await.ok_or("nobody is there to ask whether that's for all of those: add --yes")?;
    Ok(matches!(answer.to_lowercase().as_str(), "y" | "yes"))
}

pub async fn run(link: &mut Link, mut wanted: Wanted) -> Result<ExitCode, String> {
    let chosen = &mut wanted.chosen;
    let script = script(chosen, &link.api, &link.identity).await?;
    link.ready().await?;
    let until = wanted.wait.as_deref().map(history::waits).transpose()?;
    let all = link.machines.clone();
    let machines = chosen.targets(&all)?;
    let boxes = match until {
        Some(_) if machines.iter().any(|machine| !machine.online) => Some(history::mailboxes(link, &machines).await?),
        Some(_) => Some(HashMap::new()),
        None => None,
    };
    let takes: Vec<_> = machines.into_iter().map(|machine| (machine, kinds(machine, boxes.as_ref()))).collect();
    let language = match chosen.language.clone().or(script.language) {
        Some(language) => language,
        None => guessed(takes.iter().filter_map(|(_, kinds)| kinds.as_deref().ok()))?.to_owned(),
    };
    let account = chosen.account(script.account);
    let alone = takes.len() == 1;
    let takes: Vec<(&Machine, Option<String>)> =
        takes.into_iter().map(|(machine, kinds)| (machine, unable(machine, kinds, &language, &account))).collect();

    let able: Vec<_> = takes.iter().filter(|(_, why)| why.is_none()).map(|(machine, _)| *machine).collect();
    if !sure_of(chosen, "Run", &script.name, &able).await? {
        return Ok(ExitCode::FAILURE);
    }
    let keeps = keeps_copies(&link.api).await?;
    let script_text = lines_for(&language, script.text);
    let order = Order {
        id: random::<16>().iter().map(|byte| format!("{byte:02x}")).collect(),
        name: script.name,
        language,
        minutes: chosen.minutes.or(script.minutes).unwrap_or(MINUTES),
        account,
        script: script_text,
    };
    let run: String = order.id.chars().take(8).collect();
    let (off, on): (Vec<_>, Vec<_>) = takes.into_iter().partition(|(machine, why)| why.is_none() && !machine.online);
    let left = match (until, &boxes) {
        (Some(until), Some(boxes)) => {
            let off: Vec<_> = off.iter().filter_map(|(machine, _)| Some((*machine, boxes.get(&machine.id)?))).collect();
            history::leave(link, &order, &off, until).await
        }
        _ => Vec::new(),
    };
    let sent = on.into_iter().map(|(machine, why)| {
        let sent = why.map_or_else(|| Ok(keeps.then(|| Handed::new(&link.identity, &machine.id))), Err);
        (machine, sent)
    });
    let runner = Runner::new(order, sent.collect(), alone && !wanted.json && !wanted.detach, Instant::now());
    let until = if wanted.detach { Until::Sent } else { Until::Over };
    let followed = Driver::new(link, runner, until, left).follow(alone, wanted.json).await?;
    Ok(tell(&followed, &wanted, alone, &run))
}

pub fn count(machines: usize) -> String {
    if machines == 1 { "1 machine".into() } else { format!("{machines} machines") }
}

/// What came of it, and what `hawk` ends with.
fn tell(followed: &Followed, wanted: &Wanted, alone: bool, run: &str) -> ExitCode {
    let results = followed.results();
    let of = |bucket| results.iter().filter(move |result| result.bucket() == bucket);
    let waits = of(Bucket::Waiting).count() > 0;
    if wanted.json {
        crate::print(&format!("{:#}\n", to_json(&results)));
    } else if wanted.detach && !followed.left {
        crate::print(&report(&results.iter().filter(|result| matches!(result.bucket(), Bucket::Failed | Bucket::Waiting)).cloned().collect::<Vec<_>>()));
        let sent = of(Bucket::Running).count() + of(Bucket::Done).count();
        if sent > 0 {
            eprintln!("Sent to {}. `hawk runs show {run}` shows how it goes.", count(sent));
        }
    } else if alone {
        let result = &results[0];
        if result.phase != Phase::Done && matches!(result.bucket(), Bucket::Failed | Bucket::Waiting) {
            let why = result.message.as_ref().map_or_else(String::new, |why| format!(": {}", clean(why)));
            eprintln!("{}: {}{why}", clean(&result.machine), result.title());
        }
    } else {
        crate::print(&report(&results));
        eprintln!("{}", summary(&results));
    }
    if waits && !wanted.json {
        eprintln!("`hawk runs show {run}` shows how it went, and `hawk runs stop {run}` takes it back.");
    }
    if followed.left {
        return ExitCode::from(130);
    }
    let code = match (&results[..], alone) {
        // As with ssh, its own.
        ([only], true) if only.phase == Phase::Done => only.code.and_then(|code| u8::try_from(code).ok()),
        _ if of(Bucket::Failed).count() > 0 => None,
        _ => Some(0),
    };
    code.map_or(ExitCode::FAILURE, ExitCode::from)
}

/// How long to go on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Until {
    /// Ctrl+C stops it on the machines, and the next one leaves.
    Over,
    /// The machines have it.
    Sent,
    /// It's over, or the person leaves with Ctrl+C: nothing is stopped.
    Left,
}

pub struct Followed {
    /// The person left before it was over.
    pub left: bool,
    pub runner: Runner,
    others: Vec<Outcome>,
}

impl Followed {
    pub fn results(&self) -> Vec<Outcome> {
        [self.runner.results(), self.others.clone()].concat()
    }
}

/// Says what the runner has to say, and the other way around.
pub struct Driver<'a> {
    link: &'a mut Link,
    runner: Runner,
    until: Until,
    /// On machines it has nothing to do with.
    others: Vec<Outcome>,
    /// When the next may be sent.
    free: Instant,
    progress: Progress,
}

impl<'a> Driver<'a> {
    pub fn new(link: &'a mut Link, runner: Runner, until: Until, others: Vec<Outcome>) -> Self {
        Self { link, runner, until, others, free: Instant::now(), progress: Progress::default() }
    }

    fn is_over(&self) -> bool {
        self.runner.wanted().is_empty() || self.until == Until::Sent && self.runner.is_sent()
    }

    /// `alone` if it's one machine, whose output is shown as it comes.
    pub async fn follow(mut self, alone: bool, quiet: bool) -> Result<Followed, String> {
        let left = self.wait(alone, quiet).await;
        self.link.client.watch_numbers(false);
        self.progress.show(None);
        self.show_printed();
        Ok(Followed { left: left?, runner: self.runner, others: self.others })
    }

    /// Until there's nothing more to come; true if the person left before.
    async fn wait(&mut self, alone: bool, quiet: bool) -> Result<bool, String> {
        let started = Instant::now();
        let (mut reach, mut stopped, mut told) = (HashSet::new(), false, false);
        let mut asking = None;
        let mut interrupted = crate::system::interrupts()?;
        let mut tick = tokio::time::interval(Duration::from_millis(500));
        while !self.is_over() {
            let wanted = self.runner.wanted();
            if wanted != reach {
                reach.clone_from(&wanted);
                self.link.client.watch_shells(wanted);
            }
            if self.runner.needs_code() && asking.is_none() {
                self.progress.show(None);
                asking = Some(tokio::spawn(confirm(Arc::clone(&self.link.api))));
            }
            tokio::select! {
                heard = self.link.next() => match heard {
                    Heard::Machine(machine, numbers) => self.runner.hear(&machine, numbers, Instant::now()),
                    Heard::Changed if matches!(self.link.state, State::Lost(_)) => self.runner.lost(Instant::now()),
                    Heard::Over(reason) => return Err(reason),
                    _ => {}
                },
                () = sleep_until(self.free.into()), if self.runner.has_said() => {
                    if let Some(said) = self.runner.next_said() {
                        self.send(said);
                    }
                }
                given = async { asking.as_mut().expect("it's asked").await }, if asking.is_some() => {
                    asking = None;
                    self.runner.code(given.unwrap_or(false), Instant::now());
                }
                _ = interrupted.recv() => {
                    if stopped || self.until != Until::Over {
                        return Ok(true);
                    }
                    stopped = true;
                    self.progress.show(None);
                    eprintln!("Stopping it. Ctrl+C again to leave now.");
                    self.runner.stop();
                }
                _ = tick.tick() => self.runner.give_up(Instant::now()),
            }
            self.show_printed();
            if alone && !told && !quiet && started.elapsed() > WORTH_SAYING {
                told = self.say_why_it_waits();
            } else if !alone && !quiet && asking.is_none() {
                let how = self.runner.waits_for().unwrap_or_else(|| summary(&[self.runner.results(), self.others.clone()].concat()));
                self.progress.show(Some(how));
            }
        }
        Ok(false)
    }

    fn say_why_it_waits(&self) -> bool {
        let Some(only) = self.runner.first().filter(|only| only.phase == Phase::Waiting) else { return false };
        let why = only.message.as_ref().map_or_else(|| "another script runs there first".to_owned(), |why| clean(why));
        eprintln!("{}: {why}", clean(&only.machine));
        true
    }

    fn send(&mut self, Said { machine, op, header, data }: Said) {
        // Sealed and as text, it's a third longer.
        let bytes = (data.len() as u64 + 200) * 4 / 3;
        self.free = self.free.max(Instant::now()) + Duration::from_micros(bytes * 1_000_000 / BYTES_PER_SECOND);
        match op {
            Some(op) => self.link.client.tell_shells(&machine, op, header, data),
            None => self.link.client.elevate(&machine),
        }
    }

    fn show_printed(&mut self) {
        let printed = self.runner.take_printed();
        if !printed.is_empty() {
            let mut out = std::io::stdout().lock();
            // Whoever read it may have had enough, as with `| head`.
            if out.write_all(&printed).and_then(|()| out.flush()).is_err() {
                self.runner.stop();
            }
        }
    }
}

/// A fresh code, if somebody is there to enter one.
pub async fn confirm(api: Arc<Api>) -> bool {
    while let Some(code) = ask("Code from your authenticator app: ".into()).await.filter(|code| !code.is_empty()) {
        match api.step_up(&code).await {
            Ok(()) => return true,
            Err(error) => eprintln!("{}", clean(&error.to_string())),
        }
    }
    false
}

/// `hawk scripts`.
pub async fn list(as_json: bool) -> Result<(), String> {
    let account = account::current().await?;
    let all = saved(&account.api, &account.identity).await?;
    if as_json {
        let one = |saved: &Saved| {
            json!({
                "name": saved.name, "language": saved.language, "minutes": saved.minutes, "account": saved.account,
                "script": saved.script,
            })
        };
        crate::print(&format!("{:#}\n", all.iter().map(one).collect::<Value>()));
    } else if all.is_empty() {
        eprintln!("No saved scripts. Save one on the dashboard's Scripts page, or the app's.");
    } else {
        let width = all.iter().map(|saved| saved.name.chars().count()).max().unwrap_or(0);
        for saved in &all {
            let language = language_name(saved.language.as_deref().unwrap_or("shell"));
            crate::print(&format!("{:width$}  {language}\n", clean(&saved.name)));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use hawk_client::fleet::Permissions;

    use super::*;
    use crate::machines::tests::machine;

    fn runs(name: &str, languages: &[&str], may: &str) -> Machine {
        let mut machine = machine(name, true);
        machine.scripts = languages.iter().map(|one| (*one).to_owned()).collect();
        machine.permissions = Permissions::read(may).unwrap();
        machine
    }

    #[test]
    fn machines_by_name_tag_or_all_and_each_once() {
        let mut none = machine("Watched", true);
        none.tags = None;
        let machines = [runs("A", &["shell"], "scripts.run@user"), runs("B", &["cmd"], "scripts.run@user"), none];
        let names = |names: &[&str], tags: &[&str], all| {
            let owned = |all: &[&str]| all.iter().map(|one| (*one).to_owned()).collect::<Vec<_>>();
            targets(&machines, &owned(names), &owned(tags), all)
                .map(|found| found.iter().map(|machine| machine.name.clone()).collect::<Vec<_>>())
        };
        assert_eq!(names(&["b"], &["HOME"], false).unwrap(), ["B", "A"]);
        assert_eq!(names(&[], &[], true).unwrap(), ["A", "B"]);
        assert!(names(&[], &["work"], false).unwrap_err().contains("the tag work"));
        assert!(names(&[], &[], false).unwrap_err().contains("on which machines"));
    }

    #[test]
    fn the_kind_is_what_all_of_them_run() {
        let linux = runs("A", &["shell"], "scripts.run@user");
        let windows = runs("B", &["powershell", "cmd"], "scripts.run@user");
        let guessed = |machines: &[&Machine]| guessed(machines.iter().map(|machine| machine.scripts.as_slice()));
        assert_eq!(guessed(&[&linux]), Ok("shell"));
        assert_eq!(guessed(&[&windows]), Ok("powershell"));
        assert!(guessed(&[&linux, &windows]).is_err());
        assert_eq!(language_of("a/Clean Up.PS1"), Some("powershell"));
        assert_eq!(language_of("run.bat"), Some("cmd"));
        assert_eq!(language_of("run"), None);
        assert_eq!(decoded(b"\xef\xbb\xbf#!/bin/sh".to_vec()).unwrap(), "#!/bin/sh");
        assert_eq!(decoded(b"\xff\xfel\0s\0\xe9\0".to_vec()).unwrap(), "ls\u{e9}");
        assert_eq!(decoded(b"\xff\xfe\x00\xd8".to_vec()), None);
        assert_eq!(lines_for("shell", "a\r\nb\n".into()), "a\nb\n");
        assert_eq!(lines_for("cmd", "a\r\n".into()), "a\r\n");
    }

    #[test]
    fn why_a_machine_doesnt_get_it() {
        let unable = |machine: &Machine, language: &str, account: &str| unable(machine, kinds(machine, None), language, account);
        let pc = runs("PC", &["shell"], "scripts.run@user");
        assert_eq!(unable(&pc, "shell", "user"), None);
        assert_eq!(unable(&pc, "cmd", "user").unwrap(), "it doesn't run Command Prompt scripts");
        assert_eq!(unable(&pc, "shell", "system").unwrap(), "you may not run them as that account there");
        let root = runs("PC", &["shell"], "scripts.run@system");
        assert!(unable(&root, "shell", "user").unwrap().contains("--as"));
        let password = runs("PC", &["shell"], "scripts.run@password");
        assert!(unable(&password, "shell", "account:kim").unwrap().contains("password"));
        assert_eq!(unable(&runs("PC", &[], "scripts.run@user"), "shell", "user").unwrap(), "scripts are off there");
        assert_eq!(unable(&runs("PC", &["shell"], "screen.watch"), "shell", "user").unwrap(), "you may not run scripts on it");
    }

    #[test]
    fn one_that_is_off_gets_it_later_where_that_may_be() {
        let mut pc = runs("PC", &[], "scripts.run@user,scripts.wait");
        pc.online = false;
        fn why(machine: &Machine, boxes: Option<&HashMap<String, Mailbox>>) -> Option<String> {
            unable(machine, kinds(machine, boxes), "shell", "user")
        }
        assert_eq!(why(&pc, None).unwrap(), "it's offline");
        assert!(why(&pc, Some(&HashMap::new())).unwrap().contains("never said where"));
        let boxes = |scripts: &[&str]| {
            let key = Identity::generate();
            let signed = key.sign(hawk_client::waiting::mailbox(&pc.id, Identity::generate().public_key(), scripts, 5));
            HashMap::from([(pc.id.clone(), Mailbox::read(&pc.id, key.public_key(), &signed).unwrap())])
        };
        assert_eq!(why(&pc, Some(&boxes(&["shell"]))), None);
        assert_eq!(why(&pc, Some(&boxes(&["cmd"]))).unwrap(), "it doesn't run shell scripts");
        assert_eq!(why(&pc, Some(&boxes(&[]))).unwrap(), "scripts are off there");
        let mut watched = runs("PC", &[], "scripts.run@user");
        watched.online = false;
        assert!(why(&watched, Some(&boxes(&["shell"]))).unwrap().contains("may not leave"));
    }
}
