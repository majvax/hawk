//! One script on several machines, or what they ran before: what to say to
//! each and what it answered, without a network. agent/windows/service/scripts.hpp has the messages.
//!
//! Every machine is asked again after anything drops, for as long as it owes
//! an answer. That's safe: a machine runs an id once, however often it's sent.

use std::collections::{HashSet, VecDeque};
use std::time::{Duration, Instant};

use hawk_client::client::Numbers;
use hawk_client::protocol::Machine;
use hawk_client::results::Handed;
use serde_json::{Value, json};

use crate::results::{Outcome, Phase};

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

pub const MAX_SCRIPT: usize = 64 * 1024;
const PART: usize = 16 * 1024;
/// Kept of a machine's output here, as there.
const KEEP: usize = 256 * 1024;
/// A machine that's out of reach for this long isn't waited for.
const PATIENCE: Duration = Duration::from_secs(120);
/// Likewise, for the answer to a question.
const PATIENCE_FOR_AN_ANSWER: Duration = Duration::from_secs(15);
/// How long one code does for all machines; the relay takes it a bit longer.
const CODE_LASTS: Duration = Duration::from_secs(60);

pub struct Order {
    pub id: String,
    pub name: String,
    pub language: String,
    pub minutes: u32,
    pub account: String,
    pub script: String,
}

enum Work {
    Run(Order),
    /// How one goes that the machines have already, by its id.
    Watch(String),
    /// Something each answers once, by the id the answers have. Asked twice,
    /// it comes to the same.
    Ask(String),
}

/// What to say: the op, what goes with it, and the data.
pub type Line = (u8, Value, Vec<u8>);

/// The first line with a script's start, and the rest of it.
pub fn in_parts(op: u8, header: Value, script: &str) -> Vec<Line> {
    let id = header["id"].clone();
    let mut header = Some(header);
    let parts = script.as_bytes().chunks(PART).enumerate();
    parts.map(|(number, part)| match header.take() {
        Some(header) => (op, header, part.to_vec()),
        None => (op::PART, json!({ "id": id, "offset": number * PART }), part.to_vec()),
    }).collect()
}

/// Something to send. Without an op, it's for what's said to get through,
/// now that there was a code.
#[derive(Debug, PartialEq)]
pub struct Said {
    pub machine: String,
    pub op: Option<u8>,
    pub header: Value,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, Copy)]
enum Code {
    NotNeeded,
    Needed,
    Given(Instant),
}

struct Job {
    result: Outcome,
    handed: Option<Handed>,
    /// The machine let us in.
    accepted: bool,
    /// What we say gets through; None until the relay has said.
    elevated: Option<bool>,
    /// For that, since the last time it said no.
    asked: bool,
    /// The machine has the script.
    known: bool,
    received: u64,
    /// How much it printed in all, once it's over.
    length: Option<u64>,
    /// Nothing more is expected.
    over: bool,
    away_since: Option<Instant>,
    /// What it's asked, and what it has listed in answer.
    question: Vec<Line>,
    listed: Vec<Value>,
}

impl Job {
    fn new(result: Outcome, known: bool, now: Instant) -> Self {
        Self {
            over: result.phase == Phase::Refused,
            result,
            handed: None,
            accepted: false,
            elevated: None,
            asked: false,
            known,
            received: 0,
            length: None,
            away_since: Some(now),
            question: Vec::new(),
            listed: Vec::new(),
        }
    }

    fn answered(&mut self) {
        (self.over, self.result.phase, self.result.code) = (true, Phase::Done, Some(0));
    }

    fn is_ready(&self) -> bool {
        self.accepted && self.elevated == Some(true)
    }
}

pub struct Runner {
    work: Work,
    jobs: Vec<Job>,
    said: VecDeque<Said>,
    code: Code,
    stopping: bool,
    /// What was printed since it was last taken, if anyone does.
    printed: Option<Vec<u8>>,
}

impl Runner {
    /// Those that can't be sent it come with why. `printed` is for the output
    /// of a single machine, as it comes.
    pub fn new(
        order: Order,
        machines: Vec<(&Machine, Result<Option<Handed>, String>)>,
        printed: bool,
        now: Instant,
    ) -> Self {
        let job = |(machine, sent): (&Machine, Result<Option<Handed>, String>)| match sent {
            Ok(handed) => Job { handed, ..Job::new(Outcome::new(machine, Phase::Sending), false, now) },
            Err(why) => Job::new(Outcome::refused(machine, why), false, now),
        };
        Self::on(Work::Run(order), machines.into_iter().map(job).collect(), printed)
    }

    /// How one goes that these machines have, with all it printed.
    pub fn watch(id: String, machines: Vec<Outcome>, printed: bool, now: Instant) -> Self {
        Self::on(Work::Watch(id), machines.into_iter().map(|result| Job::new(result, true, now)).collect(), printed)
    }

    /// Asks each of them something: [`Self::answers`].
    pub fn asking(id: &str, machines: Vec<(&Machine, Vec<Line>)>, now: Instant) -> Self {
        let job = |(machine, question)| Job { question, ..Job::new(Outcome::new(machine, Phase::Sending), false, now) };
        Self::on(Work::Ask(id.to_owned()), machines.into_iter().map(job).collect(), false)
    }

    fn on(work: Work, jobs: Vec<Job>, printed: bool) -> Self {
        Self { work, jobs, said: VecDeque::new(), code: Code::NotNeeded, stopping: false, printed: printed.then(Vec::new) }
    }

    fn id(&self) -> &str {
        match &self.work {
            Work::Run(order) => &order.id,
            Work::Watch(id) | Work::Ask(id) => id,
        }
    }

    /// What each listed, or why it didn't. Text it sent is its output.
    pub fn answers(self) -> Vec<(Outcome, Vec<Value>)> {
        self.jobs.into_iter().map(|job| (job.result, job.listed)).collect()
    }

    pub fn results(&self) -> Vec<Outcome> {
        self.jobs.iter().map(|job| job.result.clone()).collect()
    }

    pub fn first(&self) -> Option<&Outcome> {
        self.jobs.first().map(|job| &job.result)
    }

    /// The machines that still owe something.
    pub fn wanted(&self) -> HashSet<String> {
        self.jobs.iter().filter(|job| !job.over).map(|job| job.result.id.clone()).collect()
    }

    /// For a question, which isn't a script that runs: who hasn't answered.
    pub fn waits_for(&self) -> Option<String> {
        let (left, all) = (self.jobs.iter().filter(|job| !job.over).count(), self.jobs.len());
        let all = if all == 1 { "the machine".into() } else { format!("{left} of {all} machines") };
        matches!(self.work, Work::Ask(_)).then(|| format!("Waiting for {all}…"))
    }

    /// Every machine has it, or never will.
    pub fn is_sent(&self) -> bool {
        self.jobs.iter().all(|job| job.known || job.over)
    }

    pub fn needs_code(&self) -> bool {
        matches!(self.code, Code::Needed)
    }

    /// The next thing to send, in order.
    pub fn next_said(&mut self) -> Option<Said> {
        self.said.pop_front()
    }

    pub fn has_said(&self) -> bool {
        !self.said.is_empty()
    }

    pub fn take_printed(&mut self) -> Vec<u8> {
        self.printed.as_mut().map(std::mem::take).unwrap_or_default()
    }

    /// There was a fresh code, or there won't be one.
    pub fn code(&mut self, given: bool, now: Instant) {
        self.code = if given { Code::Given(now) } else { Code::NotNeeded };
        for at in 0..self.jobs.len() {
            if self.jobs[at].over || self.jobs[at].elevated != Some(false) {
                continue;
            }
            if given { self.elevate(at) } else { self.refuse(at, "it wasn't confirmed with a code") }
        }
    }

    fn elevate(&mut self, at: usize) {
        let job = &mut self.jobs[at];
        job.asked = true;
        self.said.push_back(Said { machine: job.result.id.clone(), op: None, header: Value::Null, data: Vec::new() });
    }

    /// Has the machines end it.
    pub fn stop(&mut self) {
        self.stopping = true;
        for at in 0..self.jobs.len() {
            let job = &self.jobs[at];
            if job.over {
                continue;
            }
            if job.is_ready() {
                self.say(at, op::STOP, json!({ "id": self.id() }), &[]);
            } else if !job.known {
                self.refuse(at, "it was stopped before the machine had it");
            }
        }
    }

    /// Stops waiting for those that have been gone too long.
    pub fn give_up(&mut self, now: Instant) {
        let patience = if matches!(self.work, Work::Ask(_)) { PATIENCE_FOR_AN_ANSWER } else { PATIENCE };
        for at in 0..self.jobs.len() {
            let job = &self.jobs[at];
            if !job.over && job.away_since.is_some_and(|since| now - since >= patience) {
                let why = if job.known { "it's out of reach: the script may still run there" } else { "it didn't answer" };
                self.refuse(at, why);
            }
        }
    }

    /// The relay is gone, and everything said since with it.
    pub fn lost(&mut self, now: Instant) {
        for at in 0..self.jobs.len() {
            self.leave(at, now);
        }
    }

    fn leave(&mut self, at: usize, now: Instant) {
        let job = &mut self.jobs[at];
        (job.accepted, job.elevated, job.asked) = (false, None, false);
        job.away_since.get_or_insert(now);
        if !job.over {
            job.result.away = true;
        }
        let id = job.result.id.clone();
        self.said.retain(|said| said.machine != id);
    }

    pub fn hear(&mut self, machine: &str, numbers: Numbers, now: Instant) {
        let Some(at) = self.jobs.iter().position(|job| job.result.id == machine && !job.over) else { return };
        match numbers {
            Numbers::Ready => {
                self.jobs[at].accepted = true;
                self.ask(at);
            }
            Numbers::Elevated(true) => {
                self.jobs[at].elevated = Some(true);
                self.ask(at);
            }
            Numbers::Elevated(false) => {
                self.jobs[at].elevated = Some(false);
                match self.code {
                    Code::Given(when) if now - when < CODE_LASTS && self.jobs[at].asked => {
                        self.refuse(at, "the relay didn't take the code");
                    }
                    Code::Given(when) if now - when < CODE_LASTS => self.elevate(at),
                    _ => self.code = Code::Needed,
                }
            }
            Numbers::Message(message) => self.message(at, message.op, &message.header, &message.data),
            Numbers::Ended => self.leave(at, now),
            Numbers::Refused(reason) => self.refuse(at, &reason),
            Numbers::Unsupported => self.refuse(at, "the relay is too old for scripts"),
        }
    }

    fn refuse(&mut self, at: usize, reason: &str) {
        let job = &mut self.jobs[at];
        if !job.known {
            job.result.phase = Phase::Refused;
        }
        job.result.message = Some(reason.to_owned());
        job.over = true;
    }

    fn say(&mut self, at: usize, op: u8, header: Value, data: &[u8]) {
        let machine = self.jobs[at].result.id.clone();
        self.said.push_back(Said { machine, op: Some(op), header, data: data.to_vec() });
    }

    /// For the rest of its output, or first to run it at all.
    fn ask(&mut self, at: usize) {
        if !self.jobs[at].is_ready() {
            return;
        }
        let job = &mut self.jobs[at];
        (job.away_since, job.result.away) = (None, false);
        let id = self.id().to_owned();
        match &self.work {
            Work::Ask(_) => {
                let job = &mut self.jobs[at];
                job.listed.clear();
                job.result.output.clear();
                for (op, header, data) in job.question.clone() {
                    self.say(at, op, header, &data);
                }
                return;
            }
            Work::Run(order) if !self.jobs[at].known => {
                let mut header = json!({
                    "id": id,
                    "name": order.name,
                    "language": order.language,
                    "minutes": order.minutes,
                    "account": order.account,
                    "length": order.script.len(),
                });
                if let Some(handed) = &self.jobs[at].handed {
                    header["copy"] = json!(handed);
                }
                for (op, header, part) in in_parts(op::RUN, header, &order.script) {
                    self.say(at, op, header, &part);
                }
            }
            Work::Run(_) | Work::Watch(_) => {
                let offset = self.jobs[at].received;
                self.say(at, op::WATCH, json!({ "id": id, "offset": offset }), &[]);
            }
        }
        if self.stopping {
            self.say(at, op::STOP, json!({ "id": self.id() }), &[]);
        }
    }

    fn message(&mut self, at: usize, op: u8, header: &Value, data: &[u8]) {
        if header["id"] != self.id() {
            return;
        }
        let text = |name: &str| header[name].as_str().map(str::to_owned);
        let job = &mut self.jobs[at];
        match op {
            op::STATE => {
                let Some(phase) = header["state"].as_str().and_then(Phase::named) else { return };
                job.known = true;
                job.result.phase = phase;
                job.result.code = header["code"].as_i64();
                job.result.message = text("message");
                job.result.started = header["started"].as_i64();
                job.result.ended = header["ended"].as_i64();
                job.length = (!phase.is_going()).then(|| header["length"].as_u64().unwrap_or(0));
                let from = header["from"].as_u64().unwrap_or(0);
                if from > job.received {
                    job.received = from;
                    job.result.cut = true;
                    job.result.output.clear();
                }
            }
            op::OUTPUT => {
                let Some(offset) = header["offset"].as_u64().filter(|offset| *offset >= job.received) else { return };
                if offset > job.received {
                    job.result.cut = true;
                    job.result.output.clear();
                }
                job.received = offset + data.len() as u64;
                keep(&mut job.result, data);
                if let Some(printed) = &mut self.printed {
                    printed.extend(data);
                }
                let received = job.received;
                self.say(at, op::ACK, json!({ "id": self.id(), "received": received }), &[]);
            }
            op::LISTED | op::SCHEDULED => {
                let page: Vec<Value> = serde_json::from_slice(data).unwrap_or_default();
                job.listed.extend(page);
                if header["last"] == true {
                    job.answered();
                }
                return;
            }
            op::TEXT => {
                job.result.output.extend(data);
                if header["length"].as_u64().is_some_and(|length| job.result.output.len() as u64 >= length) {
                    job.answered();
                }
                return;
            }
            op::ERROR => {
                let why = text("message").unwrap_or_else(|| "the machine refused".into());
                return self.refuse(at, &why);
            }
            _ => return,
        }
        let job = &mut self.jobs[at];
        if job.length.is_some_and(|length| job.received >= length) {
            job.over = true;
        }
    }
}

/// The end of it, from the start of a line. Now and then rather than every
/// time.
fn keep(result: &mut Outcome, data: &[u8]) {
    result.output.extend(data);
    if result.output.len() > KEEP + KEEP / 4 {
        let start = result.output.len() - KEEP;
        let line = result.output[start..].iter().position(|byte| *byte == b'\n').map_or(start, |line| start + line + 1);
        result.output.drain(..line);
        result.cut = true;
    }
}

#[cfg(test)]
mod tests {
    use hawk_client::session::Message;

    use super::*;
    use crate::machines::tests::machine;
    use crate::results::Bucket;

    fn runner(script: &str, names: &[&str]) -> Runner {
        let machines: Vec<Machine> = names.iter().map(|name| machine(name, true)).collect();
        let order = Order {
            id: "run".into(),
            name: "Try".into(),
            language: "shell".into(),
            minutes: 10,
            account: "user".into(),
            script: script.into(),
        };
        Runner::new(order, machines.iter().map(|machine| (machine, Ok(None))).collect(), names.len() == 1, Instant::now())
    }

    fn hear(runner: &mut Runner, machine: &str, op: u8, mut header: Value, data: &[u8]) {
        header["id"] = json!("run");
        let message = Message { op, header, data: data.to_vec() };
        runner.hear(machine, Numbers::Message(message), Instant::now());
    }

    fn let_in(runner: &mut Runner, machine: &str) {
        runner.hear(machine, Numbers::Elevated(true), Instant::now());
        runner.hear(machine, Numbers::Ready, Instant::now());
    }

    fn ops(runner: &mut Runner) -> Vec<Option<u8>> {
        std::iter::from_fn(|| runner.next_said()).map(|said| said.op).collect()
    }

    #[test]
    fn a_long_script_goes_in_parts_and_its_output_comes_back() {
        let script = "x".repeat(PART * 2 + 1);
        let mut runner = runner(&script, &["pc"]);
        let_in(&mut runner, "id-pc");
        let said: Vec<Said> = std::iter::from_fn(|| runner.next_said()).collect();
        assert_eq!(said.iter().map(|said| said.data.len()).collect::<Vec<_>>(), [PART, PART, 1]);
        assert_eq!(said[0].header["length"], script.len());
        assert_eq!(said[2].header, json!({ "id": "run", "offset": PART * 2 }));
        assert!(!runner.is_sent());

        hear(&mut runner, "id-pc", op::STATE, json!({ "state": "running", "from": 0 }), &[]);
        assert!(runner.is_sent());
        hear(&mut runner, "id-pc", op::OUTPUT, json!({ "offset": 0 }), b"one\n");
        // Twice, as after a dropped link.
        hear(&mut runner, "id-pc", op::OUTPUT, json!({ "offset": 0 }), b"one\n");
        // Over, with a bit still to come.
        hear(&mut runner, "id-pc", op::STATE, json!({ "state": "done", "code": 3, "length": 8 }), &[]);
        assert_eq!(runner.wanted().len(), 1);
        hear(&mut runner, "id-pc", op::OUTPUT, json!({ "offset": 4 }), b"two\n");
        assert!(runner.wanted().is_empty());
        assert_eq!(runner.take_printed(), b"one\ntwo\n");
        let result = runner.first().unwrap();
        assert_eq!((result.code, result.cut, result.text().as_str()), (Some(3), false, "one\ntwo\n"));
        assert_eq!(ops(&mut runner), [Some(op::ACK), Some(op::ACK)]);
    }

    #[test]
    fn after_a_dropped_link_it_goes_on_and_never_runs_twice() {
        let mut runner = runner("echo", &["a", "b"]);
        let_in(&mut runner, "id-a");
        assert_eq!(ops(&mut runner), [Some(op::RUN)]);
        hear(&mut runner, "id-a", op::STATE, json!({ "state": "running" }), &[]);
        hear(&mut runner, "id-a", op::OUTPUT, json!({ "offset": 0 }), b"12345");
        runner.lost(Instant::now());
        assert!(!runner.has_said());
        assert!(runner.results()[0].away);
        let_in(&mut runner, "id-a");
        let_in(&mut runner, "id-b");
        let watch = runner.next_said().unwrap();
        assert_eq!((watch.op, watch.header), (Some(op::WATCH), json!({ "id": "run", "offset": 5 })));
        assert_eq!(ops(&mut runner), [Some(op::RUN)]);
        // What's gone there meanwhile is said to be.
        hear(&mut runner, "id-a", op::STATE, json!({ "state": "done", "code": 0, "from": 9, "length": 9 }), &[]);
        assert!(runner.results()[0].cut);
        assert_eq!(runner.wanted(), HashSet::from(["id-b".to_owned()]));
    }

    #[test]
    fn one_code_does_for_all_of_them() {
        let now = Instant::now();
        let mut runner = runner("echo", &["a", "b"]);
        runner.hear("id-a", Numbers::Elevated(false), now);
        runner.hear("id-a", Numbers::Ready, now);
        assert!(runner.needs_code() && !runner.has_said());
        runner.code(true, now);
        assert!(!runner.needs_code());
        assert_eq!(ops(&mut runner), [None]);
        runner.hear("id-b", Numbers::Elevated(false), now);
        assert_eq!(ops(&mut runner), [None]);
        runner.hear("id-a", Numbers::Elevated(true), now);
        assert_eq!(ops(&mut runner), [Some(op::RUN)]);
        // Later it takes another one.
        runner.lost(now);
        runner.hear("id-a", Numbers::Elevated(false), now + CODE_LASTS);
        assert!(runner.needs_code());
        runner.code(false, now);
        assert_eq!(runner.results()[0].bucket(), Bucket::Failed);
    }

    #[test]
    fn stopping_reaches_those_that_have_it() {
        let mut runner = runner("sleep 9", &["a", "b", "c"]);
        let_in(&mut runner, "id-a");
        let_in(&mut runner, "id-c");
        hear(&mut runner, "id-a", op::STATE, json!({ "state": "running" }), &[]);
        hear(&mut runner, "id-c", op::STATE, json!({ "state": "running" }), &[]);
        runner.hear("id-c", Numbers::Ended, Instant::now());
        ops(&mut runner);
        runner.stop();
        assert_eq!(ops(&mut runner), [Some(op::STOP)]);
        assert_eq!(runner.results()[1].phase, Phase::Refused);
        // The one that's away is told once it's back.
        let_in(&mut runner, "id-c");
        assert_eq!(ops(&mut runner), [Some(op::WATCH), Some(op::STOP)]);
        // And not waited for forever.
        runner.lost(Instant::now());
        runner.give_up(Instant::now() + PATIENCE);
        assert!(runner.wanted().is_empty());
    }

    #[test]
    fn a_machine_can_refuse() {
        let mut runner = runner("echo", &["a"]);
        let_in(&mut runner, "id-a");
        hear(&mut runner, "id-a", op::ERROR, json!({ "message": "not as root" }), &[]);
        let result = runner.first().unwrap();
        assert_eq!((result.phase, result.message.as_deref()), (Phase::Refused, Some("not as root")));
        assert!(runner.wanted().is_empty());
    }

    #[test]
    fn only_the_end_of_much_output_is_kept() {
        let mut result = crate::results::tests::result("a", "", Phase::Running, None);
        for _ in 0..KEEP / 1000 * 2 {
            keep(&mut result, [&[b'x'; 999][..], b"\n"].concat().as_slice());
        }
        assert!(result.cut && result.output.len() <= KEEP + KEEP / 4 && result.output.len().is_multiple_of(1000));
    }

    #[test]
    fn one_it_has_already_is_followed_and_what_it_ran_is_listed() {
        let pc = machine("A", true);
        let mut runner = Runner::watch("run".into(), vec![Outcome::new(&pc, Phase::Running)], true, Instant::now());
        let_in(&mut runner, "id-A");
        assert_eq!(ops(&mut runner), [Some(op::WATCH)]);
        hear(&mut runner, "id-A", op::STATE, json!({ "state": "done", "code": 0, "length": 2, "from": 0 }), &[]);
        hear(&mut runner, "id-A", op::OUTPUT, json!({ "offset": 0 }), b"hi");
        assert_eq!((runner.take_printed().as_slice(), runner.wanted().len()), (b"hi".as_slice(), 0));

        let question = vec![(op::RUNS, json!({ "id": "runs" }), Vec::new())];
        let two = Runner::asking("runs", vec![(&pc, question.clone()), (&machine("B", true), question.clone())], Instant::now());
        assert_eq!(two.waits_for().unwrap(), "Waiting for 2 of 2 machines…");
        let mut runner = Runner::asking("runs", vec![(&pc, question)], Instant::now());
        let_in(&mut runner, "id-A");
        assert_eq!(ops(&mut runner), [Some(op::RUNS)]);
        for (last, name) in [(false, "one"), (true, "two")] {
            assert!(!runner.wanted().is_empty());
            let header = json!({ "id": "runs", "last": last });
            let message = Message { op: op::LISTED, header, data: json!([name]).to_string().into_bytes() };
            runner.hear("id-A", Numbers::Message(message), Instant::now());
        }
        assert!(runner.wanted().is_empty());
        assert_eq!(runner.answers()[0].1, [json!("one"), json!("two")]);
    }
}
