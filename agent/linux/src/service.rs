//! Making the agent a systemd service, and removing it. hawk-setup asks for it, as it
//! has the releases (setup/src/agent_linux.rs).

use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::state::{Paths, SERVICE_CONFIG};

const NAME: &str = "hawk-agent";
const PROGRAM: &str = "/usr/local/bin/hawk-agent";
const UNIT: &str = "/etc/systemd/system/hawk-agent.service";

/// Whether this can be done at all, before anything is.
pub fn check() -> Result<(), String> {
    if !rustix::process::geteuid().is_root() {
        return Err("this has to be done as root: run it with sudo".to_owned());
    }
    if !Path::new("/run/systemd/system").is_dir() {
        return Err("this computer isn't run by systemd. Use `hawk-agent enroll`, and have what runs it start \
                    `hawk-agent run` as root"
            .to_owned());
    }
    Ok(())
}

fn systemctl(arguments: &[&str]) -> Result<(), String> {
    let done = Command::new("systemctl").args(arguments).stdin(Stdio::null()).output();
    let done = done.map_err(|error| format!("couldn't run systemctl: {error}"))?;
    let why = || format!("systemctl {}: {}", arguments.join(" "), String::from_utf8_lossy(&done.stderr).trim());
    if done.status.success() { Ok(()) } else { Err(why()) }
}

pub fn is_running() -> bool {
    systemctl(&["is-active", "--quiet", NAME]).is_ok()
}

/// Does `work` while the service is stopped: only one at a time can have its
/// files. If that fails, what was there goes on.
pub fn meanwhile<T>(work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    let ran = is_running();
    if ran {
        systemctl(&["stop", NAME])?;
    }
    work().inspect_err(|_| {
        if ran && let Err(error) = systemctl(&["start", NAME]) {
            eprintln!("hawk-agent: {error}");
        }
    })
}

/// Puts this program where the service runs it from, and starts it. hawk-setup has
/// a new version do it, and the one before it if that one fails.
pub fn place() -> Result<(), String> {
    let failed = |path: &str, error: std::io::Error| format!("{path}: {error}");
    let this = fs::File::open("/proc/self/exe").and_then(|file| file.metadata()).map_err(|error| failed("this program", error))?;
    let installed = fs::metadata(PROGRAM).is_ok_and(|there| (there.dev(), there.ino()) == (this.dev(), this.ino()));
    if !installed {
        // A new file, not the old one's contents: that one may be running.
        let new = format!("{PROGRAM}.new");
        let put = || {
            fs::create_dir_all("/usr/local/bin")?;
            fs::copy("/proc/self/exe", &new)?;
            fs::set_permissions(&new, fs::Permissions::from_mode(0o755))?;
            // Or a power cut now could leave an empty program.
            fs::File::open(&new)?.sync_all()?;
            fs::rename(&new, PROGRAM)
        };
        put().map_err(|error| failed(PROGRAM, error))?;
    }
    fs::write(UNIT, include_str!("../hawk-agent.service")).map_err(|error| failed(UNIT, error))?;
    systemctl(&["daemon-reload"])?;
    systemctl(&["enable", "--quiet", NAME])?;
    systemctl(&["restart", NAME])?;
    std::thread::sleep(Duration::from_secs(2));
    if is_running() { Ok(()) } else { Err(format!("it's installed, but stopped by itself: see journalctl -u {NAME}")) }
}

/// What can't be removed is said, and the rest still is.
pub fn uninstall(paths: &Paths, keep_data: bool) -> Result<(), String> {
    let mut problems = Vec::new();
    if Path::new(UNIT).exists() {
        problems.extend(systemctl(&["disable", "--now", "--quiet", NAME]).err());
    }
    let mut remove = |path: &Path, folder: bool| match if folder { fs::remove_dir_all(path) } else { fs::remove_file(path) } {
        Err(error) if error.kind() != ErrorKind::NotFound => problems.push(format!("{}: {error}", path.display())),
        _ => {}
    };
    remove(Path::new(UNIT), false);
    remove(Path::new(PROGRAM), false);
    if !keep_data {
        remove(&paths.state, true);
        remove(Path::new(SERVICE_CONFIG), true);
    }
    problems.extend(systemctl(&["daemon-reload"]).err());
    if problems.is_empty() { Ok(()) } else { Err(problems.join("\n")) }
}
