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

/// When and how long a share grants access, and to what.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Terms {
    pub role: String,
    /// Unix seconds; None for right away.
    pub starts_at: Option<i64>,
    /// Unix seconds; None until it's revoked.
    pub expires_at: Option<i64>,
    pub single_view: bool,
    pub analytics: bool,
}

const GRANT: &str = "hawk-grant-v1";

/// What an owner signs to share a machine with the holder of `viewer`, a
/// base64 key. `issued` is from [`issued_after`].
pub fn grant(machine: &str, viewer: &str, terms: &Terms, issued: i64) -> String {
    let time = |time: Option<i64>| time.map_or_else(|| "-".to_owned(), |time| time.to_string());
    let flag = |on| if on { "1" } else { "0" };
    build(
        GRANT,
        &[
            ("machine", machine),
            ("viewer", viewer),
            ("role", &terms.role),
            ("not_before", &time(terms.starts_at)),
            ("not_after", &time(terms.expires_at)),
            ("single_view", flag(terms.single_view)),
            ("analytics", flag(terms.analytics)),
            ("issued", &issued.to_string()),
        ],
    )
}

/// What an owner signs to take a share back.
pub fn revocation(machine: &str, viewer: &str, issued: i64) -> String {
    build("hawk-revoke-v1", &[("machine", machine), ("viewer", viewer), ("issued", &issued.to_string())])
}

/// `now`, in milliseconds since 1970, or later than the grant before if one of
/// the owner's devices has a clock ahead: a machine only honours the newest.
pub fn issued_after(grant: Option<&str>, now: i64) -> i64 {
    let before = grant.and_then(|grant| parse(grant, GRANT)?.get("issued")?.parse::<i64>().ok());
    now.max(before.map_or(0, |before| before.saturating_add(1)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_grant_is_newer_than_the_one_before() {
        let terms = Terms { role: "view".into(), starts_at: None, expires_at: None, single_view: false, analytics: false };
        let ahead = grant("m1", "key", &terms, 5000);
        assert_eq!(issued_after(None, 1000), 1000);
        assert_eq!(issued_after(Some(&ahead), 1000), 5001);
        assert_eq!(issued_after(Some(&ahead), 9000), 9000);
        assert_eq!(issued_after(Some("nonsense"), 1000), 1000);
    }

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
