//! `hawk-relay manage`: the commands on one screen, kept up to date.
//!
//! It asks the relay the same questions over the same socket, so it can't
//! see or do anything they can't. [`Screen`] holds what's shown and decides
//! what a key does, without touching a terminal; [`run`] is the loop around
//! it, with each question asked on a thread of its own so a slow answer (a
//! backup) never holds up the keys.

use std::io::IsTerminal;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use hawk_client::relay_settings::Kind;
use ratatui::crossterm::event::{self, Event as Input, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Cell, Clear, Paragraph, Row, Table, TableState, Tabs, Wrap};
use ratatui::{DefaultTerminal, Frame};
use serde::de::DeserializeOwned;

use super::{ACTIONS_HIDDEN, Activity, GroupLine, MACHINES_HIDDEN, MachineLine, Request, Status, UserLine};
use crate::auth;
use crate::joining::AskingView;
use crate::settings::SettingView;

/// How often it asks again.
const REFRESH: Duration = Duration::from_secs(2);
/// How long it waits for a key before looking for answers.
const TICK: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Overview,
    Users,
    Machines,
    Activity,
    Groups,
    Settings,
    Asking,
}

impl Tab {
    const ALL: [Self; 7] = [
        Self::Overview,
        Self::Users,
        Self::Machines,
        Self::Activity,
        Self::Groups,
        Self::Settings,
        Self::Asking,
    ];

    fn index(self) -> usize {
        Self::ALL.iter().position(|tab| *tab == self).unwrap_or(0)
    }

    /// The one `by` further along, around the ends.
    fn along(self, by: usize) -> Self {
        Self::ALL[(self.index() + by) % Self::ALL.len()]
    }
}

/// Something over the tabs, which takes the keys while it's there.
#[derive(Debug, PartialEq, Eq)]
enum Popup {
    /// Done only on `y`.
    Confirm { question: String, action: Action },
    /// The groups by number, and whether the account is in each: a number
    /// asks to change that.
    Groups { email: String, groups: Vec<(String, bool)> },
    /// What an account can take up, by number, to change.
    Limits { email: String, limits: Vec<SettingView> },
    /// A setting's values by number.
    Choose { id: String, label: String, options: Vec<(String, String)>, value: String },
    /// A setting's value, typed; or an account's own limit.
    Type { email: Option<String>, id: String, label: String, hint: String, text: String },
    /// Gone at any key.
    Message { title: &'static str, text: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Action {
    Ask(Request),
    Update,
}

/// What [`run`] has to do after a key.
#[derive(Debug, PartialEq, Eq)]
enum Effect {
    None,
    Quit,
    Refresh,
    Do(Action),
}

struct Screen {
    tab: Tab,
    status: Option<Status>,
    users: Vec<UserLine>,
    /// None when the settings don't show them.
    machines: Option<Vec<MachineLine>>,
    activity: Activity,
    groups: Vec<GroupLine>,
    settings: Vec<SettingView>,
    /// Those who wait to be approved.
    asking: Vec<AskingView>,
    /// The chosen row of each tab's table.
    chosen: [TableState; Tab::ALL.len()],
    popup: Option<Popup>,
    /// What's being done, e.g. "Backing up".
    busy: Option<&'static str>,
    /// Why the last refresh failed; what's shown is from before.
    lost: Option<String>,
}

fn read<T: DeserializeOwned>(value: serde_json::Value) -> Result<T, String> {
    serde_json::from_value(value).map_err(|error| format!("the relay's answer: {error}"))
}

impl Screen {
    fn new() -> Self {
        Self {
            tab: Tab::Overview,
            status: None,
            users: Vec::new(),
            machines: Some(Vec::new()),
            activity: Activity { events: Vec::new(), machines: true },
            groups: Vec::new(),
            settings: Vec::new(),
            asking: Vec::new(),
            chosen: std::array::from_fn(|_| TableState::new()),
            popup: None,
            busy: None,
            lost: None,
        }
    }

    // ---- answers ---------------------------------------------------------

    /// What to ask to bring this tab up to date.
    fn questions(&self) -> Vec<Request> {
        let mut questions = vec![Request::Status];
        match self.tab {
            Tab::Overview => {}
            Tab::Users => questions.extend([Request::Users, Request::Groups]),
            Tab::Groups => questions.push(Request::Groups),
            Tab::Settings => questions.push(Request::Settings),
            Tab::Asking => questions.push(Request::Asking),
            Tab::Machines => questions.push(Request::Machines),
            Tab::Activity => questions.push(Request::Activity),
        }
        questions
    }

    fn refreshed(&mut self, answers: Result<Vec<(Request, serde_json::Value)>, String>) {
        let taken = answers.and_then(|answers| {
            for (request, value) in answers {
                match request {
                    Request::Status => self.status = Some(read(value)?),
                    Request::Users => self.set_users(read(value)?),
                    Request::Machines => self.machines = read(value)?,
                    Request::Activity => self.activity = read(value)?,
                    Request::Groups => self.groups = read(value)?,
                    Request::Settings => self.settings = read(value)?,
                    Request::Asking => self.set_asking(read(value)?),
                    _ => {}
                }
            }
            Ok(())
        });
        self.lost = taken.err();
        for tab in Tab::ALL {
            let rows = self.rows(tab);
            let chosen = &mut self.chosen[tab.index()];
            match chosen.selected() {
                _ if rows == 0 => chosen.select(None),
                None => chosen.select(Some(0)),
                Some(row) => chosen.select(Some(row.min(rows - 1))),
            }
        }
    }

    /// Keeps the same account chosen when the list changes under it: `d`
    /// must not land on someone else.
    fn set_users(&mut self, users: Vec<UserLine>) {
        let before = self.chosen_user().map(|user| user.email.clone());
        self.users = users;
        if let Some(email) = before {
            let row = self.users.iter().position(|user| user.email == email);
            self.chosen[Tab::Users.index()].select(row);
        }
    }

    /// Likewise: whoever is approved is the one that was chosen, or nobody.
    fn set_asking(&mut self, asking: Vec<AskingView>) {
        let before = self.chosen_asking().map(|one| one.id);
        self.asking = asking;
        if let Some(id) = before {
            let row = self.asking.iter().position(|one| one.id == id);
            self.chosen[Tab::Asking.index()].select(row);
        }
    }

    fn done(&mut self, request: &Request, answer: Result<serde_json::Value, String>, now: i64) {
        self.busy = None;
        if let (Request::Limits { email }, Ok(value)) = (request, &answer)
            && let Ok(limits) = serde_json::from_value(value.clone())
        {
            self.popup = Some(Popup::Limits { email: email.clone(), limits });
            return;
        }
        let title = match request {
            _ if answer.is_err() => "That didn't work",
            Request::Invite => "Invite",
            Request::Backup => "Backed up",
            _ => "Done",
        };
        let text = answer
            .and_then(|value| super::describe(request, value, now).map_err(|error| error.to_string()))
            .unwrap_or_else(|error| error);
        self.popup = Some(Popup::Message { title, text });
    }

    // ---- keys ------------------------------------------------------------

    fn rows(&self, tab: Tab) -> usize {
        match tab {
            Tab::Overview => 0,
            Tab::Users => self.users.len(),
            Tab::Machines => self.machines.as_ref().map_or(0, Vec::len),
            Tab::Activity => self.activity.events.len(),
            Tab::Groups => self.groups.len(),
            Tab::Settings => self.settings.len(),
            Tab::Asking => self.asking.len(),
        }
    }

    fn chosen_user(&self) -> Option<&UserLine> {
        self.users.get(self.chosen[Tab::Users.index()].selected()?)
    }

    fn chosen_asking(&self) -> Option<&AskingView> {
        self.asking.get(self.chosen[Tab::Asking.index()].selected()?)
    }

    fn chosen_setting(&self) -> Option<&SettingView> {
        self.settings.get(self.chosen[Tab::Settings.index()].selected()?)
    }

    fn set(&mut self, setting: String, value: Option<String>) -> Effect {
        self.act(Action::Ask(Request::Set { setting, value }))
    }

    fn go(&mut self, tab: Tab) -> Effect {
        self.tab = tab;
        Effect::Refresh
    }

    /// Down by `by` rows, or up, stopping at the ends.
    fn step(&mut self, by: isize) -> Effect {
        let rows = self.rows(self.tab);
        let chosen = &mut self.chosen[self.tab.index()];
        if rows > 0 {
            chosen.select(Some(chosen.selected().unwrap_or(0).saturating_add_signed(by).min(rows - 1)));
        }
        Effect::None
    }

    fn confirm(&mut self, question: String, action: Action) -> Effect {
        self.popup = Some(Popup::Confirm { question, action });
        Effect::None
    }

    fn act(&mut self, action: Action) -> Effect {
        self.busy = Some(match &action {
            Action::Ask(Request::Backup) => "Backing up",
            Action::Update => "Updating",
            Action::Ask(_) => "Working",
        });
        Effect::Do(action)
    }

    fn key(&mut self, key: KeyEvent) -> Effect {
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            return if key.code == KeyCode::Char('c') { Effect::Quit } else { Effect::None };
        }
        match self.popup.take() {
            Some(Popup::Type { email, id, label, hint, mut text }) => {
                match key.code {
                    KeyCode::Enter => {
                        let Some(email) = email else { return self.set(id, Some(text)) };
                        // With nothing typed, it's what everyone may.
                        let value = Some(text).filter(|text| !text.trim().is_empty());
                        return self.act(Action::Ask(Request::Limit { email, limit: id, value }));
                    }
                    KeyCode::Esc => return Effect::None,
                    KeyCode::Backspace => _ = text.pop(),
                    KeyCode::Char(character) if text.len() < LONGEST_VALUE => text.push(character),
                    _ => {}
                }
                self.popup = Some(Popup::Type { email, id, label, hint, text });
                return Effect::None;
            }
            Some(Popup::Limits { email, limits }) => {
                let KeyCode::Char(digit @ '1'..='9') = key.code else { return Effect::None };
                let Some(SettingView { id, label, kind, value, changed, start, .. }) =
                    limits.into_iter().nth(digit as usize - '1' as usize)
                else {
                    return Effect::None;
                };
                let Kind::Number { least, most, unit, .. } = kind else { return Effect::None };
                let hint = format!("{least} to {most} {unit}. Empty for everyone's: {start}.");
                let text = if changed { value } else { String::new() };
                self.popup = Some(Popup::Type { label: format!("{label}, for {email}"), email: Some(email), id, hint, text });
                return Effect::None;
            }
            Some(Popup::Choose { id, options, .. }) => {
                let KeyCode::Char(digit @ '1'..='9') = key.code else { return Effect::None };
                let chosen = options.into_iter().nth(digit as usize - '1' as usize);
                return chosen.map_or(Effect::None, |(value, _)| self.set(id, Some(value)));
            }
            Some(Popup::Confirm { action, .. }) if key.code == KeyCode::Char('y') => return self.act(action),
            Some(Popup::Groups { email, groups }) => {
                let KeyCode::Char(digit @ '1'..='9') = key.code else { return Effect::None };
                let Some((group, member)) = groups.into_iter().nth(digit as usize - '1' as usize) else {
                    return Effect::None;
                };
                let question = if member {
                    format!("Take {email} out of {group}?")
                } else {
                    format!("Put {email} in {group}? They can then do what it may on this relay.")
                };
                return self.confirm(question, Action::Ask(Request::SetMember { email, group, member: !member }));
            }
            Some(_) => return Effect::None,
            None => {}
        }
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => return Effect::Quit,
            KeyCode::Tab | KeyCode::Right => return self.go(self.tab.along(1)),
            KeyCode::BackTab | KeyCode::Left => return self.go(self.tab.along(Tab::ALL.len() - 1)),
            KeyCode::Char(digit @ '1'..='7') => return self.go(Tab::ALL[digit as usize - '1' as usize]),
            KeyCode::Down | KeyCode::Char('j') => return self.step(1),
            KeyCode::Up | KeyCode::Char('k') => return self.step(-1),
            KeyCode::PageDown => return self.step(10),
            KeyCode::PageUp => return self.step(-10),
            KeyCode::Home => return self.step(isize::MIN),
            KeyCode::End => return self.step(isize::MAX),
            _ => {}
        }
        // One thing at a time.
        if self.busy.is_some() {
            return Effect::None;
        }
        match key.code {
            KeyCode::Char('i') => {
                self.confirm("Make an invite link, for one new account?".into(), Action::Ask(Request::Invite))
            }
            KeyCode::Char('b') => self.act(Action::Ask(Request::Backup)),
            KeyCode::Char('u') => self.confirm(
                "Look for a newer release and install it? Everyone is disconnected while the relay restarts.".into(),
                Action::Update,
            ),
            KeyCode::Enter if self.tab == Tab::Settings => {
                let Some(setting) = self.chosen_setting().cloned() else { return Effect::None };
                let SettingView { id, label, hint, value, kind, .. } = setting;
                self.popup = Some(match kind {
                    Kind::Switch => {
                        let options = [("on", "On"), ("off", "Off")].map(|(value, name)| (value.to_owned(), name.to_owned()));
                        Popup::Choose { id, label, options: options.into(), value }
                    }
                    Kind::Choice { options } => Popup::Choose { id, label, options, value },
                    Kind::Number { least, most, unit, .. } => {
                        Popup::Type { email: None, id, label, hint: format!("{least} to {most} {unit}. {hint}"), text: value }
                    }
                    Kind::Networks => Popup::Type { email: None, id, label, hint: format!("{hint} With commas between them."), text: value },
                });
                Effect::None
            }
            KeyCode::Char('r') if self.tab == Tab::Settings => {
                let Some(setting) = self.chosen_setting().filter(|setting| setting.changed) else { return Effect::None };
                let question = format!("Set “{}” back to {}?", setting.label, setting.start);
                let request = Request::Set { setting: setting.id.clone(), value: None };
                self.confirm(question, Action::Ask(request))
            }
            KeyCode::Char('a' | 'x') if self.tab == Tab::Asking => {
                let Some(email) = self.chosen_asking().map(|one| one.email.clone()) else { return Effect::None };
                let approve = key.code == KeyCode::Char('a');
                let question = if approve {
                    format!("Let {email} in? They get an account on this relay.")
                } else {
                    format!("Refuse {email}? What they entered is deleted. They can ask again.")
                };
                self.confirm(question, Action::Ask(Request::Answer { email, approve }))
            }
            KeyCode::Char('l') if self.tab == Tab::Users => {
                let Some(email) = self.chosen_user().map(|user| user.email.clone()) else { return Effect::None };
                self.act(Action::Ask(Request::Limits { email }))
            }
            KeyCode::Char('g') if self.tab == Tab::Users => {
                let Some(email) = self.chosen_user().map(|user| user.email.clone()) else { return Effect::None };
                let groups = self.groups.iter().map(|group| (group.name.clone(), group.people.contains(&email)));
                self.popup = Some(Popup::Groups { groups: groups.collect(), email });
                Effect::None
            }
            KeyCode::Char('d' | 't') if self.tab == Tab::Users => {
                let Some(user) = self.chosen_user() else { return Effect::None };
                let (email, disabled) = (user.email.clone(), user.disabled);
                let (question, request) = match key.code {
                    KeyCode::Char('t') => (
                        format!(
                            "Remove every second factor from {email}? They're signed out, and their password alone \
                             is enough to sign in."
                        ),
                        Request::ResetTwoFactor { email },
                    ),
                    _ if disabled => {
                        (format!("Let {email} sign in again?"), Request::SetDisabled { email, disabled: false })
                    }
                    _ => (
                        format!("Disable {email}? They're signed out everywhere and can't sign in."),
                        Request::SetDisabled { email, disabled: true },
                    ),
                };
                self.confirm(question, Action::Ask(request))
            }
            _ => Effect::None,
        }
    }

    // ---- drawing ---------------------------------------------------------

    fn draw(&mut self, frame: &mut Frame, now: i64) {
        let [top, body, bottom] =
            Layout::vertical([Constraint::Length(2), Constraint::Min(3), Constraint::Length(2)]).areas(frame.area());
        let (online, machines, users) = self
            .status
            .as_ref()
            .map_or((0, 0, 0), |status| (status.machines_online, status.machines, status.users));
        let titles = [
            "1 Overview".to_owned(),
            format!("2 Users {users}"),
            format!("3 Machines {online}/{machines}"),
            "4 Activity".to_owned(),
            "5 Groups".to_owned(),
            "6 Settings".to_owned(),
            format!("7 Asking {}", self.status.as_ref().map_or(0, |status| status.asking)),
        ];
        let tabs = Tabs::new(titles)
            .select(self.tab.index())
            .highlight_style(Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD))
            .block(Block::new().borders(Borders::BOTTOM).border_style(Style::new().fg(Color::DarkGray)));
        frame.render_widget(tabs, top);

        match self.tab {
            _ if self.status.is_none() => {
                let text = self.lost.as_deref().unwrap_or("Asking the relay…");
                frame.render_widget(Paragraph::new(text).wrap(Wrap { trim: false }), body);
            }
            Tab::Overview => self.draw_overview(frame, body, now),
            Tab::Users => self.draw_users(frame, body),
            Tab::Machines => self.draw_machines(frame, body, now),
            Tab::Activity => self.draw_activity(frame, body),
            Tab::Groups => self.draw_groups(frame, body),
            Tab::Settings => self.draw_settings(frame, body),
            Tab::Asking => self.draw_asking(frame, body, now),
        }
        self.draw_bottom(frame, bottom);
        self.draw_popup(frame);
    }

    fn draw_overview(&self, frame: &mut Frame, area: Rect, now: i64) {
        let Some(status) = &self.status else { return };
        let soon = status
            .tls
            .as_ref()
            .and_then(|tls| tls.expires_at)
            .is_some_and(|at| at - now < super::CERTIFICATE_SOON);
        let lines = super::status_lines(status, now).into_iter().map(|(name, value)| {
            let warn = (name == "Certificate" && soon) || (name == "Backups" && status.backups.is_none());
            let style = if warn { Style::new().fg(Color::Yellow) } else { Style::new() };
            Line::from(vec![Span::styled(format!("{name:<13}"), DIM), Span::styled(value, style)])
        });
        frame.render_widget(Paragraph::new(lines.collect::<Vec<_>>()).wrap(Wrap { trim: false }), area);
    }

    fn draw_users(&mut self, frame: &mut Frame, area: Rect) {
        let rows = self.users.iter().map(|user| {
            let style = if user.disabled { DIM } else { Style::new() };
            let cells = [
                user.email.clone(),
                user.machines(),
                super::day(user.created_at),
                user.notes(),
            ];
            Row::new(cells).style(style)
        });
        let widths = [Constraint::Fill(3), Constraint::Length(10), Constraint::Length(10), Constraint::Fill(3)];
        let table = table(["Email", "Machines", "Since", ""], widths, rows.collect());
        frame.render_stateful_widget(table, area, &mut self.chosen[Tab::Users.index()]);
    }

    fn draw_machines(&mut self, frame: &mut Frame, area: Rect, now: i64) {
        let machines = match &self.machines {
            Some(machines) if !machines.is_empty() => machines,
            none => {
                let text = if none.is_some() { "No machines yet." } else { MACHINES_HIDDEN };
                frame.render_widget(Paragraph::new(text).wrap(Wrap { trim: false }), area);
                return;
            }
        };
        let rows = machines.iter().map(|machine| {
            let seen = if machine.online { Style::new().fg(Color::Green) } else { DIM };
            Row::new([
                Cell::new(machine.name.clone()),
                Cell::new(machine.owner.clone()),
                Cell::new(machine.seen(now)).style(seen),
                Cell::new(machine.version.clone().unwrap_or_default()),
                Cell::new(machine.watching()),
            ])
        });
        let widths = [
            Constraint::Fill(2),
            Constraint::Fill(3),
            Constraint::Length(18),
            Constraint::Length(14),
            Constraint::Length(12),
        ];
        let table = table(["Machine", "Owner", "Seen", "Release", ""], widths, rows.collect());
        frame.render_stateful_widget(table, area, &mut self.chosen[Tab::Machines.index()]);
    }

    fn draw_activity(&mut self, frame: &mut Frame, area: Rect) {
        let hidden = if self.activity.machines { 0 } else { 3 };
        let [area, note] = Layout::vertical([Constraint::Min(1), Constraint::Length(hidden)]).areas(area);
        if hidden > 0 {
            frame.render_widget(Paragraph::new(format!("\n{ACTIONS_HIDDEN}")).style(DIM), note);
        }
        let rows = self.activity.events.iter().map(|line| {
            Row::new([
                super::minute(line.at),
                line.who().to_owned(),
                line.what(),
                line.about(),
                line.ip.clone().unwrap_or_default(),
            ])
        });
        let widths = [
            Constraint::Length(16),
            Constraint::Fill(3),
            Constraint::Length(22),
            Constraint::Fill(3),
            Constraint::Fill(2),
        ];
        let table = table(["When (UTC)", "Who", "What", "About", "From"], widths, rows.collect());
        frame.render_stateful_widget(table, area, &mut self.chosen[Tab::Activity.index()]);
    }

    fn draw_asking(&mut self, frame: &mut Frame, area: Rect, now: i64) {
        if self.asking.is_empty() {
            frame.render_widget(Paragraph::new("Nobody waits for an answer."), area);
            return;
        }
        let rows = self.asking.iter().map(|one| Row::new(one.cells(now)));
        let widths = [Constraint::Fill(3), Constraint::Length(16), Constraint::Fill(4), Constraint::Length(20)];
        let table = table(["Email", "Asked", "Who they say they are", ""], widths, rows.collect());
        frame.render_stateful_widget(table, area, &mut self.chosen[Tab::Asking.index()]);
    }

    fn draw_groups(&mut self, frame: &mut Frame, area: Rect) {
        let rows = self.groups.iter().map(|group| Row::new(group.cells()));
        let widths = [Constraint::Fill(2), Constraint::Fill(3), Constraint::Fill(4)];
        let table = table(["Group", "People", "May do"], widths, rows.collect());
        frame.render_stateful_widget(table, area, &mut self.chosen[Tab::Groups.index()]);
    }

    fn draw_settings(&mut self, frame: &mut Frame, area: Rect) {
        let rows = self.settings.iter().map(|setting| {
            let start = if setting.changed { format!("was {}", setting.start) } else { String::new() };
            Row::new([setting.part.clone(), setting.label.clone(), setting.shown.clone(), start])
        });
        let widths = [Constraint::Length(12), Constraint::Fill(3), Constraint::Fill(2), Constraint::Fill(2)];
        let table = table(["Part", "Setting", "Now", ""], widths, rows.collect());
        frame.render_stateful_widget(table, area, &mut self.chosen[Tab::Settings.index()]);
    }

    fn draw_bottom(&self, frame: &mut Frame, area: Rect) {
        let [state, keys] = Layout::vertical([Constraint::Length(1), Constraint::Length(1)]).areas(area);
        // Before the first answer, the reason takes the body.
        if let (Some(lost), Some(_)) = (&self.lost, &self.status) {
            let text = format!("Not up to date: {lost}");
            frame.render_widget(Paragraph::new(text).style(Style::new().fg(Color::Yellow)), state);
        } else if let Some(busy) = self.busy {
            frame.render_widget(Paragraph::new(format!("{busy}…")).style(Style::new().fg(Color::Cyan)), state);
        }
        let mut hints = vec![("←→", "tab"), ("i", "invite"), ("b", "back up"), ("u", "update")];
        if self.tab == Tab::Users {
            let disabled = self.chosen_user().is_some_and(|user| user.disabled);
            hints.extend([("d", if disabled { "enable" } else { "disable" }), ("t", "reset two-factor"), ("g", "groups"), ("l", "limits")]);
        }
        if self.tab == Tab::Asking && !self.asking.is_empty() {
            hints.extend([("a", "approve"), ("x", "refuse")]);
        }
        if self.tab == Tab::Settings {
            hints.push(("Enter", "change"));
            if self.chosen_setting().is_some_and(|setting| setting.changed) {
                hints.push(("r", "set back"));
            }
        }
        hints.push(("q", "quit"));
        let hints = hints.into_iter().flat_map(|(key, does)| {
            [Span::styled(key, Style::new().fg(Color::Cyan)), Span::styled(format!(" {does}   "), DIM)]
        });
        frame.render_widget(Line::from_iter(hints), keys);
    }

    fn draw_popup(&self, frame: &mut Frame) {
        let listed;
        let (title, text, hint) = match &self.popup {
            None => return,
            Some(Popup::Groups { email, groups }) => {
                let line = |(at, (name, member)): (usize, &(String, bool))| {
                    format!("{} {} {name}\n", at + 1, if *member { "[x]" } else { "[ ]" })
                };
                // More than there are keys for: hawk-relay add-to-group.
                listed = format!("{email}\n\n{}", groups.iter().take(9).enumerate().map(line).collect::<String>());
                ("Groups", &listed, "a number to put in or take out   any other key to close")
            }
            Some(Popup::Limits { email, limits }) => {
                let line = |(at, limit): (usize, &SettingView)| {
                    let own = if limit.changed { "  (its own)" } else { "" };
                    format!("{} {}: {}{own}\n", at + 1, limit.label, limit.shown)
                };
                listed = format!("{email}\n\n{}", limits.iter().enumerate().map(line).collect::<String>());
                ("Limits", &listed, "a number to change   any other key to close")
            }
            Some(Popup::Choose { label, options, value, .. }) => {
                let line = |(at, (one, name)): (usize, &(String, String))| {
                    format!("{} {} {name}\n", at + 1, if one == value { "(*)" } else { "( )" })
                };
                listed = format!("{label}\n\n{}", options.iter().enumerate().map(line).collect::<String>());
                ("Change it", &listed, "a number to choose   any other key to close")
            }
            Some(Popup::Type { label, hint, text, .. }) => {
                listed = format!("{label}\n{hint}\n\n> {text}_");
                ("Change it", &listed, "Enter to set   Esc to close")
            }
            Some(Popup::Confirm { question, .. }) => ("Sure?", question, "y yes   any other key no"),
            Some(Popup::Message { title, text }) => (*title, text, "any key to close"),
        };
        let width = frame.area().width.saturating_sub(4).min(90);
        let paragraph = Paragraph::new(text.as_str()).wrap(Wrap { trim: false });
        let lines = wrapped(text, width.saturating_sub(4));
        let area = frame.area().centered(Constraint::Length(width), Constraint::Length(lines.saturating_add(2)));
        let block = Block::bordered()
            .title(format!(" {title} "))
            .title_bottom(Line::styled(format!(" {hint} "), DIM))
            .border_style(Style::new().fg(Color::Cyan))
            .padding(ratatui::widgets::Padding::horizontal(1));
        frame.render_widget(Clear, area);
        frame.render_widget(paragraph.block(block), area);
    }
}

/// As long as a full list of networks, with room left in a request.
const LONGEST_VALUE: usize = 16 * 1024;
const DIM: Style = Style::new().fg(Color::DarkGray);

/// The most lines `text` takes at `width`, words kept whole.
fn wrapped(text: &str, width: u16) -> u16 {
    let width = usize::from(width.max(1));
    let lines = text.lines().map(|line| {
        let (mut lines, mut used) = (1, 0);
        for word in line.split_whitespace().map(|word| word.chars().count()) {
            if used > 0 && used + 1 + word > width {
                lines += 1;
                used = 0;
            }
            used += word + usize::from(used > 0);
            // A word longer than the line, such as a link, is cut across several.
            lines += (used - 1) / width;
            used = (used - 1) % width + 1;
        }
        lines
    });
    u16::try_from(lines.sum::<usize>()).unwrap_or(u16::MAX)
}

fn table<const COLUMNS: usize>(
    header: [&'static str; COLUMNS],
    widths: [Constraint; COLUMNS],
    rows: Vec<Row<'static>>,
) -> Table<'static> {
    Table::new(rows, widths)
        .header(Row::new(header).style(DIM))
        .column_spacing(2)
        .row_highlight_style(Style::new().add_modifier(Modifier::REVERSED))
}

// ---- the loop ------------------------------------------------------------

enum Answered {
    Refresh(Result<Vec<(Request, serde_json::Value)>, String>),
    Action(Request, Result<serde_json::Value, String>),
}

/// Asks away from the keys. Answers come cleaned: nobody's machine is called
/// something that moves the cursor.
fn ask(sockets: &Arc<Vec<PathBuf>>, request: &Request) -> Result<serde_json::Value, String> {
    super::ask(sockets, request).map(super::clean)
}

pub fn run(sockets: Vec<PathBuf>) -> Result<(), String> {
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return Err("`manage` needs a terminal. In a script, use status, users, machines and the others".into());
    }
    // Before the screen is taken over: no relay, or not allowed.
    super::ask(&sockets, &Request::Status)?;
    let ended = start().and_then(|mut terminal| main_loop(&mut terminal, &Arc::new(sockets)));
    ratatui::restore();
    ended.map_err(|error| format!("the terminal: {error}"))
}

/// A blank full screen. The Linux console has no second one, so there it
/// still has what the shell printed. `Terminal::clear` would ask where the
/// cursor is, which not every terminal answers.
fn start() -> std::io::Result<DefaultTerminal> {
    use ratatui::crossterm::terminal::{Clear, ClearType};
    let terminal = ratatui::try_init()?;
    ratatui::crossterm::execute!(std::io::stdout(), Clear(ClearType::All))?;
    Ok(terminal)
}

fn main_loop(terminal: &mut DefaultTerminal, sockets: &Arc<Vec<PathBuf>>) -> std::io::Result<()> {
    let mut screen = Screen::new();
    let (answers, answered): (Sender<Answered>, Receiver<Answered>) = channel();
    // One refresh at a time, and the next a while after the last came back.
    let mut refreshing = false;
    let mut next = Instant::now();
    loop {
        if !refreshing && Instant::now() >= next {
            refreshing = true;
            let (sockets, answers, questions) = (Arc::clone(sockets), answers.clone(), screen.questions());
            std::thread::spawn(move || {
                let taken = questions.into_iter().map(|request| Ok((request.clone(), ask(&sockets, &request)?)));
                let _ = answers.send(Answered::Refresh(taken.collect()));
            });
        }
        terminal.draw(|frame| screen.draw(frame, auth::now()))?;
        let effect = if event::poll(TICK)? {
            match event::read()? {
                Input::Key(key) if key.kind != KeyEventKind::Release => screen.key(key),
                _ => Effect::None,
            }
        } else {
            Effect::None
        };
        for answer in answered.try_iter() {
            match answer {
                Answered::Refresh(answers) => {
                    refreshing = false;
                    next = Instant::now() + REFRESH;
                    screen.refreshed(answers);
                }
                Answered::Action(request, answer) => {
                    screen.done(&request, answer, auth::now());
                    next = Instant::now();
                }
            }
        }
        match effect {
            Effect::None => {}
            Effect::Quit => return Ok(()),
            Effect::Refresh => next = Instant::now(),
            Effect::Do(Action::Update) => {
                update(terminal)?;
                screen.busy = None;
                next = Instant::now();
            }
            Effect::Do(Action::Ask(request)) => {
                let (sockets, answers) = (Arc::clone(sockets), answers.clone());
                std::thread::spawn(move || {
                    let answer = ask(&sockets, &request);
                    let _ = answers.send(Answered::Action(request, answer));
                });
            }
        }
    }
}

/// hawk-setup prints what it does, so it gets the terminal for a while.
fn update(terminal: &mut DefaultTerminal) -> std::io::Result<()> {
    ratatui::try_restore()?;
    if let Err(error) = super::update(false) {
        println!("{error}");
    }
    println!("\nPress Enter to go back.");
    std::io::stdin().read_line(&mut String::new())?;
    *terminal = start()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use serde_json::json;

    use super::*;

    const NOW: i64 = 1_798_000_000;

    fn press(screen: &mut Screen, code: KeyCode) -> Effect {
        screen.key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    fn status() -> serde_json::Value {
        json!({
            "version": "1.2.3", "protocol": 12, "startedAt": NOW - 7200, "address": "https://relay.example.com",
            "tls": { "pin": "abc=", "expiresAt": NOW + 5 * 86400 }, "users": 2, "disabledUsers": 0,
            "pendingInvites": 0, "asking": 1, "machines": 3, "machinesOnline": 1, "dashboards": 1, "views": 1,
            "databaseBytes": 4096, "backups": null, "mail": false,
        })
    }

    fn user(email: &str, disabled: bool) -> serde_json::Value {
        json!({ "email": email, "groups": [], "disabled": disabled, "twoFactor": true, "limitedNetworks": false, "ownLimits": false,
                "createdAt": NOW, "machines": 1, "machinesOnline": 0 })
    }

    fn with_users(users: serde_json::Value) -> Screen {
        let mut screen = Screen::new();
        press(&mut screen, KeyCode::Char('2'));
        screen.refreshed(Ok(vec![(Request::Status, status()), (Request::Users, users)]));
        screen
    }

    fn drawn(screen: &mut Screen, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| screen.draw(frame, NOW)).unwrap();
        terminal.backend().to_string()
    }

    #[test]
    fn an_accounts_limits_are_listed_and_typed() {
        let mut screen = Screen::new();
        press(&mut screen, KeyCode::Char('2'));
        screen.refreshed(Ok(vec![(Request::Users, json!([user("bob@example.com", false)]))]));
        let ask = Request::Limits { email: "bob@example.com".into() };
        press(&mut screen, KeyCode::Down);
        assert_eq!(press(&mut screen, KeyCode::Char('l')), Effect::Do(Action::Ask(ask.clone())));
        let own = [(crate::limits::VIEWS.to_owned(), "5".to_owned())].into();
        let limits = crate::settings::limits(&crate::settings::Settings::of(&[]).now(), &own);
        screen.done(&ask, Ok(serde_json::to_value(limits).unwrap()), NOW);
        let shown = drawn(&mut screen, 100, 16);
        for expected in ["1 Machines: No limit", "2 Machines open at once: 5 machines  (its own)", "3 Bandwidth: No limit"] {
            assert!(shown.contains(expected), "{expected:?} in\n{shown}");
        }
        press(&mut screen, KeyCode::Char('2'));
        press(&mut screen, KeyCode::Backspace);
        let limit = |value| Request::Limit { email: "bob@example.com".into(), limit: crate::limits::VIEWS.into(), value };
        assert_eq!(press(&mut screen, KeyCode::Enter), Effect::Do(Action::Ask(limit(None))));
    }

    #[test]
    fn moves_between_tabs_and_asks_for_what_each_shows() {
        let mut screen = Screen::new();
        assert_eq!(screen.questions(), [Request::Status]);
        assert_eq!(press(&mut screen, KeyCode::Tab), Effect::Refresh);
        assert_eq!(screen.questions(), [Request::Status, Request::Users, Request::Groups]);
        press(&mut screen, KeyCode::Left);
        press(&mut screen, KeyCode::Left);
        assert_eq!(screen.tab, Tab::Asking);
        assert_eq!(press(&mut screen, KeyCode::Char('q')), Effect::Quit);
        assert_eq!(screen.key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)), Effect::Quit);
    }

    #[test]
    fn nothing_is_done_to_an_account_without_a_yes() {
        let mut screen = with_users(json!([user("a@b.c", false), user("bob@b.c", false)]));
        press(&mut screen, KeyCode::Down);
        for no in [KeyCode::Char('n'), KeyCode::Enter, KeyCode::Esc] {
            assert_eq!(press(&mut screen, KeyCode::Char('d')), Effect::None);
            assert_eq!(press(&mut screen, no), Effect::None);
            assert_eq!(screen.popup, None);
        }
        press(&mut screen, KeyCode::Char('d'));
        let disable = Request::SetDisabled { email: "bob@b.c".into(), disabled: true };
        assert_eq!(press(&mut screen, KeyCode::Char('y')), Effect::Do(Action::Ask(disable)));
        // Busy with it: nothing else starts, and the tabs still work.
        assert_eq!(press(&mut screen, KeyCode::Char('b')), Effect::None);
        assert_eq!(press(&mut screen, KeyCode::Char('3')), Effect::Refresh);
    }

    #[test]
    fn puts_someone_in_a_group_and_takes_them_out() {
        let mut screen = with_users(json!([user("bob@example.com", false)]));
        let groups = json!([{ "name": "Administrators", "permissions": ["*"], "people": ["sam@example.com"] },
                            { "name": "Help desk", "permissions": ["accounts.see"], "people": ["bob@example.com"] }]);
        screen.refreshed(Ok(vec![(Request::Groups, groups)]));
        press(&mut screen, KeyCode::Char('g'));
        let shown = drawn(&mut screen, 90, 20);
        assert!(shown.contains("1 [ ] Administrators") && shown.contains("2 [x] Help desk"), "{shown}");
        press(&mut screen, KeyCode::Char('3'));
        assert_eq!(screen.popup, None);
        for (digit, group, member) in [('1', "Administrators", true), ('2', "Help desk", false)] {
            press(&mut screen, KeyCode::Char('g'));
            assert_eq!(press(&mut screen, KeyCode::Char(digit)), Effect::None, "it asks first");
            let request = Request::SetMember { email: "bob@example.com".into(), group: group.into(), member };
            assert_eq!(press(&mut screen, KeyCode::Char('y')), Effect::Do(Action::Ask(request)));
            screen.busy = None;
        }
        press(&mut screen, KeyCode::Char('5'));
        let shown = drawn(&mut screen, 90, 20);
        assert!(shown.contains("everything") && shown.contains("sam@example.com"), "{shown}");
    }

    #[test]
    fn settings_are_chosen_typed_and_set_back() {
        let mut screen = with_users(json!([]));
        press(&mut screen, KeyCode::Char('6'));
        assert_eq!(screen.questions(), [Request::Status, Request::Settings]);
        let one = |id: &str, kind: serde_json::Value, value: &str, changed: bool| {
            json!({ "id": id, "part": "Keeping", "label": id, "hint": "", "kind": kind, "value": value,
                    "shown": value, "start": "90", "changed": changed, "may": true })
        };
        let number = json!({ "type": "number", "least": 0, "most": 100, "unit": "days", "zero": null });
        let settings = json!([one("a.switch", json!({ "type": "switch" }), "off", false), one("a.number", number, "30", true)]);
        screen.refreshed(Ok(vec![(Request::Settings, settings)]));
        let set = |setting: &str, value: Option<&str>| {
            Effect::Do(Action::Ask(Request::Set { setting: setting.into(), value: value.map(str::to_owned) }))
        };
        press(&mut screen, KeyCode::Enter);
        let shown = drawn(&mut screen, 90, 20);
        assert!(shown.contains("1 ( ) On") && shown.contains("2 (*) Off"), "{shown}");
        assert_eq!(press(&mut screen, KeyCode::Char('1')), set("a.switch", Some("on")));
        screen.busy = None;

        press(&mut screen, KeyCode::Down);
        press(&mut screen, KeyCode::Enter);
        // Every key is text here, `q` and the tabs' numbers too.
        for code in [KeyCode::Backspace, KeyCode::Char('q'), KeyCode::Backspace, KeyCode::Char('6')] {
            assert_eq!(press(&mut screen, code), Effect::None);
        }
        assert!(drawn(&mut screen, 90, 20).contains("> 36_"));
        assert_eq!(press(&mut screen, KeyCode::Enter), set("a.number", Some("36")));
        screen.busy = None;
        press(&mut screen, KeyCode::Enter);
        assert_eq!(press(&mut screen, KeyCode::Esc), Effect::None);
        press(&mut screen, KeyCode::Char('r'));
        assert_eq!(press(&mut screen, KeyCode::Char('y')), set("a.number", None));
    }

    #[test]
    fn the_question_and_what_is_done_name_the_same_account() {
        let mut screen = with_users(json!([user("a@b.c", false), user("bob@b.c", true)]));
        press(&mut screen, KeyCode::Down);
        press(&mut screen, KeyCode::Char('d'));
        // The list changes while the question is up, and again after.
        screen.refreshed(Ok(vec![(Request::Users, json!([user("bob@b.c", true), user("z@b.c", false)]))]));
        assert!(drawn(&mut screen, 80, 20).contains("Let bob@b.c sign in again?"));
        let enable = Request::SetDisabled { email: "bob@b.c".into(), disabled: false };
        assert_eq!(press(&mut screen, KeyCode::Char('y')), Effect::Do(Action::Ask(enable)));
        assert_eq!(screen.chosen_user().unwrap().email, "bob@b.c");
    }

    #[test]
    fn an_account_that_went_away_leaves_no_one_chosen_by_surprise() {
        let mut screen = with_users(json!([user("a@b.c", false), user("bob@b.c", false)]));
        press(&mut screen, KeyCode::End);
        screen.refreshed(Ok(vec![(Request::Users, json!([user("a@b.c", false)]))]));
        assert_eq!(screen.chosen_user().unwrap().email, "a@b.c");
        screen.refreshed(Ok(vec![(Request::Users, json!([]))]));
        assert!(screen.chosen_user().is_none());
        assert_eq!(press(&mut screen, KeyCode::Char('d')), Effect::None);
        assert_eq!(screen.popup, None);
    }

    #[test]
    fn shows_each_tab() {
        let mut screen = with_users(json!([user("bob@example.com", true)]));
        let users = drawn(&mut screen, 90, 14);
        for shown in ["2 Users 2", "3 Machines 1/3", "bob@example.com", "disabled", "d enable", "t reset two-factor"] {
            assert!(users.contains(shown), "{shown:?} in\n{users}");
        }

        press(&mut screen, KeyCode::Char('3'));
        let machine = json!([{ "name": "desk", "owner": "bob@example.com", "online": true, "lastSeenAt": null,
                               "version": "1.2.0", "viewers": 1 }]);
        screen.refreshed(Ok(vec![(Request::Machines, machine)]));
        let machines = drawn(&mut screen, 90, 14);
        for shown in ["desk", "online", "1.2.0", "1 watching"] {
            assert!(machines.contains(shown), "{shown:?} in\n{machines}");
        }

        // Or why they aren't there.
        screen.refreshed(Ok(vec![(Request::Machines, json!(null))]));
        assert!(drawn(&mut screen, 90, 14).contains("set operators.machines on"));
        press(&mut screen, KeyCode::Char('4'));
        let signed_in = json!({ "at": NOW, "kind": "sign_in", "who": "bob@example.com", "fromTerminal": false,
                                "about": null, "machine": null, "ip": null, "reason": null, "name": null, "value": null });
        for machines in [false, true] {
            let activity = json!({ "events": [signed_in], "machines": machines });
            screen.refreshed(Ok(vec![(Request::Activity, activity)]));
            let text = drawn(&mut screen, 90, 14);
            assert!(text.contains("sign in") && text.contains("set operators.actions on") != machines, "{text}");
        }

        press(&mut screen, KeyCode::Char('7'));
        let one = |id: i64, email: &str| {
            json!({ "id": id, "email": email, "note": "Kim, from work", "askedAt": NOW - 7200, "confirmed": false })
        };
        screen.refreshed(Ok(vec![(Request::Asking, json!([one(5, "kim@example.com")]))]));
        let asking = drawn(&mut screen, 100, 14);
        for shown in ["7 Asking 1", "kim@example.com", "2 hours ago", "Kim, from work", "not confirmed", "a approve"] {
            assert!(asking.contains(shown), "{shown:?} in\n{asking}");
        }
        // Somebody new above: still the one that was chosen.
        screen.refreshed(Ok(vec![(Request::Asking, json!([one(4, "eve@example.com"), one(5, "kim@example.com")]))]));
        press(&mut screen, KeyCode::Char('a'));
        let approve = Request::Answer { email: "kim@example.com".into(), approve: true };
        assert_eq!(press(&mut screen, KeyCode::Char('y')), Effect::Do(Action::Ask(approve)));
        screen.busy = None;

        press(&mut screen, KeyCode::Char('1'));
        let overview = drawn(&mut screen, 90, 20);
        for shown in ["https://relay.example.com", "(5 days left)", "off (set HAWK_BACKUP_DIR)", "abc="] {
            assert!(overview.contains(shown), "{shown:?} in\n{overview}");
        }
    }

    #[test]
    fn says_when_the_relay_stopped_answering_and_recovers() {
        let mut screen = with_users(json!([user("bob@example.com", false)]));
        screen.refreshed(Err("the relay isn't running".into()));
        let text = drawn(&mut screen, 90, 14);
        assert!(text.contains("Not up to date: the relay isn't running"), "{text}");
        assert!(text.contains("bob@example.com"), "{text}");
        screen.refreshed(Ok(vec![(Request::Status, status())]));
        assert!(!drawn(&mut screen, 90, 14).contains("Not up to date"));
    }

    #[test]
    fn an_invite_link_is_shown_whole() {
        let url = format!("https://relay.example.com/invite/{}", "x".repeat(43));
        let mut screen = with_users(json!([]));
        press(&mut screen, KeyCode::Char('i'));
        assert_eq!(press(&mut screen, KeyCode::Char('y')), Effect::Do(Action::Ask(Request::Invite)));
        screen.done(&Request::Invite, Ok(json!({ "url": url, "expiresAt": NOW })), NOW);
        assert!(drawn(&mut screen, 100, 20).contains(&url));
        // Cut across lines on a narrow terminal, none of it lost.
        let narrow = drawn(&mut screen, 40, 24);
        assert_eq!(narrow.matches('x').count(), url.matches('x').count(), "{narrow}");
        assert!(narrow.contains("2026"), "{narrow}");
        press(&mut screen, KeyCode::Enter);
        assert_eq!(screen.popup, None);
    }

    #[test]
    fn fits_a_tiny_terminal() {
        let mut screen = with_users(json!([user("bob@example.com", false)]));
        press(&mut screen, KeyCode::Char('d'));
        for (width, height) in [(1, 1), (5, 3), (20, 5), (300, 80)] {
            drawn(&mut screen, width, height);
        }
    }

    #[test]
    fn counts_wrapped_lines() {
        assert_eq!(wrapped("one two", 7), 1);
        assert_eq!(wrapped("one two", 6), 2);
        assert_eq!(wrapped("abcdefgh", 3), 3);
        assert_eq!(wrapped("a\nb", 9), 2);
        assert_eq!(wrapped("", 9), 0);
    }
}
