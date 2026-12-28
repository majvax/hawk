//! Reading the computer's numbers, from /proc and /sys.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde::Serialize;

use super::unix_millis;
use crate::alerts::Reading;

pub const SECTOR: u64 = 512;

#[derive(Debug, Clone, Serialize)]
pub struct Info {
    pub hostname: String,
    pub os: String,
    pub cpu: Cpu,
    pub memory: u64,
    pub gpus: Vec<GpuInfo>,
    pub history_days: u32,
    pub ranges: Vec<&'static str>,
    /// It can be told what's worth an alert (crate::alerts).
    pub alerts: bool,
    /// It can say what's in it (inventory.rs).
    pub inventory: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Cpu {
    pub name: String,
    pub cores: u32,
    pub threads: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct GpuInfo {
    pub name: String,
    pub dedicated: u64,
}

/// One second's numbers, as agent/windows/service/metrics.cpp's Sample.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Sample {
    pub t: i64,
    pub cpu: f64,
    pub cores: Vec<f64>,
    pub mem_total: u64,
    pub mem_used: u64,
    pub commit_used: u64,
    pub commit_limit: u64,
    pub gpus: Vec<Gpu>,
    pub net_rx: f64,
    pub net_tx: f64,
    pub adapters: Vec<Adapter>,
    pub disk_read: f64,
    pub disk_write: f64,
    pub volumes: Vec<Volume>,
    pub uptime: u64,
    pub processes: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu_temp: Option<f64>,
}

impl Sample {
    /// What the alerts look at.
    pub fn reading(&self) -> Reading {
        let percent = |part: u64, all: u64| part as f64 / all as f64 * 100.0;
        let drives = self.volumes.iter().filter(|volume| volume.total > 0);
        let free = drives.map(|volume| (volume.name.clone(), percent(volume.free, volume.total)));
        let temperatures = self.cpu_temp.into_iter().chain(self.gpus.iter().filter_map(|gpu| gpu.temp));
        Reading {
            cpu: self.cpu,
            memory: if self.mem_total > 0 { percent(self.mem_used, self.mem_total) } else { 0.0 },
            disk: free.min_by(|a, b| a.1.total_cmp(&b.1)),
            temperature: temperatures.filter(|celsius| celsius.is_finite()).reduce(f64::max),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Gpu {
    pub name: String,
    pub util: f64,
    pub dedicated_used: u64,
    pub dedicated_total: u64,
    pub shared_used: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temp: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Adapter {
    pub name: String,
    pub rx: f64,
    pub tx: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Volume {
    pub name: String,
    pub label: String,
    pub total: u64,
    pub free: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Process {
    pub pid: u32,
    pub parent: u32,
    pub name: String,
    pub user: String,
    pub cpu: f64,
    pub memory: u64,
    pub private_bytes: u64,
    pub threads: u32,
    pub handles: u32,
    pub session: u32,
    /// Unix milliseconds.
    pub started: i64,
}

fn tenth(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

pub fn text(path: impl AsRef<Path>) -> String {
    fs::read(path).map(|bytes| String::from_utf8_lossy(&bytes).trim_end().to_owned()).unwrap_or_default()
}

pub fn number(path: impl AsRef<Path>) -> Option<u64> {
    text(path).parse().ok()
}

pub fn names(folder: &str) -> Vec<String> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    entries.filter_map(|entry| entry.file_name().into_string().ok()).collect()
}

/// A processor's time so far: busy, and in all.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Load {
    busy: u64,
    all: u64,
}

impl Load {
    fn since(self, before: Self) -> f64 {
        let all = self.all.saturating_sub(before.all);
        if all == 0 {
            return 0.0;
        }
        tenth((self.busy.saturating_sub(before.busy) as f64 * 100.0 / all as f64).min(100.0))
    }
}

/// /proc/stat: all the processors together, then each.
fn loads(stat: &str) -> Vec<Load> {
    let lines = stat.lines().filter(|line| line.starts_with("cpu"));
    lines
        .map(|line| {
            // user nice system idle iowait irq softirq steal; what guests
            // took is in user already.
            let times: Vec<u64> = line.split_whitespace().skip(1).take(8).map(|n| n.parse().unwrap_or(0)).collect();
            let all = times.iter().sum();
            let idle: u64 = times.iter().skip(3).take(2).sum();
            Load { busy: all - idle, all }
        })
        .collect()
}

/// /proc/meminfo, in bytes.
fn memory(meminfo: &str) -> HashMap<&str, u64> {
    let line = |line: &'_ str| -> Option<(usize, u64)> {
        let (name, rest) = line.split_once(':')?;
        let kilobytes: u64 = rest.split_whitespace().next()?.parse().ok()?;
        Some((name.len(), kilobytes * 1024))
    };
    meminfo.lines().filter_map(|text| line(text).map(|(end, bytes)| (&text[..end], bytes))).collect()
}

/// /proc/net/dev: each adapter's bytes received and sent.
fn traffic(dev: &str) -> BTreeMap<String, (u64, u64)> {
    let adapter = |line: &str| {
        let (name, counts) = line.split_once(':')?;
        let counts: Vec<u64> = counts.split_whitespace().map(|n| n.parse().unwrap_or(0)).collect();
        Some((name.trim().to_owned(), (*counts.first()?, *counts.get(8)?)))
    };
    dev.lines().filter_map(adapter).collect()
}

/// /proc/diskstats: what `disks` read and wrote, in bytes.
fn disk_bytes(diskstats: &str, disks: &HashSet<String>) -> (u64, u64) {
    let mut total = (0, 0);
    for line in diskstats.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.get(2).is_some_and(|name| disks.contains(*name)) {
            let sectors = |at: usize| fields.get(at).and_then(|n| n.parse::<u64>().ok()).unwrap_or(0);
            total.0 += sectors(5) * SECTOR;
            total.1 += sectors(9) * SECTOR;
        }
    }
    total
}

/// /proc/self/mounts: where each disk that holds files is mounted, once
/// however many of its folders are mounted elsewhere.
fn mounted(mounts: &str) -> Vec<String> {
    const FILES: [&str; 12] =
        ["ext2", "ext3", "ext4", "xfs", "btrfs", "f2fs", "zfs", "bcachefs", "ntfs3", "fuseblk", "exfat", "vfat"];
    let mut found: Vec<(&str, String)> = Vec::new();
    for line in mounts.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        let &[source, place, kind, ..] = fields.as_slice() else { continue };
        // A ZFS pool's file systems share its space.
        let disk = if kind == "zfs" { source.split('/').next().unwrap_or(source) } else { source };
        if !FILES.contains(&kind) || (kind != "zfs" && !source.starts_with("/dev/")) {
            continue;
        }
        let place = unescape(place);
        // What starts the computer, and nobody fills.
        if ["/boot", "/efi"].iter().any(|start| place == *start || place.starts_with(&format!("{start}/"))) {
            continue;
        }
        match found.iter_mut().find(|(known, _)| *known == disk) {
            Some((_, known)) if place.len() < known.len() => *known = place,
            Some(_) => {}
            None => found.push((disk, place)),
        }
    }
    let mut places: Vec<String> = found.into_iter().map(|(_, place)| place).collect();
    places.sort();
    places
}

/// The kernel writes a space as \040.
fn unescape(place: &str) -> String {
    let mut bytes = Vec::new();
    let mut rest = place.as_bytes();
    while let Some((&first, after)) = rest.split_first() {
        let code = (first == b'\\').then(|| after.get(..3)).flatten();
        let code = code.and_then(|code| std::str::from_utf8(code).ok()).and_then(|code| u8::from_str_radix(code, 8).ok());
        bytes.push(code.unwrap_or(first));
        rest = if code.is_some() { &after[3..] } else { after };
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Its size, and what's left of it for this user, as df counts them.
fn volume(place: String) -> Option<Volume> {
    let stat = rustix::fs::statvfs(place.as_str()).ok()?;
    let free = stat.f_bavail * stat.f_frsize;
    let total = stat.f_blocks.saturating_sub(stat.f_bfree) * stat.f_frsize + free;
    (total > 0).then_some(Volume { name: place, label: String::new(), total, free })
}

/// The processor's name and size, from /proc/cpuinfo.
fn cpu(cpuinfo: &str) -> Cpu {
    let values = |wanted: &'static str| {
        cpuinfo.lines().filter_map(move |line| {
            let (name, value) = line.split_once(':')?;
            (name.trim() == wanted).then(|| value.trim())
        })
    };
    let threads = values("processor").count();
    // A core is known by its processor's number and its own.
    let cores: HashSet<(&str, &str)> = values("physical id").zip(values("core id")).collect();
    let cores = if cores.is_empty() { threads } else { cores.len() };
    Cpu {
        name: values("model name").next().unwrap_or("Processor").split_whitespace().collect::<Vec<_>>().join(" "),
        cores: cores.try_into().unwrap_or(0),
        threads: threads.try_into().unwrap_or(0),
    }
}

fn os_name() -> String {
    let release = text("/etc/os-release");
    let name = release.lines().find_map(|line| line.strip_prefix("PRETTY_NAME="));
    let kernel = rustix::system::uname().release().to_string_lossy().into_owned();
    format!("{} (Linux {kernel})", name.unwrap_or("Linux").trim_matches('"'))
}

fn pci_ids() -> String {
    ["/usr/share/hwdata/pci.ids", "/usr/share/misc/pci.ids"].iter().map(text).find(|ids| !ids.is_empty()).unwrap_or_default()
}

fn card_folders() -> Vec<String> {
    let mut cards = names("/sys/class/drm");
    cards.retain(|name| name.strip_prefix("card").is_some_and(|n| n.bytes().all(|byte| byte.is_ascii_digit())));
    cards.sort();
    cards
}

/// The names of all graphics cards, whether or not they say how busy they are.
pub fn graphics() -> Vec<String> {
    let ids = pci_ids();
    let id = |card: &str, name: &str| {
        let id = text(Path::new("/sys/class/drm").join(card).join("device").join(name));
        id.strip_prefix("0x").map(str::to_owned)
    };
    let name = |card: &String| pci_name(&ids, &id(card, "vendor")?, &id(card, "device")?);
    card_folders().iter().filter_map(name).collect()
}

/// A graphics card that says how busy it is, which amdgpu's do.
struct Card {
    name: String,
    device: PathBuf,
    temperature: Option<PathBuf>,
}

fn cards() -> Vec<Card> {
    let ids = pci_ids();
    let card = |name: String| {
        let device = Path::new("/sys/class/drm").join(name).join("device");
        number(device.join("gpu_busy_percent"))?;
        let id = |file| text(device.join(file)).trim_start_matches("0x").to_owned();
        let name = pci_name(&ids, &id("vendor"), &id("device"));
        let sensor = fs::read_dir(device.join("hwmon")).ok().and_then(|mut found| found.next()?.ok());
        let temperature = sensor.map(|sensor| sensor.path().join("temp1_input"));
        Some(Card { name: name.unwrap_or_else(|| "Graphics".to_owned()), device, temperature })
    };
    card_folders().into_iter().filter_map(card).collect()
}

/// What the list of PCI devices calls one: vendors start a line, and their
/// devices are a tab in.
fn pci_name(ids: &str, vendor: &str, device: &str) -> Option<String> {
    let mut lines = ids.lines().skip_while(|line| !line.starts_with(vendor) || vendor.is_empty()).skip(1);
    let found = lines.by_ref().take_while(|line| line.starts_with('\t') || line.starts_with('#'));
    let mut names = found.filter_map(|line| line.strip_prefix('\t')?.strip_prefix(device));
    let name = names.next()?.trim();
    // "Navi 23 [Radeon RX 6600]": what's in the brackets is on the box.
    Some(name.split_once('[').map_or(name, |(_, rest)| rest.trim_end_matches(']')).to_owned())
}

/// The processor's own sensor: the whole package's where there is one.
fn cpu_sensor() -> Option<PathBuf> {
    let sensors: Vec<PathBuf> =
        names("/sys/class/hwmon").into_iter().map(|name| Path::new("/sys/class/hwmon").join(name)).collect();
    ["coretemp", "k10temp", "zenpower", "cpu_thermal"].iter().find_map(|wanted| {
        let sensor = sensors.iter().find(|sensor| text(sensor.join("name")) == *wanted)?;
        let labelled = (1..=8).find(|n| {
            let label = text(sensor.join(format!("temp{n}_label")));
            label.starts_with("Package") || label == "Tdie" || label == "Tctl"
        });
        Some(sensor.join(format!("temp{}_input", labelled.unwrap_or(1))))
    })
}

fn degrees(path: &Path) -> Option<f64> {
    let found = number(path)? as f64 / 1000.0;
    (found > 0.0 && found < 150.0).then(|| tenth(found))
}

struct Before {
    at: Instant,
    loads: Vec<Load>,
    traffic: BTreeMap<String, (u64, u64)>,
    disk: (u64, u64),
}

pub struct Reader {
    cards: Vec<Card>,
    cpu_sensor: Option<PathBuf>,
    before: Before,
    /// Each process's processor time as last listed, and when.
    listed: (Instant, HashMap<(u32, u64), u64>),
    volumes: Vec<Volume>,
    /// How many more samples `volumes` is good for.
    volumes_for: u32,
}

impl Reader {
    pub fn new() -> Self {
        let before = Self::counters();
        Self {
            cards: cards(),
            cpu_sensor: cpu_sensor(),
            before,
            listed: (Instant::now(), HashMap::new()),
            volumes: Vec::new(),
            volumes_for: 0,
        }
    }

    pub fn info(&self, history_days: u32, ranges: Vec<&'static str>) -> Info {
        let gpu = |card: &Card| GpuInfo {
            name: card.name.clone(),
            dedicated: number(card.device.join("mem_info_vram_total")).unwrap_or(0),
        };
        Info {
            hostname: rustix::system::uname().nodename().to_string_lossy().into_owned(),
            os: os_name(),
            cpu: cpu(&text("/proc/cpuinfo")),
            memory: memory(&text("/proc/meminfo")).get("MemTotal").copied().unwrap_or(0),
            gpus: self.cards.iter().map(gpu).collect(),
            history_days,
            ranges,
            alerts: true,
            inventory: true,
        }
    }

    fn counters() -> Before {
        // Real disks and network cards have a device; what's built on them
        // (partitions, encryption, bridges, containers' ends) would count
        // the same bytes again.
        let real = |class: &str| -> HashSet<String> {
            let exists = |name: &String| Path::new(class).join(name).join("device").exists();
            names(class).into_iter().filter(exists).collect()
        };
        let mut traffic = traffic(&text("/proc/net/dev"));
        let adapters = real("/sys/class/net");
        // A container or a virtual machine may have none of its own.
        traffic.retain(|name, _| if adapters.is_empty() { name != "lo" } else { adapters.contains(name) });
        Before {
            at: Instant::now(),
            loads: loads(&text("/proc/stat")),
            traffic,
            disk: disk_bytes(&text("/proc/diskstats"), &real("/sys/block")),
        }
    }

    pub fn sample(&mut self) -> Sample {
        let now = Self::counters();
        let seconds = now.at.duration_since(self.before.at).as_secs_f64().max(0.001);
        let rate = |now: u64, before: u64| (now.saturating_sub(before) as f64 / seconds).round();
        let before = std::mem::replace(&mut self.before, now);
        let now = &self.before;

        let load = |(at, load): (usize, &Load)| load.since(before.loads.get(at).copied().unwrap_or(*load));
        let mut cores: Vec<f64> = now.loads.iter().enumerate().map(load).collect();
        let cpu = if cores.is_empty() { 0.0 } else { cores.remove(0) };
        let adapter = |(name, (rx, tx)): (&String, &(u64, u64))| {
            let (rx_before, tx_before) = before.traffic.get(name).copied().unwrap_or((*rx, *tx));
            Adapter { name: name.clone(), rx: rate(*rx, rx_before), tx: rate(*tx, tx_before) }
        };
        let adapters: Vec<Adapter> = now.traffic.iter().map(adapter).collect();
        let meminfo = text("/proc/meminfo");
        let meminfo = memory(&meminfo);
        let bytes = |name| meminfo.get(name).copied().unwrap_or(0);
        let gpu = |card: &Card| Gpu {
            name: card.name.clone(),
            util: number(card.device.join("gpu_busy_percent")).unwrap_or(0) as f64,
            dedicated_used: number(card.device.join("mem_info_vram_used")).unwrap_or(0),
            dedicated_total: number(card.device.join("mem_info_vram_total")).unwrap_or(0),
            shared_used: number(card.device.join("mem_info_gtt_used")).unwrap_or(0),
            temp: card.temperature.as_deref().and_then(degrees),
        };
        // They fill slowly, and asking can wake a sleeping disk.
        if self.volumes_for == 0 {
            self.volumes = mounted(&text("/proc/self/mounts")).into_iter().filter_map(volume).collect();
            self.volumes_for = 30;
        }
        self.volumes_for -= 1;

        Sample {
            t: unix_millis(),
            cpu,
            cores,
            mem_total: bytes("MemTotal"),
            mem_used: bytes("MemTotal").saturating_sub(bytes("MemAvailable")),
            commit_used: bytes("Committed_AS"),
            commit_limit: bytes("MemTotal") + bytes("SwapTotal"),
            gpus: self.cards.iter().map(gpu).collect(),
            net_rx: adapters.iter().map(|adapter| adapter.rx).sum(),
            net_tx: adapters.iter().map(|adapter| adapter.tx).sum(),
            adapters,
            disk_read: rate(now.disk.0, before.disk.0),
            disk_write: rate(now.disk.1, before.disk.1),
            volumes: self.volumes.clone(),
            uptime: text("/proc/uptime").split('.').next().and_then(|n| n.parse().ok()).unwrap_or(0),
            processes: pids().len().try_into().unwrap_or(u32::MAX),
            cpu_temp: self.cpu_sensor.as_deref().and_then(degrees),
        }
    }

    /// What's running, but for the kernel's own threads. A process's load
    /// is since the last time this was asked.
    pub fn processes(&mut self) -> Vec<Process> {
        let users = users(&text("/etc/passwd"));
        let threads = std::thread::available_parallelism().map_or(1, usize::from);
        let page = rustix::param::page_size() as u64;
        let now = Instant::now();
        let ticks = now.duration_since(self.listed.0).as_secs_f64()
            * rustix::param::clock_ticks_per_second() as f64
            * threads as f64;
        let mut times = HashMap::new();
        let mut rows = Vec::new();
        for pid in pids() {
            let folder = PathBuf::from(format!("/proc/{pid}"));
            let Some(stat) = Stat::parse(&text(folder.join("stat"))) else { continue };
            if pid == 2 || stat.parent == 2 {
                continue;
            }
            times.insert((pid, stat.started), stat.time);
            let cpu = match self.listed.1.get(&(pid, stat.started)) {
                Some(before) if ticks > 0.0 => tenth(stat.time.saturating_sub(*before) as f64 * 100.0 / ticks),
                _ => 0.0,
            };
            let pages: Vec<u64> =
                text(folder.join("statm")).split_whitespace().map(|n| n.parse().unwrap_or(0)).collect();
            let (resident, shared) = (pages.get(1).copied().unwrap_or(0), pages.get(2).copied().unwrap_or(0));
            let uid = text(folder.join("status"))
                .lines()
                .find_map(|line| line.strip_prefix("Uid:")?.split_whitespace().next().map(str::to_owned))
                .unwrap_or_default();
            rows.push(Process {
                pid,
                parent: stat.parent,
                name: full_name(&stat.name, &fs::read(folder.join("cmdline")).unwrap_or_default()),
                user: users.get(&uid).cloned().unwrap_or(uid),
                cpu,
                memory: resident * page,
                private_bytes: resident.saturating_sub(shared) * page,
                threads: stat.threads,
                handles: 0,
                session: stat.session,
                started: started(stat.started),
            });
        }
        self.listed = (now, times);
        rows
    }
}

fn pids() -> Vec<u32> {
    names("/proc").iter().filter_map(|name| name.parse().ok()).collect()
}

/// By number, as /proc has them.
fn users(passwd: &str) -> HashMap<String, String> {
    let user = |line: &str| {
        let mut fields = line.split(':');
        let name = fields.next()?;
        Some((fields.nth(1)?.to_owned(), name.to_owned()))
    };
    passwd.lines().filter_map(user).collect()
}

/// Ticks since the computer started, as unix milliseconds.
fn started(ticks: u64) -> i64 {
    let stat = text("/proc/stat");
    let boot: u64 = stat.lines().find_map(|line| line.strip_prefix("btime ")?.parse().ok()).unwrap_or(0);
    i64::try_from(boot * 1000 + ticks * 1000 / rustix::param::clock_ticks_per_second()).unwrap_or(0)
}

/// When a process started, as the list says it; None if it's gone.
pub fn started_at(pid: u32) -> Option<(String, i64)> {
    let stat = Stat::parse(&text(format!("/proc/{pid}/stat")))?;
    let name = full_name(&stat.name, &fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default());
    Some((name, started(stat.started)))
}

/// Who may send it a signal: whoever started it, and whoever it can become.
pub fn signalled_by(pid: u32) -> Vec<u32> {
    let status = text(format!("/proc/{pid}/status"));
    let uids = status.lines().find_map(|line| line.strip_prefix("Uid:")).unwrap_or_default();
    let uids: Vec<u32> = uids.split_whitespace().filter_map(|uid| uid.parse().ok()).collect();
    // Real, effective, saved, and for files.
    if let [real, _, saved, _] = uids[..] { vec![real, saved] } else { Vec::new() }
}

pub fn is_this_program(pid: u32) -> bool {
    let file = |of: &str| fs::metadata(format!("/proc/{of}/exe")).ok().map(|file| (file.dev(), file.ino()));
    file("self").is_some_and(|this| file(&pid.to_string()) == Some(this))
}

/// /proc/N/stat, as far as it's needed.
#[derive(Debug, PartialEq, Eq)]
struct Stat {
    name: String,
    parent: u32,
    session: u32,
    /// Ticks on a processor so far.
    time: u64,
    threads: u32,
    /// Ticks after the computer.
    started: u64,
}

impl Stat {
    fn parse(stat: &str) -> Option<Self> {
        // The name is in brackets, and may have brackets and spaces itself.
        let (before, after) = stat.rsplit_once(')')?;
        let (_, name) = before.split_once('(')?;
        let fields: Vec<&str> = after.split_whitespace().collect();
        let field = |at: usize| fields.get(at - 3).and_then(|n| n.parse::<u64>().ok());
        Some(Self {
            name: name.to_owned(),
            parent: field(4)?.try_into().ok()?,
            session: field(6)?.try_into().unwrap_or(0),
            time: field(14)? + field(15)?,
            threads: field(20)?.try_into().ok()?,
            started: field(22)?,
        })
    }
}

/// The kernel keeps 15 letters of a name; the command it was started with
/// may have the rest.
fn full_name(name: &str, cmdline: &[u8]) -> String {
    let command = cmdline.split(|byte| *byte == 0).next().unwrap_or_default();
    let command = String::from_utf8_lossy(command);
    match command.rsplit('/').next() {
        Some(long) if name.len() >= 15 && long.starts_with(name) => long.to_owned(),
        _ => name.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_processor_is_busy_when_it_is_not_idle_or_waiting() {
        let before = loads("cpu  10 0 10 60 20 0 0 0 0 0\ncpu0 10 0 10 60 20 0 0 0 0 0\nintr 5\n");
        let after = loads("cpu  30 0 20 100 30 0 0 0 99 0\ncpu0 10 0 10 60 20 0 0 0 0 0\n");
        assert_eq!(before.len(), 2);
        assert_eq!(after[0].since(before[0]), 37.5);
        assert_eq!(after[1].since(before[1]), 0.0, "no time went by");
        // Waiting is known to go backwards.
        assert_eq!(before[0].since(after[0]), 0.0);
    }

    #[test]
    fn memory_and_traffic_are_in_bytes() {
        assert_eq!(memory("MemTotal:       16 kB\nHugePages_Total:   3\n")["MemTotal"], 16 * 1024);
        let dev = "Inter-| Receive\n face |bytes packets\n  eth0: 100 1 0 0 0 0 0 0 200 2 0 0 0 0 0 0\nwlan0:7 1 0 0 0 0 0 0 8 0\n";
        assert_eq!(traffic(dev), BTreeMap::from([("eth0".into(), (100, 200)), ("wlan0".into(), (7, 8))]));
        let disks = "259 0 nvme0n1 9 0 10 1 9 0 20 1\n259 1 nvme0n1p1 9 0 10 1 9 0 20 1\n";
        assert_eq!(disk_bytes(disks, &HashSet::from(["nvme0n1".to_owned()])), (5120, 10240));
    }

    #[test]
    fn each_disk_is_listed_once_and_only_disks() {
        let mounts = "proc /proc proc rw 0 0\n\
                      /dev/mapper/root /home btrfs rw 0 0\n\
                      /dev/mapper/root / btrfs rw 0 0\n\
                      /dev/nvme0n1p1 /boot/efi vfat rw 0 0\n\
                      /dev/loop3 /snap/core/1 squashfs ro 0 0\n\
                      server:/share /mnt/share nfs4 rw 0 0\n\
                      tank/media /tank/media zfs rw 0 0\n\
                      tank /tank zfs rw 0 0\n\
                      /dev/sdb1 /run/media/me/My\\040Disk ext4 rw 0 0\n";
        assert_eq!(mounted(mounts), ["/", "/run/media/me/My Disk", "/tank"]);
    }

    #[test]
    fn a_processor_has_a_name_and_its_cores_are_counted_once() {
        let thread = |n, core| format!("processor\t: {n}\nmodel name\t: Fast   CPU @ 3 GHz\nphysical id\t: 0\ncore id\t: {core}\n\n");
        let found = cpu(&[thread(0, 0), thread(1, 0), thread(2, 1), thread(3, 1)].concat());
        assert_eq!(found, Cpu { name: "Fast CPU @ 3 GHz".into(), cores: 2, threads: 4 });
        assert_eq!(cpu("processor : 0\nprocessor : 1\n").cores, 2, "ARM says nothing of cores");
    }

    #[test]
    fn a_process_may_be_called_anything() {
        let stat = "42 (a) b (c) S 7 42 40 0 -1 4194304 1 0 0 0 11 22 0 0 20 0 3 0 5555 1 2";
        let wanted = Stat { name: "a) b (c".into(), parent: 7, session: 40, time: 33, threads: 3, started: 5555 };
        assert_eq!(Stat::parse(stat), Some(wanted));
        assert_eq!(full_name("a-very-long-nam", b"/usr/bin/a-very-long-name\0--flag\0"), "a-very-long-name");
        assert_eq!(full_name("short", b"/opt/other\0"), "short");
    }

    #[test]
    fn a_card_is_called_what_its_box_says() {
        let ids = "1001  Someone\n\t73ff  Wrong one\n1002  AMD\n\t73ef  Navi 23 [Radeon RX 6650 XT]\n\t73ff  Navi 23 [Radeon RX 6600]\n\t\t1002 0001  A board\n8086  Intel\n\t73fe  Not AMD\n";
        assert_eq!(pci_name(ids, "1002", "73ff").as_deref(), Some("Radeon RX 6600"));
        assert_eq!(pci_name(ids, "1002", "73fe"), None);
    }

    #[test]
    fn this_computer_can_be_read() {
        let mut reader = Reader::new();
        let info = reader.info(7, vec!["5m"]);
        assert!(info.memory > 0 && info.cpu.threads > 0, "{info:?}");
        std::thread::sleep(std::time::Duration::from_millis(60));
        let sample = reader.sample();
        assert!(sample.mem_used > 0 && sample.mem_used < sample.mem_total, "{sample:?}");
        assert!((0.0..=100.0).contains(&sample.cpu) && !sample.cores.is_empty());
        let me = std::process::id();
        let mine = reader.processes().into_iter().find(|process| process.pid == me).expect("this test runs");
        assert!(mine.memory > 0 && mine.threads > 0);
        assert_eq!(started_at(me), Some((mine.name, mine.started)));
    }
}
