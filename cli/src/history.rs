//! Scripts that were sent before, and those that wait for a machine that's
//! off: `hawk runs`. The relay has both, sealed: the copies machines leave of
//! how theirs went (client's results.rs), and what they haven't taken yet
//! (client's waiting.rs). The machines themselves say the rest, such as what's
//! still running, if they're asked.

use std::collections::HashMap;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Instant;

use hawk_client::account::Identity;
use hawk_client::api::{Api, ApiError, Method};
use hawk_client::crypto::{from_base64, to_base64};
use hawk_client::fleets;
use hawk_client::may;
use hawk_client::protocol::Machine;
use hawk_client::results::{Key, Part};
use hawk_client::statement::Signed;
use hawk_client::trust;
use hawk_client::waiting::{self, Header, LONGEST, Mailbox};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::task::JoinSet;

use crate::groups::{columns, sure};
use crate::link::Link;
use crate::machines::clean;
use crate::results::{Bucket, Outcome, Phase, report, summary, to_json};
use crate::run::{Driver, Until, confirm, count, language_name};
use crate::runner::{Order, Runner, op};
use crate::times;

/// How many copies are read at a time.
const AT_ONCE: usize = 8;

/// Who told of it. The later ones know more.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum From {
    /// The relay, which holds it for its machine.
    Waiting,
    Machine,
    /// The relay has a copy of how it went, which this opens.
    Copy(String),
}

/// How it went on one machine. Its output is read later.
#[derive(Debug, Clone)]
pub struct On {
    pub outcome: Outcome,
    pub from: From,
}

#[derive(Debug, Clone)]
pub struct Past {
    pub id: String,
    pub name: String,
    pub language: String,
    pub account: String,
    /// Unix milliseconds; 0 if this key can't open what it is.
    pub sent: i64,
    /// Whose turn it was, if nobody sent it just then.
    pub schedule: Option<String>,
    /// Sent by this account.
    pub mine: bool,
    pub on: Vec<On>,
}

impl Past {
    pub fn outcomes(&self) -> Vec<Outcome> {
        self.on.iter().map(|on| on.outcome.clone()).collect()
    }

    pub fn has(&self, test: impl Fn(&On) -> bool) -> bool {
        self.on.iter().any(test)
    }

    pub fn is_left(&self) -> bool {
        self.has(|on| on.outcome.phase == Phase::Left)
    }

    /// Enough of its id to tell it from others. All turns of a schedule start
    /// with the same, and end with when they came.
    pub fn short(&self) -> String {
        let start = |most| self.id.chars().take(most).collect::<String>();
        match (&self.schedule, self.id.rsplit_once('-')) {
            (Some(_), Some((_, turn))) => format!("{}-{}", start(4), clean(turn)),
            _ => clean(&start(8)),
        }
    }

    pub fn machines(&self) -> String {
        match &self.on[..] {
            [] => String::new(),
            [one] => clean(&one.outcome.machine),
            [one, other] => format!("{}, {}", clean(&one.outcome.machine), clean(&other.outcome.machine)),
            all => count(all.len()),
        }
    }

    /// In a few words: of one machine, just how it went there.
    pub fn went(&self) -> String {
        match &self.on[..] {
            // Until when is said where there's room.
            [one] if one.outcome.phase != Phase::Left => one.outcome.title(),
            _ => summary(&self.outcomes()),
        }
    }

    pub fn when(&self, now: i64) -> String {
        if self.sent == 0 { String::new() } else { times::shown(self.sent / 1000, now) }
    }

    /// What it was: "Shell, as system, on a schedule".
    pub fn terms(&self) -> String {
        let account = match self.account.as_str() {
            "user" => None,
            account => Some(format!("as {}", clean(account.strip_prefix("account:").unwrap_or(account)))),
        };
        let language = (!self.language.is_empty()).then(|| clean(language_name(&self.language)));
        let schedule = self.schedule.as_ref().map(|_| "on a schedule".to_owned());
        let theirs = (!self.mine).then(|| "sent by someone else".to_owned());
        [language, account, schedule, theirs].into_iter().flatten().collect::<Vec<_>>().join(", ")
    }

    fn to_json(&self, outputs: bool) -> Value {
        let mut results = to_json(&self.outcomes());
        for result in results.as_array_mut().into_iter().flatten().filter_map(Value::as_object_mut).filter(|_| !outputs) {
            result.remove("output");
            result.remove("cut");
        }
        json!({
            "run": self.id, "name": self.name, "language": self.language, "account": self.account, "sent": self.sent,
            "schedule": self.schedule, "mine": self.mine, "results": results,
        })
    }
}

/// How one machine, or a copy of what it said, tells of a run.
pub fn outcome(machine: &Machine, run: &Value) -> Option<Outcome> {
    let number = |name: &str| run[name].as_i64();
    Some(Outcome {
        code: number("code"),
        message: run["message"].as_str().map(str::to_owned),
        started: number("started"),
        ended: number("ended"),
        cut: number("from").is_some_and(|from| from > 0),
        ..Outcome::new(machine, Phase::named(run["state"].as_str()?)?)
    })
}

/// Puts it with the same run's on other machines. Of one told of twice, what
/// whoever knows more said stays.
fn add(all: &mut Vec<Past>, id: &str, run: &Value, on: On) {
    let text = |name: &str| run[name].as_str();
    let at = all.iter().position(|past| past.id == id).unwrap_or_else(|| {
        all.push(Past {
            id: id.to_owned(),
            name: "Script".into(),
            language: String::new(),
            account: "user".into(),
            sent: 0,
            schedule: None,
            mine: true,
            on: Vec::new(),
        });
        all.len() - 1
    });
    let past = &mut all[at];
    if past.sent == 0 {
        past.name = text("name").unwrap_or("Script").to_owned();
        past.language = text("language").unwrap_or_default().to_owned();
        past.account = text("account").unwrap_or("user").to_owned();
        past.sent = run["sent"].as_i64().unwrap_or(0);
        past.schedule = text("schedule").map(str::to_owned);
        past.mine = run["mine"] != false;
    }
    match past.on.iter_mut().find(|known| known.outcome.id == on.outcome.id) {
        Some(known) if known.from <= on.from => *known = on,
        Some(_) => {}
        None => past.on.push(on),
    }
}

/// What only the machines said of it stays when the relay is asked again.
pub fn keep_told(all: &mut Vec<Past>, mut before: Past) {
    before.on.retain(|on| on.from == From::Machine);
    match all.iter_mut().find(|past| past.id == before.id) {
        Some(past) => {
            let new = before.on.into_iter().filter(|on| !past.on.iter().any(|known| known.outcome.id == on.outcome.id));
            past.on.extend(new.collect::<Vec<_>>());
        }
        None if !before.on.is_empty() => all.push(before),
        None => {}
    }
}

pub fn sorted(mut all: Vec<Past>) -> Vec<Past> {
    for past in &mut all {
        past.on.sort_by_key(|on| on.outcome.machine.to_lowercase());
    }
    all.sort_by(|a, b| b.sent.cmp(&a.sent).then_with(|| a.id.cmp(&b.id)));
    all
}

fn problem(told: &str) -> &'static str {
    match told {
        "expired" => "it wasn't back in time",
        "unreadable" => "the machine couldn't open it: it has a new key. Send it again",
        _ => "the machine refused it: your access may have changed since",
    }
}

#[derive(Deserialize)]
struct Address {
    machine: String,
    #[serde(flatten)]
    signed: Signed,
}

#[derive(Deserialize)]
struct Held {
    machine: String,
    run: String,
    key: String,
    about: String,
    until: i64,
    problem: Option<String>,
}

#[derive(Deserialize)]
struct Listed {
    mailboxes: Vec<Address>,
    scripts: Vec<Held>,
}

async fn waiting(api: &Api) -> Result<Listed, String> {
    api.get("/api/account/waiting").await.map_err(|error| error.to_string())
}

/// What the relay has, the newest first.
pub async fn look(api: &Api, identity: &Identity, machines: &[Machine]) -> Result<Vec<Past>, String> {
    #[derive(Deserialize)]
    struct Copy {
        machine: String,
        run: String,
        key: String,
        about: String,
    }
    let (copies, waiting) = tokio::join!(api.get("/api/account/results"), waiting(api));
    let copies: Vec<Copy> = match copies {
        // It isn't set up to keep any.
        Err(ApiError::Refused { status: 404, .. }) => Vec::new(),
        copies => copies.map_err(|error: ApiError| error.to_string())?,
    };
    let mut all = Vec::new();
    let named = |id: &str| machines.iter().find(|machine| machine.id == id);
    for Copy { machine, run, key, about } in copies {
        let open = || {
            let key = Key::unseal(identity, &machine, &from_base64(&key).ok()?).ok()?;
            let about = key.open(&run, Part::About, &from_base64(&about).ok()?).ok()?;
            serde_json::from_slice::<Value>(&about).ok().filter(|about| about["id"] == run.as_str())
        };
        // One sealed for a key this account had before stays closed.
        let (Some(machine), Some(about)) = (named(&machine), open()) else { continue };
        let Some(outcome) = outcome(machine, &about) else { continue };
        add(&mut all, &run, &about, On { outcome, from: From::Copy(key) });
    }
    for Held { machine, run, key, about, until, problem: told } in waiting?.scripts {
        let Some(known) = named(&machine) else { continue };
        let about = waiting::about(identity, &machine, &run, &key, &about).unwrap_or_default();
        let outcome = match told {
            Some(told) => Outcome::refused(known, problem(&told).into()),
            None => Outcome { until: Some(until), ..Outcome::new(known, Phase::Left) },
        };
        add(&mut all, &run, &about, On { outcome, from: From::Waiting });
    }
    Ok(sorted(all))
}

/// Reads what it printed from the relay's copies.
pub async fn read(api: &Arc<Api>, identity: &Identity, past: &mut Past) {
    #[derive(Deserialize)]
    struct Sealed {
        output: String,
    }
    let wanted = past.on.iter().enumerate().filter_map(|(at, on)| match &on.from {
        From::Copy(key) => Some((at, on.outcome.id.clone(), key.clone())),
        _ => None,
    });
    for some in wanted.collect::<Vec<_>>().chunks(AT_ONCE) {
        let mut reading = JoinSet::new();
        for (at, machine, key) in some.iter().cloned() {
            let (api, identity, run) = (Arc::clone(api), identity.clone(), past.id.clone());
            reading.spawn(async move {
                let sealed: Result<Sealed, _> = api.get(&format!("/api/account/results/{machine}/{run}")).await;
                let open = |sealed: Sealed| {
                    let key = Key::unseal(&identity, &machine, &from_base64(&key).ok()?).ok()?;
                    key.open(&run, Part::Output, &from_base64(&sealed.output).ok()?).ok()
                };
                let sealed = sealed.map_err(|error| error.to_string());
                (at, sealed.and_then(|sealed| open(sealed).ok_or_else(|| "it isn't what the machine sealed".into())))
            });
        }
        while let Some(read) = reading.join_next().await {
            let Ok((at, output)) = read else { continue };
            match output {
                Ok(output) => past.on[at].outcome.output = output,
                Err(why) => past.on[at].outcome.message = Some(format!("the relay's copy can't be read: {why}")),
            }
        }
    }
}

/// Takes it back from the relay, which has it for these machines no more.
pub async fn take_back(api: &Api, past: &Past) -> Result<String, String> {
    let held = past.on.iter().filter(|on| on.outcome.phase == Phase::Left);
    let mut names = Vec::new();
    for on in held {
        withdraw(api, &past.id, &on.outcome.id).await?;
        names.push(clean(&on.outcome.machine));
    }
    Ok(format!("Taken back: {} won't run it.", names.join(", ")))
}

async fn withdraw(api: &Api, run: &str, machine: &str) -> Result<(), String> {
    let gone = api.text(Method::DELETE, &format!("/api/machines/{machine}/waiting/{run}"), None::<&()>).await;
    gone.map(drop).map_err(|error| error.to_string())
}

/// Has the relay forget how it went. The machines keep theirs.
pub async fn forget(api: &Api, past: &Past) -> Result<String, String> {
    if past.has(|on| matches!(on.from, From::Copy(_))) {
        let gone = api.text(Method::DELETE, &format!("/api/account/results/{}", past.id), None::<&()>).await;
        gone.map_err(|error| error.to_string())?;
    }
    // Those that came to nothing are listed there too.
    for on in past.on.iter().filter(|on| on.from == From::Waiting && on.outcome.phase == Phase::Refused) {
        withdraw(api, &past.id, &on.outcome.id).await?;
    }
    Ok("The relay has no copy of it any more.".into())
}

/// Until when one left now may wait.
pub fn waits(text: &str) -> Result<i64, String> {
    let seconds = times::duration(text)?;
    if seconds > LONGEST { Err("a script can wait a week at most: 1w".into()) } else { Ok(crate::now() + seconds) }
}

/// Where to leave scripts for these machines, of those that said where, with
/// a key their fleet vouches for.
pub async fn mailboxes(link: &mut Link, machines: &[&Machine]) -> Result<HashMap<String, Mailbox>, String> {
    let mut found = HashMap::new();
    let mut lists = HashMap::new();
    for Address { machine, signed } in waiting(&link.api).await?.mailboxes {
        let Some(known) = machines.iter().find(|known| known.id == machine) else { continue };
        let Some(fleet) = &known.fleet else { continue };
        if !lists.contains_key(fleet) {
            let list = fleets::read(&link.api, fleet, None, link.seen.get(fleet).copied().unwrap_or(0)).await;
            let list = list.map_err(|error| format!("{}: {error}", clean(&known.name)))?;
            link.client.learn(list.clone());
            lists.insert(fleet.clone(), list);
        }
        let pinned = link.owners.get(&known.owner_email).and_then(|key| from_base64(key).ok());
        let trusted = match trust::check(&link.identity, known, &lists[fleet].fleet, pinned.as_deref()) {
            Ok(trusted) => trusted,
            Err(why) => {
                eprintln!("{}: {why}", clean(&known.name));
                continue;
            }
        };
        if let Some(key) = &trusted.first_seen_owner {
            link.met(&known.owner_email, to_base64(key));
        }
        if let Some(mailbox) = Mailbox::read(&machine, trusted.key(), &signed) {
            found.insert(machine, mailbox);
        }
    }
    Ok(found)
}

/// Leaves it on the relay for each of these machines. Asks for a code once,
/// if that takes one.
pub async fn leave(link: &Link, order: &Order, machines: &[(&Machine, &Mailbox)], until: i64) -> Vec<Outcome> {
    let header = Header {
        name: order.name.clone(),
        language: order.language.clone(),
        minutes: order.minutes,
        account: Some(order.account.clone()),
        copy: None,
    };
    let mut confirmed = true;
    let mut all = Vec::new();
    // To the millisecond, as machines have it: the list is in that order.
    let sent = jiff::Timestamp::now().as_millisecond();
    for (machine, mailbox) in machines {
        let sealed = waiting::leave(&link.identity, mailbox, &order.id, &header, order.script.as_bytes(), sent, until);
        let Ok(sealed) = sealed else {
            all.push(Outcome::refused(machine, "it couldn't be sealed for that machine".into()));
            continue;
        };
        let path = format!("/api/machines/{}/waiting/{}", machine.id, order.id);
        all.push(loop {
            match link.api.text(Method::PUT, &path, Some(&sealed)).await {
                Ok(_) => break Outcome { until: Some(until), ..Outcome::new(machine, Phase::Left) },
                Err(ApiError::Refused { step_up: true, .. }) => {
                    confirmed = confirmed && confirm(Arc::clone(&link.api)).await;
                    if !confirmed {
                        break Outcome::refused(machine, "it wasn't confirmed with a code".into());
                    }
                }
                Err(error) => break Outcome::refused(machine, error.to_string()),
            }
        });
    }
    all
}

pub fn may_ask(machine: &Machine) -> bool {
    machine.online && !machine.single_view && !machine.scripts.is_empty() && machine.permissions.has_as_any(may::SCRIPTS)
}

/// Has the machines that are on say what they ran, beside what's known.
pub async fn ask(link: &mut Link, all: Vec<Past>) -> Result<Vec<Past>, String> {
    let machines: Vec<Machine> = link.machines.iter().filter(|machine| may_ask(machine)).cloned().collect();
    if machines.is_empty() {
        return Ok(all);
    }
    let question = |machine| (machine, vec![(op::RUNS, json!({ "id": "runs" }), Vec::new())]);
    let runner = Runner::asking("runs", machines.iter().map(question).collect(), Instant::now());
    let followed = Driver::new(link, runner, Until::Left, Vec::new()).follow(false, false).await?;
    if followed.left {
        return Err("nothing was asked any further".into());
    }
    Ok(with_told(all, &machines, followed.runner.answers()))
}

fn with_told(mut all: Vec<Past>, machines: &[Machine], told: Vec<(Outcome, Vec<Value>)>) -> Vec<Past> {
    for (said, runs) in told {
        if let Some(why) = &said.message {
            eprintln!("{}: {}", clean(&said.machine), clean(why));
        }
        let Some(machine) = machines.iter().find(|machine| machine.id == said.id) else { continue };
        for run in &runs {
            if let (Some(id), Some(outcome)) = (run["id"].as_str(), outcome(machine, run)) {
                add(&mut all, id, run, On { outcome, from: From::Machine });
            }
        }
    }
    sorted(all)
}

/// The newest of that name, or the one whose id starts like that. Without
/// either, the newest of all.
fn find<'a>(all: &'a [Past], wanted: Option<&str>) -> Result<Option<&'a Past>, String> {
    let Some(wanted) = wanted.map(str::trim) else { return Ok(all.first()) };
    let name = wanted.to_lowercase();
    if let Some(named) = all.iter().find(|past| past.name.to_lowercase() == name) {
        return Ok(Some(named));
    }
    let found: Vec<_> = all.iter().filter(|past| !wanted.is_empty() && (past.short() == wanted || past.id.starts_with(wanted))).collect();
    match found[..] {
        [] => Ok(None),
        [one] => Ok(Some(one)),
        _ => Err(format!("{} runs start with {wanted}: type more of it", found.len())),
    }
}

/// The machines are only asked if they have to be: it can take a code.
async fn one(link: &mut Link, wanted: Option<&str>, asks: bool) -> Result<Past, String> {
    link.ready().await?;
    let mut all = look(&link.api, &link.identity, &link.machines).await?;
    if asks || find(&all, wanted)?.is_none() {
        all = ask(link, all).await?;
    }
    find(&all, wanted)?.cloned().ok_or_else(|| match wanted {
        Some(wanted) => format!("there's no run called {wanted}: `hawk runs` lists them"),
        None => "nothing ran yet".into(),
    })
}

/// `hawk runs`.
#[derive(clap::Args)]
#[command(args_conflicts_with_subcommands = true)]
pub struct Runs {
    #[command(subcommand)]
    task: Option<Task>,
    /// Have the machines say what they ran too: what's still running, and what the relay has no copy of
    #[arg(long)]
    ask: bool,
    /// For programs to read
    #[arg(long)]
    json: bool,
}

#[derive(clap::Subcommand)]
enum Task {
    /// Show what one printed, or follow it if it's still running
    Show {
        /// Its name, or its id as `hawk runs` lists it; the newest one if you don't say
        run: Option<String>,
        /// Have the machines say how it's going too, not just the relay
        #[arg(long)]
        ask: bool,
        /// For programs to read
        #[arg(long)]
        json: bool,
    },
    /// Stop one where it runs, and take it back where it waits
    Stop {
        /// Its name, or its id
        run: String,
    },
    /// Delete the relay's copy of how one went. The machines keep theirs
    Remove {
        /// Its name, or its id
        run: String,
        /// Don't ask first
        #[arg(short, long)]
        yes: bool,
    },
}

pub async fn runs(link: &mut Link, wanted: Runs) -> Result<ExitCode, String> {
    match wanted.task {
        None => list(link, wanted.ask, wanted.json).await.map(|()| ExitCode::SUCCESS),
        Some(Task::Show { run, ask, json }) => show(link, run.as_deref(), ask, json).await,
        Some(Task::Stop { run }) => stop(link, &run).await,
        Some(Task::Remove { run, yes }) => {
            link.ready().await?;
            let all = look(&link.api, &link.identity, &link.machines).await?;
            let past = find(&all, Some(&run))?.ok_or_else(|| format!("the relay has nothing called {run}"))?;
            if past.is_left() {
                return Err(format!("it still waits for a machine: `hawk runs stop {}` takes it back", past.short()));
            }
            sure(&format!("Delete the relay's copy of {}, from {}?", clean(&past.name), past.when(crate::now())), yes).await?;
            eprintln!("{}", forget(&link.api, past).await?);
            Ok(ExitCode::SUCCESS)
        }
    }
}

async fn list(link: &mut Link, asks: bool, as_json: bool) -> Result<(), String> {
    link.ready().await?;
    let mut all = look(&link.api, &link.identity, &link.machines).await?;
    if asks {
        all = ask(link, all).await?;
    }
    if as_json {
        crate::print(&format!("{:#}\n", all.iter().map(|past| past.to_json(false)).collect::<Value>()));
    } else if all.is_empty() {
        eprintln!("The relay has no copies of how scripts went. `hawk runs --ask` has the machines say what they ran.");
    } else {
        let now = crate::now();
        let mut rows = vec![["RUN", "NAME", "SENT", "MACHINES", "RESULT"].map(str::to_owned).to_vec()];
        rows.extend(all.iter().map(|past| vec![past.short(), clean(&past.name), past.when(now), past.machines(), past.went()]));
        crate::print(&columns(&rows));
    }
    Ok(())
}

pub async fn show(link: &mut Link, wanted: Option<&str>, asks: bool, as_json: bool) -> Result<ExitCode, String> {
    let mut past = one(link, wanted, asks).await?;
    let api = Arc::clone(&link.api);
    read(&api, &link.identity, &mut past).await;
    if !as_json {
        let when = Some(past.when(crate::now())).filter(|when| !when.is_empty()).map(|when| format!("sent {when}"));
        let all = [Some(clean(&past.name)), when, Some(past.terms()).filter(|terms| !terms.is_empty())];
        eprintln!("{}", all.into_iter().flatten().collect::<Vec<_>>().join(", "));
    }
    let alone = past.on.len() == 1;
    let (theirs, known): (Vec<_>, Vec<_>) = past.on.drain(..).partition(|on| on.from == From::Machine);
    let outcomes = |all: Vec<On>| all.into_iter().map(|on| on.outcome).collect::<Vec<_>>();
    let (theirs, known) = (outcomes(theirs), outcomes(known));
    let mut streamed = false;
    let (left, results) = if theirs.is_empty() {
        (false, known)
    } else {
        streamed = alone && !as_json;
        let runner = Runner::watch(past.id.clone(), theirs, streamed, Instant::now());
        let followed = Driver::new(link, runner, Until::Left, known).follow(streamed, as_json).await?;
        (followed.left, followed.results())
    };
    if as_json {
        past.on = results.into_iter().map(|outcome| On { outcome, from: From::Machine }).collect();
        crate::print(&format!("{:#}\n", past.to_json(true)));
    } else if let ([one], true) = (&results[..], alone) {
        if !streamed {
            crate::print(&one.text());
        }
        let why = one.message.as_ref().map_or_else(String::new, |why| format!(": {}", clean(why)));
        eprintln!("{}: {}{why}", clean(&one.machine), one.title());
    } else {
        crate::print(&report(&results));
        eprintln!("{}", summary(&results));
    }
    Ok(if left { ExitCode::from(130) } else { ExitCode::SUCCESS })
}

async fn stop(link: &mut Link, wanted: &str) -> Result<ExitCode, String> {
    // The relay can't say where it runs.
    let past = one(link, Some(wanted), true).await?;
    let going: Vec<_> = past.on.iter().filter(|on| on.from == From::Machine && on.outcome.phase.is_going()).collect();
    if going.is_empty() && !past.is_left() {
        return Err(format!("{} doesn't run or wait anywhere", clean(&past.name)));
    }
    if past.is_left() {
        eprintln!("{}", take_back(&link.api, &past).await?);
    }
    if going.is_empty() {
        return Ok(ExitCode::SUCCESS);
    }
    let going = going.into_iter().map(|on| on.outcome.clone()).collect();
    let mut runner = Runner::watch(past.id.clone(), going, false, Instant::now());
    runner.stop();
    let followed = Driver::new(link, runner, Until::Left, Vec::new()).follow(false, false).await?;
    let results = followed.results();
    for result in &results {
        eprintln!("{}: {}", clean(&result.machine), result.title());
    }
    let over = results.iter().all(|result| result.bucket() != Bucket::Running);
    Ok(if over { ExitCode::SUCCESS } else { ExitCode::FAILURE })
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::machines::tests::machine;

    fn run(id: &str, name: &str, state: &str, sent: i64) -> Value {
        json!({ "id": id, "name": name, "language": "shell", "state": state, "code": 0, "sent": sent, "length": 3, "account": "system" })
    }

    fn on(name: &str, state: &str, from: From) -> On {
        On { outcome: outcome(&machine(name, true), &run("", "", state, 0)).unwrap(), from }
    }

    /// One that's done, one that waits for a machine, and one that still runs.
    pub fn some() -> Vec<Past> {
        let mut all = Vec::new();
        add(&mut all, "aaaa1111-1", &run("aaaa1111-1", "Update", "done", 5_000_000), on("web", "done", From::Copy("key".into())));
        add(&mut all, "aaaa2222-2", &run("aaaa2222-2", "Backup", "waiting", 4_000_000), {
            let left = Outcome { until: Some(9_000), ..Outcome::new(&machine("db", false), Phase::Left) };
            On { outcome: left, from: From::Waiting }
        });
        add(&mut all, "bbbb3333-3", &run("bbbb3333-3", "Long", "running", 6_000_000), on("nas", "running", From::Machine));
        sorted(all)
    }

    #[test]
    fn one_run_on_several_machines_by_whoever_knows_more() {
        let mut all = Vec::new();
        let told = run("r", "Update", "running", 5);
        // Left with a key that's gone: nothing is known of it but that.
        add(&mut all, "r", &Value::Null, on("db", "waiting", From::Waiting));
        assert_eq!((all[0].name.as_str(), all[0].sent), ("Script", 0));
        add(&mut all, "r", &told, on("web", "done", From::Copy("key".into())));
        add(&mut all, "r", &told, on("web", "running", From::Machine));
        add(&mut all, "r", &told, on("db", "running", From::Machine));
        let states: Vec<_> = all[0].on.iter().map(|on| (on.outcome.machine.as_str(), on.outcome.phase)).collect();
        assert_eq!(states, [("db", Phase::Running), ("web", Phase::Done)]);
        assert_eq!((all.len(), all[0].name.as_str(), all[0].terms().as_str()), (1, "Update", "shell, as system"));
        assert_eq!((all[0].machines().as_str(), all[0].went().as_str()), ("db, web", "1 running, 1 done"));

        // The relay alone knows less, and that stays.
        let mut again = Vec::new();
        add(&mut again, "r", &told, on("web", "done", From::Copy("key".into())));
        keep_told(&mut again, all.remove(0));
        assert_eq!(again[0].on.len(), 2);
    }

    #[test]
    fn found_by_name_or_the_start_of_its_id() {
        let all = some();
        let found = |wanted| find(&all, wanted).map(|past| past.map(|past| past.name.clone()));
        assert_eq!(found(None), Ok(Some("Long".into())));
        assert_eq!(found(Some("backup")), Ok(Some("Backup".into())));
        assert_eq!(found(Some("aaaa1")), Ok(Some("Update".into())));
        assert_eq!(found(Some("cccc")), Ok(None));
        assert!(found(Some("aaaa")).unwrap_err().contains("2 runs"));
        let turn = Past { id: "0123456789abcdef0123-202703010300".into(), schedule: Some("0123456789abcdef0123".into()), ..all[0].clone() };
        assert_eq!(turn.short(), "0123-202703010300");
        assert_eq!(find(std::slice::from_ref(&turn), Some(&turn.short())).unwrap().unwrap().id, turn.id);
        assert!(waits("8d").is_err() && waits("1w").is_ok());
    }
}
