//! Locking, signing out, sleeping, restarting and shutting down, from afar.
//! logind does all of it, or elogind. Only for the service: as anyone else, the
//! agent would do it to the computer of whoever tries it out.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use hawk_client::may;
use hawk_client::protocol::PowerAction;
use rustix::time::{ClockId, clock_gettime};
use tokio::process::Command;
use tokio::time::timeout;

use crate::account::{Accounts, NOBODY};

/// It only has to take the order, not to carry it out.
const PATIENCE: Duration = Duration::from_secs(10);
/// How long a desktop gets to lock before the computer sleeps.
const TO_LOCK: Duration = Duration::from_secs(1);
/// Where logind says which seats there are.
const SEATS: &str = "/run/systemd/seats";
const MANAGER: [&str; 4] =
    ["call", "org.freedesktop.login1", "/org/freedesktop/login1", "org.freedesktop.login1.Manager"];

/// What this computer can, besides the rest.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Sleeps {
    pub sleep: bool,
    pub hibernate: bool,
}

/// Whether any of it can be done here.
pub fn is_there(accounts: &Accounts) -> bool {
    matches!(accounts, Accounts::Service) && Path::new(SEATS).is_dir()
}

pub fn read(asked: &[u8]) -> Option<PowerAction> {
    use PowerAction::{Hibernate, Lock, Restart, ShutDown, SignOut, Sleep};
    let &[asked] = asked else { return None };
    [Lock, SignOut, Restart, ShutDown, Sleep, Hibernate].into_iter().find(|action| *action as u8 == asked)
}

pub fn permission(action: PowerAction) -> &'static str {
    match action {
        PowerAction::Lock => may::LOCK,
        PowerAction::SignOut => may::SIGN_OUT,
        PowerAction::Restart => may::RESTART,
        PowerAction::ShutDown => may::SHUT_DOWN,
        PowerAction::Sleep | PowerAction::Hibernate => may::SLEEP,
    }
}

/// What to run for it. `session` is the one at the screen.
fn command(action: PowerAction, session: Option<&str>) -> Result<(&'static str, Vec<&str>), &'static str> {
    let verb = match action {
        PowerAction::Lock => return Ok(("loginctl", vec!["lock-session", "--", session.ok_or(NOBODY)?])),
        PowerAction::SignOut => return Ok(("loginctl", vec!["terminate-session", "--", session.ok_or(NOBODY)?])),
        PowerAction::Restart => "reboot",
        PowerAction::ShutDown => "poweroff",
        PowerAction::Sleep => "suspend",
        PowerAction::Hibernate => "hibernate",
    };
    // elogind has no systemctl. Programs that would rather it didn't aren't
    // asked: nobody may be there to answer them.
    let program = if Path::new("/run/systemd/system").is_dir() { "systemctl" } else { "loginctl" };
    Ok((program, vec!["--ignore-inhibitors", verb]))
}

async fn run(program: &str, arguments: &[&str]) -> Result<String, String> {
    let running = Command::new(program).args(arguments).stdin(Stdio::null()).kill_on_drop(true).output();
    let done = timeout(PATIENCE, running).await.map_err(|_| format!("{program} didn't answer"))?;
    let done = done.map_err(|error| format!("couldn't run {program}: {error}"))?;
    if done.status.success() {
        Ok(String::from_utf8_lossy(&done.stdout).into_owned())
    } else {
        Err(format!("{program} {}: {}", arguments.join(" "), String::from_utf8_lossy(&done.stderr).trim()))
    }
}

pub async fn sleeps(accounts: &Accounts) -> Sleeps {
    if !is_there(accounts) {
        return Sleeps::default();
    }
    let can = async |what: &str| run("busctl", &[&MANAGER[..], &[what]].concat()).await.is_ok_and(|said| said.trim() == "s \"yes\"");
    let (sleep, hibernate) = tokio::join!(can("CanSuspend"), can("CanHibernate"));
    Sleeps { sleep, hibernate }
}

pub async fn perform(action: PowerAction, accounts: &Accounts) -> Result<(), String> {
    if !is_there(accounts) {
        return Err("only the service can, where logind runs".to_owned());
    }
    let session = accounts.session();
    let (program, arguments) = command(action, session.as_deref())?;
    let done = run(program, &arguments).await.map(drop);
    let (Err(why), Some(target), "systemctl") = (&done, target(action), program) else { return done };
    // Since systemd 257, a program that blocks it stops root too, until someone
    // gives a password.
    tracing::warn!("logind won't: {why}; asking systemd itself");
    if let (PowerAction::Sleep | PowerAction::Hibernate, Some(session)) = (action, &session) {
        // Nobody else tells the desktop, then.
        let (program, arguments) = command(PowerAction::Lock, Some(session))?;
        let _ = run(program, &arguments).await;
        tokio::time::sleep(TO_LOCK).await;
    }
    run(program, &["start", "--no-block", "--job-mode=replace-irreversibly", target]).await.map(drop)
}

/// What systemd starts for it. Everything still ends in order.
fn target(action: PowerAction) -> Option<&'static str> {
    match action {
        PowerAction::Lock | PowerAction::SignOut => None,
        PowerAction::Restart => Some("reboot.target"),
        PowerAction::ShutDown => Some("poweroff.target"),
        PowerAction::Sleep => Some("suspend.target"),
        PowerAction::Hibernate => Some("hibernate.target"),
    }
}

/// For how long this computer was asleep since it started.
pub fn slept() -> Duration {
    let read = |clock| Duration::try_from(clock_gettime(clock)).unwrap_or_default();
    // In this order, or a moment between the two would count as sleep.
    let awake = read(ClockId::Monotonic);
    read(ClockId::Boottime).saturating_sub(awake)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::account::tests::me;

    #[test]
    fn an_action_is_one_byte_it_knows() {
        for (byte, action, permission_) in [
            (1, PowerAction::Lock, "power.lock"),
            (2, PowerAction::SignOut, "power.sign-out"),
            (3, PowerAction::Restart, "power.restart"),
            (4, PowerAction::ShutDown, "power.shut-down"),
            (5, PowerAction::Sleep, "power.sleep"),
            (6, PowerAction::Hibernate, "power.sleep"),
        ] {
            assert_eq!(read(&[byte]), Some(action));
            assert_eq!(permission(action), permission_);
        }
        for bad in [&[][..], &[0], &[7], &[3, 3]] {
            assert_eq!(read(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn what_is_run() {
        assert_eq!(command(PowerAction::Lock, Some("3")), Ok(("loginctl", vec!["lock-session", "--", "3"])));
        assert_eq!(command(PowerAction::SignOut, Some("c1")), Ok(("loginctl", vec!["terminate-session", "--", "c1"])));
        // Not everybody's, for want of one at the screen.
        assert_eq!(command(PowerAction::Lock, None), Err(NOBODY));
        assert_eq!(command(PowerAction::SignOut, None), Err(NOBODY));
        for (action, verb) in [(PowerAction::Restart, "reboot"), (PowerAction::ShutDown, "poweroff"), (PowerAction::Sleep, "suspend"), (PowerAction::Hibernate, "hibernate")] {
            assert_eq!(command(action, None).unwrap().1, ["--ignore-inhibitors", verb]);
        }
    }

    /// These tests run on somebody's computer, which may let them.
    #[tokio::test]
    async fn only_the_service_does_it() {
        assert!(!is_there(&me()));
        assert_eq!(sleeps(&me()).await, Sleeps::default());
        assert!(perform(PowerAction::Lock, &me()).await.unwrap_err().contains("only the service"));
    }

    #[test]
    fn being_awake_isnt_sleep() {
        let before = slept();
        std::thread::sleep(Duration::from_millis(50));
        assert!(slept().abs_diff(before) < Duration::from_millis(40));
    }
}
