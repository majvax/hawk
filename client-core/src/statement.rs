//! Signed statements: a context line, then `key=value` lines, joined with
//! "\n". Whoever checks one parses the signed text itself, so nothing is
//! ever re-serialized (see relay/src/e2e.rs).

use std::collections::HashMap;

use ring::signature::{ECDSA_P256_SHA256_FIXED, UnparsedPublicKey};
use serde::{Deserialize, Serialize};

use crate::crypto::{SIGNATURE_LEN, from_base64, is_public_key};

/// A statement and its signature (base64 r || s), as they travel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signed {
    pub statement: String,
    pub signature: String,
}

pub fn build(context: &str, fields: &[(&str, &str)]) -> String {
    let mut text = context.to_owned();
    for (key, value) in fields {
        text.push('\n');
        text.push_str(key);
        text.push('=');
        text.push_str(value);
    }
    text
}

/// The fields of a statement with this context; None if it has another one,
/// a malformed line or a repeated key.
pub fn parse<'a>(text: &'a str, context: &str) -> Option<HashMap<&'a str, &'a str>> {
    let mut lines = text.split('\n');
    if lines.next() != Some(context) {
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

/// Whether `signature` (base64) is `public_key`'s, over `statement`.
pub fn verify(public_key: &[u8], statement: &str, signature: &str) -> bool {
    let Ok(signature) = from_base64(signature) else { return false };
    is_public_key(public_key)
        && signature.len() == SIGNATURE_LEN
        && UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, public_key).verify(statement.as_bytes(), &signature).is_ok()
}

/// What an owner signs to vouch for their machine's key.
pub fn machine(id: &str, public_key: &str) -> String {
    build("hawk-machine-v1", &[("machine", id), ("key", public_key)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_only_what_it_would_build() {
        let text = build("hawk-x-v1", &[("a", "1"), ("b", "x=y")]);
        assert_eq!(text, "hawk-x-v1\na=1\nb=x=y");
        let fields = parse(&text, "hawk-x-v1").unwrap();
        assert_eq!((fields["a"], fields["b"]), ("1", "x=y"));
        assert!(parse(&text, "hawk-y-v1").is_none());
        assert!(parse("hawk-x-v1\na=1\na=2", "hawk-x-v1").is_none());
        assert!(parse("hawk-x-v1\nnonsense", "hawk-x-v1").is_none());
        assert!(parse("hawk-x-v1\na=1\n", "hawk-x-v1").is_none());
    }
}
