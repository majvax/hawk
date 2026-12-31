//! The app's own updates, from the same signed feed as every other part of
//! Hawk (`updater/`). Only a copy that belongs to its user replaces itself: the
//! AppImage on Linux, and on Windows what the installer put there
//! (app/windows/installer.nsi). On Android the system does it, with what was
//! fetched and checked here (Updates.kt).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs, io};

use anyhow::{Context, Result, anyhow, bail};
use hawk_update::{Artifact, Channel, Feed, Manifest, artifact_name, download, sha256_file};

use crate::api::{AppUpdate, UpdateFeed, UpdatesBy};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Where this copy is, for what replaces it.
#[derive(Debug, PartialEq, Eq)]
enum Copy {
    /// This file is the whole app.
    AppImage(PathBuf),
    /// Put there by its installer, for this user.
    Installed,
    /// In a folder of the system's.
    Packaged,
    Unpacked,
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    Phone,
}

/// Where Android's is to be fetched to, which only the app knows.
#[cfg(target_os = "android")]
static PHONE_FOLDER: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
unsafe extern "system" fn Java_io_github_majvax_hawk_Updates_setFolder(
    env: *mut jni_sys::JNIEnv,
    _this: jni_sys::jobject,
    path: jni_sys::jbyteArray,
) {
    // SAFETY: called by the Java runtime, with an array.
    let path = unsafe { crate::listen::java::read(env, path) };
    let _ = PHONE_FOLDER.set(String::from_utf8_lossy(&path).into_owned().into());
}

fn phone_folder() -> Option<PathBuf> {
    #[cfg(target_os = "android")]
    return PHONE_FOLDER.get().cloned();
    #[cfg(not(target_os = "android"))]
    None
}

fn copy() -> Copy {
    if cfg!(target_os = "android") {
        return Copy::Phone;
    }
    copy_of(env::current_exe().unwrap_or_default().as_path(), env::var_os("APPIMAGE").map(PathBuf::from))
}

fn copy_of(program: &Path, app_image: Option<PathBuf>) -> Copy {
    if cfg!(windows) {
        let installed = program.parent().is_some_and(|folder| folder.join("uninstall.exe").is_file());
        return if installed { Copy::Installed } else { Copy::Unpacked };
    }
    match app_image {
        // It's also set for what another AppImage starts.
        Some(file) if env::var_os("APPDIR").is_some_and(|mounted| program.starts_with(mounted)) => Copy::AppImage(file),
        _ if program.starts_with("/usr") || program.starts_with("/opt") => Copy::Packaged,
        _ => Copy::Unpacked,
    }
}

pub fn updates_by() -> UpdatesBy {
    match copy() {
        Copy::AppImage(_) | Copy::Installed | Copy::Phone => UpdatesBy::Itself,
        Copy::Packaged => UpdatesBy::PackageManager,
        Copy::Unpacked => UpdatesBy::Hand,
    }
}

fn manifest(feed: &UpdateFeed) -> Result<Manifest> {
    let channel = Channel::parse(&feed.channel).with_context(|| format!("there's no channel {:?}", feed.channel))?;
    Ok(Feed::configured(&feed.url, &feed.public_key, channel)?.fetch()?)
}

pub fn find(feed: &UpdateFeed) -> Result<Option<AppUpdate>> {
    let manifest = manifest(feed)?;
    if manifest.is_newer_than(VERSION)? {
        return Ok(Some(AppUpdate { version: manifest.version, notes: manifest.notes_url }));
    }
    // What's left of the one that's running now.
    if let Ok((folder, name)) = place(&copy()) {
        let _ = fs::remove_file(folder.join(name));
    }
    Ok(None)
}

/// Where an update waits until the app is closed: on the same disk as the
/// AppImage, so that it takes its place at once.
fn place(copy: &Copy) -> Result<(PathBuf, String)> {
    match copy {
        Copy::AppImage(file) => {
            let folder = file.parent().context("the AppImage is in no folder")?;
            let name = file.file_name().and_then(|name| name.to_str()).context("the AppImage has an odd name")?;
            Ok((folder.to_owned(), format!(".{name}.new")))
        }
        Copy::Installed => {
            let folder = env::var_os("LOCALAPPDATA").context("Windows doesn't say where to keep it")?;
            Ok((PathBuf::from(folder).join("Hawk").join("update"), "hawk-app-setup.exe".into()))
        }
        // As Updates.kt has it.
        Copy::Phone => Ok((phone_folder().context("Android doesn't say where to keep it")?, "hawk.apk".into())),
        Copy::Packaged => bail!("this copy came from your package manager: update it there"),
        Copy::Unpacked => bail!("this copy was unpacked by hand: get the new one from the release"),
    }
}

/// Fetches the newest release, which has to be `version`: what was agreed to.
pub fn fetch(feed: &UpdateFeed, version: &str) -> Result<()> {
    let manifest = manifest(feed)?;
    if manifest.version != version || !manifest.is_newer_than(VERSION)? {
        bail!("{} is out now: look again", manifest.version);
    }
    let (folder, name) = place(&copy())?;
    keep(manifest.artifact(&artifact_name("app"))?, &folder, &name)
}

fn keep(artifact: &Artifact, folder: &Path, name: &str) -> Result<()> {
    let file = folder.join(name);
    let there = sha256_file(&file).is_ok_and(|digest| digest.eq_ignore_ascii_case(&artifact.sha256));
    if !there {
        download(artifact, folder, name).map_err(|error| match error {
            hawk_update::Error::Io(error) => anyhow!("can't write in {}: {error}", folder.display()),
            error => error.into(),
        })?;
    }
    Ok(())
}

/// Puts what was fetched in place. The app has to be closed right after, and
/// comes back by itself if it's to `restart`.
pub fn install(restart: bool) -> Result<()> {
    let copy = copy();
    if copy == Copy::Phone {
        bail!("Android installs it, not this");
    }
    let (folder, name) = place(&copy)?;
    let fetched = folder.join(name);
    if let Copy::AppImage(file) = copy {
        replace(&fetched, &file)?;
        if restart {
            let mut next = Command::new(&file);
            // This one's, which is about to be gone.
            for name in ["APPDIR", "APPIMAGE", "ARGV0", "OWD"] {
                next.env_remove(name);
            }
            #[cfg(target_os = "linux")]
            leave_behind(&mut next);
            next.spawn().with_context(|| format!("starting {}", file.display()))?;
        }
        return Ok(());
    }
    // It waits for the app to be gone.
    let mut setup = Command::new(&fetched);
    setup.arg("/S");
    if restart {
        setup.arg("/RESTART");
    }
    setup.spawn().context("starting the installer")?;
    Ok(())
}

/// This one's open files, by the time `next` starts. What has the AppImage
/// mounted goes when nobody has the other end of its pipe any more.
#[cfg(target_os = "linux")]
fn leave_behind(next: &mut Command) {
    use std::os::unix::process::CommandExt;
    let close = || {
        // SAFETY: a system call with plain numbers. An old kernel hasn't got
        // it, and then they stay open.
        unsafe { libc::syscall(libc::SYS_close_range, 3, libc::c_uint::MAX, libc::CLOSE_RANGE_CLOEXEC) };
        Ok(())
    };
    // SAFETY: it does nothing but that call, which is fine after a fork.
    unsafe { next.pre_exec(close) };
}

/// The one that's running goes on with the file it has open.
fn replace(new: &Path, old: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(old).map_or(0o755, |file| file.permissions().mode() | 0o100);
        fs::set_permissions(new, fs::Permissions::from_mode(mode))?;
    }
    fs::rename(new, old)
}

/// In the browser.
pub fn open_link(link: &str) -> Result<()> {
    if !link.starts_with("https://") || link.chars().any(|c| c.is_whitespace() || c.is_control() || c == '"') {
        bail!("that isn't a link to open");
    }
    let mut command = if cfg!(windows) {
        let mut command = Command::new("rundll32.exe");
        command.arg("url.dll,FileProtocolHandler");
        command
    } else {
        Command::new("xdg-open")
    };
    command.arg(link).spawn().map(drop).with_context(|| format!("opening {link}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let folder = env::temp_dir().join(format!("hawk-app-update-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    #[cfg(unix)]
    fn only_its_users_own_copy_replaces_itself() {
        assert_eq!(copy_of(Path::new("/usr/lib/hawk-app/hawk"), None), Copy::Packaged);
        assert_eq!(copy_of(Path::new("/home/kim/hawk/hawk"), None), Copy::Unpacked);
        // Started from a terminal that's an AppImage itself.
        let another = Some(PathBuf::from("/home/kim/Terminal.AppImage"));
        assert_eq!(copy_of(Path::new("/home/kim/hawk/hawk"), another), Copy::Unpacked);
        assert!(place(&Copy::Packaged).unwrap_err().to_string().contains("package manager"));
        assert!(place(&Copy::Unpacked).is_err());
        let (folder, name) = place(&Copy::AppImage("/home/kim/Hawk.AppImage".into())).unwrap();
        assert_eq!((folder.to_str(), name.as_str()), (Some("/home/kim"), ".Hawk.AppImage.new"));
    }

    #[test]
    #[cfg(unix)]
    fn an_app_image_is_replaced_while_it_runs() {
        use std::io::Read;
        use std::os::unix::fs::PermissionsExt;
        let folder = folder("replace");
        let (old, new) = (folder.join("Hawk.AppImage"), folder.join(".Hawk.AppImage.new"));
        fs::write(&old, "old").unwrap();
        fs::set_permissions(&old, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(&new, "new").unwrap();
        let mut running = fs::File::open(&old).unwrap();
        replace(&new, &old).unwrap();
        assert_eq!(fs::read_to_string(&old).unwrap(), "new");
        assert_eq!(fs::metadata(&old).unwrap().permissions().mode() & 0o777, 0o700);
        assert!(!new.exists());
        let mut still = String::new();
        running.read_to_string(&mut still).unwrap();
        assert_eq!(still, "old");
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn the_next_one_has_none_of_its_files() {
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
        let file = fs::File::open("/dev/null").unwrap();
        // SAFETY: a new descriptor of our own, which others may inherit.
        let open = unsafe { OwnedFd::from_raw_fd(libc::dup(file.as_raw_fd())) };
        let test = format!("test -e /proc/self/fd/{}", open.as_raw_fd());
        let mut next = Command::new("sh");
        next.args(["-c", &test]);
        assert!(next.status().unwrap().success(), "it would have been");
        leave_behind(&mut next);
        assert!(!next.status().unwrap().success());
    }

    #[test]
    fn whats_there_already_isnt_fetched_again() {
        let folder = folder("keep");
        fs::write(folder.join("new"), "hello").unwrap();
        let sha256 = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824".to_owned();
        let mut artifact = Artifact { url: "https://localhost:1/none".into(), sha256, size: 5 };
        keep(&artifact, &folder, "new").unwrap();
        // Another release's is.
        artifact.sha256 = "00".repeat(32);
        assert!(keep(&artifact, &folder, "new").unwrap_err().to_string().contains("couldn't reach"));
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn only_links_are_opened() {
        for odd in ["file:///etc/passwd", "http://example.com", "https://example.com/\" & calc", "--help", ""] {
            assert!(open_link(odd).is_err(), "{odd}");
        }
    }
}
