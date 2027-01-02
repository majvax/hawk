//! The agent on Linux: `hawk-agent` in /usr/local/bin, as a systemd service, with
//! this program beside it, which it asks for newer versions.
//!
//! What the agent needs to run is its own to know, so it's the one that puts
//! itself in place (`hawk-agent install`, `hawk-agent place`): a new version its own way, and
//! the one before it again, if the new one doesn't come up. What's here is the
//! release, checked, and whether it works.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File, TryLockError};
use std::io::ErrorKind;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::agent_config;
use crate::agent_status::{ServiceStatus, describe};
use crate::relay::is_root;
use crate::release::{Overrides, Release, Source, Staging};
use crate::report::Report;

const SERVICE: &str = "hawk-agent";
const FOLDER: &str = "/usr/local/bin";
const PROGRAM: &str = "/usr/local/bin/hawk-agent";
/// The version before, until the new one works.
const BEFORE: &str = "/usr/local/bin/hawk-agent.old";
const SETUP: &str = "/usr/local/bin/hawk-setup";
const CONFIG: &str = "/etc/hawk-agent/config.toml";
const STATUS: &str = "/var/lib/hawk-agent/status.json";
const LOCK: &str = "/run/hawk-agent-setup.lock";
/// How long a new version has to start and say what it is, and then to go on.
const TO_START: Duration = Duration::from_secs(90);
const TO_LAST: Duration = Duration::from_secs(5);

/// Whether this can be done at all, before anything is fetched.
fn ready() -> Result<(), String> {
    if !is_root() {
        return Err("run hawk-setup as root (sudo)".into());
    }
    if !Path::new("/run/systemd/system").is_dir() {
        return Err("this computer isn't run by systemd, so hawk-setup can't make the agent a service. Without one, see \
                    hawk-agent enroll --help"
            .into());
    }
    Ok(())
}

/// One at a time: the agent's own update and one by hand would get in each
/// other's way. It's let go however this ends.
fn lock() -> Result<File, String> {
    // Nobody else may even read it: whoever can open it can hold it.
    let file = fs::OpenOptions::new().create(true).write(true).truncate(false).mode(0o600).open(LOCK);
    let file = file.map_err(|error| format!("{LOCK}: {error}"))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err("hawk-setup is already installing or updating the agent".into()),
        Err(TryLockError::Error(error)) => Err(format!("{LOCK}: {error}")),
    }
}

/// Where releases come from, as the agent's config has it. It decides what runs as
/// root, so it's refused when somebody else can write it.
fn source(overrides: &Overrides) -> Result<Source, String> {
    let failed = |why: String| format!("{CONFIG}: {why}");
    let text = match fs::metadata(CONFIG) {
        Err(error) if error.kind() == ErrorKind::NotFound => String::new(),
        Err(error) => return Err(failed(error.to_string())),
        Ok(about) if about.uid() != 0 || about.mode() & 0o022 != 0 => {
            return Err(failed("someone other than root can write to it".into()));
        }
        Ok(_) => fs::read_to_string(CONFIG).map_err(|error| failed(error.to_string()))?,
    };
    agent_config::update_settings(&agent_config::parse(&text)?).source(overrides)
}

/// The programs of a release, checked and known to run here.
struct Staged {
    version: String,
    agent: PathBuf,
    setup: PathBuf,
    _folder: Staging,
}

/// Where only root can write, and where what's there may run.
fn staging() -> Result<Staging, String> {
    fs::create_dir_all(FOLDER).map_err(|error| format!("{FOLDER}: {error}"))?;
    Staging::under(Path::new(FOLDER))
}

fn stage(release: &Release, report: &Report) -> Result<Staged, String> {
    let (folder, version) = (staging()?, release.manifest.version.clone());
    let fetch = |part: &str| {
        let program = release.fetch(&hawk_update::artifact_name(part), &folder.0, report)?;
        runs(&program, &format!("hawk-{part} {version}"))?;
        Ok::<_, String>(program)
    };
    Ok(Staged { agent: fetch("agent")?, setup: fetch("setup")?, version, _folder: folder })
}

/// Loose programs, unchecked: development builds only.
fn stage_unsigned(from: &Path, report: &Report) -> Result<Staged, String> {
    report.warn(format!("Installing an unsigned agent from {} (development build)", from.display()));
    let folder = staging()?;
    let this = std::env::current_exe().map_err(|error| error.to_string())?;
    let copy = |from: &Path, name: &str| {
        let to = folder.0.join(name);
        fs::copy(from, &to).map(|_| to).map_err(|error| format!("{}: {error}", from.display()))
    };
    let (agent, setup) = (copy(&from.join("hawk-agent"), "hawk-agent")?, copy(&this, "hawk-setup")?);
    Ok(Staged { version: env!("CARGO_PKG_VERSION").to_owned(), agent, setup, _folder: folder })
}

/// Makes it a program, and sees whether it's the one it should be.
fn runs(program: &Path, is: &str) -> Result<(), String> {
    fs::set_permissions(program, fs::Permissions::from_mode(0o755)).map_err(|error| error.to_string())?;
    let said = says(program).map_err(|why| format!("{is} doesn't run on this computer: {why}"))?;
    if said == is { Ok(()) } else { Err(format!("the release has \"{said}\" where {is} should be")) }
}

fn says(program: &Path) -> Result<String, String> {
    let done = Command::new(program).arg("--version").stdin(Stdio::null()).output().map_err(|error| error.to_string())?;
    if done.status.success() {
        return Ok(String::from_utf8_lossy(&done.stdout).trim().to_owned());
    }
    Err(String::from_utf8_lossy(&done.stderr).trim().to_owned())
}

/// Has an agent do something, and passes on what it prints.
fn have(agent: &Path, arguments: &[impl AsRef<OsStr>], report: &Report) -> Result<(), String> {
    let done = Command::new(agent).args(arguments).stdin(Stdio::null()).output();
    let done = done.map_err(|error| format!("{}: {error}", agent.display()))?;
    String::from_utf8_lossy(&done.stdout).lines().for_each(|line| report.detail(line));
    if done.status.success() {
        return Ok(());
    }
    let why = String::from_utf8_lossy(&done.stderr);
    Err(why.trim().trim_start_matches("hawk-agent: ").trim_start_matches("error: ").to_owned())
}

fn is_running() -> bool {
    Command::new("systemctl").args(["is-active", "--quiet", SERVICE]).status().is_ok_and(|status| status.success())
}

/// Puts this program where the agent looks for it.
fn keep_setup(new: &Path) -> Result<(), String> {
    fs::rename(new, SETUP).map_err(|error| format!("{SETUP}: {error}"))
}

/// The scratch folders of runs that didn't get to remove theirs. With the lock
/// held, they're nobody's.
fn clean_leftovers() {
    let is_one = |name: &str| {
        name.strip_prefix("hawk-setup-").is_some_and(|rest| rest.len() == 16 && rest.bytes().all(|byte| byte.is_ascii_hexdigit()))
    };
    for entry in fs::read_dir(FOLDER).into_iter().flatten().flatten() {
        if entry.file_name().to_str().is_some_and(is_one) && entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

// ---- install --------------------------------------------------------------------

pub struct InstallOptions {
    /// What `hawk-agent install` is told.
    pub arguments: Vec<OsString>,
    pub overrides: Overrides,
    /// Development builds only.
    pub unsigned_from: Option<PathBuf>,
    /// How long to watch it connect.
    pub wait: Duration,
}

pub fn install(options: InstallOptions, report: &Report) -> Result<(), String> {
    ready()?;
    let _lock = lock()?;
    clean_leftovers();
    report.step("Getting the release");
    let staged = match &options.unsigned_from {
        Some(folder) if cfg!(debug_assertions) => stage_unsigned(folder, report)?,
        Some(_) => return Err("--unsigned-from only exists in development builds".into()),
        None => stage(&source(&options.overrides)?.resolve(report)?, report)?,
    };
    report.step(format!("Installing Hawk {}", staged.version));
    // What an earlier one said would read as this one's.
    let _ = fs::remove_file(STATUS);
    let arguments: Vec<_> = [OsString::from("install")].into_iter().chain(options.arguments).collect();
    have(&staged.agent, &arguments, report)?;
    keep_setup(&staged.setup)?;
    report.step("Connecting");
    watch(&staged.version, options.wait, report)
}

/// Until it's connected, or is refused, or `wait` is over.
fn watch(version: &str, wait: Duration, report: &Report) -> Result<(), String> {
    let deadline = Instant::now() + wait;
    let mut last = ServiceStatus::default();
    loop {
        if let Some(status) = status().filter(|status| status.version == version && status.state != last.state) {
            match status.state.as_str() {
                "connected" => {
                    report.ok("Connected to the relay");
                    return Ok(());
                }
                "refused" => return Err(describe(&status)),
                _ => report.detail(describe(&status)),
            }
            last = status;
        }
        if Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let now = if last.state.is_empty() { "starting".to_owned() } else { describe(&last) };
    report.warn(format!("Still {now} after {}s. The service keeps trying; its log: journalctl -u {SERVICE}", wait.as_secs()));
    Ok(())
}

// ---- update ---------------------------------------------------------------------

pub enum UpdateOutcome {
    UpToDate,
    Available(String),
    Updated,
}

fn installed_version() -> Option<String> {
    says(Path::new(PROGRAM)).ok()?.strip_prefix("hawk-agent ").map(str::to_owned)
}

pub fn update(check_only: bool, overrides: &Overrides, report: &Report) -> Result<UpdateOutcome, String> {
    ready()?;
    let current = installed_version().ok_or("the agent isn't installed")?;
    let source = source(overrides)?;
    report.step("Looking for an update");
    let release = source.resolve(report)?;
    let available = release.manifest.version.clone();
    if !release.manifest.is_newer_than(&current).map_err(|error| error.to_string())? {
        report.ok(format!("Up to date ({current})"));
        return Ok(UpdateOutcome::UpToDate);
    }
    if check_only {
        report.ok(format!("{available} is available (installed: {current})"));
        return Ok(UpdateOutcome::Available(available));
    }

    let _lock = lock()?;
    clean_leftovers();
    let staged = stage(&release, report)?;
    report.step(format!("Updating {current} to {available}"));
    let _ = fs::remove_file(BEFORE);
    fs::hard_link(PROGRAM, BEFORE).map_err(|error| format!("{BEFORE}: {error}"))?;
    let _ = fs::remove_file(STATUS);
    if let Err(why) = have(&staged.agent, &["place"], report).and_then(|()| healthy(&available)) {
        report.warn(format!("The new version didn't come up: {why}"));
        have(Path::new(BEFORE), &["place"], report)
            .map_err(|why| format!("update to {available} failed, and so did going back to {current}: {why}"))?;
        let _ = fs::remove_file(BEFORE);
        return Err(format!("update to {available} failed and was rolled back"));
    }
    let _ = fs::remove_file(BEFORE);
    // The agent works, so that's no reason to go back.
    if let Err(why) = keep_setup(&staged.setup) {
        report.warn(format!("hawk-setup itself is still the one before: {why}"));
    }
    report.ok(format!("Updated to {available}"));
    Ok(UpdateOutcome::Updated)
}

/// It said that it's that version, and still runs a little later. Whether the
/// relay can be reached right now isn't the update's doing.
fn healthy(version: &str) -> Result<(), String> {
    let deadline = Instant::now() + TO_START;
    while !status().is_some_and(|status| status.version == version) {
        if !is_running() {
            return Err("the service stopped".into());
        }
        if Instant::now() >= deadline {
            return Err(format!("the service said nothing within {} s", TO_START.as_secs()));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    std::thread::sleep(TO_LAST);
    if is_running() { Ok(()) } else { Err("the service stopped".into()) }
}

// ---- uninstall ------------------------------------------------------------------

pub fn uninstall(keep_data: bool, report: &Report) -> Result<(), String> {
    ready()?;
    let _lock = lock()?;
    clean_leftovers();
    if !Path::new(PROGRAM).exists() {
        return Err("the agent isn't installed".into());
    }
    report.step("Removing the agent");
    have(Path::new(PROGRAM), if keep_data { &["uninstall", "--keep-data"] } else { &["uninstall"] }, report)?;
    for left in [BEFORE, SETUP] {
        match fs::remove_file(left) {
            Err(error) if error.kind() != ErrorKind::NotFound => report.warn(format!("{left}: {error}")),
            _ => {}
        }
    }
    report.ok(if keep_data { "Removed. Its key and config were kept for a reinstall." } else { "Removed, with its key and config" });
    Ok(())
}

// ---- status ---------------------------------------------------------------------

#[derive(Debug, Serialize)]
pub struct Summary {
    pub installed: bool,
    pub version: Option<String>,
    pub running: bool,
    /// Only root can read it.
    pub status: Option<ServiceStatus>,
}

fn status() -> Option<ServiceStatus> {
    ServiceStatus::read(Path::new(STATUS))
}

pub fn summary() -> Summary {
    let version = installed_version();
    Summary { installed: version.is_some(), running: version.is_some() && is_running(), status: status(), version }
}

impl Summary {
    pub fn print(&self) {
        if !self.installed {
            return println!("  not installed");
        }
        println!("  version   {}", self.version.as_deref().unwrap_or("unknown"));
        println!("  running   {}", if self.running { "yes" } else { "no" });
        if let Some(status) = self.status.as_ref().filter(|_| self.running) {
            println!("  status    {}", describe(status));
        }
        if !is_root() {
            return println!("  settings  run this with sudo to see them");
        }
        // The agent knows what its fleet decides. Its first lines are those above.
        let said = Command::new(PROGRAM).arg("status").output().map(|done| done.stdout).unwrap_or_default();
        let said = String::from_utf8_lossy(&said);
        let rest = said.lines().filter(|line| !line.starts_with("version ") && !line.starts_with("service "));
        rest.for_each(|line| println!("  {line}"));
    }
}

/// What doesn't count yet on this machine, and has it accepted.
pub fn waiting(accept: bool) -> Result<(), String> {
    if !is_root() {
        return Err("run hawk-setup as root (sudo)".into());
    }
    let asked = Command::new(PROGRAM).arg("waiting").args(accept.then_some("--accept")).status();
    match asked {
        Ok(status) if status.success() => Ok(()),
        Ok(_) => Err("the agent couldn't say".into()),
        Err(error) if error.kind() == ErrorKind::NotFound => Err("the agent isn't installed".into()),
        Err(error) => Err(format!("{PROGRAM}: {error}")),
    }
}
