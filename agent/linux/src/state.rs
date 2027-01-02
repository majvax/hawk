//! What the agent keeps between runs, in a folder only root can read:
//! which machine it is and its key (`machine.json`), what it allows
//! (`config.toml`), its fleet's list of changes (`fleet.jsonl`) and what that
//! doesn't say (`access.json`), how much of it someone here accepted
//! (`accepted`), how busy the computer has been (`metrics.bin`) and when to
//! say so (`alerts.json`), and the scripts it was sent, with what came of them
//! (`scripts/`). And what it's doing now (`status.json`).

use std::fs::{self, DirBuilder, File, OpenOptions, TryLockError};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use hawk_client::account::Identity;
use hawk_client::crypto::{from_base64, to_base64};
use hawk_client::statement::Signed;
use hawk_client::tls::Pin;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::config::ConfigFile;

const MACHINE: &str = "machine.json";
const ACCESS: &str = "access.json";
/// A signed change on each line, so that one more is written without the rest.
const FLEET: &str = "fleet.jsonl";
const ACCEPTED: &str = "accepted";
const LOCK: &str = "lock";
const METRICS: &str = "metrics.bin";
const ALERTS: &str = "alerts.json";
const SCRIPTS: &str = "scripts";
const CONFIG: &str = "config.toml";
const MAILBOX: &str = "mailbox.json";
/// As setup/src/agent_status.rs reads it.
const STATUS: &str = "status.json";

/// An enrolled machine. Where its relay is, its config says.
pub struct Machine {
    pub pin: Option<Pin>,
    /// The relay's name for it.
    pub id: String,
    pub key: Identity,
}

#[derive(Serialize, Deserialize)]
struct Stored {
    pin: Option<String>,
    id: String,
    private_key: String,
    public_key: String,
}

/// Where it is, and its config.
#[derive(Debug, Clone)]
pub struct Paths {
    pub state: PathBuf,
    pub config: PathBuf,
}

/// The service's.
pub const SERVICE_STATE: &str = "/var/lib/hawk-agent";
pub const SERVICE_CONFIG: &str = "/etc/hawk-agent";

pub struct Folder {
    path: PathBuf,
    config: PathBuf,
    /// Held for as long as the agent runs: two of them would keep taking the
    /// relay's connection from each other.
    _lock: File,
}

impl Paths {
    /// All in one folder.
    pub fn within(state: PathBuf) -> Self {
        Self { config: state.join(CONFIG), state }
    }

    /// Root's are the service's; anyone else's are theirs, in their home.
    pub fn usual() -> Result<Self, String> {
        if rustix::process::geteuid().is_root() {
            return Ok(Self { state: SERVICE_STATE.into(), config: Path::new(SERVICE_CONFIG).join(CONFIG) });
        }
        let from = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|path| path.is_absolute());
        from("XDG_STATE_HOME")
            .map(|state| state.join("hawk-agent"))
            .or_else(|| from("HOME").map(|home| home.join(".local/state/hawk-agent")))
            .map(Self::within)
            .ok_or_else(|| "no HOME to keep the machine's key in; say where with --state".to_owned())
    }
}

impl Folder {
    pub fn open(paths: &Paths) -> Result<Self, String> {
        let path = paths.state.as_path();
        let failed = |error: std::io::Error| format!("{}: {error}", path.display());
        DirBuilder::new().recursive(true).mode(0o700).create(path).map_err(failed)?;
        let folder = fs::metadata(path).map_err(failed)?;
        // Whoever can write here decides who gets a shell.
        if folder.uid() != rustix::process::geteuid().as_raw() || folder.mode() & 0o022 != 0 {
            return Err(format!("{}: it has to be this user's, and writable by nobody else", path.display()));
        }
        let lock = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .mode(0o600)
            .open(path.join(LOCK))
            .map_err(failed)?;
        match lock.try_lock() {
            Ok(()) => Ok(Self { path: path.to_owned(), config: paths.config.clone(), _lock: lock }),
            Err(TryLockError::WouldBlock) => Err("hawk-agent is already running here; stop it first".to_owned()),
            Err(TryLockError::Error(error)) => Err(failed(error)),
        }
    }

    pub fn machine(&self) -> Result<Option<Machine>, String> {
        Self::peek(&self.path)
    }

    /// The machine kept at `path`, whether or not the agent is running.
    pub fn peek(path: &Path) -> Result<Option<Machine>, String> {
        let path = path.join(MACHINE);
        let Some(stored) = read::<Stored>(&path)? else { return Ok(None) };
        let read = || {
            let public_key = from_base64(&stored.public_key).ok()?;
            Some(Machine {
                pin: match &stored.pin {
                    Some(pin) => Some(Pin::parse(pin)?),
                    None => None,
                },
                id: stored.id.clone(),
                key: Identity::from_pkcs8(&from_base64(&stored.private_key).ok()?, &public_key).ok()?,
            })
        };
        read().map(Some).ok_or_else(|| format!("{} is damaged; enroll again", path.display()))
    }

    /// Becomes `machine`, of the fleet that starts with `first`, and forgets
    /// the last one's.
    pub fn enroll(&self, machine: &Machine, first: &Signed) -> Result<(), String> {
        for old in [ACCESS, ACCEPTED, FLEET, METRICS, ALERTS] {
            match fs::remove_file(self.path.join(old)) {
                Err(error) if error.kind() != ErrorKind::NotFound => return Err(format!("{old}: {error}")),
                _ => {}
            }
        }
        match fs::remove_dir_all(self.path.join(SCRIPTS)) {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(format!("{SCRIPTS}: {error}")),
            _ => {}
        }
        // Before the rest: a machine without it wouldn't know whose it is.
        self.add_changes(std::slice::from_ref(first))?;
        self.write(
            MACHINE,
            &Stored {
                pin: machine.pin.map(|pin| pin.to_string()),
                id: machine.id.clone(),
                private_key: to_base64(machine.key.to_pkcs8()),
                public_key: to_base64(machine.key.public_key()),
            },
        )
    }

    pub fn config(&self) -> ConfigFile {
        ConfigFile(self.config.clone())
    }

    /// Where the computer's numbers go.
    pub fn metrics(&self) -> PathBuf {
        self.path.join(METRICS)
    }

    /// And what its owner wants to be told about.
    pub fn alerts(&self) -> PathBuf {
        self.path.join(ALERTS)
    }

    /// And the scripts it was sent.
    pub fn scripts(&self) -> Result<ScriptFolder, String> {
        let path = self.path.join(SCRIPTS);
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&path)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        Ok(ScriptFolder { path })
    }

    /// The changes to its fleet that are known here, up to the first that can't
    /// be read: one cut off as it was written, say. The relay has the rest.
    /// With none at all there's no telling whose this machine is.
    pub fn changes(&self) -> Result<Vec<Signed>, String> {
        Self::peek_changes(&self.path)
    }

    /// Those kept at `path`, whether or not the agent is running.
    pub fn peek_changes(path: &Path) -> Result<Vec<Signed>, String> {
        let path = path.join(FLEET);
        let text = fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        let whole = text.split_inclusive(|&byte| byte == b'\n').filter(|line| line.ends_with(b"\n"));
        let changes: Vec<Signed> = whole.map_while(|line| serde_json::from_slice(line).ok()).collect();
        if changes.is_empty() { Err(format!("{} is damaged; enroll again", path.display())) } else { Ok(changes) }
    }

    /// Drops what comes after the first `count` changes, so that what's added
    /// follows them.
    pub fn keep_changes(&self, count: usize) -> Result<(), String> {
        let path = self.path.join(FLEET);
        let cut = || {
            let text = fs::read(&path)?;
            let kept: usize = text.split_inclusive(|&byte| byte == b'\n').take(count).map(<[u8]>::len).sum();
            if kept < text.len() {
                tracing::warn!("some of this machine's fleet's changes weren't kept whole; the relay has them");
                let file = OpenOptions::new().write(true).open(&path)?;
                file.set_len(kept as u64)?;
                file.sync_all()?;
            }
            Ok(())
        };
        cut().map_err(|error: std::io::Error| format!("{}: {error}", path.display()))
    }

    /// Returns once they're on the disk.
    pub fn add_changes(&self, changes: &[Signed]) -> Result<(), String> {
        let path = self.path.join(FLEET);
        let lines: String =
            changes.iter().map(|change| serde_json::to_string(change).expect("a change is plain data") + "\n").collect();
        let written = || {
            let mut file = OpenOptions::new().create(true).append(true).mode(0o600).open(&path)?;
            file.write_all(lines.as_bytes())?;
            file.sync_all()
        };
        written().map_err(|error| format!("{}: {error}", path.display()))
    }

    /// Nothing yet is fine. Something unreadable isn't: it could be hiding
    /// that a share was used up.
    pub fn notes<T: DeserializeOwned + Default>(&self) -> Result<T, String> {
        Ok(read(&self.path.join(ACCESS))?.unwrap_or_default())
    }

    /// The change up to which someone at this machine accepted what waits, said
    /// once.
    pub fn accepted(&self) -> Option<u64> {
        let path = self.path.join(ACCEPTED);
        let number = fs::read_to_string(&path).ok()?;
        if let Err(error) = fs::remove_file(&path) {
            tracing::warn!("{}: {error}", path.display());
        }
        number.trim().parse().ok()
    }

    /// Says that for the agent that's running with the state at `path`.
    pub fn accept(path: &Path, number: u64) -> Result<(), String> {
        write(&path.join(ACCEPTED), number.to_string().as_bytes())
    }

    /// The notes kept at `path`, whether or not the agent is running.
    pub fn peek_notes<T: DeserializeOwned + Default>(path: &Path) -> Result<T, String> {
        Ok(read(&path.join(ACCESS))?.unwrap_or_default())
    }

    pub fn save_notes(&self, notes: &impl Serialize) -> Result<(), String> {
        self.write(ACCESS, notes)
    }

    /// What it's doing, for hawk-setup: it waits for this after an update before it
    /// calls that one good.
    pub fn say(&self, state: &str, detail: &str) {
        let at = crate::access::unix_seconds();
        let status = json!({ "state": state, "detail": detail, "version": env!("CARGO_PKG_VERSION"), "at": at });
        if let Err(why) = self.write(STATUS, &status) {
            tracing::warn!("{why}");
        }
    }

    fn write(&self, name: &str, value: &impl Serialize) -> Result<(), String> {
        write(&self.path.join(name), &serde_json::to_vec_pretty(value).expect("the state is plain data"))
    }
}

/// Runs by number: what's known of each (`.json`), the script itself, and
/// what it printed (`.out`). Schedules by theirs, script and all (`.schedule`).
/// And what those left for this computer are sealed for (`mailbox.json`).
pub struct ScriptFolder {
    path: PathBuf,
}

impl ScriptFolder {
    fn file(&self, run: u64, kind: &str) -> PathBuf {
        self.path.join(format!("{run}.{kind}"))
    }

    /// The runs that can be read, in no order.
    pub fn load<T: DeserializeOwned>(&self) -> Vec<(u64, T)> {
        self.load_all(".json")
    }

    /// And the schedules.
    pub fn schedules<T: DeserializeOwned>(&self) -> Vec<(u64, T)> {
        self.load_all(".schedule")
    }

    fn load_all<T: DeserializeOwned>(&self, ending: &str) -> Vec<(u64, T)> {
        let files = fs::read_dir(&self.path).into_iter().flatten().flatten().map(|entry| entry.path());
        let run = |path: PathBuf| {
            let number = path.file_name()?.to_str()?.strip_suffix(ending)?.parse().ok()?;
            match read(&path) {
                Ok(run) => Some((number, run?)),
                Err(error) => {
                    tracing::warn!("passing over a script's record: {error}");
                    None
                }
            }
        };
        files.filter_map(run).collect()
    }

    pub fn save(&self, run: u64, record: &impl Serialize) -> Result<(), String> {
        write(&self.file(run, "json"), &serde_json::to_vec_pretty(record).expect("a record is plain data"))
    }

    pub fn save_schedule(&self, number: u64, schedule: &impl Serialize) -> Result<(), String> {
        write(&self.file(number, "schedule"), &serde_json::to_vec(schedule).expect("a schedule is plain data"))
    }

    pub fn remove_schedule(&self, number: u64) -> Result<(), String> {
        let path = self.file(number, "schedule");
        fs::remove_file(&path).map_err(|error| format!("{}: {error}", path.display()))
    }

    /// Nothing yet, or nothing that can be read, is an empty one: what was
    /// sealed for it doesn't open any more.
    pub fn mailbox<T: DeserializeOwned + Default>(&self) -> T {
        read(&self.path.join(MAILBOX)).unwrap_or_else(|error| {
            tracing::warn!("starting a new mailbox: {error}");
            None
        }).unwrap_or_default()
    }

    pub fn save_mailbox(&self, mailbox: &impl Serialize) -> Result<(), String> {
        write(&self.path.join(MAILBOX), &serde_json::to_vec(mailbox).expect("a mailbox is plain data"))
    }

    pub fn script(&self, run: u64) -> PathBuf {
        self.file(run, "script")
    }

    pub fn save_script(&self, run: u64, script: &[u8]) -> Result<(), String> {
        write(&self.script(run), script)
    }

    /// Empty if it's gone.
    pub fn output(&self, run: u64) -> Vec<u8> {
        fs::read(self.file(run, "out")).unwrap_or_default()
    }

    pub fn save_output(&self, run: u64, output: &[u8]) -> Result<(), String> {
        write(&self.file(run, "out"), output)
    }

    pub fn remove(&self, run: u64) {
        for kind in ["json", "script", "out"] {
            let _ = fs::remove_file(self.file(run, kind));
        }
    }
}

/// Whole or not at all, whatever happens meanwhile.
pub fn write(path: &Path, contents: &[u8]) -> Result<(), String> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp");
    let written = || {
        let mut file = OpenOptions::new().create(true).write(true).truncate(true).mode(0o600).open(&temporary)?;
        file.write_all(contents)?;
        file.sync_all()?;
        fs::rename(&temporary, path)
    };
    written().map_err(|error| format!("{}: {error}", path.display()))
}

fn read<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, String> {
    match fs::read(path) {
        Ok(json) => serde_json::from_slice(&json).map(Some).map_err(|error| format!("{}: {error}", path.display())),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("{}: {error}", path.display())),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// A folder of its own for a test, gone with it.
    pub struct Scratch(pub PathBuf);

    impl Scratch {
        pub fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("hawk-agent-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            Self(path)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_machine_comes_back_as_it_was_and_only_for_its_user() {
        let scratch = Scratch::new("state");
        let folder = Folder::open(&Paths::within(scratch.0.clone())).unwrap();
        assert!(folder.machine().unwrap().is_none());
        folder.save_notes(&vec![1]).unwrap();
        let change = |text: &str| Signed { statement: format!("hawk-fleet-v1\n{text}"), signature: "c2ln".into() };
        folder.add_changes(&[change("another's")]).unwrap();
        let machine = Machine {
            pin: Pin::parse(&to_base64(&[7; 32])),
            id: "m1".into(),
            key: Identity::generate(),
        };
        folder.enroll(&machine, &change("first")).unwrap();
        let back = folder.machine().unwrap().unwrap();
        assert_eq!((back.pin, back.id), (machine.pin, machine.id));
        assert_eq!(back.key.public_key(), machine.key.public_key());
        // Another fleet's changes mean nothing now.
        assert_eq!(folder.notes::<Vec<u8>>().unwrap(), Vec::<u8>::new());
        assert_eq!(folder.changes().unwrap(), [change("first")]);
        folder.add_changes(&[change("second"), change("third")]).unwrap();
        // The power went while it wrote the next.
        let list = scratch.0.join(FLEET);
        let mut file = OpenOptions::new().append(true).open(&list).unwrap();
        file.write_all(b"{\"statement\":").unwrap();
        assert_eq!(folder.changes().unwrap().len(), 3);
        folder.keep_changes(3).unwrap();
        folder.add_changes(&[change("fourth")]).unwrap();
        assert_eq!(folder.changes().unwrap().last(), Some(&change("fourth")));
        // Or something else happened to one, and it goes on from before that.
        file.write_all(b"\xff\xfe\n").unwrap();
        folder.add_changes(&[change("sixth")]).unwrap();
        assert_eq!(folder.changes().unwrap().len(), 4);
        folder.keep_changes(3).unwrap();
        folder.add_changes(&[change("another fourth")]).unwrap();
        assert_eq!(folder.changes().unwrap()[2..], [change("third"), change("another fourth")]);
        let mode = |path: &Path| fs::metadata(path).unwrap().mode() & 0o777;
        assert_eq!([&scratch.0, &scratch.0.join(MACHINE), &list].map(|path| mode(path)), [0o700, 0o600, 0o600]);

        assert!(Folder::open(&Paths::within(scratch.0.clone())).is_err_and(|error| error.contains("already running")));
        drop(folder);
        fs::set_permissions(&scratch.0, fs::Permissions::from_mode(0o777)).unwrap();
        assert!(Folder::open(&Paths::within(scratch.0.clone())).is_err());
    }

    #[test]
    fn a_damaged_file_is_not_taken_for_an_empty_one() {
        let scratch = Scratch::new("damaged");
        let folder = Folder::open(&Paths::within(scratch.0.clone())).unwrap();
        fs::write(scratch.0.join(ACCESS), "{").unwrap();
        fs::write(scratch.0.join(MACHINE), "{}").unwrap();
        fs::write(scratch.0.join(FLEET), "{\n").unwrap();
        assert!(folder.notes::<Vec<u8>>().is_err());
        assert!(folder.changes().is_err());
        assert!(folder.machine().is_err());
    }
}
