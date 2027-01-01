//! What the screens share.

use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Constraint, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Row, Table, TableState};

use crate::add::Place;
use crate::run::What;
use crate::schedules::Act;

pub const DIM: Style = Style::new().fg(Color::DarkGray);
pub const KEY: Style = Style::new().fg(Color::Cyan);
pub const WARN: Style = Style::new().fg(Color::Yellow);
pub const BOLD: Style = Style::new().add_modifier(Modifier::BOLD);

/// What a key asks for that a screen can't do itself.
#[derive(Debug, PartialEq, Eq)]
pub enum Effect {
    None,
    Quit,
    /// Skips the rest of the wait for the relay.
    Retry,
    /// A machine's page.
    Open(String),
    /// Back from it.
    Close,
    Terminal { machine: String, new: bool },
    /// Choose a script for these.
    Pick(Vec<String>),
    /// With how long it may wait for those that are off.
    Run { machines: Vec<String>, what: What, wait: Option<&'static str> },
    /// What was sent before.
    Runs,
    /// Has the machines say what they ran, for those.
    AskRuns,
    /// How one goes that its machines tell of, by its id.
    Show(String),
    /// The scripts that run by themselves.
    Schedules,
    /// Has the machines do something with those, and say which they have.
    Schedule(Act),
    /// The scripts that were saved, for the form of one.
    Saved,
    /// Choose what a new machine is for.
    New,
    /// Without a place, to their own fleet.
    Add { place: Option<Place>, profile: &'static str, setup_file: bool },
    /// Whether the open page's machine is theirs, to add it.
    Vouch,
    /// The fleets, with their groups; or one machine there.
    Fleets(Option<String>),
    /// The relay's own pages.
    Relay,
    /// Check this one, for the open page.
    Code(String),
}

/// Narrows a list down to what has all the words.
#[derive(Debug, Default)]
pub struct Search {
    pub text: String,
    pub typing: bool,
}

impl Search {
    /// Whether it was for this.
    pub fn takes(&mut self, key: KeyCode) -> bool {
        match key {
            KeyCode::Char('/') if !self.typing => self.typing = true,
            KeyCode::Char(typed) if self.typing => self.text.push(typed),
            KeyCode::Backspace if self.typing => drop(self.text.pop()),
            KeyCode::Esc if self.typing || !self.text.is_empty() => *self = Self::default(),
            KeyCode::Enter => {
                self.typing = false;
                return false;
            }
            _ => return false,
        }
        true
    }

    pub fn finds(&self, text: &str) -> bool {
        let text = text.to_lowercase();
        self.text.to_lowercase().split_whitespace().all(|word| text.contains(word))
    }

    /// Instead of the keys, while it's typed.
    pub fn line(&self) -> Option<Line<'_>> {
        self.typing.then(|| Line::from(vec![Span::styled("/", KEY), Span::raw(&self.text), Span::raw("_")]))
    }
}

/// How far a key goes in a list.
pub fn steps(key: KeyCode) -> Option<isize> {
    Some(match key {
        KeyCode::Down | KeyCode::Char('j') => 1,
        KeyCode::Up | KeyCode::Char('k') => -1,
        KeyCode::PageDown => 10,
        KeyCode::PageUp => -10,
        KeyCode::Home | KeyCode::Char('g') => isize::MIN,
        KeyCode::End | KeyCode::Char('G') => isize::MAX,
        _ => return None,
    })
}

pub fn step(table: &mut TableState, len: usize, by: isize) {
    let at = table.selected().unwrap_or(0).saturating_add_signed(by);
    table.select(len.checked_sub(1).map(|last| at.min(last)));
}

/// A list with titles in it, which the cursor skips. Each row says whether
/// it stops there; `chosen` counts only those.
pub fn draw_titled(frame: &mut Frame, area: Rect, rows: Vec<(bool, Row)>, widths: &[Constraint], chosen: usize, scroll: &mut TableState) {
    scroll.select(rows.iter().enumerate().filter(|(_, (stops, _))| *stops).nth(chosen).map(|(at, _)| at));
    if chosen == 0 {
        // The first one's title, too.
        *scroll.offset_mut() = 0;
    }
    let table = Table::new(rows.into_iter().map(|(_, row)| row), widths)
        .column_spacing(2)
        .row_highlight_style(Style::new().add_modifier(Modifier::REVERSED));
    frame.render_stateful_widget(table, area, scroll);
}

pub fn hints(all: &[(&'static str, &'static str)]) -> Line<'static> {
    spaced(all, 3)
}

fn spaced(all: &[(&'static str, &'static str)], gap: usize) -> Line<'static> {
    all.iter().flat_map(|(key, does)| [Span::styled(*key, KEY), Span::styled(format!(" {does}{:gap$}", ""), DIM)]).collect()
}

/// Closer together where that's what it takes, and in a narrow window without
/// the ones before the last.
pub fn fitted(mut all: Vec<(&'static str, &'static str)>, width: u16) -> Line<'static> {
    let fits = |line: &Line| line.width() <= usize::from(width) + 2;
    let line = hints(&all);
    if fits(&line) {
        return line;
    }
    loop {
        let line = spaced(&all, 2);
        if fits(&line) || all.len() < 3 {
            return line;
        }
        all.remove(all.len() - 2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_key_is_always_there() {
        let all = vec![("Enter", "open"), ("h", "history"), ("f", "fleets"), ("q", "quit")];
        let at = |width| fitted(all.clone(), width).to_string().trim_end().to_owned();
        assert_eq!(at(80), "Enter open   h history   f fleets   q quit");
        assert_eq!(at(40), "Enter open  h history  f fleets  q quit");
        assert_eq!(at(39), at(40));
        assert_eq!(at(38), "Enter open  h history  q quit");
        assert_eq!(at(5), "Enter open  q quit");
    }
}
