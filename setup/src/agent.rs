//! The agent on Windows: hawk-agent and hawk-capture as the `HawkAgent`
//! service, running as LocalSystem from Program Files\Hawk\Agent, with its
//! settings and keys in ProgramData (readable and writable by SYSTEM and
//! administrators only).

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use windows_service::service::{
    ServiceAccess, ServiceAction, ServiceActionType, ServiceErrorControl, ServiceFailureActions,
    ServiceFailureResetPeriod, ServiceInfo, ServiceStartType, ServiceState, ServiceType,
};
use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};

use crate::agent_config::{self, UpdateSettings};
use crate::probe::{self, RelayAddress};
use crate::recommended::{self, CHOICES, Profile, Said};
use crate::release::{Overrides, Release, Staging};
use crate::report::Report;
use crate::setup_contents;
use crate::waiting::{self, Waiting};
use crate::windows;

pub const SERVICE_NAME: &str = "HawkAgent";
const DISPLAY_NAME: &str = "Hawk Agent";
const DESCRIPTION: &str = "Hawk remote desktop: keeps this PC reachable from your relay, end-to-end encrypted.";
const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\HawkAgent";
const ARTIFACT: &str = "agent-windows-x64";
/// What the release's zip must hold.
const PROGRAM_FILES: [&str; 3] = ["hawk-agent.exe", "hawk-capture.exe", "hawk-setup.exe"];
/// The oldest Windows with what the service relies on (ConPTY): 10 1809.
const MIN_BUILD: u32 = 17763;

/// Program Files\Hawk.
fn hawk_dir() -> PathBuf {
    let base = std::env::var_os("ProgramFiles").map_or_else(|| PathBuf::from(r"C:\Program Files"), PathBuf::from);
    base.join("Hawk")
}

pub fn install_dir() -> PathBuf {
    hawk_dir().join("Agent")
}

pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("ProgramData").map_or_else(|| PathBuf::from(r"C:\ProgramData"), PathBuf::from);
    base.join("HawkAgent")
}

fn config_path() -> PathBuf {
    data_dir().join("config.toml")
}

/// What was installed, kept beside the binaries.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Installed {
    version: String,
}

fn installed() -> Option<Installed> {
    let text = fs::read_to_string(install_dir().join("install.json")).ok()?;
    serde_json::from_str(&text).ok()
}

fn save_installed(version: &str) -> Result<(), String> {
    let json = serde_json::to_string_pretty(&Installed { version: version.to_owned() }).map_err(|e| e.to_string())?;
    fs::write(install_dir().join("install.json"), json).map_err(|error| format!("install.json: {error}"))
}

/// What the service last said it was doing (see WriteStatus in the
/// service's main.cpp).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ServiceStatus {
    pub state: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub at: i64,
}

pub fn service_status() -> Option<ServiceStatus> {
    let text = fs::read_to_string(data_dir().join("status.json")).ok()?;
    serde_json::from_str(&text).ok()
}

/// Plain words for a status.
pub fn describe(status: &ServiceStatus) -> String {
    let detail = if status.detail.is_empty() { String::new() } else { format!(" ({})", status.detail) };
    match status.state.as_str() {
        "connecting" => format!("connecting to the relay{detail}"),
        "connected" => "connected to the relay".into(),
        "enrolled" => "enrolled: the machine is in your dashboard".into(),
        "not_enrolled" => "waiting for an enrollment code".into(),
        "unreachable" => format!("can't reach the relay{detail}"),
        "pin_mismatch" => format!("the relay's key doesn't match the pin{detail}"),
        "rejected" => format!("the relay refused the enrollment{detail}"),
        "refused" => format!("the relay refused this machine{detail}"),
        "misconfigured" => format!("not set up{detail}"),
        other => format!("{other}{detail}"),
    }
}

// ---- checks -----------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct Check {
    pub name: String,
    pub ok: bool,
    /// A problem that doesn't stop the install.
    pub warning: bool,
    pub detail: String,
}

impl Check {
    fn pass(name: &str, detail: impl Into<String>) -> Self {
        Self { name: name.into(), ok: true, warning: false, detail: detail.into() }
    }
    fn warn(name: &str, detail: impl Into<String>) -> Self {
        Self { name: name.into(), ok: true, warning: true, detail: detail.into() }
    }
    fn fail(name: &str, detail: impl Into<String>) -> Self {
        Self { name: name.into(), ok: false, warning: false, detail: detail.into() }
    }
}

/// Everything checked before anything is written, in plain words.
pub fn preflight(relay: Option<&RelayAddress>, pins: &[String]) -> Vec<Check> {
    let mut checks = Vec::new();
    checks.push(if windows::is_admin() {
        Check::pass("Administrator", "running with administrator rights")
    } else {
        Check::fail("Administrator", "run hawk-setup as an administrator")
    });
    checks.push(match windows::build_number() {
        Some(build) if build >= MIN_BUILD => Check::pass("Windows", format!("build {build}")),
        Some(build) => Check::fail("Windows", format!("build {build}; Windows 10 1809 (build {MIN_BUILD}) or later is needed")),
        None => Check::warn("Windows", "couldn't tell which version this is"),
    });
    checks.push(match windows::tpm_version() {
        Some(version) => Check::pass("TPM", format!("TPM {version}: the machine key is made inside it")),
        None => Check::warn(
            "TPM",
            "no usable TPM: the machine key is kept in Windows' software key store instead, which a copy of the \
             disk could take",
        ),
    });
    if let Some(relay) = relay {
        checks.push(match probe::relay_pin(relay) {
            Ok(pin) if pins.is_empty() => Check::warn(
                "Relay",
                format!(
                    "{} answers, but no pin was given, so its key isn't checked. Its key is {pin}: compare it with \
                     the one the dashboard shows",
                    relay.display()
                ),
            ),
            Ok(pin) if pins.iter().any(|known| known.trim() == pin) => {
                Check::pass("Relay", format!("{} answers with the pinned key", relay.display()))
            }
            Ok(pin) => Check::fail(
                "Relay",
                format!(
                    "{} answers with key {pin}, which isn't the pin you gave. Check the address, and that nobody is \
                     in between",
                    relay.display()
                ),
            ),
            Err(error) => Check::fail("Relay", error),
        });
    }
    checks
}

// ---- the service --------------------------------------------------------------

fn manager(access: ServiceManagerAccess) -> Result<ServiceManager, String> {
    ServiceManager::local_computer(None::<&str>, access).map_err(|error| format!("opening the service manager: {error}"))
}

fn service_info() -> ServiceInfo {
    ServiceInfo {
        name: OsString::from(SERVICE_NAME),
        display_name: OsString::from(DISPLAY_NAME),
        service_type: ServiceType::OWN_PROCESS,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path: install_dir().join("hawk-agent.exe"),
        launch_arguments: vec![],
        dependencies: vec![],
        // LocalSystem: what capturing the secure desktop takes (see docs/007-windows-design.md).
        account_name: None,
        account_password: None,
    }
}

pub fn service_state() -> Option<ServiceState> {
    let manager = manager(ServiceManagerAccess::CONNECT).ok()?;
    let service = manager.open_service(SERVICE_NAME, ServiceAccess::QUERY_STATUS).ok()?;
    service.query_status().ok().map(|status| status.current_state)
}

fn stop_service(report: &Report) -> Result<(), String> {
    let manager = manager(ServiceManagerAccess::CONNECT)?;
    let Ok(service) = manager.open_service(SERVICE_NAME, ServiceAccess::QUERY_STATUS | ServiceAccess::STOP) else {
        return Ok(()); // not installed
    };
    let state = service.query_status().map_err(|error| error.to_string())?.current_state;
    if state == ServiceState::Stopped {
        return Ok(());
    }
    report.detail("Stopping the service");
    if state != ServiceState::StopPending {
        service.stop().map_err(|error| format!("stopping the service: {error}"))?;
    }
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline {
        if service.query_status().map_err(|error| error.to_string())?.current_state == ServiceState::Stopped {
            // The process may linger a moment after it reports stopped.
            std::thread::sleep(Duration::from_millis(500));
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    Err("the service didn't stop within a minute".into())
}

fn start_service() -> Result<(), String> {
    let manager = manager(ServiceManagerAccess::CONNECT)?;
    let service = manager
        .open_service(SERVICE_NAME, ServiceAccess::START | ServiceAccess::QUERY_STATUS)
        .map_err(|error| format!("opening the service: {error}"))?;
    if service.query_status().map_err(|error| error.to_string())?.current_state == ServiceState::Running {
        return Ok(());
    }
    service.start::<&str>(&[]).map_err(|error| format!("starting the service: {error}"))
}

/// Creates the service, or brings an existing one's settings up to date.
fn register_service(report: &Report) -> Result<(), String> {
    let manager = manager(ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE)?;
    let access = ServiceAccess::QUERY_STATUS
        | ServiceAccess::START
        | ServiceAccess::STOP
        | ServiceAccess::CHANGE_CONFIG
        | ServiceAccess::QUERY_CONFIG;
    let info = service_info();
    let service = match manager.open_service(SERVICE_NAME, access) {
        Ok(service) => {
            service.change_config(&info).map_err(|error| format!("updating the service: {error}"))?;
            service
        }
        Err(_) => {
            report.detail(format!("Registering the {SERVICE_NAME} service (LocalSystem, starts at boot)"));
            manager.create_service(&info, access).map_err(|error| format!("creating the service: {error}"))?
        }
    };
    service.set_description(DESCRIPTION).map_err(|error| format!("describing the service: {error}"))?;
    // Restarted if it ever crashes: a remote machine nobody can reach is
    // the one failure that can't be fixed remotely.
    let restart = |seconds| ServiceAction { action_type: ServiceActionType::Restart, delay: Duration::from_secs(seconds) };
    service
        .update_failure_actions(ServiceFailureActions {
            reset_period: ServiceFailureResetPeriod::After(Duration::from_secs(24 * 60 * 60)),
            reboot_msg: None,
            command: None,
            actions: Some(vec![restart(5), restart(30), restart(120)]),
        })
        .map_err(|error| format!("setting the service to restart on failure: {error}"))?;
    Ok(())
}

fn delete_service(report: &Report) -> Result<(), String> {
    stop_service(report)?;
    let manager = manager(ServiceManagerAccess::CONNECT)?;
    if let Ok(service) = manager.open_service(SERVICE_NAME, ServiceAccess::DELETE) {
        report.detail("Removing the service");
        service.delete().map_err(|error| format!("removing the service: {error}"))?;
    }
    Ok(())
}

// ---- files --------------------------------------------------------------------

/// Makes the settings folder SYSTEM's and the administrators' alone, before
/// anything in it is read. ProgramData lets any user of the PC make a
/// folder there, or files in one an administrator made, so on a PC Hawk was
/// never installed on someone could have left a config.toml naming their
/// own update feed and signing key, or turning the shell on. Anything in it
/// that another account owns means just that, and stops the install.
fn secure_data_dir(report: &Report) -> Result<(), String> {
    let dir = data_dir();
    match fs::create_dir(&dir) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(format!("{}: {error}", dir.display())),
    }
    // The folder's owner first: it could undo the lockdown.
    check_owner(&dir)?;
    // What's in it before icacls goes through it: a junction left there
    // would have icacls lock whatever folder it points to.
    check_contents(&dir)?;
    report.detail(format!("Restricting {} to SYSTEM and administrators", dir.display()));
    // The folder alone, so no one else can add to it from here on...
    lock_down(&dir, false)?;
    // ...what's in it again, for anything added meanwhile...
    check_contents(&dir)?;
    // ...and then all of it.
    lock_down(&dir, true)
}

fn check_contents(dir: &Path) -> Result<(), String> {
    let entries = fs::read_dir(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    for entry in entries {
        let path = entry.map_err(|error| format!("{}: {error}", dir.display()))?.path();
        if let Some(metadata) = check_owner(&path)?
            && metadata.is_dir()
        {
            check_contents(&path)?;
        }
    }
    Ok(())
}

fn untrusted(path: &Path) -> String {
    format!(
        "{} belongs to an account that isn't an administrator, or is a link, so Hawk can't trust what's in {}.          If you didn't put it there, someone else on this PC may have: delete {} and run hawk-setup again.",
        path.display(),
        data_dir().display(),
        data_dir().display()
    )
}

/// Opens the entry itself, never what a link there points to, and only
/// when SYSTEM or the administrators own it; None when it's not there.
fn open_checked(path: &Path, contents: bool) -> Result<Option<(fs::File, fs::Metadata)>, String> {
    let file = match windows::open_unfollowed(path, contents) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    let metadata = file.metadata().map_err(|error| format!("{}: {error}", path.display()))?;
    let owned = windows::owned_by_admins(&file).map_err(|error| format!("reading who owns {}: {error}", path.display()))?;
    if windows::is_reparse_point(&metadata) || !owned {
        return Err(untrusted(path));
    }
    Ok(Some((file, metadata)))
}

fn check_owner(path: &Path) -> Result<Option<fs::Metadata>, String> {
    Ok(open_checked(path, false)?.map(|(_, metadata)| metadata))
}

/// A settings file, read from the handle that was checked.
fn read_checked(path: &Path) -> Result<Option<String>, String> {
    use std::io::Read;
    let Some((mut file, _)) = open_checked(path, true)? else { return Ok(None) };
    let mut text = String::new();
    file.read_to_string(&mut text).map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(Some(text))
}

/// Only SYSTEM and administrators may read or change the machine's
/// settings and keys. ProgramData's default would let any user of the PC
/// create files there: a config.toml that turns the shell on, say. `tree`
/// does what's in the folder too.
fn lock_down(dir: &Path, tree: bool) -> Result<(), String> {
    icacls(dir, &["/inheritance:r", "/grant:r", "*S-1-5-18:(OI)(CI)F", "*S-1-5-32-544:(OI)(CI)F"])?;
    // /grant:r leaves anyone else's own entry on the folder: a folder made
    // by hand, or by an older Hawk, can still give an account full control.
    let (folder, _) = open_checked(dir, false)?.ok_or_else(|| format!("{} disappeared", dir.display()))?;
    let others = windows::other_trustees(&folder).map_err(|error| format!("reading {}'s access: {error}", dir.display()))?;
    for sid in others {
        icacls(dir, &["/remove", &format!("*{sid}")])?;
    }
    if tree && fs::read_dir(dir).map_err(|error| format!("{}: {error}", dir.display()))?.next().is_some() {
        // What's in it gets the folder's access and nothing else: /reset
        // drops each entry's own list, whoever it named.
        icacls(&dir.join("*"), &["/reset", "/T"])?;
    }
    Ok(())
}

fn icacls(path: &Path, args: &[&str]) -> Result<(), String> {
    let output = Command::new("icacls")
        .arg(path)
        .args(args)
        .args(["/C", "/Q"])
        .output()
        .map_err(|error| format!("running icacls: {error}"))?;
    if !output.status.success() {
        return Err(format!("icacls failed: {}", String::from_utf8_lossy(&output.stdout).trim()));
    }
    Ok(())
}

/// Puts the release's files in place, keeping the ones they replace as
/// `.old` for a rollback. The running hawk-setup.exe can be renamed but not
/// overwritten, which is why it's a rename and a copy rather than a copy.
fn swap_in(staged: &Path, report: &Report) -> Result<(), String> {
    let target = install_dir();
    fs::create_dir_all(&target).map_err(|error| format!("{}: {error}", target.display()))?;
    // All of them first: what a rollback finds is then from this time.
    for name in PROGRAM_FILES {
        free_name(&target.join(format!("{name}.old"))).map_err(|error| format!("removing {name}.old: {error}"))?;
    }
    for name in PROGRAM_FILES {
        let source = staged.join(name);
        let destination = target.join(name);
        let old = target.join(format!("{name}.old"));
        if destination.exists() {
            fs::rename(&destination, &old).map_err(|error| format!("setting aside {name}: {error}"))?;
        }
        fs::copy(&source, &destination).map_err(|error| format!("copying {name}: {error}"))?;
    }
    report.detail(format!("Installed to {}", target.display()));
    Ok(())
}

/// Deletes what has this name, or gives it another if it still runs, as
/// hawk-setup's window from before the last update does while it's open.
fn free_name(path: &Path) -> std::io::Result<()> {
    if !path.exists() || fs::remove_file(path).is_ok() {
        return Ok(());
    }
    let numbered = |number: u32| PathBuf::from(format!("{}.{number}", path.display()));
    let free = (1..100).map(numbered).find(|other| !other.exists() || fs::remove_file(other).is_ok());
    fs::rename(path, free.unwrap_or_else(|| numbered(100)))
}

/// Has the service run again however replacing its files ends: a machine
/// without its agent can't be reached to put that right.
struct RunsAgain;

impl Drop for RunsAgain {
    fn drop(&mut self) {
        if service_state() == Some(ServiceState::Stopped) {
            let _ = start_service();
        }
    }
}

fn roll_back(report: &Report) -> Result<(), String> {
    let target = install_dir();
    for name in PROGRAM_FILES {
        let old = target.join(format!("{name}.old"));
        if old.exists() {
            let destination = target.join(name);
            // The running hawk-setup.exe is the new one only when it was
            // started from here; moving it aside works either way.
            let aside = target.join(format!("{name}.failed"));
            let _ = fs::remove_file(&aside);
            let _ = fs::rename(&destination, &aside);
            fs::rename(&old, &destination).map_err(|error| format!("restoring {name}: {error}"))?;
        }
    }
    report.warn("Rolled back to the previous version");
    Ok(())
}

/// `.old` and `.failed` copies from an earlier run, once nothing runs them,
/// and the scratch folders of runs that didn't get to remove theirs. One
/// made in the last half hour may be a running update's.
pub fn clean_leftovers() {
    let target = install_dir();
    let Ok(entries) = fs::read_dir(&target) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let copy = |rest: &str| rest.starts_with(".old") || rest.starts_with(".failed");
        if PROGRAM_FILES.iter().any(|one| name.strip_prefix(one).is_some_and(copy)) {
            let _ = fs::remove_file(entry.path());
            continue;
        }
        let stale = entry
            .metadata()
            .and_then(|metadata| metadata.created())
            .is_ok_and(|at| at.elapsed().unwrap_or_default() > Duration::from_secs(30 * 60));
        if stale && name.starts_with("hawk-setup-") {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

fn register_uninstall(version: &str) -> Result<(), String> {
    use winreg::RegKey;
    use winreg::enums::HKEY_LOCAL_MACHINE;
    let setup = install_dir().join("hawk-setup.exe");
    let (key, _) = RegKey::predef(HKEY_LOCAL_MACHINE)
        .create_subkey(UNINSTALL_KEY)
        .map_err(|error| format!("registering in Apps & features: {error}"))?;
    let set = |name: &str, value: String| key.set_value(name, &value).map_err(|error| error.to_string());
    set("DisplayName", "Hawk Agent".into())?;
    set("DisplayVersion", version.to_owned())?;
    set("Publisher", "Hawk".into())?;
    set("InstallLocation", install_dir().display().to_string())?;
    set("DisplayIcon", setup.display().to_string())?;
    set("UninstallString", format!("\"{}\" uninstall agent", setup.display()))?;
    set("QuietUninstallString", format!("\"{}\" uninstall agent --quiet", setup.display()))?;
    key.set_value("NoModify", &1u32).map_err(|error| error.to_string())?;
    key.set_value("NoRepair", &1u32).map_err(|error| error.to_string())?;
    Ok(())
}

fn unregister_uninstall() {
    use winreg::RegKey;
    use winreg::enums::HKEY_LOCAL_MACHINE;
    let _ = RegKey::predef(HKEY_LOCAL_MACHINE).delete_subkey_all(UNINSTALL_KEY);
}

/// Windows' "Disable or enable software Secure Attention Sequence" policy.
/// The service's SendSAS (Ctrl+Alt+Del from the live view) does nothing
/// unless it's 1 (services) or 3 (services and ease of access apps); unset
/// is 0 (none), and 2 is ease of access apps alone.
const SAS_POLICY_KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System";
const SAS_POLICY_VALUE: &str = "SoftwareSASGeneration";
/// In the uninstall key, only once hawk-setup changed the policy: what it
/// was before ("" for unset), so uninstalling can put it back.
const SAS_BEFORE_VALUE: &str = "SoftwareSASGenerationBefore";

/// What the policy has to become for services to send Ctrl+Alt+Del, giving
/// nothing else: None when they already may, ease of access apps kept when
/// they had it.
fn sas_policy_needed(current: Option<u32>) -> Option<u32> {
    match current {
        Some(1 | 3) => None,
        Some(2) => Some(3),
        _ => Some(1),
    }
}

#[derive(Debug, PartialEq, Eq)]
enum SasRestore {
    Leave,
    Remove,
    Set(u32),
}

/// What uninstalling does to the policy hawk-setup changed from `before`:
/// put it back, unless it isn't what hawk-setup set any more, in which case
/// someone changed it since and meant to.
fn sas_policy_restore(before: Option<u32>, current: Option<u32>) -> SasRestore {
    if sas_policy_needed(before).is_none_or(|set| current != Some(set)) {
        return SasRestore::Leave;
    }
    before.map_or(SasRestore::Remove, SasRestore::Set)
}

fn read_sas_policy(key: &winreg::RegKey) -> Option<u32> {
    key.get_value::<u32, _>(SAS_POLICY_VALUE).ok()
}

/// Lets services send Ctrl+Alt+Del, and remembers what the policy was. Only
/// warns on failure: the rest of Hawk works without it, and the live view
/// says why Ctrl+Alt+Del didn't happen.
fn allow_software_sas(report: &Report) {
    use winreg::RegKey;
    use winreg::enums::HKEY_LOCAL_MACHINE;
    let changed = allow_software_sas_at(&RegKey::predef(HKEY_LOCAL_MACHINE), SAS_POLICY_KEY, UNINSTALL_KEY);
    match changed {
        Ok(Some(value)) => report.detail(format!(
            "Let services send Ctrl+Alt+Del ({SAS_POLICY_VALUE} = {value}), for Ctrl+Alt+Del from the live view"
        )),
        Ok(None) => {}
        Err(error) => report.warn(format!(
            "Couldn't let services send Ctrl+Alt+Del ({error}); Ctrl+Alt+Del from the live view won't work"
        )),
    }
}

/// Puts the policy back as it was before hawk-setup changed it, if it did
/// and nobody has changed it since. Before the uninstall key goes.
fn restore_software_sas(report: &Report) {
    use winreg::RegKey;
    use winreg::enums::HKEY_LOCAL_MACHINE;
    match restore_software_sas_at(&RegKey::predef(HKEY_LOCAL_MACHINE), SAS_POLICY_KEY, UNINSTALL_KEY) {
        None => {}
        Some(Ok(())) => report.detail("Put the Ctrl+Alt+Del policy back as it was"),
        Some(Err(error)) => {
            report.warn(format!("Couldn't put the Ctrl+Alt+Del policy back ({SAS_POLICY_VALUE}): {error}"))
        }
    }
}

/// allow_software_sas under `root` (HKLM, or a scratch key in tests): the
/// value it set, or None when the policy already allowed services.
fn allow_software_sas_at(root: &winreg::RegKey, policy_key: &str, uninstall_key: &str) -> Result<Option<u32>, String> {
    use winreg::enums::{KEY_READ, KEY_WRITE};
    let (policy, _) =
        root.create_subkey_with_flags(policy_key, KEY_READ | KEY_WRITE).map_err(|error| error.to_string())?;
    let before = read_sas_policy(&policy);
    let Some(value) = sas_policy_needed(before) else { return Ok(None) };
    let (uninstall, _) = root.create_subkey(uninstall_key).map_err(|error| error.to_string())?;
    uninstall
        .set_value(SAS_BEFORE_VALUE, &before.map(|before| before.to_string()).unwrap_or_default())
        .map_err(|error| error.to_string())?;
    policy.set_value(SAS_POLICY_VALUE, &value).map_err(|error| error.to_string())?;
    Ok(Some(value))
}

/// restore_software_sas under `root`: None when there was nothing to put
/// back (no or unreadable record, or the policy changed since).
fn restore_software_sas_at(root: &winreg::RegKey, policy_key: &str, uninstall_key: &str) -> Option<std::io::Result<()>> {
    use winreg::enums::{KEY_READ, KEY_WRITE};
    let uninstall = root.open_subkey(uninstall_key).ok()?;
    let before = uninstall.get_value::<String, _>(SAS_BEFORE_VALUE).ok()?;
    let before = if before.is_empty() { None } else { Some(before.parse().ok()?) };
    let policy = root.open_subkey_with_flags(policy_key, KEY_READ | KEY_WRITE).ok()?;
    Some(match sas_policy_restore(before, read_sas_policy(&policy)) {
        SasRestore::Leave => return None,
        SasRestore::Remove => policy.delete_value(SAS_POLICY_VALUE),
        SasRestore::Set(value) => policy.set_value(SAS_POLICY_VALUE, &value),
    })
}

/// Refused when someone other than SYSTEM or the administrators owns it:
/// its update feed and key decide what runs as SYSTEM.
fn read_config() -> Result<toml_edit::DocumentMut, String> {
    match read_checked(&config_path())? {
        Some(text) => agent_config::parse(&text),
        None => agent_config::parse(agent_config::NEW_CONFIG),
    }
}

fn write_atomically(path: &Path, contents: &str) -> Result<(), String> {
    let partial = path.with_extension("tmp");
    fs::write(&partial, contents).map_err(|error| format!("{}: {error}", partial.display()))?;
    fs::rename(&partial, path).map_err(|error| format!("{}: {error}", path.display()))
}

/// Scratch space where only administrators can write, so the checked
/// release can't be swapped before it's installed or run elevated.
/// SYSTEM's temporary folder may be C:\Windows\Temp, where any user can
/// make folders, and an administrator's own is open to every program they
/// run unelevated.
pub fn staging() -> Result<Staging, String> {
    staging_in(&install_dir())
}

/// The same, for the app's installer: in Program Files\Hawk, so a PC with
/// only the app gets no empty Agent folder.
pub fn app_staging() -> Result<Staging, String> {
    staging_in(&hawk_dir())
}

fn staging_in(target: &Path) -> Result<Staging, String> {
    fs::create_dir_all(target).map_err(|error| format!("{}: {error}", target.display()))?;
    Staging::under(target)
}

/// Stops an install that took the release from a folder of loose binaries
/// rather than a signed release. Only in development builds.
fn stage_files(release: &Staged, staging: &Staging, report: &Report) -> Result<PathBuf, String> {
    let unpacked = staging.0.join("agent");
    match release {
        Staged::Release(release) => {
            let archive = release.fetch(ARTIFACT, &staging.0, report)?;
            crate::archive::extract(&archive, &unpacked)?;
        }
        Staged::Unsigned(folder) => {
            report.warn(format!("Installing unsigned files from {} (development build)", folder.display()));
            fs::create_dir_all(&unpacked).map_err(|error| error.to_string())?;
            for name in PROGRAM_FILES {
                let source = folder.join(name);
                let source = if name == "hawk-setup.exe" && !source.exists() {
                    std::env::current_exe().map_err(|error| error.to_string())?
                } else {
                    source
                };
                fs::copy(&source, unpacked.join(name)).map_err(|error| format!("{}: {error}", source.display()))?;
            }
        }
    }
    for name in PROGRAM_FILES {
        if !unpacked.join(name).exists() {
            return Err(format!("the release is missing {name}"));
        }
    }
    Ok(unpacked)
}

pub enum Staged {
    Release(Release),
    /// Loose files, unchecked: development builds only.
    Unsigned(PathBuf),
}

impl Staged {
    fn version(&self) -> String {
        match self {
            Self::Release(release) => release.manifest.version.clone(),
            Self::Unsigned(_) => env!("CARGO_PKG_VERSION").to_owned(),
        }
    }
}

// ---- install --------------------------------------------------------------------

pub struct InstallOptions {
    /// Needed for a new install; a repair keeps the configured one.
    pub relay: Option<String>,
    pub pins: Vec<String>,
    pub code: Option<String>,
    /// What this PC is for, which fills in every setting that wasn't chosen.
    pub profile: Option<&'static Profile>,
    /// What was chosen, by the names the config has (client/src/recommended.rs).
    /// The rest stays as the config says, and on a new machine it's as
    /// recommended.
    pub settings: Said,
    /// What the setup file says a new machine starts with, on top of what's
    /// recommended. Nothing on one that was set up before.
    pub at_first: Said,
    pub overrides: Overrides,
    /// Development builds only: install these binaries, unchecked.
    pub unsigned_from: Option<PathBuf>,
    /// How long to watch the service connect and enroll.
    pub wait: Duration,
}

pub fn install(options: InstallOptions, report: &Report) -> Result<(), String> {
    if !windows::is_admin() {
        return Err("run hawk-setup as an administrator".into());
    }
    clean_leftovers();
    secure_data_dir(report)?;
    let is_new = read_checked(&config_path())?.is_none();
    let before = machine_id();
    let mut config = read_config()?;
    let relay_text = options.relay.clone().or_else(|| agent_config::relay_url(&config));
    let Some(relay_text) = relay_text else {
        return Err("which relay? Pass --relay relay.example.com (shown in the dashboard with the code)".into());
    };
    let relay = RelayAddress::parse(&relay_text)?;
    let pins: Vec<String> = options.pins.iter().map(|pin| pin.trim().to_owned()).filter(|pin| !pin.is_empty()).collect();
    if let Some(bad) = pins.iter().find(|pin| !probe::valid_pin(pin)) {
        return Err(format!("\"{bad}\" doesn't look like a relay pin (44 characters ending in '=')"));
    }
    let code = match options.code.as_deref().map(str::trim).filter(|code| !code.is_empty()) {
        None => None,
        Some(code) => {
            Some(setup_contents::clean(code).ok_or_else(|| format!("\"{code}\" doesn't look like an enrollment code"))?)
        }
    };
    for (key, value) in &options.settings {
        let choice = CHOICES.iter().find(|choice| choice.key == key).ok_or_else(|| format!("there's no setting {key}"))?;
        let mut values: Vec<_> = choice.values.iter().map(|value| value.value).collect();
        if key == "update.policy" {
            values.push("off");
        }
        if !values.contains(&value.as_str()) {
            return Err(format!("{key} can't be \"{value}\", only {}", values.join(", ")));
        }
    }

    report.step("Checking this PC");
    let known_pins = if pins.is_empty() { existing_pins() } else { pins.clone() };
    let checks = preflight(Some(&relay), &known_pins);
    for check in &checks {
        if check.ok && !check.warning {
            report.ok(format!("{}: {}", check.name, check.detail));
        } else {
            report.warn(format!("{}: {}", check.name, check.detail));
        }
    }
    if checks.iter().any(|check| !check.ok) {
        return Err("fix the problems above, then run hawk-setup again. Nothing was changed.".into());
    }

    let by_relay = probe::recommended(&relay);

    report.step("Getting the release");
    let staging = staging()?;
    let staged = match &options.unsigned_from {
        Some(folder) if cfg!(debug_assertions) => Staged::Unsigned(folder.clone()),
        Some(_) => return Err("--unsigned-from only exists in development builds".into()),
        None => {
            let settings = agent_config::update_settings(&config);
            let source = settings.source(&options.overrides)?;
            Staged::Release(source.resolve(report)?)
        }
    };
    let version = staged.version();
    let unpacked = stage_files(&staged, &staging, report)?;

    report.step(format!("Installing Hawk {version}"));
    let runs_again = RunsAgain;
    stop_service(report)?;
    if let Err(error) = swap_in(&unpacked, report) {
        let _ = roll_back(report);
        return Err(error);
    }

    agent_config::set_relay_url(&mut config, &relay.socket_url());
    let mut update = UpdateSettings::default();
    if let Some(channel) = options.overrides.channel {
        update.channel = Some(channel.as_str().to_owned());
    }
    if !options.overrides.feed_url.is_empty() {
        update.manifest_url = Some(options.overrides.feed_url.clone());
    }
    if !options.overrides.public_key.is_empty() {
        update.public_key = Some(options.overrides.public_key.clone());
    }
    agent_config::set_update(&mut config, &update);
    if is_new {
        agent_config::choose(&mut config, &recommended::recommended(&by_relay));
        agent_config::choose(&mut config, &options.at_first);
    }
    if let Some(profile) = options.profile {
        agent_config::choose(&mut config, &profile.settings(&by_relay));
        report.detail(format!("What it's for: {}", profile.label));
    }
    agent_config::choose(&mut config, &options.settings);
    write_atomically(&config_path(), &config.to_string())?;
    report.detail(format!("Relay: {}", relay.socket_url()));
    let looser = recommended::looser(&agent_config::chosen(&config), &by_relay);
    if looser.is_empty() {
        report.detail("What it allows: as recommended");
    }
    for one in looser {
        report.warn(format!("{}: {}. {}", one.label, one.name.to_lowercase(), one.opens));
    }
    if !pins.is_empty() {
        write_atomically(&data_dir().join("relay-pins.txt"), &(pins.join("\n") + "\n"))?;
        report.detail(format!("Pinned the relay's key ({} pin{})", pins.len(), if pins.len() == 1 { "" } else { "s" }));
    }
    if let Some(code) = &code {
        write_atomically(&data_dir().join("enroll-code.txt"), code)?;
    }

    register_service(report)?;
    save_installed(&version)?;
    register_uninstall(&version)?;
    allow_software_sas(report);
    // Whatever status a previous install left would read as this one's.
    let _ = fs::remove_file(data_dir().join("status.json"));
    start_service()?;
    drop(runs_again);
    report.ok(format!("The {SERVICE_NAME} service is running"));
    clean_leftovers_soon();

    report.step(if code.is_some() { "Enrolling" } else { "Connecting" });
    watch(&version, code.as_deref(), before.as_deref(), options.wait, report)
}

/// The relay keys this PC already trusts.
pub fn existing_pins() -> Vec<String> {
    read_checked(&data_dir().join("relay-pins.txt"))
        .ok()
        .flatten()
        .map(|text| text.lines().map(str::trim).filter(|line| !line.is_empty()).map(str::to_owned).collect())
        .unwrap_or_default()
}

/// Which machine this PC is for its relay.
fn machine_id() -> Option<String> {
    let text = read_checked(&data_dir().join("machine.txt")).ok()??;
    text.lines().next().map(str::to_owned)
}

/// Follows the service's status until it's connected (and enrolled, when
/// a code was given), it fails for good, or `wait` runs out. `before` is the
/// machine this PC was: another one is new, also if it's connected already by
/// the time this looks.
fn watch(
    version: &str,
    code: Option<&str>,
    before: Option<&str>,
    wait: Duration,
    report: &Report,
) -> Result<(), String> {
    let enrolling = code.is_some();
    let deadline = Instant::now() + wait;
    let mut last = String::new();
    while Instant::now() < deadline {
        if let Some(status) = service_status().filter(|status| status.version == version)
            && status.state != last
        {
            last = status.state.clone();
            match status.state.as_str() {
                "enrolled" | "connected" if enrolling && before != Some(&status.detail) => {
                    report.ok("Enrolled. The machine is in your dashboard: open it there to check its key.");
                    return Ok(());
                }
                "connected" if code.is_some_and(setup_contents::is_key) => {
                    report.ok("Connected to the relay. This PC is in that fleet already, and stays in it.");
                    return Ok(());
                }
                "connected" if !enrolling => {
                    report.ok("Connected to the relay");
                    return Ok(());
                }
                "rejected" | "pin_mismatch" | "misconfigured" => return Err(describe(&status)),
                "not_enrolled" if !enrolling => {
                    report.warn("The machine isn't enrolled: run hawk-setup again with --code from the dashboard");
                    return Ok(());
                }
                _ => report.detail(describe(&status)),
            }
        }
        std::thread::sleep(Duration::from_millis(400));
    }
    report.warn(format!(
        "Still {} after {}s. The service keeps trying; its log is {}",
        if last.is_empty() { "starting".to_owned() } else { describe(&service_status().unwrap_or_default()) },
        wait.as_secs(),
        data_dir().join("hawk-agent.log").display()
    ));
    Ok(())
}

/// Removes the `.old` copies once this process (which may be one of them)
/// has exited.
fn clean_leftovers_soon() {
    let target = install_dir();
    let mut script = String::from("ping -n 4 127.0.0.1 >nul");
    for name in PROGRAM_FILES {
        script.push_str(&format!(" & del /f /q \"{}\" >nul 2>nul", target.join(format!("{name}.old*")).display()));
    }
    windows::run_script_detached(&script);
}

// ---- update ---------------------------------------------------------------------

pub enum UpdateOutcome {
    UpToDate,
    Available(String),
    Updated,
}

pub fn installed_version() -> Option<String> {
    if let Some(installed) = installed() {
        return Some(installed.version);
    }
    let output = Command::new(install_dir().join("hawk-agent.exe")).arg("--version").output().ok()?;
    String::from_utf8_lossy(&output.stdout).split_whitespace().nth(1).map(str::to_owned)
}

pub fn update(check_only: bool, overrides: &Overrides, report: &Report) -> Result<UpdateOutcome, String> {
    if !windows::is_admin() {
        return Err("run hawk-setup as an administrator".into());
    }
    let current = installed_version().ok_or("the machine isn't installed")?;
    let _lock = UpdateLock::take()?;
    let config = read_config()?;
    let source = agent_config::update_settings(&config).source(overrides)?;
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

    // An install from before the folder was locked down properly gets it
    // now; with the service still running if it can't be.
    secure_data_dir(report)?;
    let staging = staging()?;
    let unpacked = stage_files(&Staged::Release(release), &staging, report)?;
    report.step(format!("Updating {current} to {available}"));
    let runs_again = RunsAgain;
    stop_service(report)?;
    if let Err(error) = swap_in(&unpacked, report) {
        let _ = roll_back(report);
        return Err(error);
    }
    let _ = fs::remove_file(data_dir().join("status.json"));
    if let Err(error) = start_service().and_then(|()| healthy(&available)) {
        report.warn(format!("The new version didn't come up: {error}"));
        let _ = stop_service(report);
        roll_back(report)?;
        start_service()?;
        return Err(format!("update to {available} failed and was rolled back"));
    }
    drop(runs_again);
    save_installed(&available)?;
    register_uninstall(&available)?;
    clean_leftovers_soon();
    report.ok(format!("Updated to {available}"));
    Ok(UpdateOutcome::Updated)
}

/// The new service is up: it wrote its status as the new version and is
/// still running a little later. Whether the relay is reachable right now
/// isn't the update's doing, so that doesn't count against it.
fn healthy(version: &str) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(90);
    while Instant::now() < deadline {
        if service_status().is_some_and(|status| status.version == version) {
            std::thread::sleep(Duration::from_secs(5));
            return match service_state() {
                Some(ServiceState::Running) => Ok(()),
                state => Err(format!("the service stopped ({state:?})")),
            };
        }
        if matches!(service_state(), Some(ServiceState::Stopped) | None) {
            return Err("the service exited".into());
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    Err("the service didn't report in within 90s".into())
}

/// One update at a time: the service's own and one run by hand could
/// otherwise race. A lock older than half an hour is a crashed run's.
struct UpdateLock(PathBuf);

impl UpdateLock {
    fn take() -> Result<Self, String> {
        let path = install_dir().join("update.lock");
        if let Ok(metadata) = fs::metadata(&path)
            && metadata.modified().is_ok_and(|at| at.elapsed().unwrap_or_default() > Duration::from_secs(30 * 60))
        {
            let _ = fs::remove_file(&path);
        }
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|_| "another update is already running".to_owned())?;
        Ok(Self(path))
    }
}

impl Drop for UpdateLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

// ---- uninstall --------------------------------------------------------------------

pub fn uninstall(keep_data: bool, report: &Report) -> Result<(), String> {
    if !windows::is_admin() {
        return Err("run hawk-setup as an administrator".into());
    }
    report.step("Removing the agent");
    delete_service(report)?;
    if !keep_data {
        let service = install_dir().join("hawk-agent.exe");
        if service.exists() {
            report.detail("Deleting the machine key and enrollment");
            let status = Command::new(&service).arg("--remove-identity").status();
            if !status.is_ok_and(|status| status.success()) {
                report.warn("Couldn't delete the machine key; remove the machine in the dashboard too");
            }
        }
        let data = data_dir();
        if data.exists() {
            fs::remove_dir_all(&data).map_err(|error| format!("{}: {error}", data.display()))?;
            report.detail(format!("Removed {}", data.display()));
        }
    }
    restore_software_sas(report);
    unregister_uninstall();
    remove_program_files(report)?;
    report.ok(if keep_data {
        "Removed. Settings and the machine key were kept for a reinstall."
    } else {
        "Removed. Remove the machine in the dashboard too, if you haven't."
    });
    Ok(())
}

/// Deletes the agent's folder, and Program Files\Hawk once it's empty. When this
/// hawk-setup.exe is the one in there, what's left goes once it has exited.
fn remove_program_files(report: &Report) -> Result<(), String> {
    let target = install_dir();
    if !target.exists() {
        return Ok(());
    }
    let running_from_there = std::env::current_exe().is_ok_and(|exe| exe.starts_with(&target));
    let parent = hawk_dir();
    if running_from_there {
        let script =
            format!("ping -n 4 127.0.0.1 >nul & rmdir /s /q \"{}\" & rmdir \"{}\"", target.display(), parent.display());
        windows::run_script_detached(&script);
    } else {
        fs::remove_dir_all(&target).map_err(|error| {
            format!("{}: {error}. Close hawk-setup's window if it's open, then run this again", target.display())
        })?;
        let _ = fs::remove_dir(&parent);
    }
    report.detail(format!("Removed {}", target.display()));
    Ok(())
}

// ---- status -------------------------------------------------------------------------

#[derive(Debug, Serialize)]
pub struct Summary {
    pub installed: bool,
    pub version: Option<String>,
    pub service: Option<String>,
    pub status: Option<ServiceStatus>,
    /// Whether the settings below could be read: that takes an administrator.
    pub settings_read: bool,
    pub relay: Option<String>,
    /// As the PC's own config has them.
    pub settings: Said,
    /// What its fleets decide of them, which counts instead.
    pub by_fleet: BTreeMap<String, ByFleet>,
}

/// A setting a fleet decides, as the agent keeps it (by_fleets in
/// agent/windows/service/config.hpp).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ByFleet {
    pub value: String,
    /// The fleet's name.
    pub by: String,
    /// It lets people do more, and only counts while this PC takes that from afar.
    pub looser: bool,
}

impl Summary {
    /// What the PC goes by, a line for each.
    pub fn allows(&self) -> Vec<String> {
        let said = self.by_fleet.iter().map(|(key, said)| (key.clone(), said.value.clone()));
        let now = self.settings.clone().into_iter().chain(said).collect();
        let by = self.by_fleet.iter().map(|(key, said)| (key.clone(), said.by.clone())).collect();
        recommended::in_lines(&now, &by)
    }
}

fn by_fleet() -> BTreeMap<String, ByFleet> {
    let said = fs::read_to_string(data_dir().join("by-fleet.json")).ok();
    said.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

pub fn summary() -> Summary {
    let config = fs::read_to_string(config_path()).ok().and_then(|text| agent_config::parse(&text).ok());
    Summary {
        installed: install_dir().join("hawk-agent.exe").exists(),
        version: installed_version(),
        service: service_state().map(|state| format!("{state:?}").to_lowercase()),
        status: service_status(),
        settings_read: config.is_some(),
        relay: config.as_ref().and_then(agent_config::relay_url),
        settings: config.as_ref().map(agent_config::chosen).unwrap_or_default(),
        by_fleet: by_fleet(),
    }
}

// ---- what waits here -----------------------------------------------------------------

/// What's new in this PC's fleet and doesn't count yet.
pub fn waiting() -> Result<Vec<Waiting>, String> {
    let Some(notes) = read_checked(&data_dir().join("access.json"))? else { return Ok(Vec::new()) };
    let config = read_config()?;
    let accept = agent_config::access(&config) == "accept";
    waiting::read(&notes, accept, agent_config::wait_hours(&config), crate::setup_file::now())
}

/// Lets it count from now on, up to this change: the last one that was shown.
/// The agent sees it within a second, or once it runs.
pub fn accept(number: u64) -> Result<(), String> {
    write_atomically(&data_dir().join("accepted"), &number.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs an elevated prompt: `cargo test -p hawk-setup -- --ignored`.
    /// A folder and file that give another account full control, as one
    /// made by hand or an older Hawk would, end up SYSTEM's and the
    /// administrators' alone.
    #[test]
    #[ignore]
    fn lock_down_leaves_only_system_and_administrators() {
        let dir = std::env::temp_dir().join(format!("hawk-lock-test-{}", std::process::id()));
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::write(dir.join("a.txt"), "x").unwrap();
        fs::write(dir.join("sub").join("b.txt"), "y").unwrap();
        // Everyone (S-1-1-0) on the folder, and a file of its own.
        icacls(&dir, &["/grant", "*S-1-1-0:(OI)(CI)F"]).unwrap();
        icacls(&dir.join("a.txt"), &["/inheritance:r", "/grant", "*S-1-1-0:F"]).unwrap();

        lock_down(&dir, false).unwrap();
        lock_down(&dir, true).unwrap();

        for path in [dir.clone(), dir.join("a.txt"), dir.join("sub"), dir.join("sub").join("b.txt")] {
            let file = windows::open_unfollowed(&path, false).unwrap();
            assert_eq!(windows::other_trustees(&file).unwrap(), Vec::<String>::new(), "{}", path.display());
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Services get Ctrl+Alt+Del and nothing more: a policy that already
    /// allows it is left as it is, and ease of access apps keep theirs.
    #[test]
    fn sas_policy_changes_as_little_as_it_can() {
        assert_eq!(sas_policy_needed(None), Some(1));
        assert_eq!(sas_policy_needed(Some(0)), Some(1));
        assert_eq!(sas_policy_needed(Some(1)), None);
        assert_eq!(sas_policy_needed(Some(2)), Some(3));
        assert_eq!(sas_policy_needed(Some(3)), None);
    }

    /// Uninstalling undoes hawk-setup's change, and only while it's still
    /// there to undo.
    #[test]
    fn sas_policy_is_put_back_unless_changed_since() {
        assert_eq!(sas_policy_restore(None, Some(1)), SasRestore::Remove);
        assert_eq!(sas_policy_restore(Some(0), Some(1)), SasRestore::Set(0));
        assert_eq!(sas_policy_restore(Some(2), Some(3)), SasRestore::Set(2));
        // Someone set it since: theirs stays.
        assert_eq!(sas_policy_restore(None, Some(3)), SasRestore::Leave);
        assert_eq!(sas_policy_restore(None, None), SasRestore::Leave);
        assert_eq!(sas_policy_restore(Some(2), Some(1)), SasRestore::Leave);
        // hawk-setup never changes a policy that already allowed services.
        assert_eq!(sas_policy_restore(Some(1), Some(1)), SasRestore::Leave);
        // A value Windows doesn't define is treated as "none" and put back.
        assert_eq!(sas_policy_needed(Some(7)), Some(1));
        assert_eq!(sas_policy_restore(Some(7), Some(1)), SasRestore::Set(7));
        assert_eq!(sas_policy_restore(Some(7), Some(3)), SasRestore::Leave);
    }

    /// A scratch key under HKCU standing in for HKLM, removed on drop.
    struct ScratchKey(String);

    impl ScratchKey {
        fn new(name: &str) -> Self {
            let path = format!(r"Software\HawkSetupTest-{}-{name}", std::process::id());
            let _ = Self::hkcu().delete_subkey_all(&path);
            Self(path)
        }

        fn hkcu() -> winreg::RegKey {
            winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        }

        fn root(&self) -> winreg::RegKey {
            Self::hkcu().create_subkey(&self.0).unwrap().0
        }
    }

    impl Drop for ScratchKey {
        fn drop(&mut self) {
            let _ = Self::hkcu().delete_subkey_all(&self.0);
        }
    }

    const TEST_POLICY: &str = "Policy";
    const TEST_UNINSTALL: &str = "Uninstall";

    fn policy_of(root: &winreg::RegKey) -> Option<u32> {
        read_sas_policy(&root.open_subkey(TEST_POLICY).unwrap())
    }

    fn before_of(root: &winreg::RegKey) -> Option<String> {
        root.open_subkey(TEST_UNINSTALL).ok()?.get_value::<String, _>(SAS_BEFORE_VALUE).ok()
    }

    /// Installing twice keeps the original that the first install saved,
    /// and uninstalling then puts that original back.
    #[test]
    fn sas_policy_install_twice_keeps_the_original() {
        let scratch = ScratchKey::new("twice");
        let root = scratch.root();
        root.create_subkey(TEST_POLICY).unwrap().0.set_value(SAS_POLICY_VALUE, &0u32).unwrap();
        assert_eq!(allow_software_sas_at(&root, TEST_POLICY, TEST_UNINSTALL), Ok(Some(1)));
        assert_eq!(before_of(&root).as_deref(), Some("0"));
        assert_eq!(allow_software_sas_at(&root, TEST_POLICY, TEST_UNINSTALL), Ok(None));
        assert_eq!(before_of(&root).as_deref(), Some("0"), "the second install overwrote the original");
        assert_eq!(policy_of(&root), Some(1));
        assert!(matches!(restore_software_sas_at(&root, TEST_POLICY, TEST_UNINSTALL), Some(Ok(()))));
        assert_eq!(policy_of(&root), Some(0));
    }

    /// Unset before: set to 1, removed again on uninstall. 2 becomes 3 and
    /// back. Already 1 or 3: untouched, nothing recorded, nothing restored.
    #[test]
    fn sas_policy_round_trips_through_the_registry() {
        let scratch = ScratchKey::new("round");
        let root = scratch.root();
        assert_eq!(allow_software_sas_at(&root, TEST_POLICY, TEST_UNINSTALL), Ok(Some(1)));
        assert_eq!(before_of(&root).as_deref(), Some(""));
        assert!(matches!(restore_software_sas_at(&root, TEST_POLICY, TEST_UNINSTALL), Some(Ok(()))));
        assert_eq!(policy_of(&root), None);

        let scratch = ScratchKey::new("two");
        let root = scratch.root();
        root.create_subkey(TEST_POLICY).unwrap().0.set_value(SAS_POLICY_VALUE, &2u32).unwrap();
        assert_eq!(allow_software_sas_at(&root, TEST_POLICY, TEST_UNINSTALL), Ok(Some(3)));
        assert!(matches!(restore_software_sas_at(&root, TEST_POLICY, TEST_UNINSTALL), Some(Ok(()))));
        assert_eq!(policy_of(&root), Some(2));

        for already in [1u32, 3] {
            let scratch = ScratchKey::new(&format!("already{already}"));
            let root = scratch.root();
            root.create_subkey(TEST_POLICY).unwrap().0.set_value(SAS_POLICY_VALUE, &already).unwrap();
            assert_eq!(allow_software_sas_at(&root, TEST_POLICY, TEST_UNINSTALL), Ok(None));
            assert_eq!(before_of(&root), None);
            assert!(restore_software_sas_at(&root, TEST_POLICY, TEST_UNINSTALL).is_none());
            assert_eq!(policy_of(&root), Some(already));
        }
    }

    /// A policy that isn't a DWORD reads as unset: hawk-setup replaces it
    /// with a DWORD 1, and uninstalling removes it (the original string
    /// isn't kept, which Windows ignored anyway).
    #[test]
    fn sas_policy_of_the_wrong_type_reads_as_unset() {
        let scratch = ScratchKey::new("sz");
        let root = scratch.root();
        root.create_subkey(TEST_POLICY).unwrap().0.set_value(SAS_POLICY_VALUE, &"1").unwrap();
        assert_eq!(policy_of(&root), None);
        assert_eq!(allow_software_sas_at(&root, TEST_POLICY, TEST_UNINSTALL), Ok(Some(1)));
        assert_eq!(before_of(&root).as_deref(), Some(""));
        assert_eq!(policy_of(&root), Some(1));
        assert!(matches!(restore_software_sas_at(&root, TEST_POLICY, TEST_UNINSTALL), Some(Ok(()))));
        assert!(root.open_subkey(TEST_POLICY).unwrap().get_raw_value(SAS_POLICY_VALUE).is_err());

        // 7 isn't a value Windows defines: replaced, and put back.
        let scratch = ScratchKey::new("seven");
        let root = scratch.root();
        root.create_subkey(TEST_POLICY).unwrap().0.set_value(SAS_POLICY_VALUE, &7u32).unwrap();
        assert_eq!(allow_software_sas_at(&root, TEST_POLICY, TEST_UNINSTALL), Ok(Some(1)));
        assert!(matches!(restore_software_sas_at(&root, TEST_POLICY, TEST_UNINSTALL), Some(Ok(()))));
        assert_eq!(policy_of(&root), Some(7));
    }

    /// Uninstalling with no record of the original, or one it can't read,
    /// leaves the policy alone.
    #[test]
    fn sas_policy_without_a_usable_record_is_left_alone() {
        let scratch = ScratchKey::new("missing");
        let root = scratch.root();
        root.create_subkey(TEST_POLICY).unwrap().0.set_value(SAS_POLICY_VALUE, &1u32).unwrap();
        assert!(restore_software_sas_at(&root, TEST_POLICY, TEST_UNINSTALL).is_none());
        root.create_subkey(TEST_UNINSTALL).unwrap();
        assert!(restore_software_sas_at(&root, TEST_POLICY, TEST_UNINSTALL).is_none());
        let (uninstall, _) = root.create_subkey(TEST_UNINSTALL).unwrap();
        for corrupt in ["abc", "-1", "1 "] {
            uninstall.set_value(SAS_BEFORE_VALUE, &corrupt).unwrap();
            assert!(restore_software_sas_at(&root, TEST_POLICY, TEST_UNINSTALL).is_none(), "{corrupt:?}");
        }
        // A DWORD where a string was written.
        uninstall.set_value(SAS_BEFORE_VALUE, &0u32).unwrap();
        assert!(restore_software_sas_at(&root, TEST_POLICY, TEST_UNINSTALL).is_none());
        assert_eq!(policy_of(&root), Some(1));
        // And no policy key at all.
        uninstall.set_value(SAS_BEFORE_VALUE, &"").unwrap();
        root.delete_subkey_all(TEST_POLICY).unwrap();
        assert!(restore_software_sas_at(&root, TEST_POLICY, TEST_UNINSTALL).is_none());
    }

    /// hawk-setup's window may be open from before the last update, and the
    /// next one needs the name that program was given.
    #[test]
    fn a_program_that_runs_makes_way() {
        let dir = std::env::temp_dir().join(format!("hawk-way-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let old = dir.join("hawk-setup.exe.old");
        let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32");
        fs::copy(system.join("PING.EXE"), dir.join("ping.exe")).unwrap();
        let mut running =
            Command::new(dir.join("ping.exe")).args(["-n", "60", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        fs::rename(dir.join("ping.exe"), &old).unwrap();

        assert!(fs::remove_file(&old).is_err(), "it runs, so it can't be deleted");
        free_name(&old).unwrap();
        assert!(!old.exists() && dir.join("hawk-setup.exe.old.1").exists());
        fs::write(&old, "x").unwrap();
        free_name(&old).unwrap();
        assert!(!old.exists() && !dir.join("hawk-setup.exe.old.2").exists());

        running.kill().unwrap();
        running.wait().unwrap();
        fs::remove_dir_all(&dir).unwrap();
    }

    /// The scripts that clean up after this process quote paths with
    /// spaces, as C:\Program Files is; they have to reach cmd as written.
    #[test]
    fn detached_scripts_handle_quoted_paths() {
        let dir = std::env::temp_dir().join(format!("hawk script test {}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("hawk-setup.exe.old");
        fs::write(&file, "x").unwrap();
        windows::run_script_detached(&format!("del /f /q \"{}\" & rmdir \"{}\"", file.display(), dir.display()));
        let deadline = Instant::now() + Duration::from_secs(10);
        while dir.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(!dir.exists(), "{} is still there", dir.display());
    }
}