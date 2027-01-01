//! Who may do what on the machines of a top fleet: its list of changes, each
//! signed by who made it, read from the start. The relay keeps the list but
//! has no say in it. A change its author wasn't allowed to make ends it.
//!
//! The same rules are in agent/windows/service/fleet.cpp and
//! dashboard/src/security/fleet.ts, and tests/fleet.json holds all three to
//! them: change them together. docs/roadmap/024-fleets-and-permissions.md
//! says why they are what they are.
//!
//! A change is a statement (statement.rs): `fleet`, `number`, `previous`,
//! `by`, `time` and `change`, and what that kind of change needs. Lists are
//! separated by commas.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;

use crate::crypto::{from_base64, is_public_key, sha256, to_base64};
use crate::statement::{self, Signed};

const CONTEXT: &str = "hawk-fleet-v1";
/// In every change.
const COMMON: usize = 6;
const MAX_STATEMENT: usize = 64 * 1024;
/// It can't be given: accounts of kinds to come are in it.
const OWNERS: &str = "*@*";
/// What makes somebody a second person. Giving it takes one, however few
/// machines it's for: otherwise a thief would make their own first.
const DECIDES: [&str; 4] = ["access.share", "access.people", "access.groups", "config.loosen"];
/// How long a proposal can be agreed to, in seconds.
pub const LASTS: i64 = 30 * 86_400;
const HOUR: i64 = 3600;

/// Why a change isn't taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Refused {
    #[error("malformed")]
    Malformed,
    #[error("signature")]
    Signature,
    /// It doesn't follow the newest: somebody else's came first.
    #[error("order")]
    Order,
    /// Made by a newer Hawk: what comes after can't be known either.
    #[error("unknown")]
    Unknown,
    /// It's about something that isn't there, or is already.
    #[error("unfit")]
    Unfit,
    #[error("not allowed")]
    NotAllowed,
    /// They may, but only propose it: somebody else has to agree.
    #[error("second person")]
    SecondPerson,
}

/// Somewhere permissions reach.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Place {
    /// With all that's in it.
    Fleet(String),
    Machine(String),
}

impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Fleet(id) => write!(f, "fleet:{id}"),
            Self::Machine(id) => write!(f, "machine:{id}"),
        }
    }
}

impl Place {
    pub fn parse(text: &str) -> Option<Self> {
        match text.split_once(':')? {
            ("fleet", id) if is_id(id) => Some(Self::Fleet(id.into())),
            ("machine", id) if is_id(id) => Some(Self::Machine(id.into())),
            _ => None,
        }
    }
}

/// What someone may do: `screen.watch`, or with the account of the computer
/// it's done as, `terminal.open@user`. That's `user` for whoever is signed in,
/// `account:NAME`, `password` for any whose password they know, `any`, or
/// `system`. `*` is every permission there is and will be, and `*@any` every
/// one that takes an account.
///
/// Ones this version doesn't know are kept: a newer Hawk may have given them.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Permissions(BTreeSet<String>);

impl Permissions {
    /// The owner's.
    pub fn everything() -> Self {
        Self(["*", OWNERS].map(str::to_owned).into())
    }

    pub fn parse(text: &str) -> Option<Self> {
        list(text, |permission| is_permission(permission).then(|| permission.to_owned())).map(Self)
    }

    /// Those someone has, as a machine or the relay says them: the owner's are
    /// among those, and not what [`Permissions::parse`] takes from a change.
    pub fn read(text: &str) -> Option<Self> {
        let known = |permission: &str| permission == OWNERS || is_permission(permission);
        list(text, |permission| known(permission).then(|| permission.to_owned())).map(Self)
    }

    pub fn has(&self, permission: &str) -> bool {
        let Some((name, account)) = permission.split_once('@') else {
            return self.0.contains(permission) || self.0.contains("*");
        };
        if self.0.contains(OWNERS) {
            return true;
        }
        let any = is_any(account);
        [name, "*"].iter().any(|name| {
            self.0.contains(&format!("{name}@{account}")) || any && self.0.contains(&format!("{name}@any"))
        })
    }

    pub fn includes(&self, other: &Self) -> bool {
        other.0.iter().all(|permission| self.has(permission))
    }

    pub fn iter(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(String::as_str)
    }

    /// What both have.
    #[must_use]
    pub fn and(&self, other: &Self) -> Self {
        // The owner's are all there are.
        if self.0.contains(OWNERS) {
            return other.clone();
        }
        if other.0.contains(OWNERS) {
            return self.clone();
        }
        let pairs = self.iter().flat_map(|one| other.iter().map(move |two| (one, two)));
        Self(pairs.filter_map(|(one, two)| in_both(one, two)).collect())
    }
}

/// The widest permission that's in both.
fn in_both(one: &str, two: &str) -> Option<String> {
    let parts = |permission| str::split_once(permission, '@').map_or((permission, None), |(name, account)| (name, Some(account)));
    let ((one, first), (two, second)) = (parts(one), parts(two));
    let name = match (one, two) {
        _ if one == two => one,
        ("*", name) | (name, "*") => name,
        _ => return None,
    };
    match (first, second) {
        (None, None) => Some(name.to_owned()),
        (Some(first), Some(second)) if first == second => Some(format!("{name}@{first}")),
        (Some("any"), Some(account)) | (Some(account), Some("any")) if is_any(account) => Some(format!("{name}@{account}")),
        _ => None,
    }
}

/// Whether `any` is this account too.
fn is_any(account: &str) -> bool {
    matches!(account, "user" | "password") || account.starts_with("account:")
}

/// As [`Permissions::read`] takes them.
impl fmt::Display for Permissions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, permission) in self.0.iter().enumerate() {
            write!(f, "{}{permission}", if index > 0 { "," } else { "" })?;
        }
        Ok(())
    }
}

/// What somebody is given, by these as they're written: "gets screen.watch".
pub fn given(permissions: &str) -> String {
    match Permissions::read(permissions) {
        Some(all) if all.0.contains(OWNERS) => "owns the fleet, and may do everything".to_owned(),
        _ => format!("gets {}", permissions.replace(',', ", ")),
    }
}

/// They add up.
impl<'a> FromIterator<&'a Permissions> for Permissions {
    fn from_iter<I: IntoIterator<Item = &'a Permissions>>(all: I) -> Self {
        Self(all.into_iter().flat_map(|permissions| permissions.0.iter().cloned()).collect())
    }
}

/// What a fleet says of its machines' settings, by name: `shell.enabled`. In a
/// change they're `shell.enabled=false`, with a `+` before those that let
/// people do more than the other values would.
///
/// Which those are depends on the setting, and new ones come: a list has to be
/// read alike by who doesn't know them. So whoever signs one says it, and a
/// machine that finds one unsaid takes the strictest value instead.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Settings(BTreeMap<String, Setting>);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Setting {
    pub value: String,
    /// It was said to let people do more.
    pub looser: bool,
}

impl Settings {
    pub fn parse(text: &str) -> Option<Self> {
        let mut all = BTreeMap::new();
        for item in text.split(',').filter(|_| !text.is_empty()) {
            let (looser, item) = item.strip_prefix('+').map_or((false, item), |item| (true, item));
            let (key, value) = item.split_once('=')?;
            let good = key.split_once('.').is_some_and(|(table, name)| is_name(table) && is_name(name))
                && (1..=40).contains(&value.len())
                && value.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
            // Twice would be two answers.
            if !good || all.insert(key.to_owned(), Setting { value: value.to_owned(), looser }).is_some() {
                return None;
            }
        }
        Some(Self(all))
    }

    pub fn get(&self, key: &str) -> Option<&Setting> {
        self.0.get(key)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &Setting)> {
        self.0.iter().map(|(key, setting)| (key.as_str(), setting))
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// With one changed, or without it.
    #[must_use]
    pub fn with(&self, key: &str, setting: Option<Setting>) -> Self {
        let mut all = self.0.clone();
        match setting {
            Some(setting) => drop(all.insert(key.to_owned(), setting)),
            None => drop(all.remove(key)),
        }
        Self(all)
    }

    /// Those said to let people do more, that `before` didn't say.
    #[must_use]
    pub fn looser_than(&self, before: &Self) -> Self {
        let new = self.iter().filter(|(key, setting)| setting.looser && before.get(key) != Some(setting));
        Self(new.map(|(key, setting)| (key.to_owned(), setting.clone())).collect())
    }

    /// Whether these may let people do more than `before` did: something says
    /// so, or something that didn't is gone, and may have held them back.
    fn loosens(&self, before: &Self) -> bool {
        !self.looser_than(before).is_empty()
            || before.iter().any(|(key, setting)| !setting.looser && self.get(key).is_none())
    }
}

/// As [`Settings::parse`] takes them.
impl fmt::Display for Settings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, (key, Setting { value, looser })) in self.iter().enumerate() {
            write!(f, "{}{}{key}={value}", if index > 0 { "," } else { "" }, if *looser { "+" } else { "" })?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inner {
    pub name: String,
    /// None for the top one.
    pub parent: Option<String>,
    /// For the machines in it, and in the fleets inside that don't say
    /// otherwise.
    pub settings: Settings,
    pub own: Own,
}

/// Whether somewhere has only permissions of its own: then groups that cover
/// what's above it reach no further, but for these, by id. None while they all
/// do. The owner always does.
pub type Own = Option<BTreeSet<String>>;

fn keeps_out(own: &Own, group: &str) -> bool {
    own.as_ref().is_some_and(|kept| !kept.contains(group))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Machine {
    /// Its public key (base64), which whoever added it vouches for.
    pub key: String,
    pub fleet: String,
    pub own: Own,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub address: String,
    /// Unix seconds; None for right away.
    pub from: Option<i64>,
    /// Unix seconds; None until they're taken out.
    pub until: Option<i64>,
}

impl Member {
    fn lasts_as_long_as(&self, other: &Self) -> bool {
        self.from.is_none_or(|from| other.from.is_some_and(|other| from <= other))
            && self.until.is_none_or(|until| other.until.is_some_and(|other| until >= other))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    Group { name: String },
    /// One person, for one machine.
    Share {
        /// It ends when they leave. The change that made it so: another gives
        /// them one more.
        once: Option<u64>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub kind: Kind,
    pub permissions: Permissions,
    pub covers: BTreeSet<Place>,
    /// By public key (base64).
    pub people: BTreeMap<String, Member>,
}

/// Which changes take a second person: those that turn on what lets people do
/// more, and those that give somebody access to this many machines or more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SecondPerson {
    pub machines: u64,
    /// After how many hours the owner may agree to their own.
    pub hours: i64,
}

/// A change that waits for a second person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposal {
    /// Whose it is: their public key (base64).
    pub by: String,
    pub time: i64,
    pub kind: String,
    /// What that kind of change needs.
    pub fields: BTreeMap<String, String>,
}

/// The whole fleet, held out to who may be its next owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    /// Their public key (base64).
    pub to: String,
    pub address: String,
    /// The group that's made for the owner then, with every permission. None if
    /// they keep nothing.
    pub stays: Option<String>,
    pub time: i64,
}

impl Offer {
    /// When it can't be taken any more.
    pub fn ends(&self) -> i64 {
        self.time + LASTS
    }
}

/// An enrolment key: whoever has its private half, in a setup file, adds
/// machines with it, and can do nothing else. Each machine signs for itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key {
    pub name: String,
    /// Its public half (base64).
    pub key: String,
    /// The fleet it adds them to: that one, and none inside.
    pub into: String,
    /// Who made it: their public key (base64). It works for as long as they may
    /// add machines there themselves.
    pub by: String,
    /// How many it's for, and how many it added.
    pub machines: u64,
    pub used: u64,
    /// Unix seconds.
    pub until: i64,
}

/// What people can do on a machine by one state of its fleet that they
/// couldn't by another.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Gains {
    /// By address.
    pub people: BTreeMap<String, Permissions>,
    /// Those said to let people do more.
    pub settings: Settings,
}

impl Gains {
    pub fn is_empty(&self) -> bool {
        self.people.is_empty() && self.settings.is_empty()
    }
}

/// A top fleet, as of its newest change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fleet {
    pub id: String,
    /// The owner's public key (base64).
    pub owner: String,
    pub owner_address: String,
    /// Of the newest change, with its hash and its time (unix seconds).
    pub number: u64,
    pub head: String,
    pub time: i64,
    /// The top one is in it too.
    pub fleets: BTreeMap<String, Inner>,
    pub machines: BTreeMap<String, Machine>,
    pub groups: BTreeMap<String, Group>,
    /// None while nothing takes a second person.
    pub second: Option<SecondPerson>,
    /// Those that wait for one, by the number of the change that proposed it.
    pub proposals: BTreeMap<u64, Proposal>,
    /// It has the same owner until somebody takes it.
    pub offer: Option<Offer>,
    /// By id.
    pub keys: BTreeMap<String, Key>,
}

impl Fleet {
    /// From its first change. That it's the right one is for the caller to know.
    pub fn start(first: &Signed) -> Result<Self, Refused> {
        let change = Change::read(first)?;
        if change.number != 1 || change.previous != "-" {
            return Err(Refused::Order);
        }
        if change.kind != "create" {
            return Err(Refused::Unfit);
        }
        change.has_only(&["name", "address"])?;
        let (name, address) = (change.text("name")?, change.text("address")?);
        Ok(Self {
            id: change.fleet.into(),
            owner: change.by.into(),
            owner_address: address,
            number: 1,
            head: change.hash(),
            time: change.time,
            fleets: [(change.fleet.to_owned(), Inner { name, parent: None, settings: Settings::default(), own: None })].into(),
            machines: BTreeMap::new(),
            groups: BTreeMap::new(),
            second: None,
            proposals: BTreeMap::new(),
            offer: None,
            keys: BTreeMap::new(),
        })
    }

    /// As far as the list holds up, and why it doesn't further.
    pub fn read(changes: &[Signed]) -> (Option<Self>, Option<Refused>) {
        let Some((first, rest)) = changes.split_first() else { return (None, None) };
        let mut fleet = match Self::start(first) {
            Ok(fleet) => fleet,
            Err(why) => return (None, Some(why)),
        };
        let refused = rest.iter().find_map(|change| fleet.add(change).err());
        (Some(fleet), refused)
    }

    /// Takes in the next change; nothing is different if it's refused.
    pub fn add(&mut self, signed: &Signed) -> Result<(), Refused> {
        let change = Change::read(signed)?;
        if change.fleet != self.id
            || change.number != self.number + 1
            || change.previous != self.head
            || change.time < self.time
        {
            return Err(Refused::Order);
        }
        match change.kind {
            "propose" => self.propose(&change)?,
            "agree" => self.agree(&change)?,
            "drop" => self.drop(&change)?,
            _ => self.apply(&change, false)?,
        }
        self.number = change.number;
        self.head = change.hash();
        self.time = change.time;
        Ok(())
    }

    /// What `person` (their key, base64) may do there at `time`.
    pub fn permissions(&self, person: &str, place: &Place, time: i64) -> Permissions {
        self.held(person, place, time, Some(time))
    }

    /// What gives `person` permissions there at `time`, for anyone but the
    /// owner, by id. `used` are the shares that ended when they left, each
    /// with its [`Kind::Share::once`]. Nothing in the list says those are used
    /// up, so whether a change is allowed can't depend on it, or not everyone
    /// would read the list alike.
    pub fn through<'a>(
        &'a self,
        person: &'a str,
        place: &'a Place,
        time: i64,
        used: &'a BTreeSet<(String, u64)>,
    ) -> impl Iterator<Item = (&'a str, &'a Group, &'a Member)> {
        self.holding(person, place, time, Some(time)).filter(|(id, group, _)| match group.kind {
            Kind::Share { once: Some(once) } => !used.contains(&((*id).to_owned(), once)),
            _ => true,
        })
    }

    /// The next change, to sign as `by`. `now` is in unix seconds.
    pub fn next(&self, by: &str, now: i64, kind: &str, fields: &[(&str, &str)]) -> String {
        write(&self.id, self.number + 1, &self.head, by, now.max(self.time), kind, fields)
    }

    /// Those they have at `time`, and keep until `until` at least.
    fn held(&self, person: &str, place: &Place, time: i64, until: Option<i64>) -> Permissions {
        if person == self.owner {
            return Permissions::everything();
        }
        self.holding(person, place, time, until).map(|(_, group, _)| &group.permissions).collect()
    }

    fn holding<'a>(
        &'a self,
        person: &'a str,
        place: &'a Place,
        time: i64,
        until: Option<i64>,
    ) -> impl Iterator<Item = (&'a str, &'a Group, &'a Member)> {
        self.groups.iter().filter_map(move |(id, group)| {
            let member = group.people.get(person)?;
            let lasts = member.until.is_none_or(|end| time < end && until.is_some_and(|until| until <= end));
            let holds = lasts && member.from.is_none_or(|from| from <= time) && self.reaches(id, &group.covers, place);
            holds.then_some((id.as_str(), group, member))
        })
    }

    /// Whether a group that covers this gets there.
    pub fn reaches(&self, group: &str, covers: &BTreeSet<Place>, place: &Place) -> bool {
        let mut fleet = match place {
            Place::Fleet(id) => Some(id),
            Place::Machine(id) => {
                let Some(machine) = self.machines.get(id) else { return false };
                if covers.contains(place) {
                    return true;
                }
                if keeps_out(&machine.own, group) {
                    return false;
                }
                Some(&machine.fleet)
            }
        };
        while let Some(id) = fleet {
            let Some(inner) = self.fleets.get(id) else { return false };
            if covers.contains(&Place::Fleet(id.clone())) {
                return true;
            }
            if keeps_out(&inner.own, group) {
                return false;
            }
            fleet = inner.parent.as_ref();
        }
        false
    }

    /// Everywhere, each with what it says of those from above.
    fn owns(&self) -> impl Iterator<Item = (Place, &Own)> {
        let fleets = self.fleets.iter().map(|(id, inner)| (Place::Fleet(id.clone()), &inner.own));
        fleets.chain(self.machines.iter().map(|(id, machine)| (Place::Machine(id.clone()), &machine.own)))
    }

    /// Where a group that covers this gives something that doesn't come from
    /// above: what it covers, and what lets it in though it has only
    /// permissions of its own. Whoever changes it needs a say in each: else
    /// those who are kept out would let themselves into it.
    fn felt(&self, group: &str, covers: &BTreeSet<Place>) -> BTreeSet<Place> {
        let lets_in = |own: &Own| own.as_ref().is_some_and(|kept| kept.contains(group));
        let inside = self.owns().filter(|(place, own)| lets_in(own) && self.reaches(group, covers, place));
        inside.map(|(place, _)| place).chain(covers.iter().cloned()).collect()
    }

    /// What a place says of those from above, and where that is; none for the
    /// top fleet, or if it isn't there.
    pub fn own(&self, place: &Place) -> Option<(&Own, &str)> {
        match place {
            Place::Fleet(id) => self.fleets.get(id).and_then(|inner| Some((&inner.own, inner.parent.as_deref()?))),
            Place::Machine(id) => self.machines.get(id).map(|machine| (&machine.own, machine.fleet.as_str())),
        }
    }

    /// `fleet` and those it's in, up to the top one, each with its id.
    pub fn upwards(&self, fleet: &str) -> impl Iterator<Item = (&str, &Inner)> {
        let find = |id: &str| self.fleets.get_key_value(id).map(|(id, inner)| (id.as_str(), inner));
        std::iter::successors(find(fleet), move |(_, inner)| find(inner.parent.as_deref()?))
    }

    /// What holds for machines in `fleet`: of each setting, what the nearest
    /// says that says something.
    pub fn settings(&self, fleet: &str) -> Settings {
        let mut all = Settings::default();
        for (key, setting) in self.upwards(fleet).flat_map(|(_, inner)| inner.settings.iter()) {
            all.0.entry(key.to_owned()).or_insert_with(|| setting.clone());
        }
        all
    }

    /// Only what matters to one machine: the fleets it's in, and the groups that
    /// reach it.
    #[must_use]
    pub fn about(&self, machine: &str) -> Self {
        let place = Place::Machine(machine.to_owned());
        let listed = self.machines.get_key_value(machine);
        let above = listed.into_iter().flat_map(|(_, machine)| self.upwards(&machine.fleet));
        let groups = self.groups.iter().filter(|(id, group)| self.reaches(id, &group.covers, &place));
        Self {
            id: self.id.clone(),
            owner: self.owner.clone(),
            owner_address: self.owner_address.clone(),
            number: self.number,
            head: self.head.clone(),
            time: self.time,
            fleets: above.map(|(id, inner)| (id.to_owned(), inner.clone())).collect(),
            machines: listed.map(|(id, machine)| (id.clone(), machine.clone())).into_iter().collect(),
            groups: groups.map(|(id, group)| (id.clone(), group.clone())).collect(),
            second: None,
            proposals: BTreeMap::new(),
            offer: None,
            keys: BTreeMap::new(),
        }
    }

    /// What this allows on a machine that `before` didn't, whenever it starts.
    /// Taking away, or allowing the same in another way, is nothing.
    pub fn gains(&self, before: &Self, machine: &str) -> Gains {
        let place = Place::Machine(machine.to_owned());
        let mut gains = Gains::default();
        // A new owner has everything at once, and the one before had it all.
        if self.owner != before.owner {
            let had = before.held(&self.owner, &place, self.time, None);
            let all = Permissions::everything();
            let new = Permissions(all.iter().filter(|new| !had.has(new)).map(str::to_owned).collect());
            gains.people.insert(self.owner_address.clone(), new);
        }
        let owners = [&self.owner, &before.owner];
        for (id, group) in self.groups.iter().filter(|(id, group)| self.reaches(id, &group.covers, &place)) {
            for (person, member) in group.people.iter().filter(|(person, _)| !owners.contains(person)) {
                let had: Permissions = before
                    .groups
                    .iter()
                    .filter(|(old_id, old)| match old.kind {
                        // Another visit is one more.
                        Kind::Share { once: Some(_) } => (*old_id, &old.kind) == (id, &group.kind),
                        _ => true,
                    })
                    .filter(|(_, old)| old.people.get(person).is_some_and(|had| had.lasts_as_long_as(member)))
                    .filter(|(old_id, old)| before.reaches(old_id, &old.covers, &place))
                    .map(|(_, old)| &old.permissions)
                    .collect();
                let new: BTreeSet<_> = group.permissions.iter().filter(|new| !had.has(new)).map(str::to_owned).collect();
                if !new.is_empty() {
                    gains.people.entry(member.address.clone()).or_default().0.extend(new);
                }
            }
        }
        let held = |fleet: &Self| fleet.machines.get(machine).map(|machine| fleet.settings(&machine.fleet)).unwrap_or_default();
        gains.settings = held(self).looser_than(&held(before));
        gains
    }

    /// The address of someone in it.
    pub fn address(&self, person: &str) -> Option<&str> {
        if person == self.owner {
            return Some(&self.owner_address);
        }
        self.groups.values().find_map(|group| group.people.get(person)).map(|member| member.address.as_str())
    }

    /// Whether it's there.
    pub fn has(&self, place: &Place) -> bool {
        match place {
            Place::Fleet(id) => self.fleets.contains_key(id),
            Place::Machine(id) => self.machines.contains_key(id),
        }
    }

    /// Whether a key still adds machines at `time`.
    pub fn works(&self, key: &Key, time: i64) -> bool {
        let into = Place::Fleet(key.into.clone());
        time < key.until && key.used < key.machines && self.permissions(&key.by, &into, time).has("machines.add")
    }

    /// The one with this public half (base64), if it still does, with its id.
    pub fn working_key(&self, public: &str, time: i64) -> Option<(&str, &Key)> {
        let (id, key) = self.keys.iter().find(|(_, key)| key.key == public)?;
        self.works(key, time).then_some((id.as_str(), key))
    }

    /// The groups that reach a place, by id. Shares aren't among them.
    pub fn reaching<'a>(&'a self, place: &'a Place) -> impl Iterator<Item = (&'a str, &'a Group)> {
        let named = self.groups.iter().filter(|(_, group)| matches!(group.kind, Kind::Group { .. }));
        named.filter(|(id, group)| self.reaches(id, &group.covers, place)).map(|(id, group)| (id.as_str(), group))
    }

    /// Whether `by` could only propose this at `time`.
    pub fn takes_another(&self, by: &str, time: i64, kind: &str, fields: &[(&str, &str)]) -> bool {
        self.allows(by, time, kind, fields) == Err(Refused::SecondPerson)
    }

    /// Whether `by` could do this alone at `time`, or why not.
    pub fn allows(&self, by: &str, time: i64, kind: &str, fields: &[(&str, &str)]) -> Result<(), Refused> {
        let fields = fields.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect();
        let proposal = Proposal { by: by.into(), time, kind: kind.into(), fields };
        self.clone().apply(&proposal.change(by, time, self.number + 1), false)
    }

    /// Whether `by` could agree to a proposal at `time`, or drop it.
    pub fn may_agree(&self, number: u64, by: &str, time: i64) -> bool {
        self.agreed(number, by, time, self.number + 1).is_ok()
    }

    pub fn may_drop(&self, number: u64, by: &str, time: i64) -> bool {
        self.proposals.get(&number).is_some_and(|proposal| {
            // Whoever could make it has a say in it.
            let could = || self.clone().apply(&proposal.change(by, time, self.number + 1), true).is_ok();
            proposal.by == by || self.owner == by || could()
        })
    }

    /// When whoever proposed it may agree to it by themselves. None for anyone
    /// but the owner.
    pub fn alone_from(&self, number: u64) -> Option<i64> {
        let proposal = self.proposals.get(&number).filter(|proposal| proposal.by == self.owner)?;
        Some(proposal.time + self.second?.hours * HOUR)
    }

    /// The machines that any of it reaches.
    fn count(&self, reached: impl Fn(&Place) -> bool) -> u64 {
        self.machines.keys().filter(|id| reached(&Place::Machine((*id).clone()))).count() as u64
    }

    /// Whether giving these permissions on so many machines takes a second
    /// person.
    fn is_large(&self, given: &Permissions, machines: impl FnOnce() -> u64) -> bool {
        self.second.is_some_and(|second| DECIDES.iter().any(|one| given.has(one)) || machines() >= second.machines)
    }

    /// The same for a group that was `before`, for those in it.
    fn grows(&self, id: &str, before: Option<&Group>, permissions: &Permissions, covers: &BTreeSet<Place>) -> bool {
        let Some(before) = before.filter(|group| !group.people.is_empty()) else { return false };
        let new = Permissions(permissions.iter().filter(|new| !before.permissions.has(new)).map(str::to_owned).collect());
        let is_new = |place: &Place| !self.reaches(id, &before.covers, place);
        let farther = covers.iter().any(is_new);
        if new.0.is_empty() && !farther {
            return false;
        }
        let given = if farther { permissions } else { &new };
        let all = !new.0.is_empty();
        self.is_large(given, || self.count(|machine| self.reaches(id, covers, machine) && (all || is_new(machine))))
    }

    /// Keeps a change that somebody else has to agree to. It's one that its
    /// author could make if it didn't take that.
    fn propose(&mut self, change: &Change) -> Result<(), Refused> {
        let kind = change.get("what");
        let common = ["fleet", "number", "previous", "by", "time", "change", "what"];
        let own = change.fields.iter().filter(|(name, _)| !common.contains(name));
        let fields = own.map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect();
        let proposal = Proposal { by: change.by.into(), time: change.time, kind: kind.into(), fields };
        match self.clone().apply(&proposal.change(change.by, change.time, change.number), false) {
            Err(Refused::SecondPerson) => {}
            Ok(()) => return Err(Refused::Unfit),
            Err(why) => return Err(why),
        }
        self.proposals.insert(change.number, proposal);
        Ok(())
    }

    /// Makes a proposed change, which both could have made by themselves.
    fn agree(&mut self, change: &Change) -> Result<(), Refused> {
        let number = change.proposal()?;
        *self = self.agreed(number, change.by, change.time, change.number)?;
        Ok(())
    }

    /// What it is once `by` agreed to it, in the change `number`.
    fn agreed(&self, proposal: u64, by: &str, time: i64, number: u64) -> Result<Self, Refused> {
        let proposed = self.proposals.get(&proposal).ok_or(Refused::Unfit)?;
        if time >= proposed.ends() {
            return Err(Refused::Unfit);
        }
        if by == proposed.by && self.alone_from(proposal).is_none_or(|from| time < from) {
            return Err(Refused::NotAllowed);
        }
        self.clone().apply(&proposed.change(by, time, number), true)?;
        let mut after = self.clone();
        after.proposals.remove(&proposal);
        after.apply(&proposed.change(&proposed.by, time, number), true)?;
        Ok(after)
    }

    fn drop(&mut self, change: &Change) -> Result<(), Refused> {
        let number = change.proposal()?;
        if !self.proposals.contains_key(&number) {
            return Err(Refused::Unfit);
        }
        if !self.may_drop(number, change.by, change.time) {
            return Err(Refused::NotAllowed);
        }
        self.proposals.remove(&number);
        Ok(())
    }

    fn needs(&self, change: &Change, permission: &str, place: &Place) -> Result<(), Refused> {
        let may = self.permissions(change.by, place, change.time).has(permission);
        if may { Ok(()) } else { Err(Refused::NotAllowed) }
    }

    /// Whoever gives access, or takes it, has all that it is, everywhere it
    /// reaches. Given, it doesn't outlast theirs.
    fn may_give<'a>(
        &self,
        change: &Change,
        permission: &str,
        id: &str,
        groups: impl IntoIterator<Item = (&'a Permissions, &'a BTreeSet<Place>)>,
        until: Option<i64>,
    ) -> Result<(), Refused> {
        let groups: Vec<_> = groups.into_iter().collect();
        for place in groups.iter().flat_map(|(_, covers)| self.felt(id, covers)) {
            let held = self.held(change.by, &place, change.time, until);
            if !held.has(permission) || !groups.iter().all(|(given, _)| held.includes(given)) {
                return Err(Refused::NotAllowed);
            }
        }
        Ok(())
    }

    /// Before it's gone: groups let go of it, and end if that was all they had.
    fn forget(&mut self, place: &Place) {
        let let_go = |(id, group): (&String, &mut Group)| {
            (group.covers.remove(place) && group.covers.is_empty()).then(|| id.clone())
        };
        let ended: Vec<_> = self.groups.iter_mut().filter_map(let_go).collect();
        for id in ended {
            self.end(&id);
        }
    }

    /// Nowhere lets it in any more either: another by that id isn't it.
    fn end(&mut self, group: &str) {
        self.groups.remove(group);
        let owns = self.fleets.values_mut().map(|inner| &mut inner.own);
        for kept in owns.chain(self.machines.values_mut().map(|machine| &mut machine.own)).flatten() {
            kept.remove(group);
        }
    }

    /// They're in no group any more, and what was shared with them is over.
    fn leave(&mut self, person: &str) {
        let with_them = |group: &Group| matches!(group.kind, Kind::Share { .. }) && group.people.contains_key(person);
        let shares: Vec<_> = self.groups.iter().filter(|(_, group)| with_them(group)).map(|(id, _)| id.clone()).collect();
        for id in shares {
            self.end(&id);
        }
        for group in self.groups.values_mut() {
            group.people.remove(person);
        }
    }

    /// With this said there of those from above.
    pub fn with_own(&self, place: &Place, own: Own) -> Self {
        let mut after = self.clone();
        match place {
            Place::Fleet(id) => _ = after.fleets.entry(id.clone()).and_modify(|inner| inner.own = own),
            Place::Machine(id) => _ = after.machines.entry(id.clone()).and_modify(|machine| machine.own = own),
        }
        after
    }

    /// `agreed` when a second person did; otherwise a change that takes one is
    /// refused, if nothing else is wrong with it.
    fn apply(&mut self, change: &Change, agreed: bool) -> Result<(), Refused> {
        let alone = |large: bool| if large && !agreed { Err(Refused::SecondPerson) } else { Ok(()) };
        let asks = self.second.is_some();
        match change.kind {
            "add-fleet" => {
                change.has_only(&["id", "name", "parent"])?;
                let (id, name, parent) = (change.id("id")?, change.text("name")?, change.id("parent")?);
                if self.fleets.contains_key(&id) || !self.fleets.contains_key(&parent) {
                    return Err(Refused::Unfit);
                }
                self.needs(change, "fleets.create", &Place::Fleet(parent.clone()))?;
                self.fleets.insert(id, Inner { name, parent: Some(parent), settings: Settings::default(), own: None });
            }
            "rename-fleet" => {
                change.has_only(&["id", "name"])?;
                let (id, name) = (change.id("id")?, change.text("name")?);
                let above = self.fleets.get(&id).ok_or(Refused::Unfit)?.parent.clone();
                self.needs(change, "fleets.create", &Place::Fleet(above.unwrap_or_else(|| id.clone())))?;
                self.fleets.entry(id).and_modify(|fleet| fleet.name = name);
            }
            "remove-fleet" => {
                change.has_only(&["id"])?;
                let id = change.id("id")?;
                let used = self.fleets.values().any(|fleet| fleet.parent.as_ref() == Some(&id))
                    || self.machines.values().any(|machine| machine.fleet == id);
                if id == self.id || used || !self.fleets.contains_key(&id) {
                    return Err(Refused::Unfit);
                }
                let place = Place::Fleet(id.clone());
                self.needs(change, "fleets.remove", &place)?;
                self.forget(&place);
                self.keys.retain(|_, key| key.into != id);
                self.fleets.remove(&id);
            }
            "settings" => {
                change.has_only(&["id", "settings"])?;
                let id = change.id("id")?;
                let settings = Settings::parse(change.get("settings")).ok_or(Refused::Malformed)?;
                let before = &self.fleets.get(&id).ok_or(Refused::Unfit)?.settings;
                let place = Place::Fleet(id.clone());
                self.needs(change, "config.change", &place)?;
                if settings.loosens(before) {
                    self.needs(change, "config.loosen", &place)?;
                    alone(asks)?;
                }
                self.fleets.entry(id).and_modify(|fleet| fleet.settings = settings);
            }
            "own" => {
                change.has_only(&["place", "on", "kept"])?;
                let place = Place::parse(change.get("place")).ok_or(Refused::Malformed)?;
                let kept = list(change.get("kept"), |id| is_id(id).then(|| id.to_owned())).ok_or(Refused::Malformed)?;
                let own = match change.get("on") {
                    "0" if kept.is_empty() => None,
                    "1" => Some(kept),
                    _ => return Err(Refused::Malformed),
                };
                let (before, above) = self.own(&place).ok_or(Refused::Unfit)?;
                if *before == own || !own.iter().flatten().all(|id| self.group(id).is_ok()) {
                    return Err(Refused::Unfit);
                }
                self.needs(change, "access.own", &Place::Fleet(above.to_owned()))?;
                // Whoever keeps a group out, or lets it in, could do so where
                // it comes from: a site can't keep out those over it.
                let after = self.with_own(&place, own);
                let mut large = false;
                for (id, group) in &self.groups {
                    let (then, now) = (self.reaches(id, &group.covers, &place), after.reaches(id, &group.covers, &place));
                    if then == now {
                        continue;
                    }
                    let until = if now { None } else { Some(change.time) };
                    let from = self.upwards(above).map(|(id, _)| Place::Fleet(id.to_owned()));
                    for from in from.filter(|from| group.covers.contains(from)) {
                        let held = self.held(change.by, &from, change.time, until);
                        if !held.has("access.own") || !held.includes(&group.permissions) {
                            return Err(Refused::NotAllowed);
                        }
                    }
                    let is_new = |machine: &Place| {
                        after.reaches(id, &group.covers, machine) && !self.reaches(id, &group.covers, machine)
                    };
                    large |= now && !group.people.is_empty() && self.is_large(&group.permissions, || self.count(is_new));
                }
                alone(large)?;
                *self = after;
            }
            "add-machine" => {
                change.has_only(&["id", "key", "into"])?;
                let (id, key, fleet) = (change.id("id")?, change.key("key")?, change.id("into")?);
                if self.machines.contains_key(&id) || !self.fleets.contains_key(&fleet) {
                    return Err(Refused::Unfit);
                }
                if self.needs(change, "machines.add", &Place::Fleet(fleet.clone())).is_err() {
                    let with = self.working_key(change.by, change.time).filter(|(_, key)| key.into == fleet);
                    let with = with.ok_or(Refused::NotAllowed)?.0.to_owned();
                    self.keys.entry(with).and_modify(|key| key.used += 1);
                }
                self.machines.insert(id, Machine { key, fleet, own: None });
            }
            "add-key" => {
                change.has_only(&["id", "name", "key", "into", "machines", "until"])?;
                let (id, name) = (change.id("id")?, change.text("name")?);
                let (key, into) = (change.key("key")?, change.id("into")?);
                let machines = whole(change.get("machines")).and_then(|machines| u64::try_from(machines).ok());
                let machines = machines.filter(|machines| *machines > 0).ok_or(Refused::Malformed)?;
                let until = whole(change.get("until")).ok_or(Refused::Malformed)?;
                if until <= change.time
                    || !self.fleets.contains_key(&into)
                    || self.keys.iter().any(|(other, had)| *other == id || had.key == key)
                {
                    return Err(Refused::Unfit);
                }
                self.needs(change, "machines.add", &Place::Fleet(into.clone()))?;
                self.keys.insert(id, Key { name, key, into, by: change.by.into(), machines, used: 0, until });
            }
            "remove-key" => {
                change.has_only(&["id"])?;
                let id = change.id("id")?;
                let into = self.keys.get(&id).ok_or(Refused::Unfit)?.into.clone();
                self.needs(change, "machines.add", &Place::Fleet(into))?;
                self.keys.remove(&id);
            }
            "move-machine" => {
                change.has_only(&["id", "into"])?;
                let (id, fleet) = (change.id("id")?, change.id("into")?);
                let Machine { fleet: from, own, .. } = self.machines.get(&id).ok_or(Refused::Unfit)?;
                if *from == fleet || !self.fleets.contains_key(&fleet) {
                    return Err(Refused::Unfit);
                }
                let (here, there) = (Place::Machine(id.clone()), Place::Fleet(fleet.clone()));
                self.needs(change, "machines.move", &here)?;
                self.needs(change, "machines.move", &there)?;
                // Those it's new to get no more from this than whoever moves
                // it has there.
                let held = self.permissions(change.by, &there, change.time);
                let new = |(id, group): &(&String, &Group)| {
                    !keeps_out(own, id)
                        && self.reaches(id, &group.covers, &there)
                        && !self.reaches(id, &group.covers, &here)
                };
                if !self.groups.iter().filter(new).all(|(_, group)| held.includes(&group.permissions)) {
                    return Err(Refused::NotAllowed);
                }
                if self.settings(&fleet).loosens(&self.settings(from)) {
                    self.needs(change, "config.loosen", &here)?;
                    alone(asks)?;
                }
                self.machines.entry(id).and_modify(|machine| machine.fleet = fleet);
            }
            "remove-machine" => {
                change.has_only(&["id"])?;
                let id = change.id("id")?;
                let place = Place::Machine(id.clone());
                if !self.has(&place) {
                    return Err(Refused::Unfit);
                }
                self.needs(change, "machines.remove", &place)?;
                self.forget(&place);
                self.machines.remove(&id);
            }
            "group" => {
                change.has_only(&["id", "name", "permissions", "covers"])?;
                let (id, name) = (change.id("id")?, change.text("name")?);
                let permissions = change.permissions()?;
                let covers = list(change.get("covers"), Place::parse).ok_or(Refused::Malformed)?;
                let before = self.groups.get(&id);
                if covers.is_empty()
                    || !covers.iter().all(|place| self.has(place))
                    || before.is_some_and(|group| !matches!(group.kind, Kind::Group { .. }))
                {
                    return Err(Refused::Unfit);
                }
                let both = before.map(|group| (&group.permissions, &group.covers));
                self.may_give(change, "access.groups", &id, both.into_iter().chain([(&permissions, &covers)]), None)?;
                alone(self.grows(&id, before, &permissions, &covers))?;
                let people = before.map(|group| group.people.clone()).unwrap_or_default();
                self.groups.insert(id, Group { kind: Kind::Group { name }, permissions, covers, people });
            }
            "remove-group" => {
                change.has_only(&["id"])?;
                let id = change.id("id")?;
                let group = self.groups.get(&id).ok_or(Refused::Unfit)?;
                let needed = match group.kind {
                    Kind::Group { .. } => "access.groups",
                    Kind::Share { .. } => "access.share",
                };
                self.may_give(change, needed, &id, [(&group.permissions, &group.covers)], Some(change.time))?;
                self.end(&id);
            }
            "put" => {
                change.has_only(&["group", "person", "address", "from", "until"])?;
                let (id, person, member) = (change.id("group")?, change.key("person")?, change.member()?);
                let group = self.group(&id)?;
                self.may_give(change, "access.people", &id, [(&group.permissions, &group.covers)], member.until)?;
                if !group.people.get(&person).is_some_and(|had| had.lasts_as_long_as(&member)) {
                    let machines = || self.count(|machine| self.reaches(&id, &group.covers, machine));
                    alone(self.is_large(&group.permissions, machines))?;
                }
                self.groups.entry(id).and_modify(|group| _ = group.people.insert(person, member));
            }
            "take" => {
                change.has_only(&["group", "person"])?;
                let (id, person) = (change.id("group")?, change.key("person")?);
                let group = self.group(&id)?;
                if !group.people.contains_key(&person) {
                    return Err(Refused::Unfit);
                }
                self.may_give(change, "access.people", &id, [(&group.permissions, &group.covers)], Some(change.time))?;
                self.groups.entry(id).and_modify(|group| _ = group.people.remove(&person));
            }
            "share" => {
                let fields = ["id", "machine", "key", "person", "address", "permissions", "from", "until", "once"];
                change.has_only(&fields)?;
                let (id, machine, person) = (change.id("id")?, change.id("machine")?, change.key("person")?);
                let (key, member, permissions) = (change.key("key")?, change.member()?, change.permissions()?);
                let once = match change.get("once") {
                    "0" => None,
                    "1" => Some(change.number),
                    _ => return Err(Refused::Malformed),
                };
                let before = self.groups.get(&id);
                if self.machines.get(&machine).is_none_or(|machine| machine.key != key)
                    || before.is_some_and(|group| !matches!(group.kind, Kind::Share { .. }))
                {
                    return Err(Refused::Unfit);
                }
                let covers = [Place::Machine(machine)].into();
                let both = before.map(|group| (&group.permissions, &group.covers));
                let both = both.into_iter().chain([(&permissions, &covers)]);
                self.may_give(change, "access.share", &id, both, member.until)?;
                let had = before.is_some_and(|share| {
                    let as_long = share.people.get(&person).is_some_and(|had| had.lasts_as_long_as(&member));
                    let lasts = matches!(share.kind, Kind::Share { once: None });
                    as_long && lasts && share.covers == covers && share.permissions.includes(&permissions)
                });
                if !had {
                    alone(self.is_large(&permissions, || 1))?;
                }
                let people = [(person, member)].into();
                self.groups.insert(id, Group { kind: Kind::Share { once }, permissions, covers, people });
            }
            "second-person" => {
                change.has_only(&["machines", "hours"])?;
                let second = change.second_person()?;
                // For whoever may do everything there is, everywhere.
                self.needs(change, "*", &Place::Fleet(self.id.clone()))?;
                let less = |before: SecondPerson| {
                    second.is_none_or(|second| second.machines > before.machines || second.hours < before.hours)
                };
                alone(self.second.is_some_and(less))?;
                self.second = second;
                if second.is_none() {
                    self.proposals.clear();
                }
            }
            "offer" => {
                change.has_only(&["person", "address", "stays"])?;
                let (to, address) = (change.key("person")?, change.text("address")?);
                let stays = if change.get("stays").is_empty() { None } else { Some(change.id("stays")?) };
                if to == self.owner || stays.as_ref().is_some_and(|id| self.groups.contains_key(id)) {
                    return Err(Refused::Unfit);
                }
                // Nobody else holds it out, but whoever may do everything can
                // be the second person, or stop it.
                if change.by != self.owner {
                    if !agreed {
                        return Err(Refused::NotAllowed);
                    }
                    self.needs(change, "*", &Place::Fleet(self.id.clone()))?;
                }
                alone(asks)?;
                self.offer = Some(Offer { to, address, stays, time: change.time });
            }
            "end-offer" => {
                change.has_only(&[])?;
                if self.offer.as_ref().ok_or(Refused::Unfit)?.to != change.by {
                    self.needs(change, "*", &Place::Fleet(self.id.clone()))?;
                }
                self.offer = None;
            }
            "take-over" => {
                change.has_only(&[])?;
                let Offer { to, address, stays, .. } =
                    self.offer.clone().filter(|offer| change.time < offer.ends()).ok_or(Refused::Unfit)?;
                if to != change.by {
                    return Err(Refused::NotAllowed);
                }
                if stays.as_ref().is_some_and(|id| self.groups.contains_key(id)) {
                    return Err(Refused::Unfit);
                }
                self.offer = None;
                self.leave(&to);
                self.leave(&self.owner.clone());
                let before = std::mem::replace(&mut self.owner, to);
                let was = Member { address: std::mem::replace(&mut self.owner_address, address), from: None, until: None };
                self.proposals.retain(|_, proposal| proposal.by != before);
                if let Some(id) = stays {
                    let group = Group {
                        kind: Kind::Group { name: "Administrators".into() },
                        permissions: Permissions(["*", "*@any", "*@system"].map(str::to_owned).into()),
                        covers: [Place::Fleet(self.id.clone())].into(),
                        people: [(before, was)].into(),
                    };
                    self.groups.insert(id, group);
                }
            }
            "create" | "propose" | "agree" | "drop" => return Err(Refused::Unfit),
            _ => return Err(Refused::Unknown),
        }
        // A proposal about what is different now isn't what its author meant.
        let changed = Subject::of(change.kind, |name| change.get(name));
        self.proposals.retain(|_, proposal| !proposal.is_about(&changed));
        Ok(())
    }

    /// One that people are put in, and not a share.
    fn group(&self, id: &str) -> Result<&Group, Refused> {
        self.groups.get(id).filter(|group| matches!(group.kind, Kind::Group { .. })).ok_or(Refused::Unfit)
    }
}

/// What a change makes different.
#[derive(Debug, PartialEq, Eq)]
enum Subject<'a> {
    Settings(&'a str),
    Own(&'a str),
    Machine(&'a str),
    Group(&'a str),
    /// Someone in a group.
    Member(&'a str, &'a str),
    SecondPerson,
    Owner,
    Else,
}

impl<'a> Subject<'a> {
    fn of(kind: &str, get: impl Fn(&str) -> &'a str) -> Self {
        match kind {
            "settings" => Self::Settings(get("id")),
            "own" => Self::Own(get("place")),
            "move-machine" | "remove-machine" => Self::Machine(get("id")),
            "group" | "remove-group" | "share" => Self::Group(get("id")),
            "put" | "take" => Self::Member(get("group"), get("person")),
            "second-person" => Self::SecondPerson,
            "offer" | "end-offer" | "take-over" => Self::Owner,
            _ => Self::Else,
        }
    }
}

impl Proposal {
    fn get(&self, name: &str) -> &str {
        self.fields.get(name).map_or("", String::as_str)
    }

    /// Whether it was made for how that was before.
    fn is_about(&self, changed: &Subject) -> bool {
        let own = Subject::of(&self.kind, |name| self.get(name));
        // Being put in a group is about what the group is, too.
        own == *changed || matches!((own, changed), (Subject::Member(group, _), Subject::Group(id)) if group == *id)
    }

    /// When it can't be agreed to any more.
    pub fn ends(&self) -> i64 {
        self.time + LASTS
    }

    /// As if `by` made it.
    fn change<'a>(&'a self, by: &'a str, time: i64, number: u64) -> Change<'a> {
        let fields = self.fields.iter().map(|(name, value)| (name.as_str(), value.as_str())).collect();
        Change { text: "", fleet: "", number, previous: "", by, time, kind: &self.kind, fields, common: 0 }
    }
}

/// The first change of a new top fleet, to sign as `owner`. `id` is made up.
pub fn create(id: &str, owner: &str, address: &str, name: &str, now: i64) -> String {
    write(id, 1, "-", owner, now, "create", &[("name", name), ("address", address)])
}

fn write(
    fleet: &str,
    number: u64,
    previous: &str,
    by: &str,
    time: i64,
    kind: &str,
    fields: &[(&str, &str)],
) -> String {
    let (number, time) = (number.to_string(), time.to_string());
    let common = [("fleet", fleet), ("number", &number), ("previous", previous), ("by", by), ("time", &time)];
    statement::build(CONTEXT, &[&common, &[("change", kind)][..], fields].concat())
}

/// One whose author did sign it. Whether they may is another matter.
struct Change<'a> {
    text: &'a str,
    fields: HashMap<&'a str, &'a str>,
    fleet: &'a str,
    number: u64,
    previous: &'a str,
    by: &'a str,
    time: i64,
    kind: &'a str,
    /// How many of the fields are in every change.
    common: usize,
}

impl<'a> Change<'a> {
    fn read(signed: &'a Signed) -> Result<Self, Refused> {
        let text = signed.statement.as_str();
        if text.len() > MAX_STATEMENT {
            return Err(Refused::Malformed);
        }
        let fields = statement::parse(text, CONTEXT).ok_or(Refused::Malformed)?;
        let get = |name| fields.get(name).copied().ok_or(Refused::Malformed);
        let (fleet, by) = (get("fleet")?, get("by")?);
        let number = whole(get("number")?).and_then(|number| u64::try_from(number).ok()).ok_or(Refused::Malformed)?;
        let time = whole(get("time")?).ok_or(Refused::Malformed)?;
        let (previous, kind) = (get("previous")?, get("change")?);
        if !is_id(fleet) {
            return Err(Refused::Malformed);
        }
        let key = public_key(by).ok_or(Refused::Malformed)?;
        if !statement::verify(&key, text, &signed.signature) {
            return Err(Refused::Signature);
        }
        Ok(Self { text, fleet, number, previous, by, time, kind, fields, common: COMMON })
    }

    fn hash(&self) -> String {
        to_base64(&sha256(self.text.as_bytes()))
    }

    /// Something more may matter, to a newer Hawk.
    fn has_only(&self, names: &[&str]) -> Result<(), Refused> {
        let all = names.iter().all(|name| self.fields.contains_key(name));
        if all && self.fields.len() == self.common + names.len() { Ok(()) } else { Err(Refused::Malformed) }
    }

    fn get(&self, name: &str) -> &'a str {
        self.fields.get(name).copied().unwrap_or("")
    }

    fn id(&self, name: &str) -> Result<String, Refused> {
        Some(self.get(name)).filter(|id| is_id(id)).map(str::to_owned).ok_or(Refused::Malformed)
    }

    fn text(&self, name: &str) -> Result<String, Refused> {
        Some(self.get(name)).filter(|text| is_text(text)).map(str::to_owned).ok_or(Refused::Malformed)
    }

    fn key(&self, name: &str) -> Result<String, Refused> {
        let key = self.get(name);
        public_key(key).map(|_| key.to_owned()).ok_or(Refused::Malformed)
    }

    /// The number of the one it's about.
    fn proposal(&self) -> Result<u64, Refused> {
        self.has_only(&["proposal"])?;
        whole(self.get("proposal")).and_then(|number| u64::try_from(number).ok()).ok_or(Refused::Malformed)
    }

    fn second_person(&self) -> Result<Option<SecondPerson>, Refused> {
        let (machines, hours) = (self.get("machines"), self.get("hours"));
        if (machines, hours) == ("-", "-") {
            return Ok(None);
        }
        let machines = whole(machines).and_then(|machines| u64::try_from(machines).ok()).filter(|machines| *machines > 0);
        let hours = whole(hours).filter(|hours| (1..=168).contains(hours));
        machines.zip(hours).map(|(machines, hours)| Some(SecondPerson { machines, hours })).ok_or(Refused::Malformed)
    }

    fn permissions(&self) -> Result<Permissions, Refused> {
        Permissions::parse(self.get("permissions")).ok_or(Refused::Malformed)
    }

    fn member(&self) -> Result<Member, Refused> {
        let time = |name| match self.get(name) {
            "-" => Ok(None),
            time => whole(time).map(Some).ok_or(Refused::Malformed),
        };
        Ok(Member { address: self.text("address")?, from: time("from")?, until: time("until")? })
    }
}

fn list<T: Ord>(text: &str, read: impl Fn(&str) -> Option<T>) -> Option<BTreeSet<T>> {
    if text.is_empty() { Some(BTreeSet::new()) } else { text.split(',').map(read).collect() }
}

/// Written the one way there is, and exact in a browser too.
fn whole(text: &str) -> Option<i64> {
    let plain = (1..=15).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit());
    if plain && (text == "0" || !text.starts_with('0')) { text.parse().ok() } else { None }
}

fn is_id(text: &str) -> bool {
    (1..=64).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
}

/// For people to read: a name or an address.
fn is_text(text: &str) -> bool {
    (1..=200).contains(&text.len()) && !text.bytes().any(|byte| byte < 0x20 || byte == 0x7f)
}

fn is_word(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_lowercase() || byte == b'-')
}

/// Of a table in a machine's config, or a setting in it.
fn is_name(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_lowercase() || byte == b'_')
}

fn is_permission(text: &str) -> bool {
    let (name, account) = text.split_once('@').map_or((text, None), |(name, account)| (name, Some(account)));
    let known = account.is_none_or(|account| match account.split_once(':') {
        Some((kind, name)) => is_word(kind) && is_text(name),
        None => is_word(account),
    });
    known && text.len() <= 300 && (name == "*" || name.split('.').all(is_word))
}

/// Only as it would be written here: two ways to write a key would be two people.
fn public_key(text: &str) -> Option<Vec<u8>> {
    from_base64(text).ok().filter(|key| is_public_key(key) && to_base64(key) == text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::account::Identity;
    use serde::Deserialize;

    #[derive(Deserialize)]
    struct Examples {
        base: Vec<Signed>,
        cases: Vec<Case>,
    }

    #[derive(Deserialize)]
    struct Case {
        name: String,
        /// From the start, rather than after `base`.
        new: bool,
        changes: Vec<Signed>,
        /// Why the last one is.
        refused: Option<String>,
        may: Vec<May>,
        settings: Vec<Holds>,
        gains: Vec<New>,
        both: Vec<Both>,
        /// Those that wait, by number.
        proposals: Option<Vec<u64>>,
        /// Whose it is, and to whom it's held out.
        owner: Option<String>,
        offered: Option<String>,
        /// How many machines each key added.
        keys: Option<BTreeMap<String, u64>>,
        says: Vec<Says>,
    }

    /// Who has a say in a proposal.
    #[derive(Deserialize)]
    struct Says {
        proposal: u64,
        time: i64,
        agree: Vec<String>,
        drop: Vec<String>,
        neither: Vec<String>,
        alone: Option<i64>,
    }

    /// What's new on a machine since `after`.
    #[derive(Deserialize)]
    struct New {
        machine: String,
        after: usize,
        people: BTreeMap<String, String>,
        settings: String,
    }

    #[derive(Deserialize)]
    struct Both {
        one: String,
        two: String,
        are: String,
    }

    /// What a fleet's machines go by.
    #[derive(Deserialize)]
    struct Holds {
        fleet: String,
        are: String,
    }

    #[derive(Deserialize)]
    struct May {
        who: String,
        place: String,
        time: i64,
        has: Vec<String>,
        lacks: Vec<String>,
    }

    #[test]
    fn everyone_reads_a_list_the_same_way() {
        let Examples { base, cases } = serde_json::from_str(include_str!("../tests/fleet.json")).unwrap();
        for Case { name, new, changes, refused, may, settings, gains, both, proposals, owner, offered, keys, says } in cases {
            let list = if new { changes } else { [base.clone(), changes].concat() };
            let (fleet, why) = Fleet::read(&list);
            assert_eq!(why.map(|why| why.to_string()), refused, "{name}");
            let taken = fleet.as_ref().map_or(0, |fleet| fleet.number);
            assert_eq!(taken, (list.len() - usize::from(refused.is_some())) as u64, "{name}");
            for May { who, place, time, has, lacks } in may {
                let place = Place::parse(&place).unwrap();
                let held = fleet.as_ref().unwrap().permissions(&who, &place, time);
                assert_eq!(has.iter().find(|permission| !held.has(permission)), None, "{name}: missing");
                assert_eq!(lacks.iter().find(|permission| held.has(permission)), None, "{name}: too many");
            }
            for Holds { fleet: id, are } in settings {
                assert_eq!(fleet.as_ref().unwrap().settings(&id).to_string(), are, "{name}: {id}");
            }
            for New { machine, after, people, settings } in gains {
                let before = Fleet::read(&list[..after]).0.unwrap().about(&machine);
                let new = fleet.as_ref().unwrap().gains(&before, &machine);
                let said: BTreeMap<_, _> = new.people.iter().map(|(who, new)| (who.clone(), new.to_string())).collect();
                assert_eq!((said, new.settings.to_string()), (people, settings), "{name}: {machine}");
                assert_eq!(fleet.as_ref().unwrap().about(&machine).gains(&before, &machine), new, "{name}: {machine}");
            }
            if let Some(proposals) = proposals {
                assert_eq!(fleet.as_ref().unwrap().proposals.keys().copied().collect::<Vec<_>>(), proposals, "{name}");
            }
            if let Some(owner) = owner {
                let fleet = fleet.as_ref().unwrap();
                assert_eq!((&fleet.owner, fleet.offer.as_ref().map(|offer| offer.to.clone())), (&owner, offered), "{name}");
            }
            if let Some(keys) = keys {
                let used: BTreeMap<_, _> = fleet.as_ref().unwrap().keys.iter().map(|(id, key)| (id.clone(), key.used)).collect();
                assert_eq!(used, keys, "{name}");
            }
            for Says { proposal, time, agree, drop, neither, alone } in says {
                let fleet = fleet.as_ref().unwrap();
                assert!(agree.iter().all(|who| fleet.may_agree(proposal, who, time)), "{name}: {proposal}");
                assert!(drop.iter().all(|who| fleet.may_drop(proposal, who, time)), "{name}: {proposal}");
                let has_say = |who: &String| fleet.may_agree(proposal, who, time) || fleet.may_drop(proposal, who, time);
                assert!(!neither.iter().any(has_say), "{name}: {proposal}");
                assert!(alone.is_none_or(|alone| fleet.alone_from(proposal) == Some(alone)), "{name}: {proposal}");
            }
            for Both { one, two, are } in both {
                let [one, two] = [one, two].map(|text| Permissions::parse(&text).unwrap());
                assert_eq!((one.and(&two).to_string(), two.and(&one).to_string()), (are.clone(), are), "{name}: {one} and {two}");
            }
        }
    }

    #[test]
    fn what_it_writes_it_reads() {
        let (kim, sam) = (Identity::generate(), Identity::generate());
        let (owner, guest) = (to_base64(kim.public_key()), to_base64(sam.public_key()));
        let mut fleet = Fleet::start(&kim.sign(create("f1", &owner, "kim@example.com", "Home", 2000))).unwrap();
        // The owner's other device is behind.
        let machine = fleet.next(&owner, 1000, "add-machine", &[("id", "m1"), ("key", &guest), ("into", "f1")]);
        fleet.add(&kim.sign(machine.clone())).unwrap();
        assert_eq!((fleet.number, fleet.time), (2, 2000));
        assert_eq!(fleet.add(&kim.sign(machine)), Err(Refused::Order), "only once");
        let before = fleet.clone();
        assert_eq!(fleet.add(&sam.sign(fleet.next(&guest, 3000, "remove-machine", &[("id", "m1")]))), Err(Refused::NotAllowed));
        assert_eq!(fleet, before);
    }

    #[test]
    fn a_share_for_once_is_used_up() {
        let (kim, sam) = (Identity::generate(), Identity::generate());
        let (owner, guest) = (to_base64(kim.public_key()), to_base64(sam.public_key()));
        let mut fleet = Fleet::start(&kim.sign(create("f1", &owner, "kim@example.com", "Home", 1000))).unwrap();
        let machine = fleet.next(&owner, 1000, "add-machine", &[("id", "m1"), ("key", &guest), ("into", "f1")]);
        fleet.add(&kim.sign(machine)).unwrap();
        let share = |fleet: &mut Fleet, once| {
            let fields = [
                ("id", "s1"),
                ("machine", "m1"),
                ("key", guest.as_str()),
                ("person", guest.as_str()),
                ("address", "sam@example.com"),
                ("permissions", "screen.watch"),
                ("from", "-"),
                ("until", "-"),
                ("once", once),
            ];
            fleet.add(&kim.sign(fleet.next(&owner, 1000, "share", &fields))).unwrap();
        };
        let place = Place::Machine("m1".into());
        let may = |fleet: &Fleet, used: &[(&str, u64)]| {
            let used = used.iter().map(|(id, once)| ((*id).to_owned(), *once)).collect();
            fleet.through(&guest, &place, 1000, &used).any(|(_, group, _)| group.permissions.has("screen.watch"))
        };
        share(&mut fleet, "1");
        assert!(may(&fleet, &[]) && may(&fleet, &[("s1", 2), ("s2", 3)]));
        assert!(!may(&fleet, &[("s1", 3)]));
        // Given again, it's good for one more.
        share(&mut fleet, "1");
        assert!(may(&fleet, &[("s1", 3)]));
        share(&mut fleet, "0");
        assert!(may(&fleet, &[("s1", 3), ("s1", 4), ("s1", 5)]), "one that lasts can't be used up");
    }
}
