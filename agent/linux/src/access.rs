//! Who may come in, and what they may do: what the list of changes of this
//! machine's fleet says (client/src/fleet.rs). The relay only passes the list
//! on. Every rule here is agent/windows/service/access.cpp's too.
//!
//! The first change was vouched for by the enrollment code, and those after it
//! follow from there, so what's kept never goes back. A relay could still hold
//! some back: the owner says, with each join, how many there are, and nobody
//! is let in until they're all here.
//!
//! This machine may be told to wait with what's new, or to have someone here
//! accept it (`[[remote]]` in config.rs). Then a change that gives somebody
//! more here leaves behind what they had before it, for as long as it waits,
//! and what someone may do is what they have by all of those and by the list
//! as it is. So what's taken away is gone at once, and given back it's new.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{SystemTime, UNIX_EPOCH};

use hawk_client::fleet::{Fleet, Gains, Group, Kind, Permissions, Place, Refused, Settings};
use hawk_client::statement::{self, Signed};
use serde::{Deserialize, Serialize};

use crate::account::As;
use crate::config::{Above, Takes, Terms};

/// How long a share for one visit still works after its viewer left, for a
/// dashboard that lost its connection.
const VISIT_GRACE: i64 = 60;

const CATCHING_UP: &str = "this machine is waiting for the newest changes to its fleet";
const NOT_IN_FLEET: &str = "this machine isn't in its fleet yet, or not any more";
const NO_ACCESS: &str = "you don't have access to this machine, or not any more";
const TAKEN_AWAY: &str = "you may not do this here any more";
const TOO_NEW: &str = "you've been given access, and this machine waits a while before that counts";
const NOT_ACCEPTED: &str = "you've been given access, and someone at this machine has to accept it first";

/// What the list doesn't say, kept beside it.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Notes {
    /// Shares for one visit, as `ID NUMBER` with the change that made them so:
    /// when they were used (s).
    visits: BTreeMap<String, i64>,
    /// The newest change the owner said there is.
    newest: u64,
    /// It has been in its fleet. What the list said by then is as whoever added
    /// it wanted it; only what comes later is new.
    joined: bool,
    /// The changes that wait, oldest first.
    pub waiting: Vec<Waiting>,
}

/// A change that lets people do more here than before, and doesn't count yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Waiting {
    pub number: u64,
    /// Since when it's here, by this machine's clock (s).
    pub seen: i64,
    /// The address of who made it.
    pub by: String,
    /// What's new for whom, by address, and the settings as the list has them.
    pub people: BTreeMap<String, String>,
    pub settings: String,
    /// All of it was taken back since, so it's nothing to show. It holds back
    /// what it did until its time all the same: given again, it waits by its
    /// own change, and whatever else there is to get around this doesn't.
    #[serde(default)]
    pub gone: bool,
}

pub struct Access {
    machine: String,
    /// This machine's public key, base64: the list has it too.
    key: String,
    fleet: Fleet,
    pub notes: Notes,
    terms: Terms,
    /// What the fleet was, to this machine, before each change that waits.
    before: Vec<Fleet>,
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
    /// The accounts they signed in to with a password, by name (`sign_in`).
    pub signed_in: BTreeSet<String>,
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
        let signed_in = matches!(account, As::Named(name) if self.signed_in.contains(name));
        self.may(&as_account(permission, account)) || signed_in && self.may(&format!("{permission}@password"))
    }

    /// With those of `other` too, who is the same person.
    #[must_use]
    pub fn with_passwords_of(mut self, other: &Self) -> Self {
        self.signed_in.extend(other.signed_in.iter().cloned());
        self
    }

    /// The same without the accounts they signed in to: for what is done once
    /// they're gone.
    #[must_use]
    pub fn without_passwords(&self) -> Self {
        Self { signed_in: BTreeSet::new(), ..self.clone() }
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
    pub fn new(machine: String, key: String, changes: &[Signed], mut notes: Notes, terms: Terms) -> Result<Self, Refused> {
        let (first, rest) = changes.split_first().ok_or(Refused::Malformed)?;
        let mut fleet = Fleet::start(first)?;
        let mut before = Vec::new();
        for change in rest {
            let was = notes.waiting.iter().any(|waiting| waiting.number == fleet.number + 1).then(|| fleet.about(&machine));
            if fleet.add(change).is_err() {
                break;
            }
            before.extend(was);
        }
        // One that's to come again is new then.
        notes.waiting.truncate(before.len());
        Ok(Self { machine, key, fleet, notes, terms, before })
    }

    /// Goes by these from now on. What was waiting may count then.
    pub fn go_by(&mut self, terms: Terms) {
        self.terms = terms;
    }

    /// Of the newest change that's here.
    pub fn number(&self) -> u64 {
        self.fleet.number
    }

    /// The fleet this machine is in, and those that's in, for their settings.
    pub fn above(&self, now: i64) -> Above {
        let Some(machine) = self.fleet.machines.get(&self.machine).filter(|listed| listed.key == self.key) else {
            return Above::default();
        };
        let later: Vec<_> = self.still(Takes::Later, now).map(|before| self.settings(before)).collect();
        let settings = self.fleet.settings(&machine.fleet);
        let looser = settings.iter().filter(|(_, setting)| setting.looser);
        let new = looser.filter(|(key, setting)| later.iter().any(|before| before.get(key) != Some(setting)));
        Above {
            new: new.map(|(key, _)| key.to_owned()).collect(),
            fleets: self.fleet.upwards(&machine.fleet).map(|(_, inner)| inner.clone()).collect(),
        }
    }

    fn settings(&self, fleet: &Fleet) -> Settings {
        fleet.machines.get(&self.machine).map(|machine| fleet.settings(&machine.fleet)).unwrap_or_default()
    }

    /// Takes in what the relay passed on, and gives back what's new of it, to
    /// keep. What doesn't follow is passed over: some of it may have come
    /// already, and the rest nobody was allowed to make.
    pub fn take(&mut self, changes: Vec<Signed>, now: i64) -> Vec<Signed> {
        changes.into_iter().filter(|change| self.take_one(change, now)).collect()
    }

    fn take_one(&mut self, change: &Signed, now: i64) -> bool {
        let before = self.notes.joined.then(|| self.fleet.about(&self.machine));
        let owner = self.fleet.owner.clone();
        if let Err(why) = self.fleet.add(change) {
            tracing::warn!("passing over a change to this machine's fleet: {why}");
            return false;
        }
        if self.fleet.owner != owner {
            // Whoever had it can't hold up everyone from here on.
            self.notes.newest = self.notes.newest.min(self.fleet.number);
        }
        for (waiting, before) in self.notes.waiting.iter_mut().zip(&self.before).filter(|(waiting, _)| !waiting.gone) {
            let left = self.fleet.gains(before, &self.machine);
            let settings = Settings::parse(&waiting.settings).unwrap_or_default();
            waiting.gone = !waiting.people.keys().any(|address| left.people.contains_key(address))
                && !settings.iter().any(|(key, _)| left.settings.get(key).is_some());
        }
        let Some(before) = before else { return true };
        let Gains { people, settings } = self.fleet.gains(&before, &self.machine);
        let by = statement::parse(&change.statement, "hawk-fleet-v1").and_then(|fields| self.fleet.address(fields.get("by")?));
        let waiting = Waiting {
            number: self.fleet.number,
            // A clock that's far behind would otherwise be done waiting once
            // it's right.
            seen: now.max(self.fleet.time),
            by: by.unwrap_or("someone who isn't in it any more").to_owned(),
            people: people.into_iter().map(|(address, permissions)| (address, permissions.to_string())).collect(),
            settings: settings.to_string(),
            gone: false,
        };
        if self.waits(&waiting, now) {
            self.notes.waiting.push(waiting);
            self.before.push(before);
        }
        true
    }

    /// Whether what's from `seen` is still too new.
    fn is_new(&self, takes: Takes, seen: i64, now: i64) -> bool {
        match takes {
            Takes::Now => false,
            Takes::Later => now < seen.saturating_add(self.terms.wait),
            Takes::Here => true,
        }
    }

    fn waits(&self, waiting: &Waiting, now: i64) -> bool {
        let settings = !waiting.settings.is_empty() && self.terms.looser == Takes::Later;
        !waiting.people.is_empty() && self.is_new(self.terms.access, waiting.seen, now)
            || settings && self.is_new(Takes::Later, waiting.seen, now)
    }

    /// What there was before each change that's still too new.
    fn still(&self, takes: Takes, now: i64) -> impl Iterator<Item = &Fleet> {
        let all = self.notes.waiting.iter().zip(&self.before);
        all.filter(move |(waiting, _)| self.is_new(takes, waiting.seen, now)).map(|(_, before)| before)
    }

    /// Lets go of what has waited for long enough, and up to the change that was
    /// `accepted` here. Whether there was any.
    pub fn settle(&mut self, accepted: Option<u64>, now: i64) -> bool {
        let count = self.before.len();
        let keep: Vec<bool> = self
            .notes
            .waiting
            .iter()
            .map(|waiting| accepted.is_none_or(|number| waiting.number > number) && self.waits(waiting, now))
            .collect();
        let (mut one, mut other) = (keep.iter(), keep.iter());
        self.notes.waiting.retain(|_| one.next() == Some(&true));
        self.before.retain(|_| other.next() == Some(&true));
        self.before.len() < count
    }

    /// All there was is here. Whether that's the first time this machine is in
    /// its fleet, which is something to keep.
    pub fn caught_up(&mut self) -> bool {
        let joins = !self.notes.joined && self.fleet.machines.get(&self.machine).is_some_and(|listed| listed.key == self.key);
        self.notes.joined |= joins;
        joins
    }

    /// What waits, and what of it is still to come.
    pub fn waiting(&self) -> impl Iterator<Item = &Waiting> {
        self.notes.waiting.iter().filter(|waiting| !waiting.gone)
    }

    /// When this one counts; None if that's for someone here to say.
    pub fn until(&self, waiting: &Waiting) -> Option<i64> {
        let accept = !waiting.people.is_empty() && self.terms.access == Takes::Here;
        (!accept).then(|| waiting.seen.saturating_add(self.terms.wait))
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
        let now = self.standing(&who.key, &who.visits, now)?;
        Ok(Admission { signed_in: who.signed_in.clone(), ..now })
    }

    /// Why someone let in earlier may not do this any more, if so.
    pub fn ended(&self, who: &Admission, permission: &str, account: &As, now: i64) -> Option<&'static str> {
        match self.again(who, now) {
            Ok(now) if now.may_as(permission, account) => None,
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
        let used: BTreeSet<Visit> = self
            .notes
            .visits
            .iter()
            .filter(|(_, left)| now - **left > VISIT_GRACE)
            .filter_map(|(visit, _)| visit.split_once(' ').and_then(|(id, once)| Some((id.to_owned(), once.parse().ok()?))))
            .filter(|visit| !here_by.contains(visit))
            .collect();
        let (mut permissions, mut visits, mut once) = self.by(&self.fleet, person, now, &used).ok_or(NO_ACCESS)?;
        for before in self.still(self.terms.access, now) {
            let (had, those, only) = self.by(before, person, now, &used).unwrap_or_default();
            permissions = permissions.and(&had);
            // Without the visits, there would be nothing left by that either.
            once |= only;
            let more: Vec<Visit> = those.into_iter().filter(|visit| !visits.contains(visit)).collect();
            visits.extend(more);
        }
        if permissions.is_empty() {
            return Err(if self.terms.access == Takes::Here { NOT_ACCEPTED } else { TOO_NEW });
        }
        // A new one is somebody new here, for as long as that waits.
        let owner = person == self.fleet.owner && permissions == Permissions::everything();
        Ok(Admission { key: person.to_owned(), owner, permissions, visits, once, signed_in: BTreeSet::new() })
    }

    /// What someone has by `fleet`, the shares among it that end with this
    /// visit, and whether that's all of it.
    fn by(&self, fleet: &Fleet, person: &str, now: i64, used: &BTreeSet<Visit>) -> Option<(Permissions, Vec<Visit>, bool)> {
        if person == fleet.owner {
            return Some((Permissions::everything(), Vec::new(), false));
        }
        let place = Place::Machine(self.machine.clone());
        let through: Vec<_> = fleet.through(person, &place, now, used).map(|(id, group, _)| (id, group)).collect();
        let visit = |(id, group): &(&str, &Group)| match group.kind {
            Kind::Share { once: Some(once) } => Some(((*id).to_owned(), once)),
            _ => None,
        };
        let visits: Vec<Visit> = through.iter().filter_map(visit).collect();
        let once = visits.len() == through.len();
        (!through.is_empty()).then(|| (through.iter().map(|(_, group)| &group.permissions).collect(), visits, once))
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

    pub const AT_ONCE: Terms = Terms { access: Takes::Now, looser: Takes::Here, wait: 100 };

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

    /// [`Access::ended`], for what's as no account of the computer's.
    fn ended(access: &Access, who: &Admission, permission: &str, now: i64) -> Option<&'static str> {
        match access.again(who, now) {
            Ok(now) if now.may(permission) => None,
            Ok(_) => Some(TAKEN_AWAY),
            Err(why) => Some(why),
        }
    }

    /// Someone let in by hand.
    pub fn admission(key: &str, owner: bool, permissions: &str) -> Admission {
        let permissions = if owner { Permissions::everything() } else { Permissions::parse(permissions).unwrap() };
        Admission { key: key.into(), owner, permissions, visits: Vec::new(), once: false, signed_in: BTreeSet::new() }
    }

    impl Home {
        pub fn new() -> Self {
            let (owner, machine) = (Identity::generate(), Identity::generate());
            let first = owner.sign(fleet::create("home", &key(&owner), "o@example.com", "Home", NOW - 1000));
            let access = Access::new("m1".into(), key(&machine), std::slice::from_ref(&first), Notes::default(), AT_ONCE);
            let mut home = Self { access: access.unwrap(), owner, changes: vec![first], machine };
            let key = key(&home.machine);
            home.change("add-machine", &[("id", "m1"), ("key", &key), ("into", "home")]);
            assert!(home.access.caught_up() && !home.access.caught_up());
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
            assert_eq!(self.access.take(vec![change], NOW).len(), 1);
        }

        /// The id of what's shared with somebody.
        pub fn share_of(with: &Identity) -> String {
            to_base64(&hawk_client::crypto::sha256(key(with).as_bytes())).replace(['+', '/', '='], "-")
        }

        /// With some of the usual fields replaced.
        pub fn share(&mut self, with: &Identity, permissions: &str, changes: &[(&str, &str)]) {
            let (person, machine) = (key(with), key(&self.machine));
            let id = Self::share_of(with);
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
        assert_eq!(ended(&home.access, &who, "screen.watch", NOW), None);
        assert_eq!(ended(&home.access, &who, "terminal.open@user", NOW), Some(TAKEN_AWAY));
        let id = home.access.fleet.groups.keys().next().unwrap().clone();
        home.change("remove-group", &[("id", &id)]);
        assert_eq!(ended(&home.access, &who, "screen.watch", NOW), Some(NO_ACCESS));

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
        assert_eq!(ended(&home.access, &who, "screen.watch", NOW + 8), None);
        assert_eq!(ended(&home.access, &who, "screen.watch", NOW + 9), Some(NO_ACCESS));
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
        assert!(home.access.take(before, NOW).is_empty(), "it doesn't go back");
        assert!(home.access.take(vec![forged], NOW).is_empty());
        let later = home.sign("rename-fleet", &[("id", "home"), ("name", "Ours")]);
        assert_eq!(home.access.take(vec![home.changes[2].clone(), later], NOW).len(), 1, "the one it had is passed over");
        assert_eq!(home.access.number(), 4);
    }

    #[test]
    fn a_gap_in_what_was_kept_is_filled_again() {
        let mut home = Home::new();
        let guest = Identity::generate();
        home.share(&guest, "screen.watch", &[]);
        let gap = [&home.changes[..1], &home.changes[2..]].concat();
        let mut again = Access::new("m1".into(), key(&home.machine), &gap, Notes::default(), AT_ONCE).unwrap();
        assert_eq!((again.number(), again.who(&key(&guest), NOW)), (1, Err(NOT_IN_FLEET)));
        assert_eq!(again.take(home.changes[1..].to_vec(), NOW).len(), 2);
        assert!(again.who(&key(&guest), NOW).is_ok());
        assert!(Access::new("m1".into(), key(&home.machine), &gap[1..], Notes::default(), AT_ONCE).is_err());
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
        assert_eq!(ended(&home.access, &inside, "screen.watch", NOW), Some(CATCHING_UP));
        // Nor after a restart.
        let notes = serde_json::from_str(&serde_json::to_string(&home.access.notes).unwrap()).unwrap();
        let mut again = Access::new("m1".into(), key(&home.machine), &home.changes, notes, AT_ONCE).unwrap();
        assert_eq!(again.admit(&person, 0, NOW).0, Err(CATCHING_UP));
        assert_eq!(again.take(vec![change], NOW).len(), 1);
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
        assert_eq!(ended(&home.access, &who, "screen.watch", NOW + 500), None);
        // Shared again, it's one more.
        home.share(&guest, "screen.watch", &[("once", "1")]);
        assert!(home.access.who(&person, NOW + 500).is_ok());
    }

    fn waiting(access: Takes, looser: Takes) -> Home {
        let mut home = Home::new();
        home.access.go_by(Terms { access, looser, wait: 100 });
        home
    }

    #[test]
    fn what_is_new_waits_and_what_is_gone_does_not() {
        let mut home = waiting(Takes::Later, Takes::Here);
        let guest = Identity::generate();
        let person = key(&guest);
        home.share(&guest, "screen.watch", &[]);
        assert_eq!(home.access.who(&person, NOW + 99), Err(TOO_NEW));
        assert!(home.owner().owner, "nothing is new to them");
        let [ref waiting] = home.access.notes.waiting[..] else { panic!("one waits") };
        assert_eq!((waiting.by.as_str(), waiting.people["g@example.com"].as_str()), ("o@example.com", "screen.watch"));
        assert_eq!((waiting.number, home.access.until(waiting)), (3, Some(NOW + 100)));
        assert!(!home.access.settle(None, NOW + 99) && home.access.settle(None, NOW + 100));
        let who = home.access.who(&person, NOW + 100).unwrap();

        // More of it waits, with what they had meanwhile.
        home.share(&guest, "screen.watch,terminal.open@user", &[]);
        let some = home.access.again(&who, NOW + 1).unwrap();
        assert!(some.may("screen.watch") && !some.may_as("terminal.open", &As::User));
        assert!(home.access.who(&person, NOW + 100).unwrap().may_as("terminal.open", &As::User));

        // Taken away, it's gone, and given back it's as new as ever.
        assert!(home.access.settle(None, NOW + 100));
        home.share(&guest, "power.lock", &[]);
        assert_eq!(home.access.who(&person, NOW), Err(TOO_NEW));
        home.share(&guest, "screen.watch", &[]);
        assert_eq!(home.access.who(&person, NOW), Err(TOO_NEW));
        let shown: Vec<_> = home.access.waiting().map(|waiting| waiting.people["g@example.com"].as_str()).collect();
        assert_eq!((home.access.notes.waiting.len(), shown), (2, vec!["screen.watch"]), "the first is for nothing now");
        assert!(home.access.who(&person, NOW + 100).is_ok());
    }

    /// It isn't said to wait any more, and still holds back what it did.
    #[test]
    fn what_is_taken_back_is_not_shown() {
        let mut home = waiting(Takes::Later, Takes::Later);
        let shown = |home: &Home| home.access.waiting().map(|waiting| waiting.settings.clone()).collect::<Vec<_>>();
        home.change("settings", &[("id", "home"), ("settings", "+files.enabled=true")]);
        home.change("settings", &[("id", "home"), ("settings", "+files.enabled=true,+shell.enabled=true")]);
        assert_eq!(shown(&home), ["+files.enabled=true", "+shell.enabled=true"]);
        home.change("settings", &[("id", "home"), ("settings", "files.enabled=false,+shell.enabled=true")]);
        assert_eq!(shown(&home), ["+shell.enabled=true"], "the other one still waits");
        home.change("settings", &[("id", "home"), ("settings", "+files.enabled=true,+shell.enabled=true")]);
        assert_eq!(shown(&home), ["+shell.enabled=true", "+files.enabled=true"], "and given again it's new");
        assert_eq!(home.access.above(NOW).new.len(), 2);
        // Somebody's, with the longer one given meanwhile.
        let guest = Identity::generate();
        home.share(&guest, "screen.watch", &[("until", &(NOW + 1000).to_string())]);
        home.share(&guest, "screen.watch", &[]);
        assert_eq!((home.access.waiting().count(), home.access.who(&key(&guest), NOW)), (4, Err(TOO_NEW)));
        home.change("remove-group", &[("id", &Home::share_of(&guest))]);
        assert_eq!(home.access.waiting().count(), 2);
    }

    #[test]
    fn it_still_waits_after_a_restart() {
        let mut home = waiting(Takes::Later, Takes::Later);
        let guest = Identity::generate();
        home.change("rename-fleet", &[("id", "home"), ("name", "Ours")]);
        home.share(&guest, "screen.watch", &[]);
        home.change("settings", &[("id", "home"), ("settings", "+shell.enabled=true,+files.enabled=true")]);
        let again = |changes: &[Signed], home: &Home| {
            let notes = serde_json::from_str(&serde_json::to_string(&home.access.notes).unwrap()).unwrap();
            let terms = Terms { access: Takes::Later, looser: Takes::Later, wait: 100 };
            Access::new("m1".into(), key(&home.machine), changes, notes, terms).unwrap()
        };
        let access = again(&home.changes, &home);
        assert_eq!(access.who(&key(&guest), NOW + 99), Err(TOO_NEW));
        assert!(access.who(&key(&guest), NOW + 100).is_ok());
        assert_eq!((access.above(NOW + 99).new.len(), access.above(NOW + 100).new.len()), (2, 0));
        // What wasn't kept whole is new once it's here again.
        let mut access = again(&home.changes[..4], &home);
        assert_eq!((access.notes.waiting.len(), access.above(NOW).fleets.len()), (1, 1));
        assert_eq!(access.take(home.changes[4..].to_vec(), NOW + 50).len(), 1);
        assert_eq!((access.above(NOW + 149).new.len(), access.above(NOW + 150).new.len()), (2, 0));
    }

    #[test]
    fn someone_at_the_machine_accepts_it() {
        let mut home = waiting(Takes::Here, Takes::Here);
        let (guest, other) = (Identity::generate(), Identity::generate());
        home.share(&guest, "screen.watch", &[]);
        assert_eq!(home.access.who(&key(&guest), NOW + 1_000_000), Err(NOT_ACCEPTED));
        assert!(!home.access.settle(None, NOW + 1_000_000));
        home.share(&other, "screen.watch", &[]);
        assert_eq!(home.access.until(&home.access.notes.waiting[0]), None);
        // Up to where they saw it.
        assert!(home.access.settle(Some(3), NOW));
        assert!(home.access.who(&key(&guest), NOW).is_ok());
        assert_eq!(home.access.who(&key(&other), NOW), Err(NOT_ACCEPTED));
        // Nor does it wait any more once the machine is told not to.
        home.access.go_by(AT_ONCE);
        assert!(home.access.settle(None, NOW) && home.access.who(&key(&other), NOW).is_ok());
    }

    /// By someone other than the owner.
    fn by(home: &mut Home, who: &Identity, kind: &str) {
        let fleet = Fleet::read(&home.changes).0.unwrap();
        home.changes.push(who.sign(fleet.next(&key(who), NOW - 1000, kind, &[])));
        assert_eq!(home.access.take(home.changes[home.changes.len() - 1..].to_vec(), NOW).len(), 1);
    }

    #[test]
    fn a_new_owner_is_somebody_new() {
        let mut home = waiting(Takes::Later, Takes::Here);
        let (next, before) = (Identity::generate(), key(&home.owner));
        let person = key(&next);
        let offer = [("person", person.as_str()), ("address", "n@example.com"), ("stays", "were")];
        home.share(&next, "screen.watch", &[]);
        assert!(home.access.settle(None, NOW + 100));
        home.change("offer", &offer);
        assert!(!home.access.who(&person, NOW).unwrap().may("screen.control"), "it's only held out");
        by(&mut home, &next, "take-over");
        // Until then they have what they had, and nobody less than that.
        let who = home.access.who(&person, NOW + 99).unwrap();
        assert!(!who.owner && who.may("screen.watch") && !who.may("screen.control"));
        assert_eq!(home.access.notes.waiting[0].people["n@example.com"], "*,*@*");
        let was = home.access.who(&before, NOW).unwrap();
        assert!(!was.owner && was.may("screen.control") && was.may_as("terminal.open", &As::User));
        assert!(was.may_as("terminal.open", &As::System));
        let who = home.access.who(&person, NOW + 100).unwrap();
        assert!(who.owner && who.may_as("terminal.open", &As::System));
    }

    #[test]
    fn whoever_had_it_holds_nobody_up() {
        let mut home = Home::new();
        let (next, before) = (Identity::generate(), key(&home.owner));
        home.change("offer", &[("person", &key(&next)), ("address", "n@example.com"), ("stays", "")]);
        assert_eq!(home.access.admit(&before, 1_000_000, NOW), (Err(CATCHING_UP), true));
        by(&mut home, &next, "take-over");
        assert!(home.admit(&next).unwrap().owner);
        assert_eq!(home.access.admit(&before, 1_000_000, NOW), (Err(CATCHING_UP), false));
        assert_eq!(home.access.who(&before, NOW), Err(NO_ACCESS));
        assert!(home.admit(&next).is_ok());
    }

    #[test]
    fn out_of_the_fleet_and_back_in_is_new() {
        let mut home = waiting(Takes::Later, Takes::Here);
        let guest = Identity::generate();
        home.change("group", &[("id", "g"), ("name", "Us"), ("permissions", "screen.watch"), ("covers", "fleet:home")]);
        let put = [("group", "g"), ("person", &key(&guest)), ("address", "g@example.com"), ("from", "-"), ("until", "-")];
        home.change("put", &put);
        assert!(home.access.settle(None, NOW + 100) && home.access.who(&key(&guest), NOW).is_ok());
        home.change("remove-machine", &[("id", "m1")]);
        let key_of_it = key(&home.machine);
        home.change("add-machine", &[("id", "m1"), ("key", &key_of_it), ("into", "home")]);
        assert_eq!(home.access.who(&key(&guest), NOW), Err(TOO_NEW));
    }

    #[test]
    fn a_visit_that_waits_is_still_one_visit() {
        let mut home = waiting(Takes::Later, Takes::Here);
        let guest = Identity::generate();
        let person = key(&guest);
        home.share(&guest, "screen.watch", &[("once", "1")]);
        assert_eq!(home.access.who(&person, NOW), Err(TOO_NEW));
        let who = home.access.who(&person, NOW + 100).unwrap();
        assert!(who.once && home.access.settle(None, NOW + 100));
        // For good, from when that has waited: until then it's the visit.
        home.share(&guest, "screen.watch", &[]);
        let who = home.access.again(&who, NOW + 1).unwrap();
        assert!(who.once && home.access.left(&who, NOW + 1));
        assert_eq!(home.access.who(&person, NOW + 99), Err(TOO_NEW));
        assert!(home.access.who(&person, NOW + 100).is_ok());
    }

    #[test]
    fn a_clock_that_is_put_right_does_not_end_the_wait() {
        let mut home = waiting(Takes::Later, Takes::Here);
        let guest = Identity::generate();
        home.share(&guest, "screen.watch", &[]);
        let change = home.changes.pop().unwrap();
        let mut access = Access::new("m1".into(), key(&home.machine), &home.changes, Notes { joined: true, ..Notes::default() }, home.access.terms).unwrap();
        assert_eq!(access.take(vec![change], 5).len(), 1);
        assert_eq!(access.who(&key(&guest), NOW - 1000 + 99), Err(TOO_NEW));
    }
}
