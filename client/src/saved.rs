//! Scripts an account keeps on the relay, which can't read them: sealed with
//! a key of their own that comes from the identity key, so it's there
//! wherever the account is signed in and stays when the password changes.
//! As in dashboard/src/scripts/saved.ts: change them together.
//!
//! Sealed is how long the header is (4 bytes, big endian), the header (JSON:
//! name, language, minutes, account and at) and the script. What it's bound
//! to has the id, so the relay can't pass one off as another. It could hand
//! out an older version of the same one: the header says from when it is.

use crate::account::Identity;
use crate::crypto::CryptoError;

fn bound_to(id: &str) -> Vec<u8> {
    format!("hawk-saved-script-v1\0{id}").into_bytes()
}

/// # Panics
/// If the header is over 4 GB, or the operating system has no random numbers
/// to give.
pub fn seal(identity: &Identity, id: &str, header: &str, script: &str) -> Vec<u8> {
    let length = u32::try_from(header.len()).expect("a header is short").to_be_bytes();
    let plain = [&length, header.as_bytes(), script.as_bytes()].concat();
    identity.store_key().seal(&plain, &bound_to(id))
}

/// The header and the script.
pub fn open(identity: &Identity, id: &str, sealed: &[u8]) -> Result<(String, String), CryptoError> {
    let plain = identity.store_key().unseal(sealed, &bound_to(id))?;
    let (length, rest) = plain.split_first_chunk::<4>().ok_or(CryptoError)?;
    let length = usize::try_from(u32::from_be_bytes(*length)).map_err(|_| CryptoError)?;
    let (header, script) = rest.split_at_checked(length).ok_or(CryptoError)?;
    let text = |bytes: &[u8]| String::from_utf8(bytes.to_vec()).map_err(|_| CryptoError);
    Ok((text(header)?, text(script)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_account_opens_it_and_only_as_what_it_is() {
        let me = Identity::generate();
        let sealed = seal(&me, "one", r#"{"name":"Backup"}"#, "echo é\n");
        assert_eq!(open(&me, "one", &sealed).unwrap(), (r#"{"name":"Backup"}"#.into(), "echo é\n".into()));
        assert!(open(&me, "two", &sealed).is_err());
        assert!(open(&Identity::generate(), "one", &sealed).is_err());
        assert!(open(&me, "one", &me.store_key().seal(&[0, 0, 0, 9, 1], &bound_to("one"))).is_err());
        assert!(open(&me, "one", &me.store_key().seal(&[0], &bound_to("one"))).is_err());
        assert!(open(&me, "one", b"").is_err());
    }
}
