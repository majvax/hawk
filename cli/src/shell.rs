//! A terminal on a machine, in this one: what's typed goes there and what
//! comes back is shown, as it is. The messages, and what they mean, are in
//! agent/windows/service/shell.hpp.

use std::time::{Duration, Instant};

use hawk_client::crypto::random;
use hawk_client::may;
use hawk_client::protocol::{Command, Wants};
use hawk_client::session::{Message, Reply, Request};
use hawk_client::view::Update;
use ratatui::crossterm::terminal::size;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::signal::unix::{SignalKind, signal};

use crate::link::{Heard, Link, State};
use crate::machines::clean;
use crate::tty::{Tty, leave_key};

mod op {
    pub const OPEN: u8 = 1;
    pub const INPUT: u8 = 2;
    pub const RESIZE: u8 = 3;
    pub const ACK: u8 = 4;
    pub const LIST: u8 = 6;
    pub const ATTACH: u8 = 7;
    pub const OPENED: u8 = 17;
    pub const OUTPUT: u8 = 18;
    pub const EXITED: u8 = 19;
    pub const ERROR: u8 = 20;
    pub const CHOICES: u8 = 21;
    pub const ATTACHED: u8 = 22;
    pub const DETACHED: u8 = 23;
}

/// The most typed in one message; a large paste goes in several.
const TYPED: usize = 16 * 1024;
/// After what was missed is shown, this terminal still answers questions that
/// programs asked back then.
const ANSWERS: Duration = Duration::from_millis(250);
/// How long a machine that's there gets to answer.
const PATIENCE: Duration = Duration::from_secs(20);

/// What's asked for on the command line, or in the list of machines.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Wanted {
    /// `user`, `system` or `account:NAME`.
    pub account: Option<String>,
    pub shell: Option<String>,
    /// Not one that's still running.
    pub new: bool,
}

/// An account as people write it.
pub fn account(text: &str) -> String {
    match text {
        "user" => "user".into(),
        "system" | "root" => "system".into(),
        name => format!("account:{}", name.strip_prefix("account:").unwrap_or(name)),
    }
}

fn shown(account: &str) -> &str {
    match account {
        "user" => "the signed-in user",
        "system" => "the system",
        name => name.strip_prefix("account:").unwrap_or(name),
    }
}

#[derive(Debug, Deserialize)]
struct Offered {
    #[serde(default)]
    shells: Vec<Choice>,
    #[serde(default)]
    running: Vec<Running>,
    #[serde(default)]
    keep_minutes: u64,
}

#[derive(Debug, Deserialize)]
struct Choice {
    id: String,
    name: String,
    accounts: Vec<String>,
    #[serde(default)]
    bits: Vec<u32>,
}

#[derive(Debug, Deserialize)]
struct Running {
    id: String,
    name: String,
    account: String,
    #[serde(default)]
    attached: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum Start {
    Attach { id: String, name: String, account: String },
    Open { shell: String, name: String, account: String, bits: Option<u32> },
    /// It's for the person to say as whom.
    Ask(Vec<String>),
}

impl Offered {
    fn start(&self, wanted: &Wanted) -> Result<Start, String> {
        let left = self.running.iter().find(|running| {
            !running.attached && wanted.shell.is_none() && wanted.account.as_ref().is_none_or(|account| *account == running.account)
        });
        if let Some(Running { id, name, account, .. }) = left.filter(|_| !wanted.new) {
            return Ok(Start::Attach { id: id.clone(), name: name.clone(), account: account.clone() });
        }
        let named = |choice: &&Choice| {
            wanted.shell.as_ref().is_none_or(|shell| choice.id.eq_ignore_ascii_case(shell) || choice.name.eq_ignore_ascii_case(shell))
        };
        let shells: Vec<&Choice> = self.shells.iter().filter(named).collect();
        if shells.is_empty() {
            let names: Vec<String> = self.shells.iter().map(|shell| clean(&shell.name)).collect();
            return Err(match &wanted.shell {
                Some(shell) if !names.is_empty() => format!("it has no {shell}, but: {}", names.join(", ")),
                _ => "it has no terminal for you right now".into(),
            });
        }
        let mut people: Vec<&String> = Vec::new();
        for account in shells.iter().flat_map(|shell| &shell.accounts) {
            if !people.contains(&account) {
                people.push(account);
            }
        }
        let account = match &wanted.account {
            // It may not be in the list: the machine says if it can't be.
            Some(account) => account.clone(),
            None if people.iter().any(|account| *account == "user") => "user".into(),
            // Full control of the machine is for the person to ask for.
            None => match people.iter().filter(|account| **account != "system").collect::<Vec<_>>()[..] {
                [only] => (*only).clone(),
                _ => return Ok(Start::Ask(people.into_iter().cloned().collect())),
            },
        };
        let shell = shells.iter().find(|shell| shell.accounts.contains(&account)).unwrap_or(&shells[0]);
        Ok(Start::Open { shell: shell.id.clone(), name: shell.name.clone(), account, bits: shell.bits.first().copied() })
    }
}

/// How it was left.
#[derive(Debug, PartialEq, Eq)]
pub enum Ended {
    /// Before there was any.
    Cancelled,
    /// It goes on there, for so many minutes.
    Running(u64),
    Exited(i32),
    /// This is why.
    Failed(String),
}

/// Why what's typed doesn't go to a shell any more.
enum Stop {
    /// The view is gone, and may come back.
    Lost,
    Left,
    Ended(Ended),
}

struct Terminal<'a> {
    link: &'a mut Link,
    tty: Tty,
    machine: String,
    name: String,
    keep_minutes: u64,
    received: u64,
    /// Of what was missed, until it's all there.
    past: Option<u64>,
    quiet_until: Instant,
}

/// Opens one on a machine that's online, or goes back to the one left there.
pub async fn run(link: &mut Link, machine: &str, wanted: &Wanted) -> Ended {
    let tty = match Tty::open() {
        Ok(tty) => tty,
        Err(error) => return Ended::Failed(error),
    };
    let name = link.machine(machine).map(|machine| clean(&machine.name)).unwrap_or_default();
    link.client.open(machine, Wants::Tools);
    let mut terminal = Terminal {
        link,
        tty,
        machine: machine.to_owned(),
        name,
        keep_minutes: 0,
        received: 0,
        past: None,
        quiet_until: Instant::now(),
    };
    let ended = terminal.run(wanted).await;
    terminal.link.client.stop();
    ended
}

impl Terminal<'_> {
    async fn run(&mut self, wanted: &Wanted) -> Ended {
        let mut shell: Option<String> = None;
        loop {
            if let Err(ended) = self.admitted(shell.is_some()).await {
                return ended;
            }
            let offered = match self.offered().await {
                Ok(offered) => offered,
                Err(Stop::Lost) => continue,
                Err(stop) => return self.end(stop, shell.is_some()),
            };
            self.keep_minutes = offered.keep_minutes;
            let started = match &shell {
                Some(id) => {
                    if !offered.running.iter().any(|running| running.id == *id) {
                        return Ended::Failed("it ended while the connection was lost".into());
                    }
                    self.attach(id);
                    id.clone()
                }
                None => match self.first(&offered, wanted).await {
                    Ok(id) => id,
                    Err(ended) => return ended,
                },
            };
            shell = Some(started.clone());
            match self.pass(&started).await {
                Stop::Lost => self.tell_lost(),
                stop => return self.end(stop, true),
            }
        }
    }

    fn end(&mut self, stop: Stop, opened: bool) -> Ended {
        match stop {
            Stop::Ended(ended) => ended,
            Stop::Left | Stop::Lost if !opened => Ended::Cancelled,
            Stop::Left | Stop::Lost => {
                let keeps = self.link.machine(&self.machine).is_some_and(|machine| machine.permissions.has(may::TERMINAL_KEEP));
                Ended::Running(if keeps { self.keep_minutes } else { 0 })
            }
        }
    }

    fn tell_lost(&mut self) {
        let reset = self.tty.modes.reset();
        self.tty.write(&reset);
        let why = match &self.link.state {
            State::Lost(reason) => format!("lost the relay ({reason})"),
            _ => format!("{} dropped off", self.name),
        };
        self.tty.write(b"\r\n");
        self.tty.say(&format!("[hawk: {why}. Waiting for it to come back. F12 to stop.]"));
    }

    fn send(&self, op: u8, header: Value, data: &[u8]) {
        let data = data.to_vec();
        // Sent in this order without waiting, which would hold up the news.
        drop(self.link.client.act(move |view| view.message(Request::Shell, op, &header, &data)));
    }

    /// Until the machine lets us in, and what's typed gets through. Keys are
    /// unseen only when coming back.
    async fn admitted(&mut self, back: bool) -> Result<(), Ended> {
        let (mut accepted, mut elevated) = (false, None);
        let mut asked = Instant::now();
        loop {
            if accepted && elevated == Some(true) {
                return Ok(());
            }
            if accepted && elevated == Some(false) {
                let Some(code) = self.tty.ask("Code from your authenticator app").await else { return Err(Ended::Cancelled) };
                match self.link.api.step_up(&code).await {
                    Ok(()) => {
                        drop(self.link.client.act(|view| Ok(Command::elevate(view.machine_id()))));
                        elevated = None;
                    }
                    Err(error) => self.tty.say(&error.to_string()),
                }
                asked = Instant::now();
                continue;
            }
            // Once it was there, it's waited for as long as it takes.
            let patience = async {
                if back { std::future::pending().await } else { tokio::time::sleep_until((asked + PATIENCE).into()).await }
            };
            let heard = tokio::select! {
                heard = self.link.next() => heard,
                () = left(&self.tty) => return Err(self.end(Stop::Left, back)),
                () = patience => return Err(Ended::Failed(format!("{} didn't answer", self.name))),
            };
            match heard {
                Heard::View(Update::Accepted { answer, .. }) => {
                    if !answer.shell {
                        return Err(Ended::Failed(format!("terminals are turned off on {}", self.name)));
                    }
                    accepted = true;
                }
                Heard::View(Update::Elevated(now)) => elevated = Some(now),
                Heard::View(Update::Ended) => (accepted, elevated) = (false, None),
                Heard::Changed => {
                    if let State::Lost(reason) = &self.link.state {
                        if !back {
                            return Err(Ended::Failed(reason.clone()));
                        }
                        (accepted, elevated) = (false, None);
                    }
                }
                Heard::View(Update::Rejected(reason)) | Heard::Refused(reason) | Heard::Over(reason) => {
                    return Err(Ended::Failed(reason));
                }
                Heard::View(_) | Heard::Machine(..) => {}
            }
        }
    }

    /// What every wait for the machine has to look out for.
    fn heard(&self, heard: Heard) -> Result<Option<Message>, Stop> {
        match heard {
            Heard::View(Update::Message(Reply::Shell, message)) => Ok(Some(message)),
            Heard::View(Update::Ended) => Err(Stop::Lost),
            Heard::Changed if !self.link.is_connected() => Err(Stop::Lost),
            Heard::View(Update::Rejected(reason)) | Heard::Refused(reason) | Heard::Over(reason) => {
                Err(Stop::Ended(Ended::Failed(reason)))
            }
            // It asks for a code when the view starts over.
            Heard::Changed | Heard::View(_) | Heard::Machine(..) => Ok(None),
        }
    }

    async fn offered(&mut self) -> Result<Offered, Stop> {
        self.send(op::LIST, json!({ "id": "list" }), &[]);
        let patience = tokio::time::sleep(PATIENCE);
        tokio::pin!(patience);
        loop {
            let heard = tokio::select! {
                heard = self.link.next() => heard,
                () = left(&self.tty) => return Err(Stop::Left),
                () = &mut patience => {
                    return Err(Stop::Ended(Ended::Failed(format!("{} didn't say which terminals it has", self.name))));
                }
            };
            if let Some(message) = self.heard(heard)?.filter(|message| message.op == op::CHOICES) {
                let broken = |_| Stop::Ended(Ended::Failed("the machine's answer doesn't make sense".into()));
                return serde_json::from_slice(&message.data).map_err(broken);
            }
        }
    }

    async fn first(&mut self, offered: &Offered, wanted: &Wanted) -> Result<String, Ended> {
        let mut wanted = wanted.clone();
        loop {
            match offered.start(&wanted).map_err(Ended::Failed)? {
                Start::Attach { id, name, account } => {
                    let text = format!("Back in the {name} left on {}, as {}.", self.name, shown(&account));
                    self.tty.say(&text);
                    self.attach(&id);
                    return Ok(id);
                }
                Start::Open { shell, name, account, bits } => {
                    let text = format!(
                        "{} on {}, as {}. F12 leaves it running there, `exit` ends it.",
                        name, self.name, shown(&account)
                    );
                    self.tty.say(&text);
                    let id: String = random::<16>().iter().map(|byte| format!("{byte:02x}")).collect();
                    let (cols, rows) = size().unwrap_or((80, 24));
                    let mut header =
                        json!({ "id": id, "cols": cols, "rows": rows, "shell": shell, "account": account, "keep": true });
                    if let Some(bits) = bits {
                        header["bits"] = bits.into();
                    }
                    (self.received, self.past) = (0, None);
                    self.send(op::OPEN, header, &[]);
                    return Ok(id);
                }
                Start::Ask(accounts) => {
                    self.tty.say(&format!("As whom on {}?", self.name));
                    for (at, account) in accounts.iter().enumerate() {
                        self.tty.say(&format!("  {} {}", at + 1, shown(account)));
                    }
                    let Some(answer) = self.tty.ask("Number").await else { return Err(Ended::Cancelled) };
                    let number = answer.parse::<usize>().ok().and_then(|number| number.checked_sub(1));
                    wanted.account = number.and_then(|at| accounts.get(at)).cloned();
                }
            }
        }
    }

    fn attach(&mut self, id: &str) {
        // Until the machine says how much there is.
        (self.received, self.past) = (0, Some(u64::MAX));
        self.send(op::ATTACH, json!({ "id": id }), &[]);
    }

    /// Passes everything on, both ways.
    async fn pass(&mut self, id: &str) -> Stop {
        let Ok(mut resized) = signal(SignalKind::window_change()) else {
            return Stop::Ended(Ended::Failed("the terminal's size can't be followed".into()));
        };
        self.tty.set_raw(true);
        loop {
            tokio::select! {
                heard = self.link.next() => match self.heard(heard) {
                    Ok(Some(message)) if message.header["id"] == id => if let Some(ended) = self.message(id, &message) {
                        return Stop::Ended(ended);
                    },
                    Ok(_) => {}
                    Err(stop) => return stop,
                },
                typed = self.tty.read() => {
                    let Some(typed) = typed else { return Stop::Left };
                    let leaves = leave_key(&typed);
                    if self.past.is_none() && Instant::now() >= self.quiet_until {
                        for piece in typed[..leaves.unwrap_or(typed.len())].chunks(TYPED) {
                            self.send(op::INPUT, json!({ "id": id }), piece);
                        }
                    }
                    if leaves.is_some() {
                        return Stop::Left;
                    }
                }
                _ = resized.recv() => if self.past.is_none() {
                    self.fit(id);
                },
            }
        }
    }

    fn fit(&self, id: &str) {
        if let Ok((cols, rows)) = size() {
            self.send(op::RESIZE, json!({ "id": id, "cols": cols, "rows": rows }), &[]);
        }
    }

    fn message(&mut self, id: &str, message: &Message) -> Option<Ended> {
        let header = &message.header;
        match message.op {
            // The window may have changed meanwhile.
            op::OPENED => self.fit(id),
            op::ATTACHED => {
                self.past = Some(header["length"].as_u64().unwrap_or(0));
                self.received = 0;
                self.tty.write(b"\x1b[0m\x1b[2J\x1b[H");
                self.caught_up(id);
            }
            op::OUTPUT => {
                // Anything but the next piece would garble what's shown; an
                // honest relay never changes their order.
                if header["offset"].as_u64() != Some(self.received) {
                    return None;
                }
                self.tty.modes.follow(&message.data);
                self.tty.write(&message.data);
                self.received += message.data.len() as u64;
                // The machine holds back the rest until it's read.
                self.send(op::ACK, json!({ "id": id, "received": self.received }), &[]);
                self.caught_up(id);
            }
            op::EXITED => return Some(Ended::Exited(header["code"].as_i64().and_then(|code| code.try_into().ok()).unwrap_or(0))),
            op::DETACHED => return Some(Ended::Failed("it was opened somewhere else, and goes on there".into())),
            op::ERROR => {
                let why = header["message"].as_str().unwrap_or("the machine refused");
                return Some(Ended::Failed(clean(why)));
            }
            _ => {}
        }
        None
    }

    /// What was missed was drawn for the size it had then.
    fn caught_up(&mut self, id: &str) {
        if self.past.is_some_and(|past| self.received >= past) {
            self.past = None;
            self.quiet_until = Instant::now() + ANSWERS;
            self.fit(id);
        }
    }
}

/// Until the person gives up waiting.
async fn left(tty: &Tty) {
    if !tty.is_raw() {
        let _ = tokio::signal::ctrl_c().await;
        return;
    }
    while let Some(typed) = tty.read().await {
        if typed.contains(&3) || leave_key(&typed).is_some() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offered(shells: Value, running: Value) -> Offered {
        serde_json::from_value(json!({ "accounts": [], "shells": shells, "running": running, "keep_minutes": 60 })).unwrap()
    }

    fn as_(account: &str) -> Wanted {
        Wanted { account: Some(super::account(account)), ..Wanted::default() }
    }

    fn open(shell: &str, name: &str, account: &str, bits: Option<u32>) -> Result<Start, String> {
        Ok(Start::Open { shell: shell.into(), name: name.into(), account: account.into(), bits })
    }

    #[test]
    fn the_signed_in_user_is_who_it_opens_as() {
        let windows = offered(
            json!([
                { "id": "default", "name": "Default", "accounts": ["user"], "bits": [] },
                { "id": "pwsh", "name": "PowerShell", "accounts": ["user", "account:kim", "system"], "bits": [64, 32] },
            ]),
            json!([]),
        );
        assert_eq!(windows.start(&Wanted::default()), open("default", "Default", "user", None));
        assert_eq!(windows.start(&as_("root")), open("pwsh", "PowerShell", "system", Some(64)));
        let named = Wanted { shell: Some("powershell".into()), ..Wanted::default() };
        assert_eq!(windows.start(&named), open("pwsh", "PowerShell", "user", Some(64)));
        let missing = Wanted { shell: Some("fish".into()), ..Wanted::default() };
        assert_eq!(windows.start(&missing), Err("it has no fish, but: Default, PowerShell".into()));
        // One it didn't list: the machine has the last word.
        assert_eq!(windows.start(&as_("sam")), open("default", "Default", "account:sam", None));
    }

    #[test]
    fn nobody_is_the_system_without_saying_so() {
        let shells = |accounts: Value| json!([{ "id": "bash", "name": "bash", "accounts": accounts }]);
        let only = offered(shells(json!(["account:kim", "system"])), json!([]));
        assert_eq!(only.start(&Wanted::default()), open("bash", "bash", "account:kim", None));
        for several in [json!(["system"]), json!(["account:kim", "account:sam", "system"])] {
            let names = serde_json::from_value(several.clone()).unwrap();
            assert_eq!(offered(shells(several), json!([])).start(&Wanted::default()), Ok(Start::Ask(names)));
        }
        assert!(offered(json!([]), json!([])).start(&Wanted::default()).is_err());
    }

    #[test]
    fn the_one_left_there_is_gone_back_to() {
        let offered = offered(
            json!([{ "id": "bash", "name": "bash", "accounts": ["user"] }]),
            json!([
                { "id": "a", "name": "bash", "account": "user", "bits": null, "attached": true },
                { "id": "b", "name": "bash", "account": "system", "bits": null, "attached": false },
            ]),
        );
        let back = Ok(Start::Attach { id: "b".into(), name: "bash".into(), account: "system".into() });
        assert_eq!(offered.start(&Wanted::default()), back);
        assert_eq!(offered.start(&as_("system")), back);
        // Not one that's open elsewhere, or as somebody else, or when a new one is asked for.
        assert_eq!(offered.start(&as_("user")), open("bash", "bash", "user", None));
        assert_eq!(offered.start(&Wanted { new: true, ..Wanted::default() }), open("bash", "bash", "user", None));
    }
}
