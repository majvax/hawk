//! The one-time code a new machine is added with. It's made on the owner's
//! device, and the relay only sees its hash: the code is how the machine knows
//! the fleet it's for, and the owner the machine, without trusting the relay.

use crate::crypto::{from_base64, hkdf, hmac, hmac_matches, random, sha256, to_base64};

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

fn bound(context: &str, what: &[u8]) -> Vec<u8> {
    [context.as_bytes(), &[0], what].concat()
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
