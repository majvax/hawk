//! The shells, the machine's side of dashboard/src/shell/shellSessions.ts.
//! The messages, and what they mean, are in agent/windows/service/shell.hpp.
//!
//! A shell belongs to an account, not a connection: it goes on without its
//! viewer for a while, and the same account can come back to it.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;
use serde_json::json;
use tokio::sync::mpsc;
use tokio::task::JoinSet;
use tokio::time::Instant;

use hawk_client::may;

use crate::access::{Access, Admission};
use crate::account::{Account, Accounts, As, shown};
use crate::config::Config;
use crate::history::History;
use crate::hub::Message;
use crate::pty::{self, CHUNK, Program, Pty};

mod op {
    pub const OPEN: u8 = 1;
    pub const INPUT: u8 = 2;
    pub const RESIZE: u8 = 3;
    pub const ACK: u8 = 4;
    pub const CLOSE: u8 = 5;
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

/// Output sent and not yet acknowledged, after which a program waits.
const WINDOW: u64 = 256 * 1024;
/// Kept for a viewer coming back. Under the window, so it goes out at once.
const HISTORY: usize = 192 * 1024;
const MAX_PER_ACCOUNT: usize = 4;
const MAX_SHELLS: usize = 8;
const MAX_SIZE: (u16, u16) = (1000, 500);
/// The user's login shell, or the config's command, as the dashboard asks for
/// it.
const LOGIN: &str = "default";
/// The ones in /etc/shells worth offering; it also lists things that aren't
/// for sitting in front of. Not `sh`, unless it's the login shell: where it's
/// bash, it cuts the user's bash history down to its own limit of 500 lines.
const KNOWN: [&str; 12] =
    ["bash", "zsh", "fish", "dash", "ksh", "mksh", "tcsh", "csh", "nu", "elvish", "xonsh", "pwsh"];

/// To a viewer.
pub type Reply = (u64, Message);

/// An account and the id its dashboard gave the shell.
type Key = (String, String);

#[derive(Debug)]
pub struct Event {
    key: Key,
    /// Which shell, of all that ever had this key.
    serial: u64,
    what: pty::Event,
}

struct Shell {
    serial: u64,
    account: As,
    name: String,
    owner: Admission,
    viewer: Option<u64>,
    /// Goes on without a viewer.
    keep: bool,
    pty: Pty,
    history: History,
    sent: u64,
    acked: u64,
    ended: Option<i32>,
    /// A viewer knows that it ended.
    reported: bool,
    left_at: Instant,
}

pub struct Shells {
    accounts: Accounts,
    /// Whether the config allows them as root.
    system: bool,
    /// What [`LOGIN`] runs, in the user's login shell, if the config says so.
    command: Option<String>,
    keep: Duration,
    shells: HashMap<Key, Shell>,
    serial: u64,
    tasks: JoinSet<()>,
    tell: mpsc::Sender<Event>,
    events: mpsc::Receiver<Event>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Header {
    id: String,
    cols: i64,
    rows: i64,
    shell: Option<String>,
    account: Option<String>,
    keep: bool,
    received: u64,
}

impl Header {
    fn size(&self) -> (u16, u16) {
        let fit = |value: i64, most: u16| u16::try_from(value.clamp(1, most.into())).unwrap_or(most);
        (fit(self.cols, MAX_SIZE.0), fit(self.rows, MAX_SIZE.1))
    }
}

fn message(op: u8, header: &serde_json::Value, data: &[u8]) -> Message {
    Message { op, header: header.to_string().into_bytes(), data: data.to_vec() }
}

fn base_name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// The shells of `account` by the id the dashboard asks for, of those `listed`
/// in /etc/shells. With `command` its login shell is one of the others too.
fn offered(login: &Path, command: bool, listed: &str, exists: impl Fn(&Path) -> bool) -> BTreeMap<String, PathBuf> {
    let mut shells = BTreeMap::new();
    let mut name = base_name(login);
    // An account that isn't to be logged in to has one of these.
    if matches!(name.as_str(), "nologin" | "false") || !exists(login) {
        name.clear();
    } else {
        shells.insert(LOGIN.to_owned(), login.to_owned());
    }
    if command {
        let login = shells.entry(LOGIN.to_owned()).or_insert_with(|| "/bin/sh".into()).clone();
        name = base_name(&login);
        shells.insert(name.clone(), login);
    }
    for path in listed.lines().map(str::trim).filter(|line| line.starts_with('/')).map(Path::new) {
        let other = base_name(path);
        if other != name && KNOWN.contains(&other.as_str()) && exists(path) {
            shells.entry(other).or_insert_with(|| path.to_owned());
        }
    }
    shells
}

impl Shells {
    pub fn new(accounts: Accounts, config: &Config) -> Self {
        let (tell, events) = mpsc::channel(32);
        let mut shells = Self {
            accounts,
            system: false,
            command: None,
            keep: Duration::ZERO,
            shells: HashMap::new(),
            serial: 0,
            tasks: JoinSet::new(),
            tell,
            events,
        };
        shells.follow(config);
        shells
    }

    /// What it changes, from now on.
    pub fn follow(&mut self, config: &Config) {
        self.system = config.root_shells();
        self.command = config.shell_command().map(str::to_owned);
        self.keep = Duration::from_secs(config.keep_minutes() * 60);
        if !config.shells() {
            self.shells.clear();
        }
    }

    pub fn accounts(&self) -> &Accounts {
        &self.accounts
    }

    /// Both the config and their permissions have to allow it, every time: what
    /// a dashboard was told doesn't count.
    fn refuses(&self, who: &Admission, account: &As) -> Option<&'static str> {
        let system = *account == As::System;
        match who.may_as(may::TERMINAL, account) {
            _ if system && !self.system => Some("the machine's config doesn't allow shells as root"),
            true => None,
            false if system => Some("you may not open a shell as root on this machine"),
            false => Some("you may not open a shell as that account on this machine"),
        }
    }

    /// For [`Self::on_event`]. Dropping the future loses nothing.
    pub async fn next_event(&mut self) -> Event {
        self.events.recv().await.expect("this end keeps a sender")
    }

    pub fn on_event(&mut self, event: Event) -> Option<Reply> {
        let shell = self.shells.get_mut(&event.key).filter(|shell| shell.serial == event.serial)?;
        let id = &event.key.1;
        match event.what {
            pty::Event::Output(data) => {
                shell.history.append(&data);
                let viewer = shell.viewer?;
                let offset = shell.sent;
                shell.sent += data.len() as u64;
                shell.set_flow();
                Some((viewer, message(op::OUTPUT, &json!({ "id": id, "offset": offset }), &data)))
            }
            pty::Event::Exited(code) => {
                shell.ended = Some(code);
                shell.reported = shell.viewer.is_some();
                shell.viewer.map(|viewer| (viewer, message(op::EXITED, &json!({ "id": id, "code": code }), &[])))
            }
        }
    }

    /// What a viewer asked, and what to answer.
    pub fn handle(&mut self, viewer: u64, who: &Admission, asked: Message) -> Vec<Reply> {
        let Ok(header) = serde_json::from_slice::<Header>(&asked.header) else { return Vec::new() };
        let valid = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'-';
        if !(1..=40).contains(&header.id.len()) || !header.id.bytes().all(valid) {
            return Vec::new();
        }
        let id = header.id.clone();
        let failed = |text: &str| {
            tracing::info!("viewer {viewer}: {text}");
            vec![(viewer, message(op::ERROR, &json!({ "id": id, "message": text }), &[]))]
        };
        match asked.op {
            op::LIST => return vec![(viewer, message(op::CHOICES, &json!({ "id": id }), &self.choices(viewer, who)))],
            op::OPEN => {
                return match self.open(viewer, who, &header) {
                    Ok(true) => vec![(viewer, message(op::OPENED, &json!({ "id": id }), &[]))],
                    Ok(false) => Vec::new(),
                    Err(error) => failed(&error),
                };
            }
            _ => {}
        }
        let key = (who.key.clone(), header.id.clone());
        // One they opened with a password goes on being theirs, from elsewhere too.
        let who = &match self.shells.get(&key) {
            Some(shell) => who.clone().with_passwords_of(&shell.owner),
            None => who.clone(),
        };
        let refused = self.shells.get(&key).and_then(|shell| self.refuses(who, &shell.account));
        let Some(shell) = self.shells.get_mut(&key) else {
            return if asked.op == op::ATTACH { failed("that shell has ended") } else { Vec::new() };
        };
        match asked.op {
            op::ATTACH if refused.is_some() => return failed("you may not open that shell any more"),
            op::ATTACH => return shell.attach(viewer, who, &header.id),
            // Another viewer of the same account may have it: closing it is
            // still this one's to ask, and nothing else.
            op::CLOSE => {
                let shell = self.shells.remove(&key).expect("it was just there");
                tracing::info!("viewer {viewer} closed a {}", shell.name);
                let other = shell.viewer.filter(|other| *other != viewer);
                return other.map(|other| (other, message(op::EXITED, &json!({ "id": id, "code": 1 }), &[]))).into_iter().collect();
            }
            _ if shell.viewer != Some(viewer) => {}
            op::INPUT if asked.data.len() <= CHUNK => shell.pty.input(asked.data),
            op::RESIZE => shell.pty.resize(header.size()),
            op::ACK => {
                shell.acked = header.received.clamp(shell.acked, shell.sent);
                shell.set_flow();
            }
            _ => {}
        }
        Vec::new()
    }

    fn choices(&self, viewer: u64, who: &Admission) -> Vec<u8> {
        let running: Vec<_> = self
            .shells
            .iter()
            .filter(|((owner, _), _)| *owner == who.key)
            .map(|((_, id), shell)| {
                json!({ "id": id, "name": shell.name, "account": shell.account, "bits": null,
                        "attached": shell.viewer.is_some_and(|other| other != viewer) })
            })
            .collect();
        let accounts = self.accounts.offered(who, &[may::TERMINAL], self.system);
        // By id: its name, and who may have it.
        let mut shells: BTreeMap<String, (String, Vec<&As>)> = BTreeMap::new();
        for (kind, account) in &accounts {
            let system = *kind == As::System;
            for (id, path) in account.iter().flat_map(|account| self.shells_of(account, system)) {
                let name = self.name(&id, &path, system);
                shells.entry(id).or_insert_with(|| (name, Vec::new())).1.push(kind);
            }
        }
        let mut shells: Vec<_> = shells.into_iter().collect();
        shells.sort_by_key(|(id, _)| *id != LOGIN); // it goes first
        let shells: Vec<_> = shells
            .into_iter()
            .map(|(id, (name, accounts))| json!({ "id": id, "name": name, "accounts": accounts, "bits": [] }))
            .collect();
        let keep = self.keep.as_secs() / 60;
        json!({ "accounts": shown(&accounts), "shells": shells, "running": running, "keep_minutes": keep })
            .to_string()
            .into_bytes()
    }

    fn shells_of(&self, account: &Account, system: bool) -> BTreeMap<String, PathBuf> {
        let listed = std::fs::read_to_string("/etc/shells").unwrap_or_default();
        offered(&account.login, self.command.is_some() && !system, &listed, Path::is_file)
    }

    /// Never root's: that's what the config says for the user.
    fn command(&self, id: &str, system: bool) -> Option<&str> {
        self.command.as_deref().filter(|_| id == LOGIN && !system)
    }

    fn name(&self, id: &str, path: &Path, system: bool) -> String {
        let program = self.command(id, system).and_then(|command| command.split_whitespace().next());
        base_name(program.map_or(path, Path::new))
    }

    /// Whom a shell is asked for as, if they may have that.
    fn account(&self, who: &Admission, wanted: Option<&str>) -> Result<(Account, As), &'static str> {
        let wanted = As::parse(wanted)?;
        match self.refuses(who, &wanted) {
            Some(why) => Err(why),
            None => Ok((self.accounts.get(&wanted)?, wanted)),
        }
    }

    /// False if it's open already.
    fn open(&mut self, viewer: u64, who: &Admission, header: &Header) -> Result<bool, String> {
        let key = (who.key.clone(), header.id.clone());
        if self.shells.contains_key(&key) {
            return Ok(false);
        }
        let mine = self.shells.keys().filter(|(owner, _)| *owner == who.key).count();
        if mine >= MAX_PER_ACCOUNT || self.shells.len() >= MAX_SHELLS {
            return Err("too many shells open; close one first".to_owned());
        }
        let (account, kind) = self.account(who, header.account.as_deref())?;
        let system = kind == As::System;
        // One of ours by name, never a path or a command.
        let wanted = header.shell.as_deref().unwrap_or(LOGIN);
        let path = self.shells_of(&account, system).remove(wanted).ok_or("the machine doesn't have that shell")?;
        let (name, user) = (self.name(wanted, &path, system), account.name.clone());
        let program = Program { command: self.command(wanted, system).map(str::to_owned), path, account };
        self.serial += 1;
        let (serial, tell, told) = (self.serial, self.tell.clone(), key.clone());
        let pty = Pty::start(&program, header.size(), &mut self.tasks, move |what| {
            let (tell, event) = (tell.clone(), Event { key: told.clone(), serial, what });
            async move {
                let _ = tell.send(event).await;
            }
        })
        .map_err(|error| format!("couldn't start {name}: {error}"))?;
        tracing::info!("viewer {viewer} opened a {name} as {user}");
        let shell = Shell {
            serial,
            account: kind,
            name,
            owner: who.clone(),
            viewer: Some(viewer),
            keep: header.keep && !self.keep.is_zero() && !who.once && who.may(may::TERMINAL_KEEP),
            pty,
            history: History::new(HISTORY),
            sent: 0,
            acked: 0,
            ended: None,
            reported: false,
            left_at: Instant::now(),
        };
        self.shells.insert(key, shell);
        Ok(true)
    }

    /// This viewer is gone: its shells go on without it, or end.
    pub fn drop_viewer(&mut self, viewer: u64) {
        self.release(|shell| shell.viewer == Some(viewer));
    }

    /// The connection is gone, and its viewers with it.
    pub fn drop_viewers(&mut self) {
        self.release(|shell| shell.viewer.is_some());
    }

    fn release(&mut self, whose: impl Fn(&Shell) -> bool) {
        self.shells.retain(|_, shell| {
            if !whose(shell) {
                return true;
            }
            shell.viewer = None;
            shell.left_at = Instant::now();
            shell.set_flow();
            shell.keep
        });
    }

    /// Ends the ones there's no reason left to have: it exited and its
    /// viewer knows, nobody came back for it, or they no longer may.
    pub fn reap(&mut self, access: &Access, now: i64) {
        while self.tasks.try_join_next().is_some() {}
        let keep = self.keep;
        self.shells.retain(|_, shell| {
            let told = shell.ended.is_some() && (shell.reported || !shell.keep);
            let forgotten = shell.viewer.is_none() && shell.left_at.elapsed() > keep;
            let allowed = self.system || shell.account != As::System;
            allowed && !told && !forgotten && access.ended(&shell.owner, may::TERMINAL, &shell.account, now).is_none()
        });
    }

    /// Ends them all, and waits until they have.
    pub async fn close(mut self) {
        self.shells.clear();
        self.events.close();
        let ended = async { while self.tasks.join_next().await.is_some() {} };
        let _ = tokio::time::timeout(Duration::from_secs(4), ended).await;
    }
}

impl Shell {
    /// With no viewer the program runs on, into the history.
    fn set_flow(&self) {
        self.pty.flow(self.viewer.is_none() || self.sent - self.acked < WINDOW);
    }

    /// Gives it to this viewer, with what it missed.
    fn attach(&mut self, viewer: u64, who: &Admission, id: &str) -> Vec<Reply> {
        let mut replies = Vec::new();
        if let Some(previous) = self.viewer.replace(viewer).filter(|previous| *previous != viewer) {
            replies.push((previous, message(op::DETACHED, &json!({ "id": id }), &[])));
        }
        self.owner = who.clone();
        let (missed, truncated) = self.history.replay();
        (self.sent, self.acked) = (missed.len() as u64, 0);
        self.set_flow();
        tracing::info!("viewer {viewer} came back to a {}", self.name);
        let (columns, rows) = self.pty.size();
        let header = json!({ "id": id, "cols": columns, "rows": rows, "length": missed.len() });
        replies.push((viewer, message(op::ATTACHED, &header, &[])));
        for (n, chunk) in missed.chunks(CHUNK).enumerate() {
            replies.push((viewer, message(op::OUTPUT, &json!({ "id": id, "offset": n * CHUNK }), chunk)));
        }
        if let Some(code) = self.ended {
            self.reported = true;
            replies.push((viewer, message(op::EXITED, &json!({ "id": id, "code": code }), &[])));
        } else if truncated {
            self.pty.redraw();
        }
        replies
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access::tests::{Home, NOW, admission};
    use crate::account::tests::me;
    use hawk_client::account::Identity;
    use serde_json::Value;

    fn who(key: &str) -> Admission {
        admission(key, true, "")
    }

    /// What somebody may who gave this account's password.
    #[test]
    fn a_password_opens_an_account_until_its_taken_away() {
        let mut guest = admission("guest", false, "terminal.open@password,screen.watch");
        let sam = As::Named("sam".into());
        let shells = shells(5);
        assert!(shells.refuses(&guest, &sam).is_some());
        guest.signed_in.insert("sam".into());
        assert_eq!(shells.refuses(&guest, &sam), None);
        assert!(shells.refuses(&guest, &As::Named("ana".into())).is_some());
        assert!(shells.refuses(&guest, &As::User).is_some() && shells.refuses(&guest, &As::System).is_some());
        assert!(!guest.may_as(may::SCRIPTS, &sam), "it's for terminals only");
        assert!(!guest.without_passwords().may_as(may::TERMINAL, &sam));
        guest.permissions = admission("guest", false, "screen.watch").permissions;
        assert!(shells.refuses(&guest, &sam).is_some());
    }

    fn shells(keep: u64) -> Shells {
        let mut shells = Shells::new(me(), &Config::default());
        shells.keep = Duration::from_secs(keep);
        shells
    }

    fn ask(shells: &mut Shells, viewer: u64, op: u8, header: Value, data: &[u8]) -> Vec<(u64, u8, Value, Vec<u8>)> {
        let replies = shells.handle(viewer, &who("me"), message(op, &header, data));
        replies.into_iter().map(|(to, m)| (to, m.op, serde_json::from_slice(&m.header).unwrap(), m.data)).collect()
    }

    fn open(shells: &mut Shells, viewer: u64, id: &str) {
        let header = json!({ "id": id, "cols": 80, "rows": 24, "keep": true });
        assert_eq!(ask(shells, viewer, op::OPEN, header, &[])[0].1, op::OPENED);
    }

    /// Everything until `wanted` shows up in the output, or it exits.
    async fn until(shells: &mut Shells, wanted: &str) -> (String, Option<i64>) {
        let mut seen = String::new();
        let reading = async {
            loop {
                let event = shells.next_event().await;
                let Some((_, reply)) = shells.on_event(event) else { continue };
                let header: Value = serde_json::from_slice(&reply.header).unwrap();
                if reply.op == op::EXITED {
                    return header["code"].as_i64();
                }
                seen.push_str(&String::from_utf8_lossy(&reply.data));
                if seen.contains(wanted) {
                    return None;
                }
            }
        };
        let code = tokio::time::timeout(Duration::from_secs(10), reading).await.expect("nothing for 10 seconds");
        (seen, code)
    }

    #[tokio::test]
    async fn a_shell_runs_on_a_terminal_of_the_right_size_and_says_how_it_ended() {
        let mut shells = shells(60);
        open(&mut shells, 1, "a");
        ask(&mut shells, 1, op::RESIZE, json!({ "id": "a", "cols": 101, "rows": 33 }), &[]);
        ask(&mut shells, 1, op::INPUT, json!({ "id": "a" }), b"stty size; tty; echo $TERM $HOME; exit 7\n");
        let (seen, code) = until(&mut shells, "never").await;
        assert!(seen.contains("33 101") && seen.contains("/dev/pts/") && seen.contains("xterm-256color /proc"), "{seen}");
        assert_eq!(code, Some(7));
        shells.reap(&Home::new().access, NOW);
        assert!(shells.shells.is_empty());
    }

    #[tokio::test]
    async fn the_config_may_say_what_it_runs() {
        let mut shells = shells(60);
        shells.command = Some("echo ran $((1 + 1))x; exit 3".into());
        let listed: Value = serde_json::from_slice(&shells.choices(1, &who("me"))).unwrap();
        let names: Vec<_> = listed["shells"].as_array().unwrap().iter().map(|shell| shell["name"].clone()).collect();
        assert!(names[0] == "echo" && names.contains(&json!("sh")), "the login shell can still be chosen: {names:?}");
        open(&mut shells, 1, "a");
        let (seen, code) = until(&mut shells, "never").await;
        assert!(seen.contains("ran 2x") && code == Some(3), "{seen}");
        ask(&mut shells, 1, op::OPEN, json!({ "id": "b", "shell": "sh" }), &[]);
        ask(&mut shells, 1, op::INPUT, json!({ "id": "b" }), b"exit 4\n");
        assert_eq!(until(&mut shells, "never").await.1, Some(4));
    }

    #[tokio::test]
    async fn it_goes_on_without_its_viewer_and_is_only_its_accounts() {
        let mut shells = shells(60);
        open(&mut shells, 1, "a");
        ask(&mut shells, 1, op::INPUT, json!({ "id": "a" }), b"echo be$((1))fore\n");
        until(&mut shells, "be1fore").await;
        shells.drop_viewers();

        // Someone else can't find it, whatever they call it.
        let attach = message(op::ATTACH, &json!({ "id": "a" }), &[]);
        let other = shells.handle(5, &who("other"), attach);
        assert_eq!(other[0].1.op, op::ERROR);
        let listed: Value = serde_json::from_slice(&shells.choices(5, &who("other"))).unwrap();
        assert_eq!(listed["running"], json!([]));

        let back = ask(&mut shells, 2, op::ATTACH, json!({ "id": "a" }), &[]);
        assert_eq!(back[0].1, op::ATTACHED);
        assert!(String::from_utf8_lossy(&back[1].3).contains("be1fore"));
        // From a second tab: the first one is told, and can't type any more.
        let taken = ask(&mut shells, 3, op::ATTACH, json!({ "id": "a" }), &[]);
        assert_eq!((taken[0].0, taken[0].1), (2, op::DETACHED));
        ask(&mut shells, 2, op::INPUT, json!({ "id": "a" }), b"echo intr$((1))uder\n");
        ask(&mut shells, 3, op::INPUT, json!({ "id": "a" }), b"echo af$((1))ter\n");
        assert!(!until(&mut shells, "af1ter").await.0.contains("intr1uder"));
    }

    #[tokio::test]
    async fn output_waits_for_the_viewer() {
        let mut shells = shells(60);
        open(&mut shells, 1, "a");
        ask(&mut shells, 1, op::INPUT, json!({ "id": "a" }), b"yes\n");
        let flood = async {
            loop {
                let event = shells.next_event().await;
                shells.on_event(event);
            }
        };
        assert!(tokio::time::timeout(Duration::from_secs(1), flood).await.is_err());
        let sent = shells.shells.values().next().unwrap().sent;
        // A few chunks were on their way when it stopped.
        assert!((WINDOW..WINDOW + 40 * CHUNK as u64).contains(&sent), "{sent}");
        ask(&mut shells, 1, op::ACK, json!({ "id": "a", "received": sent }), &[]);
        let event = tokio::time::timeout(Duration::from_secs(5), shells.next_event()).await.unwrap();
        assert!(shells.on_event(event).is_some());
        // Closing it doesn't wait for anyone to read the rest.
        let closing = Instant::now();
        shells.close().await;
        assert!(closing.elapsed() < Duration::from_secs(3));
    }

    #[tokio::test]
    async fn closing_ends_the_program_even_one_that_ignores_it() {
        let mut shells = shells(60);
        open(&mut shells, 1, "a");
        ask(&mut shells, 1, op::INPUT, json!({ "id": "a" }), b"trap '' HUP; echo pid=$$.read$((1))y\n");
        let (seen, _) = until(&mut shells, "read1y").await;
        let pid = seen.rsplit("pid=").next().unwrap().split('.').next().unwrap().to_owned();
        assert!(Path::new("/proc").join(&pid).exists());
        ask(&mut shells, 1, op::CLOSE, json!({ "id": "a" }), &[]);
        shells.close().await;
        assert!(!Path::new("/proc").join(&pid).exists());
    }

    #[tokio::test]
    async fn only_what_is_offered_opens_and_not_without_end() {
        let mut shells = shells(0);
        for bad in [json!({ "id": "a", "shell": "/bin/sh" }), json!({ "id": "a", "account": "system" })] {
            assert_eq!(ask(&mut shells, 1, op::OPEN, bad, &[])[0].1, op::ERROR);
        }
        assert!(ask(&mut shells, 1, op::OPEN, json!({ "id": "../a" }), &[]).is_empty());
        for id in ["a", "b", "c", "d"] {
            open(&mut shells, 1, id);
        }
        assert_eq!(ask(&mut shells, 1, op::OPEN, json!({ "id": "e" }), &[])[0].1, op::ERROR);
        shells.drop_viewer(1);
        assert!(shells.shells.is_empty(), "nothing is kept with keep at 0");
    }

    /// The config and the owner have to agree, and then the agent has to be
    /// able to. Trying it as root is tests/service.rs's.
    #[test]
    fn root_is_for_who_may_where_the_config_says_so() {
        let mut shells = shells(60);
        let guest = admission("guest", false, "terminal.open@user");
        let refused = |shells: &Shells, who: &Admission| shells.account(who, Some("system")).unwrap_err();
        assert!(refused(&shells, &who("me")).contains("config"));
        shells.system = true;
        assert!(refused(&shells, &guest).contains("as root"));
        assert!(refused(&shells, &who("me")).contains("doesn't run as root"));
        shells.accounts = Accounts::Service;
        assert_eq!(shells.account(&who("me"), Some("system")).unwrap().0.uid, 0);
        for not in ["root", "account:root", "account:nobody"] {
            assert!(shells.account(&who("me"), Some(not)).is_err(), "{not}");
        }
        let accounts = |who: &Admission| {
            let listed: Value = serde_json::from_slice(&shells.choices(1, who)).unwrap();
            listed["shells"].as_array().unwrap().iter().any(|shell| shell["accounts"].as_array().unwrap().contains(&json!("system")))
        };
        assert!(accounts(&who("me")) && !accounts(&guest));
    }

    #[tokio::test]
    async fn a_shell_ends_with_the_permission_for_it() {
        let mut shells = shells(60);
        let (mut home, guest) = (Home::new(), Identity::generate());
        let open = |id: &str| message(op::OPEN, &json!({ "id": id, "keep": true }), &[]);
        home.share(&guest, "screen.watch", &[]);
        assert_eq!(shells.handle(1, &home.admit(&guest).unwrap(), open("a"))[0].1.op, op::ERROR);
        home.share(&guest, "terminal.open@user", &[]);
        let who = home.admit(&guest).unwrap();
        assert_eq!(shells.handle(1, &who, open("a"))[0].1.op, op::OPENED);
        assert!(!shells.shells.values().next().unwrap().keep, "that's another permission");
        shells.reap(&home.access, NOW);
        assert_eq!(shells.shells.len(), 1);
        home.share(&guest, "screen.watch,scripts.run@user", &[]);
        shells.reap(&home.access, NOW);
        assert!(shells.shells.is_empty());
    }

    #[test]
    fn the_login_shell_goes_first_and_the_rest_are_shells() {
        let listed = "# comment\n/bin/sh\n/bin/bash\n/usr/bin/bash\n/usr/bin/git-shell\n/bin/zsh\n";
        let names = |login: &str| {
            offered(Path::new(login), false, listed, |path| path != Path::new("/bin/zsh")).into_iter().collect::<Vec<_>>()
        };
        assert_eq!(names("/usr/bin/bash"), [(LOGIN.into(), "/usr/bin/bash".into())]);
        assert_eq!(names("/usr/sbin/nologin"), [("bash".into(), "/bin/bash".into())]);
    }
}
