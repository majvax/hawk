//! Who may come in, and what they may do: what the list of changes of this
//! machine's fleet says (client/src/fleet.rs). The relay only passes the list
//! on. Every rule here is agent/windows/service/access.cpp's too.
//!
//! The first change was vouched for by the enrollment code, and those after it
//! follow from there, so what's kept never goes back. A relay could still hold
//! some back: the owner says, with each join, how many there are, and nobody
//! is let in until they're all here.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{SystemTime, UNIX_EPOCH};

use hawk_client::fleet::{Fleet, Inner, Kind, Permissions, Place, Refused};
use hawk_client::statement::Signed;
use serde::{Deserialize, Serialize};

use crate::account::As;

/// How long a share for one visit still works after its viewer left, for a
/// dashboard that lost its connection.
const VISIT_GRACE: i64 = 60;

const CATCHING_UP: &str = "this machine is waiting for the newest changes to its fleet";
const NOT_IN_FLEET: &str = "this machine isn't in its fleet yet, or not any more";
const NO_ACCESS: &str = "you don't have access to this machine, or not any more";
const TAKEN_AWAY: &str = "you may not do this here any more";

/// What the list doesn't say, kept beside it.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Notes {
    /// Shares for one visit, as `ID NUMBER` with the change that made them so:
    /// when they were used (s).
    visits: BTreeMap<String, i64>,
    /// The newest change the owner said there is.
    newest: u64,
}

pub struct Access {
    machine: String,
    /// This machine's public key, base64: the list has it too.
    key: String,
    fleet: Fleet,
    pub notes: Notes,
}

/// A share for one visit, and the change that made it so.
type Visit = (String, u64);

/// Someone let in, and what they could do when they were.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Admission {
    /// Their identity key, base64.
    pub key: String,
    /// The fleet's.
    pub owner: bool,
    pub permissions: Permissions,
    /// The shares they're here by that end with this visit.
    visits: Vec<Visit>,
    /// Nothing is left when they do.
    pub once: bool,
}

/// A permission that's as one of the computer's accounts.
pub fn as_account(permission: &str, account: &As) -> String {
    format!("{permission}@{account}")
}

impl Admission {
    pub fn may(&self, permission: &str) -> bool {
        self.permissions.has(permission)
    }

    pub fn may_as(&self, permission: &str, account: &As) -> bool {
        self.may(&as_account(permission, account))
    }
}

pub fn unix_seconds() -> i64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    i64::try_from(now.as_secs()).unwrap_or(i64::MAX)
}

fn note((id, once): &Visit) -> String {
    format!("{id} {once}")
}

impl Access {
    /// By the list as it was kept, up to where it stops making sense: `number`
    /// says how much of it that is.
    pub fn new(machine: String, key: String, changes: &[Signed], notes: Notes) -> Result<Self, Refused> {
        match Fleet::read(changes) {
            (Some(fleet), _) => Ok(Self { machine, key, fleet, notes }),
            (None, refused) => Err(refused.unwrap_or(Refused::Malformed)),
        }
    }

    /// Of the newest change that's here.
    pub fn number(&self) -> u64 {
        self.fleet.number
    }

    /// The fleet this machine is in, and those that's in, for their settings.
    pub fn above(&self) -> impl Iterator<Item = &Inner> {
        let machine = self.fleet.machines.get(&self.machine).filter(|listed| listed.key == self.key);
        machine.into_iter().flat_map(|machine| self.fleet.upwards(&machine.fleet)).map(|(_, inner)| inner)
    }

    /// Takes in what the relay passed on, and gives back what's new of it, to
    /// keep. What doesn't follow is passed over: some of it may have come
    /// already, and the rest nobody was allowed to make.
    pub fn take(&mut self, changes: Vec<Signed>) -> Vec<Signed> {
        let taken = |change: &Signed| match self.fleet.add(change) {
            Ok(()) => true,
            Err(why) => {
                tracing::warn!("passing over a change to this machine's fleet: {why}");
                false
            }
        };
        changes.into_iter().filter(taken).collect()
    }

    /// Whether whoever holds this key may come in, and to do what. `newest` is
    /// the last change they know of. Also whether there's something new to
    /// keep in the notes.
    pub fn admit(&mut self, person: &str, newest: u64, now: i64) -> (Result<Admission, &'static str>, bool) {
        // Only the owner's word holds up everyone: anybody else could keep
        // them all out with it.
        let news = person == self.fleet.owner && newest > self.notes.newest;
        if news {
            self.notes.newest = newest;
        }
        let admitted = if newest > self.fleet.number { Err(CATCHING_UP) } else { self.who(person, now) };
        (admitted, news)
    }

    /// What someone may do here right now, whether they're here or not.
    pub fn who(&self, person: &str, now: i64) -> Result<Admission, &'static str> {
        self.standing(person, &[], now)
    }

    /// The same for someone who is: this visit isn't over.
    pub fn again(&self, who: &Admission, now: i64) -> Result<Admission, &'static str> {
        self.standing(&who.key, &who.visits, now)
    }

    /// Why someone let in earlier may not do this any more, if so.
    pub fn ended(&self, who: &Admission, permission: &str, now: i64) -> Option<&'static str> {
        match self.again(who, now) {
            Ok(now) if now.may(permission) => None,
            Ok(_) => Some(TAKEN_AWAY),
            Err(why) => Some(why),
        }
    }

    fn standing(&self, person: &str, here_by: &[Visit], now: i64) -> Result<Admission, &'static str> {
        if self.notes.newest > self.fleet.number {
            return Err(CATCHING_UP);
        }
        if self.fleet.machines.get(&self.machine).is_none_or(|listed| listed.key != self.key) {
            return Err(NOT_IN_FLEET);
        }
        let key = person.to_owned();
        if person == self.fleet.owner {
            let permissions = Permissions::everything();
            return Ok(Admission { key, owner: true, permissions, visits: Vec::new(), once: false });
        }
        let used: BTreeSet<Visit> = self
            .notes
            .visits
            .iter()
            .filter(|(_, left)| now - **left > VISIT_GRACE)
            .filter_map(|(visit, _)| visit.split_once(' ').and_then(|(id, once)| Some((id.to_owned(), once.parse().ok()?))))
            .filter(|visit| !here_by.contains(visit))
            .collect();
        let place = Place::Machine(self.machine.clone());
        let through: Vec<_> = self.fleet.through(person, &place, now, &used).map(|(id, group, _)| (id, group)).collect();
        if through.is_empty() {
            return Err(NO_ACCESS);
        }
        let visit = |(id, group): &(&str, &hawk_client::fleet::Group)| match group.kind {
            Kind::Share { once: Some(once) } => Some(((*id).to_owned(), once)),
            _ => None,
        };
        let visits: Vec<Visit> = through.iter().filter_map(visit).collect();
        let once = visits.len() == through.len();
        let permissions = through.iter().map(|(_, group)| &group.permissions).collect();
        Ok(Admission { key, owner: false, permissions, visits, once })
    }

    /// A viewer left: their shares for one visit are used from now; whether
    /// that's something new to keep.
    pub fn left(&mut self, who: &Admission, now: i64) -> bool {
        let mut news = false;
        for visit in &who.visits {
            self.notes.visits.entry(note(visit)).or_insert_with(|| {
                news = true;
                now
            });
        }
        news
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use hawk_client::account::Identity;
    use hawk_client::crypto::to_base64;
    use hawk_client::fleet;

    pub const NOW: i64 = 1_800_000_000;

    /// An owner with a machine called `m1` in their fleet.
    pub struct Home {
        pub owner: Identity,
        pub machine: Identity,
        pub access: Access,
        pub changes: Vec<Signed>,
    }

    pub fn key(of: &Identity) -> String {
        to_base64(of.public_key())
    }

    /// Someone let in by hand.
    pub fn admission(key: &str, owner: bool, permissions: &str) -> Admission {
        let permissions = if owner { Permissions::everything() } else { Permissions::parse(permissions).unwrap() };
        Admission { key: key.into(), owner, permissions, visits: Vec::new(), once: false }
    }

    impl Home {
        pub fn new() -> Self {
            let (owner, machine) = (Identity::generate(), Identity::generate());
            let first = owner.sign(fleet::create("home", &key(&owner), "o@example.com", "Home", NOW - 1000));
            let access = Access::new("m1".into(), key(&machine), std::slice::from_ref(&first), Notes::default());
            let mut home = Self { access: access.unwrap(), owner, changes: vec![first], machine };
            let key = key(&home.machine);
            home.change("add-machine", &[("id", "m1"), ("key", &key), ("into", "home")]);
            home
        }

        /// Without passing it on.
        pub fn sign(&self, kind: &str, fields: &[(&str, &str)]) -> Signed {
            let fleet = Fleet::read(&self.changes).0.unwrap();
            self.owner.sign(fleet.next(&key(&self.owner), NOW - 1000, kind, fields))
        }

        pub fn change(&mut self, kind: &str, fields: &[(&str, &str)]) {
            let change = self.sign(kind, fields);
            self.changes.push(change.clone());
            assert_eq!(self.access.take(vec![change]).len(), 1);
        }

        /// With some of the usual fields replaced.
        pub fn share(&mut self, with: &Identity, permissions: &str, changes: &[(&str, &str)]) {
            let (person, machine) = (key(with), key(&self.machine));
            let id = to_base64(&hawk_client::crypto::sha256(person.as_bytes())).replace(['+', '/', '='], "-");
            let mut fields = [
                ("id", id.as_str()),
                ("machine", "m1"),
                ("key", &machine),
                ("person", &person),
                ("address", "g@example.com"),
                ("permissions", permissions),
                ("from", "-"),
                ("until", "-"),
                ("once", "0"),
            ];
            for (name, value) in changes {
                fields.iter_mut().find(|(field, _)| field == name).unwrap().1 = value;
            }
            self.change("share", &fields);
        }

        pub fn admit(&mut self, who: &Identity) -> Result<Admission, &'static str> {
            self.access.admit(&key(who), 0, NOW).0
        }

        /// The owner, let in.
        pub fn owner(&self) -> Admission {
            self.access.who(&key(&self.owner), NOW).unwrap()
        }
    }

    #[test]
    fn what_the_list_says_is_what_they_may() {
        let mut home = Home::new();
        let guest = Identity::generate();
        assert!(home.owner().owner && home.owner().may_as("terminal.open", &As::System));
        assert_eq!(home.admit(&guest), Err(NO_ACCESS));
        home.share(&guest, "screen.watch,terminal.open@user", &[]);
        let who = home.admit(&guest).unwrap();
        assert!(!who.owner && !who.once && who.may("screen.watch") && !who.may("screen.control"));
        assert!(who.may_as("terminal.open", &As::User) && !who.may_as("terminal.open", &As::System));

        // Something is taken away, then all of it.
        home.share(&guest, "screen.watch", &[]);
        assert_eq!(home.access.ended(&who, "screen.watch", NOW), None);
        assert_eq!(home.access.ended(&who, "terminal.open@user", NOW), Some(TAKEN_AWAY));
        let id = home.access.fleet.groups.keys().next().unwrap().clone();
        home.change("remove-group", &[("id", &id)]);
        assert_eq!(home.access.ended(&who, "screen.watch", NOW), Some(NO_ACCESS));

        // In a fleet with the machine under another key, nobody has anything.
        home.change("remove-machine", &[("id", "m1")]);
        let owner = key(&home.owner);
        assert_eq!(home.access.who(&owner, NOW), Err(NOT_IN_FLEET));
        home.change("add-machine", &[("id", "m1"), ("key", &key(&guest)), ("into", "home")]);
        assert_eq!(home.access.who(&owner, NOW), Err(NOT_IN_FLEET));
    }

    #[test]
    fn access_starts_and_ends_when_it_says() {
        let mut home = Home::new();
        let guest = Identity::generate();
        home.share(&guest, "screen.watch", &[("from", "1800000000"), ("until", "1800000009")]);
        let who = home.admit(&guest).unwrap();
        let person = key(&guest);
        assert_eq!(home.access.who(&person, NOW - 1), Err(NO_ACCESS));
        assert_eq!(home.access.ended(&who, "screen.watch", NOW + 8), None);
        assert_eq!(home.access.ended(&who, "screen.watch", NOW + 9), Some(NO_ACCESS));
    }

    #[test]
    fn only_what_follows_is_taken() {
        let mut home = Home::new();
        let (guest, stranger) = (Identity::generate(), Identity::generate());
        let forged = {
            let fleet = Fleet::read(&home.changes).0.unwrap();
            stranger.sign(fleet.next(&key(&stranger), NOW, "remove-machine", &[("id", "m1")]))
        };
        let before = home.changes.clone();
        home.share(&guest, "screen.watch", &[]);
        assert!(home.access.take(before).is_empty(), "it doesn't go back");
        assert!(home.access.take(vec![forged]).is_empty());
        let later = home.sign("rename-fleet", &[("id", "home"), ("name", "Ours")]);
        assert_eq!(home.access.take(vec![home.changes[2].clone(), later]).len(), 1, "the one it had is passed over");
        assert_eq!(home.access.number(), 4);
    }

    #[test]
    fn a_gap_in_what_was_kept_is_filled_again() {
        let mut home = Home::new();
        let guest = Identity::generate();
        home.share(&guest, "screen.watch", &[]);
        let gap = [&home.changes[..1], &home.changes[2..]].concat();
        let mut again = Access::new("m1".into(), key(&home.machine), &gap, Notes::default()).unwrap();
        assert_eq!((again.number(), again.who(&key(&guest), NOW)), (1, Err(NOT_IN_FLEET)));
        assert_eq!(again.take(home.changes[1..].to_vec()).len(), 2);
        assert!(again.who(&key(&guest), NOW).is_ok());
        assert!(Access::new("m1".into(), key(&home.machine), &gap[1..], Notes::default()).is_err());
    }

    #[test]
    fn nobody_comes_in_while_changes_are_held_back() {
        let mut home = Home::new();
        let guest = Identity::generate();
        home.share(&guest, "screen.watch", &[]);
        let (owner, person) = (key(&home.owner), key(&guest));
        let inside = home.admit(&guest).unwrap();
        // A guest can say what they want: it's only they who don't get in.
        assert_eq!(home.access.admit(&person, 99, NOW), (Err(CATCHING_UP), false));
        assert!(home.access.who(&person, NOW).is_ok());

        let change = home.sign("rename-fleet", &[("id", "home"), ("name", "Ours")]);
        assert_eq!(home.access.admit(&owner, 4, NOW), (Err(CATCHING_UP), true));
        assert_eq!(home.access.admit(&person, 0, NOW).0, Err(CATCHING_UP));
        assert_eq!(home.access.ended(&inside, "screen.watch", NOW), Some(CATCHING_UP));
        // Nor after a restart.
        let notes = serde_json::from_str(&serde_json::to_string(&home.access.notes).unwrap()).unwrap();
        let mut again = Access::new("m1".into(), key(&home.machine), &home.changes, notes).unwrap();
        assert_eq!(again.admit(&person, 0, NOW).0, Err(CATCHING_UP));
        assert_eq!(again.take(vec![change]).len(), 1);
        assert!(again.admit(&person, 4, NOW).0.is_ok());
    }

    #[test]
    fn one_visit_is_one_visit() {
        let mut home = Home::new();
        let guest = Identity::generate();
        home.share(&guest, "screen.watch", &[("once", "1")]);
        let who = home.admit(&guest).unwrap();
        assert!(who.once);
        let person = key(&guest);
        assert!(home.access.left(&who, NOW));
        assert!(home.access.who(&person, NOW + VISIT_GRACE).is_ok(), "a dropped connection may come back");
        assert!(!home.access.left(&who, NOW + 30), "it was used the first time");
        assert_eq!(home.access.who(&person, NOW + VISIT_GRACE + 1), Err(NO_ACCESS));
        // Whoever is still here from another window stays until they leave.
        assert_eq!(home.access.ended(&who, "screen.watch", NOW + 500), None);
        // Shared again, it's one more.
        home.share(&guest, "screen.watch", &[("once", "1")]);
        assert!(home.access.who(&person, NOW + 500).is_ok());
    }
}
