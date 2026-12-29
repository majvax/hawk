//! This computer's health: sampled once a second, and kept here, never on
//! the relay. agent/windows/service/metrics.hpp does the same on Windows; the
//! messages are described there.

mod inventory;
mod read;

use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rustix::process::{Pid, PidfdFlags, Signal};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::{mpsc::UnboundedSender, watch};

pub use read::Info;
use read::{Reader, Sample};

use hawk_client::may;

use crate::access::Admission;
use crate::alerts::{Alerts, Notice, Rules};
use crate::hub::Message;

/// The channel's ops, theirs and ours.
pub mod op {
    pub const SUBSCRIBE: u8 = 1;
    pub const UNSUBSCRIBE: u8 = 2;
    pub const HISTORY: u8 = 3;
    pub const PROCESSES: u8 = 4;
    pub const ALERTS: u8 = 5;
    pub const SET_ALERTS: u8 = 6;
    pub const INVENTORY: u8 = 7;
    pub const INFO: u8 = 17;
    pub const SAMPLE: u8 = 18;
    pub const HISTORY_DATA: u8 = 19;
    pub const PROCESS_LIST: u8 = 20;
    pub const ERROR: u8 = 23;
    pub const ALERTS_NOW: u8 = 24;
    pub const INVENTORY_DATA: u8 = 25;
}

const EVERY: Duration = Duration::from_secs(1);
const SECONDS_KEPT: usize = 3600;
const DAY: i64 = 86_400;

fn unix_millis() -> i64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    i64::try_from(now.as_millis()).unwrap_or(i64::MAX)
}

/// What a point of history keeps: cpu, mem, gpu, vram, rx, tx, read, write.
const COLUMNS: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Point {
    /// Unix seconds.
    time: i64,
    values: [f64; COLUMNS],
}

/// On disk: the time, then the columns, little-endian.
const RECORD: usize = 8 + 8 * COLUMNS;

impl Point {
    fn of(sample: &Sample) -> Self {
        let busiest = sample.gpus.iter().map(|gpu| gpu.util).fold(0.0, f64::max);
        let vram: u64 = sample.gpus.iter().map(|gpu| gpu.dedicated_used).sum();
        let Sample { cpu, mem_used, net_rx, net_tx, disk_read, disk_write, .. } = *sample;
        let values = [cpu, mem_used as f64, busiest, vram as f64, net_rx, net_tx, disk_read, disk_write];
        Self { time: sample.t / 1000, values }
    }

    fn mean(time: i64, points: &[[f64; COLUMNS]]) -> Self {
        let column = |at: usize| points.iter().map(|values| values[at]).sum::<f64>() / points.len() as f64;
        Self { time, values: std::array::from_fn(column) }
    }

    fn encode(&self) -> Vec<u8> {
        let values = self.values.iter().flat_map(|value| value.to_le_bytes());
        self.time.to_le_bytes().into_iter().chain(values).collect()
    }

    fn decode(record: &[u8]) -> Self {
        let eight = |at: usize| record[at * 8..][..8].try_into().expect("eight bytes");
        Self { time: i64::from_le_bytes(eight(0)), values: std::array::from_fn(|at| f64::from_le_bytes(eight(at + 1))) }
    }
}

/// A range as the dashboard names it: how far back and how coarse, in
/// seconds, and whether from the one-a-second history.
struct Range {
    name: &'static str,
    span: i64,
    step: i64,
    seconds: bool,
}

const RANGES: [Range; 6] = [
    Range { name: "5m", span: 300, step: 1, seconds: true },
    Range { name: "1h", span: 3600, step: 5, seconds: true },
    Range { name: "24h", span: DAY, step: 120, seconds: false },
    Range { name: "7d", span: 7 * DAY, step: 900, seconds: false },
    Range { name: "30d", span: 30 * DAY, step: 3600, seconds: false },
    Range { name: "90d", span: 90 * DAY, step: 3 * 3600, seconds: false },
];

#[derive(Debug, Default, Serialize)]
struct History {
    range: &'static str,
    step: i64,
    t: Vec<i64>,
    cpu: Vec<f64>,
    mem: Vec<f64>,
    gpu: Vec<f64>,
    vram: Vec<f64>,
    rx: Vec<f64>,
    tx: Vec<f64>,
    read: Vec<f64>,
    write: Vec<f64>,
}

impl Range {
    /// `points` averaged into this range's steps. A step with nothing in it
    /// is left out, which the charts draw as a gap.
    fn of(&self, points: &VecDeque<Point>, now: i64) -> History {
        let mut history = History { range: self.name, step: self.step, ..History::default() };
        let recent: Vec<&Point> = points.iter().filter(|point| point.time >= now - self.span).collect();
        for step in recent.chunk_by(|a, b| a.time.div_euclid(self.step) == b.time.div_euclid(self.step)) {
            let values: Vec<_> = step.iter().map(|point| point.values).collect();
            let time = step[0].time.div_euclid(self.step) * self.step;
            let [cpu, mem, gpu, vram, rx, tx, read, write] = Point::mean(time, &values).values;
            history.t.push(time);
            history.cpu.push((cpu * 10.0).round() / 10.0);
            history.gpu.push((gpu * 10.0).round() / 10.0);
            for (column, bytes) in [
                (&mut history.mem, mem),
                (&mut history.vram, vram),
                (&mut history.rx, rx),
                (&mut history.tx, tx),
                (&mut history.read, read),
                (&mut history.write, write),
            ] {
                column.push(bytes.round());
            }
        }
        history
    }
}

/// The history: the last hour by the second, and `days` by the minute,
/// which is on disk too.
struct Store {
    days: u32,
    file: PathBuf,
    /// How many points the file has.
    written: usize,
    seconds: VecDeque<Point>,
    minutes: VecDeque<Point>,
    /// The minute going on.
    minute: (i64, Vec<[f64; COLUMNS]>),
}

impl Store {
    fn open(file: PathBuf, days: u32) -> Self {
        let bytes = fs::read(&file).unwrap_or_default();
        let minutes: VecDeque<Point> = bytes.as_chunks::<RECORD>().0.iter().map(|record| Point::decode(record)).collect();
        let mut store =
            Self { days, file, written: minutes.len(), seconds: VecDeque::new(), minutes, minute: (0, Vec::new()) };
        // The computer may have gone off while writing.
        let torn = !bytes.len().is_multiple_of(RECORD);
        if store.forget(unix_millis() / 1000) || torn {
            store.rewrite();
        }
        store
    }

    /// Drops what's too old, or from a clock that was ahead of `now`.
    fn forget(&mut self, now: i64) -> bool {
        let had = self.minutes.len();
        let oldest = now - i64::from(self.days) * DAY;
        self.minutes.retain(|point| point.time >= oldest && point.time <= now && point.values.iter().all(|value| value.is_finite()));
        had != self.minutes.len()
    }

    fn rewrite(&mut self) {
        let temporary = self.file.with_extension("tmp");
        let bytes: Vec<u8> = self.minutes.iter().flat_map(Point::encode).collect();
        let written = (|| {
            let mut file = OpenOptions::new().create(true).write(true).truncate(true).mode(0o600).open(&temporary)?;
            file.write_all(&bytes)?;
            fs::rename(&temporary, &self.file)
        })();
        match written {
            Ok(()) => self.written = self.minutes.len(),
            Err(error) => tracing::warn!("couldn't keep the history: {error}"),
        }
    }

    fn push(&mut self, point: Point) {
        while self.seconds.back().is_some_and(|last| last.time >= point.time) {
            self.seconds.pop_back(); // the clock was put back
        }
        self.seconds.push_back(point);
        if self.seconds.len() > SECONDS_KEPT {
            self.seconds.pop_front();
        }
        let minute = point.time.div_euclid(60) * 60;
        if self.minute.0 != minute && !self.minute.1.is_empty() {
            let over = Point::mean(self.minute.0, &std::mem::take(&mut self.minute.1));
            self.minutes.push_back(over);
            self.keep(over, point.time);
        }
        self.minute.0 = minute;
        self.minute.1.push(point.values);
    }

    fn keep(&mut self, minute: Point, now: i64) {
        self.forget(now);
        // It grows by a line a minute, and is tidied when half of it is old.
        if self.written > 2 * self.minutes.len() + 60 {
            self.rewrite();
            return;
        }
        let appended = OpenOptions::new().create(true).append(true).mode(0o600).open(&self.file);
        match appended.and_then(|mut file| file.write_all(&minute.encode())) {
            Ok(()) => self.written += 1,
            Err(error) => tracing::warn!("couldn't keep the history: {error}"),
        }
    }

    fn history(&self, range: &str, now: i64) -> Option<History> {
        let range = ranges(self.days).find(|known| known.name == range)?;
        Some(range.of(if range.seconds { &self.seconds } else { &self.minutes }, now))
    }
}

/// Those the history is long enough for: a longer one would be mostly gap.
fn ranges(days: u32) -> impl Iterator<Item = &'static Range> {
    RANGES.iter().filter(move |range| range.seconds || range.span <= i64::from(days) * DAY)
}

/// Where lists go that take a moment: of processes, or of what's installed.
pub type Lists = UnboundedSender<(u64, Message)>;

pub struct Metrics {
    info: Info,
    store: Arc<Mutex<Store>>,
    /// The newest sample, as it goes out.
    pub samples: watch::Receiver<Vec<u8>>,
    wanted: mpsc::Sender<(u64, Lists)>,
    alerts: Arc<Mutex<Alerts>>,
    /// Changes when there's an alert for the relay.
    pub noticed: watch::Receiver<()>,
    sampling: std::thread::JoinHandle<()>,
}

#[derive(Deserialize)]
struct Wanted {
    range: String,
}

#[derive(Deserialize)]
struct WantedAlerts {
    rules: Rules,
}

impl Metrics {
    /// Starts sampling; the history goes to `file`.
    pub fn start(file: PathBuf, alerts: PathBuf, days: u32) -> Self {
        let mut reader = Reader::new();
        let info = reader.info(days, ranges(days).map(|range| range.name).collect());
        let store = Arc::new(Mutex::new(Store::open(file, days)));
        let (sender, samples) = watch::channel(Vec::new());
        let (wanted, lists) = mpsc::channel::<(u64, Lists)>();
        let kept = store.clone();
        let alerts = Arc::new(Mutex::new(Alerts::open(alerts)));
        let watched = alerts.clone();
        let (notice, noticed) = watch::channel(());
        let started = Instant::now();
        let sampling = std::thread::spawn(move || {
            let mut next = Instant::now() + EVERY;
            loop {
                match lists.recv_timeout(next.saturating_duration_since(Instant::now())) {
                    Ok((viewer, to)) => {
                        let list = json!({ "t": unix_millis(), "processes": reader.processes() });
                        let _ = to.send((viewer, message(op::PROCESS_LIST, &list)));
                    }
                    Err(RecvTimeoutError::Timeout) => {
                        let sample = reader.sample();
                        kept.lock().unwrap_or_else(PoisonError::into_inner).push(Point::of(&sample));
                        let clock = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
                        let mut alerts = watched.lock().unwrap_or_else(PoisonError::into_inner);
                        if alerts.look(&sample.reading(), clock, sample.t) {
                            notice.send_replace(());
                        }
                        drop(alerts);
                        sender.send_replace(serde_json::to_vec(&sample).expect("plain data"));
                        // After a sleep, on from now rather than catching up.
                        next = (next + EVERY).max(Instant::now());
                    }
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        });
        Self { info, store, samples, wanted, alerts, noticed, sampling }
    }

    /// Ends it, and lets go of the files another one may want.
    pub fn close(self) {
        drop(self.wanted);
        let _ = self.sampling.join();
    }

    fn alerts(&self) -> MutexGuard<'_, Alerts> {
        self.alerts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The oldest alert the relay hasn't had, until [`Self::told`].
    pub fn notice(&self) -> Option<Notice> {
        self.alerts().waiting()
    }

    pub fn told(&self) {
        self.alerts().told();
    }

    /// Answers a viewer; what takes longer comes to `lists` instead.
    pub fn answer(&self, viewer: u64, who: &Admission, asked: &Message, lists: &Lists) -> Vec<Message> {
        let needed = match asked.op {
            op::SUBSCRIBE => may::NUMBERS,
            op::HISTORY => may::HISTORY,
            op::PROCESSES => may::PROCESSES,
            op::ALERTS => may::ALERTS_SEE,
            op::SET_ALERTS => may::ALERTS_CHANGE,
            op::INVENTORY if who.may(may::PROGRAMS) => may::PROGRAMS,
            op::INVENTORY => may::HARDWARE,
            _ => return Vec::new(),
        };
        if !who.may(needed) {
            return vec![refused("you may not see or change this on this machine")];
        }
        match asked.op {
            op::SUBSCRIBE => {
                let mut answers = vec![message(op::INFO, &self.info)];
                let sample = self.samples.borrow();
                if !sample.is_empty() {
                    answers.push(sampled(&sample));
                }
                answers
            }
            op::HISTORY => {
                let range = serde_json::from_slice::<Wanted>(&asked.header).map(|wanted| wanted.range);
                let store = self.store.lock().unwrap_or_else(PoisonError::into_inner);
                match range.ok().and_then(|range| store.history(&range, unix_millis() / 1000)) {
                    Some(history) => vec![message(op::HISTORY_DATA, &history)],
                    None => vec![refused("this machine doesn't keep that much history")],
                }
            }
            op::ALERTS => vec![message(op::ALERTS_NOW, &self.alerts().shown())],
            op::SET_ALERTS => {
                let mut alerts = self.alerts();
                let wanted = serde_json::from_slice::<WantedAlerts>(&asked.header).map_err(|_| "unreadable alerts");
                match wanted.and_then(|wanted| alerts.set(wanted.rules)) {
                    Ok(()) => vec![message(op::ALERTS_NOW, &alerts.shown())],
                    Err(why) => vec![refused(why)],
                }
            }
            op::INVENTORY => {
                // It may take a moment, and programs of their own.
                let (info, lists) = (self.info.clone(), lists.clone());
                let (hardware, software) = (who.may(may::HARDWARE), who.may(may::PROGRAMS));
                std::thread::spawn(move || {
                    let _ = lists.send((viewer, message(op::INVENTORY_DATA, &inventory::read(&info, hardware, software))));
                });
                Vec::new()
            }
            op::PROCESSES => {
                let _ = self.wanted.send((viewer, lists.clone()));
                Vec::new()
            }
            _ => Vec::new(),
        }
    }
}

fn message(op: u8, body: &impl Serialize) -> Message {
    Message { op, header: b"{}".to_vec(), data: serde_json::to_vec(body).expect("plain data") }
}

fn refused(why: &str) -> Message {
    Message { op: op::ERROR, header: json!({ "message": why }).to_string().into_bytes(), data: Vec::new() }
}

pub fn sampled(sample: &[u8]) -> Message {
    Message { op: op::SAMPLE, header: b"{}".to_vec(), data: sample.to_vec() }
}

/// A process as a viewer's list has it. The number alone may be another's by
/// the time they ask.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct Target {
    pub pid: u32,
    pub started: i64,
}

/// Asks a process to end; its name, or why it won't. Only one that a user they
/// `may` act as could end themselves: the service itself could end any.
pub fn end(target: Target, may: impl Fn(u32) -> bool) -> Result<String, String> {
    let gone = || "it has already ended".to_owned();
    if target.pid == std::process::id() {
        return Err("that's Hawk itself: it would end this connection".to_owned());
    }
    let pid = i32::try_from(target.pid).ok().and_then(Pid::from_raw).ok_or_else(gone)?;
    if pid.is_init() {
        return Err("the computer can't run without it".to_owned());
    }
    // Holds on to this one, whoever gets its number next.
    let process = rustix::process::pidfd_open(pid, PidfdFlags::empty()).map_err(|_| gone())?;
    let (whose, hawk) = (read::signalled_by(target.pid), read::is_this_program(target.pid));
    // Last, as it says that what was read is of the one that was meant.
    let (name, _) = read::started_at(target.pid).filter(|(_, started)| *started == target.started).ok_or_else(gone)?;
    if hawk {
        return Err("it's part of Hawk, which shows this computer's screen".to_owned());
    }
    let others = || "it belongs to another user".to_owned();
    if !whose.into_iter().any(may) {
        return Err(others());
    }
    match rustix::process::pidfd_send_signal(process, Signal::TERM) {
        Ok(()) => Ok(name),
        Err(rustix::io::Errno::PERM) => Err(others()),
        Err(_) => Err(gone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::tests::Scratch;

    fn point(time: i64, cpu: f64) -> Point {
        Point { time, values: [cpu, 100.0, 0.0, 0.0, 1.0, 2.0, 3.0, 4.0] }
    }

    #[test]
    fn a_range_averages_its_steps_and_leaves_gaps_out() {
        let points = [(599, 90.0), (600, 10.0), (601, 20.1), (604, 30.0), (620, 50.0)].map(|(time, cpu)| point(time, cpu));
        let hour = &RANGES[1];
        let history = hour.of(&VecDeque::from(points), 600 + hour.span);
        assert_eq!((history.t, history.cpu), (vec![600, 620], vec![20.0, 50.0]));
        assert_eq!((history.mem, history.write), (vec![100.0; 2], vec![4.0; 2]));
    }

    #[test]
    fn the_minutes_are_still_there_after_a_restart() {
        let scratch = Scratch::new("metrics");
        fs::create_dir_all(&scratch.0).unwrap();
        let file = scratch.0.join("metrics.bin");
        let now = (unix_millis() / 1000).div_euclid(60) * 60;
        // Too old, and from a clock that was ahead.
        let odd = [point(now - 9 * DAY, 1.0), point(now + DAY, 1.0)];
        fs::write(&file, odd.iter().flat_map(Point::encode).chain([1, 2, 3]).collect::<Vec<u8>>()).unwrap();
        let mut store = Store::open(file.clone(), 7);
        assert!(store.minutes.is_empty());
        for second in -120..1 {
            store.push(point(now + second, if second < -60 { 10.0 } else { 30.0 }));
        }
        assert_eq!(fs::metadata(&file).unwrap().len(), 2 * RECORD as u64);
        let again = Store::open(file, 7);
        assert_eq!(again.minutes, [point(now - 120, 10.0), point(now - 60, 30.0)]);
        assert_eq!(again.history("24h", now).unwrap().cpu, store.history("24h", now).unwrap().cpu);
        assert_eq!(store.history("5m", now).unwrap().t.len(), 121);
        assert!(store.history("30d", now).is_none() && store.history("ever", now).is_none());
    }

    #[test]
    fn a_clock_put_back_does_not_leave_two_of_a_moment() {
        let scratch = Scratch::new("metrics-clock");
        fs::create_dir_all(&scratch.0).unwrap();
        let mut store = Store::open(scratch.0.join("metrics.bin"), 7);
        for time in [100, 101, 102, 101] {
            store.push(point(time, time as f64));
        }
        assert_eq!(store.seconds.iter().map(|point| point.time).collect::<Vec<_>>(), [100, 101]);
    }

    #[test]
    fn only_the_process_that_was_meant_is_ended() {
        let mut child = std::process::Command::new("sleep").arg("60").spawn().unwrap();
        let (_, started) = read::started_at(child.id()).unwrap();
        assert!(end(Target { pid: child.id(), started: started - 5000 }, |_| true).is_err());
        assert_eq!(child.try_wait().unwrap(), None);
        // Its name is the shell's until it has started.
        std::thread::sleep(Duration::from_millis(50));
        let (target, mine) = (Target { pid: child.id(), started }, rustix::process::getuid().as_raw());
        assert!(end(target, |uid| uid == mine + 1).unwrap_err().contains("another user"));
        assert_eq!(child.try_wait().unwrap(), None);
        assert_eq!(end(target, |uid| uid == mine).as_deref(), Ok("sleep"));
        assert!(!child.wait().unwrap().success());
        assert!(end(target, |_| true).is_err());
        let me = std::process::id();
        assert!(end(Target { pid: me, started: read::started_at(me).unwrap().1 }, |_| true).is_err());
        assert!(end(Target { pid: 1, started: read::started_at(1).unwrap().1 }, |_| true).is_err());
    }
}
