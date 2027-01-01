//! Parts of the forms that give somebody something, whether that's one
//! machine or a group: what they may do, and from when until when.

use std::collections::BTreeSet;

use hawk_client::fleet::Permissions;
use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Row, TableState, Wrap};

use crate::machines::clean;
use crate::permissions::{self, Section, Tick, Ticks, Where, accounts, permissions, ticked};
use crate::sharing::check_limits;
use crate::times;
use crate::ui::{BOLD, DIM, KEY, WARN, draw_titled, hints, step, steps};

const LASTS: [(&str, i64); 6] = [
    ("For 30 minutes", 1800),
    ("For 1 hour", 3600),
    ("For 2 hours", 7200),
    ("For 8 hours", 28_800),
    ("For 1 day", 86_400),
    ("For 1 week", 604_800),
];

pub fn first() -> TableState {
    TableState::default().with_selected(Some(0))
}

pub fn is_enter(key: KeyCode) -> bool {
    matches!(key, KeyCode::Enter | KeyCode::Char(' '))
}

pub fn is_back(key: KeyCode) -> bool {
    matches!(key, KeyCode::Esc | KeyCode::Backspace | KeyCode::Left)
}

/// A title, and a line that the cursor stops at.
pub fn head<'a>(text: &str) -> (bool, Row<'a>) {
    (false, Row::new([Line::styled(text.to_owned(), BOLD)]))
}

pub fn one<'a>(label: &str) -> (bool, Row<'a>) {
    (true, Row::new([format!("  {label}")]))
}

/// A line over the list that isn't cut to its columns. What's left below it.
pub fn heading(frame: &mut Frame, area: Rect, text: String) -> Rect {
    let [top, rest] = Layout::vertical([Constraint::Length(2), Constraint::Min(0)]).areas(area);
    frame.render_widget(Line::styled(text, BOLD), top);
    rest
}

/// A line that's typed in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Typed {
    pub text: String,
    pub why: Option<String>,
}

impl Typed {
    pub fn with(text: &str) -> Self {
        Self { text: text.to_owned(), why: None }
    }

    /// What was typed, once it's done.
    pub fn key(&mut self, key: KeyCode) -> Option<String> {
        match key {
            KeyCode::Char(one) => self.text.push(one),
            KeyCode::Backspace => drop(self.text.pop()),
            KeyCode::Enter => return Some(self.text.trim().to_owned()),
            _ => {}
        }
        None
    }

    pub fn draw(&self, frame: &mut Frame, area: Rect, title: &str, hint: &str) {
        let typed = Line::from(vec![Span::styled("> ", KEY), Span::raw(clean(&self.text)), Span::raw("_")]);
        let mut lines = vec![Line::styled(title, BOLD), Line::styled(hint, DIM), Line::raw(""), typed];
        lines.extend(self.why.iter().flat_map(|why| [Line::raw(""), Line::styled(why.as_str(), WARN)]));
        frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), area);
    }
}

/// An address that can be looked up.
pub fn email(typed: &str) -> Result<String, String> {
    let email = typed.trim().to_lowercase();
    if email.contains('@') { Ok(email) } else { Err("Type the whole address, like sam@example.com.".into()) }
}

/// What came of a key.
#[derive(Debug, PartialEq, Eq)]
pub enum Did {
    Stay,
    Done,
    Say(&'static str),
}

const MORE: &str = "That's more than you have yourself.";

enum Picking {
    Sets(TableState),
    Ticks { at: usize, scroll: TableState },
    Account(Typed),
}

/// What they may do: a ready-made set, or a tick for each thing.
pub struct Picker {
    pub may: Ticks,
    /// Accounts there are ticks for, perhaps none of them ticked.
    names: BTreeSet<String>,
    step: Picking,
}

fn ticks_in(sections: &[Section]) -> impl Iterator<Item = (&Tick, &Section)> {
    sections.iter().flat_map(|section| section.ticks.iter().map(move |tick| (tick, section)))
}

impl Picker {
    pub fn new(may: &Ticks, on: Where) -> Self {
        let sets = permissions::sets(on);
        let at = sets.iter().position(|(_, all)| all == may).unwrap_or(sets.len());
        Self { may: may.clone(), names: accounts(may), step: Picking::Sets(TableState::default().with_selected(Some(at))) }
    }

    pub fn key(&mut self, key: KeyCode, on: Where, most: &Permissions) -> Did {
        match &mut self.step {
            Picking::Sets(at) => {
                let sets = permissions::sets(on);
                if let Some(by) = steps(key) {
                    // And "Custom".
                    step(at, sets.len() + 1, by);
                } else if is_back(key) {
                    return Did::Done;
                } else if is_enter(key) {
                    let Some((_, all)) = sets.into_iter().nth(at.selected().unwrap_or(0)) else {
                        self.step = Picking::Ticks { at: 0, scroll: TableState::default() };
                        return Did::Stay;
                    };
                    if !most.includes(&permissions(&all)) {
                        return Did::Say(MORE);
                    }
                    self.may = all;
                    return Did::Done;
                }
            }
            Picking::Ticks { at, .. } => {
                let sections = permissions::sections(on, &self.names);
                if let Some(by) = steps(key) {
                    // And another account.
                    *at = at.saturating_add_signed(by).min(ticks_in(&sections).count());
                } else if is_back(key) {
                    return Did::Done;
                } else if is_enter(key) {
                    let Some((tick, _)) = ticks_in(&sections).nth(*at) else {
                        self.step = Picking::Account(Typed::default());
                        return Did::Stay;
                    };
                    if permissions::implied(&self.may, &tick.id) {
                        return Did::Say("It's in \"As any account\", and goes with that.");
                    }
                    let add = !permissions::has(&self.may, &tick.id);
                    if add && !most.has(&tick.id) {
                        return Did::Say(MORE);
                    }
                    self.may = ticked(&self.may, &tick.id, add);
                }
            }
            Picking::Account(typed) => {
                if key == KeyCode::Esc {
                    self.step = Picking::Ticks { at: 0, scroll: TableState::default() };
                } else if let Some(name) = typed.key(key) {
                    if let Some(problem) = permissions::name_problem(&name) {
                        typed.why = Some(problem.into());
                        return Did::Stay;
                    }
                    let whose = format!("@account:{name}");
                    self.names.insert(name);
                    // At the first of its own.
                    let sections = permissions::sections(on, &self.names);
                    let at = ticks_in(&sections).position(|(tick, _)| tick.id.ends_with(&whose)).unwrap_or(0);
                    self.step = Picking::Ticks { at, scroll: TableState::default() };
                }
            }
        }
        Did::Stay
    }

    pub fn draw(&mut self, frame: &mut Frame, area: Rect, on: Where, most: &Permissions) {
        let [list, _, below] = Layout::vertical([Constraint::Min(0), Constraint::Length(1), Constraint::Length(3)]).areas(area);
        let mut whole = TableState::default();
        let (rows, chosen, scroll, about) = match &mut self.step {
            Picking::Account(typed) => return typed.draw(frame, area, "Another of the computer's accounts", "Like kim, or CORP\\kim."),
            Picking::Sets(at) => {
                let sets = permissions::sets(on);
                let chosen = at.selected().unwrap_or(0);
                let about = sets.get(chosen).map_or("Each thing by itself, and as which of the computer's accounts.", |(set, _)| set.hint);
                let mut rows = vec![head("What they may do")];
                rows.extend(sets.iter().map(|(set, all)| {
                    let style = if most.includes(&permissions(all)) { Style::new() } else { DIM };
                    (true, Row::new([format!("  {}", set.label)]).style(style))
                }));
                rows.push(one("Custom…"));
                (rows, chosen, &mut whole, vec![Line::styled(about, DIM)])
            }
            Picking::Ticks { at, scroll } => {
                let sections = permissions::sections(on, &self.names);
                let about = ticks_in(&sections).nth(*at).map_or_else(
                    || vec![Line::styled("One by its name, signed in or not. On a server, where nobody is signed in, name one.", DIM)],
                    |(tick, section)| vec![Line::raw(tick.hint), Line::styled(section.hint, DIM)],
                );
                let mut rows = Vec::new();
                for section in &sections {
                    rows.push(head(&section.name));
                    rows.extend(section.ticks.iter().map(|tick| {
                        let has = permissions::has(&self.may, &tick.id);
                        let fixed = permissions::implied(&self.may, &tick.id) || !has && !most.has(&tick.id);
                        let style = if fixed { DIM } else { Style::new() };
                        (true, Row::new([format!("  [{}] {}", if has { "x" } else { " " }, tick.label)]).style(style))
                    }));
                }
                rows.push((true, Row::new(["Another account…"])));
                (rows, *at, scroll, about)
            }
        };
        draw_titled(frame, list, rows, &[Constraint::Fill(1)], chosen, scroll);
        frame.render_widget(Paragraph::new(about).wrap(Wrap { trim: true }), below);
    }

    pub fn hints(&self) -> Line<'static> {
        match self.step {
            Picking::Sets(_) => hints(&[("Enter", "choose"), ("Esc", "back")]),
            Picking::Ticks { .. } => hints(&[("Space", "tick"), ("Esc", "done")]),
            Picking::Account(_) => hints(&[("Enter", "done"), ("Esc", "cancel")]),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Term {
    /// As it was.
    Same(Option<i64>),
    Forever,
    /// One of [`LASTS`].
    For(usize),
    Until(i64),
}

/// From when until when.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct When {
    term: Term,
    from: Option<i64>,
}

impl When {
    pub const ALWAYS: Self = Self { term: Term::Forever, from: None };

    pub fn same(from: Option<i64>, until: Option<i64>) -> Self {
        Self { term: Term::Same(until), from }
    }

    /// In unix seconds, or why they can't be that.
    pub fn limits(&self, now: i64) -> Result<(Option<i64>, Option<i64>), String> {
        let until = match self.term {
            Term::Same(until) => until,
            Term::Forever => None,
            Term::For(at) => Some(self.from.unwrap_or(0).max(now) + LASTS[at].1),
            Term::Until(until) => Some(until),
        };
        check_limits(self.from, until, now).map(|()| (self.from, until))
    }

    pub fn lasts(&self, now: i64) -> String {
        match self.term {
            Term::Same(None) | Term::Forever => "Until revoked".into(),
            Term::For(at) => LASTS[at].0.into(),
            Term::Same(Some(until)) | Term::Until(until) => format!("Until {}", times::shown(until, now)),
        }
    }

    pub fn starts(&self, now: i64) -> String {
        self.from.filter(|from| *from > now).map_or_else(|| "Now".into(), |from| times::shown(from, now))
    }
}

/// Chooses one of the two.
pub enum Clock {
    Lasts(TableState),
    Starts(TableState),
    Until(Typed),
    From(Typed),
}

impl Clock {
    /// True once it's done.
    pub fn key(&mut self, key: KeyCode, when: &mut When, now: i64) -> bool {
        let starts = matches!(self, Self::Starts(_) | Self::From(_));
        match self {
            Self::Lasts(at) | Self::Starts(at) => {
                if let Some(by) = steps(key) {
                    step(at, if starts { 2 } else { LASTS.len() + 2 }, by);
                } else if is_back(key) {
                    return true;
                } else if is_enter(key) {
                    match (starts, at.selected().unwrap_or(0)) {
                        (true, 0) => when.from = None,
                        (true, _) => {
                            *self = Self::From(Typed::default());
                            return false;
                        }
                        (false, 0) => when.term = Term::Forever,
                        (false, at) if at <= LASTS.len() => when.term = Term::For(at - 1),
                        (false, _) => {
                            *self = Self::Until(Typed::default());
                            return false;
                        }
                    }
                    return true;
                }
            }
            Self::Until(typed) | Self::From(typed) => {
                if key == KeyCode::Esc {
                    return true;
                }
                match typed.key(key).map(|text| times::at(&text, now)) {
                    None => {}
                    Some(Err(why)) => typed.why = Some(why),
                    Some(Ok(at)) if at <= now => typed.why = Some("That's over already.".into()),
                    Some(Ok(at)) => {
                        if starts {
                            when.from = Some(at);
                        } else {
                            when.term = Term::Until(at);
                        }
                        return true;
                    }
                }
            }
        }
        false
    }

    pub fn draw(&self, frame: &mut Frame, area: Rect) {
        const HINT: &str = "Like 18:00, or 2027-03-01 18:00.";
        let (rows, at) = match self {
            Self::Until(typed) => return typed.draw(frame, area, "Until when", HINT),
            Self::From(typed) => return typed.draw(frame, area, "From when", HINT),
            Self::Starts(at) => (vec![head("Starts"), one("Now"), one("Later…")], at),
            Self::Lasts(at) => {
                let mut rows = vec![head("For how long"), one("Until revoked")];
                rows.extend(LASTS.iter().map(|(label, _)| one(label)));
                rows.push(one("Until a set time…"));
                (rows, at)
            }
        };
        draw_titled(frame, area, rows, &[Constraint::Fill(1)], at.selected().unwrap_or(0), &mut TableState::default());
    }

    pub fn hints(&self) -> Line<'static> {
        match self {
            Self::Lasts(_) | Self::Starts(_) => hints(&[("Enter", "choose"), ("Esc", "back")]),
            Self::Until(_) | Self::From(_) => hints(&[("Enter", "done"), ("Esc", "cancel")]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::machines::tests::machine;

    #[test]
    fn nobody_gives_more_than_they_have() {
        let (pc, most) = (machine("PC", true), Permissions::parse("power.lock").unwrap());
        let on = Where::from(&pc);
        let mut picker = Picker::new(&Ticks::new(), on);
        // It starts at "Custom", with nothing of a set.
        assert_eq!(picker.key(KeyCode::Home, on, &most), Did::Stay);
        assert_eq!(picker.key(KeyCode::Enter, on, &most), Did::Say(MORE));
        picker.key(KeyCode::End, on, &most);
        assert_eq!(picker.key(KeyCode::Enter, on, &most), Did::Stay);
        assert_eq!(picker.key(KeyCode::Enter, on, &most), Did::Say(MORE));
        let lock = ticks_in(&permissions::sections(on, &BTreeSet::new())).position(|(tick, _)| tick.id == "power.lock").unwrap();
        for _ in 0..lock {
            picker.key(KeyCode::Down, on, &most);
        }
        assert_eq!(picker.key(KeyCode::Char(' '), on, &most), Did::Stay);
        assert_eq!(permissions(&picker.may), most);
        assert_eq!(picker.key(KeyCode::Esc, on, &most), Did::Done);
    }

    #[test]
    fn from_when_until_when() {
        let now = crate::now();
        let mut when = When::ALWAYS;
        assert_eq!(when.limits(now), Ok((None, None)));
        let mut clock = Clock::Starts(first());
        clock.key(KeyCode::Down, &mut when, now);
        assert!(!clock.key(KeyCode::Enter, &mut when, now));
        "2000-01-01 10:00".chars().for_each(|one| _ = clock.key(KeyCode::Char(one), &mut when, now));
        assert!(!clock.key(KeyCode::Enter, &mut when, now));
        assert!(matches!(&clock, Clock::From(typed) if typed.why.is_some()));
        when.from = Some(now + 1000);
        let mut clock = Clock::Lasts(first());
        clock.key(KeyCode::Down, &mut when, now);
        assert!(clock.key(KeyCode::Enter, &mut when, now));
        assert_eq!(when.limits(now), Ok((Some(now + 1000), Some(now + 2800))));
        assert!(When::same(None, Some(now - 1)).limits(now).is_err());
    }
}
