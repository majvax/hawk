//! What this computer is made of and what's installed on it, read when a
//! viewer asks. agent/windows/service/inventory.cpp does the same on Windows.

use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

use serde::Serialize;

use super::read::{self, Cpu, Info, names, number, text};
use super::unix_millis;

/// What fits in one message, with room to spare (MAX_SEALED_METRICS_LEN in
/// relay/src/protocol.rs).
const MOST_BYTES: usize = 480 * 1024;
const LONGEST: usize = 100;

#[derive(Debug, Default, Serialize)]
pub struct Inventory {
    pub t: i64,
    pub hostname: String,
    pub os: String,
    pub arch: &'static str,
    /// Who made it, and what they call it.
    pub maker: String,
    pub model: String,
    pub board: String,
    pub firmware: String,
    pub cpu: Cpu,
    pub memory: u64,
    pub graphics: Vec<String>,
    pub disks: Vec<Disk>,
    pub programs: Vec<Program>,
    /// How many more there are, that didn't fit.
    pub more: usize,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Disk {
    pub model: String,
    pub size: u64,
    /// `nvme`, `ssd` or `hdd`.
    pub kind: &'static str,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct Program {
    pub name: String,
    pub version: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub about: String,
    /// What installed it: `pacman`, `apt`, `rpm` or `flatpak`.
    pub from: &'static str,
    /// Bytes on disk.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// Unix seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub installed: Option<i64>,
    /// Nobody asked for it: another one needs it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub needed: bool,
}

/// Short enough, on one line.
fn short(text: &str) -> String {
    text.trim().chars().filter(|char| !char.is_control()).take(LONGEST).collect()
}

/// What a maker didn't fill in says so in many ways.
fn dmi(name: &str) -> String {
    let value = short(&text(Path::new("/sys/class/dmi/id").join(name)));
    let nothing = ["to be filled", "default string", "system manufacturer", "system product name", "not applicable", "o.e.m."];
    let lower = value.to_lowercase();
    if nothing.iter().any(|filler| lower.starts_with(filler)) { String::new() } else { value }
}

fn joined(parts: &[String]) -> String {
    parts.iter().filter(|part| !part.is_empty()).cloned().collect::<Vec<_>>().join(" ")
}

fn programs() -> Vec<Program> {
    let mut programs = pacman(Path::new("/var/lib/pacman/local"));
    let states = text("/var/lib/apt/extended_states");
    programs.extend(dpkg(&text("/var/lib/dpkg/status"), &apt_needed(&states)));
    let rpm = "%{NAME}\t%{VERSION}-%{RELEASE}\t%{INSTALLTIME}\t%{SIZE}\t%{SUMMARY}\n";
    programs.extend(rpms(&said_by("rpm", &["-qa", "--qf", rpm])));
    programs.extend(flatpaks(&said_by("flatpak", &["list", "--app", "--columns=name,version,description"])));
    programs.sort_by_cached_key(|program| program.name.to_lowercase());
    programs
}

/// What it's made of, what's installed on it, or both; the rest is empty.
pub fn read(info: &Info, hardware: bool, software: bool) -> Inventory {
    let programs = if software { programs() } else { Vec::new() };
    if !hardware {
        return Inventory { t: unix_millis(), arch: std::env::consts::ARCH, programs, ..Inventory::default() }.fitting();
    }
    let inventory = Inventory {
        t: unix_millis(),
        hostname: info.hostname.clone(),
        os: info.os.clone(),
        arch: std::env::consts::ARCH,
        maker: dmi("sys_vendor"),
        model: joined(&[dmi("product_name"), dmi("product_version")]),
        board: joined(&[dmi("board_vendor"), dmi("board_name")]),
        firmware: joined(&[dmi("bios_vendor"), dmi("bios_version"), dmi("bios_date")]),
        cpu: info.cpu.clone(),
        memory: info.memory,
        graphics: read::graphics(),
        disks: disks(Path::new("/sys/block")),
        programs,
        more: 0,
    };
    inventory.fitting()
}

impl Inventory {
    fn fitting(mut self) -> Self {
        self.fit(MOST_BYTES);
        self
    }

    /// Leaves out what matters least until it's small enough: first what the
    /// needed ones are about, then those themselves, then the last by name.
    fn fit(&mut self, most: usize) {
        let size = |inventory: &Self| serde_json::to_vec(inventory).map_or(0, |json| json.len());
        if size(self) <= most {
            return;
        }
        self.programs.iter_mut().filter(|program| program.needed).for_each(|program| program.about.clear());
        if size(self) <= most {
            return;
        }
        let all = self.programs.len();
        self.programs.retain(|program| !program.needed);
        while size(self) > most && !self.programs.is_empty() {
            self.programs.truncate(self.programs.len() * 9 / 10);
        }
        self.more = all - self.programs.len();
    }
}

/// Empty if there's no such program here.
fn said_by(program: &str, arguments: &[&str]) -> String {
    let output = Command::new(program).args(arguments).stdin(Stdio::null()).stderr(Stdio::null()).output();
    output.map(|output| String::from_utf8_lossy(&output.stdout).into_owned()).unwrap_or_default()
}

fn disks(folder: &Path) -> Vec<Disk> {
    let mut all = names(&folder.to_string_lossy());
    all.sort();
    let disk = |name: &String| {
        let disk = folder.join(name);
        // Those made of others, or of memory, have no device of their own.
        if !disk.join("device").exists() || name.starts_with("sr") || number(disk.join("removable")) == Some(1) {
            return None;
        }
        let size = number(disk.join("size")).filter(|sectors| *sectors > 0)? * read::SECTOR;
        let kind = match number(disk.join("queue/rotational")) {
            _ if name.starts_with("nvme") => "nvme",
            Some(1) => "hdd",
            _ => "ssd",
        };
        Some(Disk { model: short(&text(disk.join("device/model"))), size, kind })
    };
    all.iter().filter_map(disk).collect()
}

fn pacman(folder: &Path) -> Vec<Program> {
    let packages = fs::read_dir(folder).into_iter().flatten().flatten();
    packages.filter_map(|package| pacman_one(&text(package.path().join("desc")))).collect()
}

fn pacman_one(desc: &str) -> Option<Program> {
    let mut program = Program { from: "pacman", ..Program::default() };
    for block in desc.split("\n\n") {
        let Some((field, value)) = block.trim().split_once('\n') else { continue };
        match field {
            "%NAME%" => program.name = short(value),
            "%VERSION%" => program.version = short(value),
            "%DESC%" => program.about = short(value),
            "%SIZE%" => program.size = value.parse().ok(),
            "%INSTALLDATE%" => program.installed = value.parse().ok(),
            "%REASON%" => program.needed = value == "1",
            _ => {}
        }
    }
    (!program.name.is_empty()).then_some(program)
}

/// A field of one of Debian's lists.
fn field<'a>(block: &'a str, name: &str) -> Option<&'a str> {
    block.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix(": "))
}

fn apt_needed(states: &str) -> HashSet<&str> {
    let automatic = states.split("\n\n").filter(|block| field(block, "Auto-Installed") == Some("1"));
    automatic.filter_map(|block| field(block, "Package")).collect()
}

fn dpkg(status: &str, needed: &HashSet<&str>) -> Vec<Program> {
    let program = |block: &str| {
        // One that was removed can still have its settings here.
        if !field(block, "Status")?.ends_with(" installed") {
            return None;
        }
        let name = field(block, "Package")?;
        Some(Program {
            name: short(name),
            version: short(field(block, "Version").unwrap_or_default()),
            about: short(field(block, "Description").unwrap_or_default()),
            from: "apt",
            size: field(block, "Installed-Size").and_then(|size| size.parse::<u64>().ok()).map(|size| size * 1024),
            installed: None,
            needed: needed.contains(name),
        })
    };
    status.split("\n\n").filter_map(program).collect()
}

fn rpms(lines: &str) -> Vec<Program> {
    let program = |line: &str| {
        let mut parts = line.splitn(5, '\t');
        let mut next = || parts.next();
        Some(Program {
            name: short(next()?),
            version: short(next()?),
            from: "rpm",
            installed: next()?.parse().ok(),
            size: next()?.parse().ok(),
            about: short(next()?),
            needed: false,
        })
    };
    lines.lines().filter_map(program).collect()
}

fn flatpaks(lines: &str) -> Vec<Program> {
    let program = |line: &str| {
        let mut parts = line.splitn(3, '\t');
        let name = short(parts.next()?);
        let (version, about) = (short(parts.next().unwrap_or_default()), short(parts.next().unwrap_or_default()));
        (!name.is_empty()).then(|| Program { name, version, about, from: "flatpak", ..Program::default() })
    };
    lines.lines().filter_map(program).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::tests::Scratch;

    #[test]
    fn each_kind_of_list_is_read() {
        let desc = "%NAME%\nbash\n\n%VERSION%\n5.3.20-1\n\n%DESC%\nThe GNU Bourne Again shell\n\n%INSTALLDATE%\n1792835205\n\n%SIZE%\n10055840\n\n%REASON%\n1\n\n%DEPENDS%\nreadline\nglibc\n";
        let bash = pacman_one(desc).unwrap();
        assert_eq!((bash.name.as_str(), bash.version.as_str(), bash.needed), ("bash", "5.3.20-1", true));
        assert_eq!((bash.size, bash.installed), (Some(10_055_840), Some(1_792_835_205)));
        assert_eq!(pacman_one(""), None);

        let status = "Package: curl\nStatus: install ok installed\nInstalled-Size: 500\nVersion: 8.5.0-2\nDescription: command line tool\n for transferring data\n\nPackage: gone\nStatus: deinstall ok config-files\nVersion: 1\n\nPackage: libc6\nStatus: install ok installed\nVersion: 2.39\n";
        let needed = "Package: libc6\nArchitecture: amd64\nAuto-Installed: 1\n\nPackage: curl\nAuto-Installed: 0\n";
        let found = dpkg(status, &apt_needed(needed));
        assert_eq!(found.iter().map(|one| (one.name.as_str(), one.needed)).collect::<Vec<_>>(), [("curl", false), ("libc6", true)]);
        assert_eq!((found[0].size, found[0].about.as_str()), (Some(512_000), "command line tool"));

        let rpm = rpms("bash\t5.2-1\t1700000000\t8000\tThe shell\nbroken\n");
        assert_eq!((rpm.len(), rpm[0].installed), (1, Some(1_700_000_000)));
        let flatpak = flatpaks("Firefox\t133.0\tBrowse the web\nNoVersion\t\t\n\n");
        assert_eq!((flatpak.len(), flatpak[0].version.as_str(), flatpak[1].version.as_str()), (2, "133.0", ""));
    }

    #[test]
    fn only_real_disks_count() {
        let scratch = Scratch::new("inventory");
        let make = |name: &str, size: &str, rotational: &str, model: Option<&str>| {
            let disk = scratch.0.join(name);
            fs::create_dir_all(disk.join("queue")).unwrap();
            fs::write(disk.join("size"), size).unwrap();
            fs::write(disk.join("queue/rotational"), rotational).unwrap();
            if let Some(model) = model {
                fs::create_dir_all(disk.join("device")).unwrap();
                fs::write(disk.join("device/model"), model).unwrap();
            }
        };
        make("nvme0n1", "2000", "0", Some("Fast One  \n"));
        make("sda", "4000", "1", Some("Big One"));
        make("sdb", "0", "0", Some("Empty reader"));
        make("zram0", "800", "0", None);
        let found = disks(&scratch.0);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0], Disk { model: "Fast One".into(), size: 2000 * 512, kind: "nvme" });
        assert_eq!(found[1].kind, "hdd");
    }

    #[test]
    fn a_long_list_is_made_to_fit() {
        let program = |number: usize| Program {
            name: format!("program {number:04}"),
            about: "x".repeat(LONGEST),
            needed: number.is_multiple_of(2),
            ..Program::default()
        };
        let mut inventory = read(&read::Reader::new().info(7, Vec::new()), true, false);
        assert!(inventory.memory > 0 && inventory.programs.is_empty());
        (inventory.programs, inventory.more) = ((0..1000).map(program).collect(), 0);
        let whole = serde_json::to_vec(&inventory).unwrap().len();
        inventory.fit(whole);
        assert!(inventory.programs.iter().all(|program| !program.about.is_empty()));
        inventory.fit(whole * 3 / 4);
        assert_eq!((inventory.programs.len(), inventory.more), (1000, 0));
        assert!(inventory.programs.iter().all(|program| program.about.is_empty() == program.needed));
        inventory.fit(whole / 4);
        assert!(inventory.programs.len() < 500 && inventory.programs.iter().all(|program| !program.needed));
        assert_eq!(inventory.programs.len() + inventory.more, 1000);
        assert!(serde_json::to_vec(&inventory).unwrap().len() <= whole / 4);
    }
}
