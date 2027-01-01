//! The fleets on one screen: the large changes that wait for a second person,
//! each fleet with its machines, and the groups with who is in them. What a
//! change is, and whether it may be made, is in groups.rs and fleet.rs.

use std::time::{Duration, Instant};

use hawk_client::fleet::{Fleet, Group, Kind, Member, Permissions, Place, Refused};
use hawk_client::fleets::{List, new_id};
use hawk_client::may;
use hawk_client::protocol::Machine;
use hawk_client::recommended::Said;
use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Row, TableState, Wrap};

use crate::fleet;
use crate::hand_over;
use crate::fleet_forms::{Next, RuleForm, SettingsForm};
use crate::form::{Clock, Did, Picker, Typed, When, email, first, head, heading, is_back, is_enter, one};
use crate::groups::{self, All, Answer, Ask, Covers, Draft, Who, can, covers_text, may_make, name_of, people_count, put_fields, top_name};
use crate::machines::clean;
use crate::own::{self, OwnForm};
use crate::settings;
use crate::setup_files::{self, FileForm};
use crate::sharing::{No, another_key, print_of};
use crate::times;
use crate::ui::{BOLD, DIM, KEY, Search, WARN, draw_titled, hints, step, steps};

/// Others change them too.
const AGAIN: Duration = Duration::from_secs(30);

/// What to ask the relay, after a fresh code if it wants one.
pub struct Want {
    pub ask: Ask,
    pub code: Option<String>,
}

/// What a line is about. A fleet is the id of its top one.
#[derive(Debug, Clone, PartialEq)]
enum On {
    Proposal(String, u64),
    Fleet(String, String),
    Group(String, String),
    New(String),
    Machine(String),
    Settings,
    Rule,
    /// Who reaches it from above.
    Own,
    Owner,
    /// A setup file, by its key's id.
    File(String),
    NewFile,
    /// A top one that's offered to this account.
    Offered(String),
    NewInside,
    RenameFleet,
    RemoveFleet,
    Person(String),
    Put,
    Change,
    Remove,
}

/// What's open.
#[derive(Debug, Clone, Default, PartialEq)]
enum At {
    #[default]
    Everything,
    /// One of those in the top one `fleet`, or that itself.
    Fleet {
        fleet: String,
        id: String,
    },
    Group {
        fleet: String,
        id: String,
    },
}

enum Step {
    Lines,
    Name(Typed),
    Covers { at: usize, scroll: TableState, search: Search },
    May(Picker),
}

/// A group that's made or changed.
struct GroupForm {
    fleet: String,
    id: String,
    /// What it was. None for a new one.
    before: Option<Draft>,
    draft: Draft,
    at: usize,
    step: Step,
    sent: bool,
}

/// For how long somebody is in a group.
struct PutForm {
    fleet: String,
    group: String,
    who: Who,
    when: When,
    at: usize,
    clock: Option<Clock>,
    sent: bool,
}

/// What a name is typed for.
enum Naming {
    /// By its id; so is this.
    Fleet(String),
    Inside(String),
    Machine(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Item {
    Own,
    Move,
    Rename,
    Remove,
}

/// Instead of the list, or what's open.
enum Over {
    /// Of the top one `fleet`.
    Name { fleet: String, of: Naming, typed: Typed },
    Machine { fleet: String, id: String, at: TableState },
    Move { fleet: String, id: String, at: TableState },
    Settings(Box<SettingsForm>),
    Rule(Box<RuleForm>),
    Own(Box<OwnForm>),
    File(Box<FileForm>),
    /// To whom, then whether they stay.
    NewOwner { fleet: String, typed: Typed },
    Stays { fleet: String, email: String, at: TableState },
    Offered { fleet: String },
    /// What came of it, where that's more than a line.
    Told(String),
    Who(Typed),
    Put(Box<PutForm>),
    Group(Box<GroupForm>),
    Proposal { fleet: String, number: u64 },
    Sure { title: String, lines: Vec<String>, ask: Ask },
    Code { ask: Ask, typed: Typed, sent: bool },
}

#[derive(Default)]
pub struct Fleets {
    all: Option<All>,
    /// Why the relay didn't say.
    unread: Option<String>,
    asked: Option<Instant>,
    wants: Vec<Want>,
    at: At,
    line: usize,
    /// What's behind that, each with the line it was on.
    behind: Vec<(At, usize)>,
    /// The machine whose page it was opened from, until the lists are there.
    machine: Option<String>,
    /// What the relay recommends, once asked.
    recommended: Option<Said>,
    asked_recommended: bool,
    scroll: TableState,
    over: Option<Over>,
    /// Esc from the machine it was opened for.
    left: bool,
    /// How the last thing went, until the next key.
    pub note: Option<String>,
}

type Lines = Vec<(Option<On>, [String; 3])>;

fn title(text: impl Into<String>) -> (Option<On>, [String; 3]) {
    (None, [text.into(), String::new(), String::new()])
}

fn line(on: On, cells: [String; 3]) -> (Option<On>, [String; 3]) {
    (Some(on), cells)
}

/// Whether it can't be done, or not by one person.
pub fn verdict(fleet: &Fleet, me: &str, kind: &str, fields: &[(&'static str, String)]) -> Option<&'static str> {
    match may_make(fleet, me, kind, fields) {
        Ok(()) => None,
        Err(Refused::SecondPerson) => Some("It's only proposed: a second person has to agree to it."),
        Err(Refused::NotAllowed) => Some("You can't: nobody gives more than they have, where they have it, nor for longer."),
        Err(_) => Some("That can't be done any more: it's changed meanwhile."),
    }
}

/// What someone may do in all of these.
fn most(fleet: &Fleet, me: &str, covers: &Covers) -> Permissions {
    let now = crate::now().max(fleet.time);
    covers.iter().fold(Permissions::everything(), |all, place| all.and(&fleet.permissions(me, place, now)))
}

/// A place a group can cover.
struct Spot {
    place: Place,
    name: String,
    depth: usize,
    hint: String,
    ticked: bool,
    /// In a fleet that's ticked: it goes with that.
    within: bool,
}

/// The fleets, each followed by those inside it, then the machines.
fn spots(fleet: &Fleet, id: &str, covers: &Covers, machines: &[Machine], search: &Search) -> Vec<Spot> {
    let spot = |place: Place, name: String, depth, hint| {
        let ticked = covers.contains(&place);
        let within = !ticked && fleet.reaches(id, covers, &place);
        Spot { place, name, depth, hint, ticked, within }
    };
    let fleets = groups::tree(fleet).into_iter().map(|(id, name, depth, count)| {
        spot(Place::Fleet(id), name, depth, groups::counted(count, "machine", "machines"))
    });
    let mut single: Vec<_> = fleet
        .machines
        .iter()
        .map(|(id, machine)| {
            let into = fleet.fleets.get(&machine.fleet).map(|inner| clean(&inner.name)).unwrap_or_default();
            spot(Place::Machine(id.clone()), groups::machine_name(machines, id), 0, format!("in {into}"))
        })
        .collect();
    single.sort_by_key(|spot| (!spot.ticked, spot.name.to_lowercase()));
    fleets.chain(single).filter(|spot| search.text.is_empty() || search.finds(&format!("{} {}", spot.name, spot.hint))).collect()
}

impl GroupForm {
    fn new(fleet: &Fleet, id: &str, group: Option<&Group>) -> Self {
        let before = group.map(Draft::of);
        let draft = before.clone().unwrap_or_else(|| Draft { name: String::new(), covers: Covers::new(), may: crate::permissions::Ticks::new() });
        Self { fleet: fleet.id.clone(), id: id.to_owned(), before, draft, at: 0, step: Step::Lines, sent: false }
    }

    fn save(&mut self, fleet: &Fleet, me: &str) -> Result<Ask, String> {
        if let Some(why) = self.draft.missing() {
            return Err(format!("Not yet: {why}."));
        }
        if self.before.as_ref() == Some(&self.draft) {
            return Err("Nothing in it is different.".into());
        }
        let fields = self.draft.fields(&self.id);
        if !can(may_make(fleet, me, "group", &fields)) {
            return Err(verdict(fleet, me, "group", &fields).unwrap_or_default().into());
        }
        self.sent = true;
        let name = clean(&self.draft.name);
        let done = if self.before.is_some() { format!("{name} is changed.") } else { format!("{name} is made. Open it to put people in it.") };
        Ok(Ask::Change { fleet: fleet.id.clone(), kind: "group", fields, done })
    }

    /// What's to be sent, or what to say.
    fn key(&mut self, key: KeyCode, fleet: &Fleet, me: &str, machines: &[Machine]) -> Result<Option<Ask>, String> {
        match &mut self.step {
            Step::Lines => {
                if let Some(by) = steps(key) {
                    self.at = self.at.saturating_add_signed(by).min(3);
                } else if is_enter(key) && !self.sent {
                    match self.at {
                        0 => self.step = Step::Name(Typed::with(&self.draft.name)),
                        1 => self.step = Step::Covers { at: 0, scroll: TableState::default(), search: Search::default() },
                        // What there is to choose goes by what it covers.
                        2 if self.draft.covers.is_empty() => return Err("Choose what it covers first.".into()),
                        2 => self.step = Step::May(Picker::new(&self.draft.may, groups::where_of(&self.draft))),
                        _ => return self.save(fleet, me).map(Some),
                    }
                }
            }
            Step::Name(typed) => {
                if key == KeyCode::Esc {
                    self.step = Step::Lines;
                } else if let Some(name) = typed.key(key) {
                    if let Some(why) = groups::name_problem(&name) {
                        typed.why = Some(why.into());
                    } else {
                        self.draft.name = name;
                        self.step = Step::Lines;
                    }
                }
            }
            Step::Covers { at, search, .. } => {
                if search.takes(key) {
                    *at = 0;
                    return Ok(None);
                }
                let spots = spots(fleet, &self.id, &self.draft.covers, machines, search);
                if let Some(by) = steps(key) {
                    *at = at.saturating_add_signed(by).min(spots.len().saturating_sub(1));
                } else if is_back(key) {
                    self.step = Step::Lines;
                } else if let (true, Some(spot)) = (is_enter(key), spots.get(*at)) {
                    if spot.within {
                        return Err("It goes with the fleet it's in, which is ticked.".into());
                    }
                    if !spot.ticked && !groups::holds(fleet, me, &spot.place, may::GROUPS) {
                        return Err("You may not change groups there.".into());
                    }
                    if !self.draft.covers.remove(&spot.place) {
                        self.draft.covers.insert(spot.place.clone());
                    }
                }
            }
            Step::May(picker) => match picker.key(key, groups::where_of(&self.draft), &most(fleet, me, &self.draft.covers)) {
                Did::Stay => {}
                Did::Say(why) => return Err(why.into()),
                Did::Done => {
                    self.draft.may = std::mem::take(&mut picker.may);
                    self.step = Step::Lines;
                }
            },
        }
        Ok(None)
    }

    fn draw(&mut self, frame: &mut Frame, area: Rect, fleet: &Fleet, me: &str, machines: &[Machine]) {
        let [list, _, below] = Layout::vertical([Constraint::Min(0), Constraint::Length(1), Constraint::Length(5)]).areas(area);
        match &mut self.step {
            Step::Name(typed) => return typed.draw(frame, area, "What it's called", "Like Paris technicians."),
            Step::May(picker) => return picker.draw(frame, area, groups::where_of(&self.draft), &most(fleet, me, &self.draft.covers)),
            Step::Covers { at, scroll, search } => {
                let spots = spots(fleet, &self.id, &self.draft.covers, machines, search);
                *at = (*at).min(spots.len().saturating_sub(1));
                let mut rows = vec![head("What it covers")];
                rows.extend(spots.iter().map(|spot| {
                    let tick = if spot.ticked || spot.within { "x" } else { " " };
                    let fixed = spot.within || !spot.ticked && !groups::holds(fleet, me, &spot.place, may::GROUPS);
                    let name = format!("  {}[{tick}] {}", "  ".repeat(spot.depth), spot.name);
                    (true, Row::new([Line::raw(name), Line::styled(spot.hint.clone(), DIM)]).style(if fixed { DIM } else { Style::new() }))
                }));
                draw_titled(frame, list, rows, &[Constraint::Fill(3), Constraint::Fill(2)], *at, scroll);
                let about = "A fleet comes with everything inside it, whatever is added later included.";
                return frame.render_widget(Paragraph::new(Line::styled(about, DIM)).wrap(Wrap { trim: true }), below);
            }
            Step::Lines => {}
        }
        let unset = |text: String| if text.is_empty() { "…".into() } else { text };
        let send = match (self.sent, self.before.is_some()) {
            (true, _) => "Signing…",
            (false, true) => "Save",
            (false, false) => "Make it",
        };
        let may = if self.draft.may.is_empty() { String::new() } else { groups::may_text(&self.draft) };
        let lines = [
            ("Name", unset(clean(&self.draft.name))),
            ("What it covers", unset(covers_text(fleet, &self.draft.covers, machines))),
            ("What they may do", unset(may)),
            (send, String::new()),
        ];
        let named = self.before.as_ref().map_or_else(|| format!("A new group in {}", top_name(fleet)), |before| clean(&before.name));
        let list = heading(frame, list, named);
        let rows = lines.into_iter().map(|(label, value)| (true, Row::new([format!("  {label}"), value]))).collect();
        draw_titled(frame, list, rows, &[Constraint::Length(20), Constraint::Fill(1)], self.at, &mut TableState::default());
        let mut about = Vec::new();
        if let Some(why) = self.draft.missing() {
            about.push(Line::styled(format!("Not yet: {why}."), DIM));
        } else if self.before.as_ref() != Some(&self.draft) {
            about.push(Line::raw(groups::said_of(fleet, &self.id, &self.draft)));
            let why = verdict(fleet, me, "group", &self.draft.fields(&self.id));
            about.extend(why.map(|why| Line::styled(why, WARN)));
        }
        about.extend(except(fleet, &self.id, &self.draft.covers, machines));
        frame.render_widget(Paragraph::new(about).wrap(Wrap { trim: true }), below);
    }

    fn hints(&self) -> Line<'_> {
        match &self.step {
            Step::Lines => hints(&[("Enter", "choose"), ("Esc", "back")]),
            Step::Name(_) => hints(&[("Enter", "done"), ("Esc", "cancel")]),
            Step::Covers { search, .. } => search.line().unwrap_or_else(|| hints(&[("Space", "tick"), ("/", "search"), ("Esc", "done")])),
            Step::May(picker) => picker.hints(),
        }
    }
}

/// Where it doesn't get to, though that's in what it covers.
fn except(fleet: &Fleet, id: &str, covers: &Covers, machines: &[Machine]) -> Option<Line<'static>> {
    let out = groups::kept_out(fleet, id, covers, machines);
    let text = match &out[..] {
        [] => return None,
        [one] => format!("It doesn't reach {one}, with only permissions of its own."),
        [one, two] => format!("It doesn't reach {one} and {two}, with only permissions of their own."),
        all => format!("It doesn't reach {} places in there, with only permissions of their own.", all.len()),
    };
    Some(Line::styled(text, DIM))
}

impl PutForm {
    fn is_in(&self) -> bool {
        matches!(self.who, Who::In { .. })
    }

    fn address(&self) -> String {
        match &self.who {
            Who::Email(address) | Who::In { address, .. } => clean(address),
        }
    }

    /// Whose key it is doesn't matter yet: the owner is in no group.
    fn fields(&self, fleet: &Fleet, limits: (Option<i64>, Option<i64>)) -> Vec<(&'static str, String)> {
        let key = if let Who::In { key, .. } = &self.who { key } else { &fleet.owner };
        put_fields(&self.group, key, "-", limits.0, limits.1)
    }

    fn key(&mut self, key: KeyCode, fleet: &Fleet, me: &str, now: i64) -> Result<Option<Ask>, String> {
        if let Some(clock) = &mut self.clock {
            if clock.key(key, &mut self.when, now) {
                self.clock = None;
            }
            return Ok(None);
        }
        if let Some(by) = steps(key) {
            self.at = self.at.saturating_add_signed(by).min(if self.is_in() { 3 } else { 2 });
        } else if is_enter(key) && !self.sent {
            match self.at {
                0 => self.clock = Some(Clock::Lasts(first())),
                1 => self.clock = Some(Clock::Starts(first())),
                2 => {
                    let limits = self.when.limits(now).map_err(|why| format!("Not yet: {why}."))?;
                    let fields = self.fields(fleet, limits);
                    if !can(may_make(fleet, me, "put", &fields)) {
                        return Err(verdict(fleet, me, "put", &fields).unwrap_or_default().into());
                    }
                    self.sent = true;
                    let (from, until) = limits;
                    let (fleet, group, who) = (self.fleet.clone(), self.group.clone(), self.who.clone());
                    return Ok(Some(Ask::Put { fleet, group, who, from, until, trust: None }));
                }
                _ => {
                    let Some((group, (key, member))) = fleet.groups.get(&self.group).and_then(|group| Some((group, self.member(group)?))) else {
                        return Err("They aren't in it any more.".into());
                    };
                    self.sent = true;
                    return Ok(Some(groups::take(fleet, &self.group, group, key, member)));
                }
            }
        }
        Ok(None)
    }

    fn member<'a>(&self, group: &'a Group) -> Option<(&'a String, &'a Member)> {
        let Who::In { key, .. } = &self.who else { return None };
        group.people.get_key_value(key)
    }

    fn draw(&self, frame: &mut Frame, area: Rect, fleet: &Fleet, group: &Group, me: &str, now: i64) {
        if let Some(clock) = &self.clock {
            return clock.draw(frame, area);
        }
        let [list, _, below] = Layout::vertical([Constraint::Min(0), Constraint::Length(1), Constraint::Length(5)]).areas(area);
        let send = match (self.sent, self.is_in()) {
            (true, _) => "Signing…",
            (false, true) => "Save",
            (false, false) => "Put them in it",
        };
        let mut lines = vec![("For how long", self.when.lasts(now)), ("Starts", self.when.starts(now)), (send, String::new())];
        if self.is_in() {
            lines.push(("Take them out", String::new()));
        }
        let list = heading(frame, list, format!("{} in {}", self.address(), name_of(group)));
        let rows = lines.into_iter().map(|(label, value)| (true, Row::new([format!("  {label}"), value]))).collect();
        draw_titled(frame, list, rows, &[Constraint::Length(20), Constraint::Fill(1)], self.at, &mut TableState::default());
        let about = match self.when.limits(now) {
            _ if self.at == 3 => vec![Line::styled("It counts at once, even if they're connected right now. What others give them stays.", DIM)],
            Err(why) => vec![Line::styled(format!("Not yet: {why}."), WARN)],
            Ok(limits) => {
                let said = groups::said(&self.address(), &group.permissions, groups::machines_of(fleet, &self.group, &group.covers));
                let why = verdict(fleet, me, "put", &self.fields(fleet, limits)).map(|why| Line::styled(why, WARN));
                [Line::raw(said)].into_iter().chain(why).collect()
            }
        };
        frame.render_widget(Paragraph::new(about).wrap(Wrap { trim: true }), below);
    }
}

impl Fleets {
    /// On one machine, to change it.
    pub fn of(machine: String) -> Self {
        Self { machine: Some(machine), ..Self::default() }
    }

    /// Whether to ask the relay what it recommends. Once.
    pub fn wants_recommended(&mut self) -> bool {
        !std::mem::replace(&mut self.asked_recommended, true)
    }

    pub fn recommends(&mut self, said: Said) {
        self.recommended = Some(said);
    }

    /// What to ask the relay now.
    pub fn wants(&mut self) -> Vec<Want> {
        if self.asked.is_none_or(|asked| asked.elapsed() >= AGAIN) {
            self.asked = Some(Instant::now());
            self.wants.push(Want { ask: Ask::Look, code: None });
        }
        std::mem::take(&mut self.wants)
    }

    /// Only what came after them is asked for.
    pub fn known(&self) -> Vec<List> {
        self.all.as_ref().map(|all| all.lists.clone()).unwrap_or_default()
    }

    fn fleet(&self, id: &str) -> Option<&Fleet> {
        self.all.as_ref()?.lists.iter().map(|list| &list.fleet).find(|fleet| fleet.id == id)
    }

    /// The code they typed was wrong, and why.
    pub fn wrong_code(&mut self, why: String) {
        if let Some(Over::Code { typed, sent, .. }) = &mut self.over {
            (*typed, *sent) = (Typed { text: String::new(), why: Some(why) }, false);
        }
    }

    pub fn answered(&mut self, answer: Answer) {
        let Answer { ask, all, done, .. } = answer;
        if let Some(mut all) = all {
            // One that was asked for before a change may come after it.
            for list in &mut all.lists {
                let known = self.all.as_ref().and_then(|all| all.lists.iter().find(|known| known.fleet.id == list.fleet.id));
                if let Some(known) = known.filter(|known| known.fleet.number > list.fleet.number) {
                    *list = known.clone();
                }
            }
            (self.all, self.unread) = (Some(all), None);
        }
        let looked = ask == Ask::Look;
        if !looked {
            match &mut self.over {
                Some(Over::Group(form)) => form.sent = false,
                Some(Over::Put(form)) => form.sent = false,
                Some(Over::Settings(form)) => form.sent = false,
                Some(Over::Rule(form)) => form.sent = false,
                Some(Over::Own(form)) => form.sent = false,
                Some(Over::File(form)) => form.sent = false,
                _ => {}
            }
        }
        match (done, ask) {
            (Ok(_), Ask::Look) => {}
            (Ok(said), Ask::SetupFile(_)) => self.over = Some(Over::Told(said)),
            (Ok(said), _) => (self.over, self.note) = (None, Some(said)),
            (Err(No::Code), ask) => self.over = Some(Over::Code { ask, typed: Typed::default(), sent: false }),
            (Err(No::Key { email, first, now }), ask) => {
                let lines = another_key(&email, &first, &now);
                let ask = ask.trusting(Some(now));
                self.over = Some(Over::Sure { title: "Did they confirm the new key?".into(), lines, ask });
            }
            (Err(No::Because(why)), Ask::Look) => self.unread = Some(why),
            (Err(No::Because(why)), _) => {
                if matches!(self.over, Some(Over::Code { .. })) {
                    self.over = None;
                }
                self.note = Some(format!("Not done: {why}."));
            }
        }
        if let Some(machine) = self.machine.take() {
            let list = self.all.iter().flat_map(|all| &all.lists).map(|list| &list.fleet).find(|fleet| fleet.machines.contains_key(&machine));
            if let Some(fleet) = list {
                self.at = At::Fleet { fleet: fleet.id.clone(), id: fleet.machines[&machine].fleet.clone() };
                self.over = Some(Over::Machine { fleet: fleet.id.clone(), id: machine, at: first() });
            } else if self.all.is_some() {
                self.note = Some("That machine isn't in a fleet of yours.".into());
            } else {
                self.machine = Some(machine);
            }
        }
        self.tidy();
    }

    fn is_there(&self, at: &At) -> bool {
        match at {
            At::Everything => true,
            At::Fleet { fleet, id } => self.fleet(fleet).is_some_and(|fleet| fleet.fleets.contains_key(id)),
            At::Group { fleet, id } => self.fleet(fleet).is_some_and(|fleet| fleet.groups.contains_key(id)),
        }
    }

    /// What's open may be gone meanwhile.
    fn tidy(&mut self) {
        while !self.is_there(&self.at) {
            (self.at, self.line) = self.behind.pop().unwrap_or_default();
            if !matches!(self.over, Some(Over::Sure { .. } | Over::Code { .. })) {
                self.over = None;
            }
        }
    }

    fn goes_to(&mut self, at: At) {
        self.behind.push((std::mem::replace(&mut self.at, at), std::mem::take(&mut self.line)));
    }

    fn everything(all: &All, machines: &[Machine]) -> Lines {
        let mut rows = Lines::new();
        let several = all.lists.len() > 1;
        for fleet in all.lists.iter().map(|list| &list.fleet) {
            let (proposals, shown) = (groups::proposals(fleet, &all.me), groups::groups(fleet, &all.me));
            let may_make = fleet.fleets.keys().any(|id| groups::holds(fleet, &all.me, &Place::Fleet(id.clone()), may::GROUPS));
            let inside = fleet::shown(fleet, &all.me);
            let whose = match (fleet.owner == all.me, several) {
                (false, _) => format!(" of {}", clean(&fleet.owner_address)),
                (true, true) => format!(" in {}", top_name(fleet)),
                (true, false) => String::new(),
            };
            let mut section = |name: &str, lines: Lines| {
                if lines.is_empty() {
                    return;
                }
                if !rows.is_empty() {
                    rows.push(title(""));
                }
                rows.push(title(format!("{name}{whose}")));
                rows.extend(lines);
            };
            if let Some(offer) = hand_over::offer(fleet).filter(|offer| offer.to == all.me) {
                let until = format!("until {}", hand_over::until(offer));
                section("Offered to you", vec![line(On::Offered(fleet.id.clone()), [format!("  {}", top_name(fleet)), until, String::new()])]);
            }
            let waits = proposals.into_iter().map(|(number, one)| {
                let by = if one.by == all.me { "you".into() } else { clean(fleet.address(&one.by).unwrap_or("someone")) };
                let what = format!("  {}", proposal_name(fleet, &one.kind, &one.fields));
                line(On::Proposal(fleet.id.clone(), number), [what, format!("proposed by {by}"), "second person".into()])
            });
            section("Proposed", waits.collect());
            let those = inside.into_iter().map(|(id, name, depth, count)| {
                let set = fleet::settings_of(fleet, &id).iter().count();
                let set = if set == 0 { String::new() } else { groups::counted(set, "setting", "settings") };
                let name = format!("  {}{name}", "  ".repeat(depth));
                line(On::Fleet(fleet.id.clone(), id), [name, groups::counted(count, "machine", "machines"), set])
            });
            section("Fleets", those.collect());
            let mut those: Lines = shown.into_iter().map(|(id, group)| group_line(fleet, id, group, machines)).collect();
            if may_make {
                those.push(line(On::New(fleet.id.clone()), ["  New group…".into(), String::new(), String::new()]));
            }
            section("Groups", those);
        }
        rows
    }

    fn one_fleet(fleet: &Fleet, id: &str, me: &str, machines: &[Machine]) -> Lines {
        let count = groups::tree(fleet).into_iter().find(|(one, ..)| one == id).map_or(0, |(.., count)| count);
        let mut rows = vec![title(format!("{}: {}", fleet::path(fleet, id), groups::counted(count, "machine", "machines")))];
        let place = Place::Fleet(id.to_owned());
        let own = fleet::machines_in(fleet, id, machines);
        if own.is_empty() {
            rows.push(title(if count > 0 { "  No machines of its own; the fleets inside have theirs." } else { "  No machines yet." }));
        }
        rows.extend(own.into_iter().map(|(id, name)| {
            let state = machines.iter().find(|one| one.id == id).map_or("", |one| if one.online { "online" } else { "offline" });
            line(On::Machine(id.to_owned()), [format!("  {name}"), state.into(), String::new()])
        }));
        let action = |on, label: &str, value: String| line(on, [format!("  {label}"), value, String::new()]);
        let set = match fleet::settings_of(fleet, id).iter().count() {
            0 => "none set here".into(),
            set => format!("{set} set here"),
        };
        rows.extend([title(""), title("The fleet"), action(On::Settings, "Settings…", set)]);
        if id == fleet.id && (fleet.second.is_some() || groups::holds(fleet, me, &place, "*")) {
            let rule = fleet.second.map_or_else(|| "one person is enough".into(), |rule| {
                format!("a second person {}", settings::from_text(rule.machines).to_lowercase())
            });
            rows.push(action(On::Rule, "Large changes…", rule));
        }
        let own = own::text(fleet, &place);
        if id != fleet.id && (own.is_some() || own::may_change(fleet, me, &place)) {
            rows.push(action(On::Own, "Who reaches it from above…", own.unwrap_or_else(|| "groups that cover what it's in".into())));
        }
        if id == fleet.id {
            let offer = hand_over::offer(fleet);
            let said = match offer {
                Some(offer) => format!("offered to {}", clean(&offer.address)),
                None if fleet.owner == me => "you".into(),
                None => clean(&fleet.owner_address),
            };
            if fleet.owner == me || offer.is_some() && groups::holds(fleet, me, &place, may::ACCESS_SEE) {
                rows.push(action(On::Owner, "Owner…", said));
            }
        }
        if groups::holds(fleet, me, &place, may::FLEETS_CREATE) {
            rows.push(action(On::NewInside, "New fleet inside…", String::new()));
        }
        if fleet::may_rename(fleet, me, id) {
            rows.push(action(On::RenameFleet, "Rename it…", String::new()));
        }
        if can(may_make(fleet, me, "remove-fleet", &[("id", id.to_owned())])) {
            rows.push(action(On::RemoveFleet, "Remove it…", String::new()));
        }
        if setup_files::may_add(fleet, me, id) {
            rows.extend([title(""), title("Setup files for many machines")]);
            rows.extend(setup_files::of(fleet, id).into_iter().map(|(id, key)| {
                let how = format!("{}, {}", setup_files::added(key), setup_files::state(fleet, key));
                line(On::File(id.to_owned()), [format!("  {}", clean(&key.name)), how, String::new()])
            }));
            rows.push(action(On::NewFile, "New setup file…", String::new()));
        }
        if groups::holds(fleet, me, &place, may::ACCESS_SEE) {
            let reach = |(id, group): &(&str, &Group)| fleet.reaches(id, &group.covers, &place);
            let those: Lines = groups::groups(fleet, me).into_iter().filter(reach).map(|(id, group)| group_line(fleet, id, group, machines)).collect();
            if !those.is_empty() {
                rows.extend([title(""), title("Groups that reach it")]);
                rows.extend(those);
            }
        }
        rows
    }

    fn one_group(fleet: &Fleet, id: &str, group: &Group, me: &str, machines: &[Machine], now: i64) -> Lines {
        let draft = Draft::of(group);
        let mut rows = vec![title(format!("{}: {} on {}", name_of(group), groups::may_text(&draft), covers_text(fleet, &group.covers, machines)))];
        for (key, one) in groups::people(group) {
            let mark = if one.until.is_some_and(|until| until <= now) {
                "over"
            } else if one.from.is_some_and(|from| from > now) {
                "scheduled"
            } else if key == me {
                "you"
            } else {
                ""
            };
            let when = times::limits(one.from, one.until, false, now);
            rows.push(line(On::Person(key.clone()), [format!("  {}", clean(&one.address)), when, mark.into()]));
        }
        if group.people.is_empty() {
            rows.push(title("  Nobody is in it yet."));
        }
        let action = |on, label: &str| line(on, [format!("  {label}"), String::new(), String::new()]);
        if groups::may_put(fleet, me, id) {
            rows.push(action(On::Put, "Put someone in it…"));
        }
        if can(may_make(fleet, me, "remove-group", &[("id", id.to_owned())])) {
            rows.extend([title(""), title("The group"), action(On::Change, "Change it…"), action(On::Remove, "Remove it…")]);
        }
        rows
    }

    fn rows(&self, machines: &[Machine], now: i64) -> Lines {
        let Some(all) = &self.all else { return Lines::new() };
        match &self.at {
            At::Everything => Self::everything(all, machines),
            At::Fleet { fleet, id } => self.fleet(fleet).map(|fleet| Self::one_fleet(fleet, id, &all.me, machines)).unwrap_or_default(),
            At::Group { fleet, id } => {
                let found = self.fleet(fleet).and_then(|fleet| Some((fleet, fleet.groups.get(id)?)));
                found.map(|(fleet, group)| Self::one_group(fleet, id, group, &all.me, machines, now)).unwrap_or_default()
            }
        }
    }

    /// What's worth saying of a line.
    fn about(&self, on: &On, machines: &[Machine]) -> Vec<Line<'static>> {
        let dim = |text: String| Line::styled(text, DIM);
        let open = match &self.at {
            At::Group { fleet, id } => self.fleet(fleet).and_then(|fleet| Some((fleet, id, fleet.groups.get(id)?))),
            At::Everything | At::Fleet { .. } => None,
        };
        let lets = |fleet: &Fleet, id: &str, group: &Group| {
            let who = if group.people.is_empty() { "whoever is put in it".into() } else { people_count(group.people.len()) };
            let said = groups::said(&who, &group.permissions, groups::machines_of(fleet, id, &group.covers));
            [dim(said)].into_iter().chain(except(fleet, id, &group.covers, machines)).collect()
        };
        match (on, open) {
            (On::Proposal(fleet, number), _) => {
                let found = self.fleet(fleet).and_then(|fleet| Some((fleet, fleet.proposals.get(number)?)));
                found.map(|(fleet, one)| vec![dim(groups::proposal_text(fleet, one, machines))]).unwrap_or_default()
            }
            (On::Group(fleet, id), _) => {
                let found = self.fleet(fleet).and_then(|fleet| Some((fleet, fleet.groups.get(id)?)));
                found.map(|(fleet, group)| lets(fleet, id, group)).unwrap_or_default()
            }
            (On::Fleet(fleet, id), _) => {
                let path = self.fleet(fleet).map(|fleet| fleet::path(fleet, id)).unwrap_or_default();
                vec![dim(format!("{path}: its machines, its settings, and the groups that reach it."))]
            }
            (On::Machine(_), _) => vec![dim("Enter moves it to another fleet, says who reaches it, renames it or removes it.".into())],
            (On::Settings, _) => vec![dim("What holds for every machine in it, those added later included.".into())],
            (On::Rule, _) => {
                let At::Fleet { fleet, .. } = &self.at else { return Vec::new() };
                vec![dim(settings::rule_text(self.fleet(fleet).and_then(|fleet| fleet.second)))]
            }
            (On::Own, _) => vec![dim("With only permissions of its own, groups that cover what it's in don't reach it, but for those you choose.".into())],
            (On::Owner, _) => vec![dim("The owner may do everything in it, and nobody can take that away. It can be handed over to somebody else.".into())],
            (On::File(_), _) => vec![dim("It adds machines to this fleet by themselves. Enter stops it: those it added stay.".into())],
            (On::NewFile, _) => vec![dim("One file adds many machines, for a deployment tool or an image.".into())],
            (On::Offered(_), _) => vec![dim("Somebody offers you a whole fleet. Enter shows what's in it, to take it over or turn it down.".into())],
            (On::NewInside, _) => vec![dim("Its settings start as this one's, and the groups that reach this one reach it too.".into())],
            (On::New(_), _) => vec![dim("People who may all do the same, on what the group covers: a team for every machine, or for one office's.".into())],
            (On::Person(key), _) => vec![dim(format!("Their key, which is under Settings in their dashboard: {}", print_of(key)))],
            (_, Some((fleet, id, group))) => lets(fleet, id, group),
            _ => Vec::new(),
        }
    }

    /// True once it's left.
    pub fn key(&mut self, key: KeyCode, machines: &[Machine]) -> bool {
        let now = crate::now();
        self.note = None;
        if let Some(over) = self.over.take() {
            self.over = self.over_key(over, key, machines, now);
            return self.left;
        }
        let lines: Vec<On> = self.rows(machines, now).into_iter().filter_map(|(on, _)| on).collect();
        if let Some(by) = steps(key) {
            self.line = self.line.saturating_add_signed(by).min(lines.len().saturating_sub(1));
        } else if is_back(key) {
            let Some((at, line)) = self.behind.pop() else { return true };
            (self.at, self.line) = (at, line);
        } else if key == KeyCode::Char('r') {
            self.asked = None;
        } else if let (true, Some(on)) = (is_enter(key), lines.into_iter().nth(self.line)) {
            self.open(on);
        }
        false
    }

    fn open(&mut self, on: On) {
        let form = |fleet: &Fleet, id: &str| Over::Group(Box::new(GroupForm::new(fleet, id, fleet.groups.get(id))));
        match (on, self.at.clone()) {
            (On::Proposal(fleet, number), _) => self.over = Some(Over::Proposal { fleet, number }),
            (On::Group(fleet, id), _) => {
                self.goes_to(At::Group { fleet, id });
            }
            (On::Fleet(fleet, id), _) => self.goes_to(At::Fleet { fleet, id }),
            (On::Machine(id), At::Fleet { fleet, .. }) => self.over = Some(Over::Machine { fleet, id, at: first() }),
            (On::Settings, At::Fleet { fleet, id }) => {
                self.over = self.fleet(&fleet).map(|fleet| Over::Settings(Box::new(SettingsForm::new(fleet, &id))));
            }
            (On::Rule, At::Fleet { fleet, .. }) => self.over = self.fleet(&fleet).map(|fleet| Over::Rule(Box::new(RuleForm::new(fleet)))),
            (On::Own, At::Fleet { fleet, id }) => {
                self.over = self.fleet(&fleet).map(|fleet| Over::Own(Box::new(OwnForm::new(fleet, Place::Fleet(id)))));
            }
            (On::Owner, At::Fleet { fleet, .. }) => {
                self.over = self.fleet(&fleet).map(|list| match hand_over::offer(list) {
                    None => Over::NewOwner { fleet: fleet.clone(), typed: Typed::default() },
                    Some(offer) => {
                        let lines = vec![format!("{} can take it over until {}. Nothing is different until they do.", clean(&offer.address), hand_over::until(offer))];
                        Over::Sure { title: "Take the offer back?".into(), lines, ask: hand_over::end(list) }
                    }
                });
            }
            (On::File(key), At::Fleet { fleet, .. }) => {
                let found = self.fleet(&fleet).and_then(|fleet| Some((fleet, fleet.keys.get(&key)?)));
                self.over = found.map(|(fleet, one)| Over::Sure {
                    title: format!("Stop {}?", clean(&one.name)),
                    lines: vec![setup_files::STOPPING.into()],
                    ask: setup_files::stop(fleet, &key, one),
                });
            }
            (On::NewFile, At::Fleet { fleet, id }) => self.over = self.fleet(&fleet).map(|fleet| Over::File(Box::new(FileForm::new(fleet, &id)))),
            (On::Offered(fleet), _) => self.over = Some(Over::Offered { fleet }),
            (On::NewInside, At::Fleet { fleet, id }) => self.over = Some(Over::Name { fleet, of: Naming::Inside(id), typed: Typed::default() }),
            (On::RenameFleet, At::Fleet { fleet, id }) => {
                let typed = Typed::with(self.fleet(&fleet).and_then(|fleet| fleet.fleets.get(&id)).map_or("", |inner| &inner.name));
                self.over = Some(Over::Name { fleet, of: Naming::Fleet(id), typed });
            }
            (On::RemoveFleet, At::Fleet { fleet, id }) => {
                self.over = self.fleet(&fleet).map(|fleet| Over::Sure {
                    title: format!("Remove {}?", fleet::name(fleet, &id)),
                    lines: vec!["It's empty: no machine and no fleet is in it. Setup files for it stop working.".into()],
                    ask: fleet::remove(fleet, &id),
                });
            }
            (On::New(fleet), _) => self.over = self.fleet(&fleet).map(|fleet| form(fleet, &new_id())),
            (On::Put, _) => self.over = Some(Over::Who(Typed::default())),
            (On::Change, At::Group { fleet, id }) => self.over = self.fleet(&fleet).map(|fleet| form(fleet, &id)),
            (On::Person(key), At::Group { fleet, id }) => {
                let found = self.fleet(&fleet).filter(|one| groups::may_put(one, &self.all.as_ref().map(|all| all.me.clone()).unwrap_or_default(), &id));
                let found = found.and_then(|fleet| fleet.groups.get(&id)?.people.get(&key));
                self.over = found.map(|one| {
                    let (when, who) = (When::same(one.from, one.until), Who::In { key, address: one.address.clone() });
                    Over::Put(Box::new(PutForm { fleet, group: id, who, when, at: 0, clock: None, sent: false }))
                });
            }
            (On::Remove, At::Group { fleet, id }) => {
                let found = self.fleet(&fleet).and_then(|fleet| Some((fleet, fleet.groups.get(&id)?)));
                self.over = found.map(|(fleet, group)| {
                    let count = people_count(group.people.len());
                    let lines = vec![format!("What it lets {count} do is over at once. What they have from elsewhere stays.")];
                    Over::Sure { title: format!("Remove {}?", name_of(group)), lines, ask: groups::remove(fleet, &id, group) }
                });
            }
            _ => {}
        }
    }

    /// What's still open after that key.
    fn over_key(&mut self, over: Over, key: KeyCode, machines: &[Machine], now: i64) -> Option<Over> {
        let me = self.all.as_ref().map(|all| all.me.clone()).unwrap_or_default();
        let ask = |ask| Want { ask, code: None };
        match over {
            Over::Name { fleet, of, mut typed } => {
                if key == KeyCode::Esc {
                    return None;
                }
                let Some(name) = typed.key(key) else { return Some(Over::Name { fleet, of, typed }) };
                if let Some(why) = groups::name_problem(&name) {
                    typed.why = Some(why.into());
                    return Some(Over::Name { fleet, of, typed });
                }
                let list = self.fleet(&fleet)?;
                let asked = match &of {
                    Naming::Fleet(id) => fleet::rename(list, id, &name),
                    Naming::Inside(id) => fleet::make(list, id, &name),
                    Naming::Machine(id) => Ask::Rename { machine: id.clone(), name },
                };
                self.wants.push(ask(asked));
                self.note = Some("Signing…".into());
                None
            }
            Over::Machine { fleet, id, mut at } => {
                let list = self.fleet(&fleet)?;
                let items = items(list, &me, &id, machines);
                if let Some(by) = steps(key) {
                    step(&mut at, items.len(), by);
                } else if is_back(key) {
                    if self.behind.is_empty() {
                        // Back to its page.
                        self.left = true;
                    }
                    return None;
                } else if let (true, Some((item, _))) = (is_enter(key), at.selected().and_then(|at| items.get(at))) {
                    let called = groups::machine_name(machines, &id);
                    return Some(match item {
                        Item::Own => Over::Own(Box::new(OwnForm::new(list, Place::Machine(id)))),
                        Item::Move => Over::Move { fleet, id, at: first() },
                        Item::Rename => {
                            let typed = Typed::with(machines.iter().find(|one| one.id == id).map_or("", |one| &one.name));
                            Over::Name { fleet, of: Naming::Machine(id), typed }
                        }
                        Item::Remove => Over::Sure {
                            title: format!("Remove {called}?"),
                            lines: vec![fleet::REMOVING.into()],
                            ask: fleet::remove_machine(list, &id, &called),
                        },
                    });
                }
                Some(Over::Machine { fleet, id, at })
            }
            Over::Move { fleet, id, mut at } => {
                let list = self.fleet(&fleet)?;
                let targets = fleet::targets(list, &me, &id);
                if let Some(by) = steps(key) {
                    step(&mut at, targets.len(), by);
                } else if is_back(key) {
                    return Some(Over::Machine { fleet, id, at: first() });
                } else if let (true, Some(into)) = (is_enter(key), at.selected().and_then(|at| targets.get(at))) {
                    let asked = fleet::move_machine(list, &id, &groups::machine_name(machines, &id), into);
                    self.wants.push(ask(asked));
                    self.note = Some("Signing…".into());
                    return None;
                }
                Some(Over::Move { fleet, id, at })
            }
            Over::Settings(mut form) => {
                let next = form.press(key, self.fleet(&form.fleet)?, &me, &self.recommended.clone().unwrap_or_default());
                self.after(next).then_some(Over::Settings(form))
            }
            Over::Rule(mut form) => {
                let next = form.press(key, self.fleet(&form.fleet)?, &me);
                self.after(next).then_some(Over::Rule(form))
            }
            Over::Own(mut form) => {
                let next = form.press(key, self.fleet(&form.fleet)?, &me, machines);
                self.after(next).then_some(Over::Own(form))
            }
            Over::File(mut form) => {
                let next = form.press(key);
                self.after(next).then_some(Over::File(form))
            }
            Over::NewOwner { fleet, mut typed } => {
                if key == KeyCode::Esc {
                    return None;
                }
                match typed.key(key).map(|text| email(&text)) {
                    None => {}
                    Some(Err(why)) => typed.why = Some(why),
                    Some(Ok(email)) => return Some(Over::Stays { fleet, email, at: first() }),
                }
                Some(Over::NewOwner { fleet, typed })
            }
            Over::Stays { fleet, email, mut at } => {
                if let Some(by) = steps(key) {
                    step(&mut at, STAYS.len(), by);
                } else if is_back(key) {
                    return Some(Over::NewOwner { fleet, typed: Typed::with(&email) });
                } else if is_enter(key) {
                    let (list, stays) = (self.fleet(&fleet)?, at.selected() == Some(1));
                    return Some(Over::Sure {
                        title: format!("Offer {} to {}?", top_name(list), clean(&email)),
                        lines: hand_over::offering(list, stays),
                        ask: hand_over::give(list, &email, stays),
                    });
                }
                Some(Over::Stays { fleet, email, at })
            }
            Over::Offered { fleet } => {
                let list = self.fleet(&fleet)?;
                let asked = match key {
                    KeyCode::Char('t') => {
                        let lines = vec!["You own it then, and only you can give it back.".into()];
                        return Some(Over::Sure { title: format!("Take {} over?", top_name(list)), lines, ask: hand_over::take(list) });
                    }
                    KeyCode::Char('d') => hand_over::end(list),
                    key if is_back(key) => return None,
                    _ => return Some(Over::Offered { fleet }),
                };
                self.wants.push(ask(asked));
                self.note = Some("Signing…".into());
                None
            }
            Over::Told(text) => (!is_back(key) && key != KeyCode::Enter).then_some(Over::Told(text)),
            Over::Who(mut typed) => {
                if key == KeyCode::Esc {
                    return None;
                }
                let At::Group { fleet, id } = self.at.clone() else { return None };
                match typed.key(key).map(|text| email(&text)) {
                    None => {}
                    Some(Err(why)) => typed.why = Some(why),
                    Some(Ok(email)) => {
                        let list = self.fleet(&fleet)?;
                        if email == list.owner_address {
                            typed.why = Some("That's the fleet's owner, who may do everything already.".into());
                            return Some(Over::Who(typed));
                        }
                        let member = list.groups.get(&id)?.people.iter().find(|(_, one)| one.address == email);
                        let (who, when) = member.map_or((Who::Email(email), When::ALWAYS), |(key, one)| {
                            (Who::In { key: key.clone(), address: one.address.clone() }, When::same(one.from, one.until))
                        });
                        return Some(Over::Put(Box::new(PutForm { fleet, group: id, who, when, at: 0, clock: None, sent: false })));
                    }
                }
                Some(Over::Who(typed))
            }
            Over::Put(mut form) => {
                if form.clock.is_none() && is_back(key) {
                    return None;
                }
                match form.key(key, self.fleet(&form.fleet)?, &me, now) {
                    Ok(asked) => self.wants.extend(asked.map(ask)),
                    Err(why) => self.note = Some(why),
                }
                Some(Over::Put(form))
            }
            Over::Group(mut form) => {
                if matches!(form.step, Step::Lines) && is_back(key) {
                    return None;
                }
                match form.key(key, self.fleet(&form.fleet)?, &me, machines) {
                    Ok(asked) => self.wants.extend(asked.map(ask)),
                    Err(why) => self.note = Some(why),
                }
                Some(Over::Group(form))
            }
            Over::Proposal { fleet, number } => {
                if is_back(key) {
                    return None;
                }
                let list = self.fleet(&fleet)?;
                let agree = match key {
                    KeyCode::Char('a') if list.may_agree(number, &me, now) => true,
                    KeyCode::Char('d') if list.may_drop(number, &me, now) => false,
                    _ => return Some(Over::Proposal { fleet, number }),
                };
                let asked = groups::settled(list, number, agree);
                self.wants.push(ask(asked));
                self.note = Some("Signing…".into());
                None
            }
            Over::Sure { title, lines, ask: asked } => match key {
                KeyCode::Char('y') => {
                    self.wants.push(ask(asked));
                    self.note = Some("Signing…".into());
                    None
                }
                KeyCode::Char('n') => None,
                key if is_back(key) => None,
                _ => Some(Over::Sure { title, lines, ask: asked }),
            },
            Over::Code { ask, mut typed, mut sent } => {
                if key == KeyCode::Esc {
                    return None;
                }
                if !sent && let Some(code) = typed.key(key).filter(|code| !code.is_empty()) {
                    sent = true;
                    self.wants.push(Want { ask: ask.clone(), code: Some(code) });
                }
                Some(Over::Code { ask, typed, sent })
            }
        }
    }

    /// Whether it stays open.
    fn after(&mut self, next: Next) -> bool {
        match next {
            Next::Stay => {}
            Next::Say(why) => self.note = Some(why),
            Next::Close => return false,
            Next::Do(ask) => self.wants.push(Want { ask, code: None }),
        }
        true
    }

    pub fn draw(&mut self, frame: &mut Frame, area: Rect, machines: &[Machine], now: i64) {
        let Some(all) = &self.all else {
            let text = self.unread.as_ref().map_or_else(|| "Asking the relay…".into(), |why| format!("The relay can't be asked for the fleets: {why}"));
            return frame.render_widget(Paragraph::new(text).wrap(Wrap { trim: true }), area);
        };
        let me = all.me.clone();
        let fleet_of = |id: &str| all.lists.iter().map(|list| &list.fleet).find(|fleet| fleet.id == id);
        let plain = |frame: &mut Frame, title: &str, lines: Vec<Line>| {
            let all = [Line::styled(title.to_owned(), BOLD), Line::raw("")].into_iter().chain(lines);
            frame.render_widget(Paragraph::new(all.collect::<Vec<_>>()).wrap(Wrap { trim: true }), area);
        };
        match &mut self.over {
            None => {}
            Some(Over::Name { fleet, of, typed }) => {
                let (title, hint) = match of {
                    Naming::Inside(id) => (format!("A new fleet in {}", fleet_of(fleet).map(|fleet| fleet::name(fleet, id)).unwrap_or_default()), "What it's called, like Paris."),
                    Naming::Fleet(_) => ("What the fleet is called".into(), ""),
                    Naming::Machine(_) => ("What the machine is called".into(), "As it's listed here. On its network it stays the same."),
                };
                return typed.draw(frame, area, &title, hint);
            }
            Some(Over::Machine { fleet, id, at }) => {
                if let Some(fleet) = fleet_of(fleet) {
                    let (items, called) = (items(fleet, &me, id, machines), groups::machine_name(machines, id));
                    let into = fleet.machines.get(id).map(|one| fleet::path(fleet, &one.fleet)).unwrap_or_default();
                    let list = heading(frame, area, format!("{called}, in {into}"));
                    if items.is_empty() {
                        return frame.render_widget("There's nothing you may change here.", list);
                    }
                    let rows = items.iter().map(|(_, label)| one(label)).collect();
                    return draw_titled(frame, list, rows, &[Constraint::Fill(1)], at.selected().unwrap_or(0), &mut TableState::default());
                }
            }
            Some(Over::Move { fleet, id, at }) => {
                if let Some(fleet) = fleet_of(fleet) {
                    let [list, _, below] = Layout::vertical([Constraint::Min(0), Constraint::Length(1), Constraint::Length(4)]).areas(area);
                    let list = heading(frame, list, format!("Move {} to", groups::machine_name(machines, id)));
                    let targets = fleet::targets(fleet, &me, id);
                    let chosen = at.selected().unwrap_or(0).min(targets.len().saturating_sub(1));
                    let rows = targets.iter().map(|into| one(&fleet::path(fleet, into))).collect();
                    draw_titled(frame, list, rows, &[Constraint::Fill(1)], chosen, &mut TableState::default());
                    let about = targets.get(chosen).map(|into| {
                        let why = verdict(fleet, &me, "move-machine", &[("id", id.clone()), ("into", into.clone())]);
                        [Line::raw(fleet::moved_text(fleet, id, into))].into_iter().chain(why.map(|why| Line::styled(why, WARN))).collect::<Vec<_>>()
                    });
                    return frame.render_widget(Paragraph::new(about.unwrap_or_default()).wrap(Wrap { trim: true }), below);
                }
            }
            Some(Over::Settings(form)) => {
                if let Some(fleet) = fleet_of(&form.fleet) {
                    return form.draw(frame, area, fleet, &me, &self.recommended.clone().unwrap_or_default());
                }
            }
            Some(Over::Rule(form)) => {
                if let Some(fleet) = fleet_of(&form.fleet) {
                    return form.draw(frame, area, fleet, &me);
                }
            }
            Some(Over::Own(form)) => {
                if let Some(fleet) = fleet_of(&form.fleet) {
                    return form.draw(frame, area, fleet, &me, machines);
                }
            }
            Some(Over::File(form)) => {
                if let Some(fleet) = fleet_of(&form.fleet) {
                    return form.draw(frame, area, fleet);
                }
            }
            Some(Over::NewOwner { fleet, typed }) => {
                let title = format!("Hand {} over to", fleet_of(fleet).map(top_name).unwrap_or_default());
                return typed.draw(frame, area, &title, "Their account's email. They need to have signed in once.");
            }
            Some(Over::Stays { fleet, at, .. }) => {
                if let Some(fleet) = fleet_of(fleet) {
                    let [list, _, below] = Layout::vertical([Constraint::Min(0), Constraint::Length(1), Constraint::Length(4)]).areas(area);
                    let (list, at) = (heading(frame, list, "What you keep then".into()), at.selected().unwrap_or(0));
                    draw_titled(frame, list, STAYS.iter().map(|label| one(label)).collect(), &[Constraint::Fill(1)], at, &mut TableState::default());
                    let about: Vec<_> = hand_over::offering(fleet, at == 1).into_iter().map(Line::raw).collect();
                    return frame.render_widget(Paragraph::new(about).wrap(Wrap { trim: true }), below);
                }
            }
            Some(Over::Offered { fleet }) => {
                if let Some((fleet, offer)) = fleet_of(fleet).and_then(|fleet| Some((fleet, hand_over::offer(fleet)?))) {
                    let lines = hand_over::offered(fleet, offer).into_iter().flat_map(|line| [Line::raw(line), Line::raw("")]);
                    let keys = Line::from(vec![Span::styled("t", KEY), Span::raw("  take it over     "), Span::styled("d", KEY), Span::raw("  no thanks")]);
                    return plain(frame, "Offered to you", lines.chain([keys]).collect());
                }
            }
            Some(Over::Told(text)) => {
                let lines: Vec<_> = text.lines().map(|line| Line::raw(line.to_owned())).collect();
                return frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), area);
            }
            Some(Over::Who(typed)) => {
                return typed.draw(frame, area, "Their account's email", "They need an account on this relay, and to have signed in once.");
            }
            Some(Over::Put(form)) => {
                if let Some((fleet, group)) = fleet_of(&form.fleet).and_then(|fleet| Some((fleet, fleet.groups.get(&form.group)?))) {
                    return form.draw(frame, area, fleet, group, &me, now);
                }
            }
            Some(Over::Group(form)) => {
                if let Some(fleet) = fleet_of(&form.fleet) {
                    return form.draw(frame, area, fleet, &me, machines);
                }
            }
            Some(Over::Proposal { fleet, number }) => {
                if let Some((fleet, one)) = fleet_of(fleet).and_then(|fleet| Some((fleet, fleet.proposals.get(number)?))) {
                    let mut lines = vec![Line::raw(groups::proposal_text(fleet, one, machines)), Line::raw("")];
                    lines.push(Line::styled(groups::proposal_by(fleet, &me, *number, one), DIM));
                    lines.push(Line::styled("Nothing is different until somebody agrees. A proposal is over after 30 days, or once what it's about is changed otherwise.", DIM));
                    lines.push(Line::raw(""));
                    let (own, now) = (one.by == me, now.max(fleet.time));
                    if fleet.may_agree(*number, &me, now) {
                        lines.push(Line::from(vec![Span::styled("a", KEY), Span::raw(if own { "  go ahead alone" } else { "  agree to it" })]));
                    }
                    if fleet.may_drop(*number, &me, now) {
                        lines.push(Line::from(vec![Span::styled("d", KEY), Span::raw(if own { "  take it back" } else { "  turn it down" })]));
                    }
                    return plain(frame, "This waits for a second person", lines);
                }
            }
            Some(Over::Sure { title, lines, .. }) => {
                let lines = lines.iter().map(|line| Line::raw(line.clone()));
                let keys = Line::from(vec![Span::styled("y", KEY), Span::raw("  yes     "), Span::styled("n", KEY), Span::raw("  no")]);
                return plain(frame, title, lines.chain([Line::raw(""), keys]).collect());
            }
            Some(Over::Code { typed, sent, .. }) => {
                let hint = if *sent { "Checking it…" } else { "From your authenticator app, or a recovery code." };
                return typed.draw(frame, area, "This takes a fresh code", hint);
            }
        }
        let all = self.rows(machines, now);
        if all.is_empty() {
            let text = "No fleet yet. A fleet holds machines, and its groups say who may do what there. Yours is made with your first machine: a on the list of machines adds one.";
            return frame.render_widget(Paragraph::new(text).wrap(Wrap { trim: true }), area);
        }
        let [list, _, below] = Layout::vertical([Constraint::Min(0), Constraint::Length(1), Constraint::Length(4)]).areas(area);
        let lines: Vec<&On> = all.iter().filter_map(|(on, _)| on.as_ref()).collect();
        self.line = self.line.min(lines.len().saturating_sub(1));
        let mut about = lines.get(self.line).map(|on| self.about(on, machines)).unwrap_or_default();
        if let Some(why) = self.all.as_ref().and_then(|all| all.failed.as_ref()) {
            about.push(Line::styled(format!("One fleet can't be read: {why}"), WARN));
        }
        let rows = all.iter().map(|(on, [what, more, mark])| {
            let style = if on.is_none() && !what.starts_with(' ') { BOLD } else { Style::new() };
            let tone = if matches!(on, Some(On::Proposal(..))) { WARN } else { DIM };
            (on.is_some(), Row::new([Line::raw(what.clone()), Line::raw(more.clone()), Line::styled(mark.clone(), tone)]).style(style))
        });
        // A group's title is a whole sentence.
        let widths = match self.at {
            At::Everything => [Constraint::Fill(1), Constraint::Fill(1), Constraint::Length(13)],
            At::Fleet { .. } => [Constraint::Fill(1), Constraint::Fill(1), Constraint::Length(9)],
            At::Group { .. } => [Constraint::Fill(3), Constraint::Fill(3), Constraint::Length(9)],
        };
        let mut rows: Vec<_> = rows.collect();
        let mut list = list;
        if self.at != At::Everything {
            list = heading(frame, list, all[0].1[0].clone());
            rows.remove(0);
        }
        draw_titled(frame, list, rows, &widths, self.line, &mut self.scroll);
        frame.render_widget(Paragraph::new(about).wrap(Wrap { trim: true }), below);
    }

    pub fn hints(&self) -> Line<'_> {
        match &self.over {
            None if self.all.is_none() && self.unread.is_some() => hints(&[("r", "try again"), ("Esc", "back")]),
            None if self.all.is_none() => hints(&[("Esc", "back")]),
            None => hints(&[("Enter", "open"), ("Esc", "back")]),
            Some(Over::Machine { .. } | Over::Move { .. }) => hints(&[("Enter", "choose"), ("Esc", "back")]),
            Some(Over::Settings(form)) => form.hints(self.fleet(&form.fleet)),
            Some(Over::Rule(_)) => RuleForm::hints(),
            Some(Over::Own(form)) => form.hints(self.fleet(&form.fleet)),
            Some(Over::File(form)) => form.hints(),
            Some(Over::Stays { .. }) => hints(&[("Enter", "choose"), ("Esc", "back")]),
            Some(Over::Offered { .. } | Over::Told(_)) => hints(&[("Esc", "back")]),
            Some(Over::Who(_) | Over::Name { .. } | Over::NewOwner { .. }) => hints(&[("Enter", "done"), ("Esc", "cancel")]),
            Some(Over::Code { .. }) => hints(&[("Enter", "send"), ("Esc", "cancel")]),
            Some(Over::Put(form)) => form.clock.as_ref().map_or_else(|| hints(&[("Enter", "choose"), ("Esc", "back")]), Clock::hints),
            Some(Over::Group(form)) => form.hints(),
            Some(Over::Proposal { .. }) => hints(&[("Esc", "back")]),
            Some(Over::Sure { .. }) => hints(&[("y", "yes"), ("n", "no")]),
        }
    }
}

/// What an owner keeps once it's somebody else's.
const STAYS: [&str; 2] = ["Nothing", "Everything, as an administrator"];

/// What someone may do with a machine here.
fn items(fleet: &Fleet, me: &str, id: &str, machines: &[Machine]) -> Vec<(Item, &'static str)> {
    let renames = machines.iter().any(|one| one.id == id && one.permissions.has(may::RENAME));
    let removes = can(may_make(fleet, me, "remove-machine", &[("id", id.to_owned())]));
    let all = [
        (!fleet::targets(fleet, me, id).is_empty(), Item::Move, "Move it to another fleet…"),
        (own::may_change(fleet, me, &Place::Machine(id.to_owned())), Item::Own, "Who reaches it from above…"),
        (renames, Item::Rename, "Rename it…"),
        (removes, Item::Remove, "Remove it…"),
    ];
    all.into_iter().filter(|(may, ..)| *may).map(|(_, item, label)| (item, label)).collect()
}

fn group_line(fleet: &Fleet, id: &str, group: &Group, machines: &[Machine]) -> (Option<On>, [String; 3]) {
    let what = format!("{} on {}", groups::may_text(&Draft::of(group)), covers_text(fleet, &group.covers, machines));
    line(On::Group(fleet.id.clone(), id.to_owned()), [format!("  {}", name_of(group)), what, people_count(group.people.len())])
}

/// In a few words, for the list: the whole of it is below.
fn proposal_name(fleet: &Fleet, kind: &str, fields: &std::collections::BTreeMap<String, String>) -> String {
    let get = |name: &str| fields.get(name).map_or("", String::as_str);
    let group = |id: &str| match fleet.groups.get(id).map(|group| &group.kind) {
        Some(Kind::Group { name }) => clean(name),
        _ => "a group".into(),
    };
    match kind {
        "settings" => "Settings that allow more".into(),
        "move-machine" => "Move a machine".into(),
        "own" => "Let groups from above in".into(),
        "group" => format!("Change {}", group(get("id"))),
        "put" => format!("{} in {}", clean(get("address")), group(get("group"))),
        "share" => format!("Share with {}", clean(get("address"))),
        "offer" => "Hand the fleet over".into(),
        "second-person" => "The rule for large changes".into(),
        _ => "Something newer".into(),
    }
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use super::*;
    use crate::groups::tests::company;

    fn open() -> (Fleets, [Machine; 2], String) {
        let (all, machines, kim) = company();
        let mut fleets = Fleets::default();
        assert!(matches!(&fleets.wants()[..], [Want { ask: Ask::Look, code: None }]));
        assert!(fleets.wants().is_empty());
        fleets.answered(Answer { ask: Ask::Look, all: Some(all), met: None, done: Ok(String::new()) });
        (fleets, machines, kim)
    }

    fn drawn(fleets: &mut Fleets, machines: &[Machine]) -> String {
        let mut terminal = Terminal::new(TestBackend::new(110, 24)).unwrap();
        terminal.draw(|frame| fleets.draw(frame, frame.area(), machines, crate::now())).unwrap();
        terminal.backend().to_string()
    }

    fn press(fleets: &mut Fleets, machines: &[Machine], keys: &[KeyCode]) {
        for key in keys {
            assert!(!fleets.key(*key, machines), "{key:?}");
        }
    }

    fn typed(fleets: &mut Fleets, machines: &[Machine], text: &str) {
        text.chars().for_each(|one| press(fleets, machines, &[KeyCode::Char(one)]));
        press(fleets, machines, &[KeyCode::Enter]);
    }

    /// To the line that says this, and in.
    fn goes(fleets: &mut Fleets, machines: &[Machine], label: &str) {
        press(fleets, machines, &[KeyCode::Char('g')]);
        for _ in 0..40 {
            let mut terminal = Terminal::new(TestBackend::new(110, 40)).unwrap();
            terminal.draw(|frame| fleets.draw(frame, frame.area(), machines, crate::now())).unwrap();
            let buffer = terminal.backend().buffer();
            let line = |y| (0..110).map(|x| buffer[(x, y)].symbol()).collect::<String>();
            let marked = |y: &u16| (0..110).any(|x| buffer[(x, *y)].modifier.contains(ratatui::style::Modifier::REVERSED));
            if (0..40).filter(marked).any(|y| line(y).contains(label)) {
                return press(fleets, machines, &[KeyCode::Enter]);
            }
            press(fleets, machines, &[KeyCode::Down]);
        }
        panic!("no line says {label}");
    }

    #[test]
    fn a_new_group() {
        use KeyCode::{Char, Down, End, Enter, Esc};
        let (mut fleets, machines, _) = open();
        let text = drawn(&mut fleets, &machines);
        assert!(text.contains("Company") && text.contains("IT") && text.contains("1 person") && text.contains("New group"), "{text}");
        press(&mut fleets, &machines, &[End, Enter, End, Enter]);
        assert!(fleets.note.as_ref().unwrap().contains("give it a name") && fleets.wants.is_empty());
        press(&mut fleets, &machines, &[Char('g'), Enter]);
        typed(&mut fleets, &machines, "Paris night");
        // Nothing to choose before it covers something.
        press(&mut fleets, &machines, &[Down, Down, Enter]);
        assert!(fleets.note.is_some());
        press(&mut fleets, &machines, &[KeyCode::Up, Enter, Char(' '), Down, Char(' ')]);
        assert!(fleets.note.as_ref().unwrap().contains("goes with"), "{:?}", fleets.note);
        let text = drawn(&mut fleets, &machines);
        assert!(text.contains("[x] Company") && text.contains("[x] Paris") && text.contains("[ ] laptop"), "{text}");
        press(&mut fleets, &machines, &[Esc, Down, Enter, Char('g'), Enter]);
        let text = drawn(&mut fleets, &machines);
        assert!(text.contains("This lets whoever is put in it watch the screen"), "{text}");
        // Nobody is in it yet, so nobody else has to agree.
        assert!(text.contains("doesn't reach laptop") && !text.contains("second person"), "{text}");
        press(&mut fleets, &machines, &[End, Enter]);
        let [Want { ask: Ask::Change { fleet, kind: "group", fields, done }, .. }] = &fleets.wants[..] else { panic!("it asked for something else") };
        assert!(fleet == "top" && fields[1].1 == "Paris night" && fields[3].1 == "fleet:top" && done.contains("is made"), "{fields:?}");
        // Once is enough.
        press(&mut fleets, &machines, &[Enter]);
        assert_eq!(fleets.wants.len(), 1);
    }

    #[test]
    fn people_in_and_out() {
        use KeyCode::{Char, Down, End, Enter, Esc};
        let (mut fleets, machines, kim) = open();
        press(&mut fleets, &machines, &[Char('g'), Down, Down, Enter]);
        let text = drawn(&mut fleets, &machines);
        assert!(text.contains("IT: ") && text.contains("on Company") && text.contains("kim@example.com") && text.contains("Their key"), "{text}");
        // Somebody new.
        press(&mut fleets, &machines, &[Down, Enter]);
        typed(&mut fleets, &machines, "sam");
        assert!(drawn(&mut fleets, &machines).contains("whole address"));
        typed(&mut fleets, &machines, "@example.com");
        assert!(drawn(&mut fleets, &machines).contains("second person has to agree"));
        press(&mut fleets, &machines, &[Enter, Down, Enter, End, Enter]);
        let asked = fleets.wants.remove(0).ask;
        let Ask::Put { who: Who::Email(email), until: Some(_), .. } = &asked else { panic!("{asked:?}") };
        assert_eq!(email, "sam@example.com");
        // Another key than the first takes a yes, and then a code.
        let no = No::Key { email: email.clone(), first: "a".repeat(44), now: "b".repeat(44) };
        fleets.answered(Answer { ask: asked.clone(), all: None, met: None, done: Err(no) });
        press(&mut fleets, &machines, &[Char('x'), Char('y')]);
        let asked = fleets.wants.remove(0).ask;
        assert!(matches!(&asked, Ask::Put { trust: Some(_), .. }));
        fleets.answered(Answer { ask: asked.clone(), all: None, met: None, done: Err(No::Code) });
        typed(&mut fleets, &machines, "123456");
        assert!(matches!(&fleets.wants[..], [Want { ask, code: Some(code) }] if *ask == asked && code == "123456"));
        fleets.wrong_code("that code is wrong".into());
        assert!(drawn(&mut fleets, &machines).contains("that code is wrong"));
        press(&mut fleets, &machines, &[Esc]);
        fleets.wants.clear();
        // Out again.
        press(&mut fleets, &machines, &[Char('g'), Enter, End, Enter]);
        let [Want { ask: Ask::Change { kind: "take", fields, .. }, .. }] = &fleets.wants[..] else { panic!("nobody is taken out") };
        assert_eq!(fields[1].1, kim);
        press(&mut fleets, &machines, &[Esc, End, Enter, Char('n')]);
        press(&mut fleets, &machines, &[Esc]);
        assert!(fleets.key(Esc, &machines));
    }

    #[test]
    fn what_needs_a_second_person() {
        let (all, machines, kim) = company();
        let mut fleets = Fleets::default();
        // As the one who proposed it, and a little after.
        let (number, mut proposal) = all.lists[0].fleet.proposals.first_key_value().map(|(number, one)| (*number, one.clone())).unwrap();
        proposal.time = crate::now();
        let mut all = all;
        all.lists[0].fleet.proposals.insert(number, proposal);
        fleets.answered(Answer { ask: Ask::Look, all: Some(all.clone()), met: None, done: Ok(String::new()) });
        let text = drawn(&mut fleets, &machines);
        assert!(text.contains("sam@example.com in Technicians") && text.contains("proposed by you"), "{text}");
        press(&mut fleets, &machines, &[KeyCode::Char('g'), KeyCode::Enter]);
        let text = drawn(&mut fleets, &machines);
        assert!(text.contains("take it back") && !text.contains("go ahead") && text.contains("or you alone from"), "{text}");
        press(&mut fleets, &machines, &[KeyCode::Char('a'), KeyCode::Char('d')]);
        assert!(matches!(&fleets.wants[..], [Want { ask: Ask::Change { kind: "drop", .. }, .. }]));
        // Somebody with no say in it sees none of this.
        all.me = kim;
        fleets.answered(Answer { ask: Ask::Look, all: Some(all), met: None, done: Ok(String::new()) });
        assert!(drawn(&mut fleets, &machines).contains("No fleet yet"));
    }

    #[test]
    fn a_fleet_and_its_settings() {
        use KeyCode::{Char, Down, End, Enter, Esc};
        let (mut fleets, machines, _) = open();
        assert!(fleets.wants_recommended() && !fleets.wants_recommended());
        press(&mut fleets, &machines, &[Down, Enter]);
        let text = drawn(&mut fleets, &machines);
        for part in ["Company / Paris: 1 machine", "laptop", "online", "none set here", "Rename it", "New fleet inside", "Technicians"] {
            assert!(text.contains(part), "no {part} in {text}");
        }
        // It has a machine, and the rule is the top one's.
        assert!(!text.contains("Remove it") && !text.contains("Large changes"), "{text}");
        press(&mut fleets, &machines, &[Down, Enter]);
        assert!(drawn(&mut fleets, &machines).contains("Each machine's own"));
        press(&mut fleets, &machines, &[Char('w')]);
        assert!(fleets.note.as_ref().unwrap().contains("Nothing"));
        // What it's for fills it in; then one by itself.
        press(&mut fleets, &machines, &[Enter, Down, Enter]);
        assert!(drawn(&mut fleets, &machines).contains("Personal"));
        press(&mut fleets, &machines, &[Down, Enter, End, Enter]);
        let text = drawn(&mut fleets, &machines);
        assert!(text.contains("changed") && !text.contains("Personal"), "{text}");
        press(&mut fleets, &machines, &[Char('w')]);
        let text = drawn(&mut fleets, &machines);
        assert!(text.contains("Terminals off, for 1 machine.") && text.contains("Files on, for 1 machine.") && text.contains("only proposed"), "{text}");
        press(&mut fleets, &machines, &[Char('n'), Char('w'), Char('y'), Char('y')]);
        let [Want { ask: Ask::Change { kind: "settings", fields, .. }, .. }] = &fleets.wants[..] else { panic!("it's saved once") };
        assert!(fields[1].1.contains("+files.enabled=true") && fields[1].1.contains(",shell.enabled=false"), "{fields:?}");
        // The first Esc drops what's changed.
        press(&mut fleets, &machines, &[Char('n'), Esc]);
        assert!(!drawn(&mut fleets, &machines).contains("changed"));
        press(&mut fleets, &machines, &[Esc]);
        goes(&mut fleets, &machines, "New fleet inside");
        typed(&mut fleets, &machines, "Workshop");
        assert!(matches!(&fleets.wants[1].ask, Ask::Change { kind: "add-fleet", fields, .. } if fields[1].1 == "Workshop" && fields[2].1 == "paris"));
        press(&mut fleets, &machines, &[Esc]);
        assert!(fleets.key(Esc, &machines));
    }

    #[test]
    fn the_rule_for_large_changes() {
        use KeyCode::{Char, Down, End, Enter};
        let (mut fleets, machines, _) = open();
        press(&mut fleets, &machines, &[Enter, Down, Down]);
        assert!(drawn(&mut fleets, &machines).contains("access to any machine"));
        press(&mut fleets, &machines, &[Enter, End, Enter]);
        assert!(fleets.note.as_ref().unwrap().contains("Nothing"));
        press(&mut fleets, &machines, &[Char('g'), Enter, Down, Enter]);
        let text = drawn(&mut fleets, &machines);
        // Making it weaker takes two, as long as there is one.
        assert!(text.contains("access to 2 machines") && text.contains("only proposed"), "{text}");
        press(&mut fleets, &machines, &[End, Enter]);
        assert!(matches!(&fleets.wants[..], [Want { ask: Ask::Change { kind: "second-person", fields, .. }, .. }] if fields[0].1 == "2"));
    }

    #[test]
    fn one_machine() {
        use KeyCode::{Char, End, Enter, Esc};
        let (all, mut machines, _) = company();
        machines.iter_mut().for_each(|one| one.permissions = Permissions::everything());
        let mut fleets = Fleets::of("id-PC".into());
        let answer = || Answer { ask: Ask::Look, all: Some(all.clone()), met: None, done: Ok(String::new()) };
        fleets.answered(answer());
        let text = drawn(&mut fleets, &machines);
        assert!(text.contains("PC, in Company") && text.contains("Move it") && text.contains("Remove it"), "{text}");
        press(&mut fleets, &machines, &[Enter]);
        let text = drawn(&mut fleets, &machines);
        assert!(text.contains("Company / Paris") && text.contains("Technicians reaches it there"), "{text}");
        press(&mut fleets, &machines, &[Enter]);
        assert!(matches!(&fleets.wants[..], [Want { ask: Ask::Change { kind: "move-machine", fields, .. }, .. }] if fields[1].1 == "paris"));
        // What its page was left for is gone; the fleet it's in is there.
        press(&mut fleets, &machines, &[Char('g'), Enter]);
        goes(&mut fleets, &machines, "Rename it");
        typed(&mut fleets, &machines, " 2");
        assert_eq!(fleets.wants[1].ask, Ask::Rename { machine: "id-PC".into(), name: "PC 2".into() });
        press(&mut fleets, &machines, &[Enter, End, Enter, Char('y')]);
        assert!(matches!(&fleets.wants[2].ask, Ask::Change { kind: "remove-machine", .. }));
        // And back to its page.
        let mut fleets = Fleets::of("id-PC".into());
        fleets.answered(answer());
        assert!(fleets.key(Esc, &machines));
        let mut fleets = Fleets::of("another".into());
        fleets.answered(answer());
        assert!(fleets.note.is_some());
    }

    #[test]
    fn setup_files_for_many_machines() {
        use KeyCode::{Char, Down, Enter, Esc};
        let (all, machines, _) = crate::setup_files::tests::with_files();
        let mut fleets = Fleets::default();
        fleets.answered(Answer { ask: Ask::Look, all: Some(all), met: None, done: Ok(String::new()) });
        goes(&mut fleets, &machines, "Paris");
        let text = drawn(&mut fleets, &machines);
        assert!(text.contains("Laptops") && text.contains("3 of 500 machines, until") && text.contains("used up"), "{text}");
        goes(&mut fleets, &machines, "Laptops");
        assert!(drawn(&mut fleets, &machines).contains("Those it added stay"));
        press(&mut fleets, &machines, &[Char('y')]);
        assert!(matches!(&fleets.wants[..], [Want { ask: Ask::Change { kind: "remove-key", fields, .. }, .. }] if fields[0].1 == "one"));
        goes(&mut fleets, &machines, "New setup file");
        press(&mut fleets, &machines, &[Enter]);
        typed(&mut fleets, &machines, "Screens");
        press(&mut fleets, &machines, &[Down, Enter]);
        typed(&mut fleets, &machines, "20");
        press(&mut fleets, &machines, &[KeyCode::End, Enter, Enter, Char('w')]);
        let asked = fleets.wants.remove(1).ask;
        assert!(matches!(&asked, Ask::SetupFile(_)), "{asked:?}");
        // What's wrong leaves it open, to try again.
        fleets.answered(Answer { ask: asked.clone(), all: None, met: None, done: Err(No::Because("it's there already".into())) });
        press(&mut fleets, &machines, &[Char('w')]);
        assert_eq!(fleets.wants.remove(1).ask, asked);
        fleets.answered(Answer { ask: asked, all: None, met: None, done: Ok("Screens is ready\nwith it".into()) });
        assert!(drawn(&mut fleets, &machines).contains("Screens is ready"));
        press(&mut fleets, &machines, &[Esc]);
        assert!(drawn(&mut fleets, &machines).contains("New setup file"));
    }

    #[test]
    fn own_permissions_only() {
        use KeyCode::{Char, Esc};
        let (mut fleets, machines, _) = open();
        press(&mut fleets, &machines, &[KeyCode::Down, KeyCode::Enter]);
        goes(&mut fleets, &machines, "Who reaches it from above");
        press(&mut fleets, &machines, &[Char(' '), Char('w'), Char('w')]);
        let asked = fleets.wants.remove(0).ask;
        assert!(matches!(&asked, Ask::Change { kind: "own", fields, .. } if fields[0].1 == "fleet:paris") && fleets.wants.is_empty());
        fleets.answered(Answer { ask: asked, all: None, met: None, done: Err(No::Code) });
        press(&mut fleets, &machines, &[Esc]);
        // The same for one machine.
        let (all, machines, _) = company();
        let mut fleets = Fleets::of("id-laptop".into());
        fleets.answered(Answer { ask: Ask::Look, all: Some(all), met: None, done: Ok(String::new()) });
        goes(&mut fleets, &machines, "Who reaches it from above");
        let text = drawn(&mut fleets, &machines);
        assert!(text.contains("[x] Own permissions only") && text.contains("[ ] IT") && text.contains("[x] Technicians"), "{text}");
    }

    #[test]
    fn a_fleet_for_somebody_else() {
        use KeyCode::{Char, Down, Enter, Esc};
        let (mut fleets, machines, _) = open();
        goes(&mut fleets, &machines, "Company");
        goes(&mut fleets, &machines, "Owner…");
        typed(&mut fleets, &machines, "kim");
        assert!(drawn(&mut fleets, &machines).contains("whole address"));
        typed(&mut fleets, &machines, "@example.com");
        assert!(drawn(&mut fleets, &machines).contains("you can't reach it any more"));
        press(&mut fleets, &machines, &[Down, Enter]);
        assert!(drawn(&mut fleets, &machines).contains("you stay as an administrator"));
        press(&mut fleets, &machines, &[Char('y')]);
        let asked = fleets.wants.remove(0).ask;
        assert!(matches!(&asked, Ask::Offer { email, stays: true, trust: None, .. } if email == "kim@example.com"), "{asked:?}");
        let no = No::Key { email: "kim@example.com".into(), first: "a".repeat(44), now: "b".repeat(44) };
        fleets.answered(Answer { ask: asked, all: None, met: None, done: Err(no) });
        press(&mut fleets, &machines, &[Char('y')]);
        assert!(matches!(&fleets.wants.remove(0).ask, Ask::Offer { trust: Some(_), .. }));

        // Once it's held out, it can be taken back.
        let (mut all, machines, kim) = crate::hand_over::tests::held_out();
        let answer = |all: &All| Answer { ask: Ask::Look, all: Some(all.clone()), met: None, done: Ok(String::new()) };
        let mut fleets = Fleets::default();
        fleets.answered(answer(&all));
        goes(&mut fleets, &machines, "Company");
        assert!(drawn(&mut fleets, &machines).contains("offered to kim@example.com"));
        goes(&mut fleets, &machines, "Owner…");
        press(&mut fleets, &machines, &[Char('y')]);
        assert!(matches!(&fleets.wants[..], [Want { ask: Ask::Change { kind: "end-offer", .. }, .. }]));

        // And they see it, though they may do nothing else in it.
        all.me = kim;
        let mut fleets = Fleets::default();
        fleets.answered(answer(&all));
        let text = drawn(&mut fleets, &machines);
        assert!(text.contains("Offered to you") && !text.contains("No fleet yet"), "{text}");
        press(&mut fleets, &machines, &[Char('g'), Enter]);
        let text = drawn(&mut fleets, &machines);
        assert!(text.contains("me@example.com offers you the fleet Company") && text.contains("no thanks"), "{text}");
        press(&mut fleets, &machines, &[Char('x'), Char('t'), Char('y')]);
        assert!(matches!(&fleets.wants[..], [Want { ask: Ask::TakeOver { .. }, .. }]));
        press(&mut fleets, &machines, &[Char('g'), Enter, Char('d')]);
        assert!(matches!(&fleets.wants[1].ask, Ask::Change { kind: "end-offer", .. }));
        press(&mut fleets, &machines, &[Char('g'), Enter, Esc]);
    }
}
