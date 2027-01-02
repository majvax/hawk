//! The commands on one screen, kept up to date: `hawk-relay manage`, and
//! `hawk relay` from afar.
//!
//! It asks the relay the same questions as they do, so it can't see or do
//! anything they can't. [`Screen`] holds what's shown and decides
//! what a key does, without touching a terminal; [`run`] is the loop around
//! it, with each question asked on a thread of its own so a slow answer (a
//! backup) never holds up the keys.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{self, Event as Input, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Cell, Clear, Paragraph, Row, Table, TableState, Tabs, Wrap};
use ratatui::{DefaultTerminal, Frame};
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::{Activity, AskingView, GroupLine, MachineLine, OpenInvite, Request, SettingView, Status, UserLine};
use crate::relay_settings::Kind;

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
    Joining,
}

impl Tab {
    const ALL: [Self; 7] = [
        Self::Overview,
        Self::Users,
        Self::Machines,
        Self::Activity,
        Self::Groups,
        Self::Settings,
        Self::Joining,
    ];

    fn index(self) -> usize {
        Self::ALL.iter().position(|tab| *tab == self).unwrap_or(0)
    }

    /// What it takes, any of them.
    fn takes(self) -> &'static [&'static str] {
        match self {
            Self::Overview => &[STATUS],
            Self::Users => &["accounts.see"],
            Self::Machines => &["activity.machines"],
            Self::Activity => &["activity.see"],
            Self::Groups => &[GROUPS],
            Self::Settings => &["settings.see"],
            Self::Joining => &[APPROVE, INVITE],
        }
    }

}

/// Whoever is at it, and from where.
#[derive(Debug, Clone)]
pub struct Who {
    /// The permissions they have on the relay, `*` for all of them.
    pub may: Vec<String>,
    /// What they'd type for a command: `hawk-relay`.
    pub program: &'static str,
    /// It's on the relay's own computer, which can be updated from there.
    pub beside: bool,
}

impl Who {
    fn may(&self, permission: &str) -> bool {
        self.may.iter().any(|one| one == "*" || one == permission)
    }

    fn tabs(&self) -> Vec<Tab> {
        Tab::ALL.into_iter().filter(|tab| tab.takes().iter().any(|one| self.may(one))).collect()
    }
}

const STATUS: &str = "relay.status";
const BACKUP: &str = "relay.backup";
const GROUPS: &str = "groups.see";
const APPROVE: &str = "accounts.approve";
const INVITE: &str = "accounts.invite";

/// Why something wasn't done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum No {
    /// It takes a fresh code from their authenticator app.
    Code,
    Because(String),
}

/// How the relay is asked.
pub trait Relay: Send + Sync + 'static {
    fn ask(&self, request: &Request) -> Result<Value, No>;

    /// That code, for what takes one. Why it isn't right, otherwise.
    fn prove(&self, _code: &str) -> Result<(), String> {
        Ok(())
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
    /// A code from their authenticator app, and what it's for.
    Code { request: Request, text: String, why: Option<String> },
    /// Gone at any key.
    Message { title: &'static str, text: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Action {
    Ask(Request),
    /// With this code.
    Prove(String, Request),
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

pub struct Screen {
    who: Who,
    tab: Tab,
    /// Something was heard from the relay.
    heard: bool,
    status: Option<Status>,
    users: Vec<UserLine>,
    /// None when the settings don't show them.
    machines: Option<Vec<MachineLine>>,
    activity: Activity,
    groups: Vec<GroupLine>,
    settings: Vec<SettingView>,
    /// Those who wait to be approved.
    asking: Vec<AskingView>,
    /// Links that nobody has used yet: after those, in the same list.
    invites: Vec<OpenInvite>,
    /// The chosen row of each tab's table.
    chosen: [TableState; Tab::ALL.len()],
    popup: Option<Popup>,
    /// What's being done, e.g. "Backing up".
    busy: Option<&'static str>,
    /// Why the last refresh failed; what's shown is from before.
    lost: Option<String>,
}

fn read<T: DeserializeOwned>(value: Value) -> Result<T, String> {
    serde_json::from_value(value).map_err(|error| format!("the relay's answer: {error}"))
}

impl Screen {
    pub fn new(who: Who) -> Self {
        Self {
            tab: who.tabs().first().copied().unwrap_or(Tab::Overview),
            who,
            heard: false,
            status: None,
            users: Vec::new(),
            machines: Some(Vec::new()),
            activity: Activity { events: Vec::new(), machines: true },
            groups: Vec::new(),
            settings: Vec::new(),
            asking: Vec::new(),
            invites: Vec::new(),
            chosen: std::array::from_fn(|_| TableState::new()),
            popup: None,
            busy: None,
            lost: None,
        }
    }

    // ---- answers ---------------------------------------------------------

    /// What to ask to bring this tab up to date.
    fn questions(&self) -> Vec<Request> {
        let may = |permission: &str, request| self.who.may(permission).then_some(request);
        let mut questions: Vec<_> = may(STATUS, Request::Status).into_iter().collect();
        match self.tab {
            Tab::Overview => {}
            Tab::Users => questions.extend([Some(Request::Users), may(GROUPS, Request::Groups)].into_iter().flatten()),
            Tab::Groups => questions.push(Request::Groups),
            Tab::Settings => questions.push(Request::Settings),
            Tab::Joining => questions.extend([may(APPROVE, Request::Asking), may(INVITE, Request::Invites)].into_iter().flatten()),
            Tab::Machines => questions.push(Request::Machines),
            Tab::Activity => questions.push(Request::Activity),
        }
        questions
    }

    fn refreshed(&mut self, answers: Result<Vec<(Request, Value)>, String>) {
        self.heard |= answers.is_ok();
        let taken = answers.and_then(|answers| {
            for (request, value) in answers {
                match request {
                    Request::Status => self.status = Some(read(value)?),
                    Request::Users => self.set_users(read(value)?),
                    Request::Machines => self.machines = read(value)?,
                    Request::Activity => self.activity = read(value)?,
                    Request::Groups => self.groups = read(value)?,
                    Request::Settings => self.settings = read(value)?,
                    Request::Asking => self.set_joining(|screen, asking| screen.asking = asking, read(value)?),
                    Request::Invites => self.set_joining(|screen, invites| screen.invites = invites, read(value)?),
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
    fn set_joining<T>(&mut self, set: impl FnOnce(&mut Self, Vec<T>), now: Vec<T>) {
        let asking = self.chosen_asking().map(|one| one.id);
        let invite = self.chosen_invite().map(|one| one.id);
        set(self, now);
        let row = match (asking, invite) {
            (Some(id), _) => self.asking.iter().position(|one| one.id == id),
            (_, Some(id)) => self.invites.iter().position(|one| one.id == id).map(|at| self.asking.len() + at),
            _ => return,
        };
        self.chosen[Tab::Joining.index()].select(row);
    }

    fn done(&mut self, request: &Request, answer: Result<Value, No>, now: i64) {
        self.busy = None;
        let answer = match answer {
            Err(No::Code) => return self.wants_code(request.clone(), None),
            Err(No::Because(why)) => Err(why),
            Ok(value) => Ok(value),
        };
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
            .and_then(|value| super::describe(request, value, now, self.who.program).map_err(|error| error.to_string()))
            .unwrap_or_else(|error| error);
        self.popup = Some(Popup::Message { title, text });
    }

    fn wants_code(&mut self, request: Request, why: Option<String>) {
        self.busy = None;
        self.popup = Some(Popup::Code { request, text: String::new(), why });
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
            Tab::Joining => self.asking.len() + self.invites.len(),
        }
    }

    fn chosen_user(&self) -> Option<&UserLine> {
        self.users.get(self.chosen[Tab::Users.index()].selected()?)
    }

    fn chosen_asking(&self) -> Option<&AskingView> {
        self.asking.get(self.chosen[Tab::Joining.index()].selected()?)
    }

    fn chosen_invite(&self) -> Option<&OpenInvite> {
        self.invites.get(self.chosen[Tab::Joining.index()].selected()?.checked_sub(self.asking.len())?)
    }

    fn chosen_setting(&self) -> Option<&SettingView> {
        self.settings.get(self.chosen[Tab::Settings.index()].selected()?)
    }

    fn set(&mut self, setting: String, value: Option<String>) -> Effect {
        self.act(Action::Ask(Request::Set { setting, value }))
    }

    fn go(&mut self, tab: Option<Tab>) -> Effect {
        self.tab = tab.unwrap_or(self.tab);
        Effect::Refresh
    }

    /// The tab `by` further along, around the ends.
    fn along(&mut self, by: isize) -> Effect {
        let tabs = self.who.tabs();
        let at = tabs.iter().position(|tab| *tab == self.tab).unwrap_or(0);
        let to = (at.cast_signed() + by).rem_euclid(tabs.len().max(1).cast_signed());
        self.go(tabs.get(to.cast_unsigned()).copied())
    }

    /// Why nothing can be done to this account from here.
    fn above(&mut self) -> Effect {
        let text = "That account may do more than yours on this relay, so only somebody who may do all of it can change it.";
        self.popup = Some(Popup::Message { title: "Not yours to change", text: text.into() });
        Effect::None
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
            Action::Ask(_) | Action::Prove(..) => "Working",
        });
        Effect::Do(action)
    }

    fn key(&mut self, key: KeyEvent) -> Effect {
        // With Alt it's AltGr, which types @ and the like on many keyboards.
        if key.modifiers.contains(KeyModifiers::CONTROL) && !key.modifiers.contains(KeyModifiers::ALT) {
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
            Some(Popup::Code { request, mut text, why }) => {
                match key.code {
                    KeyCode::Enter if !text.trim().is_empty() => return self.act(Action::Prove(text, request)),
                    KeyCode::Esc => return Effect::None,
                    KeyCode::Backspace => _ = text.pop(),
                    KeyCode::Char(character) if text.len() < LONGEST_CODE => text.push(character),
                    _ => {}
                }
                self.popup = Some(Popup::Code { request, text, why });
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
            KeyCode::Tab | KeyCode::Right => return self.along(1),
            KeyCode::BackTab | KeyCode::Left => return self.along(-1),
            KeyCode::Char(digit @ '1'..='7') => return self.go(self.who.tabs().get(digit as usize - '1' as usize).copied()),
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
            KeyCode::Char('i') if self.who.may(INVITE) => {
                self.confirm("Make an invite link, for one new account?".into(), Action::Ask(Request::Invite))
            }
            KeyCode::Char('b') if self.who.may(BACKUP) => self.act(Action::Ask(Request::Backup)),
            KeyCode::Char('u') if self.who.beside => self.confirm(
                "Look for a newer release and install it? Everyone is disconnected while the relay restarts.".into(),
                Action::Update,
            ),
            KeyCode::Enter if self.tab == Tab::Settings => {
                let Some(setting) = self.chosen_setting().filter(|setting| setting.may).cloned() else { return Effect::None };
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
                let Some(setting) = self.chosen_setting().filter(|setting| setting.changed && setting.may) else { return Effect::None };
                let question = format!("Set “{}” back to {}?", setting.label, setting.start);
                let request = Request::Set { setting: setting.id.clone(), value: None };
                self.confirm(question, Action::Ask(request))
            }
            KeyCode::Char('x') if self.tab == Tab::Joining && self.chosen_invite().is_some() => {
                let Some(id) = self.chosen_invite().map(|one| one.id) else { return Effect::None };
                self.confirm("Revoke this invite? Its link stops working.".into(), Action::Ask(Request::Revoke { id }))
            }
            KeyCode::Char('a' | 'x') if self.tab == Tab::Joining => {
                let Some(email) = self.chosen_asking().map(|one| one.email.clone()) else { return Effect::None };
                let approve = key.code == KeyCode::Char('a');
                let question = if approve {
                    format!("Let {email} in? They get an account on this relay.")
                } else {
                    format!("Refuse {email}? What they entered is deleted. They can ask again.")
                };
                self.confirm(question, Action::Ask(Request::Answer { email, approve }))
            }
            KeyCode::Char('l' | 'd' | 't' | 'n')
                if self.tab == Tab::Users && self.chosen_user().is_some_and(|user| user.above) => self.above(),
            KeyCode::Char('l') if self.tab == Tab::Users && self.who.may("accounts.limits") => {
                let Some(email) = self.chosen_user().map(|user| user.email.clone()) else { return Effect::None };
                self.act(Action::Ask(Request::Limits { email }))
            }
            KeyCode::Char('g') if self.tab == Tab::Users && self.who.may("groups.people") => {
                let Some(email) = self.chosen_user().map(|user| user.email.clone()) else { return Effect::None };
                let groups = self.groups.iter().map(|group| (group.name.clone(), group.people.contains(&email)));
                self.popup = Some(Popup::Groups { groups: groups.collect(), email });
                Effect::None
            }
            KeyCode::Char(key @ ('d' | 't' | 'n')) if self.tab == Tab::Users => {
                let Some(user) = self.chosen_user().filter(|user| self.can(user, key)) else { return Effect::None };
                let (email, disabled) = (user.email.clone(), user.disabled);
                let (question, request) = match key {
                    't' => (
                        format!(
                            "Remove every second factor from {email}? They're signed out, and their password alone \
                             is enough to sign in."
                        ),
                        Request::ResetTwoFactor { email },
                    ),
                    'n' => (
                        format!("Lift {email}'s limits on where it can be used from? It then works from anywhere."),
                        Request::ClearNetworks { email },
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

    /// Whether there's something for that key to do to them.
    fn can(&self, user: &UserLine, key: char) -> bool {
        match key {
            'd' => self.who.may("accounts.disable"),
            't' => user.two_factor && self.who.may("accounts.two-factor"),
            _ => user.limited_networks && self.who.may("accounts.networks"),
        }
    }

    // ---- drawing ---------------------------------------------------------

    pub fn draw(&mut self, frame: &mut Frame, now: i64) {
        let [top, body, bottom] =
            Layout::vertical([Constraint::Length(2), Constraint::Min(3), Constraint::Length(2)]).areas(frame.area());
        let status = self.status.as_ref();
        let tabs = self.who.tabs();
        let titles = tabs.iter().enumerate().map(|(at, tab)| {
            let count = |count: fn(&Status) -> String| status.map(|status| format!(" {}", count(status))).unwrap_or_default();
            let title = match tab {
                Tab::Overview => "Overview".to_owned(),
                Tab::Users => format!("Users{}", count(|status| status.users.to_string())),
                Tab::Machines => format!("Machines{}", count(|status| format!("{}/{}", status.machines_online, status.machines))),
                Tab::Activity => "Activity".to_owned(),
                Tab::Groups => "Groups".to_owned(),
                Tab::Settings => "Settings".to_owned(),
                Tab::Joining => format!("Joining{}", count(|status| status.asking.to_string())),
            };
            format!("{} {title}", at + 1)
        });
        let tabs = Tabs::new(titles)
            .select(tabs.iter().position(|tab| *tab == self.tab))
            .highlight_style(Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD))
            .block(Block::new().borders(Borders::BOTTOM).border_style(Style::new().fg(Color::DarkGray)));
        frame.render_widget(tabs, top);

        match self.tab {
            _ if !self.heard => {
                let text = self.lost.as_deref().unwrap_or("Asking the relay…");
                frame.render_widget(Paragraph::new(text).wrap(Wrap { trim: false }), body);
            }
            Tab::Overview => self.draw_overview(frame, body, now),
            Tab::Users => self.draw_users(frame, body),
            Tab::Machines => self.draw_machines(frame, body, now),
            Tab::Activity => self.draw_activity(frame, body),
            Tab::Groups => self.draw_groups(frame, body),
            Tab::Settings => self.draw_settings(frame, body),
            Tab::Joining => self.draw_joining(frame, body, now),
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
                let text = if none.is_some() { "No machines yet.".to_owned() } else { super::machines_hidden(self.who.program) };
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
            frame.render_widget(Paragraph::new(format!("\n{}", super::actions_hidden(self.who.program))).style(DIM), note);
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

    /// Those who ask, then the links nobody has used.
    fn draw_joining(&mut self, frame: &mut Frame, area: Rect, now: i64) {
        if self.rows(Tab::Joining) == 0 {
            let waits = if self.who.may(APPROVE) { "Nobody waits for an answer. " } else { "" };
            let links = if self.who.may(INVITE) { "No open invites: i makes one." } else { "" };
            frame.render_widget(Paragraph::new(format!("{waits}{links}")), area);
            return;
        }
        let invites = self.invites.iter().map(|one| {
            let [_, made, until] = one.cells(now);
            Row::new(["Unused invite link".to_owned(), made, format!("works until {until}"), String::new()]).style(DIM)
        });
        let rows = self.asking.iter().map(|one| Row::new(one.cells(now))).chain(invites);
        let widths = [Constraint::Fill(3), Constraint::Length(16), Constraint::Fill(4), Constraint::Length(20)];
        let table = table(["Who", "Since", "Who they say they are", ""], widths, rows.collect());
        frame.render_stateful_widget(table, area, &mut self.chosen[Tab::Joining.index()]);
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
            let style = if setting.may { Style::new() } else { DIM };
            Row::new([setting.part.clone(), setting.label.clone(), setting.shown.clone(), start]).style(style)
        });
        let widths = [Constraint::Length(12), Constraint::Fill(3), Constraint::Fill(2), Constraint::Fill(2)];
        let table = table(["Part", "Setting", "Now", ""], widths, rows.collect());
        frame.render_stateful_widget(table, area, &mut self.chosen[Tab::Settings.index()]);
    }

    fn draw_bottom(&self, frame: &mut Frame, area: Rect) {
        let [state, keys] = Layout::vertical([Constraint::Length(1), Constraint::Length(1)]).areas(area);
        // Before the first answer, the reason takes the body.
        if let Some(lost) = self.lost.as_ref().filter(|_| self.heard) {
            let text = format!("Not up to date: {lost}");
            frame.render_widget(Paragraph::new(text).style(Style::new().fg(Color::Yellow)), state);
        } else if let Some(busy) = self.busy {
            frame.render_widget(Paragraph::new(format!("{busy}…")).style(Style::new().fg(Color::Cyan)), state);
        }
        let mut hints = vec![("←→", "tab")];
        let general = [
            (self.who.may(INVITE), ("i", "invite")),
            (self.who.may(BACKUP), ("b", "back up")),
            (self.who.beside, ("u", "update")),
        ];
        hints.extend(general.into_iter().filter_map(|(may, hint)| may.then_some(hint)));
        if let Some(user) = self.chosen_user().filter(|_| self.tab == Tab::Users) {
            let own = [
                (!user.above && self.can(user, 'd'), ("d", if user.disabled { "enable" } else { "disable" })),
                (!user.above && self.can(user, 't'), ("t", "reset two-factor")),
                (!user.above && self.can(user, 'n'), ("n", "lift networks")),
                (self.who.may("groups.people"), ("g", "groups")),
                (!user.above && self.who.may("accounts.limits"), ("l", "limits")),
            ];
            hints.extend(own.into_iter().filter_map(|(can, hint)| can.then_some(hint)));
        }
        if self.tab == Tab::Joining {
            if self.chosen_asking().is_some() {
                hints.extend([("a", "approve"), ("x", "refuse")]);
            } else if self.chosen_invite().is_some() {
                hints.push(("x", "revoke"));
            }
        }
        if let Some(setting) = self.chosen_setting().filter(|setting| self.tab == Tab::Settings && setting.may) {
            hints.push(("Enter", "change"));
            if setting.changed {
                hints.push(("r", "set back"));
            }
        }
        hints.push(("q", if self.who.beside { "quit" } else { "back" }));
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
            Some(Popup::Code { text, why, .. }) => {
                let why = why.as_ref().map(|why| format!("\n\n{why}")).unwrap_or_default();
                listed = format!("This takes a fresh code from your authenticator app, or one of your recovery codes.\n\n> {text}_{why}");
                ("Your code", &listed, "Enter to go on   Esc to close")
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
/// A recovery code, with what's pasted around it.
const LONGEST_CODE: usize = 64;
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
    Refresh(Result<Vec<(Request, Value)>, String>),
    Action(Request, Result<Value, No>),
    /// The code for this wasn't right.
    Wrong(Request, String),
}

fn now() -> i64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.map_or(0, |since| i64::try_from(since.as_secs()).unwrap_or(i64::MAX))
}

/// Asks away from the keys. Answers come cleaned: nobody's machine is called
/// something that moves the cursor.
fn ask(relay: &impl Relay, request: &Request) -> Result<Value, No> {
    relay.ask(request).map(super::clean).map_err(|no| match no {
        No::Because(why) => No::Because(super::printable(&why)),
        No::Code => No::Code,
    })
}

/// What looks at something never takes a code.
fn look(relay: &impl Relay, questions: Vec<Request>) -> Result<Vec<(Request, Value)>, String> {
    let taken = questions.into_iter().map(|request| match ask(relay, &request) {
        Ok(value) => Ok((request, value)),
        Err(No::Because(why)) => Err(why),
        Err(No::Code) => Err("it takes a fresh code".to_owned()),
    });
    taken.collect()
}

/// A blank full screen. The Linux console has no second one, so there it
/// still has what the shell printed. `Terminal::clear` would ask where the
/// cursor is, which not every terminal answers.
pub fn start() -> std::io::Result<DefaultTerminal> {
    use ratatui::crossterm::terminal::{Clear, ClearType};
    let terminal = ratatui::try_init()?;
    ratatui::crossterm::execute!(std::io::stdout(), Clear(ClearType::All))?;
    Ok(terminal)
}

/// Until they leave, or `beside` says it's over: that's called all along, for
/// whatever else goes on. `update` has the terminal to itself, and leaves it
/// as [`start`] does.
pub fn run<R: Relay>(
    terminal: &mut DefaultTerminal,
    relay: &Arc<R>,
    who: Who,
    mut update: impl FnMut(&mut DefaultTerminal) -> std::io::Result<()>,
    mut beside: impl FnMut() -> bool,
) -> std::io::Result<()> {
    let mut screen = Screen::new(who);
    let (answers, answered): (Sender<Answered>, Receiver<Answered>) = channel();
    // One refresh at a time, and the next a while after the last came back.
    let mut refreshing = false;
    let mut next = Instant::now();
    while beside() {
        if !refreshing && Instant::now() >= next {
            refreshing = true;
            let (relay, answers, questions) = (Arc::clone(relay), answers.clone(), screen.questions());
            std::thread::spawn(move || answers.send(Answered::Refresh(look(&*relay, questions))));
        }
        terminal.draw(|frame| screen.draw(frame, now()))?;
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
                    screen.done(&request, answer, now());
                    next = Instant::now();
                }
                Answered::Wrong(request, why) => screen.wants_code(request, Some(why)),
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
                let (relay, answers) = (Arc::clone(relay), answers.clone());
                std::thread::spawn(move || {
                    let answer = ask(&*relay, &request);
                    answers.send(Answered::Action(request, answer))
                });
            }
            Effect::Do(Action::Prove(code, request)) => {
                let (relay, answers) = (Arc::clone(relay), answers.clone());
                std::thread::spawn(move || {
                    answers.send(match relay.prove(&code) {
                        Ok(()) => {
                            let answer = ask(&*relay, &request);
                            Answered::Action(request, answer)
                        }
                        Err(why) => Answered::Wrong(request, super::printable(&why)),
                    })
                });
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use serde_json::json;

    use super::*;
    use crate::relay_settings::LIMIT_VIEWS;

    const NOW: i64 = 1_798_000_000;

    fn beside() -> Who {
        Who { may: vec!["*".into()], program: "hawk-relay", beside: true }
    }

    fn afar(may: &[&str]) -> Screen {
        let may = may.iter().map(|one| (*one).to_owned()).collect();
        Screen::new(Who { may, program: "hawk relay", beside: false })
    }

    fn press(screen: &mut Screen, code: KeyCode) -> Effect {
        screen.key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    fn status() -> Value {
        json!({
            "version": "1.2.3", "protocol": 12, "startedAt": NOW - 7200, "address": "https://relay.example.com",
            "tls": { "pin": "abc=", "expiresAt": NOW + 5 * 86400 }, "users": 2, "disabledUsers": 0,
            "pendingInvites": 0, "asking": 1, "machines": 3, "machinesOnline": 1, "dashboards": 1, "views": 1,
            "databaseBytes": 4096, "backups": null, "mail": false,
        })
    }

    fn user(email: &str, disabled: bool) -> Value {
        json!({ "email": email, "groups": [], "disabled": disabled, "twoFactor": true, "limitedNetworks": false, "ownLimits": false,
                "createdAt": NOW, "machines": 1, "machinesOnline": 0 })
    }

    fn with_users(users: Value) -> Screen {
        let mut screen = Screen::new(beside());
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
        let mut screen = Screen::new(beside());
        press(&mut screen, KeyCode::Char('2'));
        screen.refreshed(Ok(vec![(Request::Users, json!([user("bob@example.com", false)]))]));
        let ask = Request::Limits { email: "bob@example.com".into() };
        press(&mut screen, KeyCode::Down);
        assert_eq!(press(&mut screen, KeyCode::Char('l')), Effect::Do(Action::Ask(ask.clone())));
        let limit = |id: &str, label: &str, value: &str, shown: &str, changed: bool| {
            json!({ "id": id, "part": "Limits", "label": label, "hint": "", "value": value, "shown": shown, "start": "No limit", "changed": changed,
                    "kind": { "type": "number", "least": 0, "most": 100, "unit": "machines", "zero": "No limit" }, "may": true })
        };
        let limits = json!([limit("limits.machines", "Machines", "0", "No limit", false), limit(LIMIT_VIEWS, "Machines open at once", "5", "5 machines", true)]);
        screen.done(&ask, Ok(limits), NOW);
        let shown = drawn(&mut screen, 100, 16);
        for expected in ["1 Machines: No limit", "2 Machines open at once: 5 machines  (its own)"] {
            assert!(shown.contains(expected), "{expected:?} in\n{shown}");
        }
        press(&mut screen, KeyCode::Char('2'));
        press(&mut screen, KeyCode::Backspace);
        let limit = |value| Request::Limit { email: "bob@example.com".into(), limit: LIMIT_VIEWS.into(), value };
        assert_eq!(press(&mut screen, KeyCode::Enter), Effect::Do(Action::Ask(limit(None))));
    }

    #[test]
    fn moves_between_tabs_and_asks_for_what_each_shows() {
        let mut screen = Screen::new(beside());
        assert_eq!(screen.questions(), [Request::Status]);
        assert_eq!(press(&mut screen, KeyCode::Tab), Effect::Refresh);
        assert_eq!(screen.questions(), [Request::Status, Request::Users, Request::Groups]);
        press(&mut screen, KeyCode::Left);
        press(&mut screen, KeyCode::Left);
        assert_eq!(screen.tab, Tab::Joining);
        assert_eq!(screen.questions(), [Request::Status, Request::Asking, Request::Invites]);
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
        let one = |id: &str, kind: Value, value: &str, changed: bool| {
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
        for shown in ["7 Joining 1", "kim@example.com", "2 hours ago", "Kim, from work", "not confirmed", "a approve"] {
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
    fn invites_are_listed_after_those_who_ask() {
        let mut screen = afar(&[INVITE]);
        assert_eq!(screen.questions(), [Request::Invites]);
        screen.refreshed(Ok(vec![(Request::Invites, json!([]))]));
        assert!(drawn(&mut screen, 90, 10).contains("No open invites") && screen.popup.is_none());
        let mut screen = Screen::new(beside());
        press(&mut screen, KeyCode::Char('7'));
        let invite = |id: i64| json!({ "id": id, "createdAt": NOW - 7200, "expiresAt": NOW });
        let asking = json!([{ "id": 2, "email": "kim@example.com", "note": null, "askedAt": NOW, "confirmed": true }]);
        screen.refreshed(Ok(vec![(Request::Asking, asking), (Request::Invites, json!([invite(1), invite(2)]))]));
        press(&mut screen, KeyCode::End);
        // Until when is there whole, on a narrow terminal too.
        let until = format!("works until {}", crate::relay_pages::day(NOW));
        assert!(drawn(&mut screen, 90, 10).contains(&until) && drawn(&mut screen, 110, 10).contains("x revoke"));
        // Somebody new asks, and the other link is used: it's still that one.
        let asking = json!([{ "id": 1, "email": "eve@example.com", "note": null, "askedAt": NOW, "confirmed": true },
                            { "id": 2, "email": "kim@example.com", "note": null, "askedAt": NOW, "confirmed": true }]);
        screen.refreshed(Ok(vec![(Request::Asking, asking), (Request::Invites, json!([invite(2)]))]));
        press(&mut screen, KeyCode::Char('x'));
        assert_eq!(press(&mut screen, KeyCode::Char('y')), Effect::Do(Action::Ask(Request::Revoke { id: 2 })));
    }

    #[test]
    fn from_afar_theres_what_they_may() {
        let mut screen = afar(&["accounts.see", "accounts.disable", "settings.see"]);
        // Without the overview it starts with what there is.
        assert_eq!(screen.questions(), [Request::Users]);
        let mut above = user("ana@example.com", false);
        above["above"] = json!(true);
        above["machines"] = json!(null);
        screen.refreshed(Ok(vec![(Request::Users, json!([above, user("bob@example.com", false)]))]));
        let text = drawn(&mut screen, 110, 14);
        assert!(text.contains("1 Users") && text.contains("2 Settings") && !text.contains("│ 3") && text.contains("q back"), "{text}");
        assert!(!text.contains("update") && !text.contains("invite") && !text.contains("d disable"), "{text}");
        for key in ['u', 'i', 'b', 'g'] {
            assert_eq!(press(&mut screen, KeyCode::Char(key)), Effect::None);
            assert_eq!(screen.popup, None, "{key}");
        }
        press(&mut screen, KeyCode::Char('d'));
        assert!(drawn(&mut screen, 110, 14).contains("may do more than yours"));
        press(&mut screen, KeyCode::Enter);
        press(&mut screen, KeyCode::Down);
        assert!(drawn(&mut screen, 110, 14).contains("d disable"));
        press(&mut screen, KeyCode::Char('t'));
        assert_eq!(screen.popup, None);

        // What they may only look at isn't changed.
        press(&mut screen, KeyCode::Char('2'));
        let setting = json!({ "id": "a", "part": "Keeping", "label": "a", "hint": "", "kind": { "type": "switch" }, "value": "on",
                              "shown": "On", "start": "Off", "changed": true, "may": false });
        screen.refreshed(Ok(vec![(Request::Settings, json!([setting]))]));
        for key in [KeyCode::Enter, KeyCode::Char('r')] {
            press(&mut screen, key);
            assert_eq!(screen.popup, None);
        }
    }

    #[test]
    fn a_fresh_code_is_asked_for_and_what_was_wanted_goes_on() {
        let mut screen = afar(&["*"]);
        let backup = || Request::Backup;
        assert_eq!(press(&mut screen, KeyCode::Char('b')), Effect::Do(Action::Ask(backup())));
        screen.done(&backup(), Err(No::Code), NOW);
        assert_eq!(press(&mut screen, KeyCode::Enter), Effect::None);
        for code in "123456".chars() {
            press(&mut screen, KeyCode::Char(code));
        }
        assert!(drawn(&mut screen, 90, 14).contains("> 123456_"));
        assert_eq!(press(&mut screen, KeyCode::Enter), Effect::Do(Action::Prove("123456".into(), backup())));
        screen.wants_code(backup(), Some("that code is wrong".into()));
        assert!(drawn(&mut screen, 90, 14).contains("that code is wrong"));
        press(&mut screen, KeyCode::Esc);
        assert!(screen.popup.is_none() && screen.busy.is_none());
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
