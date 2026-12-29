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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Machine {
    /// Its public key (base64), which whoever added it vouches for.
    pub key: String,
    pub fleet: String,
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
            fleets: [(change.fleet.to_owned(), Inner { name, parent: None, settings: Settings::default() })].into(),
            machines: BTreeMap::new(),
            groups: BTreeMap::new(),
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
        self.apply(&change)?;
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
            let holds = lasts && member.from.is_none_or(|from| from <= time) && self.reaches(&group.covers, place);
            holds.then_some((id.as_str(), group, member))
        })
    }

    fn reaches(&self, covers: &BTreeSet<Place>, place: &Place) -> bool {
        let mut fleet = match place {
            Place::Fleet(id) => Some(id),
            Place::Machine(id) => {
                if covers.contains(place) {
                    return self.machines.contains_key(id);
                }
                self.machines.get(id).map(|machine| &machine.fleet)
            }
        };
        while let Some(id) = fleet {
            let Some(inner) = self.fleets.get(id) else { return false };
            if covers.contains(&Place::Fleet(id.clone())) {
                return true;
            }
            fleet = inner.parent.as_ref();
        }
        false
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
        let groups = self.groups.iter().filter(|(_, group)| self.reaches(&group.covers, &place));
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
        }
    }

    /// What this allows on a machine that `before` didn't, whenever it starts.
    /// Taking away, or allowing the same in another way, is nothing.
    pub fn gains(&self, before: &Self, machine: &str) -> Gains {
        let place = Place::Machine(machine.to_owned());
        let mut gains = Gains::default();
        for (id, group) in self.groups.iter().filter(|(_, group)| self.reaches(&group.covers, &place)) {
            for (person, member) in group.people.iter().filter(|(person, _)| **person != self.owner) {
                let had: Permissions = before
                    .groups
                    .iter()
                    .filter(|(old_id, old)| match old.kind {
                        // Another visit is one more.
                        Kind::Share { once: Some(_) } => (*old_id, &old.kind) == (id, &group.kind),
                        _ => true,
                    })
                    .filter(|(_, old)| old.people.get(person).is_some_and(|had| had.lasts_as_long_as(member)))
                    .filter(|(_, old)| before.reaches(&old.covers, &place))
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
        groups: impl IntoIterator<Item = (&'a Permissions, &'a BTreeSet<Place>)>,
        until: Option<i64>,
    ) -> Result<(), Refused> {
        let groups: Vec<_> = groups.into_iter().collect();
        for place in groups.iter().flat_map(|(_, covers)| *covers) {
            let held = self.held(change.by, place, change.time, until);
            if !held.has(permission) || !groups.iter().all(|(given, _)| held.includes(given)) {
                return Err(Refused::NotAllowed);
            }
        }
        Ok(())
    }

    /// Before it's gone: groups let go of it, and end if that was all they had.
    fn forget(&mut self, place: &Place) {
        self.groups.retain(|_, group| !group.covers.remove(place) || !group.covers.is_empty());
    }

    fn apply(&mut self, change: &Change) -> Result<(), Refused> {
        match change.kind {
            "add-fleet" => {
                change.has_only(&["id", "name", "parent"])?;
                let (id, name, parent) = (change.id("id")?, change.text("name")?, change.id("parent")?);
                if self.fleets.contains_key(&id) || !self.fleets.contains_key(&parent) {
                    return Err(Refused::Unfit);
                }
                self.needs(change, "fleets.create", &Place::Fleet(parent.clone()))?;
                self.fleets.insert(id, Inner { name, parent: Some(parent), settings: Settings::default() });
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
                }
                self.fleets.entry(id).and_modify(|fleet| fleet.settings = settings);
            }
            "add-machine" => {
                change.has_only(&["id", "key", "into"])?;
                let (id, key, fleet) = (change.id("id")?, change.key("key")?, change.id("into")?);
                if self.machines.contains_key(&id) || !self.fleets.contains_key(&fleet) {
                    return Err(Refused::Unfit);
                }
                self.needs(change, "machines.add", &Place::Fleet(fleet.clone()))?;
                self.machines.insert(id, Machine { key, fleet });
            }
            "move-machine" => {
                change.has_only(&["id", "into"])?;
                let (id, fleet) = (change.id("id")?, change.id("into")?);
                let from = &self.machines.get(&id).ok_or(Refused::Unfit)?.fleet;
                if *from == fleet || !self.fleets.contains_key(&fleet) {
                    return Err(Refused::Unfit);
                }
                let (here, there) = (Place::Machine(id.clone()), Place::Fleet(fleet.clone()));
                self.needs(change, "machines.move", &here)?;
                self.needs(change, "machines.move", &there)?;
                // Those it's new to get no more from this than whoever moves
                // it has there.
                let held = self.permissions(change.by, &there, change.time);
                let new = |group: &&Group| self.reaches(&group.covers, &there) && !self.reaches(&group.covers, &here);
                if !self.groups.values().filter(new).all(|group| held.includes(&group.permissions)) {
                    return Err(Refused::NotAllowed);
                }
                if self.settings(&fleet).loosens(&self.settings(from)) {
                    self.needs(change, "config.loosen", &here)?;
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
                self.may_give(change, "access.groups", both.into_iter().chain([(&permissions, &covers)]), None)?;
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
                self.may_give(change, needed, [(&group.permissions, &group.covers)], Some(change.time))?;
                self.groups.remove(&id);
            }
            "put" => {
                change.has_only(&["group", "person", "address", "from", "until"])?;
                let (id, person, member) = (change.id("group")?, change.key("person")?, change.member()?);
                let group = self.group(&id)?;
                self.may_give(change, "access.people", [(&group.permissions, &group.covers)], member.until)?;
                self.groups.entry(id).and_modify(|group| _ = group.people.insert(person, member));
            }
            "take" => {
                change.has_only(&["group", "person"])?;
                let (id, person) = (change.id("group")?, change.key("person")?);
                let group = self.group(&id)?;
                if !group.people.contains_key(&person) {
                    return Err(Refused::Unfit);
                }
                self.may_give(change, "access.people", [(&group.permissions, &group.covers)], Some(change.time))?;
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
                self.may_give(change, "access.share", both, member.until)?;
                let people = [(person, member)].into();
                self.groups.insert(id, Group { kind: Kind::Share { once }, permissions, covers, people });
            }
            "create" => return Err(Refused::Unfit),
            _ => return Err(Refused::Unknown),
        }
        Ok(())
    }

    /// One that people are put in, and not a share.
    fn group(&self, id: &str) -> Result<&Group, Refused> {
        self.groups.get(id).filter(|group| matches!(group.kind, Kind::Group { .. })).ok_or(Refused::Unfit)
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
        Ok(Self { text, fleet, number, previous, by, time, kind, fields })
    }

    fn hash(&self) -> String {
        to_base64(&sha256(self.text.as_bytes()))
    }

    /// Something more may matter, to a newer Hawk.
    fn has_only(&self, names: &[&str]) -> Result<(), Refused> {
        let all = names.iter().all(|name| self.fields.contains_key(name));
        if all && self.fields.len() == COMMON + names.len() { Ok(()) } else { Err(Refused::Malformed) }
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
        for Case { name, new, changes, refused, may, settings, gains, both } in cases {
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
