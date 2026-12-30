//! The building blocks, in the exact forms the other sides expect: P-256
//! keys as uncompressed points, ECDSA signatures as r || s, AES-256-GCM,
//! HKDF, HMAC and PBKDF2 over SHA-256.

use std::num::NonZeroU32;

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use ring::rand::{SecureRandom, SystemRandom};
use ring::{digest, hkdf as ring_hkdf, hmac as ring_hmac, pbkdf2 as ring_pbkdf2};
use zeroize::Zeroizing;

pub const TAG_LEN: usize = 16;
pub const PUBLIC_KEY_LEN: usize = 65;
pub const SIGNATURE_LEN: usize = 64;

/// Something didn't open, verify or parse. Deliberately without detail:
/// there's nothing a caller should do differently.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the data couldn't be decrypted or isn't valid")]
pub struct CryptoError;

pub fn to_base64(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

pub fn from_base64(text: &str) -> Result<Vec<u8>, CryptoError> {
    STANDARD.decode(text).map_err(|_| CryptoError)
}

pub fn from_base64_url(text: &str) -> Result<Vec<u8>, CryptoError> {
    URL_SAFE_NO_PAD.decode(text).map_err(|_| CryptoError)
}

pub fn to_base64_url(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// # Panics
/// If the operating system has no random numbers to give: nothing here is
/// safe to go on with then.
pub fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    SystemRandom::new().fill(&mut bytes).expect("OS random number generator unavailable");
    bytes
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut out = [0; 32];
    out.copy_from_slice(digest::digest(&digest::SHA256, data).as_ref());
    out
}

/// For more than fits in memory.
pub struct Sha256(digest::Context);

impl Sha256 {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self(digest::Context::new(&digest::SHA256))
    }

    pub fn update(&mut self, data: &[u8]) {
        self.0.update(data);
    }

    pub fn finish(self) -> [u8; 32] {
        let mut out = [0; 32];
        out.copy_from_slice(self.0.finish().as_ref());
        out
    }
}

pub fn hmac(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut out = [0; 32];
    out.copy_from_slice(ring_hmac::sign(&ring_hmac::Key::new(ring_hmac::HMAC_SHA256, key), data).as_ref());
    out
}

/// Whether `tag` is the HMAC of `data`, compared in constant time.
pub fn hmac_matches(key: &[u8], data: &[u8], tag: &[u8]) -> bool {
    ring_hmac::verify(&ring_hmac::Key::new(ring_hmac::HMAC_SHA256, key), data, tag).is_ok()
}

struct Length(usize);

impl ring_hkdf::KeyType for Length {
    fn len(&self) -> usize {
        self.0
    }
}

/// `N` bytes, at most 255 * 32.
pub fn hkdf<const N: usize>(ikm: &[u8], salt: &[u8], info: &str) -> Zeroizing<[u8; N]> {
    const { assert!(N <= 255 * 32, "more than HKDF-SHA256 can give") };
    let mut out = Zeroizing::new([0; N]);
    ring_hkdf::Salt::new(ring_hkdf::HKDF_SHA256, salt)
        .extract(ikm)
        .expand(&[info.as_bytes()], Length(N))
        .and_then(|okm| okm.fill(out.as_mut_slice()))
        .expect("the length is checked above");
    out
}

pub fn pbkdf2(password: &str, salt: &[u8], iterations: NonZeroU32) -> Zeroizing<[u8; 32]> {
    let mut out = Zeroizing::new([0; 32]);
    ring_pbkdf2::derive(ring_pbkdf2::PBKDF2_HMAC_SHA256, iterations, salt, password.as_bytes(), out.as_mut_slice());
    out
}

/// An AES-256-GCM key.
pub struct AesKey(LessSafeKey);

impl AesKey {
    pub fn new(raw: &[u8; 32]) -> Self {
        Self(LessSafeKey::new(UnboundKey::new(&AES_256_GCM, raw).expect("the key is 32 bytes")))
    }

    /// Ciphertext || tag. A nonce must never be used twice with one key.
    pub fn encrypt(&self, nonce: [u8; NONCE_LEN], plain: &[u8], aad: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(plain.len() + TAG_LEN);
        out.extend_from_slice(plain);
        self.0
            .seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::from(aad), &mut out)
            .expect("the message is far below AES-GCM's limit");
        out
    }

    pub fn decrypt(&self, nonce: [u8; NONCE_LEN], sealed: &[u8], aad: &[u8]) -> Result<Vec<u8>, CryptoError> {
        let mut data = sealed.to_vec();
        let length = self
            .0
            .open_in_place(Nonce::assume_unique_for_key(nonce), Aad::from(aad), &mut data)
            .map_err(|_| CryptoError)?
            .len();
        data.truncate(length);
        Ok(data)
    }

    /// iv || ciphertext under a fresh random IV: for one-off seals like the
    /// wrapped identity key.
    pub fn seal(&self, plain: &[u8], aad: &[u8]) -> Vec<u8> {
        let nonce = random::<NONCE_LEN>();
        [nonce.as_slice(), &self.encrypt(nonce, plain, aad)].concat()
    }

    pub fn unseal(&self, sealed: &[u8], aad: &[u8]) -> Result<Vec<u8>, CryptoError> {
        let (nonce, sealed) = sealed.split_first_chunk::<NONCE_LEN>().ok_or(CryptoError)?;
        self.decrypt(*nonce, sealed, aad)
    }
}

/// The nonce of a numbered message: its counter, then zeros.
pub fn counter_nonce(counter: u64) -> [u8; NONCE_LEN] {
    let mut nonce = [0; NONCE_LEN];
    nonce[..8].copy_from_slice(&counter.to_be_bytes());
    nonce
}

pub fn is_public_key(bytes: &[u8]) -> bool {
    bytes.len() == PUBLIC_KEY_LEN && bytes[0] == 0x04
}

/// What people compare to be sure a key is the one they expect: the first 16
/// bytes of its SHA-256, as 8 groups of 4 hex digits.
pub fn fingerprint(public_key: &[u8]) -> String {
    sha256(public_key)[..16]
        .chunks(2)
        .map(|pair| format!("{:02X}{:02X}", pair[0], pair[1]))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sealed_data_opens_only_as_it_was_sealed() {
        let key = AesKey::new(&[7; 32]);
        let sealed = key.seal(b"secret", b"context");
        assert_eq!(key.unseal(&sealed, b"context").unwrap(), b"secret");
        assert_eq!(key.unseal(&sealed, b"another"), Err(CryptoError));
        assert_eq!(AesKey::new(&[8; 32]).unseal(&sealed, b"context"), Err(CryptoError));
        let mut changed = sealed.clone();
        changed[13] ^= 1;
        assert_eq!(key.unseal(&changed, b"context"), Err(CryptoError));
        assert_eq!(key.unseal(&sealed[..11], b"context"), Err(CryptoError));
        assert_eq!(key.unseal(&[], b"context"), Err(CryptoError));
    }

    #[test]
    fn hmac_checks_the_whole_tag() {
        let tag = hmac(b"key", b"data");
        assert!(hmac_matches(b"key", b"data", &tag));
        assert!(!hmac_matches(b"key", b"data", &tag[..31]));
        assert!(!hmac_matches(b"key", b"other", &tag));
    }
}
