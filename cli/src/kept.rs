//! What `hawk` keeps between runs: the session, this account's key, and the
//! keys and lists first seen, which later ones are checked against.

use std::collections::BTreeMap;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;

use hawk_client::vault::{self, VaultError};
use serde::{Deserialize, Serialize};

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
    /// By relay, then the owner's address: their key, in base64.
    pub owners: BTreeMap<String, BTreeMap<String, String>>,
    /// By relay, then the fleet's id: the newest change seen.
    pub lists: BTreeMap<String, BTreeMap<String, u64>>,
}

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

    pub fn list_seen(&mut self, relay: &str, fleet: &str, number: u64) {
        let newest = self.lists.entry(relay.to_owned()).or_default().entry(fleet.to_owned()).or_default();
        *newest = number.max(*newest);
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
    let mut file = std::fs::File::options().write(true).create_new(true).mode(0o600).open(&new)?;
    file.write_all(text.as_bytes())?;
    std::fs::rename(new, path)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;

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

    #[tokio::test]
    async fn a_file_is_for_this_user_alone() {
        let path = std::env::temp_dir().join(format!("hawk-kept-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut store = Store(Place::File(path.clone()));
        assert_eq!(store.load().await.unwrap(), Kept::default());
        store.change(|kept| kept.email = "me@example.com".into()).await.unwrap();
        assert_eq!(store.load().await.unwrap().email, "me@example.com");
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        std::fs::remove_file(&path).unwrap();
    }
}
