//! What `hawk` keeps between runs: the session, this account's key, and the
//! keys and lists first seen, which later ones are checked against.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::PathBuf;

use hawk_client::vault::{self, VaultError};
use serde::{Deserialize, Serialize};

use crate::system::private_file;

/// Its name in the keyring, beside the app's.
const NAME: &str = "hawk";

/// Instead of the keyring: a file, for computers without one.
pub const FILE: &str = "HAWK_KEEP_IN";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Kept {
    pub relay: String,
    pub pin: Option<String>,
    pub email: String,
    pub session: Option<Session>,
    /// By relay, then the address of an owner, or of someone given access: their
    /// key, in base64.
    pub owners: BTreeMap<String, BTreeMap<String, String>>,
    /// By relay, then the fleet's id: the newest change seen.
    pub lists: BTreeMap<String, BTreeMap<String, u64>>,
    /// By relay, then what the relay knows it by: the codes made here, until
    /// the machine that used one is in its fleet.
    pub codes: BTreeMap<String, BTreeMap<String, Code>>,
}

/// One that adds a machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Code {
    pub code: String,
    /// The top fleet it's for, and the one inside.
    pub fleet: String,
    pub into: String,
    /// Unix seconds.
    pub made: i64,
}

/// The machine may be added well after it used its code.
const CODES_FOR: i64 = 7 * 86_400;

/// Who has it is signed in, and can prove to machines that they're this
/// account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub token: String,
    pub private_key: String,
    pub public_key: String,
}

impl Kept {
    /// The first key seen is the one to go by.
    pub fn owner_seen(&mut self, relay: &str, email: &str, key: String) {
        self.owners.entry(relay.to_owned()).or_default().entry(email.to_owned()).or_insert(key);
    }

    /// They confirmed another.
    pub fn owner_confirmed(&mut self, relay: &str, email: &str, key: String) {
        self.owners.entry(relay.to_owned()).or_default().insert(email.to_owned(), key);
    }

    pub fn list_seen(&mut self, relay: &str, fleet: &str, number: u64) {
        let newest = self.lists.entry(relay.to_owned()).or_default().entry(fleet.to_owned()).or_default();
        *newest = number.max(*newest);
    }

    /// Those that may still be needed.
    pub fn codes(&self, relay: &str, now: i64) -> BTreeMap<String, Code> {
        let mut codes = self.codes.get(relay).cloned().unwrap_or_default();
        codes.retain(|_, code| now - code.made < CODES_FOR);
        codes
    }

    pub fn code_made(&mut self, relay: &str, hash: String, code: Code) {
        let mut codes = self.codes(relay, code.made);
        codes.insert(hash, code);
        self.codes.insert(relay.to_owned(), codes);
    }

    pub fn code_done(&mut self, relay: &str, hash: &str) {
        if let Some(codes) = self.codes.get_mut(relay) {
            codes.remove(hash);
        }
    }
}

enum Place {
    Keyring,
    File(PathBuf),
    /// Gone with this run, since there's no keyring.
    Memory(Box<Kept>),
}

pub struct Store(Place);

impl Store {
    pub fn new() -> Self {
        Self(std::env::var_os(FILE).filter(|path| !path.is_empty()).map_or(Place::Keyring, |path| Place::File(path.into())))
    }

    /// Whether it's still there next time.
    pub fn lasts(&self) -> bool {
        !matches!(self.0, Place::Memory(_))
    }

    pub async fn load(&mut self) -> Result<Kept, String> {
        let text = match &self.0 {
            Place::Memory(kept) => return Ok(Kept::clone(kept)),
            Place::File(path) => match std::fs::read_to_string(path) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                read => Some(read.map_err(|error| format!("{}: {error}", path.display()))?),
            },
            Place::Keyring => match vault::load(NAME).await {
                Err(VaultError::Unavailable(_)) => {
                    self.0 = Place::Memory(Box::default());
                    None
                }
                read => read.map_err(|error| error.to_string())?,
            },
        };
        // What can't be read is as good as nothing: signing in replaces it.
        Ok(text.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default())
    }

    /// Reads it again first: another `hawk` may have changed it.
    pub async fn change(&mut self, change: impl FnOnce(&mut Kept)) -> Result<(), String> {
        let before = self.load().await?;
        let mut kept = before.clone();
        change(&mut kept);
        if kept == before {
            return Ok(());
        }
        let text = serde_json::to_string(&kept).expect("it's plain data");
        match &mut self.0 {
            Place::Memory(memory) => **memory = kept,
            Place::File(path) => write(path, &text).map_err(|error| format!("{}: {error}", path.display()))?,
            Place::Keyring => vault::store(NAME, Some(&text)).await.map_err(|error| error.to_string())?,
        }
        Ok(())
    }
}

/// For this user alone, and in two steps: a crash leaves the old one or the
/// new one.
fn write(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".new");
    let new = path.with_file_name(name);
    let _ = std::fs::remove_file(&new);
    let mut file = private_file(&new, true)?;
    file.write_all(text.as_bytes())?;
    // Windows doesn't rename what's open.
    drop(file);
    std::fs::rename(new, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_key_and_the_newest_list_count() {
        let mut kept = Kept::default();
        kept.owner_seen("r", "a@example.com", "first".into());
        kept.owner_seen("r", "a@example.com", "second".into());
        kept.list_seen("r", "f", 7);
        kept.list_seen("r", "f", 3);
        assert_eq!(kept.owners["r"]["a@example.com"], "first");
        assert_eq!(kept.lists["r"]["f"], 7);
    }

    #[test]
    fn codes_stay_for_a_week_or_until_theyre_used() {
        let mut kept = Kept::default();
        let code = |made| Code { code: "C".into(), fleet: "f".into(), into: "f".into(), made };
        kept.code_made("r", "old".into(), code(0));
        kept.code_made("r", "new".into(), code(CODES_FOR));
        assert_eq!(kept.codes["r"].keys().collect::<Vec<_>>(), ["new"]);
        assert!(kept.codes("r", 2 * CODES_FOR).is_empty() && kept.codes("other", 0).is_empty());
        kept.code_done("r", "new");
        assert!(kept.codes["r"].is_empty());
    }

    #[tokio::test]
    async fn a_file_is_for_this_user_alone() {
        let path = std::env::temp_dir().join(format!("hawk-kept-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut store = Store(Place::File(path.clone()));
        assert_eq!(store.load().await.unwrap(), Kept::default());
        store.change(|kept| kept.email = "me@example.com".into()).await.unwrap();
        assert_eq!(store.load().await.unwrap().email, "me@example.com");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        std::fs::remove_file(&path).unwrap();
    }
}
