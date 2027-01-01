//! The scripts that run by themselves, as a list and one at a time.
//! [`crate::schedules`] has the machines tell of them and change them.

use hawk_client::protocol::Machine;
use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Row, TableState, Wrap};

use crate::form::{heading, is_back};
use crate::groups::listed;
use crate::machines::clean;
use crate::results::Bucket;
use crate::run::Saved;
use crate::schedule_form::Form;
use crate::schedules::{Act, All, Group};
use crate::ui::{BOLD, DIM, Effect, KEY, WARN, draw_titled, hints, step, steps};

/// One of them, by its id.
struct Open {
    id: String,
    at: TableState,
    /// Asked before it's removed.
    sure: bool,
}

pub struct Schedules {
    all: Option<All>,
    /// The machines that a new one starts with.
    chosen: Vec<String>,
    on: Option<String>,
    scroll: TableState,
    open: Option<Open>,
    form: Option<Form>,
    pub note: Option<String>,
}

impl Schedules {
    pub fn new(chosen: Vec<String>) -> Self {
        Self { all: None, chosen, on: None, scroll: TableState::default(), open: None, form: None, note: None }
    }

    /// What came of asking the machines.
    pub fn told(&mut self, told: Result<(Option<String>, All), String>) {
        match told {
            Ok((note, all)) => {
                self.open = self.open.take().filter(|open| all.groups.iter().any(|group| group.id == open.id));
                if let Some(open) = &mut self.open {
                    (open.at, open.sure) = (crate::form::first(), false);
                }
                (self.note, self.all, self.form) = (note, Some(all), None);
            }
            // What was filled in stays.
            Err(why) => {
                self.all.get_or_insert_default();
                self.note = Some(clean(&why));
            }
        }
    }

    pub fn loaded(&mut self, saved: Result<Vec<Saved>, String>) {
        if let Some(form) = &mut self.form {
            form.loaded(saved);
        }
    }

    fn groups(&self) -> &[Group] {
        self.all.as_ref().map(|all| all.groups.as_slice()).unwrap_or_default()
    }

    fn at(&self) -> usize {
        self.groups().iter().position(|group| Some(&group.id) == self.on.as_ref()).unwrap_or(0)
    }

    /// None while it stays.
    pub fn key(&mut self, key: KeyCode, machines: &[Machine]) -> Option<Effect> {
        self.note = None;
        if let Some(form) = &mut self.form {
            let (effect, note) = form.key(key, machines);
            self.note = note;
            if effect == Some(Effect::None) {
                self.form = None;
                return None;
            }
            return effect;
        }
        if let Some(open) = &mut self.open {
            let group = self.all.iter().flat_map(|all| &all.groups).find(|group| group.id == open.id);
            let Some(group) = group else {
                self.open = None;
                return None;
            };
            let (id, machines) = (group.id.clone(), group.machines());
            if open.sure {
                open.sure = !matches!(key, KeyCode::Char('n') | KeyCode::Esc);
                return (key == KeyCode::Char('y')).then_some(Effect::Schedule(Act::Remove { id, machines }));
            }
            if let Some(by) = steps(key) {
                step(&mut open.at, group.has.len(), by);
                return None;
            }
            match key {
                KeyCode::Enter => {
                    let latest = group.has.get(open.at.selected().unwrap_or(0)).and_then(|has| has.latest.as_ref());
                    if latest.is_none() {
                        self.note = Some("It hasn't run there yet.".into());
                    }
                    return Some(Effect::Show(latest?.run.clone()));
                }
                KeyCode::Char('c') => self.form = Some(Form::change(group.to_change())),
                KeyCode::Char('p') => return Some(Effect::Schedule(Act::Pause { id, paused: !group.is_paused(), machines })),
                KeyCode::Char('d') => open.sure = true,
                _ if is_back(key) => self.open = None,
                _ => {}
            }
            return None;
        }
        let (at, all) = (self.at(), self.groups());
        if let Some(by) = steps(key) {
            self.on = all.get(at.saturating_add_signed(by).min(all.len().saturating_sub(1))).map(|group| group.id.clone());
            return None;
        }
        match key {
            KeyCode::Enter => {
                let id = all.get(at)?.id.clone();
                self.on = Some(id.clone());
                self.open = Some(Open { id, at: crate::form::first(), sure: false });
                None
            }
            KeyCode::Char('n') => {
                self.form = Some(Form::new(self.chosen.clone(), machines));
                None
            }
            KeyCode::Char('r') => Some(Effect::Schedule(Act::Look)),
            _ if is_back(key) => Some(Effect::None),
            _ => None,
        }
    }

    pub fn draw(&mut self, frame: &mut Frame, area: Rect, machines: &[Machine], now: i64) {
        if let Some(form) = &mut self.form {
            return form.draw(frame, area, machines);
        }
        let Some(all) = &self.all else { return };
        if let Some(open) = &mut self.open {
            if let Some(group) = all.groups.iter().find(|group| group.id == open.id) {
                open.draw(frame, area, group, now);
            }
            return;
        }
        let mut below: Vec<Line> = all.silent.iter().map(|one| Line::styled(one.as_str(), WARN)).collect();
        if !all.off.is_empty() {
            below.push(Line::styled(format!("Off now, so what they have isn't here: {}.", listed(&all.off)), DIM));
        }
        let tall = u16::try_from(below.len()).unwrap_or(u16::MAX).min(area.height / 3);
        let [list, under] = Layout::vertical([Constraint::Min(0), Constraint::Length(tall)]).areas(area);
        frame.render_widget(Paragraph::new(below), under);
        if all.groups.is_empty() {
            let none = "None of the machines that are on has a schedule. Press n to have a script run by itself.";
            return frame.render_widget(Paragraph::new(none).wrap(Wrap { trim: true }), list);
        }
        let mut rows = vec![(false, Row::new(["  Name", "When", "Machines", "Last time", "Next"]).style(DIM))];
        rows.extend(all.groups.iter().map(|group| {
            let ran = group.has.iter().filter_map(|has| has.latest.as_ref());
            let failed = ran.into_iter().any(|last| last.outcome.bucket() == Bucket::Failed);
            let last = Span::styled(group.last(), if failed { WARN } else { ratatui::style::Style::new() });
            let cells = [
                Line::raw(format!("  {}", clean(&group.plan().name))),
                Line::raw(group.plan().when.short()),
                Line::raw(group.on()),
                Line::from(last),
                Line::styled(group.next(now), DIM),
            ];
            (true, Row::new(cells))
        }));
        let widths = [Constraint::Fill(3), Constraint::Length(26), Constraint::Fill(2), Constraint::Length(17), Constraint::Length(16)];
        draw_titled(frame, list, rows, &widths, self.at(), &mut self.scroll);
    }

    pub fn hints(&self) -> Line<'static> {
        match (&self.form, &self.open) {
            (Some(form), _) => form.hints(),
            (None, Some(Open { sure: true, .. })) => hints(&[("y", "yes"), ("n", "no")]),
            (None, Some(open)) => {
                let paused = self.groups().iter().any(|group| group.id == open.id && group.is_paused());
                let pause = if paused { "resume" } else { "pause" };
                hints(&[("Enter", "its last run there"), ("c", "change"), ("p", pause), ("d", "remove"), ("Esc", "back")])
            }
            (None, None) => hints(&[("Enter", "open"), ("n", "new"), ("r", "look again"), ("Esc", "back")]),
        }
    }
}

impl Open {
    fn draw(&mut self, frame: &mut Frame, area: Rect, group: &Group, now: i64) {
        let plan = group.plan();
        if self.sure {
            let keys = Line::from(vec![Span::styled("y", KEY), Span::raw("  yes     "), Span::styled("n", KEY), Span::raw("  no")]);
            let ask = format!("Remove {} from {}?", clean(&plan.name), group.on());
            let lines = vec![Line::styled(ask, BOLD), Line::raw(""), Line::raw("It doesn't run any more. How it went before stays."), Line::raw(""), keys];
            return frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }), area);
        }
        let rest = heading(frame, area, clean(&plan.name));
        let [about, list, below] = Layout::vertical([Constraint::Length(4), Constraint::Min(0), Constraint::Length(1)]).areas(rest);
        let lines = vec![Line::raw(format!("{}, by each machine's own clock", plan.when.words())), Line::raw(plan.terms()), Line::styled(plan.missed(), DIM)];
        frame.render_widget(Paragraph::new(lines), about);
        let mut rows = vec![(false, Row::new(["Machine", "Next", "Last time", ""]).style(DIM))];
        rows.extend(group.has.iter().map(|has| {
            let failed = has.latest.as_ref().is_some_and(|last| last.outcome.bucket() == Bucket::Failed);
            let last = Span::styled(has.last(now), if failed { WARN } else { ratatui::style::Style::new() });
            let differs = Span::styled(if group.differs(has) { "differs" } else { "" }, WARN);
            (true, Row::new([Line::raw(clean(&has.name)), Line::raw(has.next(now)), Line::from(last), Line::from(differs)]))
        }));
        let widths = [Constraint::Fill(2), Constraint::Length(16), Constraint::Fill(3), Constraint::Length(7)];
        draw_titled(frame, list, rows, &widths, self.at.selected().unwrap_or(0), &mut TableState::default());
        if group.has.iter().any(|has| group.differs(has)) {
            frame.render_widget(Line::styled("Change and save it to have the same on all of them.", DIM), below);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schedules::tests::some;

    fn drawn(schedules: &mut Schedules) -> String {
        let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(90, 14)).unwrap();
        terminal.draw(|frame| schedules.draw(frame, frame.area(), &[], 8_000)).unwrap();
        terminal.backend().to_string()
    }

    #[test]
    fn a_list_and_one_at_a_time() {
        let mut all = Schedules::new(Vec::new());
        all.told(Ok((None, some())));
        let shown = drawn(&mut all);
        for expected in ["Archive", "paused", "Monday to Friday at 04:05", "db, web", "1 failed, 1 done", "isn't here: nas."] {
            assert!(shown.contains(expected), "{expected:?} in\n{shown}");
        }
        all.key(KeyCode::Down, &[]);
        assert_eq!(all.key(KeyCode::Enter, &[]), None);
        let shown = drawn(&mut all);
        for expected in ["by each machine's own clock", "shell, as system, for 5 minutes at most", "Exit code 2,", "Done,"] {
            assert!(shown.contains(expected), "{expected:?} in\n{shown}");
        }
        assert!(!shown.contains("differs"));
        assert_eq!(all.key(KeyCode::Enter, &[]), Some(Effect::Show("a-1".into())));
        let machines = vec!["id-db".to_owned(), "id-web".into()];
        let pause = Act::Pause { id: "aaaa1".into(), paused: true, machines: machines.clone() };
        assert_eq!(all.key(KeyCode::Char('p'), &[]), Some(Effect::Schedule(pause)));
        // Asked first.
        assert_eq!(all.key(KeyCode::Char('d'), &[]), None);
        assert!(drawn(&mut all).contains("Remove Backup from db, web?"));
        assert_eq!(all.key(KeyCode::Char('n'), &[]), None);
        all.key(KeyCode::Char('d'), &[]);
        let remove = Act::Remove { id: "aaaa1".into(), machines };
        assert_eq!(all.key(KeyCode::Char('y'), &[]), Some(Effect::Schedule(remove)));
        // Gone from there too, once it is.
        let mut left = some();
        left.groups.pop();
        all.told(Ok((Some("Removed.".into()), left)));
        assert!(all.open.is_none() && !drawn(&mut all).contains("Backup"));
    }

    #[test]
    fn what_was_filled_in_stays_when_it_cant_be_saved() {
        let mut all = Schedules::new(Vec::new());
        all.told(Ok((None, All::default())));
        assert!(drawn(&mut all).contains("Press n"));
        all.key(KeyCode::Char('n'), &[]);
        all.told(Err("no network".into()));
        assert!(all.form.is_some() && all.note.as_deref() == Some("no network"));
        all.told(Ok((Some("Saved.".into()), some())));
        assert!(all.form.is_none());
        assert_eq!(all.key(KeyCode::Esc, &[]), Some(Effect::None));
    }
}
