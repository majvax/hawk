//! The account side of the encryption: what a password turns into, and the
//! identity key every signature comes from (dashboard/src/security/keys.ts).
//!
//! The password never leaves this device. It's stretched into a master key,
//! and two keys come from that: the auth key, which is what the relay is sent
//! as the password, and the wrapping key, which the identity key's private
//! half is encrypted under before the relay stores it.

use std::num::NonZeroU32;

use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair};
use zeroize::Zeroizing;

use crate::crypto::{AesKey, CryptoError, hkdf, pbkdf2, sha256, to_base64, to_base64_url};
use crate::statement::Signed;

/// What new accounts are stretched with; mirrors relay api::DEFAULT_ITERATIONS.
pub const DEFAULT_ITERATIONS: u32 = 600_000;
/// The range the relay accepts from an account. A relay asking for less
/// would be asking for an auth key that's cheaper to guess the password from.
pub const MIN_ITERATIONS: u32 = 100_000;
pub const MAX_ITERATIONS: u32 = 10_000_000;

const WRAP_AAD: &[u8] = b"hawk-user-key-v1";

/// What a password stretches into.
pub struct Stretched {
    /// What's sent to the relay as the password.
    pub auth_key: Zeroizing<String>,
    pub(crate) wrap_key: AesKey,
}

/// Slow on purpose (around a second on a phone): call it off the UI thread.
pub fn stretch(password: &str, email: &str, iterations: NonZeroU32) -> Stretched {
    // Mirrors relay auth::normalize_email, so the salt doesn't depend on how
    // the address was typed.
    let salt = sha256(format!("hawk-login-salt-v1\0{}", email.trim().to_lowercase()).as_bytes());
    let master = pbkdf2(password, &salt, iterations);
    Stretched {
        auth_key: Zeroizing::new(to_base64_url(hkdf::<32>(master.as_slice(), &[], "hawk-auth-v1").as_slice())),
        wrap_key: AesKey::new(&hkdf(master.as_slice(), &[], "hawk-wrap-v1")),
    }
}

/// An account's identity key: what proves to machines who is asking.
pub struct Identity {
    key: EcdsaKeyPair,
    pkcs8: Zeroizing<Vec<u8>>,
}

impl Clone for Identity {
    fn clone(&self) -> Self {
        Self::from_pkcs8(&self.pkcs8, self.public_key()).expect("a key that was read before")
    }
}

impl Identity {
    /// # Panics
    /// If the operating system has no random numbers to give.
    pub fn generate() -> Self {
        let document = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &SystemRandom::new())
            .expect("OS random number generator unavailable");
        let pkcs8 = Zeroizing::new(document.as_ref().to_vec());
        let key = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &pkcs8, &SystemRandom::new())
            .expect("a key just generated");
        Self { key, pkcs8 }
    }

    /// From a PKCS#8 private key, as browsers export one. `public_key` is
    /// what the relay says goes with it, and has to match.
    pub fn from_pkcs8(pkcs8: &[u8], public_key: &[u8]) -> Result<Self, CryptoError> {
        // Browsers differ in what they put around the private value, and
        // ring only reads one of the forms: take just the value.
        let private = private_value(pkcs8).ok_or(CryptoError)?;
        let key = EcdsaKeyPair::from_private_key_and_public_key(
            &ECDSA_P256_SHA256_FIXED_SIGNING,
            private,
            public_key,
            &SystemRandom::new(),
        )
        .map_err(|_| CryptoError)?;
        Ok(Self { key, pkcs8: Zeroizing::new(pkcs8.to_vec()) })
    }

    /// Opens the identity key the relay stores. Fails on a wrong password.
    pub fn unwrap(stretched: &Stretched, wrapped: &[u8], public_key: &[u8]) -> Result<Self, CryptoError> {
        let pkcs8 = Zeroizing::new(stretched.wrap_key.unseal(wrapped, WRAP_AAD)?);
        Self::from_pkcs8(&pkcs8, public_key)
    }

    /// For the relay to store: only the password opens it.
    pub fn wrap(&self, stretched: &Stretched) -> Vec<u8> {
        stretched.wrap_key.seal(&self.pkcs8, WRAP_AAD)
    }

    /// What the account keeps on the relay for itself is sealed with this
    /// ([`crate::saved`]). It comes from the private key's value alone: the
    /// rest of the PKCS#8 differs between browsers.
    pub(crate) fn store_key(&self) -> AesKey {
        AesKey::new(&hkdf(self.private(), &[], "hawk-account-store-v1"))
    }

    /// The private key's value alone: 32 bytes.
    ///
    /// # Panics
    /// Never: the key was read from the same bytes.
    pub(crate) fn private(&self) -> &[u8] {
        private_value(&self.pkcs8).expect("it was read when this was made")
    }

    /// The private key, for the OS keychain and nowhere else.
    pub fn to_pkcs8(&self) -> &[u8] {
        &self.pkcs8
    }

    pub fn public_key(&self) -> &[u8] {
        self.key.public_key().as_ref()
    }

    /// # Panics
    /// If the operating system has no random numbers to give.
    pub fn sign(&self, statement: String) -> Signed {
        let signature = self.sign_bytes(statement.as_bytes());
        Signed { statement, signature }
    }

    /// The signature alone, in base64.
    ///
    /// # Panics
    /// If the operating system has no random numbers to give.
    pub fn sign_bytes(&self, message: &[u8]) -> String {
        to_base64(self.key.sign(&SystemRandom::new(), message).expect("OS random number generator unavailable").as_ref())
    }
}

/// One DER element with this tag: its contents, and what follows it.
fn der(tag: u8, data: &[u8]) -> Option<(&[u8], &[u8])> {
    let (&found, rest) = data.split_first()?;
    let (&first, rest) = rest.split_first()?;
    let (length, rest) = match first {
        0..=0x7f => (usize::from(first), rest),
        // Nothing in a P-256 key is longer than one length byte can say.
        0x81 => rest.split_first().map(|(&length, rest)| (usize::from(length), rest))?,
        _ => return None,
    };
    (found == tag).then_some(())?;
    rest.split_at_checked(length)
}

/// The 32-byte private value in a P-256 PKCS#8 key.
fn private_value(pkcs8: &[u8]) -> Option<&[u8]> {
    const INTEGER: u8 = 0x02;
    const OCTETS: u8 = 0x04;
    const SEQUENCE: u8 = 0x30;
    // The OIDs of an elliptic curve key, and of P-256.
    const P256: &[u8] =
        &[0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07];
    let (info, after) = der(SEQUENCE, pkcs8)?;
    let (_version, info) = der(INTEGER, info)?;
    let (algorithm, info) = der(SEQUENCE, info)?;
    let (key, _attributes) = der(OCTETS, info)?;
    let (key, _) = der(SEQUENCE, key)?;
    let (_version, key) = der(INTEGER, key)?;
    let (private, _public) = der(OCTETS, key)?;
    (after.is_empty() && algorithm == P256 && private.len() == 32).then_some(private)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::statement::verify;

    fn stretched(password: &str) -> Stretched {
        stretch(password, "Me@Example.com ", NonZeroU32::new(10).unwrap())
    }

    #[test]
    fn an_identity_key_survives_being_wrapped() {
        let identity = Identity::generate();
        let wrapped = identity.wrap(&stretched("right"));
        let opened = Identity::unwrap(&stretched("right"), &wrapped, identity.public_key()).unwrap();
        let signed = opened.sign("hello".into());
        assert!(verify(identity.public_key(), "hello", &signed.signature));
        assert!(!verify(identity.public_key(), "hallo", &signed.signature));
        assert!(Identity::unwrap(&stretched("wrong"), &wrapped, identity.public_key()).is_err());
    }

    #[test]
    fn another_accounts_public_key_is_refused() {
        let (mine, other) = (Identity::generate(), Identity::generate());
        assert!(Identity::from_pkcs8(mine.to_pkcs8(), other.public_key()).is_err());
    }

    #[test]
    fn broken_keys_are_refused_without_panicking() {
        let identity = Identity::generate();
        for length in 0..identity.to_pkcs8().len() {
            assert!(Identity::from_pkcs8(&identity.to_pkcs8()[..length], identity.public_key()).is_err());
        }
    }
}
