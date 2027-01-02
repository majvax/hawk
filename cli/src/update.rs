//! The next version of `hawk` itself, from the same signed feed as every other
//! part of Hawk (`updater/`).

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use clap::ValueEnum;
use hawk_update::{Channel, Error, Feed, Manifest, artifact_name, copy_local, download, replace, replaced};

use crate::machines::{clean, size};

const VERSION: &str = env!("CARGO_PKG_VERSION");
/// What a release calls it, before the system and the processor.
const ARTIFACT: &str = "hawk";

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum Which {
    /// Releases
    Stable,
    /// Release candidates as well
    Beta,
}

/// `hawk update`, of itself or a machine.
#[derive(clap::Args)]
pub struct Wanted {
    /// A machine's name, or the start of it. Without one, hawk updates itself
    pub machine: Option<String>,
    /// Without asking, for a machine
    #[arg(long, requires = "machine")]
    pub yes: bool,
    /// Only say whether there's a newer hawk
    #[arg(long, conflicts_with = "machine")]
    check: bool,
    /// Which versions of hawk [default: as the one you have]
    #[arg(long, value_enum, conflicts_with = "machine")]
    channel: Option<Which>,
    /// A folder with a downloaded release, for a computer without internet
    #[arg(long, value_name = "FOLDER", conflicts_with = "machine")]
    from: Option<PathBuf>,
    /// The key that releases are signed with, in place of the one in this hawk
    #[arg(long, value_name = "KEY", conflicts_with = "machine", default_value = "")]
    public_key: String,
}

/// Where the new one waits to take its place. Windows only runs what's called
/// a program.
const NEW: &str = if cfg!(windows) { "hawk.new.exe" } else { ".hawk.new" };

/// Removes the one before this, which Windows couldn't while it ran.
pub fn tidy() {
    if cfg!(windows) && let Ok(program) = std::env::current_exe() {
        let _ = std::fs::remove_file(replaced(&program));
    }
}

/// Put there by a package manager, which is who replaces it.
fn is_packaged(program: &Path) -> bool {
    let of_the_system = ["/usr", "/opt", "/nix", "/gnu", "/snap"].iter().any(|folder| program.starts_with(folder));
    of_the_system && !program.starts_with("/usr/local")
}

fn newest(wanted: &Wanted) -> Result<Manifest, Error> {
    let channel = match wanted.channel {
        Some(Which::Stable) => Channel::Stable,
        Some(Which::Beta) => Channel::Beta,
        None => Channel::of_this_build(),
    };
    match &wanted.from {
        Some(folder) => Feed::of_a_folder(&wanted.public_key, channel)?.read(folder),
        None => Feed::configured("", &wanted.public_key, channel)?.fetch(),
    }
}

/// For the full window: the version that's out, and how to have it.
pub fn notice() -> Option<String> {
    if std::env::var("HAWK_LOOK_FOR_UPDATES").is_ok_and(|look| look == "off") {
        return None;
    }
    let manifest = Feed::configured("", "", Channel::of_this_build()).ok()?.fetch().ok()?;
    let packaged = is_packaged(&std::env::current_exe().ok()?);
    manifest.is_newer_than(VERSION).ok()?.then(|| said(&manifest.version, packaged))
}

fn said(version: &str, packaged: bool) -> String {
    let how = if packaged { "update it with your package manager" } else { "quit, and run `hawk update`" };
    format!("hawk {} is out: {how}.", clean(version))
}

/// It takes no account, and nothing of the relay.
pub fn itself(wanted: &Wanted) -> Result<ExitCode, String> {
    let manifest = newest(wanted).map_err(|error| error.to_string())?;
    let version = clean(&manifest.version);
    if !manifest.is_newer_than(VERSION).map_err(|error| error.to_string())? {
        eprintln!("You have the newest: hawk {VERSION}.");
        return Ok(ExitCode::SUCCESS);
    }
    let program = std::env::current_exe().map_err(|error| format!("it can't tell where it is itself: {error}"))?;
    let packaged = is_packaged(&program);
    if wanted.check {
        let how = if packaged { "Your package manager installs it" } else { "`hawk update` installs it" };
        eprintln!("hawk {version} is out, and you have {VERSION}. {how}.");
        if let Some(notes) = &manifest.notes_url {
            eprintln!("What's new: {}", clean(notes));
        }
        return Ok(ExitCode::SUCCESS);
    }
    if packaged {
        return Err(format!("hawk {version} is out, but {} came from your package manager: update it there", program.display()));
    }
    install(&manifest, wanted.from.as_deref(), &program)?;
    eprintln!("hawk {version} is installed.");
    Ok(ExitCode::SUCCESS)
}

/// Beside the one that's there, so that it takes its place at once; and only
/// if it runs here.
fn install(manifest: &Manifest, from: Option<&Path>, program: &Path) -> Result<(), String> {
    let folder = program.parent().ok_or("it's in no folder")?;
    let artifact = manifest.artifact(&artifact_name(ARTIFACT)).map_err(|error| error.to_string())?;
    let new = match from {
        Some(from) => copy_local(artifact, &from.join(artifact.file_name()), folder, NEW),
        None => {
            eprintln!("Getting hawk {} ({})…", clean(&manifest.version), size(artifact.size));
            download(artifact, folder, NEW)
        }
    };
    let new = new.map_err(|error| match error {
        Error::Io(error) if error.kind() == ErrorKind::PermissionDenied => {
            let how = if cfg!(windows) { "in a terminal that's an administrator's" } else { "with sudo" };
            format!("you may not write in {}: run it again {how}", folder.display())
        }
        error => error.to_string(),
    })?;
    let placed = runs(&new, &manifest.version).and_then(|()| replace(&new, program).map_err(|error| format!("{}: {error}", program.display())));
    if placed.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    placed
}

fn runs(new: &Path, version: &str) -> Result<(), String> {
    let why = |error| format!("the new one doesn't run here, so this one stays: {error}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(new, std::fs::Permissions::from_mode(0o755)).map_err(|error| why(error.to_string()))?;
    }
    let said = Command::new(new).arg("--version").output().map_err(|error| why(error.to_string()))?;
    let is = String::from_utf8_lossy(&said.stdout).trim() == format!("hawk {version}");
    if said.status.success() && is { Ok(()) } else { Err(why("it doesn't say that it's that version".into())) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whose_it_is() {
        for theirs in ["/usr/bin/hawk", "/opt/hawk/hawk", "/nix/store/x/bin/hawk"] {
            assert!(is_packaged(Path::new(theirs)), "{theirs}");
        }
        for ours in ["/home/kim/.local/bin/hawk", "/usr/local/bin/hawk", "/root/hawk"] {
            assert!(!is_packaged(Path::new(ours)), "{ours}");
        }
        assert_eq!(said("1.1.0", false), "hawk 1.1.0 is out: quit, and run `hawk update`.");
        assert!(said("1.1.0", true).contains("package manager"));
    }
}
