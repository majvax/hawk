//! What was sent before and what waits for machines that are off, as a list
//! and one at a time. [`crate::history`] gets it and changes it.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use hawk_client::account::Identity;
use hawk_client::api::Api;
use hawk_client::protocol::Machine;
use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Row, TableState, Wrap};

use crate::form::{head, heading, is_back};
use crate::history::{self, From, Past};
use crate::machines::clean;
use crate::results::{Bucket, report};
use crate::ui::{BOLD, DIM, Effect, KEY, WARN, draw_titled, hints, steps};

/// How often the list is asked for again while it's looked at.
const AGAIN: Duration = Duration::from_secs(15);

/// What's asked of the relay.
#[derive(Debug, Clone)]
pub enum Want {
    Look,
    Read(Past),
    TakeBack(Past),
    Forget(Past),
}

#[derive(Debug)]
pub enum Told {
    All(Result<Vec<Past>, String>),
    Read(Past),
    Done(Result<String, String>),
}

pub async fn get(api: &Arc<Api>, identity: &Identity, machines: &[Machine], want: Want) -> Told {
    match want {
        Want::Look => Told::All(history::look(api, identity, machines).await),
        Want::Read(mut past) => {
            history::read(api, identity, &mut past).await;
            Told::Read(past)
        }
        Want::TakeBack(past) => Told::Done(history::take_back(api, &past).await),
        Want::Forget(past) => Told::Done(history::forget(api, &past).await),
    }
}

/// One of them, with what it printed once that's there.
struct Open {
    past: Past,
    read: bool,
    /// The first line that's shown, and how many there are and fit.
    top: usize,
    lines: usize,
    fit: usize,
    /// Asked before it's done.
    sure: Option<Want>,
}

#[derive(Default)]
pub struct Runs {
    all: Option<Vec<Past>>,
    why: Option<String>,
    /// The one the cursor is on, which others come before.
    on: Option<String>,
    scroll: TableState,
    open: Option<Open>,
    wants: VecDeque<Want>,
    looked: Option<Instant>,
    pub note: Option<String>,
}

/// Those that wait come first.
fn ordered(all: &[Past]) -> Vec<&Past> {
    let (mut waits, rest): (Vec<_>, Vec<_>) = all.iter().partition(|past| past.is_left());
    waits.extend(rest);
    waits
}

impl Runs {
    pub fn wants(&mut self) -> Vec<Want> {
        if self.looked.is_none_or(|looked| looked.elapsed() >= AGAIN) {
            self.look();
        }
        self.wants.drain(..).collect()
    }

    fn look(&mut self) {
        self.looked = Some(Instant::now());
        self.wants.push_back(Want::Look);
    }

    pub fn known(&self) -> Vec<Past> {
        self.all.clone().unwrap_or_default()
    }

    /// With what the machines said, which the relay doesn't know.
    pub fn asked(&mut self, all: Result<Vec<Past>, String>) {
        match all {
            Ok(all) => {
                self.all = Some(all);
                // What they said stays until the next time it's opened.
                self.looked = None;
                self.wants.clear();
            }
            Err(why) => self.note = Some(why),
        }
    }

    pub fn told(&mut self, told: Told) {
        match told {
            Told::All(Ok(mut all)) => {
                for past in self.all.take().unwrap_or_default() {
                    history::keep_told(&mut all, past);
                }
                (self.all, self.why) = (Some(history::sorted(all)), None);
            }
            Told::All(Err(why)) => self.why = Some(why),
            Told::Read(past) => {
                if let Some(open) = self.open.as_mut().filter(|open| open.past.id == past.id) {
                    (open.past, open.read) = (past, true);
                }
            }
            Told::Done(done) => {
                if done.is_ok() {
                    self.open = None;
                    self.look();
                }
                self.note = Some(done.unwrap_or_else(|why| why));
            }
        }
    }

    /// None while it stays.
    pub fn key(&mut self, key: KeyCode) -> Option<Effect> {
        self.note = None;
        if let Some(open) = &mut self.open {
            if let Some(want) = &open.sure {
                match key {
                    KeyCode::Char('y') => {
                        self.wants.push_back(want.clone());
                        open.sure = None;
                    }
                    KeyCode::Char('n') | KeyCode::Esc => open.sure = None,
                    _ => {}
                }
            } else if let Some(by) = steps(key) {
                open.top = open.top.saturating_add_signed(by).min(open.lines.saturating_sub(open.fit));
            } else if key == KeyCode::Char('d') {
                if open.past.is_left() {
                    open.sure = Some(Want::TakeBack(open.past.clone()));
                } else if open.past.has(|on| on.from != From::Machine) {
                    open.sure = Some(Want::Forget(open.past.clone()));
                }
            } else if is_back(key) {
                self.open = None;
            }
            return None;
        }
        let all = self.all.as_deref().map(ordered).unwrap_or_default();
        let at = all.iter().position(|past| Some(&past.id) == self.on.as_ref()).unwrap_or(0);
        if let Some(by) = steps(key) {
            self.on = all.get(at.saturating_add_signed(by).min(all.len().saturating_sub(1))).map(|past| past.id.clone());
            return None;
        }
        match key {
            KeyCode::Enter => {
                let past = (*all.get(at)?).clone();
                self.on = Some(past.id.clone());
                if past.has(|on| on.from == From::Machine) {
                    return Some(Effect::Show(past.id));
                }
                self.wants.push_back(Want::Read(past.clone()));
                self.open = Some(Open { past, read: false, top: 0, lines: 0, fit: 0, sure: None });
                None
            }
            KeyCode::Char('m') => Some(Effect::AskRuns),
            KeyCode::Char('s') => Some(Effect::Schedules),
            _ if is_back(key) => Some(Effect::None),
            _ => None,
        }
    }

    pub fn draw(&mut self, frame: &mut Frame, area: Rect, now: i64) {
        if let Some(open) = &mut self.open {
            return open.draw(frame, area, now);
        }
        let empty = match (&self.why, self.all.as_ref()) {
            (Some(why), None) => Some(Span::styled(clean(why), WARN)),
            (None, None) => Some(Span::styled("Looking for what was sent before…", DIM)),
            (_, Some(all)) if all.is_empty() => Some(Span::raw(
                "The relay has no copies of how scripts went. Press m to have the machines say what they ran.",
            )),
            _ => None,
        };
        if let Some(empty) = empty {
            return frame.render_widget(Paragraph::new(Line::from(empty)).wrap(Wrap { trim: true }), area);
        }
        let all = self.all.as_deref().map(ordered).unwrap_or_default();
        let at = all.iter().position(|past| Some(&past.id) == self.on.as_ref()).unwrap_or(0);
        let waits = all.iter().filter(|past| past.is_left()).count();
        let mut rows = Vec::new();
        for (number, past) in all.iter().enumerate() {
            if number == 0 && waits > 0 {
                rows.push(head("Waiting for a machine"));
            }
            if number == waits {
                if waits > 0 {
                    rows.push((false, Row::new([""])));
                }
                rows.push(head("Sent before"));
            }
            let failed = past.has(|on| on.outcome.bucket() == Bucket::Failed);
            let went = Span::styled(past.went(), if failed { WARN } else { ratatui::style::Style::new() });
            let cells = [Line::raw(format!("  {}", clean(&past.name))), Line::raw(past.machines()), Line::from(went), Line::styled(past.when(now), DIM)];
            rows.push((true, Row::new(cells)));
        }
        draw_titled(frame, area, rows, &[Constraint::Fill(3), Constraint::Fill(2), Constraint::Fill(3), Constraint::Length(16)], at, &mut self.scroll);
    }

    pub fn hints(&self) -> Line<'static> {
        match &self.open {
            Some(Open { sure: Some(_), .. }) => hints(&[("y", "yes"), ("n", "no")]),
            Some(open) if open.past.is_left() => hints(&[("↑ ↓", "scroll"), ("d", "take it back"), ("Esc", "back")]),
            Some(_) => hints(&[("↑ ↓", "scroll"), ("d", "delete the relay's copy"), ("Esc", "back")]),
            None => hints(&[("Enter", "open"), ("m", "ask the machines too"), ("s", "schedules"), ("Esc", "back")]),
        }
    }
}

/// In lines that fit.
fn folded(text: &str, width: usize) -> Vec<String> {
    let mut all = Vec::new();
    for line in text.lines() {
        let line: Vec<char> = line.replace('\t', "    ").chars().collect();
        if line.is_empty() {
            all.push(String::new());
        }
        all.extend(line.chunks(width.max(1)).map(|part| part.iter().collect::<String>()));
    }
    all
}

impl Open {
    fn draw(&mut self, frame: &mut Frame, area: Rect, now: i64) {
        let name = clean(&self.past.name);
        if let Some(want) = &self.sure {
            let (ask, about) = match want {
                Want::TakeBack(_) => (format!("Take {name} back?"), "The machines that are off won't run it."),
                _ => (format!("Delete the relay's copy of {name}?"), "The machines keep their own, for the last hundred they ran."),
            };
            let keys = Line::from(vec![Span::styled("y", KEY), Span::raw("  yes     "), Span::styled("n", KEY), Span::raw("  no")]);
            let lines = vec![Line::styled(ask, BOLD), Line::raw(""), Line::raw(about), Line::raw(""), keys];
            return frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }), area);
        }
        let rest = heading(frame, area, name);
        let [about, rest] = Layout::vertical([Constraint::Length(2), Constraint::Min(0)]).areas(rest);
        let sent = match self.past.when(now) {
            when if when.is_empty() => String::new(),
            when => format!("Sent {when}"),
        };
        let about_it = [sent, self.past.terms(), self.past.went()].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>();
        frame.render_widget(Line::styled(about_it.join(" · "), DIM), about);
        if !self.read {
            return frame.render_widget(Line::styled("Getting what it printed…", DIM), rest);
        }
        let lines = folded(&report(&self.past.outcomes()), usize::from(rest.width));
        (self.lines, self.fit) = (lines.len(), usize::from(rest.height));
        self.top = self.top.min(self.lines.saturating_sub(self.fit));
        let shown = lines.into_iter().skip(self.top).take(self.fit);
        let shown: Vec<_> = shown.map(|line| if line.starts_with("== ") { Line::styled(line, BOLD) } else { Line::raw(line) }).collect();
        frame.render_widget(Paragraph::new(shown), rest);
    }
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use super::*;
    use crate::history::tests::some;

    fn drawn(runs: &mut Runs) -> String {
        let mut terminal = Terminal::new(TestBackend::new(100, 12)).unwrap();
        terminal.draw(|frame| runs.draw(frame, frame.area(), 10_000)).unwrap();
        terminal.backend().to_string()
    }

    #[test]
    fn what_waits_is_first_and_one_opens() {
        let mut runs = Runs::default();
        assert!(matches!(runs.wants()[..], [Want::Look]));
        assert!(runs.wants().is_empty() && drawn(&mut runs).contains("Looking for"));
        runs.told(Told::All(Ok(some())));
        let text = drawn(&mut runs);
        let at = |word: &str| text.find(word).unwrap_or_else(|| panic!("{word}: {text}"));
        assert!(at("Waiting for a machine") < at("Backup") && at("Backup") < at("Sent before") && at("Long") < at("Update"));

        // One that waits is taken back once they're sure.
        assert_eq!(runs.key(KeyCode::Enter), None);
        assert!(matches!(&runs.wants()[..], [Want::Read(past)] if past.name == "Backup"));
        runs.key(KeyCode::Char('d'));
        assert!(drawn(&mut runs).contains("Take Backup back?"));
        runs.key(KeyCode::Char('n'));
        runs.key(KeyCode::Char('d'));
        runs.key(KeyCode::Char('y'));
        assert!(matches!(&runs.wants()[..], [Want::TakeBack(_)]));
        runs.told(Told::Done(Ok("Taken back.".into())));
        assert!(matches!(runs.wants()[..], [Want::Look]) && runs.open.is_none());

        // Its machine has to be asked how this one goes.
        runs.key(KeyCode::Down);
        assert_eq!(runs.key(KeyCode::Enter), Some(Effect::Show("bbbb3333-3".into())));
        runs.key(KeyCode::Down);
        runs.key(KeyCode::Enter);
        let Some(Want::Read(mut past)) = runs.wants().pop() else { panic!() };
        past.on[0].outcome.output = (1..=30).map(|line| format!("line {line}\n")).collect::<String>().into();
        runs.told(Told::Read(past));
        assert!(drawn(&mut runs).contains("== web: Done") && !drawn(&mut runs).contains("line 30"));
        runs.key(KeyCode::End);
        assert!(drawn(&mut runs).contains("line 30"));
        runs.key(KeyCode::Char('d'));
        runs.key(KeyCode::Char('y'));
        assert!(matches!(&runs.wants()[..], [Want::Forget(_)]));
        assert_eq!(runs.key(KeyCode::Esc), None);
        assert_eq!(runs.key(KeyCode::Char('m')), Some(Effect::AskRuns));
        assert_eq!(runs.key(KeyCode::Esc), Some(Effect::None));
    }

    #[test]
    fn long_lines_go_on_below() {
        assert_eq!(folded("abcdef\n\na\tb", 4), ["abcd", "ef", "", "a   ", " b"]);
    }
}
