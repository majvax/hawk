//! Who has a machine, and giving it to one person: each share is a change to
//! the fleet's list, signed here. Someone's key is kept the first time it's
//! seen, and another later is refused until they confirm it. As
//! dashboard/src/pages/ShareForm.tsx and People.tsx: change them together.

use std::collections::{BTreeMap, HashMap};
use std::process::ExitCode;
use std::sync::Arc;

use hawk_client::account::Identity;
use hawk_client::api::{Api, ApiError};
use hawk_client::crypto::{fingerprint, from_base64, to_base64};
use hawk_client::fleet::{Fleet, Kind, Permissions, Place, Refused};
use hawk_client::fleets::{self, FleetError, List, Made, Share};
use hawk_client::may;
use hawk_client::protocol::Machine;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::link::Link;
use crate::machines::{clean, find};
use crate::permissions::{parse, permissions, summary, ticks};
use crate::{now, printed, run, times};

/// What somebody gets, in place of what they were given there by themselves.
#[derive(Debug, Clone, PartialEq)]
pub struct Terms {
    pub email: String,
    pub may: Permissions,
    /// Unix seconds: none for right away, and until it's taken back.
    pub from: Option<i64>,
    pub until: Option<i64>,
    pub once: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    Look,
    /// With the key they confirmed, if it isn't the one first seen.
    Give { terms: Terms, trust: Option<String> },
    Take { share: String },
}

/// Why it wasn't done.
#[derive(Debug, PartialEq, Eq)]
pub enum No {
    /// It wants a fresh code from the authenticator app first.
    Code,
    /// Their key isn't the one first seen here. Both in base64.
    Key { email: String, first: String, now: String },
    Because(String),
}

impl From<ApiError> for No {
    fn from(error: ApiError) -> Self {
        match error {
            ApiError::Refused { step_up: true, .. } => Self::Code,
            error => Self::Because(clean(&error.to_string())),
        }
    }
}

impl From<FleetError> for No {
    fn from(error: FleetError) -> Self {
        match error {
            FleetError::Api(error) => error.into(),
            FleetError::Refused(Refused::NotAllowed) => Self::Because("that's more than you have there yourself, or for longer".into()),
            error => Self::Because(clean(&error.to_string())),
        }
    }
}

/// A fleet's list, for one of its machines.
#[derive(Debug, Clone)]
pub struct Shared {
    pub list: List,
    /// This account's key (base64).
    pub me: String,
    machine: String,
    /// Those for one visit that had it.
    used: Vec<String>,
    /// The keys first seen, by address.
    owners: BTreeMap<String, String>,
}

/// A group that reaches it.
pub struct Through {
    pub name: String,
    pub people: Vec<String>,
    pub may: Permissions,
    /// The fleet it comes by; none if it has the machine itself.
    pub from: Option<String>,
}

impl Shared {
    pub fn shares(&self) -> Vec<Share> {
        fleets::shares(&self.list.fleet, &self.machine)
    }

    pub fn is_over(&self, share: &Share, now: i64) -> bool {
        self.used.contains(&share.id) || share.until.is_some_and(|until| until <= now)
    }

    /// Alone or with a second person.
    pub fn may_change(&self, share: &Share, now: i64) -> bool {
        let taken = self.list.fleet.allows(&self.me, now, "remove-group", &[("id", &share.id)]);
        matches!(taken, Ok(()) | Err(Refused::SecondPerson))
    }

    /// Whether that's not the key first seen for them.
    pub fn is_another_key(&self, share: &Share) -> bool {
        self.owners.get(&share.address).is_some_and(|first| *first != share.person)
    }

    /// What this account may do there itself: nobody gives more.
    pub fn most(&self, now: i64) -> Permissions {
        self.list.fleet.permissions(&self.me, &Place::Machine(self.machine.clone()), now.max(self.list.fleet.time))
    }

    /// Whether it'd only be proposed.
    pub fn takes_another(&self, terms: &Terms, now: i64) -> bool {
        // Whose key it is doesn't matter yet: the owner has no share.
        let share = self.share(terms, self.list.fleet.owner.clone());
        let Ok(fields) = share.fields(&self.list.fleet) else { return false };
        let fields: Vec<_> = fields.iter().map(|(name, value)| (*name, value.as_str())).collect();
        self.list.fleet.takes_another(&self.me, now, "share", &fields)
    }

    /// One for each person on each machine: another takes its place.
    fn share(&self, terms: &Terms, person: String) -> Share {
        let address = terms.email.trim().to_lowercase();
        let before = self.shares().into_iter().find(|share| share.address == address);
        Share {
            id: before.map_or_else(fleets::new_id, |share| share.id),
            machine: self.machine.clone(),
            person,
            address,
            permissions: terms.may.clone(),
            from: terms.from,
            until: terms.until,
            once: terms.once,
        }
    }

    pub fn groups(&self) -> Vec<Through> {
        through(&self.list.fleet, &self.machine)
    }

    /// What's proposed for it, each with who proposed it and for whom.
    pub fn proposals(&self) -> Vec<(String, String)> {
        let fleet = &self.list.fleet;
        let here = fleet.proposals.values().filter(|one| one.kind == "share" && one.fields.get("machine") == Some(&self.machine));
        let named = |one: &hawk_client::fleet::Proposal| {
            let by = fleet.address(&one.by).unwrap_or_default();
            (clean(by), clean(one.fields.get("address").map_or("", String::as_str)))
        };
        here.map(named).collect()
    }
}

fn through(fleet: &Fleet, machine: &str) -> Vec<Through> {
    let place = Place::Machine(machine.to_owned());
    let start = fleet.machines.get(machine).map_or("", |machine| machine.fleet.as_str());
    let mut all: Vec<Through> = fleet
        .reaching(&place)
        .filter_map(|(_, group)| {
            let Kind::Group { name } = &group.kind else { return None };
            let from = fleet.upwards(start).find(|(id, _)| group.covers.contains(&Place::Fleet((*id).to_owned())));
            Some(Through {
                name: clean(name),
                people: group.people.values().map(|member| member.address.clone()).collect(),
                may: group.permissions.clone(),
                from: from.filter(|_| !group.covers.contains(&place)).map(|(_, inner)| clean(&inner.name)),
            })
        })
        .collect();
    all.sort_by_key(|group| group.name.to_lowercase());
    all
}

/// "Technicians" if groups give it to them too.
fn groups_of(all: &[Through], address: &str) -> Option<String> {
    let names: Vec<_> = all.iter().filter(|group| group.people.iter().any(|one| one == address)).map(|group| group.name.as_str()).collect();
    (!names.is_empty()).then(|| names.join(", "))
}

pub struct Answer {
    pub ask: Ask,
    pub shared: Option<Shared>,
    /// Somebody's address and key, seen for the first time or confirmed.
    pub met: Option<(String, String)>,
    /// What came of it, in words.
    pub done: Result<String, No>,
}

/// What it takes to read lists and sign changes to them.
pub struct Signer {
    pub api: Arc<Api>,
    pub identity: Identity,
    /// The newest change known of each list.
    pub seen: HashMap<String, u64>,
    owners: BTreeMap<String, String>,
}

impl Signer {
    pub fn new(link: &Link) -> Self {
        Self { api: Arc::clone(&link.api), identity: link.identity.clone(), seen: link.seen.clone(), owners: link.owners.clone() }
    }

    /// Their address and key, if the key is the one first seen for them.
    pub async fn person(&mut self, email: &str, trust: Option<&str>, met: &mut Option<(String, String)>) -> Result<(String, String), No> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Person {
            email: String,
            public_key: Option<String>,
        }
        let person: Person = self.api.post("/api/users/lookup", &json!({ "email": email })).await?;
        let Some(key) = person.public_key else {
            return Err(No::Because("that account hasn't set up its key yet: ask them to sign in once, then try again".into()));
        };
        self.is_theirs(&person.email, &key, trust, met)?;
        Ok((person.email, key))
    }

    /// Unless another was first seen for them, which they have to confirm.
    pub fn is_theirs(&mut self, email: &str, key: &str, trust: Option<&str>, met: &mut Option<(String, String)>) -> Result<(), No> {
        match self.owners.get(email) {
            Some(first) if *first == key => {}
            Some(first) if trust != Some(key) => return Err(No::Key { email: email.into(), first: first.clone(), now: key.into() }),
            _ => {
                self.owners.insert(email.into(), key.into());
                *met = Some((email.into(), key.into()));
            }
        }
        Ok(())
    }
}

/// What it takes to ask about a machine.
pub struct Desk {
    signer: Signer,
    machine: String,
    fleet: String,
    known: Option<List>,
}

impl Desk {
    /// None for one that isn't in a fleet.
    pub fn new(link: &Link, machine: &Machine, known: Option<List>) -> Option<Self> {
        Some(Self { signer: Signer::new(link), machine: machine.id.clone(), fleet: machine.fleet.clone()?, known })
    }

    pub async fn ask(mut self, ask: Ask) -> Answer {
        let mut met = None;
        let (shared, done) = match self.act(&ask, &mut met).await {
            Ok((shared, said)) => (Some(shared), Ok(said)),
            Err(no) => (None, Err(no)),
        };
        Answer { ask, shared, met, done }
    }

    async fn look(&self) -> Result<Shared, No> {
        let read = fleets::read(&self.signer.api, &self.fleet, self.known.clone(), self.signer.seen.get(&self.fleet).copied().unwrap_or(0));
        let (list, all) = tokio::try_join!(read, fleets::all(&self.signer.api))?;
        let used = all.into_iter().find(|entry| entry.id == self.fleet).map(|entry| entry.used).unwrap_or_default();
        let me = to_base64(self.signer.identity.public_key());
        Ok(Shared { list, me, machine: self.machine.clone(), used, owners: self.signer.owners.clone() })
    }

    async fn act(&mut self, ask: &Ask, met: &mut Option<(String, String)>) -> Result<(Shared, String), No> {
        let mut shared = self.look().await?;
        let said = match ask {
            Ask::Look => return Ok((shared, String::new())),
            Ask::Give { terms, trust } => {
                let (address, key) = self.signer.person(&terms.email, trust.as_deref(), met).await?;
                if key == shared.list.fleet.owner {
                    return Err(No::Because("that's the fleet's owner, who may do everything already".into()));
                }
                let share = shared.share(&Terms { email: address.clone(), ..terms.clone() }, key);
                let made = fleets::share(&self.signer.api, &self.signer.identity, &mut shared.list, now(), &share).await?;
                let address = clean(&address);
                match made {
                    Made::Now => format!("{address} has access {}.", times::limits(terms.from, terms.until, terms.once, now())),
                    Made::Proposed => format!("{address} has it once a second person agrees to it: they can with `hawk proposals`, or under Fleets in the dashboard."),
                }
            }
            Ask::Take { share } => {
                let before = shared.shares().into_iter().find(|one| one.id == *share);
                let address = before.ok_or_else(|| No::Because("it was taken back already".into()))?.address;
                let fields = [("id", share.as_str())];
                fleets::change(&self.signer.api, &self.signer.identity, &mut shared.list, now(), "remove-group", &fields).await?;
                let still = groups_of(&shared.groups(), &address);
                let still = still.map_or_else(String::new, |groups| format!(" They still have what their groups give them: {groups}."));
                format!("{}'s access was taken back.{still}", clean(&address))
            }
        };
        // What was used up may count again.
        self.signer.seen.insert(self.fleet.clone(), shared.list.fleet.number);
        self.known = Some(shared.list);
        Ok((self.look().await?, said))
    }
}

/// For people to compare keys by.
pub fn print_of(key: &str) -> String {
    from_base64(key).map_or_else(|_| "unreadable".into(), |key| fingerprint(&key))
}

/// What to know before another key is trusted.
pub fn another_key(email: &str, first: &str, now: &str) -> Vec<String> {
    vec![
        format!("{}'s key isn't the one first seen for them here. It may be a reset account, or someone between you and them.", clean(email)),
        "Compare it with them some other way, like by phone: it's under Settings in their dashboard.".into(),
        String::new(),
        format!("  First seen  {}", print_of(first)),
        format!("  Now         {}", print_of(now)),
    ]
}

/// `hawk access`.
#[derive(clap::Args)]
pub struct Look {
    /// The machine's name, or the start of it
    machine: String,
    /// For programs to read
    #[arg(long)]
    json: bool,
}

/// `hawk share`.
#[derive(clap::Args)]
pub struct Give {
    /// The machine's name, or the start of it
    machine: String,
    /// Their account's email
    email: String,
    /// What they may do: watch, control, terminal, health, full or everything.
    /// Or each thing by its name, like power.restart,terminal.open@account:web
    #[arg(long, value_name = "WHAT")]
    may: String,
    /// For how long, like 30m, 2h, 3d or 1w. Until you take it back if left out
    #[arg(long = "for", value_name = "TIME", conflicts_with = "until")]
    lasts: Option<String>,
    /// Until when, like 18:00 or "2027-03-01 18:00"
    #[arg(long, value_name = "WHEN")]
    until: Option<String>,
    /// From when, if that's later
    #[arg(long, value_name = "WHEN")]
    from: Option<String>,
    /// For one visit: it's over once they leave
    #[arg(long)]
    once: bool,
}

/// `hawk unshare`.
#[derive(clap::Args)]
pub struct Take {
    /// The machine's name, or the start of it
    machine: String,
    /// Their account's email
    email: String,
}

/// What's wrong with them, if anything: it mustn't quietly become "for good".
pub fn check_limits(from: Option<i64>, until: Option<i64>, now: i64) -> Result<(), String> {
    let over = until.is_some_and(|until| until <= from.unwrap_or(0).max(now));
    if over { Err("it would be over before it starts: choose a later end".into()) } else { Ok(()) }
}

/// The machine, if there's anything they may know of who has it.
fn machine(link: &Link, name: &str) -> Result<Machine, String> {
    let machine = find(&link.machines, name)?;
    let name = clean(&machine.name);
    if machine.fleet.is_none() {
        return Err(format!("{name} hasn't been added to a fleet yet: open it in `hawk` and press a"));
    }
    if !there(machine) {
        return Err(format!("you may not see who has {name}"));
    }
    Ok(machine.clone())
}

/// Whether there's anything for them under a machine's access.
pub fn there(machine: &Machine) -> bool {
    machine.fleet.is_some() && (machine.permissions.has(may::ACCESS_SEE) || machine.permissions.has(may::SHARE))
}

/// Asks the person for what it takes: a code, or whether a key is theirs. It's
/// told then.
pub async fn settle(link: &Link, no: No) -> Result<Option<String>, String> {
    match no {
        No::Code if run::confirm(Arc::clone(&link.api)).await => Ok(None),
        No::Code => Err("it takes a code from your authenticator app".into()),
        No::Key { email, first, now } => {
            eprintln!("{}\n", another_key(&email, &first, &now).join("\n"));
            let said = run::ask("If they confirmed the new one, type yes: ".into()).await;
            if said.as_deref() == Some("yes") { Ok(Some(now)) } else { Err("nothing was changed".into()) }
        }
        No::Because(why) => Err(why),
    }
}

async fn done(link: &mut Link, machine: &Machine, mut ask: Ask) -> Result<(Shared, String), String> {
    loop {
        let desk = Desk::new(link, machine, None).ok_or("it isn't in a fleet")?;
        let Answer { shared, met, done, ask: asked } = desk.ask(ask).await;
        link.learn_person(met);
        let trusted = match (done, shared) {
            (Ok(said), Some(shared)) => return Ok((shared, said)),
            (Err(no), _) => settle(link, no).await?,
            (Ok(_), None) => return Err("the relay didn't say".into()),
        };
        ask = match asked {
            Ask::Give { terms, trust } => Ask::Give { terms, trust: trusted.or(trust) },
            other => other,
        };
    }
}

pub async fn look(link: &mut Link, wanted: Look) -> Result<ExitCode, String> {
    link.ready().await?;
    let machine = machine(link, &wanted.machine)?;
    let (shared, _) = done(link, &machine, Ask::Look).await?;
    if wanted.json {
        return printed(&to_json(&shared, now()));
    }
    crate::print(&table(&shared, &machine, now()));
    Ok(ExitCode::SUCCESS)
}

fn to_json(shared: &Shared, now: i64) -> Value {
    let may = |permissions: &Permissions| permissions.iter().map(str::to_owned).collect::<Vec<_>>();
    let share = |one: &Share| {
        json!({
            "email": clean(&one.address), "may": may(&one.permissions), "from": one.from, "until": one.until, "once": one.once,
            "over": shared.is_over(one, now),
        })
    };
    let group = |one: &Through| json!({ "name": one.name, "may": may(&one.may), "through": one.from, "people": one.people.iter().map(|one| clean(one)).collect::<Vec<_>>() });
    let proposed = |(by, to): &(String, String)| json!({ "by": by, "email": to });
    json!({
        "owner": clean(&shared.list.fleet.owner_address), "shares": shared.shares().iter().map(share).collect::<Value>(),
        "groups": shared.groups().iter().map(group).collect::<Value>(), "proposed": shared.proposals().iter().map(proposed).collect::<Value>(),
    })
}

fn table(shared: &Shared, machine: &Machine, now: i64) -> String {
    let mut rows = vec![["WHO".to_owned(), "MAY".into(), "UNTIL".into()]];
    rows.push([format!("{} (owner)", clean(&shared.list.fleet.owner_address)), "Everything".into(), String::new()]);
    for share in shared.shares() {
        let over = if shared.is_over(&share, now) { " (over)" } else { "" };
        let when = times::limits(share.from, share.until, share.once, now);
        rows.push([clean(&share.address), summary(&ticks(&share.permissions), machine), format!("{when}{over}")]);
    }
    for group in shared.groups() {
        let by = group.from.map_or_else(String::new, |from| format!(", through {from}"));
        let may = summary(&ticks(&group.may), machine);
        rows.extend(group.people.iter().map(|one| [clean(one), may.clone(), format!("in {}{by}", group.name)]));
    }
    let width = |at: usize| rows.iter().map(|row| row[at].chars().count()).max().unwrap_or(0);
    let (who, may) = (width(0), width(1));
    rows.iter().map(|[one, two, three]| format!("{}\n", format!("{one:who$}  {two:may$}  {three}").trim_end())).collect()
}

pub async fn give(link: &mut Link, wanted: Give) -> Result<ExitCode, String> {
    link.ready().await?;
    let machine = machine(link, &wanted.machine)?;
    if !machine.permissions.has(may::SHARE) {
        return Err(format!("you may not share {}", clean(&machine.name)));
    }
    let may = parse(&wanted.may, &machine)?;
    let now = now();
    let (from, until) = times::read(wanted.from.as_deref(), wanted.lasts.as_deref(), wanted.until.as_deref(), now)?;
    check_limits(from, until, now)?;
    let terms = Terms { email: wanted.email, may: permissions(&may), from, until, once: wanted.once };
    let (_, said) = done(link, &machine, Ask::Give { terms, trust: None }).await?;
    eprintln!("{}, {}: {said}", clean(&machine.name), summary(&may, &machine));
    Ok(ExitCode::SUCCESS)
}

pub async fn take(link: &mut Link, wanted: Take) -> Result<ExitCode, String> {
    link.ready().await?;
    let machine = machine(link, &wanted.machine)?;
    let (shared, _) = done(link, &machine, Ask::Look).await?;
    let address = wanted.email.trim().to_lowercase();
    let Some(share) = shared.shares().into_iter().find(|share| share.address == address) else {
        let name = clean(&machine.name);
        return Err(match groups_of(&shared.groups(), &address) {
            Some(groups) => format!("{address} has {name} by their groups only: {groups}. `hawk group take` takes them out of one"),
            None => format!("{name} isn't shared with {address}"),
        });
    };
    let (_, said) = done(link, &machine, Ask::Take { share: share.id }).await?;
    eprintln!("{}: {said}", clean(&machine.name));
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
pub mod tests {
    use hawk_client::fleet;

    use super::*;

    /// "id-PC", shared with sam for good and with alex until 100, and with
    /// kim through a group.
    pub fn shared() -> Shared {
        let me = Identity::generate();
        let [key, sam, alex, kim, pc] = std::array::from_fn(|at| if at == 0 { to_base64(me.public_key()) } else { to_base64(Identity::generate().public_key()) });
        let mut all = vec![me.sign(fleet::create("top", &key, "me@example.com", "Company", 0))];
        let mut add = |kind: &str, fields: &[(&str, &str)]| {
            let fleet = Fleet::read(&all).0.unwrap();
            all.push(me.sign(fleet.next(&key, 1, kind, fields)));
        };
        add("add-machine", &[("id", "id-PC"), ("key", &pc), ("into", "top")]);
        let mut share = |id, person: &str, address, may, until| {
            let fields = [("id", id), ("machine", "id-PC"), ("key", &pc), ("person", person), ("address", address)];
            add("share", &[&fields[..], &[("permissions", may), ("from", "-"), ("until", until), ("once", "0")]].concat());
        };
        share("s", &sam, "sam@example.com", "screen.watch", "-");
        share("a", &alex, "alex@example.com", "power.lock,terminal.open@user", "100");
        add("group", &[("id", "g"), ("name", "Technicians"), ("permissions", "health.numbers"), ("covers", "fleet:top")]);
        add("put", &[("group", "g"), ("person", &kim), ("address", "kim@example.com"), ("from", "-"), ("until", "-")]);
        let (fleet, refused) = Fleet::read(&all);
        assert_eq!(refused, None);
        let owners = BTreeMap::from([("sam@example.com".into(), kim)]);
        Shared { list: List::read(&all).unwrap(), me: fleet.unwrap().owner, machine: "id-PC".into(), used: Vec::new(), owners }
    }

    #[test]
    fn who_has_it() {
        let shared = shared();
        let pc = crate::machines::tests::machine("PC", true);
        let expected = "\
WHO                     MAY                          UNTIL
me@example.com (owner)  Everything
alex@example.com        Terminal and scripts, Power  until 1970-01-01 00:01 (over)
sam@example.com         Screen                       until revoked
kim@example.com         Health                       in Technicians, through Company
";
        let said = table(&shared, &pc, 1_000_000);
        // The time is this computer's.
        let same = |text: &str| text.lines().map(|line| line.split("until 19").next().unwrap().trim_end().to_owned()).collect::<Vec<_>>();
        assert_eq!(same(&said), same(expected), "{said}");
        let [alex, sam] = &shared.shares()[..] else { panic!("they're two") };
        assert!(shared.is_over(alex, 100) && !shared.is_over(alex, 99) && !shared.is_over(sam, 100));
        assert!(shared.is_another_key(sam) && !shared.is_another_key(alex));
        assert!(shared.may_change(sam, 50));
        let somebody = Shared { me: sam.person.clone(), ..shared.clone() };
        assert!(!somebody.may_change(sam, 50));
        assert!(somebody.most(50).has("screen.watch") && !somebody.most(50).has("power.lock"));
    }

    #[test]
    fn another_takes_its_place() {
        let shared = shared();
        let terms = Terms { email: " Sam@Example.com ".into(), may: Permissions::default(), from: None, until: None, once: false };
        assert_eq!(shared.share(&terms, "k".into()).id, "s");
        assert_ne!(shared.share(&Terms { email: "new@example.com".into(), ..terms }, "k".into()).id, "s");
        assert!(check_limits(None, Some(10), 10).is_err() && check_limits(Some(20), Some(15), 10).is_err());
        assert!(check_limits(Some(20), Some(21), 10).is_ok() && check_limits(Some(5), None, 10).is_ok());
    }
}
