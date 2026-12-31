//! Signing in to one of the computer's accounts with its password, for those
//! who may use any that they know the password of (`terminal.open@password`).
//! It counts for that viewer until they leave, and the password isn't kept.
//! agent/windows/service/sign_in.hpp has the messages, and does the same.
//!
//! It's `su` that checks it, as the computer itself would: with the accounts of
//! its domain, and what else its PAM asks for. This program is a static one,
//! which can't load what PAM is made of.

use std::collections::VecDeque;
use std::process::Stdio;
use std::time::Duration;

use serde::Deserialize;
use serde_json::json;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::sync::mpsc::UnboundedSender;
use tokio::time::{Instant, sleep_until, timeout};
use zeroize::Zeroizing;

use hawk_client::may;

use crate::access::Admission;
use crate::account::{Accounts, As};
use crate::hub::{Channel, Message};

/// The same on both channels, shells' and files'.
pub mod op {
    pub const SIGN_IN: u8 = 64;
    pub const SIGNED_IN: u8 = 65;
}

/// Wrong ones, by one person and by everyone, in `WINDOW`. A computer often locks
/// an account itself after ten or so, which would shut out whoever's it is.
const MAX_WRONG: usize = 5;
const MAX_WRONG_TOGETHER: usize = 10;
const WINDOW: Duration = Duration::from_secs(15 * 60);
/// PAM takes no longer one.
const MAX_PASSWORD: usize = 511;
/// A domain may be slow to answer.
const PATIENCE: Duration = Duration::from_secs(30);
/// Before saying no, whatever for: how long it took would say which accounts
/// there are. `su` waits before it does, with PAM up to 6 seconds.
const NO_SOONER: Duration = Duration::from_secs(7);
/// `su` goes by who asks: root needs no password, and is let in to all.
const NOBODYS: u32 = 65534;
/// What it ends with once it's in. A refusal is 1, and other codes are taken.
const IN: i32 = 37;

const WRONG: &str = "that name or password is wrong, or the computer doesn't let it be used this way";
const TOO_MANY: &str = "too many wrong passwords on this machine; try again in a quarter of an hour";

/// What came of one.
#[derive(Debug)]
pub struct Checked {
    pub viewer: u64,
    pub channel: Channel,
    pub person: String,
    id: String,
    pub account: As,
    pub outcome: Result<(), &'static str>,
}

impl Checked {
    pub fn reply(&self) -> Message {
        let header = json!({ "id": self.id, "account": self.account, "problem": self.outcome.err() });
        Message { op: op::SIGNED_IN, header: header.to_string().into_bytes(), data: Vec::new() }
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Header {
    id: String,
    account: Option<String>,
}

/// The wrong passwords of late, and those being checked: by whom, and when.
#[derive(Default)]
pub struct SignIns(VecDeque<(String, Instant)>);

impl SignIns {
    fn may_try(&mut self, person: &str) -> bool {
        while self.0.front().is_some_and(|(_, when)| when.elapsed() > WINDOW) {
            self.0.pop_front();
        }
        let theirs = self.0.iter().filter(|(who, _)| who == person).count();
        let may = theirs < MAX_WRONG && self.0.len() < MAX_WRONG_TOGETHER;
        if may {
            self.0.push_back((person.to_owned(), Instant::now()));
        }
        may
    }

    /// The last one was right. Those before still count: whoever knows one
    /// password could guess at another's for ever.
    pub fn was_right(&mut self, person: &str) {
        if let Some(last) = self.0.iter().rposition(|(who, _)| who == person) {
            self.0.remove(last);
        }
    }

    /// Checks what a viewer sent, and says what came of it on `tell`.
    pub fn check(
        &mut self,
        (viewer, channel): (u64, Channel),
        who: &Admission,
        accounts: &Accounts,
        message: Message,
        tell: UnboundedSender<Checked>,
    ) {
        let password = Zeroizing::new(message.data);
        let Ok(header) = serde_json::from_slice::<Header>(&message.header) else { return };
        let account = As::parse(header.account.as_deref()).unwrap_or_default();
        let mut checked =
            Checked { viewer, channel, person: who.key.clone(), id: header.id, account, outcome: Err(WRONG) };
        let any = [may::TERMINAL, may::SCRIPTS, may::FILES_SEE, may::FILES_GET, may::FILES_SEND];
        checked.outcome = match &checked.account {
            _ if !any.iter().any(|name| who.may(&format!("{name}@password"))) => {
                Err("you may not use an account of this machine with its password")
            }
            _ if matches!(accounts, Accounts::Own(_)) => Err("this machine's agent only has the account it runs as"),
            As::Named(_) if self.may_try(&who.key) => Ok(()),
            As::Named(_) => Err(TOO_MANY),
            As::User | As::System => Err("only an account by its name has a password to sign in with"),
        };
        let As::Named(name) = &checked.account else {
            let _ = tell.send(checked);
            return;
        };
        if checked.outcome.is_err() {
            let _ = tell.send(checked);
            return;
        }
        // Root's isn't tried, nor a service's.
        let found = accounts.get(&checked.account).is_ok();
        let name = name.clone();
        tokio::spawn(async move {
            let no_sooner = Instant::now() + NO_SOONER;
            let right = found && is_right(&name, &password).await;
            drop(password);
            if !right {
                checked.outcome = Err(WRONG);
                sleep_until(no_sooner).await;
            }
            let _ = tell.send(checked);
        });
    }
}

async fn is_right(name: &str, password: &[u8]) -> bool {
    let odd = |byte: &u8| matches!(byte, b'\n' | b'\r' | 0);
    if name.starts_with('-') || password.is_empty() || password.len() > MAX_PASSWORD || password.iter().any(odd) {
        return false;
    }
    match timeout(PATIENCE, ask_su(name, password)).await {
        Ok(Ok((Some(IN), _))) => true,
        Ok(Ok((_, said))) => {
            tracing::info!("{name} wasn't signed in: {said}");
            false
        }
        Ok(Err(error)) => {
            tracing::warn!("couldn't have a password checked by su: {error}");
            false
        }
        Err(_) => {
            tracing::warn!("su took too long to check {name}'s password");
            false
        }
    }
}

/// How it ended, and what it said.
async fn ask_su(name: &str, password: &[u8]) -> std::io::Result<(Option<i32>, String)> {
    let mut command = Command::new("su");
    command.args(["-c", &format!("exit {IN}"), "--", name]);
    command.env_clear().env("LC_ALL", "C").env("PATH", "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin");
    command.uid(NOBODYS).gid(NOBODYS).current_dir("/");
    command.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).kill_on_drop(true);
    let mut child = command.spawn()?;
    let mut to = child.stdin.take().expect("it's piped");
    let line = Zeroizing::new([password, b"\n"].concat());
    // It may have ended without reading any: that's said by how.
    let _ = to.write_all(&line).await;
    drop(to);
    let ended = child.wait_with_output().await?;
    let said = String::from_utf8_lossy(&ended.stderr).trim_start_matches("Password:").trim().replace('\n', "; ");
    Ok((ended.status.code(), said))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access::tests::admission;
    use tokio::sync::mpsc::unbounded_channel;

    fn asked(account: &str, password: &str) -> Message {
        let header = json!({ "id": "a", "account": account }).to_string().into_bytes();
        Message { op: op::SIGN_IN, header, data: password.into() }
    }

    #[tokio::test(start_paused = true)]
    async fn wrong_passwords_run_out() {
        let mut all = SignIns::default();
        assert!((0..MAX_WRONG).all(|_| all.may_try("kim")));
        assert!(!all.may_try("kim"));
        // The right one gives back its own turn, and none of those before.
        all.was_right("kim");
        assert!(all.may_try("kim") && !all.may_try("kim"));
        assert!((0..MAX_WRONG_TOGETHER - MAX_WRONG).all(|_| all.may_try("ana")));
        assert!(!all.may_try("sam"), "everyone together");
        tokio::time::advance(WINDOW + Duration::from_secs(1)).await;
        assert!(all.may_try("kim") && all.may_try("sam"));
    }

    #[tokio::test(start_paused = true)]
    async fn only_who_may_and_only_a_persons_account() {
        let (tell, mut told) = unbounded_channel();
        let mut all = SignIns::default();
        let mut problem = async |permissions: &str, accounts: Accounts, account: &str| {
            all.check((1, Channel::Shell), &admission("kim", false, permissions), &accounts, asked(account, "x"), tell.clone());
            told.recv().await.unwrap().outcome.unwrap_err()
        };
        let may = "terminal.open@password";
        assert!(problem("terminal.open@account:sam,terminal.keep", Accounts::Service, "account:sam").await.contains("may not"));
        assert!(problem(may, crate::account::tests::me(), "account:sam").await.contains("only has"));
        for account in ["system", "user", "root", "account:"] {
            assert!(problem(may, Accounts::Service, account).await.contains("by its name"), "{account}");
        }
        // Without `su` being asked at all.
        for account in ["account:root", "account:nobody", "account:nobody is called this"] {
            assert_eq!(problem(may, Accounts::Service, account).await, WRONG, "{account}");
        }
        assert_eq!(all.0.len(), 3);
    }

    #[tokio::test]
    async fn some_passwords_are_never_tried() {
        for (name, password) in [("kim", ""), ("kim", "one\ntwo"), ("-kim", "one"), ("kim", &"x".repeat(MAX_PASSWORD + 1))] {
            assert!(!is_right(name, password.as_bytes()).await);
        }
    }
}
