//! Hawk's app on Windows. Its own installer (app/windows/installer.nsi) does
//! the work: hawk-setup fetches it from the release, checks it like any other
//! artifact, and runs it silently. Once installed, the app updates itself from
//! the same feed.
//!
//! It's installed for one person, without an administrator. hawk-setup's window
//! is an administrator's, maybe not even the same person's, so from there it's
//! for whoever is at the desktop, with no more rights than they have.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, HKEY_USERS};

use crate::release::{Overrides, Staging};
use crate::report::Report;
use crate::windows::{self, DesktopUser};

const ARTIFACT: &str = "app-windows-x64";
/// The app's uninstall entry, as its installer writes it (per user).
const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Hawk";

/// Whom to act for, when that isn't simply who runs this.
fn someone_else() -> Option<DesktopUser> {
    windows::is_admin().then(DesktopUser::find).flatten()
}

fn uninstall_entry(user: Option<&DesktopUser>) -> Option<RegKey> {
    match user {
        Some(user) => RegKey::predef(HKEY_USERS).open_subkey(format!(r"{}\{UNINSTALL_KEY}", user.sid)).ok(),
        None => RegKey::predef(HKEY_CURRENT_USER).open_subkey(UNINSTALL_KEY).ok(),
    }
}

pub fn installed_version() -> Option<String> {
    uninstall_entry(someone_else().as_ref())?.get_value("DisplayVersion").ok()
}

/// Runs it silently, as `user`.
fn run(program: &Path, user: Option<&DesktopUser>) -> Result<(), String> {
    let code = match user {
        Some(user) => user.run(program, "/S")?,
        None => Command::new(program).arg("/S").status().map_err(|error| error.to_string())?.code().unwrap_or(-1),
    };
    match code {
        0 => Ok(()),
        // As installer.nsi says it.
        3 => Err("Hawk is still open: close it, then try again".into()),
        code => Err(format!("it ended with {code}")),
    }
}

pub fn install(overrides: &Overrides, report: &Report) -> Result<(), String> {
    report.step("Getting the app");
    // No channel set: the build's own, so a release candidate finds itself.
    let source = overrides.over("", "", hawk_update::Channel::of_this_build());
    let release = source.resolve(report)?;
    let user = someone_else();
    let installed = uninstall_entry(user.as_ref()).and_then(|entry| entry.get_value::<String, _>("DisplayVersion").ok());
    if let Some(current) = installed
        && !release.manifest.is_newer_than(&current).map_err(|error| error.to_string())?
    {
        report.ok(format!("The app is already installed ({current})"));
        return Ok(());
    }
    // An administrator's own temporary folder is open to every program they
    // run unelevated.
    let staging = if windows::is_admin() { crate::agent::app_staging()? } else { Staging::under(&std::env::temp_dir())? };
    let setup = release.fetch(ARTIFACT, &staging.0, report)?;
    report.step(format!("Installing the app {}", release.manifest.version));
    run(&setup, user.as_ref()).map_err(|error| format!("the app's installer failed: {error}"))?;
    report.ok("Installed. Start Hawk from the Start menu and enter your relay's address.");
    Ok(())
}

pub fn uninstall(report: &Report) -> Result<(), String> {
    let user = someone_else();
    let Some(entry) = uninstall_entry(user.as_ref()) else {
        report.ok("The app isn't installed");
        return Ok(());
    };
    // Its user can change that program, so it never runs with more rights
    // than theirs.
    if user.is_none() && windows::is_admin() {
        return Err("run this from a terminal that isn't an administrator's, or remove Hawk in Windows' settings".into());
    }
    let folder: String = entry.get_value("InstallLocation").map_err(|error| error.to_string())?;
    report.step("Removing the app");
    run(&PathBuf::from(folder).join("uninstall.exe"), user.as_ref()).map_err(|error| format!("the app's uninstaller failed: {error}"))?;
    // It goes on by itself from a copy, and waits for an app that's open.
    let until = Instant::now() + Duration::from_secs(40);
    while uninstall_entry(user.as_ref()).is_some() {
        if Instant::now() > until {
            return Err("Hawk is still open: close it, then try again".into());
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    report.ok("Removed");
    Ok(())
}
