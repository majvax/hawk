//! Newer versions of Hawk, for the service. `hawk-setup`, beside this program,
//! looks for them, checks that a release is signed, puts it in place and takes it
//! back if it doesn't come up. All that's done here is to ask it: on a timer, and
//! when somebody who may says so from afar.
//!
//! As in agent/windows/service/updater.cpp: change them together.

use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};
use std::time::Duration;

use tokio::process::Command;
use tokio::sync::watch;
use tokio::time::{Instant, sleep_until, timeout};

use crate::config::{NewVersions, Updates};

/// For the network to come up after the computer started, and for one that was
/// just updated to settle.
const FIRST_LOOK: Duration = Duration::from_secs(3 * 60);
/// Longer than looking ever takes.
const PATIENCE: Duration = Duration::from_secs(5 * 60);
/// What hawk-setup ends with when there's a newer release.
const THERE_IS_ONE: i32 = 10;
/// What the relay takes of a version.
const MOST_VERSION: usize = 32;
/// The update's own service, as it stops this one. Its log is
/// `journalctl -u hawk-agent-update`.
const UNIT: &str = "hawk-agent-update";

pub struct Updater {
    config: watch::Sender<Updates>,
    /// The version that waits for somebody to say so.
    pub available: watch::Receiver<Option<String>>,
}

impl Updater {
    pub fn start(config: Updates) -> Self {
        let (config, goes_by) = watch::channel(config);
        let (found, available) = watch::channel(None);
        tokio::spawn(look(goes_by, found));
        Self { config, available }
    }

    /// What it goes by from now on.
    pub fn follow(&self, config: Updates) {
        self.config.send_if_modified(|now| std::mem::replace(now, config) != config);
    }
}

async fn look(mut config: watch::Receiver<Updates>, found: watch::Sender<Option<String>>) {
    let mut next = Instant::now() + first_look();
    loop {
        let Updates { new_versions, every } = *config.borrow_and_update();
        if new_versions == NewVersions::Off {
            found.send_if_modified(|found| found.take().is_some());
        }
        tokio::select! {
            changed = config.changed() => match changed {
                Ok(()) => continue,
                Err(_) => return,
            },
            () = sleep_until(next), if new_versions != NewVersions::Off => {}
        }
        match newer().await {
            Err(why) => tracing::warn!("couldn't look for a new version of Hawk: {why}"),
            Ok(Some(version)) if new_versions == NewVersions::Install => {
                tracing::info!("Hawk {version} is out: installing it");
                install().await;
            }
            Ok(version) => {
                if let Some(version) = version.as_ref().filter(|_| *found.borrow() != version) {
                    tracing::info!("Hawk {version} is out, and waits for somebody to install it");
                }
                found.send_if_modified(|found| std::mem::replace(found, version.clone()) != version);
            }
        }
        next = Instant::now() + every;
    }
}

fn first_look() -> Duration {
    // For the tests, which can't wait that long.
    let told = std::env::var("HAWK_TEST_FIRST_LOOK").ok().filter(|_| cfg!(debug_assertions));
    told.and_then(|seconds| seconds.parse().ok()).map_or(FIRST_LOOK, Duration::from_secs)
}

/// Once this program is replaced its name says so, but not its folder's.
fn hawk_setup() -> Result<PathBuf, String> {
    let program = std::env::current_exe().map_err(|error| error.to_string())?;
    let setup = program.parent().unwrap_or(Path::new("/")).join("hawk-setup");
    if setup.is_file() { Ok(setup) } else { Err(format!("{} isn't there. Install the agent with hawk-setup", setup.display())) }
}

/// The newer version there is, if any.
async fn newer() -> Result<Option<String>, String> {
    let mut asking = Command::new(hawk_setup()?);
    asking.args(["update", "agent", "--check", "--quiet"]).stdin(Stdio::null()).kill_on_drop(true);
    let answer = timeout(PATIENCE, asking.output()).await.map_err(|_| "hawk-setup didn't finish")?;
    read(&answer.map_err(|error| format!("hawk-setup: {error}"))?)
}

fn read(answer: &Output) -> Result<Option<String>, String> {
    let first = |text: &[u8]| String::from_utf8_lossy(text).lines().next().unwrap_or_default().trim().to_owned();
    match answer.status.code() {
        Some(0) => Ok(None),
        Some(THERE_IS_ONE) => {
            let version: String = first(&answer.stdout).chars().take(MOST_VERSION).collect();
            if version.is_empty() { Err("hawk-setup didn't say which".to_owned()) } else { Ok(Some(version)) }
        }
        _ => Err(first(&answer.stderr)),
    }
}

/// Has hawk-setup install what's newest, which ends this program shortly after.
/// It checks the release's signature whoever asked.
pub async fn install() {
    let start = async {
        let setup = hawk_setup()?;
        let mut order = Command::new("systemd-run");
        order.args(["--quiet", "--collect", &format!("--unit={UNIT}"), "--"]).arg(setup).args(["update", "agent"]);
        let done = order.stdin(Stdio::null()).output().await.map_err(|error| format!("systemd-run: {error}"))?;
        if done.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&done.stderr).trim().to_owned()) }
    };
    match start.await {
        Ok(()) => tracing::info!("the update has started; its log: journalctl -u {UNIT}"),
        Err(why) => tracing::error!("couldn't start the update: {why}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;
    use std::process::ExitStatus;

    #[test]
    fn what_hawk_setup_says() {
        let said = |code: i32, out: &str, err: &str| {
            read(&Output { status: ExitStatus::from_raw(code << 8), stdout: out.into(), stderr: err.into() })
        };
        assert_eq!(said(0, "", ""), Ok(None));
        assert_eq!(said(10, "1.2.0\nmore\n", "warning: x"), Ok(Some("1.2.0".into())));
        assert_eq!(said(10, &"9".repeat(40), "").unwrap().unwrap().len(), 32);
        assert!(said(10, "", "").is_err());
        assert_eq!(said(1, "", "error: couldn't reach the release feed\n"), Err("error: couldn't reach the release feed".into()));
        let killed = Output { status: ExitStatus::from_raw(9), stdout: "1.2.0".into(), stderr: vec![] };
        assert!(read(&killed).is_err());
    }
}
