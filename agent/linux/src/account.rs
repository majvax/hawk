//! Whose shells, scripts and screen these are. As a service the agent is root,
//! and what it starts for viewers is one of the computer's accounts': of whoever
//! is signed in at the screen, as on Windows, or of one by its name. Which,
//! their permissions say. Never root's that way: that's [`As::System`], where the
//! config allows it.

use std::collections::BTreeMap;
use std::ffi::CString;
use std::fmt;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use rustix::process::{Gid, Uid};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::process::Command;

use crate::access::Admission;

const PASSWD: &str = "/etc/passwd";
/// Says from which number on accounts are people's.
const LOGIN_DEFS: &str = "/etc/login.defs";
/// Who owns what belongs to nobody here.
const NOBODYS: u32 = 65534;
/// Named to a viewer. Others there may still be asked for by name.
const MAX_OFFERED: usize = 200;
pub const NOBODY: &str = "nobody is signed in on this computer";
/// Where logind keeps who is signed in, and elogind too. Its own library reads
/// the same files.
const LOGIND: &str = "/run/systemd";
/// What of a service's environment is the computer's, and not the service's.
const COMPUTERS: [&str; 4] = ["PATH", "LANG", "LANGUAGE", "TZ"];
/// What only concerns the agent, or would tell a program it's the service.
const NOT_PASSED_ON: [&str; 9] = [
    "INVOCATION_ID", "JOURNAL_STREAM", "LISTEN_FDNAMES", "LISTEN_FDS", "LISTEN_PID", "MANAGERPID", "NOTIFY_SOCKET",
    "STATE_DIRECTORY", "SYSTEMD_EXEC_PID",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub name: String,
    pub uid: u32,
    gid: u32,
    pub home: PathBuf,
    /// The login shell; what it says, whether or not that's one.
    pub login: PathBuf,
}

/// As whom something is asked for, in the words of the protocol and of
/// permissions: `user`, `account:NAME` or `system`.
#[derive(Debug, Default, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum As {
    /// Whoever is signed in at the screen.
    #[default]
    User,
    Named(String),
    /// Root.
    System,
}

impl As {
    /// Nothing said is the signed-in user.
    pub fn parse(asked: Option<&str>) -> Result<Self, &'static str> {
        match asked {
            None | Some("user") => Ok(Self::User),
            Some("system") => Ok(Self::System),
            Some(other) => match other.strip_prefix("account:") {
                Some(name) if !name.is_empty() => Ok(Self::Named(name.to_owned())),
                _ => Err("the machine doesn't know that account"),
            },
        }
    }
}

impl fmt::Display for As {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::User => f.write_str("user"),
            Self::Named(name) => write!(f, "account:{name}"),
            Self::System => f.write_str("system"),
        }
    }
}

impl TryFrom<String> for As {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        Self::parse(Some(&text))
    }
}

impl From<As> for String {
    fn from(account: As) -> Self {
        account.to_string()
    }
}

/// Whom programs can be started as.
#[derive(Debug, Clone)]
pub enum Accounts {
    /// The user the agent runs as, and nobody else.
    Own(Account),
    Service,
}

impl Account {
    /// From a line of /etc/passwd.
    fn parse(line: &str) -> Option<Self> {
        let fields: Vec<&str> = line.trim_end().split(':').collect();
        let &[name, _, uid, gid, _, home, login] = fields.as_slice() else { return None };
        let (uid, gid) = (uid.parse().ok()?, gid.parse().ok()?);
        let login = if login.is_empty() { "/bin/sh" } else { login };
        (!name.is_empty()).then(|| Self { name: name.to_owned(), uid, gid, home: home.into(), login: login.into() })
    }

    /// By name or number. One that isn't in /etc/passwd (LDAP, homed) the
    /// system is asked for.
    pub fn find(who: &str) -> Option<Self> {
        let wanted = |account: &Self| account.name == who || account.uid.to_string() == who;
        let known = std::fs::read_to_string(PASSWD).unwrap_or_default();
        known.lines().filter_map(Self::parse).find(wanted).or_else(|| {
            let told = std::process::Command::new("getent").args(["passwd", "--", who]).output().ok()?;
            Self::parse(&String::from_utf8(told.stdout).ok()?).filter(wanted)
        })
    }

    /// The one this runs as.
    pub fn own() -> Result<Self, String> {
        let uid = rustix::process::geteuid().as_raw();
        let var = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
        Self::find(&uid.to_string())
            .or_else(|| {
                let gid = rustix::process::getegid().as_raw();
                let login = var("SHELL").unwrap_or_else(|| "/bin/sh".to_owned()).into();
                Some(Self { name: var("USER")?, uid, gid, home: var("HOME")?.into(), login })
            })
            .ok_or_else(|| "this user has no name".to_owned())
    }

    /// Whether it's whoever the agent runs as anyway.
    pub fn is_own(&self) -> bool {
        self.uid == rustix::process::geteuid().as_raw()
    }

    /// Whether it's somebody's, to sign in to: not root's, nor a service's.
    fn is_a_persons(&self) -> bool {
        static FIRST: OnceLock<u32> = OnceLock::new();
        let first = *FIRST.get_or_init(|| first_persons(&std::fs::read_to_string(LOGIN_DEFS).unwrap_or_default()));
        let login = self.login.file_name().unwrap_or_default();
        self.uid >= first.max(1) && self.uid != NOBODYS && login != "nologin" && login != "false"
    }

    /// The groups it's in besides its own.
    fn groups(&self) -> Vec<Gid> {
        let told = std::process::Command::new("id").args(["-G", "--", &self.name]).output();
        let told = told.map(|told| String::from_utf8_lossy(&told.stdout).into_owned()).unwrap_or_default();
        let mut groups: Vec<u32> = told.split_whitespace().filter_map(|group| group.parse().ok()).collect();
        if groups.is_empty() {
            groups.push(self.gid);
        }
        groups.into_iter().map(Gid::from_raw).collect()
    }

    /// Has the command run as this account, in its home and with its
    /// environment.
    pub fn enter(&self, command: &mut Command) {
        let service = rustix::process::geteuid().is_root();
        if service {
            command.env_clear();
            command.envs(std::env::vars_os().filter(|(name, _)| {
                name.to_str().is_some_and(|name| name.starts_with("LC_") || COMPUTERS.contains(&name))
            }));
            command.env("USER", &self.name).env("LOGNAME", &self.name).env("SHELL", &self.login);
            // What the desktop, and `systemctl --user`, are reached through.
            let runtime = format!("/run/user/{}", self.uid);
            if Path::new(&runtime).is_dir() {
                command.env("DBUS_SESSION_BUS_ADDRESS", format!("unix:path={runtime}/bus")).env("XDG_RUNTIME_DIR", runtime);
            }
        } else {
            for variable in NOT_PASSED_ON {
                command.env_remove(variable);
            }
        }
        command.env("HOME", &self.home);
        let change = (service && !self.is_own()).then(|| (self.groups(), Gid::from_raw(self.gid), Uid::from_raw(self.uid)));
        let home = CString::new(self.home.as_os_str().as_bytes()).unwrap_or_default();
        // SAFETY: it runs between fork and exec, where only system calls are
        // allowed: these are, on what was made ready before. The process has
        // one thread by then, so what's changed for a thread is for all of it.
        unsafe {
            command.pre_exec(move || {
                if let Some((groups, gid, uid)) = &change {
                    rustix::thread::set_thread_groups(groups)?;
                    rustix::thread::set_thread_res_gid(*gid, *gid, *gid)?;
                    rustix::thread::set_thread_res_uid(*uid, *uid, *uid)?;
                }
                // Only now, as root may not be let in where the user is.
                rustix::process::chdir(home.as_c_str()).or_else(|_| rustix::process::chdir(c"/"))?;
                Ok(())
            });
        }
    }
}

impl Accounts {
    /// The number of whoever sits at the screen; None for nobody, and for root.
    pub fn at_the_screen(&self) -> Option<u32> {
        match self {
            Self::Own(account) => Some(account.uid),
            Self::Service => signed_in(Path::new(LOGIND)).map(|(_, uid)| uid),
        }
    }

    /// Theirs at the screen, by logind's name for it.
    pub fn session(&self) -> Option<String> {
        match self {
            Self::Own(_) => None,
            Self::Service => signed_in(Path::new(LOGIND)).map(|(session, _)| session),
        }
    }

    /// Whoever is signed in now.
    pub fn user(&self) -> Option<Account> {
        match self {
            Self::Own(account) => Some(account.clone()),
            Self::Service => self.at_the_screen().and_then(|uid| Account::find(&uid.to_string())),
        }
    }

    /// A person's account, by its name and not its number.
    fn named(&self, name: &str) -> Option<Account> {
        let found = match self {
            Self::Own(account) => Some(account.clone()),
            Self::Service => Account::find(name),
        };
        found.filter(|account| account.name == name && account.is_a_persons())
    }

    /// Whether they may is another question.
    pub fn get(&self, account: &As) -> Result<Account, &'static str> {
        match (account, self) {
            (As::User, _) => self.user().ok_or(NOBODY),
            (As::Named(name), _) => self.named(name).ok_or("this machine has no account of that name to use"),
            (As::System, Self::Own(_)) => Err("this machine's agent doesn't run as root"),
            (As::System, Self::Service) => Account::find("0").ok_or("this computer has no root"),
        }
    }

    /// The accounts they may do one of these things as. Of the signed-in user,
    /// only that they may, while there's none.
    pub fn offered(&self, who: &Admission, permissions: &[&str], root: bool) -> Vec<(As, Option<Account>)> {
        let may = |account: &As| permissions.iter().any(|permission| who.may_as(permission, account));
        let mut people: BTreeMap<String, Account> = BTreeMap::new();
        if matches!(self, Self::Service) {
            let known = std::fs::read_to_string(PASSWD).unwrap_or_default();
            let theirs = known.lines().filter_map(Account::parse).filter(Account::is_a_persons);
            people.extend(theirs.map(|account| (account.name.clone(), account)));
        }
        // Of the ones that aren't in the file, those they were given.
        let given = who.permissions.iter().filter_map(|permission| permission.split_once("@account:")).map(|(_, name)| name);
        for name in given.chain(who.signed_in.iter().map(String::as_str)) {
            if !people.contains_key(name) && let Some(account) = self.named(name) {
                people.insert(name.to_owned(), account);
            }
        }
        let people = people.into_iter().map(|(name, account)| (As::Named(name), Some(account)));
        let people = people.filter(|(account, _)| may(account)).take(MAX_OFFERED);
        let system = self.get(&As::System).ok().filter(|_| root && may(&As::System)).map(|root| (As::System, Some(root)));
        let user = may(&As::User).then(|| (As::User, self.user()));
        user.into_iter().chain(people).chain(system).collect()
    }

    /// Whether they may end what runs as this user.
    pub fn may_as_uid(&self, who: &Admission, permission: &str, uid: u32) -> bool {
        if who.may_as(permission, &As::User) && self.user().is_some_and(|user| user.uid == uid) {
            return true;
        }
        let account = Account::find(&uid.to_string()).filter(Account::is_a_persons);
        account.is_some_and(|account| who.may_as(permission, &As::Named(account.name)))
    }
}

/// As viewers get them.
pub fn shown(offered: &[(As, Option<Account>)]) -> Value {
    let shown = |(id, account): &(As, Option<Account>)| json!({ "id": id, "name": account.as_ref().map(|it| &it.name) });
    offered.iter().map(shown).collect()
}

/// What /etc/login.defs has for UID_MIN.
fn first_persons(defs: &str) -> u32 {
    let said = defs.lines().rev().find_map(|line| {
        let mut words = line.split_whitespace();
        (words.next() == Some("UID_MIN")).then(|| words.next()?.parse().ok()).flatten()
    });
    said.unwrap_or(1000)
}

/// The session shown on this computer's screen, and the number of its user. Not
/// the sign-in screen's own.
fn signed_in(logind: &Path) -> Option<(String, u32)> {
    let read = |file: PathBuf| -> Option<BTreeMap<String, String>> {
        let text = std::fs::read_to_string(file).ok()?;
        Some(text.lines().filter_map(|line| line.split_once('=')).map(|(key, value)| (key.into(), value.into())).collect())
    };
    let seat = read(logind.join("seats/seat0"))?;
    let id = seat.get("ACTIVE").filter(|id| !id.is_empty() && !id.contains('/'))?;
    let session = read(logind.join("sessions").join(id))?;
    // "user", "user-light" and so on; others are "greeter" and "lock-screen".
    session.get("CLASS").filter(|class| class.starts_with("user"))?;
    let uid = session.get("UID")?.parse().ok().filter(|uid| *uid != 0)?;
    Some((id.clone(), uid))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::access::tests::admission;
    use crate::state::tests::Scratch;

    /// Whoever runs the tests, somewhere nothing can be written, a shell's
    /// history included.
    pub fn me() -> Accounts {
        Accounts::Own(Account { home: "/proc".into(), login: "/bin/sh".into(), ..Account::own().unwrap() })
    }

    #[test]
    fn accounts_are_found_by_name_and_number() {
        let line = "sam:x:1000:984:Sam,,,:/home/sam:/usr/bin/zsh";
        let sam = Account { name: "sam".into(), uid: 1000, gid: 984, home: "/home/sam".into(), login: "/usr/bin/zsh".into() };
        assert_eq!(Account::parse(line), Some(sam));
        assert_eq!(Account::parse("sam:x:1:1::/:").unwrap().login, Path::new("/bin/sh"));
        for bad in ["", "sam", "sam:x:one:1::/:", ":x:1:1::/:", "+::::::"] {
            assert_eq!(Account::parse(bad), None, "{bad}");
        }
        assert_eq!(Account::find("root"), Account::find("0"));
        assert_eq!(Account::find("0").unwrap().uid, 0);
        assert_eq!(Account::find("nobody has this name"), None);
        assert_eq!(Account::find("--help"), None);
    }

    #[test]
    fn who_is_signed_in_is_whose_session_is_shown() {
        let scratch = Scratch::new("logind");
        let write = |file: &str, text: &str| {
            std::fs::create_dir_all(scratch.0.join(file).parent().unwrap()).unwrap();
            std::fs::write(scratch.0.join(file), text).unwrap();
        };
        assert_eq!(signed_in(&scratch.0), None);
        write("seats/seat0", "# private\nIS_SEAT0=1\nACTIVE=3\nACTIVE_UID=1000\nSESSIONS=c1 3\n");
        assert_eq!(signed_in(&scratch.0), None);
        write("sessions/3", "UID=1000\nCLASS=user\nTYPE=wayland\nSTATE=active\n");
        assert_eq!(signed_in(&scratch.0), Some(("3".into(), 1000)));
        // The sign-in screen has a session too, and root isn't for viewers.
        write("sessions/3", "UID=969\nCLASS=greeter\n");
        assert_eq!(signed_in(&scratch.0), None);
        write("sessions/3", "UID=0\nCLASS=user\n");
        assert_eq!(signed_in(&scratch.0), None);
        write("seats/seat0", "IS_SEAT0=1\n");
        assert_eq!(signed_in(&scratch.0), None);
    }

    #[test]
    fn an_account_by_name_is_a_persons() {
        let first = first_persons("# UID_MIN 5\nUID_MIN\t\t\t 1000\nSYS_UID_MIN 201\n").max(1);
        assert_eq!((first, first_persons("")), (1000, 1000));
        let account = |line: &str| Account::parse(line).unwrap().is_a_persons();
        assert!(account("sam:x:60001:984::/home/sam:/bin/sh"));
        for not in ["toor:x:0:0::/root:/bin/sh", "http:x:33:33::/srv/http:/bin/sh", "nobody:x:65534:65534::/:/bin/sh",
            "build:x:30001:30000::/:/usr/bin/nologin", "off:x:60002:984::/home/off:/bin/false"]
        {
            assert!(!account(not), "{not}");
        }
        let named = |name: &str| Accounts::Service.get(&As::Named(name.into()));
        assert!(named("root").is_err() && named("0").is_err() && named("nobody").is_err() && named("").is_err());
        assert_eq!(Accounts::Service.get(&As::System).unwrap().uid, 0);
        assert!(me().get(&As::System).is_err() && me().get(&As::User).is_ok());
        assert!(me().get(&As::Named("somebody else".into())).is_err());
    }

    #[test]
    fn they_are_offered_the_accounts_they_may_use() {
        let offered = |permissions: &str, root: bool| {
            let who = admission("guest", permissions == "owner", permissions);
            Accounts::Service.offered(&who, &["terminal.open", "scripts.run"], root)
        };
        let ids = |offered: &[(As, Option<Account>)]| offered.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&offered("scripts.run@user,terminal.open@account:root", true)), [As::User]);
        assert!(offered("files.see@user,screen.watch", true).is_empty());
        assert_eq!(ids(&offered("terminal.open@system", true)), [As::System]);
        assert!(offered("terminal.open@system", false).is_empty(), "the config doesn't allow it");
        let all = offered("owner", true);
        assert_eq!((&all[0].0, &all.last().unwrap().0), (&As::User, &As::System));
        for (id, account) in &all[1..all.len() - 1] {
            let account = account.as_ref().unwrap();
            assert!(*id == As::Named(account.name.clone()) && account.is_a_persons());
            assert_eq!(ids(&offered(&format!("terminal.open@{id}"), true)), std::slice::from_ref(id));
        }
        assert_eq!(shown(&all[all.len() - 1..]), json!([{ "id": "system", "name": "root" }]));
    }

    #[test]
    fn as_whom_is_said_as_permissions_say_it() {
        for text in ["user", "account:CORP\\helper desk", "system"] {
            assert_eq!(As::parse(Some(text)).unwrap().to_string(), text);
        }
        assert_eq!(As::parse(None), Ok(As::User));
        for bad in ["", "root", "any", "password", "account:", "account"] {
            assert!(As::parse(Some(bad)).is_err(), "{bad}");
        }
    }
}
