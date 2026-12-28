//! What's worth telling somebody about while nobody looks: this computer
//! holds its own numbers against its owner's rules, writes down what happens,
//! and has the relay tell those it should.
//!
//! What's told says what happened, so the relay reads it, and whoever carries
//! it on; the owner can have any of their ways say no more than that there's
//! something. The rest of the numbers, and the log, are only read end to end
//! encrypted.
//!
//! The rules are those of dashboard/src/analytics/alerts.ts, whose thresholds,
//! margins and times these are too: change them together.

use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

const LOGGED: usize = 100;
/// Kept for the relay while it can't be reached; the oldest go first.
const WAITING: usize = 20;
/// Ways one rule can have.
const MOST_WAYS: usize = 8;
/// How long a reading has to be back to normal.
const CLEAR_AFTER: u64 = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Cpu,
    Memory,
    Disk,
    Temperature,
}

const KINDS: [Kind; 4] = [Kind::Cpu, Kind::Memory, Kind::Disk, Kind::Temperature];

/// When to say something, and by which of the owner's ways, which the relay
/// keeps: here they're only names.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rule {
    pub enabled: bool,
    /// Percent in use, percent free for a disk, or °C.
    pub limit: f64,
    /// For how long.
    pub seconds: u32,
    pub tell: Vec<String>,
}

impl Default for Rule {
    fn default() -> Self {
        Self { enabled: false, limit: 90.0, seconds: 0, tell: Vec::new() }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rules {
    pub cpu: Rule,
    pub memory: Rule,
    pub disk: Rule,
    pub temperature: Rule,
    /// The ways that only say there's something, not what.
    pub discreet: Vec<String>,
    /// Whether they're told when it's over too.
    pub over: bool,
}

impl Default for Rules {
    fn default() -> Self {
        let rule = |limit, seconds| Rule { limit, seconds, ..Rule::default() };
        Self {
            cpu: rule(90.0, 60),
            memory: rule(90.0, 10),
            disk: rule(10.0, 0),
            temperature: rule(90.0, 10),
            discreet: Vec::new(),
            over: true,
        }
    }
}

impl Rules {
    fn of(&self, kind: Kind) -> &Rule {
        match kind {
            Kind::Cpu => &self.cpu,
            Kind::Memory => &self.memory,
            Kind::Disk => &self.disk,
            Kind::Temperature => &self.temperature,
        }
    }

    /// Whether they could be rules at all.
    fn make_sense(&self) -> bool {
        let named = |ways: &[String]| {
            ways.len() <= MOST_WAYS && ways.iter().all(|way| !way.is_empty() && way.len() <= 64 && way.is_ascii())
        };
        let within = |kind, least: f64, most: f64| {
            let rule = self.of(kind);
            (least..=most).contains(&rule.limit) && rule.seconds <= 3600 && named(&rule.tell)
        };
        within(Kind::Cpu, 1.0, 100.0)
            && within(Kind::Memory, 1.0, 100.0)
            && within(Kind::Disk, 1.0, 99.0)
            && within(Kind::Temperature, 20.0, 130.0)
            && named(&self.discreet)
    }
}

/// What the rules look at. None where the computer can't tell.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Reading {
    pub cpu: f64,
    pub memory: f64,
    /// The fullest drive, and how much of it is free.
    pub disk: Option<(String, f64)>,
    pub temperature: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// Unix milliseconds.
    t: i64,
    kind: Kind,
    /// Or it's over.
    fired: bool,
    message: String,
}

/// What the relay is asked to pass on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Notice {
    /// Unix milliseconds: it may have waited.
    pub t: i64,
    pub over: bool,
    pub ways: Vec<Way>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Way {
    pub id: String,
    /// What happened, unless the owner wants that kept from this way.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

/// All of it, as it's on disk.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    rules: Rules,
    log: VecDeque<Entry>,
    /// Those that are on. A full disk isn't news again after every restart.
    active: Vec<Kind>,
    waiting: VecDeque<Notice>,
}

/// What a viewer is shown.
#[derive(Serialize)]
pub struct Shown<'a> {
    rules: &'a Rules,
    log: &'a VecDeque<Entry>,
    active: &'a [Kind],
}

pub struct Alerts {
    file: PathBuf,
    kept: Kept,
    /// Since when each rule's condition has held, or its way out of it has.
    since: [Option<u64>; KINDS.len()],
}

impl Alerts {
    pub fn open(file: PathBuf) -> Self {
        let kept = match fs::read(&file) {
            Ok(json) => serde_json::from_slice(&json).unwrap_or_else(|error| {
                tracing::warn!("{}: {error}; starting without alerts", file.display());
                Kept::default()
            }),
            Err(_) => Kept::default(),
        };
        Self { file, kept, since: Default::default() }
    }

    pub fn shown(&self) -> Shown<'_> {
        Shown { rules: &self.kept.rules, log: &self.kept.log, active: &self.kept.active }
    }

    /// The owner's new rules, unless they make no sense.
    pub fn set(&mut self, rules: Rules) -> Result<(), &'static str> {
        if !rules.make_sense() {
            return Err("these alerts make no sense to this machine");
        }
        self.kept.active.retain(|kind| rules.of(*kind).enabled);
        self.kept.rules = rules;
        self.save();
        Ok(())
    }

    /// Holds a reading against the rules. `clock` only goes forward, in
    /// milliseconds; `now` is the time to write down. Whether there's
    /// something new for the relay.
    pub fn look(&mut self, reading: &Reading, clock: u64, now: i64) -> bool {
        let (had, mut news) = (self.kept.waiting.len(), false);
        for (at, kind) in KINDS.into_iter().enumerate() {
            let rule = self.kept.rules.of(kind);
            let active = self.kept.active.contains(&kind);
            let Some((beyond, back, words)) = rule.enabled.then(|| judge(kind, rule.limit, reading)).flatten() else {
                self.since[at] = None;
                continue;
            };
            let (turning, hold) = if active { (back, CLEAR_AFTER) } else { (beyond, u64::from(rule.seconds) * 1000) };
            if !turning {
                self.since[at] = None;
            } else if clock.saturating_sub(*self.since[at].get_or_insert(clock)) >= hold {
                self.since[at] = None;
                self.turned(kind, !active, words, now);
                news = true;
            }
        }
        if news {
            self.save();
        }
        self.kept.waiting.len() > had
    }

    fn turned(&mut self, kind: Kind, fired: bool, (beyond, back): (String, String), now: i64) {
        let Kept { rules, log, active, waiting } = &mut self.kept;
        let message = if fired { beyond } else { back };
        active.retain(|on| *on != kind);
        if fired {
            active.push(kind);
        }
        let ways: Vec<Way> = rules
            .of(kind)
            .tell
            .iter()
            .map(|id| Way { id: id.clone(), text: (!rules.discreet.contains(id)).then(|| message.clone()) })
            .collect();
        if !ways.is_empty() && (fired || rules.over) {
            waiting.push_back(Notice { t: now, over: !fired, ways });
            while waiting.len() > WAITING {
                waiting.pop_front();
            }
        }
        log.push_front(Entry { t: now, kind, fired, message });
        log.truncate(LOGGED);
    }

    /// The oldest notice the relay hasn't had.
    pub fn waiting(&self) -> Option<Notice> {
        self.kept.waiting.front().cloned()
    }

    /// It has now.
    pub fn told(&mut self) {
        self.kept.waiting.pop_front();
        self.save();
    }

    fn save(&self) {
        let temporary = self.file.with_extension("tmp");
        let written = (|| {
            let mut file = OpenOptions::new().create(true).write(true).truncate(true).mode(0o600).open(&temporary)?;
            file.write_all(&serde_json::to_vec(&self.kept)?)?;
            file.sync_all()?;
            fs::rename(&temporary, &self.file)
        })();
        if let Err(error) = written {
            tracing::warn!("couldn't keep the alerts: {error}");
        }
    }
}

/// Whether a reading is beyond the limit, or well back from it, and the words
/// for each. None if there's no such reading.
fn judge(kind: Kind, limit: f64, reading: &Reading) -> Option<(bool, bool, (String, String))> {
    // A limit near either end would have it end where no reading can go.
    let within = |percent: f64| percent.clamp(0.0, 100.0);
    Some(match kind {
        Kind::Cpu => (
            reading.cpu > limit,
            reading.cpu <= within(limit - 10.0),
            (format!("CPU over {limit}% (now {:.0}%)", reading.cpu), format!("CPU back under {limit}%")),
        ),
        Kind::Memory => (
            reading.memory > limit,
            reading.memory <= within(limit - 5.0),
            (format!("Memory over {limit}% (now {:.0}%)", reading.memory), format!("Memory back under {limit}%")),
        ),
        Kind::Disk => {
            let (name, free) = reading.disk.as_ref()?;
            let words = (
                format!("{name} has {free:.0}% free (under {limit}%)"),
                format!("Every drive has {limit}% free again"),
            );
            (*free < limit, *free >= within(limit + 2.0), words)
        }
        Kind::Temperature => {
            let hottest = reading.temperature?;
            let words = (format!("{hottest:.0} °C, over {limit} °C"), format!("Temperature back under {limit} °C"));
            (hottest > limit, hottest <= limit - 5.0, words)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::tests::Scratch;

    fn on(limit: f64, seconds: u32, tell: &[&str]) -> Rule {
        Rule { enabled: true, limit, seconds, tell: tell.iter().map(|&way| way.to_owned()).collect() }
    }

    fn cpu(cpu: f64) -> Reading {
        Reading { cpu, ..Reading::default() }
    }

    fn disk(free: f64) -> Reading {
        Reading { disk: Some(("/".into(), free)), ..Reading::default() }
    }

    fn opened(scratch: &Scratch) -> Alerts {
        fs::create_dir_all(&scratch.0).unwrap();
        Alerts::open(scratch.0.join("alerts.json"))
    }

    #[test]
    fn it_takes_a_while_to_start_and_to_end() {
        let scratch = Scratch::new("alerts-while");
        let mut alerts = opened(&scratch);
        alerts.set(Rules { cpu: on(90.0, 60, &["mail"]), ..Rules::default() }).unwrap();
        assert!(!alerts.look(&cpu(95.0), 0, 1));
        // A moment under it starts the wait again.
        assert!(!alerts.look(&cpu(85.0), 30_000, 2));
        assert!(!alerts.look(&cpu(95.0), 31_000, 3));
        assert!(!alerts.look(&cpu(95.0), 90_999, 4));
        assert!(alerts.look(&cpu(96.0), 91_000, 5));
        assert!(!alerts.look(&cpu(96.0), 200_000, 6), "once");
        // Just under the limit isn't over yet.
        assert!(!alerts.look(&cpu(85.0), 201_000, 7));
        assert!(!alerts.look(&cpu(85.0), 300_000, 8));
        assert!(!alerts.look(&cpu(80.0), 301_000, 9));
        assert!(alerts.look(&cpu(80.0), 311_000, 10));
        let log: Vec<_> = alerts.kept.log.iter().map(|entry| (entry.t, entry.fired, entry.message.as_str())).collect();
        assert_eq!(log, [(10, false, "CPU back under 90%"), (5, true, "CPU over 90% (now 96%)")]);
    }

    #[test]
    fn a_discreet_way_does_not_say_what() {
        let scratch = Scratch::new("alerts-ways");
        let mut alerts = opened(&scratch);
        let rules = Rules { disk: on(10.0, 0, &["mail", "hook"]), discreet: vec!["mail".into()], ..Rules::default() };
        alerts.set(Rules { over: false, ..rules }).unwrap();
        assert!(alerts.look(&disk(4.2), 0, 7));
        let way = |id: &str, text: Option<&str>| Way { id: id.into(), text: text.map(str::to_owned) };
        let ways = vec![way("mail", None), way("hook", Some("/ has 4% free (under 10%)"))];
        assert_eq!(alerts.waiting(), Some(Notice { t: 7, over: false, ways }));
        assert!(!serde_json::to_string(&way("mail", None)).unwrap().contains("text"));
        alerts.told();
        assert_eq!(alerts.waiting(), None);
        // That it's over is only written down.
        alerts.look(&disk(50.0), 1000, 8);
        assert!(!alerts.look(&disk(50.0), 11_000, 9));
        assert_eq!((alerts.kept.log.len(), alerts.waiting()), (2, None));
    }

    #[test]
    fn a_restart_changes_nothing() {
        let scratch = Scratch::new("alerts-restart");
        let mut alerts = opened(&scratch);
        alerts.set(Rules { disk: on(10.0, 0, &["mail"]), ..Rules::default() }).unwrap();
        assert!(alerts.look(&disk(4.0), 0, 7));
        let mut again = opened(&scratch);
        assert_eq!((again.waiting(), &again.kept.rules), (alerts.waiting(), &alerts.kept.rules));
        assert!(!again.look(&disk(4.0), 0, 8), "it's still the same alert");
        // Off is off: no word of its end.
        again.set(Rules::default()).unwrap();
        assert!(again.kept.active.is_empty());
        assert!(!again.look(&disk(50.0), 60_000, 9));
    }

    #[test]
    fn no_reading_is_no_alert() {
        let scratch = Scratch::new("alerts-none");
        let mut alerts = opened(&scratch);
        alerts.set(Rules { temperature: on(80.0, 0, &["mail"]), disk: on(10.0, 0, &["mail"]), ..Rules::default() }).unwrap();
        assert!(!alerts.look(&cpu(100.0), 0, 1));
        assert!(alerts.kept.log.is_empty());
    }

    #[test]
    fn nonsense_is_refused_and_nothing_piles_up() {
        let scratch = Scratch::new("alerts-nonsense");
        let mut alerts = opened(&scratch);
        for limit in [f64::NAN, 0.0, 101.0] {
            assert!(alerts.set(Rules { cpu: on(limit, 0, &[]), ..Rules::default() }).is_err());
        }
        let many: Vec<String> = (0..=MOST_WAYS).map(|n| n.to_string()).collect();
        assert!(alerts.set(Rules { discreet: many, ..Rules::default() }).is_err());
        alerts.set(Rules { cpu: on(50.0, 0, &["mail"]), ..Rules::default() }).unwrap();
        for turn in 0..200_u64 {
            alerts.look(&cpu(if turn % 2 == 0 { 90.0 } else { 0.0 }), turn * 20_000, 0);
            alerts.look(&cpu(if turn % 2 == 0 { 90.0 } else { 0.0 }), turn * 20_000 + 10_000, 0);
        }
        assert_eq!((alerts.kept.log.len(), alerts.kept.waiting.len()), (LOGGED, WAITING));
    }
}
