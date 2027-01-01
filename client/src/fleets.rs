//! The lists of changes ([`crate::fleet`]) of the fleets this account is in:
//! read from the relay, and added to.

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::json;

use crate::account::Identity;
use crate::api::{Api, ApiError};
use crate::company::Company;
use crate::crypto::{random, to_base64};
use crate::enrollment::{Code, Key};
use crate::fleet::{self, Fleet, Group, Kind, Permissions, Place, Refused};
use crate::protocol::Machine;
use crate::statement::Signed;

/// How often a change is made again because somebody else's came first.
const TRIES: usize = 5;

#[derive(Debug, thiserror::Error)]
pub enum FleetError {
    #[error(transparent)]
    Api(#[from] ApiError),
    /// What the relay sent isn't a list its people signed.
    #[error("the relay sent a list of changes that doesn't hold up ({0})")]
    Bad(Refused),
    /// It has gone back, by itself or for us alone.
    #[error("the relay shows an older list of changes than this device has seen")]
    Older,
    /// It wouldn't be taken from this account.
    #[error("this can't be changed: {0}")]
    Refused(Refused),
    /// The relay says it did.
    #[error("this machine wasn't enrolled with that code")]
    NotEnrolled,
}

/// A fleet, and what a machine is given to know it by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct List {
    pub fleet: Fleet,
    pub first: Signed,
}

impl List {
    /// The list from the start.
    pub fn read(changes: &[Signed]) -> Result<Self, FleetError> {
        let (fleet, refused) = Fleet::read(changes);
        match (fleet, refused, changes.first()) {
            (Some(fleet), None, Some(first)) => Ok(Self { fleet, first: first.clone() }),
            (_, refused, _) => Err(FleetError::Bad(refused.unwrap_or(Refused::Malformed))),
        }
    }
}

/// One of the fleets this account is in, as the relay lists them.
#[derive(Debug, Clone, Deserialize)]
pub struct Entry {
    pub id: String,
    /// This account's own.
    pub mine: bool,
    /// Its shares for one visit that had it.
    #[serde(default)]
    pub used: Vec<String>,
}

pub async fn all(api: &Api) -> Result<Vec<Entry>, FleetError> {
    Ok(api.get("/api/fleets").await?)
}

/// That fleet as of now. `known` is what it was before, if that's still at
/// hand, and `seen` the newest change this device knows it had.
pub async fn read(api: &Api, id: &str, known: Option<List>, seen: u64) -> Result<List, FleetError> {
    let after = known.as_ref().map_or(0, |list| list.fleet.number);
    let changes: Vec<Signed> = api.get(&format!("/api/fleets/{id}/changes?after={after}")).await?;
    let list = match known {
        Some(mut list) => {
            for change in &changes {
                list.fleet.add(change).map_err(FleetError::Bad)?;
            }
            list
        }
        None => List::read(&changes)?,
    };
    if list.fleet.id != id {
        return Err(FleetError::Bad(Refused::Unfit));
    }
    if list.fleet.number < seen {
        return Err(FleetError::Older);
    }
    Ok(list)
}

/// This account's own, made if there's none yet. `now` is in unix seconds.
pub async fn own(api: &Api, identity: &Identity, email: &str, now: i64) -> Result<List, FleetError> {
    own_or_new(api, identity, email, email, now).await
}

/// One that's made is called `name`.
async fn own_or_new(api: &Api, identity: &Identity, email: &str, name: &str, now: i64) -> Result<List, FleetError> {
    let key = to_base64(identity.public_key());
    if let Some(mine) = all(api).await?.iter().find(|entry| entry.mine) {
        let list = read(api, &mine.id, None, 0).await?;
        return if list.fleet.owner == key { Ok(list) } else { Err(FleetError::Bad(Refused::NotAllowed)) };
    }
    let first = identity.sign(fleet::create(&new_id(), &key, email, name, now));
    api.submit(reqwest::Method::POST, "/api/fleets", &first).await?;
    List::read(&[first])
}

/// The company this account still has to make the fleet of, if the relay was
/// set up for one.
pub async fn company(api: &Api) -> Result<Option<Company>, ApiError> {
    api.get("/api/company").await
}

/// Makes the company's fleet, which is this account's own, with one inside for
/// each site. What's there already stays, so it can be done again after it
/// stopped halfway.
pub async fn set_up(api: &Api, identity: &Identity, email: &str, company: &Company, now: i64) -> Result<List, FleetError> {
    let mut list = own_or_new(api, identity, email, &company.name, now).await?;
    let top = list.fleet.id.clone();
    if list.fleet.fleets.get(&top).is_some_and(|fleet| fleet.name != company.name) {
        change(api, identity, &mut list, now, "rename-fleet", &[("id", &top), ("name", &company.name)]).await?;
    }
    for site in &company.sites {
        let is_it = |inner: &fleet::Inner| inner.parent.as_ref() == Some(&top) && inner.name == *site;
        if !list.fleet.fleets.values().any(is_it) {
            change(api, identity, &mut list, now, "add-fleet", &[("id", &new_id()), ("name", site), ("parent", &top)]).await?;
        }
    }
    forget_company(api).await?;
    Ok(list)
}

/// There's nothing left to make, or they'd rather not.
pub async fn forget_company(api: &Api) -> Result<(), ApiError> {
    api.submit(reqwest::Method::DELETE, "/api/company", &json!({})).await
}

/// Whether a change counts now, or once somebody else agrees to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Made {
    Now,
    Proposed,
}

/// Signs a change and has the relay keep it, or proposes it if it takes a
/// second person. It takes a recently proved second factor. Again, after what
/// somebody else changed meanwhile.
pub async fn change(
    api: &Api,
    identity: &Identity,
    list: &mut List,
    now: i64,
    kind: &str,
    fields: &[(&str, &str)],
) -> Result<Made, FleetError> {
    let key = to_base64(identity.public_key());
    let path = format!("/api/fleets/{}/changes", list.fleet.id);
    let mut tries = 0;
    loop {
        let (made, statement) = if list.fleet.takes_another(&key, now, kind, fields) {
            let fields = [&[("what", kind)], fields].concat();
            (Made::Proposed, list.fleet.next(&key, now, "propose", &fields))
        } else {
            (Made::Now, list.fleet.next(&key, now, kind, fields))
        };
        let signed = identity.sign(statement);
        let mut after = list.fleet.clone();
        // Before anyone else is asked: what isn't allowed isn't sent.
        let fits = after.add(&signed);
        if fits.is_ok() {
            match api.submit(reqwest::Method::POST, &path, &signed).await {
                Err(ApiError::Refused { status: 409, .. }) if tries < TRIES => {}
                Err(error) => return Err(error.into()),
                Ok(()) => {
                    list.fleet = after;
                    return Ok(made);
                }
            }
        }
        // What's known here may be behind.
        let before = list.fleet.number;
        *list = read(api, &list.fleet.id, Some(list.clone()), before).await?;
        if list.fleet.number == before {
            fits.map_err(FleetError::Refused)?;
        }
        tries += 1;
    }
}

/// Lets a machine enroll with `code`, for the fleet `into`: the list's top one
/// or one inside. Gives back the relay's answer.
pub async fn register<T: DeserializeOwned>(api: &Api, list: &List, into: &str, code: &Code) -> Result<T, ApiError> {
    let binding = code.fleet_binding(&list.first.statement);
    let body = json!({ "codeHash": code.hash(), "fleet": list.fleet.id, "into": into, "fleetBinding": binding });
    api.post("/api/machines/enroll", &body).await
}

/// The relay's own TLS key, for a setup file: None without TLS. An error if
/// this account can't add machines there now.
pub async fn relay_pin(api: &Api, list: &List) -> Result<Option<String>, ApiError> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Answer {
        relay_pin: Option<String>,
    }
    Ok(api.get::<Answer>(&format!("/api/fleets/{}/setup", list.fleet.id)).await?.relay_pin)
}

/// For whom an enrolment key is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyTerms {
    /// For people: what it's used for.
    pub name: String,
    /// The fleet its machines go in: the list's top one or one inside.
    pub into: String,
    pub machines: u64,
    /// Unix seconds.
    pub until: i64,
}

/// Makes a key that machines add themselves with. It's only ever in what this
/// gives back, with whether it counts now.
pub async fn add_key(
    api: &Api,
    identity: &Identity,
    list: &mut List,
    now: i64,
    terms: &KeyTerms,
) -> Result<(Key, Made), FleetError> {
    let key = Key::generate(&list.fleet.id, &list.first);
    let fields = [
        ("id", new_id()),
        ("name", terms.name.clone()),
        ("key", key.public()),
        ("into", terms.into.clone()),
        ("machines", terms.machines.to_string()),
        ("until", terms.until.to_string()),
    ];
    let fields: Vec<_> = fields.iter().map(|(name, value)| (*name, value.as_str())).collect();
    let made = change(api, identity, list, now, "add-key", &fields).await?;
    Ok((key, made))
}

/// Puts a machine in the fleet `into` that was just enrolled with `code`, or
/// proposes to.
pub async fn add_machine(
    api: &Api,
    identity: &Identity,
    list: &mut List,
    now: i64,
    machine: &Machine,
    code: &Code,
    into: &str,
) -> Result<Made, FleetError> {
    let proof = machine.public_key.as_ref().zip(machine.enroll_binding.as_ref());
    let (key, _) = proof.filter(|(key, binding)| code.was_used_by(key, binding)).ok_or(FleetError::NotEnrolled)?;
    change(api, identity, list, now, "add-machine", &[("id", &machine.id), ("key", key), ("into", into)]).await
}

/// One person's access to one machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Share {
    pub id: String,
    pub machine: String,
    /// Their public key (base64).
    pub person: String,
    pub address: String,
    pub permissions: Permissions,
    /// Unix seconds; None for right away.
    pub from: Option<i64>,
    /// Unix seconds; None until it's taken back.
    pub until: Option<i64>,
    /// It ends when they leave.
    pub once: bool,
}

impl Share {
    /// For a change of the kind `share`.
    pub fn fields(&self, fleet: &Fleet) -> Result<Vec<(&'static str, String)>, FleetError> {
        let key = fleet.machines.get(&self.machine).ok_or(FleetError::Refused(Refused::Unfit))?.key.clone();
        let time = |time: Option<i64>| time.map_or_else(|| "-".to_owned(), |time| time.to_string());
        Ok(vec![
            ("id", self.id.clone()),
            ("machine", self.machine.clone()),
            ("key", key),
            ("person", self.person.clone()),
            ("address", self.address.clone()),
            ("permissions", self.permissions.to_string()),
            ("from", time(self.from)),
            ("until", time(self.until)),
            ("once", if self.once { "1" } else { "0" }.to_owned()),
        ])
    }
}

/// Those of a machine, by address.
pub fn shares(fleet: &Fleet, machine: &str) -> Vec<Share> {
    let place = Place::Machine(machine.to_owned());
    let share = |(id, group): (&String, &Group)| {
        let Kind::Share { once } = group.kind else { return None };
        let (person, member) = group.people.first_key_value().filter(|_| group.covers.contains(&place))?;
        Some(Share {
            id: id.clone(),
            machine: machine.to_owned(),
            person: person.clone(),
            address: member.address.clone(),
            permissions: group.permissions.clone(),
            from: member.from,
            until: member.until,
            once: once.is_some(),
        })
    };
    let mut shares: Vec<Share> = fleet.groups.iter().filter_map(share).collect();
    shares.sort_by(|a, b| a.address.cmp(&b.address));
    shares
}

/// Gives someone access, in place of the share with the same id if there is one.
pub async fn share(
    api: &Api,
    identity: &Identity,
    list: &mut List,
    now: i64,
    share: &Share,
) -> Result<Made, FleetError> {
    let fields = share.fields(&list.fleet)?;
    let fields: Vec<_> = fields.iter().map(|(name, value)| (*name, value.as_str())).collect();
    change(api, identity, list, now, "share", &fields).await
}

/// For a fleet, or something in one.
///
/// # Panics
/// If the operating system has no random numbers to give.
pub fn new_id() -> String {
    random::<16>().iter().map(|byte| format!("{byte:02x}")).collect()
}
