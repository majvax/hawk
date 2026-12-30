//! The file that adds a machine without anything copied by hand, or many with
//! the same one: where the relay is, its pin, and the code. The dashboard and
//! the app make it on somebody's device, because the relay must never see what
//! it's for.
//!
//! In place of a one-time code it can have an enrolment key
//! ([`crate::enrollment::Key`]), which is for as many machines as its fleet
//! says. Then it also says what each allows from the start.
//!
//! dashboard/src/setupFile.ts writes the same. hawk-setup reads this file as
//! its own, so it only takes the standard library and serde.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

const FORMAT: u32 = 1;
/// Far more than one needs.
pub const MAX_SIZE: u64 = 4096;
/// What enrolment keys start with, and codes never do.
pub const KEY: &str = "hawk-key-1.";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Contents {
    hawk_setup: u32,
    pub relay: String,
    pub pin: Option<String>,
    /// Or a key.
    pub code: String,
    /// Unix seconds.
    pub expires_at: i64,
    /// What a new machine allows, by the names its config has.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub settings: BTreeMap<String, String>,
}

impl Contents {
    pub fn new(relay: String, pin: Option<String>, code: String, expires_at: i64, settings: BTreeMap<String, String>) -> Self {
        Self { hawk_setup: FORMAT, relay, pin, code, expires_at, settings }
    }

    /// The error follows the file's name.
    pub fn parse(text: &str) -> Result<Self, String> {
        let not_one = || "isn't a setup file from Hawk's dashboard".to_owned();
        if text.len() as u64 > MAX_SIZE {
            return Err(not_one());
        }
        let mut contents: Self = serde_json::from_str(text).map_err(|_| not_one())?;
        if contents.hawk_setup != FORMAT {
            return Err("was made by a newer dashboard: download the latest hawk-setup".into());
        }
        contents.code = clean(&contents.code).ok_or("has a damaged code: make a new one")?;
        Ok(contents)
    }

    /// # Panics
    /// Never: it's plain data.
    pub fn text(&self) -> String {
        serde_json::to_string_pretty(self).expect("it's plain data") + "\n"
    }

    pub fn is_over(&self, now: i64) -> bool {
        self.expires_at <= now
    }
}

/// Whether it's for many machines.
pub fn is_key(code: &str) -> bool {
    code.starts_with(KEY)
}

/// A code or a key as it was typed or kept. None if it can't be either.
pub fn clean(code: &str) -> Option<String> {
    let code = code.trim();
    if is_key(code) {
        let good = code.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte));
        return good.then(|| code.to_owned());
    }
    let good = !code.is_empty() && code.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-');
    good.then(|| code.to_ascii_uppercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_it_writes_it_reads() {
        let settings = BTreeMap::from([("remote.loosen".to_owned(), "auto".to_owned())]);
        let key = format!("{KEY}fleet.a-b_c.D");
        let file = Contents::new("relay.example.com".into(), None, key.clone(), 100, settings);
        assert_eq!(Contents::parse(&file.text()).unwrap(), file);
        assert!(is_key(&file.code) && file.is_over(100) && !file.is_over(99));
        let one = Contents { code: "ab-cd".into(), settings: BTreeMap::new(), ..file };
        assert!(!one.text().contains("settings"));
        assert_eq!(Contents::parse(&one.text()).unwrap().code, "AB-CD");
        assert_eq!((clean(&format!(" {key}\n")), clean("a b"), clean(""), clean(&format!("{KEY}a b"))), (Some(key), None, None, None));
    }
}
