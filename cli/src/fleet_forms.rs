//! What a fleet says of its machines' settings, and its rule for large
//! changes, to look at and change on the screen. What they come to is in
//! settings.rs.

use std::collections::BTreeMap;

use hawk_client::fleet::{Fleet, Place, SecondPerson, Settings};
use hawk_client::may;
use hawk_client::recommended::{PROFILES, Said};
use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Row, TableState, Wrap};

use crate::fleet;
use crate::form::{head, heading, is_back, is_enter, one};
use crate::groups::{Ask, can, holds, may_make};
use crate::settings::{self, ALONE, FleetSetting, Heed, LARGE, SETTINGS, all, from_text, hours_text, rule_text, value_name};
use crate::ui::{BOLD, DIM, KEY, WARN, draw_titled, hints, step, steps};

/// What came of a key.
pub enum Next {
    Stay,
    Say(String),
    Close,
    Do(Ask),
}

enum Over {
    Profiles(TableState),
    Values(&'static FleetSetting, TableState),
    Sure,
}

pub struct SettingsForm {
    /// Its top one.
    pub fleet: String,
    id: String,
    /// What's changed here, over what the fleet says by then.
    changes: BTreeMap<String, Option<String>>,
    at: usize,
    scroll: TableState,
    over: Option<Over>,
    pub sent: bool,
}

fn at(place: usize) -> TableState {
    TableState::default().with_selected(Some(place))
}

impl SettingsForm {
    pub fn new(fleet: &Fleet, id: &str) -> Self {
        Self {
            fleet: fleet.id.clone(),
            id: id.to_owned(),
            changes: BTreeMap::new(),
            at: 0,
            scroll: TableState::default(),
            over: None,
            sent: false,
        }
    }

    fn draft(&self, fleet: &Fleet) -> Settings {
        let now = fleet::settings_of(fleet, &self.id);
        self.changes.iter().fold(now, |all, (key, value)| settings::with(&all, key, value.as_deref()))
    }

    fn said(&self, fleet: &Fleet) -> Vec<(String, Heed)> {
        settings::said_of(fleet, &self.id, &fleet::settings_of(fleet, &self.id), &self.draft(fleet))
    }

    fn may(&self, fleet: &Fleet, me: &str, permission: &str) -> bool {
        holds(fleet, me, &Place::Fleet(self.id.clone()), permission)
    }

    /// What it is with nothing said here.
    fn unsaid(&self, fleet: &Fleet, key: &str) -> String {
        settings::inherited(fleet, &self.id, key)
            .map_or_else(|| "Each machine's own".into(), |(value, from)| format!("As in {from}: {}", value_name(key, &value)))
    }

    fn over_key(&mut self, key: KeyCode, fleet: &Fleet, me: &str, relay: &Said) -> Next {
        match &mut self.over {
            None => {}
            Some(Over::Sure) => match key {
                KeyCode::Char('y') if !self.sent => {
                    self.sent = true;
                    return Next::Do(fleet::save(fleet, &self.id, &self.draft(fleet)));
                }
                KeyCode::Char('n') => self.over = None,
                key if is_back(key) => self.over = None,
                _ => {}
            },
            Some(Over::Profiles(at)) => {
                if let Some(by) = steps(key) {
                    step(at, PROFILES.len(), by);
                } else if is_back(key) {
                    self.over = None;
                } else if let (true, Some(profile)) = (is_enter(key), at.selected().and_then(|at| PROFILES.get(at))) {
                    let filled = settings::with_profile(&Settings::default(), profile, relay);
                    self.changes.extend(filled.iter().map(|(key, one)| (key.to_owned(), Some(one.value.clone()))));
                    self.over = None;
                }
            }
            Some(Over::Values(setting, at)) => {
                if let Some(by) = steps(key) {
                    step(at, setting.values.len() + 1, by);
                } else if is_back(key) {
                    self.over = None;
                } else if is_enter(key) {
                    let setting: &'static FleetSetting = setting;
                    let value = at.selected().unwrap_or(0).checked_sub(1).map(|at| setting.values[at].0.to_owned());
                    let key = setting.key;
                    let had = fleet::settings_of(fleet, &self.id).get(key).map(|one| one.value.clone());
                    self.over = None;
                    if value.is_some() && value.as_deref() == setting.looser && value != had && !self.may(fleet, me, may::CONFIG_LOOSEN) {
                        return Next::Say("That lets people do more, which takes \"Loosen settings\" here.".into());
                    }
                    self.changes.insert(key.to_owned(), value);
                }
            }
        }
        Next::Stay
    }

    /// With nothing open over the list.
    fn list_key(&mut self, key: KeyCode, fleet: &Fleet, me: &str, relay: &Said) -> Next {
        if let Some(by) = steps(key) {
            self.at = self.at.saturating_add_signed(by).min(all().count());
        } else if is_back(key) {
            if self.said(fleet).is_empty() {
                return Next::Close;
            }
            self.changes.clear();
        } else if key == KeyCode::Char('w') {
            if self.said(fleet).is_empty() {
                return Next::Say("Nothing is changed.".into());
            }
            let fields = [("id", self.id.clone()), ("settings", self.draft(fleet).to_string())];
            if !can(may_make(fleet, me, "settings", &fields)) {
                return Next::Say("Letting people do more takes \"Loosen settings\", which you don't have here.".into());
            }
            self.over = Some(Over::Sure);
        } else if is_enter(key) {
            if !self.may(fleet, me, may::CONFIG_CHANGE) {
                return Next::Say("Changing it takes \"Change its config\" on this fleet.".into());
            }
            self.over = Some(match self.at.checked_sub(1).and_then(|at| all().nth(at)) {
                None => {
                    let said = settings::profile_said(&self.draft(fleet), relay);
                    Over::Profiles(at(PROFILES.iter().position(|one| Some(one) == said).unwrap_or(0)))
                }
                Some(setting) => {
                    let draft = self.draft(fleet);
                    let value = draft.get(setting.key).and_then(|one| setting.values.iter().position(|(value, _)| *value == one.value));
                    Over::Values(setting, at(value.map_or(0, |at| at + 1)))
                }
            });
        }
        Next::Stay
    }

    pub fn press(&mut self, key: KeyCode, fleet: &Fleet, me: &str, relay: &Said) -> Next {
        if self.over.is_some() { self.over_key(key, fleet, me, relay) } else { self.list_key(key, fleet, me, relay) }
    }

    pub fn draw(&mut self, frame: &mut Frame, area: Rect, fleet: &Fleet, me: &str, relay: &Said) {
        let [list, _, below] = Layout::vertical([Constraint::Min(0), Constraint::Length(1), Constraint::Length(4)]).areas(area);
        let (now, draft, name) = (fleet::settings_of(fleet, &self.id), self.draft(fleet), fleet::name(fleet, &self.id));
        let about = |frame: &mut Frame, lines: Vec<Line>| frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }), below);
        match &self.over {
            None => {}
            Some(Over::Sure) => {
                let mut lines = vec![Line::styled(format!("Save this for {name}?"), BOLD), Line::raw("")];
                lines.extend(settings::in_words(&self.said(fleet)).into_iter().map(Line::raw));
                let fields = [("id", self.id.clone()), ("settings", draft.to_string())];
                if may_make(fleet, me, "settings", &fields).is_err() {
                    lines.push(Line::styled("It's only proposed: a second person has to agree to it.", WARN));
                }
                let keys = Line::from(vec![Span::styled("y", KEY), Span::raw("  yes     "), Span::styled("n", KEY), Span::raw("  no")]);
                lines.extend([Line::raw(""), if self.sent { Line::raw("Signing…") } else { keys }]);
                return frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }), area);
            }
            Some(Over::Profiles(at)) => {
                let at = at.selected().unwrap_or(0);
                let rows = [head("What they're for")].into_iter().chain(PROFILES.iter().map(|profile| one(profile.label))).collect();
                draw_titled(frame, list, rows, &[Constraint::Fill(1)], at, &mut TableState::default());
                let fills = Line::styled("It fills several in, to look at before you save.", DIM);
                return about(frame, vec![Line::raw(PROFILES[at].about), fills]);
            }
            Some(Over::Values(setting, at)) => {
                let at = at.selected().unwrap_or(0);
                let mut rows = vec![head(setting.label), one(&self.unsaid(fleet, setting.key))];
                rows.extend(setting.values.iter().map(|(_, name)| one(name)));
                draw_titled(frame, list, rows, &[Constraint::Fill(1)], at, &mut TableState::default());
                return about(frame, heed(setting, at.checked_sub(1).map(|at| setting.values[at].0)));
            }
        }
        let list = heading(frame, list, format!("The settings of {name}"));
        let profile = settings::profile_said(&draft, relay).map_or("…", |one| one.label);
        let mut rows = vec![(true, Row::new([Line::raw("What they're for"), Line::raw(profile), Line::raw("")]))];
        for (title, those) in SETTINGS {
            rows.push((false, Row::new([""])));
            rows.push(head(title));
            rows.extend(those.iter().map(|one| {
                let value = match draft.get(one.key) {
                    Some(said) => Line::raw(value_name(one.key, &said.value)),
                    None => Line::styled(self.unsaid(fleet, one.key), DIM),
                };
                let mark = if draft.get(one.key) == now.get(one.key) { "" } else { "changed" };
                (true, Row::new([Line::raw(format!("  {}", one.label)), value, Line::styled(mark, WARN)]))
            }));
        }
        draw_titled(frame, list, rows, &[Constraint::Fill(1), Constraint::Fill(1), Constraint::Length(7)], self.at, &mut self.scroll);
        let mut lines = match self.at.checked_sub(1).and_then(|at| all().nth(at)) {
            None => vec![Line::styled("For every machine in it, also those added later. What a fleet inside says counts more there.", DIM)],
            Some(setting) => heed(setting, draft.get(setting.key).map(|one| one.value.as_str())),
        };
        let others = settings::others(&draft);
        if !others.is_empty() {
            lines.push(Line::styled(format!("Also set, by a newer Hawk: {}.", others.join(", ")), DIM));
        }
        about(frame, lines);
    }

    pub fn hints(&self, fleet: Option<&Fleet>) -> Line<'static> {
        match self.over {
            Some(Over::Sure) => hints(&[("y", "yes"), ("n", "no")]),
            Some(_) => hints(&[("Enter", "choose"), ("Esc", "back")]),
            None if fleet.is_some_and(|fleet| !self.said(fleet).is_empty()) => {
                hints(&[("Enter", "change"), ("w", "save"), ("Esc", "drop changes")])
            }
            None => hints(&[("Enter", "change"), ("Esc", "back")]),
        }
    }
}

fn heed(setting: &FleetSetting, value: Option<&str>) -> Vec<Line<'static>> {
    let mut lines: Vec<_> = Some(setting.hint).filter(|hint| !hint.is_empty()).map(|hint| Line::styled(hint, DIM)).into_iter().collect();
    if setting.for_good {
        lines.push(Line::styled("Machines keep it: only someone at each of them can set it back.", WARN));
    }
    if value.is_some() && value == setting.looser {
        lines.push(Line::styled("It lets people do more. Machines that keep that to themselves don't take it.", WARN));
    }
    lines
}

/// The rule for large changes.
pub struct RuleForm {
    pub fleet: String,
    machines: Option<u64>,
    hours: i64,
    at: usize,
    pick: Option<TableState>,
    pub sent: bool,
}

/// One that was set to something else stays on the list.
fn with_now<T: Copy + Ord>(all: &[T], now: Option<T>) -> Vec<T> {
    let mut all: Vec<T> = all.iter().copied().chain(now).collect();
    all.sort_unstable();
    all.dedup();
    all
}

impl RuleForm {
    pub fn new(fleet: &Fleet) -> Self {
        let (machines, hours) = (fleet.second.map(|rule| rule.machines), fleet.second.map_or(ALONE[0], |rule| rule.hours));
        Self { fleet: fleet.id.clone(), machines, hours, at: 0, pick: None, sent: false }
    }

    fn rule(&self) -> Option<SecondPerson> {
        self.machines.map(|machines| SecondPerson { machines, hours: self.hours })
    }

    /// What there is to choose on this line, and where it is now.
    fn choices(&self, fleet: &Fleet) -> (Vec<String>, usize) {
        if self.at == 1 {
            let all = with_now(&ALONE, fleet.second.map(|rule| rule.hours));
            let now = all.iter().position(|hours| *hours == self.hours).unwrap_or(0);
            return (all.into_iter().map(hours_text).collect(), now);
        }
        let all = with_now(&LARGE, fleet.second.map(|rule| rule.machines));
        let now = self.machines.and_then(|now| all.iter().position(|one| *one == now)).map_or(0, |at| at + 1);
        (["No".to_owned()].into_iter().chain(all.into_iter().map(from_text)).collect(), now)
    }

    fn lines(&self) -> Vec<(&'static str, String)> {
        let mut lines = vec![("Take a second person", self.machines.map_or_else(|| "No".into(), from_text))];
        if self.machines.is_some() {
            lines.push(("Or the owner alone, after", hours_text(self.hours)));
        }
        lines.push((if self.sent { "Signing…" } else { "Save" }, String::new()));
        lines
    }

    pub fn press(&mut self, key: KeyCode, fleet: &Fleet, me: &str) -> Next {
        if let Some(pick) = &mut self.pick {
            if is_back(key) {
                self.pick = None;
            } else if is_enter(key) {
                let chosen = pick.selected().unwrap_or(0);
                if self.at == 1 {
                    self.hours = with_now(&ALONE, fleet.second.map(|rule| rule.hours))[chosen];
                } else {
                    let all = with_now(&LARGE, fleet.second.map(|rule| rule.machines));
                    self.machines = chosen.checked_sub(1).map(|at| all[at]);
                }
                self.pick = None;
            } else if let Some(by) = steps(key) {
                let mut pick = *pick;
                step(&mut pick, self.choices(fleet).0.len(), by);
                self.pick = Some(pick);
            }
            return Next::Stay;
        }
        let last = self.lines().len() - 1;
        if let Some(by) = steps(key) {
            self.at = self.at.saturating_add_signed(by).min(last);
        } else if is_back(key) {
            return Next::Close;
        } else if is_enter(key) && !self.sent {
            if self.at < last {
                self.pick = Some(at(self.choices(fleet).1));
                return Next::Stay;
            }
            if self.rule() == fleet.second {
                return Next::Say("Nothing is changed.".into());
            }
            if !can(may_make(fleet, me, "second-person", &settings::rule_fields(self.rule()))) {
                return Next::Say("Only someone with Everything on this whole fleet can change it.".into());
            }
            self.sent = true;
            return Next::Do(fleet::set_rule(fleet, self.rule()));
        }
        Next::Stay
    }

    pub fn draw(&self, frame: &mut Frame, area: Rect, fleet: &Fleet, me: &str) {
        let [list, _, below] = Layout::vertical([Constraint::Min(0), Constraint::Length(1), Constraint::Length(5)]).areas(area);
        if let Some(pick) = &self.pick {
            let rows = [head(self.lines()[self.at].0)].into_iter().chain(self.choices(fleet).0.iter().map(|label| one(label))).collect();
            return draw_titled(frame, list, rows, &[Constraint::Fill(1)], pick.selected().unwrap_or(0), &mut TableState::default());
        }
        let list = heading(frame, list, format!("Large changes in {}", fleet::name(fleet, &fleet.id)));
        let rows = self.lines().into_iter().map(|(label, value)| (true, Row::new([format!("  {label}"), value]))).collect();
        draw_titled(frame, list, rows, &[Constraint::Length(28), Constraint::Fill(1)], self.at, &mut TableState::default());
        let changed = self.rule() != fleet.second;
        let mut lines = vec![Line::styled(rule_text(self.rule()), if changed { Style::new() } else { DIM })];
        if changed && may_make(fleet, me, "second-person", &settings::rule_fields(self.rule())).is_err() {
            lines.push(Line::styled("It's only proposed: a second person has to agree to it.", WARN));
        }
        frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: true }), below);
    }

    pub fn hints() -> Line<'static> {
        hints(&[("Enter", "choose"), ("Esc", "back")])
    }
}
