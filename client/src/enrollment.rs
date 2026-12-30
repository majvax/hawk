//! The one-time code a new machine is added with. It's made on the owner's
//! device, and the relay only sees its hash: the code is how the machine knows
//! the fleet it's for, and the owner the machine, without trusting the relay.
//!
//! And the [`Key`] that many machines add themselves with. Its public half is in
//! the fleet's list, so everyone who reads that knows what the key may do.

use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair};
use zeroize::Zeroizing;

use crate::account::Identity;
use crate::crypto::{
    PUBLIC_KEY_LEN, from_base64, from_base64_url, hkdf, hmac, hmac_matches, random, sha256, to_base64, to_base64_url,
};
use crate::fleet::{Fleet, Refused};
use crate::setup_file::KEY;
use crate::statement::Signed;

/// Crockford base32: no I, L, O or U, so a code read aloud or typed by hand
/// survives.
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// 125 bits: enough that the relay, which sees the code's hash and both
/// bindings, can't guess it.
const LENGTH: usize = 25;

const FLEET: &str = "hawk-enroll-fleet-v1";
const MACHINE: &str = "hawk-enroll-machine-v1";

/// In its canonical form.
#[derive(Clone, PartialEq, Eq)]
pub struct Code(String);

impl Code {
    /// # Panics
    /// If the operating system has no random numbers to give.
    pub fn generate() -> Self {
        // 256 is a multiple of 32, so masking keeps every symbol equally likely.
        Self(random::<LENGTH>().iter().map(|byte| char::from(ALPHABET[usize::from(byte & 31)])).collect())
    }

    /// As it was typed or kept: only letters and digits count, and those people
    /// mistake for each other are the same.
    pub fn parse(text: &str) -> Self {
        let symbols = text.chars().filter(char::is_ascii_alphanumeric).map(|symbol| match symbol.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            symbol => symbol,
        });
        Self(symbols.collect())
    }

    /// Base64: what the relay knows it by.
    pub fn hash(&self) -> String {
        to_base64(&sha256(self.0.as_bytes()))
    }

    /// Base64: tells the machine that the code is for the fleet that starts
    /// with this change, so for no other owner's.
    pub fn fleet_binding(&self, first: &str) -> String {
        to_base64(&hmac(self.key().as_slice(), &bound(FLEET, &sha256(first.as_bytes()))))
    }

    /// The machine's side of that: whether it is what whoever made the code
    /// said. `binding` is base64, from the relay.
    pub fn is_for(&self, first: &str, binding: &str) -> bool {
        let Ok(binding) = from_base64(binding) else { return false };
        hmac_matches(self.key().as_slice(), &bound(FLEET, &sha256(first.as_bytes())), &binding)
    }

    /// Base64: proves that the machine with this key had the code.
    pub fn machine_binding(&self, machine_key: &[u8]) -> String {
        to_base64(&hmac(self.key().as_slice(), &bound(MACHINE, machine_key)))
    }

    /// Whether the machine with this key had the code. Both are base64, from
    /// the relay.
    pub fn was_used_by(&self, machine_key: &str, binding: &str) -> bool {
        let (Ok(key), Ok(binding)) = (from_base64(machine_key), from_base64(binding)) else { return false };
        hmac_matches(self.key().as_slice(), &bound(MACHINE, &key), &binding)
    }

    fn key(&self) -> impl std::ops::Deref<Target = [u8; 32]> {
        hkdf::<32>(self.0.as_bytes(), &[], "hawk-enroll-v1")
    }
}

/// In fives, to read and type.
impl std::fmt::Display for Code {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (index, symbol) in self.0.chars().enumerate() {
            if index > 0 && index % 5 == 0 {
                f.write_str("-")?;
            }
            write!(f, "{symbol}")?;
        }
        Ok(())
    }
}

/// Why a machine doesn't add itself with a [`Key`].
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotJoined {
    /// The relay's list doesn't start with the change the key was made for, or
    /// doesn't hold up.
    #[error("the fleet the relay named doesn't match the setup file, so it isn't trusted")]
    Another,
    #[error("this setup file adds no more machines: it has added as many as it's for, is over, or was stopped")]
    Over,
}

/// What's in a setup file for many machines: `hawk-key-1.FLEET.FIRST.KEY`, with
/// the top fleet's id, the SHA-256 of its first change, and x, y and the private
/// value of a P-256 key, in URL-safe base64.
pub struct Key {
    pub fleet: String,
    first: [u8; 32],
    pair: EcdsaKeyPair,
    private: Zeroizing<Vec<u8>>,
}

impl Key {
    /// For the fleet that starts with this change.
    ///
    /// # Panics
    /// If the operating system has no random numbers to give.
    pub fn generate(fleet: &str, first: &Signed) -> Self {
        let made = Identity::generate();
        let first = sha256(first.statement.as_bytes());
        Self::new(fleet, first, made.public_key(), made.private()).expect("a key just generated")
    }

    fn new(fleet: &str, first: [u8; 32], public: &[u8], private: &[u8]) -> Option<Self> {
        let pair = EcdsaKeyPair::from_private_key_and_public_key(
            &ECDSA_P256_SHA256_FIXED_SIGNING,
            private,
            public,
            &SystemRandom::new(),
        );
        Some(Self { fleet: fleet.to_owned(), first, pair: pair.ok()?, private: Zeroizing::new(private.to_vec()) })
    }

    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.trim().strip_prefix(KEY)?.split('.');
        let (fleet, first, key) = (parts.next()?, parts.next()?, parts.next()?);
        let key = Zeroizing::new(from_base64_url(key).ok()?);
        let (point, private) = key.split_at_checked(PUBLIC_KEY_LEN - 1)?;
        let good = parts.next().is_none() && !fleet.is_empty() && private.len() == 32;
        let first = from_base64_url(first).ok()?.try_into().ok()?;
        good.then(|| Self::new(fleet, first, &[&[4], point].concat(), private))?
    }

    /// Base64: what the fleet's list has.
    pub fn public(&self) -> String {
        to_base64(self.pair.public_key().as_ref())
    }

    /// Base64.
    ///
    /// # Panics
    /// If the operating system has no random numbers to give.
    pub fn sign_bytes(&self, message: &[u8]) -> String {
        to_base64(self.pair.sign(&SystemRandom::new(), message).expect("OS random number generator unavailable").as_ref())
    }

    /// Whether that's the first change of the fleet it's for.
    pub fn is_for(&self, first: &Signed) -> bool {
        sha256(first.statement.as_bytes()) == self.first
    }

    /// The change that adds a machine: this one, by the id the relay gives it,
    /// with its own key (base64). `list` is its fleet's, from the start. `now` is
    /// the relay's: a computer that was just set up may not know the time.
    pub fn join(&self, list: &[Signed], id: &str, machine: &str, now: i64) -> Result<Signed, NotJoined> {
        if !list.first().is_some_and(|first| self.is_for(first)) {
            return Err(NotJoined::Another);
        }
        let (Some(mut fleet), None) = Fleet::read(list) else { return Err(NotJoined::Another) };
        let public = self.public();
        let into = fleet.working_key(&public, now.max(fleet.time)).ok_or(NotJoined::Over)?.1.into.clone();
        let statement = fleet.next(&public, now, "add-machine", &[("id", id), ("key", machine), ("into", &into)]);
        let signature = self.sign_bytes(statement.as_bytes());
        let signed = Signed { statement, signature };
        fleet.add(&signed).map_err(|_: Refused| NotJoined::Another)?;
        Ok(signed)
    }
}

/// As it goes in the setup file.
impl std::fmt::Display for Key {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let key = Zeroizing::new([&self.pair.public_key().as_ref()[1..], &self.private].concat());
        write!(f, "{KEY}{}.{}.{}", self.fleet, to_base64_url(&self.first), to_base64_url(&key))
    }
}

fn bound(context: &str, what: &[u8]) -> Vec<u8> {
    [context.as_bytes(), &[0], what].concat()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fleet::create;

    #[test]
    fn a_code_reads_the_same_however_it_was_typed() {
        let code = Code::generate();
        let text = code.to_string();
        assert_eq!(text.split('-').map(str::len).collect::<Vec<_>>(), [5; 5]);
        assert!(Code::parse(&format!(" {} ", text.to_lowercase())) == code);
        assert!(Code::parse("oil-0") == Code::parse("0110"));
        assert!(Code::generate() != code);
    }

    #[test]
    fn a_code_is_for_one_fleet_and_one_machine() {
        let (code, other) = (Code::generate(), Code::generate());
        let binding = code.fleet_binding("the first change");
        assert!(code.is_for("the first change", &binding));
        assert!(!code.is_for("another", &binding) && !other.is_for("the first change", &binding));
        assert!(!code.is_for("the first change", "no base64"));
        let bound = code.machine_binding(b"its key");
        assert!(code.was_used_by(&to_base64(b"its key"), &bound));
        assert!(!code.was_used_by(&to_base64(b"another"), &bound) && !other.was_used_by(&to_base64(b"its key"), &bound));
        // Neither passes for the other.
        assert!(!code.is_for("its key", &bound));
    }

    #[test]
    fn a_machine_adds_itself_with_a_key() {
        let (kim, eve, machine) = (Identity::generate(), Identity::generate(), Identity::generate());
        let start = |who: &Identity| who.sign(create("f1", &to_base64(who.public_key()), "kim@example.com", "Home", 1000));
        let mut list = vec![start(&kim)];
        let made = Key::generate("f1", &list[0]);
        let key = Key::parse(&format!(" {made}\n")).unwrap();
        assert_eq!((key.public(), &key.fleet, key.to_string()), (made.public(), &made.fleet, made.to_string()));

        let machine = to_base64(machine.public_key());
        assert_eq!(key.join(&list, "m1", &machine, 1000), Err(NotJoined::Over), "it isn't in the list yet");
        let mut fleet = Fleet::start(&list[0]).unwrap();
        let public = key.public();
        let terms = [("id", "k1"), ("name", "Laptops"), ("key", &public), ("into", "f1"), ("machines", "1"), ("until", "5000")];
        let owner = to_base64(kim.public_key());
        list.push(kim.sign(fleet.next(&owner, 1000, "add-key", &terms)));
        fleet.add(&list[1]).unwrap();
        // Its own clock doesn't matter, and the list's is ahead.
        list.push(key.join(&list, "m1", &machine, 10).unwrap());
        fleet.add(&list[2]).unwrap();
        assert_eq!((&fleet.machines["m1"].key, fleet.keys["k1"].used), (&machine, 1));
        assert_eq!(key.join(&list, "m2", &machine, 1000), Err(NotJoined::Over));
        assert_eq!(key.join(&list[..2], "m1", &machine, 5000), Err(NotJoined::Over));

        // A relay that has another list by that name, or part of this one.
        assert_eq!(key.join(&[start(&eve)], "m1", &machine, 1000), Err(NotJoined::Another));
        assert_eq!(key.join(&list[1..], "m1", &machine, 1000), Err(NotJoined::Another));
        assert_eq!(key.join(&[], "m1", &machine, 1000), Err(NotJoined::Another));
    }

    /// As the dashboard and the Windows agent read it.
    #[test]
    fn a_key_is_the_same_everywhere() {
        let example: serde_json::Value = serde_json::from_str(include_str!("../tests/setup-key.json")).unwrap();
        let text = |name: &str| example[name].as_str().unwrap();
        let key = Key::parse(text("text")).unwrap();
        assert_eq!((key.fleet.as_str(), key.public().as_str(), key.to_string().as_str()), (text("fleet"), text("key"), text("text")));
        assert!(key.is_for(&Signed { statement: text("first").into(), signature: String::new() }));
    }

    #[test]
    fn a_damaged_key_is_none() {
        let first = Identity::generate().sign("x".into());
        let text = Key::generate("f1", &first).to_string();
        assert!((0..text.len()).all(|length| Key::parse(&text[..length]).is_none()));
        assert!(Key::parse(&format!("{text}.x")).is_none() && Key::parse(&text.replace(".f1.", "..")).is_none());
        assert!(Key::parse("7K3QD-WX2MP-4HZ8R-QN1CV-B6T2J").is_none());
    }
}
