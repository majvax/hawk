//! Scripts for machines that are off, which wait for them on the relay. As
//! in dashboard/src/scripts/waiting.ts and agent/windows/service/waiting.cpp:
//! change them together.
//!
//! There's no session with a machine that's off, so each has a mailbox: a
//! P-256 key it makes for this alone, signs with its own, and changes now and
//! then. Whoever sends a script seals it for that key and signs the result.
//!
//! - What a machine signs: `hawk-mailbox-v1`, then machine, key, scripts (the
//!   kinds it runs, with commas; none when it takes none) and issued (ms).
//! - What a sender signs: `hawk-waiting-v1`, then machine, viewer (their
//!   key), run, hash (of what's sealed), issued (ms) and not_after (s).
//! - Sealed: a one-off public key, then IV and ciphertext under the key both
//!   agree on ([`agreed`]), bound to the machine, the sender and the run. So
//!   nobody can sign another's as their own.
//! - Inside: how long the header is (4 bytes, big endian), the header (JSON:
//!   [`Header`]) and the script.
//!
//! The relay can lose one or hold it back, until its last day. It can't read
//! it, change it, or have it run twice: the machine remembers those it took.

use ring::agreement::{ECDH_P256, EphemeralPrivateKey, UnparsedPublicKey, agree_ephemeral};
use ring::rand::SystemRandom;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::account::Identity;
use crate::crypto::{AesKey, CryptoError, PUBLIC_KEY_LEN, from_base64, hkdf, is_public_key, sha256, to_base64};
use crate::results::{Handed, Part};
use crate::statement::{self, Signed};

const MAILBOX: &str = "hawk-mailbox-v1";
const WAITING: &str = "hawk-waiting-v1";

/// The longest one may wait, in seconds.
pub const LONGEST: i64 = 7 * 24 * 60 * 60;

/// What a machine signs.
pub fn mailbox(machine: &str, public_key: &[u8], scripts: &[&str], issued: i64) -> String {
    let fields = [
        ("machine", machine),
        ("key", &to_base64(public_key)),
        ("scripts", &scripts.join(",")),
        ("issued", &issued.to_string()),
    ];
    statement::build(MAILBOX, &fields)
}

/// Where to leave a script for a machine that's off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mailbox {
    machine: String,
    key: Vec<u8>,
    /// The kinds it runs; none when it takes none.
    pub scripts: Vec<String>,
}

impl Mailbox {
    /// None unless `machine_key`, which the caller trusts, signed it.
    pub fn read(machine: &str, machine_key: &[u8], signed: &Signed) -> Option<Self> {
        if !statement::verify(machine_key, &signed.statement, &signed.signature) {
            return None;
        }
        let fields = statement::parse(&signed.statement, MAILBOX).filter(|fields| fields.get("machine") == Some(&machine))?;
        let key = from_base64(fields.get("key")?).ok().filter(|key| is_public_key(key))?;
        let scripts = fields.get("scripts")?.split(',').filter(|kind| !kind.is_empty()).map(str::to_owned).collect();
        Some(Self { machine: machine.to_owned(), key, scripts })
    }
}

/// What goes with a script.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Header {
    pub name: String,
    pub language: String,
    pub minutes: u32,
    /// "system", on Windows; none for whoever is signed in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copy: Option<Handed>,
}

/// One for the relay to keep, all but the statement in base64.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Left {
    pub statement: String,
    pub signature: String,
    pub sealed: String,
    /// For the account itself to know it by: what opens `about`, sealed.
    pub key: String,
    /// JSON, as a machine tells of a run, and `until` (s).
    pub about: String,
}

fn bound_to(machine: &str, viewer: &str, run: &str) -> Vec<u8> {
    format!("{WAITING}\0{machine}\0{viewer}\0{run}").into_bytes()
}

/// What one is sealed with. `shared` is the x coordinate of the point both
/// come to.
pub fn agreed(shared: &[u8], one_off: &[u8], mailbox: &[u8]) -> AesKey {
    AesKey::new(&hkdf(shared, &sha256(&[one_off, mailbox].concat()), WAITING))
}

/// Leaves a script for a machine, to run until `not_after` (unix seconds).
/// `now` is in milliseconds.
///
/// # Panics
/// If the operating system has no random numbers to give.
pub fn leave(
    identity: &Identity,
    mailbox: &Mailbox,
    run: &str,
    header: &Header,
    script: &[u8],
    now: i64,
    not_after: i64,
) -> Result<Left, CryptoError> {
    let machine = mailbox.machine.as_str();
    let viewer = to_base64(identity.public_key());
    let handed = Handed::new(identity, machine);
    let mut about = json!({
        "id": run, "name": header.name, "language": header.language, "minutes": header.minutes, "state": "waiting",
        "sent": now, "length": 0, "until": not_after,
    });
    if let Some(account) = &header.account {
        about["account"] = json!(account);
    }
    let about = handed.key()?.seal(run, Part::Waiting, about.to_string().as_bytes());
    let key = handed.sealed.clone();

    let header = serde_json::to_vec(&Header { copy: Some(handed), ..header.clone() }).map_err(|_| CryptoError)?;
    let length = u32::try_from(header.len()).map_err(|_| CryptoError)?.to_be_bytes();
    let plain = [&length, header.as_slice(), script].concat();
    let private = EphemeralPrivateKey::generate(&ECDH_P256, &SystemRandom::new()).map_err(|_| CryptoError)?;
    let one_off = private.compute_public_key().map_err(|_| CryptoError)?;
    let peer = UnparsedPublicKey::new(&ECDH_P256, &mailbox.key);
    let shared = agree_ephemeral(private, &peer, |shared| agreed(shared, one_off.as_ref(), &mailbox.key));
    let sealed = shared.map_err(|_| CryptoError)?.seal(&plain, &bound_to(machine, &viewer, run));
    let sealed = [one_off.as_ref(), &sealed].concat();

    let fields = [
        ("machine", machine),
        ("viewer", &viewer),
        ("run", run),
        ("hash", &to_base64(&sha256(&sealed))),
        ("issued", &now.to_string()),
        ("not_after", &not_after.to_string()),
    ];
    let Signed { statement, signature } = identity.sign(statement::build(WAITING, &fields));
    Ok(Left { statement, signature, sealed: to_base64(&sealed), key, about: to_base64(&about) })
}

/// What the account left, from the key and the `about` it went with.
pub fn about(identity: &Identity, machine: &str, run: &str, key: &str, about: &str) -> Result<Value, CryptoError> {
    let key = crate::results::Key::unseal(identity, machine, &from_base64(key)?)?;
    let about = key.open(run, Part::Waiting, &from_base64(about)?)?;
    serde_json::from_slice(&about).map_err(|_| CryptoError)
}

/// The machine's side: one that's signed as it should be, before it's opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order {
    /// The sender's identity key, base64.
    pub viewer: String,
    pub run: String,
    /// When it was signed (ms).
    pub issued: i64,
    /// Its last second.
    pub not_after: i64,
}

impl Order {
    /// None unless it's for `machine`, and signed by whom it says, over
    /// exactly these bytes. Whether they may is another matter.
    pub fn read(machine: &str, signed: &Signed, sealed: &[u8]) -> Option<Self> {
        let fields = statement::parse(&signed.statement, WAITING).filter(|fields| fields.len() == 6)?;
        let viewer = *fields.get("viewer")?;
        let genuine = fields.get("machine") == Some(&machine)
            && *fields.get("hash")? == to_base64(&sha256(sealed))
            && statement::verify(&from_base64(viewer).ok()?, &signed.statement, &signed.signature);
        let number = |name| fields.get(name)?.parse::<i64>().ok();
        genuine.then_some(Self {
            viewer: viewer.to_owned(),
            run: (*fields.get("run")?).to_owned(),
            issued: number("issued")?,
            not_after: number("not_after")?,
        })
    }

    /// The header and the script. `agree` gives the x coordinate of the point
    /// a mailbox key and this public key come to.
    pub fn open(
        &self,
        machine: &str,
        sealed: &[u8],
        mailbox: &[u8],
        agree: impl FnOnce(&[u8]) -> Option<Vec<u8>>,
    ) -> Result<(Header, Vec<u8>), CryptoError> {
        let (one_off, rest) = sealed.split_at_checked(PUBLIC_KEY_LEN).ok_or(CryptoError)?;
        let shared = agree(one_off).ok_or(CryptoError)?;
        let plain = agreed(&shared, one_off, mailbox).unseal(rest, &bound_to(machine, &self.viewer, &self.run))?;
        let (length, rest) = plain.split_first_chunk::<4>().ok_or(CryptoError)?;
        let length = usize::try_from(u32::from_be_bytes(*length)).map_err(|_| CryptoError)?;
        let (header, script) = rest.split_at_checked(length).ok_or(CryptoError)?;
        Ok((serde_json::from_slice(header).map_err(|_| CryptoError)?, script.to_vec()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ring's own keys work once, which is all a test needs.
    fn machine() -> (Identity, EphemeralPrivateKey, Vec<u8>) {
        let private = EphemeralPrivateKey::generate(&ECDH_P256, &SystemRandom::new()).unwrap();
        let public = private.compute_public_key().unwrap().as_ref().to_vec();
        (Identity::generate(), private, public)
    }

    fn header() -> Header {
        Header { name: "Backup".into(), language: "shell".into(), minutes: 10, account: None, copy: None }
    }

    #[test]
    fn a_mailbox_is_the_machines_own() {
        let (key, _, public) = machine();
        let signed = key.sign(mailbox("pc", &public, &["shell", "cmd"], 5));
        let read = Mailbox::read("pc", key.public_key(), &signed).unwrap();
        assert_eq!((read.key, read.scripts), (public.clone(), vec!["shell".to_owned(), "cmd".into()]));
        assert_eq!(Mailbox::read("another", key.public_key(), &signed), None);
        assert_eq!(Mailbox::read("pc", Identity::generate().public_key(), &signed), None);
        let none = key.sign(mailbox("pc", &public, &[], 5));
        assert!(Mailbox::read("pc", key.public_key(), &none).unwrap().scripts.is_empty());
    }

    #[test]
    fn only_that_machine_opens_it_and_only_as_that_senders() {
        let (key, private, public) = machine();
        let me = Identity::generate();
        let mailbox = Mailbox::read("pc", key.public_key(), &key.sign(mailbox("pc", &public, &["shell"], 5))).unwrap();
        let left = leave(&me, &mailbox, "run", &header(), b"echo hi", 1_000_000, 2000).unwrap();
        let known = about(&me, "pc", "run", &left.key, &left.about).unwrap();
        assert_eq!((&known["name"], &known["until"]), (&json!("Backup"), &json!(2000)));
        assert!(about(&me, "pc", "another", &left.key, &left.about).is_err());

        let sealed = from_base64(&left.sealed).unwrap();
        let signed = Signed { statement: left.statement, signature: left.signature };
        let order = Order::read("pc", &signed, &sealed).unwrap();
        assert_eq!((order.run.as_str(), order.issued, order.not_after), ("run", 1_000_000, 2000));
        assert_eq!(order.viewer, to_base64(me.public_key()));
        assert_eq!(Order::read("another", &signed, &sealed), None);
        assert_eq!(Order::read("pc", &signed, &sealed[1..]), None);
        let later = Signed { statement: signed.statement.replace("not_after=2000", "not_after=9000"), ..signed.clone() };
        assert_eq!(Order::read("pc", &later, &sealed), None);

        // The same bytes, which someone else signed as their own.
        let shared = agree_ephemeral(private, &UnparsedPublicKey::new(&ECDH_P256, &sealed[..65]), <[u8]>::to_vec).unwrap();
        let agree = |_: &[u8]| Some(shared.clone());
        let stolen = Order { viewer: to_base64(Identity::generate().public_key()), ..order.clone() };
        assert!(stolen.open("pc", &sealed, &public, agree).is_err());
        assert!(order.open("pc", &sealed, &public, |_| None).is_err());
        let (opened, script) = order.open("pc", &sealed, &public, agree).unwrap();
        assert_eq!((opened.name.as_str(), script.as_slice()), ("Backup", b"echo hi".as_slice()));
        assert!(opened.copy.unwrap().key().is_ok());
    }
}
