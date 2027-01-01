//! How a machine is doing and what it's made of, as it says itself once it's
//! asked. The messages are in agent/windows/service/metrics.hpp.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use hawk_client::fleet::Permissions;
use hawk_client::may;
use hawk_client::session::Message;
use serde_json::{Value, json};

use crate::machines::{clean, size};

mod op {
    pub const SUBSCRIBE: u8 = 1;
    pub const HISTORY: u8 = 3;
    pub const PROCESSES: u8 = 4;
    pub const INVENTORY: u8 = 7;
    pub const INFO: u8 = 17;
    pub const SAMPLE: u8 = 18;
    pub const HISTORY_DATA: u8 = 19;
    pub const PROCESS_LIST: u8 = 20;
    pub const ERROR: u8 = 23;
    pub const INVENTORY_DATA: u8 = 25;
}

/// A machine tells one of its points for every few seconds of the last hour.
const HISTORY_EVERY: Duration = Duration::from_secs(60);

/// At one moment. Unix seconds, by its clock.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub at: i64,
    /// In percent.
    pub cpu: f64,
    /// In bytes, as the traffic of a second is.
    pub memory: f64,
    pub traffic: f64,
}

#[derive(Debug, Clone, Default)]
pub struct Now {
    pub cpu: f64,
    pub memory_used: u64,
    pub memory_total: u64,
    pub received: u64,
    pub sent: u64,
    /// Name, percent, and degrees if it has a sensor.
    pub graphics: Vec<(String, f64, Option<f64>)>,
    /// Name, free and all.
    pub volumes: Vec<(String, u64, u64)>,
    pub cpu_temperature: Option<f64>,
    pub uptime: u64,
}

#[derive(Debug, Clone)]
pub struct Process {
    pub pid: u64,
    pub name: String,
    pub user: String,
    pub cpu: f64,
    pub memory: u64,
    /// With its number, which one it is: numbers come back.
    pub started: i64,
}

#[derive(Debug, Clone)]
pub struct Program {
    pub name: String,
    pub version: String,
    pub about: String,
    pub size: Option<u64>,
}

#[derive(Debug, Clone, Default)]
pub struct Inventory {
    /// What there's something to say about, in as many lines.
    pub facts: Vec<(&'static str, Vec<String>)>,
    pub programs: Vec<Program>,
    /// Those that didn't fit in the answer.
    pub more: u64,
}

#[derive(Debug, Default)]
pub struct Health {
    may: Permissions,
    /// It takes questions.
    ready: bool,
    pub system: String,
    /// "4 cores, 8 threads".
    pub cores: String,
    pub now: Option<Now>,
    past: Vec<Point>,
    live: VecDeque<Point>,
    pub processes: Option<Vec<Process>>,
    pub inventory: Option<Inventory>,
    /// Why it told nothing.
    pub error: Option<String>,
    asked_history: Option<Instant>,
    asked_processes: Option<Instant>,
}

fn text(value: &Value) -> String {
    clean(value.as_str().unwrap_or_default().trim())
}

/// Whatever kind of number it is.
fn number(value: &Value) -> f64 {
    value.as_f64().filter(|number| number.is_finite()).unwrap_or(0.0)
}

/// Nothing is below zero here, and what's too large is as large as it gets.
#[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a cast takes the nearest there is")]
pub fn whole(number: f64) -> u64 {
    number.round() as u64
}

fn bytes(value: &Value) -> u64 {
    value.as_u64().unwrap_or_else(|| whole(number(value)))
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

impl Health {
    /// The machine lets us in: nothing was asked yet.
    pub fn start(may: Permissions) -> Self {
        Self { may, ready: true, ..Self::default() }
    }

    /// It takes questions at all.
    pub fn tells(&self) -> bool {
        self.ready
    }

    /// It's gone. What it told stays until it's back.
    pub fn stop(&mut self) {
        self.ready = false;
        self.now = None;
    }

    /// How far back its numbers go here, and what it calls that.
    pub fn range(&self) -> (i64, &'static str) {
        if self.may.has(may::HISTORY) { (3600, "1h") } else { (300, "5m") }
    }

    /// What to ask it now: op and header. Each is only said once.
    pub fn asks(&mut self, at: Instant, processes_every: Option<Duration>) -> Vec<(u8, Value)> {
        let mut asks = Vec::new();
        if !self.ready {
            return asks;
        }
        let due = |last: Option<Instant>, every| last.is_none_or(|last| at.duration_since(last) >= every);
        if self.may.has(may::NUMBERS) && due(self.asked_history, HISTORY_EVERY) {
            if self.asked_history.is_none() {
                asks.push((op::SUBSCRIBE, json!({})));
            }
            asks.push((op::HISTORY, json!({ "range": self.range().1 })));
        }
        if self.asked_history.is_none() && (self.may.has(may::HARDWARE) || self.may.has(may::PROGRAMS)) {
            asks.push((op::INVENTORY, json!({})));
        }
        if due(self.asked_history, HISTORY_EVERY) {
            self.asked_history = Some(at);
        }
        if let Some(every) = processes_every.filter(|every| self.may.has(may::PROCESSES) && due(self.asked_processes, *every)) {
            debug_assert!(!every.is_zero());
            self.asked_processes = Some(at);
            asks.push((op::PROCESSES, json!({})));
        }
        asks
    }

    /// What makes no sense is left out.
    pub fn hear(&mut self, message: &Message) {
        if message.op == op::ERROR {
            self.error = Some(text(&message.header["message"])).filter(|why| !why.is_empty());
            return;
        }
        let Ok(body) = serde_json::from_slice::<Value>(&message.data) else { return };
        match message.op {
            op::INFO => {
                self.system = text(&body["os"]);
                let (cores, threads) = (bytes(&body["cpu"]["cores"]), bytes(&body["cpu"]["threads"]));
                self.cores = if cores > 0 { format!("{cores} cores, {threads} threads") } else { String::new() };
            }
            op::SAMPLE => self.sample(&body),
            op::HISTORY_DATA => {
                let column = |name: &str, at: usize| number(&body[name][at]);
                let point = |(at, time): (usize, &Value)| {
                    let traffic = column("rx", at) + column("tx", at);
                    Some(Point { at: time.as_i64()?, cpu: column("cpu", at), memory: column("mem", at), traffic })
                };
                self.past = list(&body["t"]).iter().enumerate().filter_map(point).collect();
            }
            op::PROCESS_LIST => {
                let one = |process: &Value| Process {
                    pid: bytes(&process["pid"]),
                    name: text(&process["name"]),
                    user: text(&process["user"]),
                    cpu: number(&process["cpu"]),
                    memory: bytes(&process["memory"]),
                    started: process["started"].as_i64().unwrap_or(0),
                };
                self.processes = Some(list(&body["processes"]).iter().map(one).collect());
            }
            op::INVENTORY_DATA => self.inventory = Some(inventory(&body)),
            _ => return,
        }
        self.error = None;
    }

    fn sample(&mut self, body: &Value) {
        let degrees = |value: &Value| value.as_f64();
        let now = Now {
            cpu: number(&body["cpu"]),
            memory_used: bytes(&body["mem_used"]),
            memory_total: bytes(&body["mem_total"]),
            received: bytes(&body["net_rx"]),
            sent: bytes(&body["net_tx"]),
            graphics: list(&body["gpus"]).iter().map(|one| (text(&one["name"]), number(&one["util"]), degrees(&one["temp"]))).collect(),
            volumes: list(&body["volumes"])
                .iter()
                .map(|one| (text(&one["name"]), bytes(&one["free"]), bytes(&one["total"])))
                .filter(|(_, _, total)| *total > 0)
                .collect(),
            cpu_temperature: degrees(&body["cpu_temp"]),
            uptime: bytes(&body["uptime"]),
        };
        let at = body["t"].as_i64().unwrap_or(0) / 1000;
        let traffic = number(&body["net_rx"]) + number(&body["net_tx"]);
        self.live.push_back(Point { at, cpu: now.cpu, memory: number(&body["mem_used"]), traffic });
        while self.live.front().is_some_and(|first| first.at < at - self.range().0) {
            self.live.pop_front();
        }
        self.now = Some(now);
    }

    /// The range in so many slices, oldest first, each what it was on
    /// average. None where it told nothing, as while it was off.
    pub fn slices(&self, count: usize) -> Vec<Option<Point>> {
        let (range, _) = self.range();
        let known = self.past.last().map_or(i64::MIN, |last| last.at);
        let all = || self.past.iter().chain(self.live.iter().filter(move |point| point.at > known));
        let Some(end) = all().next_back().map(|last| last.at) else { return vec![None; count] };
        let mut slices = vec![(0.0, Point { at: 0, cpu: 0.0, memory: 0.0, traffic: 0.0 }); count];
        for point in all() {
            let back = usize::try_from((end - point.at).max(0)).unwrap_or(usize::MAX);
            let back = back.saturating_mul(count) / usize::try_from(range).unwrap_or(1);
            if let Some((points, sum)) = count.checked_sub(back + 1).and_then(|at| slices.get_mut(at)) {
                *points += 1.0;
                sum.at = point.at;
                sum.cpu += point.cpu;
                sum.memory += point.memory;
                sum.traffic += point.traffic;
            }
        }
        let average = |(points, sum): (f64, Point)| {
            let of = |all: f64| all / points;
            (points > 0.0).then(|| Point { at: sum.at, cpu: of(sum.cpu), memory: of(sum.memory), traffic: of(sum.traffic) })
        };
        let mut slices: Vec<_> = slices.into_iter().map(average).collect();
        // It has fewer points than there's room for: what's between two is
        // like the one before, unless it was off.
        let every = self.past.windows(2).map(|two| two[1].at - two[0].at).min().unwrap_or(1).max(1);
        let reach = usize::try_from(every).unwrap_or(1).saturating_mul(count) / usize::try_from(range).unwrap_or(1) + 1;
        let mut last: Option<(usize, Point)> = None;
        for (at, slice) in slices.iter_mut().enumerate() {
            match (&slice, last) {
                (Some(point), _) => last = Some((at, *point)),
                (None, Some((from, point))) if at - from <= reach => *slice = Some(point),
                _ => {}
            }
        }
        slices
    }
}

fn inventory(body: &Value) -> Inventory {
    let computer = [text(&body["maker"]), text(&body["model"])].join(" ").trim().to_owned();
    let cores = match (bytes(&body["cpu"]["cores"]), bytes(&body["cpu"]["threads"])) {
        (0, _) => String::new(),
        (cores, threads) => format!("{cores} cores, {threads} threads"),
    };
    let memory = bytes(&body["memory"]);
    let disk = |disk: &Value| {
        let model = Some(text(&disk["model"])).filter(|model| !model.is_empty()).unwrap_or_else(|| "Disk".into());
        let kind = match disk["kind"].as_str() {
            Some("nvme") => " NVMe",
            Some("ssd") => " SSD",
            Some("hdd") => " hard disk",
            _ => "",
        };
        format!("{model}, {}{kind}", size(bytes(&disk["size"])))
    };
    let facts = [
        ("Computer", vec![computer]),
        ("System", vec![text(&body["os"]), text(&body["arch"])]),
        ("Processor", vec![text(&body["cpu"]["name"]), cores]),
        ("Memory", vec![if memory > 0 { size(memory) } else { String::new() }]),
        ("Graphics", list(&body["graphics"]).iter().map(text).collect()),
        ("Disks", list(&body["disks"]).iter().map(disk).collect()),
        ("Board", vec![text(&body["board"])]),
        ("Firmware", vec![text(&body["firmware"])]),
    ];
    let facts = facts.into_iter().map(|(name, lines)| (name, lines.into_iter().filter(|line| !line.is_empty()).collect::<Vec<_>>()));
    let program = |program: &Value| Program {
        name: text(&program["name"]),
        version: text(&program["version"]),
        about: text(&program["about"]),
        size: program["size"].as_u64(),
    };
    let mut programs: Vec<Program> = list(&body["programs"]).iter().map(program).collect();
    programs.sort_by_cached_key(|program| program.name.to_lowercase());
    Inventory { facts: facts.filter(|(_, lines)| !lines.is_empty()).collect(), programs, more: bytes(&body["more"]) }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub const ALL: &str = "health.numbers,health.history,health.processes,health.hardware,health.programs";

    fn told(op: u8, body: &Value) -> Message {
        Message { op, header: json!({}), data: body.to_string().into_bytes() }
    }

    pub fn example() -> Health {
        let mut health = Health::start(Permissions::read(ALL).unwrap());
        health.hear(&told(op::INFO, &json!({ "os": "Arch Linux", "cpu": { "name": "Ryzen 7", "cores": 8, "threads": 16 } })));
        let times: Vec<i64> = (0..360).map(|at| 10_000 + at * 10).collect();
        let column = |value: f64| vec![value; 360];
        let past = json!({
            "range": "1h", "step": 10, "t": times, "cpu": column(20.0), "mem": column(4e9), "rx": column(1000.0), "tx": column(24.0),
        });
        health.hear(&told(op::HISTORY_DATA, &past));
        let sample = json!({
            "t": 13_600_000, "cpu": 42.4, "mem_used": 8_589_934_592_u64, "mem_total": 17_179_869_184_u64, "net_rx": 2048, "net_tx": 1024,
            "gpus": [{ "name": "Radeon", "util": 7.0, "temp": 51.0 }], "volumes": [{ "name": "/", "free": 107_374_182_400_u64, "total": 536_870_912_000_u64 }],
            "uptime": 93_784, "cpu_temp": 48.5,
        });
        health.hear(&told(op::SAMPLE, &sample));
        let process = |pid: u64, name: &str, cpu: f64, memory: u64| json!({ "pid": pid, "name": name, "user": "kim", "cpu": cpu, "memory": memory });
        let processes = json!({ "processes": [process(7, "idle", 0.1, 9 << 30), process(8, "firefox", 12.5, 1 << 30), process(9, "cc", 30.0, 1 << 20)] });
        health.hear(&told(op::PROCESS_LIST, &processes));
        let inventory = json!({
            "os": "Arch Linux", "maker": "Framework", "model": "Laptop 13", "cpu": { "name": "Ryzen 7", "cores": 8, "threads": 16 }, "memory": 17_179_869_184_u64,
            "disks": [{ "model": "WD", "size": 1_099_511_627_776_u64, "kind": "nvme" }],
            "programs": [{ "name": "zsh", "version": "5.9", "about": "A shell", "size": 7_340_032 }, { "name": "Bash", "version": "5.3", "about": "Another" }],
        });
        health.hear(&told(op::INVENTORY_DATA, &inventory));
        health
    }

    #[test]
    fn it_asks_for_what_it_may_see_and_no_more_often_than_needed() {
        let start = Instant::now();
        let ops = |health: &mut Health, after: u64, every: Option<u64>| -> Vec<u8> {
            health.asks(start + Duration::from_secs(after), every.map(Duration::from_secs)).into_iter().map(|(op, _)| op).collect()
        };
        let mut all = Health::start(Permissions::read(ALL).unwrap());
        assert_eq!(ops(&mut all, 0, Some(5)), [op::SUBSCRIBE, op::HISTORY, op::INVENTORY, op::PROCESSES]);
        assert!(ops(&mut all, 2, Some(5)).is_empty());
        assert_eq!(ops(&mut all, 2, Some(2)), [op::PROCESSES]);
        assert_eq!(ops(&mut all, 60, None), [op::HISTORY]);
        all.stop();
        assert!(ops(&mut all, 600, Some(2)).is_empty());
        let mut some = Health::start(Permissions::read("health.processes").unwrap());
        assert_eq!(ops(&mut some, 0, Some(5)), [op::PROCESSES]);
        let mut numbers = Health::start(Permissions::read("health.numbers").unwrap());
        assert_eq!(numbers.asks(start, Some(Duration::from_secs(5)))[1].1, json!({ "range": "5m" }));
    }

    #[test]
    fn an_hour_in_slices() {
        let health = example();
        let slices = health.slices(60);
        assert!(slices[..59].iter().all(|slice| slice.is_some_and(|point| (point.cpu - 20.0).abs() < 0.01)), "{slices:?}");
        assert!(slices[59].unwrap().cpu > 20.0);
        // With more slices than points, there are no holes between them.
        assert!(health.slices(900).iter().skip(4).all(Option::is_some));
        assert!(Health::default().slices(5).iter().all(Option::is_none));
    }

    #[test]
    fn time_it_was_off_stays_empty() {
        let mut health = Health::start(Permissions::read(ALL).unwrap());
        let times: Vec<i64> = (0..60).chain(300..360).map(|at| at * 10).collect();
        let column = vec![1.0; times.len()];
        health.hear(&told(op::HISTORY_DATA, &json!({ "t": times, "cpu": column, "mem": column, "rx": column, "tx": column })));
        let slices = health.slices(36);
        assert!(slices[1].is_some() && slices[15].is_none() && slices[35].is_some(), "{slices:?}");
    }

    #[test]
    fn nonsense_changes_nothing() {
        let mut health = example();
        for op in 0..=30 {
            health.hear(&Message { op, header: json!(null), data: b"{".to_vec() });
        }
        health.hear(&told(op::SAMPLE, &json!([1])));
        health.hear(&told(op::PROCESS_LIST, &json!({ "processes": [3] })));
        assert!(health.processes.unwrap()[0].name.is_empty());
        let mut health = Health::default();
        health.hear(&Message { op: op::ERROR, header: json!({ "message": "not\x1b[2J allowed" }), data: Vec::new() });
        assert_eq!(health.error.unwrap(), "not [2J allowed");
    }
}
