//! Adding a machine: a one-time code made here, which it's installed with, and
//! which its key is then checked against before it goes in a fleet. The relay
//! never sees the code. As app/lib/add_machine.dart and
//! dashboard/src/pages/Machines.tsx: change them together.

use std::collections::HashMap;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use clap::builder::{PossibleValue, PossibleValuesParser, TypedValueParser};
use hawk_client::account::Identity;
use hawk_client::api::{Api, ApiError, Method, OperatorsSee};
use hawk_client::crypto::{fingerprint, from_base64, to_base64};
use hawk_client::enrollment::Code;
use hawk_client::fleet;
use hawk_client::fleets::{self, FleetError, List, Made};
use hawk_client::may;
use hawk_client::protocol::Machine;
use hawk_client::recommended::{PROFILES, Profile, Said, stricter};
use hawk_client::setup_file::Contents;
use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::Line;
use ratatui::widgets::{Paragraph, Row, Table, TableState, Wrap};
use serde::Deserialize;
use serde_json::json;
use tokio::signal::unix::{SignalKind, signal};

use crate::change::{Change, Panel};
use crate::kept;
use crate::link::{Heard, Link};
use crate::machines::clean;
use crate::ui::{BOLD, DIM, Effect, WARN, hints, step, steps};
use crate::{now, run};

pub const MISMATCH: &str = "Its key doesn't match the code you made, so it may not be your machine. Don't trust it: remove it, and add it again with a new code.";

/// How long the relay takes a code, if it can't be told otherwise.
const HOUR: u64 = 3600;

/// `hawk add`.
#[derive(clap::Args)]
pub struct Wanted {
    /// The fleet it goes in, if it's not your own: its name, or Name / Name inside another
    #[arg(long, value_name = "FLEET")]
    into: Option<String>,
    /// What the machine is for: it fills in what it allows from the start
    #[arg(long = "for", value_name = "WHAT", default_value = "recommended", value_parser = profiles())]
    profile: &'static Profile,
    /// Also write a setup file here, to put beside hawk-setup.exe on a PC
    #[arg(long)]
    setup_file: bool,
}

fn profiles() -> impl TypedValueParser<Value = &'static Profile> {
    let names = PROFILES.iter().map(|one| PossibleValue::new(one.name).help(one.about));
    PossibleValuesParser::new(names).map(|name| Profile::named(&name).expect("it's one of them"))
}

/// Why something wasn't done.
#[derive(Debug, PartialEq, Eq)]
pub struct No {
    pub why: String,
    /// It wants a fresh code from the authenticator app first.
    pub code: bool,
}

impl No {
    fn because(why: impl Into<String>) -> Self {
        Self { why: why.into(), code: false }
    }
}

impl From<ApiError> for No {
    fn from(error: ApiError) -> Self {
        Self { code: matches!(error, ApiError::Refused { step_up: true, .. }), why: clean(&error.to_string()) }
    }
}

impl From<FleetError> for No {
    fn from(error: FleetError) -> Self {
        match error {
            FleetError::Api(error) => error.into(),
            error => Self::because(clean(&error.to_string())),
        }
    }
}

/// A fleet that this account may add machines to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// The top one, and the one inside, which may be the same.
    fleet: String,
    into: String,
    /// "Company / Paris".
    name: String,
}

/// The newest change known of each list, by fleet.
type Seen = HashMap<String, u64>;

/// Their own first.
pub async fn places(api: &Api, identity: &Identity, seen: &Seen) -> Result<Vec<Place>, String> {
    let me = to_base64(identity.public_key());
    let mut entries = fleets::all(api).await.map_err(|error| clean(&error.to_string()))?;
    entries.sort_by_key(|entry| !entry.mine);
    let mut places = Vec::new();
    for entry in entries {
        match fleets::read(api, &entry.id, None, seen.get(&entry.id).copied().unwrap_or(0)).await {
            Ok(list) => places.extend(places_in(&list.fleet, &me, now())),
            Err(error) if entry.mine => return Err(clean(&error.to_string())),
            // Somebody else's doesn't keep them from using their own.
            Err(_) => {}
        }
    }
    Ok(places)
}

fn places_in(fleet: &fleet::Fleet, me: &str, now: i64) -> Vec<Place> {
    let path = |id: &str| {
        let mut names: Vec<_> = fleet.upwards(id).map(|(_, inner)| clean(&inner.name)).collect();
        names.reverse();
        names.join(" / ")
    };
    let may_add = |id: &&String| fleet.permissions(me, &fleet::Place::Fleet((*id).clone()), now.max(fleet.time)).has(may::MACHINES_ADD);
    let place = |id: &String| Place { fleet: fleet.id.clone(), into: id.clone(), name: path(id) };
    let mut places: Vec<_> = fleet.fleets.keys().filter(may_add).map(place).collect();
    places.sort_by_cached_key(|place| (place.into != fleet.id, place.name.to_lowercase()));
    places
}

/// By its whole path, or its own name if no other has it.
fn find(places: Vec<Place>, wanted: &str) -> Result<Place, String> {
    let tidy = |text: &str| text.split('/').map(str::trim).collect::<Vec<_>>().join(" / ").to_lowercase();
    let wanted = tidy(wanted);
    let last = |place: &Place| tidy(&place.name).rsplit(" / ").next() == Some(&wanted);
    let named: Vec<_> = places.iter().filter(|place| tidy(&place.name) == wanted).collect();
    let named = if named.is_empty() { places.iter().filter(|place| last(place)).collect() } else { named };
    if let [one] = named[..] {
        return Ok(one.clone());
    }
    let all: String = places.iter().map(|place| format!("\n  {}", place.name)).collect();
    Err(match (named.is_empty(), all.is_empty()) {
        (_, true) => "you can't add machines to any fleet but your own: leave out --into".into(),
        (true, _) => format!("there's no such fleet that you may add machines to. Those are:{all}"),
        (false, _) => format!("several fleets are called that. Say which by its whole name:{all}"),
    })
}

/// A new code that the relay knows of.
struct New {
    hash: String,
    kept: kept::Code,
    /// Unix seconds.
    expires_at: i64,
    pin: Option<String>,
}

/// Without a place, for this account's own fleet, which is made if there's none.
async fn make(api: &Api, identity: &Identity, email: &str, place: Option<&Place>, seen: &Seen) -> Result<New, No> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Answer {
        expires_at: i64,
        relay_pin: Option<String>,
    }
    let list = list(api, identity, email, place.map(|place| place.fleet.as_str()), seen).await?;
    let into = place.map_or_else(|| list.fleet.id.clone(), |place| place.into.clone());
    let code = Code::generate();
    let answer: Answer = fleets::register(api, &list, &into, &code).await?;
    let kept = kept::Code { code: code.to_string(), fleet: list.fleet.id, into, made: now() };
    Ok(New { hash: code.hash(), kept, expires_at: answer.expires_at, pin: answer.relay_pin })
}

/// That fleet's, or else this account's own.
async fn list(api: &Api, identity: &Identity, email: &str, fleet: Option<&str>, seen: &Seen) -> Result<List, FleetError> {
    let newest = |id: &str| seen.get(id).copied().unwrap_or(0);
    if let Some(fleet) = fleet {
        return fleets::read(api, fleet, None, newest(fleet)).await;
    }
    let list = fleets::own(api, identity, email, now()).await?;
    if list.fleet.number < newest(&list.fleet.id) { Err(FleetError::Older) } else { Ok(list) }
}

/// What the codes made here say of a machine that isn't in a fleet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Check {
    /// It used one, and proves its key with it.
    Matches,
    /// It used one, and doesn't.
    Mismatch,
    /// It used none of them.
    Unknown,
}

pub fn check(machine: &Machine, code: Option<&kept::Code>) -> Check {
    let (Some(code), Some(key), Some(binding)) = (code, &machine.public_key, &machine.enroll_binding) else {
        return Check::Unknown;
    };
    if Code::parse(&code.code).was_used_by(key, binding) { Check::Matches } else { Check::Mismatch }
}

/// What to do with a machine that isn't in a fleet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Doing {
    /// It used a code made here.
    ByCode,
    /// They compared this key's fingerprint (base64): no other will do.
    ByKey(String),
    Remove,
}

/// What came of it, in words.
pub async fn do_it(api: &Api, identity: &Identity, email: &str, machine: &Machine, code: Option<&kept::Code>, doing: &Doing, seen: &Seen) -> Result<String, No> {
    let name = clean(&machine.name);
    let made = match doing {
        Doing::Remove => {
            api.submit(Method::DELETE, &format!("/api/machines/{}", machine.id), &json!({})).await?;
            return Ok(format!("{name} was removed."));
        }
        Doing::ByCode => {
            let code = code.ok_or_else(|| No::because("the code it used isn't here any more"))?;
            let mut list = list(api, identity, email, Some(&code.fleet), seen).await?;
            fleets::add_machine(api, identity, &mut list, now(), machine, &Code::parse(&code.code), &code.into).await?
        }
        Doing::ByKey(key) => {
            // It takes nobody else's than the one its code was for.
            let mut list = list(api, identity, email, machine.enroll_fleet.as_deref(), seen).await?;
            let into = list.fleet.id.clone();
            let fields = [("id", machine.id.as_str()), ("key", key), ("into", &into)];
            fleets::change(api, identity, &mut list, now(), "add-machine", &fields).await?
        }
    };
    Ok(match made {
        Made::Now => format!("{name} is in the fleet, and can be used."),
        Made::Proposed => format!("{name} can be used once a second person agrees to it: they can with `hawk proposals`, or under Fleets in the dashboard."),
    })
}

/// What's asked before a machine is added from its page.
pub fn panel(machine: &Machine, check: Check) -> Result<Panel, String> {
    let name = clean(&machine.name);
    let (title, lines, doing) = match check {
        Check::Mismatch => return Err(MISMATCH.into()),
        Check::Matches => {
            let lines = vec!["It connected with a code you made here, and its key matches.".into()];
            (format!("Add {name}?"), lines, Doing::ByCode)
        }
        Check::Unknown => {
            let key = machine.public_key.clone().ok_or("It told no key: install it again, with a new code.")?;
            let bytes = from_base64(&key).map_err(|_| "Its key is broken: install it again, with a new code.")?;
            let lines = vec![
                "Its code wasn't made here, so check its key yourself. It's this one:".into(),
                String::new(),
                format!("  {}", fingerprint(&bytes)),
                String::new(),
                "On the machine, it's what this says on Linux: sudo hawk-agent fingerprint".into(),
                "On Windows, it's the line \"machine key fingerprint\" in C:\\ProgramData\\HawkAgent\\hawk-agent.log".into(),
                String::new(),
                "If they differ, it isn't your machine: don't add it.".into(),
            ];
            (format!("Are the fingerprints the same? Then {name} is added."), lines, Doing::ByKey(key))
        }
    };
    Ok(Panel::Sure { title, lines, change: Change::Machine(doing) })
}

pub fn remove_panel(machine: &Machine) -> Panel {
    let lines = vec!["It can't be used yet, and would need a new code to come back. Hawk stays installed on it.".into()];
    Panel::Sure { title: format!("Remove {}?", clean(&machine.name)), lines, change: Change::Machine(Doing::Remove) }
}

/// As hawk-setup takes it.
fn host(relay: &str) -> &str {
    relay.trim_start_matches("https://").trim_start_matches("http://")
}

fn command(program: &str, relay: &str, new: &New, profile: &Profile) -> String {
    let pin = new.pin.as_ref().map_or_else(String::new, |pin| format!(" --pin {}", clean(pin)));
    let what = if profile.name == PROFILES[0].name { String::new() } else { format!(" --profile {}", profile.name) };
    format!("{program} --relay {}{pin} --code {}{what}", host(relay), new.kept.code)
}

/// What those who run the relay are shown of it, as dashboard/src/joining.ts
/// has it.
fn operators(sees: OperatorsSee) -> String {
    let shown = [(sees.machines, "its name, and when it's online"), (sees.actions, "what's done on it: who, when and from where")];
    let shown: Vec<_> = shown.iter().filter(|(shown, _)| *shown).map(|(_, what)| *what).collect();
    let shown = if shown.is_empty() { "aren't shown its name or what's done on it, but could find out".into() } else { format!("see {}", shown.join("; ")) };
    format!("Those who run this relay {shown}. They can't see its screen, its files or what you type.")
}

/// Written for this user alone: whoever has it can add a machine.
fn save(name: &str, text: &str) -> Result<(), String> {
    let file = std::fs::File::options().write(true).create(true).truncate(true).mode(0o600).open(name);
    file.and_then(|mut file| file.write_all(text.as_bytes())).map_err(|error| format!("{name}: {error}"))
}

/// Again after a fresh code, if it wants one and there's somebody to ask.
async fn confirmed<T>(api: &Arc<Api>, mut what: impl AsyncFnMut() -> Result<T, No>) -> Result<T, String> {
    loop {
        match what().await {
            Ok(done) => return Ok(done),
            Err(no) if no.code && run::confirm(Arc::clone(api)).await => {}
            Err(no) => return Err(no.why),
        }
    }
}

pub async fn run(link: &mut Link, wanted: Wanted) -> Result<ExitCode, String> {
    link.ready().await?;
    let place = match &wanted.into {
        Some(name) => Some(find(places(&link.api, &link.identity, &link.seen).await?, name)?),
        None => None,
    };
    add(link, place, wanted.profile, wanted.setup_file).await.map(|()| ExitCode::SUCCESS)
}

/// Makes a code, says what to do with it, and adds the machine that comes.
pub async fn add(link: &mut Link, place: Option<Place>, profile: &Profile, setup_file: bool) -> Result<(), String> {
    #[derive(Default, Deserialize)]
    struct Recommended {
        settings: Said,
    }
    let api = Arc::clone(&link.api);
    let new = confirmed(&api, async || make(&api, &link.identity, &link.email, place.as_ref(), &link.seen).await).await?;
    // First: a machine that uses it is checked against it, whenever that is.
    link.code_made(&new.hash, new.kept.clone());
    let into = place.as_ref().map_or_else(String::new, |place| format!(" to {}", place.name));
    eprintln!("A code for one machine{into}, good for an hour.\n{}: {}\n", profile.label, profile.about);
    if setup_file {
        let said: Recommended = api.get("/api/recommended").await.unwrap_or_default();
        let settings = profile.own(&stricter(&said.settings));
        let relay = host(&link.relay);
        let file = Contents::new(relay.to_owned(), new.pin.clone(), new.kept.code.clone(), new.expires_at, settings);
        let safe: String = relay.chars().map(|one| if one.is_ascii_alphanumeric() || ".-".contains(one) { one } else { '-' }).collect();
        let name = format!("hawk-setup-{safe}.json");
        save(&name, &file.text())?;
        eprintln!("On a PC, put {name} from this folder beside hawk-setup.exe, and run that.");
        eprintln!("Whoever has the file can add a machine in your place until the code is used or over.\n");
    }
    eprintln!("On a PC, as an administrator, in the folder with hawk-setup.exe:\n");
    crate::print(&format!("{}\n", command("hawk-setup install agent", &link.relay, &new, profile)));
    eprintln!("\nOn Linux, in the folder with hawk-agent:\n");
    crate::print(&format!("{}\n", command("sudo ./hawk-agent install", &link.relay, &new, profile)));
    if let Ok(joining) = api.joining().await {
        eprintln!("\n{}", operators(joining.operators));
    }
    eprintln!("\nWaiting for it. Ctrl+C stops waiting, and the code still works.");

    let mut interrupted = signal(SignalKind::interrupt()).map_err(|error| error.to_string())?;
    let left = u64::try_from(new.expires_at - now()).unwrap_or(HOUR).min(HOUR);
    let over = tokio::time::sleep(Duration::from_secs(left));
    tokio::pin!(over);
    let machine = loop {
        let used = |machine: &&Machine| machine.fleet.is_none() && machine.enroll_code_hash.as_ref() == Some(&new.hash);
        if let Some(machine) = link.machines.iter().find(used) {
            break machine.clone();
        }
        tokio::select! {
            heard = link.next() => if let Heard::Over(reason) = heard {
                return Err(reason);
            },
            _ = interrupted.recv() => {
                eprintln!("\nOnce it's installed, run `hawk`: it checks the machine's key and adds it.");
                return Ok(());
            }
            () = &mut over => return Err("nothing used the code in time, and it's over: make another".into()),
        }
    };
    if check(&machine, Some(&new.kept)) != Check::Matches {
        return Err(MISMATCH.into());
    }
    eprintln!("{} connected, and its key matches the code.", clean(&machine.name));
    let adding = async || do_it(&api, &link.identity, &link.email, &machine, Some(&new.kept), &Doing::ByCode, &link.seen).await;
    let done = confirmed(&api, adding).await.map_err(|why| format!("it isn't added yet: {why}. Run `hawk` to do that"))?;
    link.code_done(&new.hash);
    eprintln!("{done}");
    Ok(())
}

/// Where a new machine goes and what it's for, in the full window.
#[derive(Default)]
pub struct Choose {
    places: Option<Result<Vec<Place>, String>>,
    place: Option<usize>,
    at: TableState,
}

impl Choose {
    pub fn loaded(&mut self, places: Result<Vec<Place>, String>) {
        self.places = Some(places);
    }

    /// Those to choose from, until one is, if there's more than one.
    fn open_places(&self) -> Option<&[Place]> {
        let places = self.places.as_ref()?.as_deref().ok()?;
        (self.place.is_none() && places.len() > 1).then_some(places)
    }

    fn len(&self) -> usize {
        self.open_places().map_or(PROFILES.len(), <[Place]>::len)
    }

    /// None while it goes on.
    pub fn key(&mut self, key: KeyCode) -> Option<Effect> {
        if let Some(by) = steps(key) {
            let len = self.len();
            step(&mut self.at, len, by);
            return None;
        }
        let at = self.at.selected().unwrap_or(0);
        match key {
            KeyCode::Esc if self.place.take().is_none() => return Some(Effect::None),
            KeyCode::Esc => self.at = TableState::default(),
            KeyCode::Enter if self.open_places().is_some() => (self.place, self.at) = (Some(at), TableState::default()),
            KeyCode::Enter | KeyCode::Char('f') if self.open_places().is_none() => {
                let places = self.places.as_ref()?.as_ref().ok()?;
                let place = places.get(self.place.unwrap_or(0)).cloned();
                return Some(Effect::Add { place, profile: PROFILES[at].name, setup_file: key != KeyCode::Enter });
            }
            _ => {}
        }
        None
    }

    pub fn draw(&mut self, frame: &mut Frame, area: Rect) {
        let [title, list, below] = Layout::vertical([Constraint::Length(2), Constraint::Min(0), Constraint::Length(4)]).areas(area);
        let said = match &self.places {
            None => Some(Line::raw("Looking for your fleets…")),
            Some(Err(why)) => Some(Line::styled(format!("Your fleets can't be read: {why}"), WARN)),
            Some(Ok(_)) => None,
        };
        if let Some(said) = said {
            return frame.render_widget(Paragraph::new(said).wrap(Wrap { trim: true }), area);
        }
        if self.at.selected().is_none() {
            self.at.select(Some(0));
        }
        let (asks, names, about) = if let Some(places) = self.open_places() {
            let names: Vec<_> = places.iter().map(|place| place.name.as_str()).collect();
            ("Which fleet does the new machine go in?", names, vec![Line::raw("Those who may use that fleet's machines can use this one too.")])
        } else {
            let about = PROFILES.get(self.at.selected().unwrap_or(0)).map_or("", |one| one.about);
            let rest = "That's what it allows from the start. Someone at the machine can change all of it.";
            ("What is the new machine for?", PROFILES.iter().map(|one| one.label).collect(), vec![Line::raw(about), Line::styled(rest, DIM)])
        };
        frame.render_widget(Line::styled(asks, BOLD), title);
        let rows: Vec<_> = names.into_iter().map(|name| Row::new([name.to_owned()])).collect();
        let table = Table::new(rows, [Constraint::Fill(1)]).row_highlight_style(Style::new().add_modifier(Modifier::REVERSED));
        frame.render_stateful_widget(table, list, &mut self.at);
        frame.render_widget(Paragraph::new(about).wrap(Wrap { trim: true }), below);
    }

    pub fn hints(&self) -> Line<'static> {
        match &self.places {
            Some(Ok(_)) if self.open_places().is_some() => hints(&[("Enter", "choose"), ("Esc", "back")]),
            Some(Ok(_)) => hints(&[("Enter", "make a code"), ("f", "and save a setup file for a PC"), ("Esc", "back")]),
            _ => hints(&[("Esc", "back")]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machines::tests::machine;

    fn new(pin: Option<&str>) -> New {
        let kept = kept::Code { code: "AAAAA-BBBBB".into(), fleet: "f".into(), into: "f".into(), made: 0 };
        New { hash: "h".into(), kept, expires_at: 0, pin: pin.map(str::to_owned) }
    }

    fn place(name: &str) -> Place {
        Place { fleet: "f".into(), into: name.into(), name: name.into() }
    }

    #[test]
    fn what_to_type_on_the_machine() {
        let typed = |relay, pin, profile: usize| command("hawk-setup install agent", relay, &new(pin), &PROFILES[profile]);
        assert_eq!(typed("https://relay.example.com", None, 0), "hawk-setup install agent --relay relay.example.com --code AAAAA-BBBBB");
        assert_eq!(
            typed("http://localhost:8080", Some("pin="), 2),
            "hawk-setup install agent --relay localhost:8080 --pin pin= --code AAAAA-BBBBB --profile server"
        );
        assert!(operators(OperatorsSee { machines: true, actions: false }).contains("see its name"));
        assert!(operators(OperatorsSee { machines: false, actions: false }).contains("could find out"));
    }

    #[test]
    fn where_it_goes() {
        let me = Identity::generate();
        let key = to_base64(me.public_key());
        let mut all = vec![me.sign(fleet::create("top", &key, "me@example.com", "Company", 0))];
        let mut add = |kind: &str, fields: &[(&str, &str)]| {
            let fleet = fleet::Fleet::read(&all).0.unwrap();
            all.push(me.sign(fleet.next(&key, 1, kind, fields)));
        };
        add("add-fleet", &[("id", "a"), ("name", "Paris"), ("parent", "top")]);
        add("add-fleet", &[("id", "b"), ("name", "Lab"), ("parent", "a")]);
        add("add-fleet", &[("id", "c"), ("name", "Lab"), ("parent", "top")]);
        let fleet = fleet::Fleet::read(&all).0.unwrap();
        let places = places_in(&fleet, &key, 2);
        let names: Vec<_> = places.iter().map(|place| place.name.as_str()).collect();
        assert_eq!(names, ["Company", "Company / Lab", "Company / Paris", "Company / Paris / Lab"]);
        assert!(places_in(&fleet, "somebody", 2).is_empty());
        let found = |name| find(places.clone(), name).map(|place| place.into);
        assert_eq!(found("paris"), Ok("a".into()));
        assert_eq!(found("company/paris/lab"), Ok("b".into()));
        assert_eq!(found("Company"), Ok("top".into()));
        assert!(found("lab").unwrap_err().contains("whole name:\n  Company\n"));
        assert!(found("rome").unwrap_err().contains("no such fleet"));
        assert!(find(Vec::new(), "x").unwrap_err().contains("leave out --into"));
    }

    #[test]
    fn only_the_machine_that_had_the_code() {
        let (code, key) = (Code::generate(), Identity::generate());
        let kept = kept::Code { code: code.to_string(), ..new(None).kept };
        let mut pc = machine("PC", true);
        pc.fleet = None;
        assert_eq!(check(&pc, Some(&kept)), Check::Unknown);
        assert!(panel(&pc, Check::Unknown).is_err());
        pc.public_key = Some(to_base64(key.public_key()));
        pc.enroll_binding = Some(code.machine_binding(key.public_key()));
        assert_eq!((check(&pc, Some(&kept)), check(&pc, None)), (Check::Matches, Check::Unknown));
        pc.public_key = Some(to_base64(Identity::generate().public_key()));
        assert_eq!(check(&pc, Some(&kept)), Check::Mismatch);
        assert!(panel(&pc, Check::Mismatch).is_err_and(|why| why.contains("Don't trust it")));
        // It's the key that was shown that's added.
        let Ok(Panel::Sure { lines, change, .. }) = panel(&pc, Check::Unknown) else { panic!("it doesn't ask") };
        let shown = pc.public_key.unwrap();
        assert!(lines.contains(&format!("  {}", fingerprint(&from_base64(&shown).unwrap()))));
        assert_eq!(change, Change::Machine(Doing::ByKey(shown)));
    }

    #[test]
    fn choosing_where_and_what_for() {
        let add = |place, profile, setup_file| Some(Effect::Add { place, profile, setup_file });
        let mut choose = Choose::default();
        assert_eq!(choose.key(KeyCode::Enter), None);
        choose.loaded(Ok(vec![place("A")]));
        choose.key(KeyCode::Down);
        assert_eq!(choose.key(KeyCode::Enter), add(Some(place("A")), "personal", false));
        // Without a fleet yet, their own is made.
        choose.loaded(Ok(Vec::new()));
        assert_eq!(choose.key(KeyCode::Char('f')), add(None, "personal", true));
        let mut choose = Choose::default();
        choose.loaded(Ok(vec![place("A"), place("B")]));
        choose.key(KeyCode::Down);
        assert_eq!(choose.key(KeyCode::Char('f')), None);
        assert_eq!(choose.key(KeyCode::Enter), None);
        for (width, height) in [(1, 1), (30, 4), (200, 50)] {
            let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
            terminal.draw(|frame| choose.draw(frame, frame.area())).unwrap();
        }
        assert_eq!(choose.key(KeyCode::Enter), add(Some(place("B")), "recommended", false));
        assert_eq!(choose.key(KeyCode::Esc), None);
        assert_eq!(choose.key(KeyCode::Esc), Some(Effect::None));
    }
}
