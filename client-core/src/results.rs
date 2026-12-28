//! Copies of how scripts went, which machines leave on the relay for the
//! account that sent them, and which only that account can open. As in
//! dashboard/src/scripts/copies.ts and agent/windows/service/scripts.cpp: change
//! them together.
//!
//! Whoever sends a script hands the machine a key made for this alone, and
//! the same key sealed for their account. The machine seals the results with
//! the first and sends the second along, so the relay has nothing that opens
//! them, and the machine has nothing that opens anything else of the
//! account's.
//!
//! A copy is in two parts: what's known of the run (JSON, as the machine
//! tells a viewer), and the end of what it printed. Each is bound to the run
//! and to which part it is, and the key to the machine: the relay can lose
//! one, but not pass it off as another.

use serde::{Deserialize, Serialize};

use crate::account::Identity;
use crate::crypto::{AesKey, CryptoError, from_base64, random, to_base64};

/// What a machine is handed, in base64.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Handed {
    pub key: String,
    /// The same, for the account alone.
    pub sealed: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    About,
    Output,
    /// What's known of one the machine hasn't had yet ([`crate::waiting`]):
    /// from the account itself.
    Waiting,
}

fn key_bound_to(machine: &str) -> Vec<u8> {
    format!("hawk-result-key-v1\0{machine}").into_bytes()
}

fn bound_to(run: &str, part: Part) -> Vec<u8> {
    let part = match part {
        Part::About => "about",
        Part::Output => "output",
        Part::Waiting => "waiting",
    };
    format!("hawk-result-v1\0{part}\0{run}").into_bytes()
}

impl Handed {
    /// # Panics
    /// If the operating system has no random numbers to give.
    pub fn new(identity: &Identity, machine: &str) -> Self {
        let key = random::<32>();
        let sealed = identity.store_key().seal(&key, &key_bound_to(machine));
        Self { key: to_base64(&key), sealed: to_base64(&sealed) }
    }

    /// For the machine to seal with.
    pub fn key(&self) -> Result<Key, CryptoError> {
        Key::from(&from_base64(&self.key)?)
    }
}

pub struct Key(AesKey);

impl Key {
    fn from(raw: &[u8]) -> Result<Self, CryptoError> {
        Ok(Self(AesKey::new(raw.try_into().map_err(|_| CryptoError)?)))
    }

    /// The one that came along with a copy.
    pub fn unseal(identity: &Identity, machine: &str, sealed: &[u8]) -> Result<Self, CryptoError> {
        Self::from(&identity.store_key().unseal(sealed, &key_bound_to(machine))?)
    }

    /// # Panics
    /// If the operating system has no random numbers to give.
    pub fn seal(&self, run: &str, part: Part, plain: &[u8]) -> Vec<u8> {
        self.0.seal(plain, &bound_to(run, part))
    }

    pub fn open(&self, run: &str, part: Part, sealed: &[u8]) -> Result<Vec<u8>, CryptoError> {
        self.0.unseal(sealed, &bound_to(run, part))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_account_opens_it_and_only_as_what_it_is() {
        let me = Identity::generate();
        let handed = Handed::new(&me, "pc");
        let sealed = from_base64(&handed.sealed).unwrap();
        let copy = handed.key().unwrap().seal("run", Part::Output, b"it printed this");

        let key = Key::unseal(&me, "pc", &sealed).unwrap();
        assert_eq!(key.open("run", Part::Output, &copy).unwrap(), b"it printed this");
        assert!(key.open("run", Part::About, &copy).is_err());
        assert!(key.open("another", Part::Output, &copy).is_err());
        assert!(Key::unseal(&me, "another", &sealed).is_err());
        assert!(Key::unseal(&Identity::generate(), "pc", &sealed).is_err());
        assert!(Handed { key: to_base64(b"short"), sealed: String::new() }.key().is_err());
    }
}
