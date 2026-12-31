//! Scripts sent to this machine (docs/roadmap/023): run one at a time, as
//! whoever is signed in (account.rs), with the output kept for whoever sent
//! them. They come over the shell channel, from whoever may run them.
//!
//!   viewer -> machine                         machine -> viewer
//!   run   {id, name, language, minutes,       state  {id, state, ...}
//!          length, copy?} + its start        output {id, offset} + bytes
//!   part  {id, offset} + the rest of it       runs   {id, last} + JSON
//!   watch {id, offset}                        error  {id, message}
//!   ack   {id, received}
//!   stop  {id}
//!   runs  {id}
//!
//! And for those that run by themselves (schedule.rs), from whoever may have
//! them do so; the owner has everyone's, and others their own:
//!
//!   schedule   {id, name, language,           scheduled {id, last} + JSON
//!               minutes, when, catch_up,      script    {id, offset, length}
//!               paused, length, copy?}                  + bytes
//!               + its start
//!   schedules  {id}
//!   unschedule {id}
//!   pause      {id, paused}
//!   script     {id}
//!
//! `part` goes on with a schedule as with a run. One sent again replaces what
//! it was. Each of its turns is a run like any other of its author's, which says
//! which schedule it was; one that comes while the last still runs is passed over.
//!
//! The same numbers and names are in agent/windows/service/scripts.hpp and
//! dashboard/src/scripts/protocol.ts: change them together.
//!
//! A run belongs to the account that sent it, under the id its app chose:
//! sent twice, it runs once. A program is never held up by who watches it:
//! only the last [`KEEP`] bytes are kept, and offsets skip what's gone (a
//! state's `from` is where what's left starts).
//!
//! With `copy` ([`Handed`]), on a run or a schedule, this machine also leaves
//! a copy of how it went on the relay, sealed for that account, for when this
//! machine is off. It's sent until the relay says it has it.
//!
//! One can also be left for this machine while it's off (waiting.rs).

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fs::OpenOptions;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use hawk_client::crypto::to_base64;
use hawk_client::may;
use hawk_client::results::{Handed, Part};
use jiff::civil::DateTime;
use jiff::tz::TimeZone;
use rustix::process::{Pid, Signal, WaitId, WaitIdOptions, kill_process_group, waitid};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::net::unix::pipe;
use tokio::process::{Child, Command};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinSet;

use crate::access::{Access, Admission};
use crate::account::{Account, Accounts, As, shown};
use crate::config::Config;
use crate::hub::Message;
use crate::pty::{CHUNK, exit_code};
use crate::schedule::{self, When};
use crate::shells::Reply;
use crate::state::ScriptFolder;
use crate::waiting::{Left, Mailbox, Taken, Verdict};

pub mod op {
    pub const RUN: u8 = 32;
    pub const PART: u8 = 33;
    pub const WATCH: u8 = 34;
    pub const ACK: u8 = 35;
    pub const STOP: u8 = 36;
    pub const RUNS: u8 = 37;
    pub const SCHEDULE: u8 = 38;
    pub const SCHEDULES: u8 = 39;
    pub const UNSCHEDULE: u8 = 40;
    pub const PAUSE: u8 = 41;
    pub const SCRIPT: u8 = 42;
    pub const STATE: u8 = 48;
    pub const OUTPUT: u8 = 49;
    pub const LISTED: u8 = 50;
    pub const ERROR: u8 = 51;
    pub const SCHEDULED: u8 = 52;
    pub const TEXT: u8 = 53;
}

/// What this machine runs, as its hello lists it: a script for whatever its
/// first line names, or for bash.
pub const LANGUAGES: [&str; 1] = ["shell"];

const MAX_SCRIPT: usize = 64 * 1024;
/// The last of the output, which is where an error usually is.
const KEEP: usize = 256 * 1024;
/// Sent to a viewer and not yet acknowledged.
const WINDOW: u64 = 128 * 1024;
const MAX_WAITING: usize = 5;
const MAX_UPLOADS: usize = 4;
/// Runs remembered, output and all.
const MAX_RUNS: usize = 100;
/// Of them, those of one schedule: an hourly one would push out all others.
const MAX_TURNS: usize = 30;
const MAX_SCHEDULES: usize = 20;
/// Room for [`schedule::run_id`] in a run's.
const MAX_SCHEDULE_ID: usize = 24;
const MAX_NAME: usize = 80;
const MAX_MINUTES: u32 = 24 * 60;
/// The key a copy goes with, in base64.
const MAX_HANDED: usize = 170;
/// Without a word from the relay, a copy is sent again after this.
const UNHEARD: Duration = Duration::from_secs(120);
/// How long a script has to end once it's asked to.
const GRACE: Duration = Duration::from_secs(3);
/// Where a script is while it runs as someone else. Gone with the service.
const LENT: &str = "/run/hawk-agent";
/// Of the listing, in one message: well under [`CHUNK`].
const LISTED_AT_ONCE: usize = 20;
const NOT_AS_ROOT: &str = "this machine doesn't let you run scripts as root";
const NOT_ANY: &str = "you may not run scripts as that account on this machine";
const NO_SCHEDULE: &str = "this machine doesn't have that schedule any more";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Waiting,
    Running,
    /// It ended by itself, well or not: `code` says.
    Done,
    TimedOut,
    Stopped,
    /// It couldn't be started.
    Failed,
    /// The agent, or the computer, went down meanwhile.
    Interrupted,
}

impl State {
    fn is_over(self) -> bool {
        !matches!(self, Self::Waiting | Self::Running)
    }
}

/// One run, as it's kept on disk.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Record {
    pub id: String,
    /// The identity key of the account that sent it, base64.
    pub by: String,
    pub name: String,
    pub language: String,
    pub minutes: u32,
    pub state: State,
    pub code: Option<i32>,
    /// Why, where the state and the code don't say.
    pub message: Option<String>,
    /// Unix milliseconds.
    pub sent: i64,
    pub started: Option<i64>,
    pub ended: Option<i64>,
    /// Bytes it printed; more than are kept, maybe.
    pub length: u64,
    /// Whose turn it was, if nobody sent it just then.
    #[serde(default)]
    pub schedule: Option<String>,
    /// What to seal a copy for the relay with, until it has one.
    #[serde(default)]
    copy: Option<Handed>,
    account: As,
}

/// A script that runs by itself, as it's kept on disk.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Schedule {
    id: String,
    /// The owner's identity key, base64.
    by: String,
    name: String,
    language: String,
    minutes: u32,
    when: When,
    /// Whether one missed while the computer was off is made up for.
    catch_up: bool,
    paused: bool,
    /// Its last turn, run or not; or when it was set, on the wall.
    taken: DateTime,
    script: String,
    #[serde(default)]
    copy: Option<Handed>,
    account: As,
}

/// The end of what a script printed.
#[derive(Default)]
struct Tail {
    kept: Vec<u8>,
    /// Bytes before it that are gone.
    start: u64,
}

impl Tail {
    fn append(&mut self, data: &[u8]) {
        self.kept.extend_from_slice(data);
        // Now and then rather than every time: it moves everything kept.
        if self.kept.len() > KEEP * 2 {
            self.trim();
        }
    }

    fn trim(&mut self) {
        let extra = self.kept.len().saturating_sub(KEEP);
        self.kept.drain(..extra);
        self.start += extra as u64;
    }

    fn end(&self) -> u64 {
        self.start + self.kept.len() as u64
    }

    /// Some of it from `offset` on, and where that really starts.
    fn read(&self, offset: u64) -> Option<(u64, &[u8])> {
        let offset = offset.max(self.start);
        let rest = self.kept.get(usize::try_from(offset - self.start).ok()?..).filter(|rest| !rest.is_empty())?;
        Some((offset, &rest[..rest.len().min(CHUNK)]))
    }
}

struct Watch {
    sent: u64,
    acked: u64,
    /// The one who sent it, and not this machine's owner looking on.
    mine: bool,
}

struct Run {
    record: Record,
    /// Who sent it, and on what terms, until it's over.
    terms: Option<Admission>,
    /// None when it's over and nobody reads it: it's on disk.
    output: Option<Tail>,
    watchers: HashMap<u64, Watch>,
    /// Dropping it, or sending why, ends the script.
    stop: Option<oneshot::Sender<()>>,
    /// Why it's being stopped, if anyone but its sender did.
    reason: Option<String>,
}

struct Upload {
    record: Record,
    /// For one that's to run by itself.
    schedule: Option<(When, bool, bool)>,
    length: usize,
    script: Vec<u8>,
}

#[derive(Debug)]
pub struct Event {
    serial: u64,
    what: What,
}

#[derive(Debug)]
enum What {
    Output(Vec<u8>),
    /// Nothing comes after it.
    Ended(State, Option<i32>),
}

pub struct Scripts {
    folder: ScriptFolder,
    accounts: Accounts,
    /// Whether the config allows them as root.
    system: bool,
    /// By number, in the order they came.
    runs: BTreeMap<u64, Run>,
    waiting: VecDeque<u64>,
    running: Option<u64>,
    /// By number.
    schedules: BTreeMap<u64, Schedule>,
    /// By viewer and the run's id: scripts still on their way here.
    uploads: HashMap<(u64, String), Upload>,
    tasks: JoinSet<()>,
    tell: mpsc::Sender<Event>,
    events: mpsc::Receiver<Event>,
    /// The copy the relay hasn't answered yet, and since when.
    copying: Option<(u64, Instant)>,
    mailbox: Mailbox,
    /// The key the relay was told, on this connection.
    published: Option<Vec<u8>>,
    /// Left for this machine, and not dealt with yet.
    held: Vec<Left>,
}

/// What came of what was left here.
#[derive(Default)]
pub struct Dealt {
    /// For the relay.
    pub say: Vec<Value>,
    pub replies: Vec<Reply>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Header {
    id: String,
    name: String,
    language: String,
    minutes: u32,
    length: usize,
    offset: u64,
    received: u64,
    when: When,
    catch_up: bool,
    paused: bool,
    copy: Option<Handed>,
    account: Option<String>,
}

pub fn now() -> i64 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    i64::try_from(now.as_millis()).unwrap_or(i64::MAX)
}

fn message(op: u8, header: &Value, data: &[u8]) -> Message {
    Message { op, header: header.to_string().into_bytes(), data: data.to_vec() }
}

fn error(viewer: u64, id: &str, text: &str) -> Reply {
    tracing::info!("viewer {viewer}: {text}");
    (viewer, message(op::ERROR, &json!({ "id": id, "message": text }), &[]))
}

/// A name to show, whatever was sent as one.
fn tidy(name: &str) -> String {
    let name: String = name.chars().filter(|letter| !letter.is_control()).take(MAX_NAME).collect();
    let name = name.trim();
    if name.is_empty() { "Script".to_owned() } else { name.to_owned() }
}

impl Record {
    /// As viewers get it. Never whose it is, but whether it's theirs.
    fn shown(&self, mine: bool) -> Value {
        json!({
            "id": self.id, "name": self.name, "language": self.language, "minutes": self.minutes, "state": self.state,
            "code": self.code, "message": self.message, "sent": self.sent, "started": self.started, "ended": self.ended,
            "length": self.length, "mine": mine, "schedule": self.schedule, "account": self.account,
        })
    }
}

impl Scripts {
    pub fn new(folder: ScriptFolder, accounts: Accounts, config: &Config) -> Self {
        let (tell, events) = mpsc::channel(32);
        let mut runs = BTreeMap::new();
        for (serial, mut record) in folder.load::<Record>() {
            if !record.state.is_over() {
                record.state = State::Interrupted;
                save(&folder, serial, &record);
            }
            runs.insert(serial, Run::over(record));
        }
        let schedules = folder.schedules().into_iter().collect();
        let mailbox = folder.mailbox();
        Self {
            folder,
            accounts,
            system: config.root_shells(),
            runs,
            schedules,
            waiting: VecDeque::new(),
            running: None,
            uploads: HashMap::new(),
            tasks: JoinSet::new(),
            tell,
            events,
            copying: None,
            mailbox,
            published: None,
            held: Vec::new(),
        }
    }

    /// What it changes, from now on.
    pub fn follow(&mut self, config: &Config) {
        self.system = config.root_shells();
    }

    /// For [`Self::on_event`]. Dropping the future loses nothing.
    pub async fn next_event(&mut self) -> Event {
        self.events.recv().await.expect("this end keeps a sender")
    }

    pub fn on_event(&mut self, event: Event) -> Vec<Reply> {
        let Some(run) = self.runs.get_mut(&event.serial) else { return Vec::new() };
        match event.what {
            What::Output(data) => {
                let output = run.output.get_or_insert_default();
                output.append(&data);
                run.record.length = output.end();
                run.pump_all()
            }
            What::Ended(state, code) => self.finish(event.serial, state, code),
        }
    }

    /// What a viewer asked, and what to answer.
    pub fn handle(&mut self, viewer: u64, who: &Admission, asked: Message) -> Vec<Reply> {
        let Ok(header) = serde_json::from_slice::<Header>(&asked.header) else { return Vec::new() };
        let valid = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'-';
        if !(1..=40).contains(&header.id.len()) || !header.id.bytes().all(valid) {
            return Vec::new();
        }
        if (op::SCHEDULE..=op::SCRIPT).contains(&asked.op) && !who.may(may::SCRIPTS_SCHEDULE) {
            return vec![error(viewer, &header.id, "you may not schedule scripts on this machine")];
        }
        match asked.op {
            op::RUN | op::SCHEDULE => self.receive(viewer, who, &header, asked.data, asked.op == op::SCHEDULE),
            op::SCHEDULES => self.list_schedules(viewer, who, &header.id),
            op::UNSCHEDULE => self.unschedule(viewer, who, &header.id),
            op::PAUSE => self.pause(viewer, who, &header.id, header.paused),
            op::SCRIPT => self.script_of(viewer, who, &header.id),
            op::PART => {
                let key = (viewer, header.id.clone());
                let Some(upload) = self.uploads.get_mut(&key) else { return Vec::new() };
                if upload.script.len() as u64 != header.offset {
                    self.uploads.remove(&key);
                    return vec![error(viewer, &header.id, "part of the script went missing; send it again")];
                }
                upload.script.extend(asked.data);
                self.received(viewer, who, key)
            }
            op::RUNS => self.list(viewer, who, &header.id),
            op::WATCH => match self.find(who, &header.id) {
                Some(serial) => self.watch(serial, viewer, who, header.offset),
                None => vec![error(viewer, &header.id, "this machine doesn't have that run any more")],
            },
            op::ACK => {
                let Some(run) = self.find(who, &header.id).and_then(|serial| self.runs.get_mut(&serial)) else {
                    return Vec::new();
                };
                if let Some(watch) = run.watchers.get_mut(&viewer) {
                    watch.acked = header.received.clamp(watch.acked, watch.sent);
                }
                let replies = run.pump(viewer);
                run.rest();
                replies
            }
            op::STOP => match self.find(who, &header.id) {
                Some(serial) => {
                    let mine = self.runs[&serial].record.by == who.key;
                    self.stop(serial, (!mine).then_some("this machine's owner stopped it"))
                }
                None => Vec::new(),
            },
            _ => Vec::new(),
        }
    }

    /// A run this account sent; or anyone's, for the owner.
    fn find(&self, who: &Admission, id: &str) -> Option<u64> {
        let mut found = self.runs.iter().rev().filter(|(_, run)| run.record.id == id);
        let any = found.clone().next().filter(|_| who.owner);
        found.find(|(_, run)| run.record.by == who.key).or(any).map(|(serial, _)| *serial)
    }

    /// Why they can't have one run as that account, if so.
    fn refuses(&self, who: &Admission, account: &As) -> Option<&'static str> {
        match (account, who.may_as(may::SCRIPTS, account)) {
            (As::System, may) if !self.system || !may => Some(NOT_AS_ROOT),
            (_, false) => Some(NOT_ANY),
            _ => None,
        }
    }

    fn receive(
        &mut self,
        viewer: u64,
        who: &Admission,
        header: &Header,
        script: Vec<u8>,
        scheduled: bool,
    ) -> Vec<Reply> {
        let same = |run: &&Run| !scheduled && run.record.by == who.key && run.record.id == header.id;
        let sent_before = self.runs.iter().find(|(_, run)| same(run));
        if let Some((serial, _)) = sent_before {
            return self.watch(*serial, viewer, who, 0);
        }
        let account = match As::parse(header.account.as_deref()) {
            Ok(account) => account,
            Err(why) => return vec![error(viewer, &header.id, why)],
        };
        // A password isn't kept, so there's none when its turn comes.
        let needs_password = scheduled && self.refuses(&who.without_passwords(), &account).is_some();
        let refused = if who.once {
            Some("a share for one visit can't run scripts")
        } else if needs_password && self.refuses(who, &account).is_none() {
            Some("an account that takes its password can't have scripts scheduled")
        } else if let Some(why) = self.refuses(who, &account) {
            Some(why)
        } else if !LANGUAGES.contains(&header.language.as_str()) {
            Some("this machine doesn't run that kind of script")
        } else if header.length == 0 || header.length > MAX_SCRIPT {
            Some("a script is 64 KB at most, and not empty")
        } else if self.uploads.keys().filter(|(other, _)| *other == viewer).count() >= MAX_UPLOADS {
            Some("too many scripts at once")
        } else if scheduled && !(header.when.is_valid() && header.id.len() <= MAX_SCHEDULE_ID) {
            Some("this machine can't run a script at those times")
        } else {
            None
        };
        if let Some(refused) = refused {
            return vec![error(viewer, &header.id, refused)];
        }
        let record = Record {
            id: header.id.clone(),
            by: who.key.clone(),
            name: tidy(&header.name),
            language: header.language.clone(),
            minutes: header.minutes.clamp(1, MAX_MINUTES),
            state: State::Waiting,
            code: None,
            message: None,
            sent: now(),
            started: None,
            ended: None,
            length: 0,
            schedule: None,
            copy: header.copy.clone().filter(|copy| copy.key().is_ok() && copy.sealed.len() <= MAX_HANDED),
            account,
        };
        let key = (viewer, header.id.clone());
        let schedule = scheduled.then(|| (header.when.clone(), header.catch_up, header.paused));
        self.uploads.insert(key.clone(), Upload { record, schedule, length: header.length, script });
        self.received(viewer, who, key)
    }

    /// Puts it in line once all of it is here.
    fn received(&mut self, viewer: u64, who: &Admission, key: (u64, String)) -> Vec<Reply> {
        let upload = &self.uploads[&key];
        if upload.script.len() < upload.length {
            return Vec::new();
        }
        let Upload { record, schedule, length, script } = self.uploads.remove(&key).expect("it was just there");
        if script.len() > length {
            return vec![error(viewer, &key.1, "the script isn't the length it was said to be")];
        }
        if let Some(terms) = schedule {
            return self.schedule(viewer, who, record, terms, script);
        }
        if self.is_full() {
            return vec![error(viewer, &key.1, "too many scripts are waiting on this machine")];
        }
        tracing::info!("viewer {viewer} sent the script {:?}", record.name);
        let serial = match self.put_in_line(record, who.clone(), &script) {
            Ok(serial) => serial,
            Err(why) => return vec![error(viewer, &key.1, &format!("couldn't keep the script: {why}"))],
        };
        let mut replies = self.watch(serial, viewer, who, 0);
        replies.extend(self.start_next());
        replies
    }

    /// Whether as many wait as may, but for the schedules'.
    fn is_full(&self) -> bool {
        let sent = |serial: &&u64| self.runs.get(*serial).is_some_and(|run| run.record.schedule.is_none());
        self.waiting.iter().filter(sent).count() >= MAX_WAITING
    }

    /// What to seal scripts for, if the relay has to be told.
    pub fn publish(&mut self, now: i64) -> Option<Vec<u8>> {
        let (key, changed) = self.mailbox.current(now);
        if changed && let Err(why) = self.folder.save_mailbox(&self.mailbox) {
            tracing::error!("couldn't keep the mailbox's key: {why}");
            return None;
        }
        (self.published.as_ref() != Some(&key)).then(|| self.published.insert(key).clone())
    }

    pub fn hold(&mut self, held: Left) {
        self.withdraw(&held.run, held.by());
        self.held.push(held);
    }

    /// Its sender doesn't want it any more. Once it's in line, it's theirs to
    /// stop.
    pub fn withdraw(&mut self, run: &str, by: &str) {
        self.held.retain(|other| other.run != run || other.by() != by);
    }

    /// Puts in line what was left here, as soon as it can be.
    pub fn deal(&mut self, machine: &str, access: &Access, now: i64) -> Dealt {
        let mut dealt = Dealt::default();
        for held in std::mem::take(&mut self.held) {
            let problem = match self.mailbox.check(&held, machine, access, now) {
                // Until there's room, or somebody signs in.
                Verdict::Now(taken) if self.is_full() || !self.has_account(&taken.header) => {
                    self.held.push(held);
                    continue;
                }
                Verdict::Later => {
                    self.held.push(held);
                    continue;
                }
                Verdict::Again => None,
                Verdict::Never(why) => Some(why),
                Verdict::Now(taken) => {
                    dealt.replies.extend(self.take(*taken));
                    None
                }
            };
            dealt.say.push(json!({
                "type": "waiting_script_done", "run": held.run, "by": held.by(), "problem": problem,
            }));
        }
        dealt
    }

    fn has_account(&self, header: &hawk_client::waiting::Header) -> bool {
        As::parse(header.account.as_deref()) != Ok(As::User) || self.accounts.user().is_some()
    }

    fn take(&mut self, Taken { order, who, header, script }: Taken) -> Vec<Reply> {
        let asked = As::parse(header.account.as_deref());
        let refused = if !LANGUAGES.contains(&header.language.as_str()) {
            Some("this machine doesn't run that kind of script")
        } else if let Some(why) = asked.as_ref().map_or_else(|why| Some(*why), |account| self.refuses(&who, account)) {
            Some(why)
        } else if script.is_empty() || script.len() > MAX_SCRIPT {
            Some("a script is 64 KB at most, and not empty")
        } else {
            None
        };
        let account = asked.unwrap_or_default();
        let known = self.runs.values().any(|run| run.record.by == who.key && run.record.id == order.run);
        let record = Record {
            id: order.run.clone(),
            by: who.key.clone(),
            name: tidy(&header.name),
            language: header.language,
            minutes: header.minutes.clamp(1, MAX_MINUTES),
            state: State::Waiting,
            code: None,
            message: refused.map(str::to_owned),
            sent: order.issued,
            started: None,
            ended: None,
            length: 0,
            schedule: None,
            copy: header.copy.filter(|copy| copy.key().is_ok() && copy.sealed.len() <= MAX_HANDED),
            account,
        };
        tracing::info!("the script {:?} was left here", record.name);
        let serial = if known { Err("it ran before".to_owned()) } else { self.put_in_line(record, who, &script) };
        // Only now, and before it starts: until then the record has it.
        self.mailbox.took(&order);
        if let Err(why) = self.folder.save_mailbox(&self.mailbox) {
            tracing::error!("couldn't keep that a script was taken: {why}");
        }
        match serial {
            Ok(serial) if refused.is_some() => {
                self.waiting.retain(|other| *other != serial);
                self.finish(serial, State::Failed, None)
            }
            Ok(_) => self.start_next(),
            Err(why) => {
                tracing::warn!("a script that was left here doesn't run: {why}");
                Vec::new()
            }
        }
    }

    fn put_in_line(&mut self, record: Record, terms: Admission, script: &[u8]) -> Result<u64, String> {
        let serial = self.runs.keys().next_back().map_or(1, |last| last + 1);
        self.folder.save_script(serial, script)?;
        self.folder.save(serial, &record)?;
        let schedule = record.schedule.clone();
        let mut run = Run::over(record);
        run.terms = Some(terms);
        run.output = Some(Tail::default());
        self.runs.insert(serial, run);
        self.waiting.push_back(serial);
        if schedule.is_some() {
            self.forget_old(MAX_TURNS, |run| run.record.schedule == schedule);
        }
        self.forget_old(MAX_RUNS, |_| true);
        Ok(serial)
    }

    /// The oldest of these that are over, but for the last `most`.
    fn forget_old(&mut self, most: usize, these: impl Fn(&Run) -> bool) {
        let these: Vec<_> = self.runs.iter().filter(|(_, run)| these(run)).collect();
        let extra = these.len().saturating_sub(most);
        let over = these.into_iter().filter(|(_, run)| run.record.state.is_over());
        let old: Vec<u64> = over.map(|(serial, _)| *serial).take(extra).collect();
        for serial in old {
            self.runs.remove(&serial);
            self.folder.remove(serial);
        }
    }

    fn schedule(
        &mut self,
        viewer: u64,
        who: &Admission,
        record: Record,
        (when, catch_up, paused): (When, bool, bool),
        script: Vec<u8>,
    ) -> Vec<Reply> {
        let Record { id, by, name, language, minutes, copy, account, .. } = record;
        let known = self.numbered(who, &id);
        if known.is_none() && self.schedules.values().any(|schedule| schedule.id == id) {
            return vec![error(viewer, &id, NO_SCHEDULE)];
        }
        let Ok(script) = String::from_utf8(script) else {
            return vec![error(viewer, &id, "a script that's scheduled has to be text")];
        };
        if known.is_none() && self.schedules.len() >= MAX_SCHEDULES {
            return vec![error(viewer, &id, "this machine has 20 schedules, and takes no more")];
        }
        let number = known.unwrap_or_else(|| self.schedules.keys().next_back().map_or(1, |last| last + 1));
        let taken = schedule::wall(now(), &TimeZone::system());
        let schedule = Schedule { id, by, name, language, minutes, when, catch_up, paused, taken, script, copy, account };
        if let Err(why) = self.folder.save_schedule(number, &schedule) {
            return vec![error(viewer, &schedule.id, &format!("couldn't keep the schedule: {why}"))];
        }
        tracing::info!("viewer {viewer} scheduled the script {:?}", schedule.name);
        let reply = self.scheduled(viewer, &schedule.id, true, &[&schedule]);
        self.schedules.insert(number, schedule);
        vec![reply]
    }

    /// One of theirs; or anyone's, for the owner.
    fn numbered(&self, who: &Admission, id: &str) -> Option<u64> {
        let theirs = |schedule: &Schedule| schedule.id == id && (who.owner || schedule.by == who.key);
        self.schedules.iter().find(|(_, schedule)| theirs(schedule)).map(|(number, _)| *number)
    }

    fn unschedule(&mut self, viewer: u64, who: &Admission, id: &str) -> Vec<Reply> {
        if let Some(number) = self.numbered(who, id) {
            if let Err(why) = self.folder.remove_schedule(number) {
                return vec![error(viewer, id, &format!("couldn't remove the schedule: {why}"))];
            }
            let gone = self.schedules.remove(&number);
            tracing::info!("viewer {viewer} removed the schedule {:?}", gone.map(|gone| gone.name));
        }
        vec![self.scheduled(viewer, id, true, &[])]
    }

    fn pause(&mut self, viewer: u64, who: &Admission, id: &str, paused: bool) -> Vec<Reply> {
        let Some(number) = self.numbered(who, id) else { return vec![error(viewer, id, NO_SCHEDULE)] };
        let mut schedule = self.schedules[&number].clone();
        schedule.paused = paused;
        // What it missed meanwhile isn't made up for.
        schedule.taken = schedule::wall(now(), &TimeZone::system());
        if let Err(why) = self.folder.save_schedule(number, &schedule) {
            return vec![error(viewer, id, &format!("couldn't keep the schedule: {why}"))];
        }
        let reply = self.scheduled(viewer, id, true, &[&schedule]);
        self.schedules.insert(number, schedule);
        vec![reply]
    }

    fn script_of(&self, viewer: u64, who: &Admission, id: &str) -> Vec<Reply> {
        let Some(number) = self.numbered(who, id) else { return vec![error(viewer, id, NO_SCHEDULE)] };
        let script = self.schedules[&number].script.as_bytes();
        let part = |(n, part): (usize, &[u8])| {
            (viewer, message(op::TEXT, &json!({ "id": id, "offset": n * CHUNK, "length": script.len() }), part))
        };
        script.chunks(CHUNK).enumerate().map(part).collect()
    }

    fn list_schedules(&self, viewer: u64, who: &Admission, id: &str) -> Vec<Reply> {
        let theirs = |schedule: &&Schedule| who.owner || schedule.by == who.key;
        let all: Vec<&Schedule> = self.schedules.values().filter(theirs).collect();
        let pages: Vec<&[&Schedule]> = if all.is_empty() { vec![&[]] } else { all.chunks(LISTED_AT_ONCE).collect() };
        let last = pages.len() - 1;
        pages.iter().enumerate().map(|(n, page)| self.scheduled(viewer, id, n == last, page)).collect()
    }

    /// Schedules as viewers get them, with when each is next and how it went
    /// last. For one that was changed: how it is now, or nothing if it's gone.
    fn scheduled(&self, viewer: u64, id: &str, last: bool, schedules: &[&Schedule]) -> Reply {
        let zone = TimeZone::system();
        let shown = |schedule: &&Schedule| {
            let latest = self.runs.values().rev().find(|run| run.record.schedule.as_ref() == Some(&schedule.id));
            let next = schedule::next(&schedule.when, schedule.taken, &zone).filter(|_| !schedule.paused);
            json!({
                "id": schedule.id, "name": schedule.name, "language": schedule.language, "minutes": schedule.minutes,
                "when": schedule.when, "catch_up": schedule.catch_up, "paused": schedule.paused, "next": next,
                "account": schedule.account, "latest": latest.map(|run| run.record.shown(true)),
            })
        };
        let shown: Vec<Value> = schedules.iter().map(shown).collect();
        (viewer, message(op::SCHEDULED, &json!({ "id": id, "last": last }), json!(shown).to_string().as_bytes()))
    }

    /// Puts in line each schedule whose turn has come, if its author may still
    /// have it run.
    fn take_turns(&mut self, access: &Access, now: i64) -> Vec<Reply> {
        let zone = TimeZone::system();
        let here = schedule::wall(now, &zone);
        for number in self.schedules.keys().copied().collect::<Vec<_>>() {
            let schedule = self.schedules.get_mut(&number).expect("nothing removes them here");
            if schedule.paused {
                continue;
            }
            // The clock was wrong when it was set, or last ran.
            if here.tomorrow().is_ok_and(|tomorrow| schedule.taken > tomorrow) {
                schedule.taken = here;
            }
            let Some((turn, missed)) = schedule::due(&schedule.when, schedule.taken, now, &zone) else { continue };
            // It waits for somebody to sign in.
            if schedule.catch_up && schedule.account == As::User && self.accounts.user().is_none() {
                continue;
            }
            schedule.taken = turn;
            let schedule = schedule.clone();
            if missed && !schedule.catch_up {
                tracing::info!("the schedule {:?} missed its turn", schedule.name);
            } else {
                match access.who(&schedule.by, now / 1000) {
                    Ok(who) if who.once || !who.may(may::SCRIPTS_SCHEDULE) => {
                        tracing::warn!("the schedule {:?} doesn't run: its author may not have any", schedule.name);
                    }
                    Ok(who) => self.take_turn(&schedule, turn, who),
                    Err(why) => tracing::warn!("the schedule {:?} doesn't run for its author: {why}", schedule.name),
                }
            }
            // Only now: a turn is known by its id if this is never reached.
            if let Err(why) = self.folder.save_schedule(number, &schedule) {
                tracing::error!("couldn't keep a schedule: {why}");
            }
        }
        self.start_next()
    }

    fn take_turn(&mut self, schedule: &Schedule, turn: DateTime, who: Admission) {
        let id = schedule::run_id(&schedule.id, turn);
        let busy = |run: &Run| run.record.schedule.as_ref() == Some(&schedule.id) && !run.record.state.is_over();
        if self.runs.values().any(|run| run.record.id == id) {
            return;
        }
        if let Some(why) = self.refuses(&who, &schedule.account) {
            tracing::warn!("the schedule {:?} doesn't run for its author: {why}", schedule.name);
            return;
        }
        if self.runs.values().any(busy) {
            tracing::info!("the schedule {:?} still runs from its last turn", schedule.name);
            return;
        }
        let record = Record {
            id,
            by: schedule.by.clone(),
            name: schedule.name.clone(),
            language: schedule.language.clone(),
            minutes: schedule.minutes,
            state: State::Waiting,
            code: None,
            message: None,
            sent: now(),
            started: None,
            ended: None,
            length: 0,
            schedule: Some(schedule.id.clone()),
            copy: schedule.copy.clone(),
            account: schedule.account.clone(),
        };
        tracing::info!("it's time for the script {:?}", schedule.name);
        if let Err(why) = self.put_in_line(record, who, schedule.script.as_bytes()) {
            tracing::error!("couldn't keep a scheduled script: {why}");
        }
    }

    fn start_next(&mut self) -> Vec<Reply> {
        let mut replies = Vec::new();
        while self.running.is_none()
            && let Some(serial) = self.waiting.pop_front()
        {
            let Some(run) = self.runs.get_mut(&serial) else { continue };
            let limit = Duration::from_secs(u64::from(run.record.minutes) * 60);
            let account = match &run.record.account {
                As::System if !self.system => Err("this machine doesn't let scripts run as root any more"),
                account => self.accounts.get(account),
            };
            let started = account.map_err(str::to_owned).and_then(|account| {
                start(&self.folder.script(serial), &account, limit, serial, &self.tell, &mut self.tasks)
            });
            match started {
                Ok(stop) => {
                    run.stop = Some(stop);
                    run.record.state = State::Running;
                    run.record.started = Some(now());
                    save(&self.folder, serial, &run.record);
                    self.running = Some(serial);
                    replies.extend(run.tell_state());
                }
                Err(why) => {
                    run.record.message = Some(why);
                    replies.extend(self.finish(serial, State::Failed, None));
                }
            }
        }
        replies
    }

    fn stop(&mut self, serial: u64, reason: Option<&str>) -> Vec<Reply> {
        let Some(run) = self.runs.get_mut(&serial).filter(|run| !run.record.state.is_over()) else { return Vec::new() };
        run.reason = reason.map(str::to_owned);
        if let Some(stop) = run.stop.take() {
            let _ = stop.send(()); // and says so when it has ended
            return Vec::new();
        }
        if self.running == Some(serial) {
            return Vec::new(); // it's being stopped already
        }
        self.waiting.retain(|other| *other != serial);
        self.finish(serial, State::Stopped, None)
    }

    fn finish(&mut self, serial: u64, state: State, code: Option<i32>) -> Vec<Reply> {
        let Some(run) = self.runs.get_mut(&serial) else { return Vec::new() };
        run.record.state = state;
        run.record.code = code;
        run.record.ended = Some(now());
        if state == State::Stopped {
            run.record.message = run.reason.take();
        }
        run.terms = None;
        run.stop = None;
        let output = run.output.get_or_insert_default();
        output.trim();
        if let Err(why) = self.folder.save_output(serial, &output.kept) {
            tracing::error!("couldn't keep a script's output: {why}");
        }
        save(&self.folder, serial, &run.record);
        tracing::info!("the script {:?} is over: {state:?}, exit code {code:?}", run.record.name);
        let mut replies = run.tell_state();
        run.rest();
        if self.running == Some(serial) {
            self.running = None;
            replies.extend(self.start_next());
        }
        replies
    }

    /// Its state, then its output from `offset` on, as it comes.
    fn watch(&mut self, serial: u64, viewer: u64, who: &Admission, offset: u64) -> Vec<Reply> {
        let Some(run) = self.runs.get_mut(&serial) else { return Vec::new() };
        if run.output.is_none() {
            let kept = self.folder.output(serial);
            let start = run.record.length.saturating_sub(kept.len() as u64);
            run.output = Some(Tail { kept, start });
        }
        let end = run.output.as_ref().map_or(0, Tail::end);
        let from = offset.min(end);
        let mine = run.record.by == who.key;
        run.watchers.insert(viewer, Watch { sent: from, acked: from, mine });
        let mut replies = vec![(viewer, run.state(mine))];
        replies.extend(run.pump(viewer));
        run.rest();
        replies
    }

    fn list(&self, viewer: u64, who: &Admission, id: &str) -> Vec<Reply> {
        let runs: Vec<Value> = self
            .runs
            .values()
            .rev()
            .filter(|run| who.owner || run.record.by == who.key)
            .map(|run| run.record.shown(run.record.by == who.key))
            .collect();
        let pages: Vec<&[Value]> = if runs.is_empty() { vec![&[]] } else { runs.chunks(LISTED_AT_ONCE).collect() };
        let last = pages.len() - 1;
        let accounts = shown(&self.accounts.offered(who, &[may::SCRIPTS], self.system));
        let page = |(n, page): (usize, &&[Value])| {
            let header = json!({ "id": id, "last": n == last, "accounts": accounts });
            (viewer, message(op::LISTED, &header, json!(page).to_string().as_bytes()))
        };
        pages.iter().enumerate().map(page).collect()
    }

    /// This viewer is gone. What it sent runs on.
    pub fn drop_viewer(&mut self, viewer: u64) {
        self.uploads.retain(|(other, _), _| *other != viewer);
        for run in self.runs.values_mut() {
            if run.watchers.remove(&viewer).is_some() {
                run.rest();
            }
        }
    }

    /// A copy of a run that's over, for the relay to keep: one at a time,
    /// the oldest first, each until [`Self::copied`].
    pub fn next_copy(&mut self) -> Option<Value> {
        if self.copying.is_some_and(|(_, since)| since.elapsed() < UNHEARD) {
            return None;
        }
        let (serial, run) =
            self.runs.iter().find(|(_, run)| run.record.state.is_over() && run.record.copy.is_some())?;
        let (record, handed) = (&run.record, run.record.copy.as_ref()?);
        let output = self.folder.output(*serial);
        let mut about = record.shown(true);
        about["from"] = json!(record.length.saturating_sub(output.len() as u64));
        let key = handed.key().ok()?;
        let seal = |part, plain: &[u8]| to_base64(&key.seal(&record.id, part, plain));
        let copy = json!({
            "type": "script_result", "to": record.by, "run": record.id, "key": handed.sealed,
            "about": seal(Part::About, about.to_string().as_bytes()), "output": seal(Part::Output, &output),
        });
        self.copying = Some((*serial, Instant::now()));
        Some(copy)
    }

    /// The relay has it, or never will. What it was sealed with isn't needed
    /// here any more.
    pub fn copied(&mut self, id: &str) {
        let Some((serial, _)) = self.copying else { return };
        let Some(run) = self.runs.get_mut(&serial) else {
            self.copying = None; // forgotten meanwhile
            return;
        };
        if run.record.id == id {
            self.copying = None;
            run.record.copy = None;
            save(&self.folder, serial, &run.record);
        }
    }

    /// The connection is gone, and its viewers with it.
    pub fn drop_viewers(&mut self) {
        self.copying = None;
        self.published = None;
        self.held.clear(); // the relay hands them over again
        self.uploads.clear();
        for run in self.runs.values_mut() {
            run.watchers.clear();
            run.rest();
        }
    }

    /// Every second or so: stops what its sender may no longer have here, and
    /// starts what's scheduled for now.
    pub fn tick(&mut self, access: &Access, now: i64) -> Vec<Reply> {
        let mut replies = self.reap(access, now / 1000);
        replies.extend(self.take_turns(access, now));
        replies
    }

    fn reap(&mut self, access: &Access, now: i64) -> Vec<Reply> {
        while self.tasks.try_join_next().is_some() {}
        let ended: Vec<(u64, &'static str)> = self
            .runs
            .iter()
            .filter_map(|(serial, run)| {
                let (terms, account) = (run.terms.as_ref()?, &run.record.account);
                if *account == As::System && !self.system {
                    return Some((*serial, NOT_AS_ROOT));
                }
                Some((*serial, access.ended(terms, may::SCRIPTS, account, now)?))
            })
            .collect();
        ended.into_iter().flat_map(|(serial, why)| self.stop(serial, Some(why))).collect()
    }

    /// Ends the one that runs, and waits until it has.
    pub async fn close(mut self) {
        self.waiting.clear();
        self.running = None;
        let left: Vec<u64> =
            self.runs.iter().filter(|(_, run)| !run.record.state.is_over()).map(|(serial, _)| *serial).collect();
        for serial in left {
            self.finish(serial, State::Interrupted, None); // which drops its `stop`
        }
        self.events.close();
        let ended = async { while self.tasks.join_next().await.is_some() {} };
        let _ = tokio::time::timeout(GRACE + Duration::from_secs(1), ended).await;
    }
}

fn save(folder: &ScriptFolder, serial: u64, record: &Record) {
    if let Err(why) = folder.save(serial, record) {
        tracing::error!("couldn't keep a script's record: {why}");
    }
}

impl Run {
    fn over(record: Record) -> Self {
        Self { record, terms: None, output: None, watchers: HashMap::new(), stop: None, reason: None }
    }

    /// Lets go of an output that's on disk and that nobody is reading.
    fn rest(&mut self) {
        let end = self.output.as_ref().map_or(0, Tail::end);
        if self.record.state.is_over() && self.watchers.values().all(|watch| watch.sent >= end) {
            self.output = None;
            self.watchers.clear();
        }
    }

    /// Its state for a watcher, with where what's left of its output starts.
    fn state(&self, mine: bool) -> Message {
        let mut header = self.record.shown(mine);
        header["from"] = json!(self.output.as_ref().map_or(0, |output| output.start));
        message(op::STATE, &header, &[])
    }

    fn tell_state(&self) -> Vec<Reply> {
        self.watchers.iter().map(|(viewer, watch)| (*viewer, self.state(watch.mine))).collect()
    }

    fn pump_all(&mut self) -> Vec<Reply> {
        let viewers: Vec<u64> = self.watchers.keys().copied().collect();
        viewers.into_iter().flat_map(|viewer| self.pump(viewer)).collect()
    }

    /// As much of the output as this viewer has room for.
    fn pump(&mut self, viewer: u64) -> Vec<Reply> {
        let mut replies = Vec::new();
        let (Some(watch), Some(output)) = (self.watchers.get_mut(&viewer), &self.output) else { return replies };
        while watch.sent - watch.acked < WINDOW
            && let Some((offset, data)) = output.read(watch.sent)
        {
            replies.push((viewer, message(op::OUTPUT, &json!({ "id": self.record.id, "offset": offset }), data)));
            // What was skipped was never sent, so it's not waited for.
            watch.acked += offset - watch.sent;
            watch.sent = offset + data.len() as u64;
        }
        replies
    }
}

/// What a script's first line says to run it with, if it does.
fn interpreter(script: &[u8]) -> Option<(PathBuf, Option<String>)> {
    let line = script.strip_prefix(b"#!")?.split(|byte| *byte == b'\n').next()?;
    let line = std::str::from_utf8(line).ok()?.trim();
    let (path, argument) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    let argument = argument.trim();
    // One argument at most, spaces and all, as Linux itself reads it.
    (!path.is_empty()).then(|| (path.into(), (!argument.is_empty()).then(|| argument.to_owned())))
}

/// The script where `account` can read it, for as long as this is kept: what
/// the agent remembers is root's.
struct Lent(PathBuf, bool);

impl Lent {
    fn to(account: &Account, script: &Path, text: &[u8], serial: u64) -> std::io::Result<Self> {
        if account.is_own() {
            return Ok(Self(script.to_owned(), false));
        }
        std::fs::DirBuilder::new().recursive(true).mode(0o711).create(LENT)?;
        let lent = Self(Path::new(LENT).join(format!("{serial}.script")), true);
        let _ = std::fs::remove_file(&lent.0);
        let mut file = OpenOptions::new().write(true).create_new(true).mode(0o400).open(&lent.0)?;
        file.write_all(text)?;
        std::os::unix::fs::fchown(&file, Some(account.uid), None)?;
        Ok(lent)
    }
}

impl Drop for Lent {
    fn drop(&mut self) {
        if self.1 {
            let _ = std::fs::remove_file(&self.0);
        }
    }
}

fn start(
    script: &Path,
    account: &Account,
    limit: Duration,
    serial: u64,
    tell: &mpsc::Sender<Event>,
    tasks: &mut JoinSet<()>,
) -> Result<oneshot::Sender<()>, String> {
    let text = std::fs::read(script).map_err(|why| format!("couldn't read the script: {why}"))?;
    let (program, argument) = interpreter(&text).unwrap_or_else(|| {
        let bash = Path::new("/bin/bash");
        (if bash.exists() { bash } else { Path::new("/bin/sh") }.to_owned(), None)
    });
    let couldnt = |why: std::io::Error| format!("couldn't start {}: {why}", program.display());
    // One pipe for both, so that errors stay where they were printed.
    let (output, printed) = std::io::pipe().map_err(couldnt)?;
    let mut command = Command::new(&program);
    let lent = Lent::to(account, script, &text, serial).map_err(|why| format!("couldn't keep the script: {why}"))?;
    command.args(argument).arg(&lent.0);
    account.enter(&mut command);
    command.env("TERM", "dumb");
    command.stdin(Stdio::null()).stdout(printed.try_clone().map_err(couldnt)?).stderr(printed);
    // SAFETY: it runs between fork and exec, where only system calls are
    // allowed, and it's one of them.
    unsafe {
        command.pre_exec(|| {
            rustix::process::setsid()?; // a group of its own, and no terminal
            Ok(())
        });
    }
    let child = command.spawn().map_err(couldnt)?;
    drop(command); // its copies of the pipe, or the end of it never shows
    let output = pipe::Receiver::from_owned_fd(output.into()).map_err(couldnt)?;
    let (stop, stopped) = oneshot::channel();
    let tell = tell.clone();
    tasks.spawn(async move {
        let (state, code) = follow(child, output, limit, stopped, serial, &tell).await;
        drop(lent);
        let _ = tell.send(Event { serial, what: What::Ended(state, code) }).await;
    });
    Ok(stop)
}

async fn follow(
    mut child: Child,
    output: pipe::Receiver,
    limit: Duration,
    mut stopped: oneshot::Receiver<()>,
    serial: u64,
    tell: &mpsc::Sender<Event>,
) -> (State, Option<i32>) {
    let group = child.id().and_then(|id| i32::try_from(id).ok()).and_then(Pid::from_raw);
    let mut buffer = vec![0; CHUNK];
    let mut readable = true;
    let deadline = tokio::time::sleep(limit);
    tokio::pin!(deadline);
    let cut_short = loop {
        tokio::select! {
            biased;
            _ = &mut stopped => break Some(State::Stopped),
            () = &mut deadline => break Some(State::TimedOut),
            status = child.wait() => {
                // Something it left in the background can hold the pipe
                // open, and print without end: that's not waited for.
                for _ in 0..64 {
                    match tokio::time::timeout(Duration::from_millis(100), read(&output, &mut buffer)).await {
                        Ok(length) if length > 0 => said(tell, serial, &buffer[..length]).await,
                        _ => break,
                    }
                }
                return (State::Done, Some(status.map_or(1, exit_code)));
            }
            length = read(&output, &mut buffer), if readable => {
                if length == 0 {
                    readable = false; // it closed its output, and runs on
                } else {
                    said(tell, serial, &buffer[..length]).await;
                }
            }
        }
    };
    end(&mut child, group).await;
    while let Ok(length @ 1..) = output.try_read(&mut buffer) {
        said(tell, serial, &buffer[..length]).await;
    }
    (cut_short.expect("only a script cut short gets here"), None)
}

async fn said(tell: &mpsc::Sender<Event>, serial: u64, data: &[u8]) {
    let _ = tell.send(Event { serial, what: What::Output(data.to_vec()) }).await;
}

/// 0 once nothing has the other end any more.
async fn read(output: &pipe::Receiver, buffer: &mut [u8]) -> usize {
    loop {
        if output.readable().await.is_err() {
            return 0;
        }
        match output.try_read(buffer) {
            Ok(length) => return length,
            Err(why) if matches!(why.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted) => {}
            Err(_) => return 0,
        }
    }
}

/// Asks everything it started to end, then makes it. The script itself is
/// only collected last: until then its group's number is nobody else's.
async fn end(child: &mut Child, group: Option<Pid>) {
    if let Some(group) = group {
        let _ = kill_process_group(group, Signal::TERM);
        let _ = kill_process_group(group, Signal::CONT); // one that's stopped wouldn't hear it
        let looking = WaitIdOptions::EXITED | WaitIdOptions::NOWAIT | WaitIdOptions::NOHANG;
        let ended = async {
            while let Ok(None) = waitid(WaitId::Pid(group), looking) {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        let _ = tokio::time::timeout(GRACE, ended).await;
        let _ = kill_process_group(group, Signal::KILL);
    }
    let _ = child.wait().await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access::tests::{self, Home, admission};
    use crate::account::tests::me as myself;
    use crate::config::Config;
    use crate::state::{Folder, Paths};
    use crate::state::tests::Scratch;
    use hawk_client::account::Identity;

    type Told = (u64, u8, Value, Vec<u8>);

    struct Setting {
        scripts: Scripts,
        folder: Folder,
        _scratch: Scratch,
    }

    /// The owner, or someone who may run scripts as the user.
    fn who(key: &str, role: &str) -> Admission {
        admission(key, role == "owner", "scripts.run@user")
    }

    fn told(replies: Vec<Reply>) -> Vec<Told> {
        replies.into_iter().map(|(to, m)| (to, m.op, serde_json::from_slice(&m.header).unwrap(), m.data)).collect()
    }

    impl Setting {
        fn new(name: &str) -> Self {
            let scratch = Scratch::new(name);
            let folder = Folder::open(&Paths::within(scratch.0.clone())).unwrap();
            let scripts = Scripts::new(folder.scripts().unwrap(), myself(), &Config::default());
            Self { scripts, folder, _scratch: scratch }
        }

        fn ask(&mut self, viewer: u64, who: &Admission, op: u8, header: Value, data: &[u8]) -> Vec<Told> {
            told(self.scripts.handle(viewer, who, message(op, &header, data)))
        }

        fn send(&mut self, id: &str, script: &str) -> Vec<Told> {
            let header = json!({ "id": id, "name": "Test", "language": "shell", "minutes": 1, "length": script.len() });
            self.ask(1, &who("me", "guest"), op::RUN, header, script.as_bytes())
        }

        /// Until this run is over: how it ended, and what viewer 1 read of it
        /// meanwhile, acknowledging as it goes.
        async fn over(&mut self, id: &str) -> (Value, String) {
            let mut seen = Vec::new();
            let reading = async {
                loop {
                    let event = self.scripts.next_event().await;
                    let mut replies = told(self.scripts.on_event(event));
                    while !replies.is_empty() {
                        for (_, op, header, data) in std::mem::take(&mut replies) {
                            if header["id"] != id {
                                continue;
                            }
                            if op == op::OUTPUT {
                                let received = header["offset"].as_u64().unwrap() + data.len() as u64;
                                seen.extend(data);
                                let ack = json!({ "id": id, "received": received });
                                replies.extend(self.ask(1, &who("me", "guest"), op::ACK, ack, &[]));
                            } else if !matches!(header["state"].as_str(), Some("waiting" | "running")) {
                                return header;
                            }
                        }
                    }
                }
            };
            let header = tokio::time::timeout(Duration::from_secs(20), reading).await.expect("nothing for 20 seconds");
            (header, String::from_utf8_lossy(&seen).into_owned())
        }
    }

    #[tokio::test]
    async fn a_script_runs_and_says_how_it_ended() {
        let mut setting = Setting::new("run");
        let sent = setting.send("a", "echo out; echo err >&2; pwd; tty; read x; echo \"[$x]\"; exit 3");
        assert_eq!((sent[0].1, &sent[0].2["state"]), (op::STATE, &json!("waiting")));
        assert_eq!(sent[1].2["state"], "running");
        let (header, seen) = setting.over("a").await;
        assert_eq!((&header["state"], &header["code"]), (&json!("done"), &json!(3)));
        assert_eq!(seen, "out\nerr\n/proc\nnot a tty\n[]\n");
        assert_eq!(header["length"], seen.len());

        // By what its first line says, with an argument.
        setting.send("b", "#!/usr/bin/env -S sh -eu\necho \"$undefined\"; echo never");
        let (header, seen) = setting.over("b").await;
        assert!(header["code"] != 0 && !seen.contains("never"), "{seen}");
        setting.send("c", "#!/no/such/thing\n");
        let failed = &setting.scripts.runs.values().last().unwrap().record;
        assert!(failed.state == State::Failed && failed.message.as_ref().unwrap().contains("/no/such/thing"));
    }

    #[tokio::test]
    async fn a_copy_is_offered_until_the_relay_has_it() {
        let me = hawk_client::account::Identity::generate();
        let handed = Handed::new(&me, "pc");
        let mut setting = Setting::new("copy");
        let run = |setting: &mut Setting, id: &str, copy: Value| {
            let script = "echo out; exit 3";
            let header = json!({
                "id": id, "name": "Test", "language": "shell", "minutes": 1, "length": script.len(), "copy": copy,
            });
            setting.ask(1, &who("me", "guest"), op::RUN, header, script.as_bytes());
        };
        run(&mut setting, "a", json!(handed));
        assert!(setting.scripts.next_copy().is_none(), "it isn't over");
        setting.over("a").await;
        // Nobody asked for one, or not in a way that works.
        run(&mut setting, "b", json!(null));
        setting.over("b").await;
        run(&mut setting, "c", json!({ "key": "short", "sealed": "" }));
        setting.over("c").await;

        let copy = setting.scripts.next_copy().unwrap();
        assert_eq!((&copy["to"], &copy["run"], &copy["key"]), (&json!("me"), &json!("a"), &json!(handed.sealed)));
        let open = |part, name: &str| {
            let sealed = hawk_client::crypto::from_base64(copy[name].as_str().unwrap()).unwrap();
            handed.key().unwrap().open("a", part, &sealed).unwrap()
        };
        let about: Value = serde_json::from_slice(&open(Part::About, "about")).unwrap();
        assert_eq!((&about["code"], &about["length"], &about["from"]), (&json!(3), &json!(4), &json!(0)));
        assert_eq!(open(Part::Output, "output"), b"out\n");

        // One at a time; again on another connection, or once restarted.
        assert!(setting.scripts.next_copy().is_none());
        setting.scripts.copied("another");
        assert!(setting.scripts.next_copy().is_none());
        setting.scripts.drop_viewers();
        assert_eq!(setting.scripts.next_copy().unwrap()["run"], "a");
        setting.scripts = Scripts::new(setting.folder.scripts().unwrap(), myself(), &Config::default());
        assert_eq!(setting.scripts.next_copy().unwrap()["run"], "a");
        setting.scripts.copied("a");
        assert!(setting.scripts.next_copy().is_none());
        setting.scripts = Scripts::new(setting.folder.scripts().unwrap(), myself(), &Config::default());
        assert!(setting.scripts.next_copy().is_none());
    }

    #[tokio::test]
    async fn what_was_left_here_runs_once() {
        use crate::waiting::tests::{NOW, header, left};
        let home = Home::new();
        let (owner, machine, owner_key) = (&home.owner, &home.machine, tests::key(&home.owner));
        let mut setting = Setting::new("left");
        let key = setting.scripts.publish(NOW).unwrap();
        assert!(setting.scripts.publish(NOW).is_none(), "the relay knows");

        let one = left(owner, machine, &key, "a", &header(), "echo hi", NOW);
        let bad = left(owner, machine, &key, "b", &hawk_client::waiting::Header { language: "cmd".into(), ..header() }, "dir", NOW);
        setting.scripts.hold(one.clone());
        setting.scripts.hold(one.clone());
        setting.scripts.hold(bad);
        setting.scripts.hold(left(owner, machine, &key, "c", &header(), "echo no", NOW));
        setting.scripts.withdraw("c", &owner_key);
        let dealt = setting.scripts.deal("m1", &home.access, NOW);
        let said: Vec<_> = dealt.say.iter().map(|said| (said["run"].as_str().unwrap(), &said["problem"])).collect();
        assert_eq!(said, [("a", &Value::Null), ("b", &Value::Null)]);
        let record = |setting: &Setting, id: &str| {
            setting.scripts.runs.values().map(|run| &run.record).find(|record| record.id == id).cloned().unwrap()
        };
        assert_eq!((record(&setting, "a").state, record(&setting, "a").sent), (State::Running, NOW));
        assert_eq!(record(&setting, "b").state, State::Failed);
        assert!(record(&setting, "b").message.unwrap().contains("kind of script"));

        let event = async {
            while !record(&setting, "a").state.is_over() {
                let event = setting.scripts.next_event().await;
                setting.scripts.on_event(event);
            }
        };
        tokio::time::timeout(Duration::from_secs(20), event).await.unwrap();
        // The relay hands it over again, to a machine that restarted and has
        // forgotten the run.
        setting.scripts = Scripts::new(setting.folder.scripts().unwrap(), myself(), &Config::default());
        setting.scripts.runs.clear();
        assert_eq!(setting.scripts.publish(NOW).unwrap(), key);
        setting.scripts.hold(one);
        let dealt = setting.scripts.deal("m1", &home.access, NOW);
        assert_eq!((dealt.say.len(), &dealt.say[0]["problem"]), (1, &Value::Null));
        assert!(setting.scripts.runs.is_empty());

        // As many as wait here; the rest wait on the relay.
        for n in 0..8 {
            setting.scripts.hold(left(owner, machine, &key, &format!("n{n}"), &header(), "sleep 60", NOW));
        }
        assert_eq!(setting.scripts.deal("m1", &home.access, NOW).say.len(), 6);
        assert_eq!(setting.scripts.held.len(), 2);
        setting.scripts.close().await;
    }

    #[tokio::test]
    async fn it_ends_when_it_is_told_to_and_with_all_it_started() {
        let mut setting = Setting::new("stop");
        setting.send("a", "trap '' TERM; sleep 300 & echo pid=$!; wait; sleep 300");
        setting.send("b", "echo second");
        let pid = loop {
            let event = setting.scripts.next_event().await;
            setting.scripts.on_event(event);
            let output = setting.scripts.runs[&1].output.as_ref().unwrap();
            if let Some(pid) = String::from_utf8_lossy(&output.kept).trim().strip_prefix("pid=") {
                break pid.to_owned();
            }
        };
        // Not by someone else, who isn't even told that it's there.
        assert!(setting.ask(2, &who("other", "guest"), op::STOP, json!({ "id": "a" }), &[]).is_empty());
        assert_eq!(setting.ask(2, &who("other", "guest"), op::WATCH, json!({ "id": "a" }), &[])[0].1, op::ERROR);
        setting.ask(1, &who("me", "guest"), op::STOP, json!({ "id": "a" }), &[]);
        assert_eq!(setting.over("a").await.0["state"], "stopped");
        let alive = std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| !stat.contains(") Z "));
        assert!(!alive, "what it started is still there");
        // The next one was waiting for it.
        let (header, seen) = setting.over("b").await;
        assert_eq!((&header["state"], seen.as_str()), (&json!("done"), "second\n"));
    }

    #[tokio::test]
    async fn it_has_its_time_and_no_more() {
        let mut setting = Setting::new("limit");
        let folder = setting.folder.scripts().unwrap();
        folder.save_script(9, b"echo before; sleep 300").unwrap();
        let (tell, mut events) = mpsc::channel(8);
        let limit = Duration::from_millis(300);
        let _stop = start(&folder.script(9), &myself().user().unwrap(), limit, 9, &tell, &mut setting.scripts.tasks).unwrap();
        assert!(matches!(events.recv().await.unwrap().what, What::Output(text) if text == b"before\n"));
        assert!(matches!(events.recv().await.unwrap().what, What::Ended(State::TimedOut, None)));
    }

    #[tokio::test]
    async fn only_the_last_of_the_output_is_kept_and_nobody_holds_it_up() {
        let mut setting = Setting::new("flood");
        // A viewer that never acknowledges anything.
        let sent = setting.send("a", "head -c 3000000 /dev/zero | tr '\\0' x; echo; echo the end");
        assert_eq!(sent.len(), 2);
        let mut unread = 0;
        loop {
            let event = setting.scripts.next_event().await;
            let replies = told(setting.scripts.on_event(event));
            unread += replies.iter().filter(|reply| reply.1 == op::OUTPUT).map(|reply| reply.3.len()).sum::<usize>();
            if replies.iter().any(|reply| reply.2["state"] == "done") {
                break;
            }
        }
        assert!((WINDOW as usize..WINDOW as usize + CHUNK).contains(&unread), "{unread}");
        let output = setting.scripts.runs[&1].output.as_ref().unwrap();
        assert_eq!((output.kept.len(), output.end()), (KEEP, 3_000_009));
        // It catches up from what's left, and knows that some isn't.
        let next = setting.ask(1, &who("me", "guest"), op::ACK, json!({ "id": "a", "received": unread }), &[]);
        assert_eq!(next[0].2["offset"], 3_000_009 - KEEP as u64);

        // From the disk, once nobody was reading it any more.
        setting.scripts.drop_viewer(1);
        assert!(setting.scripts.runs[&1].output.is_none());
        let again = setting.ask(3, &who("me", "guest"), op::WATCH, json!({ "id": "a", "offset": 3_000_001 }), &[]);
        assert_eq!((again[1].1, again[1].3.as_slice()), (op::OUTPUT, b"the end\n".as_slice()));
    }

    #[tokio::test]
    async fn sent_twice_it_runs_once_and_only_whole() {
        let mut setting = Setting::new("twice");
        let me = who("me", "guest");
        let header = json!({ "id": "a", "name": "\u{7}", "language": "shell", "minutes": 1, "length": 10 });
        assert!(setting.ask(1, &me, op::RUN, header.clone(), b"echo ").is_empty());
        assert!(setting.scripts.runs.is_empty());
        assert_eq!(setting.ask(1, &me, op::PART, json!({ "id": "a", "offset": 5 }), b"whole")[1].2["state"], "running");
        assert_eq!(setting.over("a").await.1, "whole\n");
        let again = setting.ask(1, &me, op::RUN, header, b"echo ");
        assert_eq!((&again[0].2["state"], &again[0].2["name"]), (&json!("done"), &json!("Script")));
        assert_eq!(setting.scripts.runs.len(), 1);

        let header = |id: &str, language: &str, length: usize| json!({ "id": id, "language": language, "length": length });
        setting.ask(1, &me, op::RUN, header("b", "shell", 10), b"echo ");
        assert_eq!(setting.ask(1, &me, op::PART, json!({ "id": "b", "offset": 7 }), b"holes")[0].1, op::ERROR);
        for bad in [header("c", "powershell", 5), header("c", "shell", MAX_SCRIPT + 1), header("c", "shell", 0)] {
            assert_eq!(setting.ask(1, &me, op::RUN, bad, b"echo ")[0].1, op::ERROR);
        }
        let mut once = me;
        once.once = true;
        assert_eq!(setting.ask(1, &once, op::RUN, header("d", "shell", 5), b"echo ")[0].1, op::ERROR);
        assert_eq!(setting.scripts.runs.len(), 1);
    }

    #[tokio::test]
    async fn the_runs_are_still_there_after_a_restart() {
        let mut setting = Setting::new("restart");
        setting.send("a", "echo kept");
        setting.over("a").await;
        setting.send("b", "sleep 300");
        setting.send("c", "echo never");
        let closing = tokio::time::Instant::now();
        let next = Scripts::new(setting.folder.scripts().unwrap(), myself(), &Config::default());
        std::mem::replace(&mut setting.scripts, next).close().await;
        assert!(closing.elapsed() < GRACE);

        let mut setting = Setting { scripts: Scripts::new(setting.folder.scripts().unwrap(), myself(), &Config::default()), ..setting };
        let listed = |setting: &mut Setting, who: &Admission| -> Value {
            let page = setting.ask(1, who, op::RUNS, json!({ "id": "runs" }), &[]).pop().unwrap();
            assert_eq!((page.1, &page.2["last"]), (op::LISTED, &json!(true)));
            serde_json::from_slice(&page.3).unwrap()
        };
        let mine = listed(&mut setting, &who("me", "guest"));
        let states: Vec<_> = mine.as_array().unwrap().iter().map(|run| run["state"].as_str().unwrap()).collect();
        assert_eq!(states, ["interrupted", "interrupted", "done"]);
        assert_eq!(listed(&mut setting, &who("other", "guest")), json!([]));
        // The owner sees what was run here, whoever sent it.
        let all = listed(&mut setting, &who("owner", "owner"));
        assert_eq!((all.as_array().unwrap().len(), &all[0]["mine"]), (3, &json!(false)));
        let read = setting.ask(1, &who("owner", "owner"), op::WATCH, json!({ "id": "a" }), &[]);
        assert_eq!(read[1].3, b"kept\n");
    }

    #[tokio::test]
    async fn it_stops_with_the_access_of_whoever_sent_it() {
        let mut setting = Setting::new("access");
        let (mut home, guest) = (Home::new(), Identity::generate());
        home.share(&guest, "scripts.run@user", &[("until", "1800000100")]);
        let guest = home.admit(&guest).unwrap();
        let header = json!({ "id": "a", "language": "shell", "minutes": 1, "length": 9 });
        setting.ask(1, &guest, op::RUN, header, b"sleep 300");
        setting.scripts.reap(&home.access, tests::NOW + 99);
        assert!(setting.scripts.runs[&1].stop.is_some());
        setting.scripts.reap(&home.access, tests::NOW + 100);
        let (header, _) = setting.over("a").await;
        assert_eq!((&header["state"], &header["message"]), (&json!("stopped"), &json!("you don't have access to this machine, or not any more")));
    }

    fn listed(told: &Told) -> Vec<Value> {
        assert_eq!(told.1, op::SCHEDULED, "{told:?}");
        serde_json::from_slice(&told.3).unwrap()
    }

    fn every_night(id: &str, script: &str) -> Value {
        let when = json!({ "every": "days", "days": [1, 2, 3, 4, 5, 6, 7], "hour": 3, "minute": 0 });
        json!({ "id": id, "name": "Backup", "language": "shell", "minutes": 1, "length": script.len(), "when": when, "catch_up": true })
    }

    #[tokio::test]
    async fn a_schedule_runs_by_itself_and_says_how_it_went() {
        let mut setting = Setting::new("schedule");
        let home = Home::new();
        let (owner, access) = (home.owner(), &home.access);
        let script = "echo by itself; exit 4";
        assert!(setting.ask(1, &owner, op::SCHEDULE, every_night("a", script), b"echo ").is_empty());
        let rest = &script.as_bytes()[5..];
        let set = listed(&setting.ask(1, &owner, op::PART, json!({ "id": "a", "offset": 5 }), rest)[0]);
        assert_eq!((&set[0]["name"], &set[0]["latest"]), (&json!("Backup"), &Value::Null));
        let next = set[0]["next"].as_i64().unwrap();
        assert!((now()..now() + 25 * 60 * 60 * 1000).contains(&next));

        setting.scripts.tick(access, next - 1);
        assert!(setting.scripts.runs.is_empty());
        // At its time, and once however often it's asked.
        setting.scripts.tick(access, next);
        setting.scripts.tick(access, next + 1000);
        assert_eq!(setting.scripts.runs.len(), 1);
        let record = setting.scripts.runs[&1].record.clone();
        assert_eq!((record.schedule.as_deref(), record.by.as_str()), (Some("a"), owner.key.as_str()));
        assert!(record.id.starts_with("a-") && record.id.ends_with("0300"), "{}", record.id);
        setting.ask(1, &owner, op::WATCH, json!({ "id": record.id }), &[]);
        assert_eq!(setting.over(&record.id).await.1, "by itself\n");

        // Still there after a restart, and it doesn't run again.
        let mut setting = Setting { scripts: Scripts::new(setting.folder.scripts().unwrap(), myself(), &Config::default()), ..setting };
        setting.scripts.tick(access, next + 2000);
        assert_eq!(setting.scripts.runs.len(), 1);
        let all = listed(&setting.ask(1, &owner, op::SCHEDULES, json!({ "id": "all" }), &[])[0]);
        assert_eq!((&all[0]["latest"]["code"], &all[0]["latest"]["schedule"]), (&json!(4), &json!("a")));
        assert!(all[0]["next"].as_i64().unwrap() > next);
        let text = setting.ask(1, &owner, op::SCRIPT, json!({ "id": "a" }), &[]);
        assert_eq!((text[0].1, &text[0].2["length"], text[0].3.as_slice()), (op::TEXT, &json!(22), script.as_bytes()));

        assert!(listed(&setting.ask(1, &owner, op::UNSCHEDULE, json!({ "id": "a" }), &[])[0]).is_empty());
        setting.scripts.tick(access, next + 3 * 24 * 60 * 60 * 1000);
        assert_eq!(setting.scripts.runs.len(), 1);
        assert!(Scripts::new(setting.folder.scripts().unwrap(), myself(), &Config::default()).schedules.is_empty());
    }

    #[tokio::test]
    async fn a_missed_turn_is_made_up_for_if_asked_and_none_overlap() {
        let mut setting = Setting::new("missed");
        let home = Home::new();
        let (owner, access) = (home.owner(), &home.access);
        const DAY: i64 = 24 * 60 * 60 * 1000;
        let script = "sleep 300";
        let set = listed(&setting.ask(1, &owner, op::SCHEDULE, every_night("a", script), script.as_bytes())[0]);
        let mut not_made_up = every_night("b", script);
        not_made_up["catch_up"] = json!(false);
        setting.ask(1, &owner, op::SCHEDULE, not_made_up, script.as_bytes());
        setting.ask(1, &owner, op::SCHEDULE, every_night("c", script), script.as_bytes());
        let paused = listed(&setting.ask(1, &owner, op::PAUSE, json!({ "id": "c", "paused": true }), &[])[0]);
        assert_eq!((&paused[0]["paused"], &paused[0]["next"]), (&json!(true), &Value::Null));
        // Off for some nights, and back at noon: once, for the last of them.
        let noon = set[0]["next"].as_i64().unwrap() + 4 * DAY + 9 * 60 * 60 * 1000;
        setting.scripts.tick(access, noon);
        let ran = |setting: &Setting| -> Vec<String> {
            setting.scripts.runs.values().map(|run| run.record.schedule.clone().unwrap()).collect()
        };
        assert_eq!(ran(&setting), ["a"]);
        // It still runs the next night, so that turn is passed over; the
        // other's comes at its time.
        setting.scripts.tick(access, noon + DAY - 9 * 60 * 60 * 1000 + 60 * 60 * 1000 * 2);
        assert_eq!(ran(&setting), ["a"]);
        let next = setting.ask(1, &owner, op::SCHEDULES, json!({ "id": "all" }), &[]);
        let next = listed(&next[0])[1]["next"].as_i64().unwrap();
        setting.scripts.tick(access, next);
        assert_eq!(ran(&setting), ["a", "b"]);
        setting.scripts.close().await;
    }

    #[tokio::test]
    async fn only_who_may_schedules_and_what_makes_sense() {
        let mut setting = Setting::new("refused");
        let owner = who("me", "owner");
        for op in [op::SCHEDULE, op::SCHEDULES, op::UNSCHEDULE, op::PAUSE, op::SCRIPT] {
            let refused = setting.ask(2, &who("other", "guest"), op, every_night("a", "true"), b"true");
            assert_eq!((refused.len(), refused[0].1), (1, op::ERROR));
        }
        let mut never = every_night("a", "true");
        never["when"]["days"] = json!([]);
        assert_eq!(setting.ask(1, &owner, op::SCHEDULE, never, b"true")[0].1, op::ERROR);
        let long = every_night(&"a".repeat(MAX_SCHEDULE_ID + 1), "true");
        assert_eq!(setting.ask(1, &owner, op::SCHEDULE, long, b"true")[0].1, op::ERROR);
        for n in 0..MAX_SCHEDULES {
            listed(&setting.ask(1, &owner, op::SCHEDULE, every_night(&format!("s{n}"), "true"), b"true")[0]);
        }
        assert_eq!(setting.ask(1, &owner, op::SCHEDULE, every_night("more", "true"), b"true")[0].1, op::ERROR);
        // One that's there already can still change.
        let changed = setting.ask(1, &owner, op::SCHEDULE, every_night("s3", "echo"), b"echo");
        assert_eq!((listed(&changed[0]).len(), setting.scripts.schedules.len()), (1, MAX_SCHEDULES));
        assert_eq!(setting.scripts.schedules[&4].script, "echo");
    }

    #[tokio::test]
    async fn a_guests_schedules_are_theirs_and_stop_with_their_access() {
        let mut setting = Setting::new("guests");
        let (mut home, guest) = (Home::new(), Identity::generate());
        home.share(&guest, "scripts.run@user,scripts.schedule", &[]);
        let (owner, theirs) = (home.owner(), home.admit(&guest).unwrap());
        let set = listed(&setting.ask(1, &theirs, op::SCHEDULE, every_night("a", "true"), b"true")[0]);
        listed(&setting.ask(2, &owner, op::SCHEDULE, every_night("b", "true"), b"true")[0]);
        let mut seen = |who: &Admission| listed(&setting.ask(1, who, op::SCHEDULES, json!({ "id": "all" }), &[])[0]).len();
        assert_eq!((seen(&owner), seen(&theirs)), (2, 1));
        // The owner's isn't theirs to look at, change or replace.
        for op in [op::SCRIPT, op::PAUSE, op::SCHEDULE] {
            let refused = setting.ask(1, &theirs, op, every_night("b", "true"), b"true");
            assert_eq!((refused.len(), refused[0].1), (1, op::ERROR));
        }
        setting.ask(1, &theirs, op::UNSCHEDULE, json!({ "id": "b" }), &[]);
        assert_eq!(setting.scripts.schedules.len(), 2);
        let as_root = json!({ "account": "system" });
        let mut header = every_night("c", "true");
        header.as_object_mut().unwrap().extend(as_root.as_object().unwrap().clone());
        assert_eq!(setting.ask(1, &theirs, op::SCHEDULE, header, b"true")[0].1, op::ERROR);

        let ran = |setting: &Setting| setting.scripts.runs.values().map(|run| run.record.by.clone()).collect::<Vec<_>>();
        let next = set[0]["next"].as_i64().unwrap();
        home.share(&guest, "scripts.run@user", &[]);
        setting.scripts.tick(&home.access, next);
        assert_eq!(ran(&setting), [owner.key], "theirs passed over");
        setting.scripts.close().await;
    }

    #[tokio::test]
    async fn an_hourly_schedule_leaves_the_other_runs_there() {
        let mut setting = Setting::new("turns");
        setting.send("mine", "true");
        setting.over("mine").await;
        let mut record = setting.scripts.runs[&1].record.clone();
        record.schedule = Some("a".into());
        for n in 0..MAX_TURNS + 5 {
            record.id = format!("a-{n}");
            setting.scripts.put_in_line(record.clone(), who("me", "owner"), b"true").unwrap();
        }
        assert_eq!(setting.scripts.runs.len(), MAX_TURNS + 1);
        assert_eq!(setting.scripts.runs[&1].record.id, "mine");
    }
}
