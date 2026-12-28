//! Whose shells, scripts and screen these are. As a service the agent is root,
//! and what it starts for viewers is the user's who is signed in at the
//! screen, as on Windows; or of the one the config names, while nobody is.
//! Never root's, but for the owner and where the config allows it.

use std::collections::BTreeMap;
use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use rustix::process::{Gid, Uid};
use tokio::process::Command;

const PASSWD: &str = "/etc/passwd";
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

/// Whom programs can be started as.
#[derive(Debug, Clone)]
pub enum Accounts {
    /// The user the agent runs as, and nobody else.
    Own(Account),
    Service {
        /// While nobody is signed in.
        otherwise: Option<String>,
    },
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
            Self::Service { .. } => signed_in(Path::new(LOGIND)),
        }
    }

    /// Whom shells and scripts are for now.
    pub fn user(&self) -> Option<Account> {
        match self {
            Self::Own(account) => Some(account.clone()),
            Self::Service { otherwise } => self
                .at_the_screen()
                .and_then(|uid| Account::find(&uid.to_string()))
                .or_else(|| Account::find(otherwise.as_deref()?).filter(|account| account.uid != 0)),
        }
    }

    pub fn root(&self) -> Option<Account> {
        match self {
            Self::Own(_) => None,
            Self::Service { .. } => Account::find("0"),
        }
    }
}

/// The number of the user whose session is the one shown on this computer's
/// screen. Not the sign-in screen's own.
fn signed_in(logind: &Path) -> Option<u32> {
    let read = |file: PathBuf| -> Option<BTreeMap<String, String>> {
        let text = std::fs::read_to_string(file).ok()?;
        Some(text.lines().filter_map(|line| line.split_once('=')).map(|(key, value)| (key.into(), value.into())).collect())
    };
    let seat = read(logind.join("seats/seat0"))?;
    let session = seat.get("ACTIVE").filter(|id| !id.is_empty() && !id.contains('/'))?;
    let session = read(logind.join("sessions").join(session))?;
    // "user", "user-light" and so on; others are "greeter" and "lock-screen".
    session.get("CLASS").filter(|class| class.starts_with("user"))?;
    session.get("UID")?.parse().ok().filter(|uid| *uid != 0)
}

#[cfg(test)]
pub mod tests {
    use super::*;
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
        assert_eq!(signed_in(&scratch.0), Some(1000));
        // The sign-in screen has a session too, and root isn't for viewers.
        write("sessions/3", "UID=969\nCLASS=greeter\n");
        assert_eq!(signed_in(&scratch.0), None);
        write("sessions/3", "UID=0\nCLASS=user\n");
        assert_eq!(signed_in(&scratch.0), None);
        write("seats/seat0", "IS_SEAT0=1\n");
        assert_eq!(signed_in(&scratch.0), None);
    }

    #[test]
    fn while_nobody_is_signed_in_it_is_who_the_config_says_but_never_root() {
        let named = |name: &str| Accounts::Service { otherwise: Some(name.to_owned()) };
        if signed_in(Path::new(LOGIND)).is_none() {
            assert_eq!(named("nobody").user().map(|account| account.name), Some("nobody".into()));
            assert_eq!(Accounts::Service { otherwise: None }.user(), None);
            assert_eq!(named("root").user(), None);
        }
        assert_eq!(named("nobody").root().unwrap().uid, 0);
        assert_eq!(me().root(), None);
    }
}
