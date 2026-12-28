//! Scripts that were left for this computer while it was off, which the relay
//! hands over once it's back (client-core/src/waiting.rs has how they're
//! sealed and signed).
//!
//! relay -> machine: waiting_script {run, statement, signature, grant, sealed}
//!                   waiting_script_withdrawn {run, by}
//! machine -> relay: mailbox {statement, signature}
//!                   waiting_script_done {run, by, problem?}
//!
//! Whoever may open a shell may leave one, and whether they still may is
//! checked when it's here and not when it was left. It's then a run like any
//! other. What can't be one is a run too, that failed, so that its sender gets
//! to read why; but for these, which only the relay is told: `unreadable`
//! (not for a key this machine still has), `refused` (its sender may not) and
//! `expired`.
//!
//! One that's taken isn't taken again: they're remembered for as long as the
//! relay could hand them over, in the file that has the keys. Without it, none
//! of the old ones open.

use std::collections::BTreeMap;

use hawk_client::crypto::{CryptoError, from_base64, random, to_base64};
use hawk_client::statement::Signed;
use hawk_client::waiting::{Header, LONGEST, Order};
use p256::elliptic_curve::sec1::ToSec1Point;
use p256::{PublicKey, SecretKey};
use serde::{Deserialize, Serialize};

use crate::access::{Access, Admission};

const DAY: i64 = 24 * 60 * 60 * 1000;
/// A key is for this long, and kept until the last script sealed for it has
/// had its last day.
const KEY_FOR: i64 = 7 * DAY;
const KEPT_AFTER: i64 = 8 * DAY;
/// How much a sender's clock may be ahead. With more, it's this one that's
/// wrong: just started, and not told the time yet.
const AHEAD: i64 = 5 * 60 * 1000;

/// As it came.
#[derive(Debug, Clone)]
pub struct Left {
    pub run: String,
    pub signed: Signed,
    pub grant: Option<Signed>,
    pub sealed: Vec<u8>,
}

impl Left {
    /// Whose it's said to be.
    pub fn by(&self) -> &str {
        let viewer = self.signed.statement.lines().find_map(|line| line.strip_prefix("viewer="));
        viewer.unwrap_or_default()
    }
}

/// What to do with one.
#[derive(Debug)]
pub enum Verdict {
    /// It can't be told yet.
    Later,
    /// It was taken before, and the relay hasn't heard.
    Again,
    Never(&'static str),
    Now(Box<Taken>),
}

#[derive(Debug)]
pub struct Taken {
    pub order: Order,
    pub who: Admission,
    pub header: Header,
    pub script: Vec<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Key {
    /// Base64.
    private: String,
    /// Unix milliseconds.
    made: i64,
    replaced: Option<i64>,
}

impl Key {
    fn new(now: i64) -> Self {
        // Nearly any 32 bytes are one.
        let secret = std::iter::repeat_with(|| SecretKey::from_slice(&random::<32>())).flatten().next();
        let private = to_base64(&secret.expect("it goes on until there's one").to_bytes());
        Self { private, made: now, replaced: None }
    }

    fn secret(&self) -> Option<SecretKey> {
        SecretKey::from_slice(&from_base64(&self.private).ok()?).ok()
    }

    fn agree(&self, peer: &[u8]) -> Option<Vec<u8>> {
        let shared = self.secret()?.diffie_hellman(&PublicKey::from_sec1_bytes(peer).ok()?);
        Some(shared.raw_secret_bytes().to_vec())
    }

    fn public(&self) -> Option<Vec<u8>> {
        Some(self.secret()?.public_key().to_sec1_point(false).as_bytes().to_vec())
    }
}

/// The keys scripts are sealed for, the newest last, and what came with them.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Mailbox {
    keys: Vec<Key>,
    /// By sender and run: its last second.
    taken: BTreeMap<String, i64>,
}

impl Mailbox {
    /// The public key to seal for now, and whether there's something new to
    /// save first.
    pub fn current(&mut self, now: i64) -> (Vec<u8>, bool) {
        let before = (self.keys.len(), self.taken.len());
        self.keys.retain(|key| key.replaced.is_none_or(|replaced| now - replaced < KEPT_AFTER));
        self.taken.retain(|_, not_after| now < not_after.saturating_mul(1000).saturating_add(KEPT_AFTER));
        // One from later is from when the clock was wrong.
        let fresh = |key: &&Key| key.replaced.is_none() && (0..KEY_FOR).contains(&(now - key.made + AHEAD));
        if let Some(public) = self.keys.last().filter(fresh).and_then(Key::public) {
            return (public, before != (self.keys.len(), self.taken.len()));
        }
        for key in &mut self.keys {
            key.replaced.get_or_insert(now);
        }
        let key = Key::new(now);
        let public = key.public().expect("a key just made");
        self.keys.push(key);
        (public, true)
    }

    fn open(&self, machine: &str, order: &Order, sealed: &[u8]) -> Result<(Header, Vec<u8>), CryptoError> {
        let with = |key: &Key| order.open(machine, sealed, &key.public()?, |peer| key.agree(peer)).ok();
        self.keys.iter().rev().find_map(with).ok_or(CryptoError)
    }

    /// Whether it may run, and whether `access` has something new to save.
    pub fn check(
        &self,
        held: &Left,
        (machine, owner_key): (&str, &str),
        access: &mut Access,
        now: i64,
    ) -> (Verdict, bool) {
        let seconds = now / 1000;
        let Some(order) = Order::read(machine, &held.signed, &held.sealed).filter(|order| order.run == held.run) else {
            return (Verdict::Never("refused"), false);
        };
        if self.taken.contains_key(&name(&order.viewer, &order.run)) {
            return (Verdict::Again, false);
        }
        if order.issued > now + AHEAD {
            return (Verdict::Later, false);
        }
        if seconds >= order.not_after {
            return (Verdict::Never("expired"), false);
        }
        if order.not_after - order.issued / 1000 > LONGEST + 60 * 60 {
            return (Verdict::Never("refused"), false);
        }
        let (who, news) = match access.admit(machine, owner_key, &order.viewer, held.grant.as_ref(), seconds) {
            Ok(admitted) => admitted,
            Err(why) => {
                tracing::info!("a script that was left here is refused: {why}");
                return (Verdict::Never("refused"), false);
            }
        };
        let verdict = match self.open(machine, &order, &held.sealed) {
            _ if who.single_view.is_some() || !who.may_open_shells() => Verdict::Never("refused"),
            Ok((header, script)) => Verdict::Now(Box::new(Taken { order, who, header, script })),
            Err(CryptoError) => Verdict::Never("unreadable"),
        };
        (verdict, news)
    }

    pub fn took(&mut self, order: &Order) {
        self.taken.insert(name(&order.viewer, &order.run), order.not_after);
    }
}

fn name(viewer: &str, run: &str) -> String {
    format!("{viewer} {run}")
}

/// What this machine signs about its mailbox; without a key, that it takes
/// nothing.
pub fn mailbox(machine: &str, key: Option<&[u8]>, now: i64) -> String {
    let scripts: &[&str] = if key.is_some() { &crate::scripts::LANGUAGES } else { &[] };
    hawk_client::waiting::mailbox(machine, key.unwrap_or_default(), scripts, now)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::access::tests::{grant, revocation};
    use hawk_client::account::Identity;
    use hawk_client::waiting::{self, leave};

    pub const NOW: i64 = 1_800_000_000_000;

    /// A script left for machine m1, whose key is `machine`.
    pub fn left(
        sender: &Identity,
        machine: &Identity,
        mailbox: &[u8],
        run: &str,
        header: &Header,
        script: &str,
        now: i64,
    ) -> Left {
        let signed = machine.sign(super::mailbox("m1", Some(mailbox), now));
        let mailbox = waiting::Mailbox::read("m1", machine.public_key(), &signed).unwrap();
        let left = leave(sender, &mailbox, run, header, script.as_bytes(), now, now / 1000 + 3600).unwrap();
        let signed = Signed { statement: left.statement, signature: left.signature };
        Left { run: run.into(), signed, grant: None, sealed: from_base64(&left.sealed).unwrap() }
    }

    pub fn header() -> Header {
        Header { name: "Test".into(), language: "shell".into(), minutes: 1, account: None, copy: None }
    }

    #[test]
    fn a_key_is_replaced_and_kept_for_what_is_on_its_way() {
        let mut mailbox = Mailbox::default();
        let (first, new) = mailbox.current(NOW);
        assert!(new && first.len() == 65);
        assert_eq!(mailbox.current(NOW + 6 * DAY), (first.clone(), false));
        // The clock went back a little, or was wrong altogether.
        assert_eq!(mailbox.current(NOW - 60_000), (first.clone(), false));
        let (second, new) = mailbox.current(NOW + 7 * DAY);
        assert!(new && second != first);
        assert_eq!(mailbox.keys.len(), 2);

        // It says the same after a restart, and lets go of the old one in time.
        let mut mailbox: Mailbox = serde_json::from_str(&serde_json::to_string(&mailbox).unwrap()).unwrap();
        assert_eq!(mailbox.current(NOW + 8 * DAY), (second.clone(), false));
        mailbox.current(NOW + 15 * DAY);
        assert!(mailbox.keys.iter().all(|key| key.public().unwrap() != first));
    }

    #[test]
    fn it_runs_what_its_sender_still_may_and_nothing_else() {
        let (owner, friend, machine) = (Identity::generate(), Identity::generate(), Identity::generate());
        let (owner_key, friend_key) = (to_base64(owner.public_key()), to_base64(friend.public_key()));
        let mut mailbox = Mailbox::default();
        let key = mailbox.current(NOW).0;
        let mut access = Access::default();
        let check = |mailbox: &Mailbox, held: &Left, access: &mut Access, now| {
            match mailbox.check(held, ("m1", &owner_key), access, now).0 {
                Verdict::Later => "later",
                Verdict::Again => "again",
                Verdict::Never(why) => why,
                Verdict::Now(_) => "now",
            }
        };
        let held = left(&owner, &machine, &key, "a", &header(), "echo hi", NOW);
        assert_eq!(check(&mailbox, &held, &mut access, NOW + 1000), "now");
        assert_eq!(check(&mailbox, &held, &mut access, NOW + 3_600_000), "expired");
        // This computer woke up in the past.
        assert_eq!(check(&mailbox, &held, &mut access, NOW - DAY), "later");
        assert_eq!(check(&mailbox, &Left { run: "b".into(), ..held.clone() }, &mut access, NOW), "refused");
        assert_eq!(check(&mailbox, &Left { sealed: vec![0; 200], ..held.clone() }, &mut access, NOW), "refused");
        assert_eq!(check(&Mailbox::default(), &held, &mut access, NOW), "unreadable");

        let mut friends = left(&friend, &machine, &key, "a", &header(), "echo hi", NOW);
        assert_eq!(check(&mailbox, &friends, &mut access, NOW), "refused");
        friends.grant = Some(grant(&owner, &friend_key, &[("single_view", "1")]));
        assert_eq!(check(&mailbox, &friends, &mut access, NOW), "refused");
        for role in ["view", "control"] {
            friends.grant = Some(grant(&owner, &friend_key, &[("role", role)]));
            assert_eq!(check(&mailbox, &friends, &mut access, NOW), "refused", "{role}");
        }
        friends.grant = Some(grant(&owner, &friend_key, &[]));
        assert_eq!(check(&mailbox, &friends, &mut access, NOW), "now");
        // Taken away since it was left.
        access.revoke("m1", &owner_key, &[revocation(&owner, &friend_key, "2000")]);
        assert_eq!(check(&mailbox, &friends, &mut access, NOW), "refused");

        let Verdict::Now(taken) = mailbox.check(&held, ("m1", &owner_key), &mut access, NOW).0 else { panic!("refused") };
        assert_eq!((taken.header.name.as_str(), taken.script.as_slice()), ("Test", b"echo hi".as_slice()));
        mailbox.took(&taken.order);
        assert_eq!(check(&mailbox, &held, &mut access, NOW), "again");
        // Until nobody could hand it over any more.
        mailbox.current(NOW + 5 * DAY);
        assert_eq!(check(&mailbox, &held, &mut access, NOW), "again");
        mailbox.current(NOW + 9 * DAY);
        assert!(mailbox.taken.is_empty());
    }
}
