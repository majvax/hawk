//! Which script to run on the machines that were chosen: one that's typed
//! here, or one that was saved.

use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Row, Table, TableState, Wrap};

use crate::machines::clean;
use crate::run::{Saved, What, language_name};
use crate::ui::{DIM, Effect, KEY, WARN, hints, step};

/// How long one may wait for a machine that's off.
const WAITS: [(Option<&str>, &str); 4] = [
    (Some("1d"), "gets it if it's back within a day"),
    (Some("3d"), "gets it if it's back within 3 days"),
    (Some("1w"), "gets it if it's back within a week"),
    (None, "doesn't get it"),
];

pub struct Pick {
    machines: Vec<String>,
    /// Theirs, for the person to check.
    names: Vec<String>,
    /// Those of them that are off.
    off: Vec<String>,
    /// Which of [`WAITS`].
    wait: usize,
    typed: String,
    /// Names and kinds, once they're there.
    saved: Option<Result<Vec<(String, String)>, String>>,
    /// On one that was saved, instead of what's typed.
    at: TableState,
}

impl Pick {
    pub fn new(machines: Vec<String>, names: Vec<String>, off: Vec<String>) -> Self {
        Self { machines, names, off, wait: 0, typed: String::new(), saved: None, at: TableState::default() }
    }

    pub fn loaded(&mut self, saved: Result<Vec<Saved>, String>) {
        let one = |saved: Saved| (saved.name, language_name(saved.language.as_deref().unwrap_or("shell")).to_owned());
        self.saved = Some(saved.map(|all| all.into_iter().map(one).collect()));
    }

    fn all(&self) -> &[(String, String)] {
        self.saved.as_ref().and_then(|saved| saved.as_deref().ok()).unwrap_or_default()
    }

    /// None while it goes on.
    pub fn key(&mut self, key: KeyCode) -> Option<Effect> {
        let len = self.all().len();
        match key {
            KeyCode::Esc => return Some(Effect::None),
            KeyCode::Down if self.at.selected().is_none() && len > 0 => self.at.select(Some(0)),
            KeyCode::Up if self.at.selected() == Some(0) => self.at.select(None),
            KeyCode::Down => step(&mut self.at, len, 1),
            KeyCode::Up if self.at.selected().is_some() => step(&mut self.at, len, -1),
            KeyCode::Tab => self.wait = (self.wait + 1) % WAITS.len(),
            KeyCode::Char(typed) => {
                self.at.select(None);
                self.typed.push(typed);
            }
            KeyCode::Backspace => {
                self.at.select(None);
                self.typed.pop();
            }
            KeyCode::Enter => {
                let what = match self.at.selected().and_then(|at| self.all().get(at)) {
                    Some((name, _)) => What::Saved(name.clone()),
                    None if self.typed.trim().is_empty() => return None,
                    None => What::Command(self.typed.clone()),
                };
                let wait = WAITS[self.wait].0.filter(|_| !self.off.is_empty());
                return Some(Effect::Run { machines: self.machines.clone(), what, wait });
            }
            _ => {}
        }
        None
    }

    pub fn draw(&mut self, frame: &mut Frame, area: Rect) {
        let names = self.names.join(", ");
        let on = if self.names.len() == 1 { format!("Run on {names}") } else { format!("Run on {} machines: {names}", self.names.len()) };
        // Words that don't fit may take one more, for which there's an empty one.
        let tall = 1 + on.chars().count() / usize::from(area.width).max(1);
        let tall = u16::try_from(tall).unwrap_or(u16::MAX).min(area.height / 3).max(1);
        let on = Paragraph::new(on).style(Style::new().add_modifier(Modifier::BOLD)).wrap(Wrap { trim: true });
        let [top, off_area, typed, _, title, list] = Layout::vertical([
            Constraint::Length(tall + u16::from(self.off.is_empty())),
            Constraint::Length(if self.off.is_empty() { 0 } else { 2 }),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(0),
        ])
        .areas(area);
        frame.render_widget(on, top);
        if let Some(off) = match &self.off[..] {
            [] => None,
            [one] => Some(format!("{one} is off: it {}.", WAITS[self.wait].1)),
            all => Some(format!("{} of them are off: each {}.", all.len(), WAITS[self.wait].1)),
        } {
            frame.render_widget(Line::from(vec![Span::styled(off, WARN), Span::styled("  Tab", KEY), Span::styled(" changes that", DIM)]), off_area);
        }
        let on_saved = self.at.selected().is_some();
        // The end of a long one is where it's typed.
        let room = usize::from(typed.width).saturating_sub(4);
        let skip = self.typed.chars().count().saturating_sub(room);
        let end: String = self.typed.chars().skip(skip).collect();
        let cursor = if on_saved { "" } else { "_" };
        let hint = if self.typed.is_empty() { Span::styled("  type a command", DIM) } else { Span::raw("") };
        frame.render_widget(Line::from(vec![Span::styled("> ", KEY), Span::raw(end), Span::raw(cursor), hint]), typed);
        let said = match &self.saved {
            None => Span::styled("Looking for the ones you saved…", DIM),
            Some(Err(why)) => Span::styled(format!("The ones you saved can't be read: {}", clean(why)), WARN),
            Some(Ok(all)) if all.is_empty() => Span::styled("You have no saved scripts. Save one on the dashboard's Scripts page, or the app's.", DIM),
            Some(Ok(_)) => Span::styled("Or one you saved", DIM),
        };
        frame.render_widget(Line::from(said), title);
        let rows: Vec<Row> = self.all().iter().map(|(name, language)| Row::new([clean(name), clean(language)])).collect();
        let table = Table::new(rows, [Constraint::Fill(2), Constraint::Fill(1)])
            .row_highlight_style(Style::new().add_modifier(Modifier::REVERSED));
        frame.render_stateful_widget(table, list, &mut self.at);
    }

    pub fn hints() -> Line<'static> {
        hints(&[("Enter", "run"), ("↑ ↓", "choose a saved one"), ("Esc", "back")])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_typed_or_one_that_was_saved() {
        let run = |what| Some(Effect::Run { machines: vec!["a".into()], what, wait: None });
        let mut pick = Pick::new(vec!["a".into()], vec!["A".into()], Vec::new());
        assert_eq!(pick.key(KeyCode::Enter), None);
        // Nothing to go to yet.
        pick.key(KeyCode::Down);
        for letter in "quit".chars() {
            assert_eq!(pick.key(KeyCode::Char(letter)), None);
        }
        assert_eq!(pick.key(KeyCode::Enter), run(What::Command("quit".into())));
        let saved = |name: &str| Saved { name: name.into(), language: None, minutes: None, account: None, script: String::new() };
        pick.loaded(Ok(vec![saved("One"), saved("Two")]));
        pick.key(KeyCode::Down);
        pick.key(KeyCode::Down);
        pick.key(KeyCode::Down);
        assert_eq!(pick.key(KeyCode::Enter), run(What::Saved("Two".into())));
        pick.key(KeyCode::Up);
        pick.key(KeyCode::Up);
        assert_eq!(pick.key(KeyCode::Enter), run(What::Command("quit".into())));
        assert_eq!(pick.key(KeyCode::Esc), Some(Effect::None));
        for (width, height) in [(1, 1), (30, 4), (200, 50)] {
            let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
            terminal.draw(|frame| pick.draw(frame, frame.area())).unwrap();
        }
    }

    #[test]
    fn one_that_is_off_gets_it_later_unless_they_say_otherwise() {
        let mut pick = Pick::new(vec!["a".into(), "b".into()], vec!["A".into(), "B".into()], vec!["B".into()]);
        let drawn = |pick: &mut Pick| {
            let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(80, 8)).unwrap();
            terminal.draw(|frame| pick.draw(frame, frame.area())).unwrap();
            terminal.backend().to_string()
        };
        assert!(drawn(&mut pick).contains("B is off: it gets it if it's back within a day.  Tab changes that"));
        pick.key(KeyCode::Char('w'));
        let wait = |effect| if let Some(Effect::Run { wait, .. }) = effect { wait } else { panic!("{effect:?}") };
        assert_eq!(wait(pick.key(KeyCode::Enter)), Some("1d"));
        for _ in 0..3 {
            pick.key(KeyCode::Tab);
        }
        assert!(drawn(&mut pick).contains("B is off: it doesn't get it."));
        assert_eq!(wait(pick.key(KeyCode::Enter)), None);
    }
}
