//! The signed statements end-to-end encryption rests on, as far as the relay
//! deals with them. The relay can't read the stream, so it can't be trusted
//! to decide who may: people sign that in their fleet's list (fleets.rs), and
//! the machine and the viewers check the signatures themselves. The relay
//! checks them too, so a buggy dashboard can't leave something a machine
//! would refuse, but nothing depends on it doing so.
//!
//! A statement is UTF-8 text: a context line, then `key=value` lines, joined
//! with "\n". It's signed with ECDSA P-256 / SHA-256 (r || s), and whoever
//! checks it parses the signed text itself, so nothing is re-serialized.
//! The machine (agent/windows/service/e2e.cpp) and the dashboard
//! (dashboard/src/security/e2e.ts) read the same formats.

use std::collections::HashMap;

use ring::signature::{ECDSA_P256_SHA256_FIXED, UnparsedPublicKey};

use crate::db::Signed;

/// An uncompressed P-256 point: 0x04 || X || Y.
pub const P256_PUBLIC_KEY_LEN: usize = 65;

pub fn is_public_key(key: &[u8]) -> bool {
    key.len() == P256_PUBLIC_KEY_LEN && key[0] == 0x04
}

/// Whether `signed` carries a valid signature by `public_key`.
pub fn verify(public_key: &[u8], signed: &Signed) -> bool {
    UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, public_key)
        .verify(signed.statement.as_bytes(), &signed.signature)
        .is_ok()
}

/// The `key=value` lines of a statement with this context, or None if it
/// has another one, a malformed line, or a key twice.
pub fn fields<'a>(statement: &'a str, context: &str) -> Option<HashMap<&'a str, &'a str>> {
    let mut lines = statement.split('\n');
    if lines.next()? != context {
        return None;
    }
    let mut fields = HashMap::new();
    for line in lines {
        let (key, value) = line.split_once('=')?;
        if fields.insert(key, value).is_some() {
            return None;
        }
    }
    Some(fields)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_reject_duplicates_and_other_contexts() {
        assert!(fields("hawk-mailbox-v1\na=1\na=2", "hawk-mailbox-v1").is_none());
        assert!(fields("hawk-other-v1\na=1", "hawk-mailbox-v1").is_none());
        assert!(fields("hawk-mailbox-v1\nnoequals", "hawk-mailbox-v1").is_none());
        assert_eq!(fields("hawk-mailbox-v1\na=b=c", "hawk-mailbox-v1").unwrap()["a"], "b=c");
    }
}
