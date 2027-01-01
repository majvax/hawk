//! Who a machine is shared with, on its page, and the form to give it to
//! someone. What's asked of the relay is in sharing.rs.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use hawk_client::fleet::Permissions;
use hawk_client::fleets::{List, Share};
use hawk_client::may;
use hawk_client::protocol::Machine;
use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Row, TableState, Wrap};

use crate::alerts::Key;
use crate::change::{Change, Panel};
use crate::machines::clean;
use crate::permissions::{self, SETS, Section, Ticks, accounts, permissions, summary, ticked, ticks};
use crate::sharing::{Answer, Ask, No, Shared, Terms, another_key, check_limits, print_of};
use crate::times;
use crate::ui::{BOLD, DIM, KEY, WARN, draw_titled, hints, step, steps};

/// Shares get used up, and are changed on other devices.
const AGAIN: Duration = Duration::from_secs(30);

const LASTS: [(&str, i64); 6] = [
    ("For 30 minutes", 1800),
    ("For 1 hour", 3600),
    ("For 2 hours", 7200),
    ("For 8 hours", 28_800),
    ("For 1 day", 86_400),
    ("For 1 week", 604_800),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Term {
    /// As it was.
    Same(Option<i64>),
    Forever,
    /// One of [`LASTS`].
    For(usize),
    Until(i64),
}

/// What a line of the list is about.
#[derive(Debug, Clone, PartialEq)]
enum On {
    Share(String),
    New,
    /// By its place.
    Group(usize),
    Waiting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Item {
    Change,
    Longer,
    Take,
}

/// What's being typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Into {
    Until,
    From,
    Account,
}

enum Step {
    Lines,
    Sets(TableState),
    Ticks { at: usize, scroll: TableState },
    Lasts(TableState),
    Starts(TableState),
    Type { into: Into, text: String, why: Option<String> },
}

struct Form {
    email: String,
    /// In place of one there is.
    before: bool,
    may: Ticks,
    /// Accounts there are ticks for, perhaps none of them ticked.
    names: BTreeSet<String>,
    term: Term,
    from: Option<i64>,
    once: bool,
    at: usize,
    step: Step,
    /// It's on its way.
    sent: bool,
}

#[derive(Default)]
enum Open {
    #[default]
    List,
    Menu {
        share: String,
        at: TableState,
    },
    Who {
        text: String,
        why: Option<String>,
    },
    Form(Box<Form>),
}

/// What's left to ask the person once the relay answered.
pub enum Then {
    Code(Ask),
    Sure(Panel),
}

#[derive(Default)]
pub struct Access {
    shared: Option<Shared>,
    /// Why the relay didn't say.
    pub unread: Option<String>,
    asked: Option<Instant>,
    asks: Vec<Ask>,
    at: usize,
    lines: TableState,
    open: Open,
    /// How the last thing went, for the page to say.
    pub note: Option<String>,
}

fn yes_no(yes: bool) -> String {
    if yes { "Yes" } else { "No" }.into()
}

fn ticks_in(sections: &[Section]) -> impl Iterator<Item = (&permissions::Tick, &Section)> {
    sections.iter().flat_map(|section| section.ticks.iter().map(move |tick| (tick, section)))
}

impl Form {
    fn new(email: String, machine: &Machine, most: &Permissions) -> Self {
        Self {
            email,
            before: false,
            may: permissions::first(machine, most),
            names: BTreeSet::new(),
            term: Term::Forever,
            from: None,
            once: false,
            at: 0,
            step: Step::Lines,
            sent: false,
        }
    }

    fn of(share: &Share) -> Self {
        let may = ticks(&share.permissions);
        Self {
            email: share.address.clone(),
            before: true,
            names: accounts(&may),
            may,
            term: Term::Same(share.until),
            from: share.from,
            once: share.once,
            at: 0,
            step: Step::Lines,
            sent: false,
        }
    }

    fn terms(&self, now: i64) -> Result<Terms, String> {
        let until = match self.term {
            Term::Same(until) => until,
            Term::Forever => None,
            Term::For(at) => Some(self.from.unwrap_or(0).max(now) + LASTS[at].1),
            Term::Until(until) => Some(until),
        };
        check_limits(self.from, until, now)?;
        if self.may.is_empty() {
            return Err("choose what they may do".into());
        }
        Ok(Terms { email: self.email.clone(), may: permissions(&self.may), from: self.from, until, once: self.once })
    }

    fn lasts(&self, now: i64) -> String {
        match self.term {
            Term::Same(None) | Term::Forever => "Until revoked".into(),
            Term::For(at) => LASTS[at].0.into(),
            Term::Same(Some(until)) | Term::Until(until) => format!("Until {}", times::shown(until, now)),
        }
    }

    fn starts(&self, now: i64) -> String {
        self.from.filter(|from| *from > now).map_or_else(|| "Now".into(), |from| times::shown(from, now))
    }

    fn lines(&self, machine: &Machine, now: i64) -> [(&'static str, String); 5] {
        let send = match (self.sent, self.before) {
            (true, _) => "Signing…",
            (false, true) => "Save",
            (false, false) => "Share it",
        };
        [
            ("What they may do", summary(&self.may, machine)),
            ("For how long", self.lasts(now)),
            ("Starts", self.starts(now)),
            ("One visit only", yes_no(self.once)),
            (send, String::new()),
        ]
    }

    /// Of what's open, for the cursor.
    fn len(&self, machine: &Machine) -> usize {
        match &self.step {
            Step::Lines => 5,
            Step::Sets(_) => permissions::sets(machine).len() + 1,
            // And another account.
            Step::Ticks { .. } => ticks_in(&permissions::sections(machine, &self.names)).count() + 1,
            Step::Lasts(_) => LASTS.len() + 2,
            Step::Starts(_) => 2,
            Step::Type { .. } => 0,
        }
    }

    fn typing(into: Into) -> Step {
        Step::Type { into, text: String::new(), why: None }
    }

    /// Done with what's open.
    fn back(&mut self) {
        self.step = match &self.step {
            Step::Type { into: Into::Account, .. } => Step::Ticks { at: 0, scroll: TableState::default() },
            _ => Step::Lines,
        };
    }

    fn type_in(&mut self, key: KeyCode, machine: &Machine, now: i64) {
        let Step::Type { into, text, why } = &mut self.step else { return };
        match key {
            KeyCode::Esc => self.back(),
            KeyCode::Char(one) => text.push(one),
            KeyCode::Backspace => drop(text.pop()),
            KeyCode::Enter if *into == Into::Account => {
                let name = text.trim().to_owned();
                if let Some(problem) = permissions::name_problem(&name) {
                    *why = Some(problem.into());
                    return;
                }
                let whose = format!("@account:{name}");
                self.names.insert(name);
                // At the first of its own.
                let sections = permissions::sections(machine, &self.names);
                let at = ticks_in(&sections).position(|(tick, _)| tick.id.ends_with(&whose)).unwrap_or(0);
                self.step = Step::Ticks { at, scroll: TableState::default() };
            }
            KeyCode::Enter => match times::at(text, now) {
                Ok(at) if at <= now => *why = Some("That's over already.".into()),
                Ok(at) => {
                    if *into == Into::Until {
                        self.term = Term::Until(at);
                    } else {
                        self.from = Some(at);
                    }
                    self.step = Step::Lines;
                }
                Err(problem) => *why = Some(problem),
            },
            _ => {}
        }
    }

    /// What's to be sent, or what to say.
    fn key(&mut self, key: KeyCode, machine: &Machine, most: &Permissions, now: i64) -> Result<Option<Ask>, String> {
        if matches!(self.step, Step::Type { .. }) {
            self.type_in(key, machine, now);
            return Ok(None);
        }
        let len = self.len(machine);
        if let Some(by) = steps(key) {
            match &mut self.step {
                Step::Lines => self.at = self.at.saturating_add_signed(by).min(len - 1),
                Step::Ticks { at, .. } => *at = at.saturating_add_signed(by).min(len - 1),
                Step::Sets(at) | Step::Lasts(at) | Step::Starts(at) => step(at, len, by),
                Step::Type { .. } => {}
            }
            return Ok(None);
        }
        if matches!(key, KeyCode::Esc | KeyCode::Backspace | KeyCode::Left) {
            self.back();
            return Ok(None);
        }
        if !matches!(key, KeyCode::Enter | KeyCode::Char(' ')) || self.sent {
            return Ok(None);
        }
        let first = || TableState::default().with_selected(Some(0));
        match &mut self.step {
            Step::Lines => match self.at {
                0 => {
                    let at = permissions::sets(machine).iter().position(|(_, all)| *all == self.may);
                    let at = at.unwrap_or(len.min(permissions::sets(machine).len()));
                    self.step = Step::Sets(TableState::default().with_selected(Some(at)));
                }
                1 => self.step = Step::Lasts(first()),
                2 => self.step = Step::Starts(first()),
                3 => self.once ^= true,
                _ => {
                    let terms = self.terms(now)?;
                    self.sent = true;
                    return Ok(Some(Ask::Give { terms, trust: None }));
                }
            },
            Step::Sets(at) => match permissions::sets(machine).into_iter().nth(at.selected().unwrap_or(0)) {
                Some((_, all)) if !most.includes(&permissions(&all)) => return Err("That's more than you have yourself.".into()),
                Some((_, all)) => {
                    self.may = all;
                    self.step = Step::Lines;
                }
                None => self.step = Step::Ticks { at: 0, scroll: TableState::default() },
            },
            Step::Ticks { at, .. } => {
                let sections = permissions::sections(machine, &self.names);
                let Some((tick, _)) = ticks_in(&sections).nth(*at) else {
                    self.step = Self::typing(Into::Account);
                    return Ok(None);
                };
                let on = permissions::has(&self.may, &tick.id);
                if permissions::implied(&self.may, &tick.id) {
                    return Err("It's in \"As any account\", and goes with that.".into());
                }
                let next = ticked(&self.may, &tick.id, !on);
                // What it needs comes along.
                if !on && !most.includes(&permissions(&next)) && !most.has(&tick.id) {
                    return Err("That's more than you have yourself.".into());
                }
                self.may = next;
            }
            Step::Lasts(at) => {
                let at = at.selected().unwrap_or(0);
                match at.checked_sub(1) {
                    None => self.term = Term::Forever,
                    Some(at) if at < LASTS.len() => self.term = Term::For(at),
                    Some(_) => {
                        self.step = Self::typing(Into::Until);
                        return Ok(None);
                    }
                }
                self.step = Step::Lines;
            }
            Step::Starts(at) => {
                if at.selected() == Some(1) {
                    self.step = Self::typing(Into::From);
                } else {
                    (self.from, self.step) = (None, Step::Lines);
                }
            }
            Step::Type { .. } => {}
        }
        Ok(None)
    }

    fn draw(&mut self, frame: &mut Frame, area: Rect, machine: &Machine, shared: &Shared, now: i64) {
        let most = shared.most(now);
        let title = format!("{} with {}", if self.before { "Shared" } else { "Share it" }, clean(&self.email));
        let [list, _, below] = Layout::vertical([Constraint::Min(0), Constraint::Length(1), Constraint::Length(3)]).areas(area);
        let one = |label: String| (true, Row::new([label, String::new()]));
        let head = |text: &str| (false, Row::new([Line::styled(text.to_owned(), BOLD)]));
        let mut whole = TableState::default();
        let (rows, chosen, scroll, about) = match &mut self.step {
            Step::Type { into, text, why } => {
                let (title, hint) = match into {
                    Into::Until => ("Until when", "Like 18:00, or 2027-03-01 18:00."),
                    Into::From => ("From when", "Like 18:00, or 2027-03-01 18:00."),
                    Into::Account => ("Another of the computer's accounts", "Like kim, or CORP\\kim."),
                };
                return draw_typing(frame, area, title, hint, text, why.as_deref());
            }
            Step::Lines => {
                let mut rows = vec![head(&title)];
                let lines = self.lines(machine, now);
                rows.extend(lines.into_iter().map(|(label, value)| (true, Row::new([format!("  {label}"), value]))));
                let terms = self.terms(now);
                let about = match terms {
                    Err(why) => vec![Line::styled(format!("Not yet: {why}."), WARN)],
                    Ok(terms) if shared.takes_another(&terms, now) => {
                        vec![Line::styled("A second person has to agree to it, under Fleets in the dashboard.", WARN)]
                    }
                    Ok(_) if self.at == 3 => vec![Line::styled("It's over once they leave for more than a minute.", DIM)],
                    Ok(_) => vec![Line::styled("They need an account on this relay. What the machine allows still has the last word.", DIM)],
                };
                (rows, self.at, &mut whole, about)
            }
            Step::Sets(at) => {
                let sets = permissions::sets(machine);
                let chosen = at.selected().unwrap_or(0);
                let about = sets.get(chosen).map_or("Each thing by itself, and as which of the computer's accounts.", |(set, _)| set.hint);
                let mut rows = vec![head("What they may do")];
                rows.extend(sets.iter().map(|(set, all)| {
                    let style = if most.includes(&permissions(all)) { Style::new() } else { DIM };
                    (true, Row::new([format!("  {}", set.label)]).style(style))
                }));
                rows.push(one("  Custom…".into()));
                (rows, chosen, &mut whole, vec![Line::styled(about, DIM)])
            }
            Step::Ticks { at, scroll } => {
                let sections = permissions::sections(machine, &self.names);
                let about = ticks_in(&sections).nth(*at).map_or_else(
                    || vec![Line::styled("One by its name, signed in or not. On a server, where nobody is signed in, name one.", DIM)],
                    |(tick, section)| vec![Line::raw(tick.hint), Line::styled(section.hint, DIM)],
                );
                let mut rows = Vec::new();
                for section in &sections {
                    rows.push(head(&section.name));
                    rows.extend(section.ticks.iter().map(|tick| {
                        let on = permissions::has(&self.may, &tick.id);
                        let fixed = permissions::implied(&self.may, &tick.id) || !on && !most.has(&tick.id);
                        let style = if fixed { DIM } else { Style::new() };
                        (true, Row::new([format!("  [{}] {}", if on { "x" } else { " " }, tick.label)]).style(style))
                    }));
                }
                rows.push(one("Another account…".into()));
                (rows, *at, scroll, about)
            }
            Step::Lasts(at) => {
                let mut rows = vec![head("For how long"), one("  Until revoked".into())];
                rows.extend(LASTS.iter().map(|(label, _)| one(format!("  {label}"))));
                rows.push(one("  Until a set time…".into()));
                (rows, at.selected().unwrap_or(0), &mut whole, Vec::new())
            }
            Step::Starts(at) => {
                let rows = vec![head("Starts"), one("  Now".into()), one("  Later…".into())];
                (rows, at.selected().unwrap_or(0), &mut whole, Vec::new())
            }
        };
        draw_titled(frame, list, rows, &[Constraint::Fill(1), Constraint::Fill(1)], chosen, scroll);
        frame.render_widget(Paragraph::new(about).wrap(Wrap { trim: true }), below);
    }
}

fn draw_typing(frame: &mut Frame, area: Rect, title: &str, hint: &str, text: &str, why: Option<&str>) {
    let typed = Line::from(vec![Span::styled("> ", KEY), Span::raw(clean(text)), Span::raw("_")]);
    let mut lines = vec![Line::styled(title, BOLD), Line::styled(hint, DIM), Line::raw(""), typed];
    lines.extend(why.iter().flat_map(|why| [Line::raw(""), Line::styled(*why, WARN)]));
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), area);
}

impl Access {
    /// What to ask the relay now.
    pub fn asks(&mut self, open: bool) -> Vec<Ask> {
        if open && self.asked.is_none_or(|asked| asked.elapsed() >= AGAIN) {
            self.asked = Some(Instant::now());
            self.asks.push(Ask::Look);
        }
        std::mem::take(&mut self.asks)
    }

    pub fn push(&mut self, ask: Ask) {
        self.asks.push(ask);
    }

    /// Only what came after it is asked for.
    pub fn known(&self) -> Option<List> {
        self.shared.as_ref().map(|shared| shared.list.clone())
    }

    pub fn retry(&mut self) {
        if self.unread.take().is_some() {
            self.asked = None;
        }
    }

    pub fn answered(&mut self, answer: Answer) -> Option<Then> {
        let Answer { ask, shared, done, .. } = answer;
        // One that was asked for before a change may come after it.
        let newest = self.shared.as_ref().map_or(0, |known| known.list.fleet.number);
        if let Some(shared) = shared.filter(|shared| shared.list.fleet.number >= newest) {
            (self.shared, self.unread) = (Some(shared), None);
        }
        let looked = ask == Ask::Look;
        if let (Open::Form(form), false) = (&mut self.open, looked) {
            form.sent = false;
        }
        match (done, ask) {
            (Ok(_), Ask::Look) => {}
            (Ok(said), _) => (self.open, self.note) = (Open::List, Some(said)),
            (Err(No::Code), ask) => return Some(Then::Code(ask)),
            (Err(No::Key { email, first, now }), Ask::Give { terms, .. }) => {
                let lines = another_key(&email, &first, &now);
                let change = Change::Access(Ask::Give { terms, trust: Some(now) });
                return Some(Then::Sure(Panel::Sure { title: "Did they confirm the new key?".into(), lines, change }));
            }
            (Err(No::Because(why)), Ask::Look) => self.unread = Some(why),
            (Err(No::Because(why)), _) => self.note = Some(format!("Not done: {why}.")),
            (Err(No::Key { .. }), _) => {}
        }
        None
    }

    fn share(&self, id: &str) -> Option<Share> {
        self.shared.as_ref()?.shares().into_iter().find(|share| share.id == id)
    }

    fn items(&self, share: &Share, now: i64) -> Vec<(Item, &'static str)> {
        if !self.shared.as_ref().is_some_and(|shared| shared.may_change(share, now)) {
            return Vec::new();
        }
        let longer = share.until.is_some().then_some((Item::Longer, "An hour longer"));
        [Some((Item::Change, "Change it")), longer, Some((Item::Take, "Take it back"))].into_iter().flatten().collect()
    }

    /// Every line, or a title that the cursor skips.
    fn rows(&self, machine: &Machine, now: i64) -> Vec<(Option<On>, [String; 4])> {
        let Some(shared) = &self.shared else { return Vec::new() };
        let title = |text: &str| (None, [text.to_owned(), String::new(), String::new(), String::new()]);
        let mut rows = vec![title("Shared with")];
        for share in shared.shares() {
            let mark = if shared.is_another_key(&share) {
                "other key"
            } else if shared.is_over(&share, now) {
                "over"
            } else if share.from.is_some_and(|from| from > now) {
                "scheduled"
            } else {
                ""
            };
            let may = summary(&ticks(&share.permissions), machine);
            let when = times::limits(share.from, share.until, share.once, now);
            rows.push((Some(On::Share(share.id)), [format!("  {}", clean(&share.address)), may, when, mark.into()]));
        }
        for (by, whom) in shared.proposals() {
            rows.push((Some(On::Waiting), [format!("  {whom}"), format!("proposed by {by}"), "once a second person agrees".into(), String::new()]));
        }
        if machine.permissions.has(may::SHARE) {
            rows.push((Some(On::New), ["  Share with someone…".into(), String::new(), String::new(), String::new()]));
        } else if rows.len() == 1 {
            rows.push(title("  Nobody by itself."));
        }
        let groups = shared.groups();
        if !groups.is_empty() {
            rows.push(title("Groups that reach it"));
        }
        for (at, group) in groups.into_iter().enumerate() {
            let by = group.from.map_or_else(|| "this machine".into(), |from| format!("through {from}"));
            let count = group.people.len();
            let people = format!("{count} {}", if count == 1 { "person" } else { "people" });
            rows.push((Some(On::Group(at)), [format!("  {}", group.name), summary(&ticks(&group.may), machine), by, people]));
        }
        if !machine.waiting.is_empty() {
            rows.push(title("Doesn't count yet"));
        }
        for change in machine.waiting.iter().rev() {
            let what = match &change.people[..] {
                [] => "Settings that allow more".into(),
                [one] => format!("{} may do more", clean(one)),
                [one, others @ ..] => format!("{} and {} more may do more", clean(one), others.len()),
            };
            let when = change.until.map_or_else(|| "once accepted there".into(), |until| format!("from {}", times::shown(until, now)));
            rows.push((Some(On::Waiting), [format!("  {what}"), format!("by {}", clean(&change.by)), when, String::new()]));
        }
        rows
    }

    /// What's worth saying of a line.
    fn about(&self, on: &On) -> Vec<Line<'static>> {
        match on {
            On::Share(id) => self.share(id).map(|share| about_share(&share)).unwrap_or_default(),
            On::New => vec![Line::styled("One person, on this machine. For a team, make a group under Fleets in the dashboard.", DIM)],
            On::Group(at) => {
                let people = self.shared.as_ref().and_then(|shared| shared.groups().into_iter().nth(*at)).map(|group| group.people);
                let people: Vec<_> = people.iter().flatten().map(|one| clean(one)).collect();
                let people = if people.is_empty() { "Nobody is in it.".into() } else { people.join(", ") };
                vec![Line::styled(people, DIM), Line::styled("It's changed under Fleets in the dashboard.", DIM)]
            }
            On::Waiting => vec![Line::styled(
                "The machine waits with new access. To have it now, someone there accepts it: hawk-setup on Windows, sudo hawk-agent waiting on Linux.",
                DIM,
            )],
        }
    }

    pub fn key(&mut self, key: KeyCode, machine: &Machine) -> Key {
        let now = crate::now();
        let Some(shared) = &self.shared else { return Key::Other };
        match std::mem::take(&mut self.open) {
            Open::List => self.list_key(key, machine, now),
            Open::Who { text, why } => {
                self.open = who_key(key, text, why, shared, machine, now);
                Key::Done
            }
            Open::Menu { share: id, mut at } => {
                let Some(share) = self.share(&id) else { return Key::Done };
                let items = self.items(&share, now);
                if let Some(by) = steps(key) {
                    step(&mut at, items.len(), by);
                } else if matches!(key, KeyCode::Enter | KeyCode::Char(' ')) {
                    if let Some((item, _)) = items.get(at.selected().unwrap_or(0)) {
                        return self.choose(*item, &share, now);
                    }
                } else if matches!(key, KeyCode::Esc | KeyCode::Backspace | KeyCode::Left) {
                    return Key::Done;
                }
                self.open = Open::Menu { share: id, at };
                Key::Done
            }
            Open::Form(mut form) => {
                if matches!(form.step, Step::Lines) && matches!(key, KeyCode::Esc | KeyCode::Backspace | KeyCode::Left) {
                    return Key::Done;
                }
                match form.key(key, machine, &shared.most(now), now) {
                    Ok(ask) => self.asks.extend(ask),
                    Err(why) => self.note = Some(why),
                }
                self.open = Open::Form(form);
                Key::Done
            }
        }
    }

    fn list_key(&mut self, key: KeyCode, machine: &Machine, now: i64) -> Key {
        let lines: Vec<On> = self.rows(machine, now).into_iter().filter_map(|(on, _)| on).collect();
        if let Some(by) = steps(key) {
            self.at = self.at.saturating_add_signed(by).min(lines.len().saturating_sub(1));
            return Key::Done;
        }
        if !matches!(key, KeyCode::Enter | KeyCode::Char(' ')) {
            return Key::Other;
        }
        match lines.get(self.at) {
            Some(On::Share(id)) => self.open = Open::Menu { share: id.clone(), at: TableState::default().with_selected(Some(0)) },
            Some(On::New) => self.open = Open::Who { text: String::new(), why: None },
            _ => {}
        }
        Key::Done
    }

    fn choose(&mut self, item: Item, share: &Share, now: i64) -> Key {
        match item {
            Item::Change => self.open = Open::Form(Box::new(Form::of(share))),
            Item::Longer => {
                let terms = Terms {
                    email: share.address.clone(),
                    may: share.permissions.clone(),
                    from: share.from,
                    until: share.until.map(|until| until.max(now) + 3600),
                    once: share.once,
                };
                self.note = Some("Signing…".into());
                self.asks.push(Ask::Give { terms, trust: None });
            }
            Item::Take => {
                let title = format!("Take back {}'s access?", clean(&share.address));
                let lines = vec!["It counts at once, even if they're there right now.".into()];
                return Key::Sure(Panel::Sure { title, lines, change: Change::Access(Ask::Take { share: share.id.clone() }) });
            }
        }
        Key::Done
    }

    pub fn draw(&mut self, frame: &mut Frame, area: Rect, machine: &Machine, now: i64) {
        let Some(shared) = &self.shared else {
            let text = self.unread.as_ref().map_or_else(|| "Asking the relay…".into(), |why| format!("The relay can't be asked who has it: {why}"));
            return frame.render_widget(Paragraph::new(text).wrap(Wrap { trim: true }), area);
        };
        let [list, _, below] = Layout::vertical([Constraint::Min(0), Constraint::Length(1), Constraint::Length(4)]).areas(area);
        match &mut self.open {
            Open::List => {}
            Open::Who { text, why } => {
                let hint = "They need an account on this relay, and to have signed in once.";
                return draw_typing(frame, area, "Their account's email", hint, text, why.as_deref());
            }
            Open::Form(form) => return form.draw(frame, area, machine, shared, now),
            Open::Menu { share, at } => {
                let (id, chosen) = (share.clone(), at.selected().unwrap_or(0));
                if let Some(share) = self.share(&id) {
                    let mut rows = vec![(false, Row::new([Line::styled(clean(&share.address), BOLD)]))];
                    rows.extend(self.items(&share, now).into_iter().map(|(_, label)| (true, Row::new([format!("  {label}")]))));
                    draw_titled(frame, list, rows, &[Constraint::Fill(1)], chosen, &mut TableState::default());
                    return frame.render_widget(Paragraph::new(about_share(&share)).wrap(Wrap { trim: true }), below);
                }
                // It's gone meanwhile.
                self.open = Open::List;
            }
        }
        let all = self.rows(machine, now);
        let lines: Vec<&On> = all.iter().filter_map(|(on, _)| on.as_ref()).collect();
        self.at = self.at.min(lines.len().saturating_sub(1));
        let about = lines.get(self.at).map(|on| self.about(on)).unwrap_or_default();
        let rows = all.iter().map(|(on, [who, may, when, mark])| {
            let style = if on.is_none() && !who.starts_with(' ') { BOLD } else { Style::new() };
            let tone = if mark == "other key" { WARN } else { DIM };
            let cells = [Line::raw(who.clone()), Line::raw(may.clone()), Line::raw(when.clone()), Line::styled(mark.clone(), tone)];
            (on.is_some(), Row::new(cells).style(style))
        });
        let widths = [Constraint::Fill(4), Constraint::Fill(4), Constraint::Fill(4), Constraint::Length(9)];
        draw_titled(frame, list, rows.collect(), &widths, self.at, &mut self.lines);
        frame.render_widget(Paragraph::new(about).wrap(Wrap { trim: true }), below);
    }

    /// Those of something that has the keys to itself, or those to add.
    pub fn hints(&self) -> Result<Line<'static>, Vec<(&'static str, &'static str)>> {
        let choose = [("Enter", "choose"), ("Esc", "back")];
        Ok(match &self.open {
            Open::List if self.shared.is_some() => return Err(vec![("Enter", "open")]),
            Open::List => return Err(Vec::new()),
            Open::Menu { .. } => hints(&choose),
            Open::Who { .. } => hints(&[("Enter", "done"), ("Esc", "cancel")]),
            Open::Form(form) => match form.step {
                Step::Type { .. } => hints(&[("Enter", "done"), ("Esc", "cancel")]),
                Step::Ticks { .. } => hints(&[("Space", "tick"), ("Esc", "done")]),
                _ => hints(&choose),
            },
        })
    }
}

fn who_key(key: KeyCode, mut text: String, why: Option<String>, shared: &Shared, machine: &Machine, now: i64) -> Open {
    match key {
        KeyCode::Esc => return Open::List,
        KeyCode::Char(one) => text.push(one),
        KeyCode::Backspace => drop(text.pop()),
        KeyCode::Enter => {
            let email = text.trim().to_lowercase();
            let problem = if !email.contains('@') {
                "Type the whole address, like sam@example.com."
            } else if email == shared.list.fleet.owner_address {
                "That's the fleet's owner, who may do everything already."
            } else {
                let before = shared.shares().into_iter().find(|share| share.address == email);
                let form = before.map_or_else(|| Form::new(email, machine, &shared.most(now)), |share| Form::of(&share));
                return Open::Form(Box::new(form));
            };
            return Open::Who { text, why: Some(problem.into()) };
        }
        _ => {}
    }
    Open::Who { text, why }
}

/// All of it, and the key to compare.
fn about_share(share: &Share) -> Vec<Line<'static>> {
    let all = share.permissions.iter().collect::<Vec<_>>().join(", ");
    let whole = SETS.iter().find(|set| set.all() == ticks(&share.permissions));
    let may = whole.map_or_else(|| clean(&all), |set| format!("{}: {}", set.label, set.hint));
    vec![
        Line::styled(may, DIM),
        Line::styled(format!("Their key, which is under Settings in their dashboard: {}", print_of(&share.person)), DIM),
    ]
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use super::*;
    use crate::machines::tests::machine;
    use crate::sharing::tests::shared;

    fn owned() -> Machine {
        let mut pc = machine("PC", true);
        pc.permissions = Permissions::everything();
        pc
    }

    fn start() -> Access {
        let mut access = Access::default();
        assert_eq!(access.asks(true), [Ask::Look]);
        assert!(access.asks(true).is_empty());
        let answer = Answer { ask: Ask::Look, shared: Some(shared()), met: None, done: Ok(String::new()) };
        assert!(access.answered(answer).is_none());
        access
    }

    fn press(access: &mut Access, keys: &str) {
        for key in keys.chars() {
            let key = match key {
                '\n' => KeyCode::Enter,
                '^' => KeyCode::Esc,
                key => KeyCode::Char(key),
            };
            access.key(key, &owned());
        }
    }

    fn drawn(access: &mut Access, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| access.draw(frame, frame.area(), &owned(), 50)).unwrap();
        terminal.backend().to_string()
    }

    fn given(access: &mut Access) -> Terms {
        match access.asks(false).pop() {
            Some(Ask::Give { terms, trust: None }) => terms,
            other => panic!("it isn't shared: {other:?}"),
        }
    }

    #[test]
    fn everyone_who_has_it() {
        let mut access = start();
        let text = drawn(&mut access, 110, 16);
        for line in ["alex@example.com", "until revoked", "other key", "Share with someone…", "Technicians", "through Company", "1 person"] {
            assert!(text.contains(line), "{line}:\n{text}");
        }
        press(&mut access, "jjj");
        assert!(drawn(&mut access, 110, 16).contains("under Fleets"));
        for keys in ["", "g\n", "^jj\n", "a@b\n", "\n", "jjjjjj\n", "GG"] {
            press(&mut access, keys);
            for (width, height) in [(1, 1), (20, 5), (200, 60)] {
                drawn(&mut access, width, height);
            }
        }
    }

    #[test]
    fn sharing_with_someone_new() {
        let mut access = start();
        press(&mut access, "jj\nnew\n");
        assert!(drawn(&mut access, 80, 20).contains("whole address"));
        press(&mut access, "@example.com\n");
        // Full control, for 2 hours, one visit.
        press(&mut access, "\njjjj\nj\njjj\njj\n");
        let text = drawn(&mut access, 80, 20);
        assert!(text.contains("Full control") && text.contains("For 2 hours") && text.contains("Yes"), "{text}");
        press(&mut access, "j\n\n");
        let terms = given(&mut access);
        assert!(access.asks(false).is_empty(), "it's sent once");
        assert_eq!((terms.email.as_str(), terms.from, terms.once), ("new@example.com", None, true));
        assert!(terms.may.has("terminal.open@user") && !terms.may.has("terminal.open@system"));
        assert!((7195..=7205).contains(&(terms.until.unwrap() - crate::now())));
        // It stays to be corrected, until it's done.
        let ask = Ask::Give { terms, trust: None };
        let answer = |done| Answer { ask: ask.clone(), shared: None, met: None, done };
        access.answered(answer(Err(No::Because("no account".into()))));
        assert!(access.note.take().unwrap().contains("no account") && matches!(access.open, Open::Form(_)));
        assert!(matches!(access.answered(answer(Err(No::Code))), Some(Then::Code(_))));
        let other = No::Key { email: "new@example.com".into(), first: "AAAA".into(), now: "BBBB".into() };
        let Some(Then::Sure(Panel::Sure { change, .. })) = access.answered(answer(Err(other))) else { panic!("it doesn't ask") };
        assert!(matches!(change, Change::Access(Ask::Give { trust: Some(key), .. }) if key == "BBBB"));
        access.answered(answer(Ok("Done.".into())));
        assert!(matches!(access.open, Open::List));
    }

    #[test]
    fn each_thing_by_itself() {
        let mut access = start();
        press(&mut access, "jj\nnew@example.com\n\nG\n");
        press(&mut access, " G\n");
        press(&mut access, "root\n");
        assert!(drawn(&mut access, 80, 20).contains("ticks of its own"));
        press(&mut access, "^G\nweb\n ");
        assert!(drawn(&mut access, 80, 30).contains("As web"));
        let mut access = start();
        press(&mut access, "jj\nnew@example.com\n\nG\n G\nweb\n ^G\n");
        let terms = given(&mut access);
        assert_eq!(terms.may.to_string(), "terminal.open@account:web");
    }

    #[test]
    fn changing_one_and_taking_it_back() {
        let mut access = start();
        press(&mut access, "\nj\n");
        let terms = given(&mut access);
        assert_eq!(terms.may.to_string(), "power.lock,terminal.open@user");
        assert!(terms.until.unwrap() > crate::now() + 3590);
        // Over since long ago, so it needs another end.
        press(&mut access, "\n\nG\n");
        assert!(access.note.take().unwrap().contains("over before it starts"));
        press(&mut access, "gj\n\nG\n");
        assert_eq!(given(&mut access).until, None);
        press(&mut access, "^j\n");
        press(&mut access, "j");
        let Key::Sure(Panel::Sure { title, change, .. }) = access.key(KeyCode::Enter, &owned()) else { panic!("it doesn't ask") };
        assert!(title.contains("sam@example.com"));
        assert_eq!(change, Change::Access(Ask::Take { share: "s".into() }));
    }

    #[test]
    fn nobody_gives_more_than_they_have() {
        let (pc, mut form) = (owned(), Form::new("a@b".into(), &owned(), &Permissions::parse("power.lock").unwrap()));
        let most = Permissions::parse("power.lock").unwrap();
        assert!(form.may.is_empty());
        assert!(form.terms(0).is_err());
        form.step = Step::Sets(TableState::default().with_selected(Some(0)));
        assert!(form.key(KeyCode::Enter, &pc, &most, 0).unwrap_err().contains("more than you"));
        form.step = Step::Ticks { at: 0, scroll: TableState::default() };
        assert!(form.key(KeyCode::Enter, &pc, &most, 0).unwrap_err().contains("more than you"));
        let lock = ticks_in(&permissions::sections(&pc, &BTreeSet::new())).position(|(tick, _)| tick.id == "power.lock").unwrap();
        form.step = Step::Ticks { at: lock, scroll: TableState::default() };
        assert_eq!(form.key(KeyCode::Enter, &pc, &most, 0), Ok(None));
        assert_eq!(form.terms(0).unwrap().may, most);
    }
}
