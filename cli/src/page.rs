//! One machine's page: how it's doing, what runs on it, what it's made of and
//! what happened on it. Looking at it doesn't count as watching the machine.

use std::time::{Duration, Instant};

use hawk_client::may;
use hawk_client::protocol::{Machine, PowerAction};
use hawk_client::recommended::{Said, stricter};
use hawk_client::session::Reply;
use hawk_client::view::{ProcessEnded, Update};
use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Cell, Paragraph, Row, Sparkline, Table, TableState, Wrap};
use serde_json::{Value, json};

use crate::access::{Access, Then};
use crate::activity::{self, Happening};
use crate::add::{self, Doing};
use crate::alerts::{self, Alerts, Answer, Ask, Key};
use crate::change::{Change, Next, Panel, powers};
use crate::config::{self, Config, Draft, Kind};
use crate::health::{Health, Now, Point, Process, whole};
use crate::machines::{ago, clean, no_terminal, size, state};
use crate::sharing;
use crate::ui::{BOLD, DIM, Effect, Search, WARN, draw_titled, hints, step, steps};

const BUSIEST: usize = 6;
/// How long a machine gets to answer about its settings.
const PATIENCE: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Overview,
    Processes,
    Hardware,
    Programs,
    Settings,
    Alerts,
    Access,
    Activity,
}

impl Tab {
    fn name(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Processes => "Processes",
            Self::Hardware => "Hardware",
            Self::Programs => "Programs",
            Self::Settings => "Settings",
            Self::Alerts => "Alerts",
            Self::Access => "Access",
            Self::Activity => "Activity",
        }
    }

    /// What there is for this user.
    fn all(machine: &Machine) -> Vec<Self> {
        let has = |name| machine.has_metrics() && machine.fleet.is_some() && machine.permissions.has(name);
        let all = [
            (Self::Overview, true),
            (Self::Processes, has(may::PROCESSES)),
            (Self::Hardware, has(may::HARDWARE)),
            (Self::Programs, has(may::PROGRAMS)),
            (Self::Settings, machine.fleet.is_some() && machine.has_config() && machine.permissions.has(may::CONFIG_SEE)),
            (Self::Alerts, alerts::there(machine)),
            (Self::Access, sharing::there(machine)),
            // Everyone's doings, for those who may see them; for the others, their own.
            (Self::Activity, true),
        ];
        all.into_iter().filter(|(_, there)| *there).map(|(tab, _)| tab).collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sort {
    Cpu,
    Memory,
    Name,
}

/// Something for the machine, in the order it's said.
#[derive(Debug, PartialEq)]
pub enum Say {
    Metrics(u8, Value),
    Power(PowerAction),
    End(String),
    ConfigGet,
    ConfigSet(String),
    /// Now that there was a code.
    Elevate,
    /// Not through the view.
    Update,
}

/// Whether there's a view to open for its page: one for a single visit would
/// be used up by looking.
pub fn can_look(machine: &Machine) -> bool {
    machine.fleet.is_some() && !machine.single_view
}

/// Why a machine isn't asked how it is, if so.
fn no_numbers(machine: &Machine) -> Option<String> {
    let name = clean(&machine.name);
    if machine.fleet.is_none() {
        Some(format!("{name} isn't in a fleet yet, so nobody can use it. Press a to check its key and add it."))
    } else if !machine.has_metrics() || !machine.permissions.has_health() {
        Some(format!("You may not see how {name} is doing."))
    } else if machine.single_view {
        Some("It was shared with you for one visit, which looking at its numbers would use up.".into())
    } else {
        None
    }
}

pub struct Page {
    pub machine: String,
    /// It was asked to let us in.
    pub looking: bool,
    health: Health,
    tab: Tab,
    search: Search,
    table: TableState,
    sort: Sort,
    events: Vec<Happening>,
    /// What to ask for next, if there's more.
    next: Option<Option<i64>>,
    asking: bool,
    /// Why there's no more.
    unread: Option<String>,
    /// The process the cursor is on: others come and go around it.
    on: Option<(u64, i64)>,
    /// It let us in.
    ready: bool,
    /// Whether what changes something gets through, once it's known.
    elevated: Option<bool>,
    /// Over the rest of it.
    panel: Option<Panel>,
    /// Waits for a code.
    held: Option<Change>,
    says: Vec<Say>,
    /// How the last thing went, until the next key.
    pub note: Option<String>,
    name: String,
    config: Option<Config>,
    draft: Draft,
    lines: TableState,
    /// Since when it owes an answer about its settings, and to which change.
    waiting: Option<(Instant, Option<Draft>)>,
    unanswered: bool,
    /// What the relay recommends, once it's asked.
    relay: Option<Said>,
    alerts: Alerts,
    pub access: Access,
    /// For the relay, while it isn't in a fleet.
    doing: Option<Doing>,
}

impl Page {
    pub fn new(machine: String) -> Self {
        Self {
            machine,
            looking: false,
            health: Health::default(),
            tab: Tab::Overview,
            search: Search::default(),
            table: TableState::default(),
            sort: Sort::Cpu,
            events: Vec::new(),
            next: Some(None),
            asking: false,
            unread: None,
            on: None,
            ready: false,
            elevated: None,
            panel: None,
            held: None,
            says: Vec::new(),
            note: None,
            name: String::new(),
            config: None,
            draft: Draft::new(),
            lines: TableState::default(),
            waiting: None,
            unanswered: false,
            relay: None,
            alerts: Alerts::default(),
            access: Access::default(),
            doing: None,
        }
    }

    pub fn hear(&mut self, update: Update) {
        match update {
            Update::Accepted { permissions, answer } => {
                (self.ready, self.config, self.unanswered) = (true, None, false);
                self.alerts.start(answer.analytics);
                self.health = if answer.analytics { Health::start(permissions) } else { Health::default() };
                if !answer.analytics {
                    self.health.error = Some("its settings keep its numbers to itself".into());
                }
            }
            Update::Message(Reply::Metrics, message) => {
                if !self.alerts.hear(&message) {
                    self.health.hear(&message);
                }
                self.take_note();
            }
            Update::Message(Reply::Config, message) => self.described(&message.header),
            Update::ProcessEnded(ended) => self.note = Some(how_it_ended(&ended)),
            Update::Elevated(elevated) => {
                self.elevated = Some(elevated);
                match self.held.take() {
                    Some(held) if elevated => self.send(held),
                    Some(held) => (self.held, self.panel) = (Some(held), Some(Panel::code(None))),
                    None => {}
                }
            }
            Update::Rejected(reason) => self.refused(reason),
            Update::Ended => self.lost(),
            _ => {}
        }
    }

    pub fn refused(&mut self, why: String) {
        self.lost();
        self.health.error = Some(clean(&why));
    }

    pub fn lost(&mut self) {
        self.health.stop();
        (self.ready, self.elevated) = (false, None);
        let saving = self.waiting.take().is_some_and(|(_, sent)| sent.is_some());
        // What's the relay's goes on.
        let held = self.held.take_if(|held| !held.is_the_relays()).is_some();
        if self.alerts.stop() || held || saving {
            self.note = Some("The connection was lost before that was done. Try again once it's back.".into());
        }
        if self.held.is_none() && matches!(self.panel, Some(Panel::Code { .. })) {
            self.panel = None;
        }
    }

    /// What the machine is to be told now.
    pub fn says(&mut self) -> Vec<Say> {
        let every = match self.tab {
            Tab::Overview => Some(Duration::from_secs(5)),
            Tab::Processes => Some(Duration::from_secs(2)),
            _ => None,
        };
        let mut says = std::mem::take(&mut self.says);
        says.extend(self.health.asks(Instant::now(), every).into_iter().map(|(op, header)| Say::Metrics(op, header)));
        if self.ready && self.tab == Tab::Settings && self.config.is_none() && self.waiting.is_none() && !self.unanswered {
            self.waiting = Some((Instant::now(), None));
            says.push(Say::ConfigGet);
        }
        let asks = self.alerts.says(self.tab == Tab::Alerts, Instant::now());
        says.extend(asks.into_iter().map(|(op, header)| Say::Metrics(op, header)));
        self.take_note();
        if let Some((_, sent)) = self.waiting.take_if(|(since, _)| since.elapsed() >= PATIENCE) {
            self.unanswered = sent.is_none();
            self.note = Some(format!("{} didn't answer.", self.name));
        }
        says
    }

    /// What the relay is to be asked about its alerts.
    pub fn asks(&mut self) -> Vec<Ask> {
        self.alerts.asks(self.tab == Tab::Alerts)
    }

    pub fn answered(&mut self, answer: Answer) {
        if let Some(ask) = self.alerts.answered(answer) {
            self.wants_code(Change::Way(ask));
        }
        self.take_note();
    }

    /// What the relay is to be asked about who has it.
    pub fn access_asks(&mut self) -> Vec<sharing::Ask> {
        self.access.asks(self.tab == Tab::Access)
    }

    pub fn access_answered(&mut self, answer: sharing::Answer) {
        match self.access.answered(answer) {
            Some(Then::Code(ask)) => self.wants_code(Change::Access(ask)),
            Some(Then::Sure(panel)) => self.panel = Some(panel),
            None => {}
        }
        self.take_note();
    }

    pub fn doing(&mut self) -> Option<Doing> {
        self.doing.take()
    }

    /// What was to be done takes a code first.
    pub fn wants_code(&mut self, change: Change) {
        (self.held, self.panel) = (Some(change), Some(Panel::code(None)));
    }

    pub fn open_panel(&mut self, panel: Panel) {
        self.panel = Some(panel);
    }

    fn take_note(&mut self) {
        if let Some(note) = self.alerts.note.take().or_else(|| self.access.note.take()) {
            self.note = Some(note);
        }
    }

    /// Its settings, asked for or after a change.
    fn described(&mut self, header: &Value) {
        let Some(config) = Config::read(header) else { return };
        if let Some((since, Some(sent))) = self.waiting.take() {
            match config.has(&sent) {
                Some(restart) => {
                    self.draft.retain(|key, value| sent.get(key) != Some(value));
                    let later = if restart { " Some of it counts once its agent starts again." } else { "" };
                    self.note = Some(format!("Saved.{later}"));
                }
                // It tells of other changes, too.
                None if config.error.is_empty() => self.waiting = Some((since, Some(sent))),
                None => self.note = Some(format!("Not saved: {}", config.error)),
            }
        }
        config.tidy(&mut self.draft);
        self.config = Some(config);
    }

    /// Does it, or waits until there was a code.
    fn change(&mut self, change: Change) {
        if change.needs_code() && !self.ready {
            self.note = Some(format!("{} isn't connected right now.", self.name));
        } else if !change.needs_code() || self.elevated == Some(true) {
            self.send(change);
        } else {
            self.held = Some(change);
            if self.elevated == Some(false) {
                self.panel = Some(Panel::code(None));
            }
        }
    }

    fn send(&mut self, change: Change) {
        self.note = change.sent(&self.name);
        self.says.push(match change {
            Change::Power(action) => Say::Power(action),
            Change::Update => Say::Update,
            Change::Way(ask) => return self.alerts.push(ask),
            Change::Access(ask) => return self.access.push(ask),
            Change::Machine(doing) => {
                self.doing = Some(doing);
                return;
            }
            Change::End { pid, started } => Say::End(json!({ "pid": pid, "started": started }).to_string()),
            Change::Save(draft) => {
                let Some(config) = &self.config else { return };
                let change = config.change(&draft);
                self.waiting = Some((Instant::now(), Some(draft)));
                Say::ConfigSet(change)
            }
        });
    }

    /// What came of the code.
    pub fn code(&mut self, checked: Result<(), String>) {
        // It may be too late for it.
        if self.held.is_none() {
            return;
        }
        match checked {
            Ok(()) => {
                self.panel = None;
                if let Some(held) = self.held.take_if(|held| held.is_the_relays()) {
                    self.send(held);
                }
                // It counts for the machine, too.
                if self.ready {
                    self.says.push(Say::Elevate);
                }
            }
            Err(why) => self.panel = Some(Panel::code(Some(why))),
        }
    }

    /// Whether the relay is to be asked what it recommends.
    pub fn wants_recommended(&mut self) -> bool {
        let wanted = self.tab == Tab::Settings && self.relay.is_none();
        if wanted {
            // Without an answer, Hawk's own still count.
            self.relay = Some(Said::new());
        }
        wanted
    }

    /// Only what's stricter than Hawk's: a relay can't talk anyone into more.
    pub fn recommends(&mut self, said: &Said) {
        self.relay = Some(stricter(said));
    }

    /// Before which event the relay is to be asked for more, if it is.
    pub fn wants_activity(&mut self) -> Option<Option<i64>> {
        let near = self.table.selected().unwrap_or(0) + 30 >= self.events.len();
        let wanted = self.next.filter(|_| self.tab == Tab::Activity && near && !self.asking)?;
        self.asking = true;
        Some(wanted)
    }

    pub fn happened(&mut self, page: Result<activity::Page, String>) {
        self.asking = false;
        match page {
            Ok(page) => {
                self.events.extend(page.events);
                self.next = page.next.map(Some);
            }
            Err(why) => (self.next, self.unread) = (None, Some(why)),
        }
    }

    /// Asks again for what was refused or didn't come.
    fn retry(&mut self) {
        (self.looking, self.unanswered) = (false, false);
        self.alerts.retry();
        self.access.retry();
        if self.unread.take().is_some() {
            self.next = Some(None);
            self.events.clear();
        }
    }

    fn on_panel(&mut self, next: Next) -> Effect {
        match next {
            Next::Stay => {}
            Next::Close => (self.panel, self.held) = (None, None),
            Next::Do(change) => {
                self.panel = None;
                self.change(change);
            }
            Next::Code(code) => return Effect::Code(code),
            Next::Value { key, typed } => {
                let read = self.config.as_ref().and_then(|config| config.settings.iter().find(|one| one.key == key)).map(|one| one.read(&typed));
                match (read, &mut self.panel) {
                    (Some(Err(problem)), Some(Panel::Value { why, .. })) => *why = Some(problem),
                    (Some(Ok(value)), _) => {
                        self.panel = None;
                        self.set(key, value);
                    }
                    _ => self.panel = None,
                }
            }
        }
        Effect::None
    }

    fn set(&mut self, key: String, value: Value) {
        self.draft.insert(key, value);
        if let Some(config) = &self.config {
            config.tidy(&mut self.draft);
        }
    }

    /// The setting the cursor is on.
    fn setting(&self) -> Option<&config::Setting> {
        let config = self.config.as_ref()?;
        let all = config.lines(&self.draft).into_iter().filter_map(|line| if let config::Line::Setting(at) = line { Some(at) } else { None });
        all.skip(self.table.selected().unwrap_or(0)).map(|at| &config.settings[at]).next()
    }

    /// The next thing it can be, or a line to type in.
    fn turn_setting(&mut self, machine: &Machine) {
        let (Some(config), Some(setting)) = (&self.config, self.setting()) else { return };
        if setting.is_fixed() || !config.writable || !machine.permissions.has(may::CONFIG_CHANGE) {
            self.note = Some(config.decided_by(setting).unwrap_or_else(|| "You can see it, not change it.".into()));
            return;
        }
        let (key, now) = (setting.key.clone(), config.now(&self.draft, setting).clone());
        if matches!(setting.kind, Kind::Number | Kind::Text) {
            let typed = now.as_str().map_or_else(|| now.to_string(), str::to_owned);
            self.panel = Some(Panel::Value { key, label: setting.label(), typed, why: None });
        } else if let Some(next) = setting.after(&now) {
            self.set(key, next);
        }
    }

    fn save(&mut self) {
        let Some(config) = &self.config else { return };
        if self.draft.is_empty() || self.waiting.is_some() {
            return;
        }
        let lines = config.in_words(&self.draft, self.relay.as_ref().unwrap_or(&Said::new()));
        let title = format!("Change this on {}?", self.name);
        self.panel = Some(Panel::Sure { title, lines, change: Change::Save(self.draft.clone()) });
    }

    pub fn key(&mut self, key: KeyCode, machine: &Machine) -> Result<Effect, String> {
        (self.note, self.name) = (None, clean(&machine.name));
        self.alerts.of(machine);
        if let Some(panel) = &mut self.panel {
            let next = panel.key(key);
            return Ok(self.on_panel(next));
        }
        if matches!(self.tab, Tab::Alerts | Tab::Access) {
            let did = if self.tab == Tab::Alerts { self.alerts.key(key) } else { self.access.key(key, machine) };
            self.take_note();
            match did {
                Key::Other => {}
                Key::Done => return Ok(Effect::None),
                Key::Sure(panel) => {
                    self.panel = Some(panel);
                    return Ok(Effect::None);
                }
            }
        }
        if matches!(self.tab, Tab::Processes | Tab::Programs | Tab::Activity) && self.search.takes(key) {
            (self.table, self.on) = (TableState::default(), None);
            return Ok(Effect::None);
        }
        if let Some(by) = steps(key).filter(|_| !self.search.typing || !matches!(key, KeyCode::Char(_))) {
            let len = self.len();
            step(&mut self.table, len, by);
            self.on = self.chosen_process().map(|one| (one.pid, one.started));
            return Ok(Effect::None);
        }
        match key {
            KeyCode::Right | KeyCode::Tab | KeyCode::Char('l') => self.turn(machine, 1),
            KeyCode::Left | KeyCode::BackTab | KeyCode::Char('h') => self.turn(machine, -1),
            KeyCode::Char('o') if self.tab == Tab::Processes => {
                self.sort = match self.sort {
                    Sort::Cpu => Sort::Memory,
                    Sort::Memory => Sort::Name,
                    Sort::Name => Sort::Cpu,
                };
                (self.table, self.on) = (TableState::default(), None);
            }
            KeyCode::Char(key @ ('t' | 'n')) => {
                return no_terminal(machine).map_or_else(|| Ok(Effect::Terminal { machine: machine.id.clone(), new: key == 'n' }), Err);
            }
            KeyCode::Char('x') if self.tab == Tab::Processes && can_end(machine) => {
                self.panel = self.chosen_process().map(Panel::end);
            }
            KeyCode::Enter | KeyCode::Char(' ') if self.tab == Tab::Settings => self.turn_setting(machine),
            KeyCode::Char('w') if self.tab == Tab::Settings => self.save(),
            KeyCode::Esc if self.tab == Tab::Settings && !self.draft.is_empty() => self.draft.clear(),
            KeyCode::Char('a') if machine.fleet.is_none() => return Ok(Effect::Vouch),
            KeyCode::Char('f') if can_arrange(machine) => return Ok(Effect::Fleets(Some(machine.id.clone()))),
            KeyCode::Char('x') if machine.fleet.is_none() => self.panel = Some(add::remove_panel(machine)),
            KeyCode::Char('p') if !powers(machine).is_empty() => self.panel = Some(Panel::powers(machine)),
            KeyCode::Char('u') => self.panel = Panel::update(machine),
            KeyCode::Char('s') => return Ok(Effect::Pick(vec![machine.id.clone()])),
            KeyCode::Char('r') => {
                self.retry();
                return Ok(Effect::Retry);
            }
            KeyCode::Esc | KeyCode::Backspace => return Ok(Effect::Close),
            KeyCode::Char('q') => return Ok(Effect::Quit),
            _ => {}
        }
        Ok(Effect::None)
    }

    fn turn(&mut self, machine: &Machine, by: isize) {
        let tabs = Tab::all(machine);
        let at = tabs.iter().position(|tab| *tab == self.tab).unwrap_or(0);
        self.tab = tabs[at.saturating_add_signed(by).min(tabs.len() - 1)];
        (self.search, self.table, self.on) = (Search::default(), TableState::default(), None);
    }

    fn len(&self) -> usize {
        match self.tab {
            Tab::Processes => self.processes().len(),
            Tab::Programs => self.health.inventory.as_ref().map_or(0, |known| known.programs.iter().filter(|one| self.search.finds(&one.name)).count()),
            Tab::Settings => {
                let lines = self.config.as_ref().map(|config| config.lines(&self.draft)).unwrap_or_default();
                lines.iter().filter(|line| matches!(line, config::Line::Setting(_))).count()
            }
            Tab::Activity => self.happenings().count(),
            Tab::Overview | Tab::Hardware | Tab::Alerts | Tab::Access => 0,
        }
    }

    fn processes(&self) -> Vec<&Process> {
        let found = |one: &&Process| self.search.finds(&format!("{} {} {}", one.name, one.user, one.pid));
        let mut all: Vec<&Process> = self.health.processes.iter().flatten().filter(found).collect();
        sort(&mut all, if self.tab == Tab::Overview { Sort::Cpu } else { self.sort });
        all
    }

    fn chosen_process(&self) -> Option<&Process> {
        (self.tab == Tab::Processes).then(|| self.processes().get(self.table.selected().unwrap_or(0)).copied())?
    }

    fn happenings(&self) -> impl Iterator<Item = &Happening> {
        self.events.iter().filter(|event| self.search.finds(&format!("{} {} {}", event.label(), event.who(), event.details())))
    }

    pub fn draw(&mut self, frame: &mut Frame, area: Rect, machine: &Machine, now: i64) {
        let tabs = Tab::all(machine);
        if !tabs.contains(&self.tab) {
            self.tab = Tab::Overview;
        }
        let [name, names, _, body] =
            Layout::vertical([Constraint::Length(1), Constraint::Length(1), Constraint::Length(1), Constraint::Min(0)]).areas(area);
        let tone = if machine.online { Color::Green } else { Color::DarkGray };
        let title = [
            Span::styled(clean(&machine.name), BOLD),
            Span::styled("  ● ", Style::new().fg(tone)),
            Span::raw(state(machine, now)),
            Span::styled(format!("  {}", self.health.system), DIM),
        ];
        frame.render_widget(Line::from_iter(title), name);
        let tab = |tab: &Tab| {
            let style = if *tab == self.tab { Style::new().add_modifier(Modifier::REVERSED) } else { DIM };
            [Span::styled(format!(" {} ", tab.name()), style), Span::raw(" ")]
        };
        frame.render_widget(tabs.iter().flat_map(tab).collect::<Line>(), names);
        self.name = clean(&machine.name);
        self.alerts.of(machine);
        if let Some(panel) = &mut self.panel {
            return panel.draw(frame, body);
        }
        match self.tab {
            Tab::Settings => self.draw_settings(frame, body, machine),
            Tab::Alerts => self.alerts.draw(frame, body, now),
            Tab::Access => self.access.draw(frame, body, machine, now),
            Tab::Overview => self.draw_overview(frame, body, machine, now),
            Tab::Processes => self.draw_processes(frame, body, machine),
            Tab::Hardware => self.draw_hardware(frame, body, machine),
            Tab::Programs => self.draw_programs(frame, body, machine),
            Tab::Activity => self.draw_activity(frame, body, now),
        }
    }

    /// Why there's nothing to see.
    fn nothing(&self, machine: &Machine) -> String {
        if let Some(why) = no_numbers(machine) {
            why
        } else if !machine.online {
            format!("{} is offline.", clean(&machine.name))
        } else if let Some(why) = &self.health.error {
            format!("It doesn't say: {why}")
        } else {
            "Asking the machine…".into()
        }
    }

    fn draw_overview(&self, frame: &mut Frame, area: Rect, machine: &Machine, now: i64) {
        let [tiles, when, below] = Layout::vertical([Constraint::Length(5), Constraint::Length(2), Constraint::Min(0)]).areas(area);
        let below = if let Some(latest) = &self.health.now {
            self.draw_tiles(frame, tiles, latest);
            let last = if self.health.range().0 == 3600 { "The last hour" } else { "The last 5 minutes" };
            frame.render_widget(Span::styled(last, DIM), when);
            below
        } else if machine.online && self.health.processes.is_some() {
            area
        } else {
            let [why, below] = Layout::vertical([Constraint::Length(3), Constraint::Min(0)]).areas(area);
            frame.render_widget(Paragraph::new(self.nothing(machine)).wrap(Wrap { trim: true }), why);
            below
        };
        let busiest = self.processes();
        let facts = if busiest.is_empty() {
            below
        } else {
            let [left, right] = Layout::horizontal([Constraint::Fill(1), Constraint::Fill(1)]).spacing(3).areas(below);
            let rows = busiest.iter().take(BUSIEST).map(|one| {
                Row::new([Cell::new(one.name.as_str()), right_cell(percent(one.cpu)), right_cell(size(one.memory))])
            });
            let table = Table::new(rows, [Constraint::Fill(1), Constraint::Length(5), Constraint::Length(8)])
                .header(Row::new([Cell::new("Busiest"), right_cell("CPU".into()), right_cell("Memory".into())]).style(DIM));
            frame.render_widget(table, left);
            right
        };
        let rows = self.facts(machine, now);
        let rows = rows.into_iter().map(|(name, value)| Row::new([Cell::new(name).style(DIM), Cell::new(value)]));
        frame.render_widget(Table::new(rows, [Constraint::Length(12), Constraint::Fill(1)]), facts);
    }

    fn draw_tiles(&self, frame: &mut Frame, area: Rect, latest: &Now) {
        let tiles: [Rect; 3] = Layout::horizontal([Constraint::Fill(1); 3]).spacing(3).areas(area);
        let slices = self.health.slices(usize::from(tiles[0].width));
        // Out of a thousand, so that a line has more steps than a percent.
        let of = |most: f64, value: fn(&Point) -> f64| -> Vec<Option<u64>> {
            slices.iter().map(|slice| slice.as_ref().map(|point| whole((value(point) / most * 1000.0).clamp(0.0, 1000.0)))).collect()
        };
        let share = |part: u64, all: u64| (part * 100).checked_div(all).unwrap_or(0);
        let traffic = slices.iter().flatten().map(|point| point.traffic).fold(1024.0, f64::max);
        #[expect(clippy::cast_precision_loss, reason = "for a line three rows high")]
        let memory = latest.memory_total.max(1) as f64;
        let all = [
            ("Processor", percent(latest.cpu), of(100.0, |point| point.cpu), Color::Cyan, self.health.cores.clone()),
            (
                "Memory",
                format!("{}%", share(latest.memory_used, latest.memory_total)),
                of(memory, |point| point.memory),
                Color::Magenta,
                format!("{} of {}", size(latest.memory_used), size(latest.memory_total)),
            ),
            (
                "Network",
                format!("{}/s", size(latest.received + latest.sent)),
                of(traffic, |point| point.traffic),
                Color::Green,
                format!("{}/s in, {}/s out", size(latest.received), size(latest.sent)),
            ),
        ];
        for (area, (name, value, points, color, about)) in tiles.into_iter().zip(all) {
            let [title, line, below] =
                Layout::vertical([Constraint::Length(1), Constraint::Length(3), Constraint::Length(1)]).areas(area);
            frame.render_widget(Line::raw(name), title);
            frame.render_widget(Line::styled(value, BOLD).right_aligned(), title);
            frame.render_widget(Sparkline::default().data(points).max(1000).style(Style::new().fg(color)), line);
            frame.render_widget(Span::styled(about, DIM), below);
        }
    }

    fn facts(&self, machine: &Machine, now: i64) -> Vec<(String, String)> {
        let mut facts: Vec<(String, String)> = Vec::new();
        let mut add = |name: &str, value: String| {
            if !value.is_empty() {
                facts.push((name.into(), value));
            }
        };
        if let Some(latest) = &self.health.now {
            add("Up for", up_for(latest.uptime));
            for (name, free, all) in &latest.volumes {
                add(name, format!("{} free of {}", size(*free), size(*all)));
            }
            for (name, load, degrees) in &latest.graphics {
                let degrees = degrees.map_or_else(String::new, |degrees| format!(", {degrees:.0} °C"));
                add("Graphics", format!("{}{degrees}, {name}", percent(*load)));
            }
            add("Processor", latest.cpu_temperature.map_or_else(String::new, |degrees| format!("{degrees:.0} °C")));
        }
        let computer = self.health.inventory.iter().flat_map(|known| &known.facts).find(|(name, _)| *name == "Computer");
        add("Model", computer.map_or_else(String::new, |(_, lines)| lines.join(" ")));
        add("Network name", clean(&machine.hostname));
        let version = clean(machine.version.as_deref().unwrap_or_default());
        let update = machine.update_available.as_ref().map_or_else(String::new, |update| format!(", {} is out", clean(update)));
        add("Hawk", format!("{version}{update}"));
        add("Tags", clean(&machine.tags.as_deref().unwrap_or_default().join(", ")));
        if !machine.owner {
            add("Owner", clean(&machine.owner_email));
        }
        let ends = machine.access_expires_at.map(|end| (end - now).max(0)).and_then(|left| u64::try_from(left).ok());
        add("Share ends", ends.map_or_else(String::new, |left| format!("in {}", up_for(left))));
        add("Watching", clean(&machine.viewers.as_deref().unwrap_or_default().join(", ")));
        facts
    }

    fn draw_processes(&mut self, frame: &mut Frame, area: Rect, machine: &Machine) {
        let found = self.processes();
        let at = self.on.and_then(|on| found.iter().position(|one| (one.pid, one.started) == on));
        if self.health.processes.is_none() || found.is_empty() {
            let why = if self.health.processes.is_none() { self.nothing(machine) } else { "No process matches.".into() };
            frame.render_widget(Paragraph::new(why).wrap(Wrap { trim: true }), area);
            return;
        }
        let title = |name: &str, by: Sort| if self.sort == by { format!("{name} ↓") } else { name.to_owned() };
        let header = Row::new([
            Cell::new(title("Name", Sort::Name)),
            right_cell("PID".into()),
            Cell::new("User"),
            right_cell(title("CPU", Sort::Cpu)),
            right_cell(title("Memory", Sort::Memory)),
        ]);
        let rows: Vec<Row> = found
            .iter()
            .map(|one| {
                Row::new([
                    Cell::new(one.name.clone()),
                    right_cell(one.pid.to_string()),
                    Cell::new(one.user.clone()),
                    right_cell(format!("{:.1}%", one.cpu)),
                    right_cell(size(one.memory)),
                ])
            })
            .collect();
        let widths =
            [Constraint::Fill(2), Constraint::Length(8), Constraint::Fill(1), Constraint::Length(7), Constraint::Length(9)];
        if at.is_some() {
            self.table.select(at);
        }
        self.draw_table(frame, area, Table::new(rows, widths).header(header.style(DIM)));
    }

    fn draw_settings(&mut self, frame: &mut Frame, area: Rect, machine: &Machine) {
        let Some(config) = self.config.as_ref().filter(|config| !config.settings.is_empty()) else {
            let why = match &self.config {
                Some(config) if !config.error.is_empty() => config.error.clone(),
                _ if machine.single_view => "It was shared with you for one visit, which looking would use up.".into(),
                _ if !machine.online => format!("{} is offline.", clean(&machine.name)),
                _ if self.unanswered => "It didn't answer.".into(),
                _ => "Asking the machine…".into(),
            };
            frame.render_widget(Paragraph::new(why).wrap(Wrap { trim: true }), area);
            return;
        };
        let relay = self.relay.clone().unwrap_or_default();
        let lines = config.lines(&self.draft);
        let settings = lines.iter().filter(|line| matches!(line, config::Line::Setting(_))).count();
        let chosen = self.table.selected().unwrap_or(0).min(settings.saturating_sub(1));
        let (mut seen, mut notes) = (0, Vec::new());
        let mut rows = Vec::new();
        for line in &lines {
            let setting = match line {
                config::Line::Title(title) => {
                    rows.push((false, Row::new([Line::styled(title.clone(), BOLD)])));
                    continue;
                }
                config::Line::Setting(at) => &config.settings[*at],
            };
            let value = setting.shown(config.now(&self.draft, setting));
            let mark = if self.draft.contains_key(&setting.key) { "changed" } else { "" };
            let style = if setting.is_fixed() { DIM } else { Style::new() };
            let cells = [Line::raw(format!("  {}", setting.label())), Line::raw(value), Line::styled(mark, WARN)];
            rows.push((true, Row::new(cells).style(style)));
            if seen == chosen {
                let heed = config.warning(setting, &self.draft, &relay).map(|text| Line::styled(text, WARN));
                notes = [Some(Line::raw(setting.about())), config.decided_by(setting).map(Line::raw), heed].into_iter().flatten().collect();
            }
            seen += 1;
        }
        let [list, _, below] = Layout::vertical([Constraint::Min(0), Constraint::Length(1), Constraint::Length(4)]).areas(area);
        self.table.select(Some(chosen));
        draw_titled(frame, list, rows, &[Constraint::Fill(3), Constraint::Fill(3), Constraint::Length(8)], chosen, &mut self.lines);
        frame.render_widget(Paragraph::new(notes).style(DIM).wrap(Wrap { trim: true }), below);
    }

    fn draw_hardware(&self, frame: &mut Frame, area: Rect, machine: &Machine) {
        let Some(known) = &self.health.inventory else {
            frame.render_widget(Paragraph::new(self.nothing(machine)).wrap(Wrap { trim: true }), area);
            return;
        };
        let lines = known.facts.iter().flat_map(|(name, lines)| {
            lines.iter().enumerate().map(move |(at, line)| {
                Line::from(vec![Span::styled(format!("{:12}", if at == 0 { name } else { "" }), DIM), Span::raw(line.as_str())])
            })
        });
        frame.render_widget(Paragraph::new(lines.collect::<Vec<_>>()).wrap(Wrap { trim: false }), area);
    }

    fn draw_programs(&mut self, frame: &mut Frame, area: Rect, machine: &Machine) {
        let Some(known) = &self.health.inventory else {
            frame.render_widget(Paragraph::new(self.nothing(machine)).wrap(Wrap { trim: true }), area);
            return;
        };
        let found = known.programs.iter().filter(|one| self.search.finds(&one.name));
        let rows: Vec<Row> = found
            .map(|one| {
                let [name, version, about] = [&one.name, &one.version, &one.about].map(|text| Cell::new(text.clone()));
                Row::new([name, version, right_cell(one.size.map_or_else(String::new, size)), about])
            })
            .collect();
        let count = match known.more {
            0 => format!("{} programs", rows.len()),
            more => format!("{} programs, and {more} more it didn't name", rows.len()),
        };
        let widths = [Constraint::Fill(3), Constraint::Fill(2), Constraint::Length(8), Constraint::Fill(4)];
        let header = Row::new([Cell::new(count), Cell::new("Version"), right_cell("Size".into()), Cell::new("What it is")]);
        self.draw_table(frame, area, Table::new(rows, widths).header(header.style(DIM)));
    }

    fn draw_activity(&mut self, frame: &mut Frame, area: Rect, now: i64) {
        let rows: Vec<Row> = self
            .happenings()
            .map(|event| Row::new([ago(now - event.at), event.label(), event.who(), event.details()]))
            .collect();
        if rows.is_empty() {
            let why = match &self.unread {
                Some(why) => format!("It can't be read: {why}"),
                None if self.next.is_some() => "Asking the relay…".into(),
                None if self.events.is_empty() => "Nothing yet that you may see.".into(),
                None => "Nothing matches.".into(),
            };
            frame.render_widget(Paragraph::new(why).wrap(Wrap { trim: true }), area);
            return;
        }
        let widths = [Constraint::Length(12), Constraint::Fill(2), Constraint::Fill(2), Constraint::Fill(3)];
        self.draw_table(frame, area, Table::new(rows, widths).header(Row::new(["When", "What", "Who", ""]).style(DIM)));
    }

    fn draw_table(&mut self, frame: &mut Frame, area: Rect, table: Table) {
        let table = table.column_spacing(2).row_highlight_style(Style::new().add_modifier(Modifier::REVERSED));
        if self.table.selected().is_none() {
            self.table.select(Some(0));
        }
        frame.render_stateful_widget(table, area, &mut self.table);
    }

    pub fn hints(&self, machine: &Machine) -> Line<'_> {
        if let Some(panel) = &self.panel {
            return panel.hints();
        }
        if let Some(typed) = self.search.line() {
            return typed;
        }
        let mut all = vec![("← →", "pages")];
        if machine.fleet.is_none() {
            all.extend([("a", "add it"), ("x", "remove it")]);
        }
        if self.tab == Tab::Settings && self.config.is_some() {
            all.push(("Enter", "change"));
            if !self.draft.is_empty() {
                all.extend([("w", "save"), ("Esc", "drop changes")]);
                return hints(&all);
            }
        }
        if matches!(self.tab, Tab::Alerts | Tab::Access) {
            match if self.tab == Tab::Alerts { self.alerts.hints() } else { self.access.hints() } {
                Ok(line) => return line,
                Err(more) => all.extend(more),
            }
        }
        if no_terminal(machine).is_none() {
            all.push(("t", "terminal"));
        }
        if machine.permissions.has_as_any(may::SCRIPTS) {
            all.push(("s", "script"));
        }
        if !powers(machine).is_empty() {
            all.push(("p", "power"));
        }
        // It's there on the others too, where the line is full.
        if self.tab == Tab::Overview && can_arrange(machine) {
            all.push(("f", "its fleet"));
        }
        if Panel::update(machine).is_some() {
            all.push(("u", "update"));
        }
        if self.tab == Tab::Processes {
            all.push(("o", "sort"));
            if can_end(machine) {
                all.push(("x", "end"));
            }
        }
        if matches!(self.tab, Tab::Processes | Tab::Programs | Tab::Activity) {
            all.push(("/", "search"));
        }
        if self.health.error.is_some() || self.unread.is_some() || self.alerts.unread.is_some() || self.access.unread.is_some() || self.unanswered {
            all.push(("r", "try again"));
        }
        all.push(("Esc", if self.search.text.is_empty() { "back" } else { "show all" }));
        hints(&all)
    }
}

/// Whether anything can be done with it in its fleet.
fn can_arrange(machine: &Machine) -> bool {
    machine.fleet.is_some() && [may::MACHINES_MOVE, may::RENAME, may::MACHINES_REMOVE].iter().any(|one| machine.permissions.has(one))
}

fn can_end(machine: &Machine) -> bool {
    machine.end_process && machine.permissions.has_as_any(may::END_PROCESSES)
}

fn how_it_ended(ended: &ProcessEnded) -> String {
    let name = if ended.name.is_empty() { format!("Process {}", ended.pid) } else { clean(&ended.name) };
    if ended.ended { format!("{name} was ended.") } else { format!("{name} wasn't ended: {}", clean(&ended.error)) }
}

fn sort(all: &mut [&Process], by: Sort) {
    match by {
        Sort::Cpu => all.sort_by(|a, b| b.cpu.total_cmp(&a.cpu).then(b.memory.cmp(&a.memory)).then(a.pid.cmp(&b.pid))),
        Sort::Memory => all.sort_by(|a, b| b.memory.cmp(&a.memory).then(a.pid.cmp(&b.pid))),
        Sort::Name => all.sort_by_cached_key(|one| (one.name.to_lowercase(), one.pid)),
    }
}

fn right_cell(text: String) -> Cell<'static> {
    Cell::new(Line::from(text).right_aligned())
}

fn percent(value: f64) -> String {
    format!("{value:.0}%")
}

/// "3 d 4 h", "4 h 12 min", "12 min".
fn up_for(seconds: u64) -> String {
    match (seconds / 86_400, seconds / 3600 % 24, seconds / 60 % 60) {
        (0, 0, minutes) => format!("{minutes} min"),
        (0, hours, minutes) => format!("{hours} h {minutes} min"),
        (days, hours, _) => format!("{days} d {hours} h"),
    }
}

#[cfg(test)]
mod tests {
    use hawk_client::fleet::Permissions;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use serde_json::json;

    use super::*;
    use crate::health::tests::{ALL, example};
    use crate::machines::tests::machine;

    fn pc(may: &str) -> Machine {
        let mut pc = machine("PC", true);
        pc.permissions = Permissions::read(may).unwrap();
        pc
    }

    fn drawn(page: &mut Page, machine: &Machine) -> String {
        let mut terminal = Terminal::new(TestBackend::new(90, 20)).unwrap();
        terminal.draw(|frame| page.draw(frame, frame.area(), machine, 8_200)).unwrap();
        terminal.backend().to_string()
    }

    #[track_caller]
    fn says(shown: &str, all: &[&str]) {
        for expected in all {
            assert!(shown.contains(expected), "{expected:?} in\n{shown}");
        }
    }

    #[test]
    fn each_of_its_pages() {
        let pc = pc(&format!("{ALL},terminal.open@user"));
        let mut page = Page::new(pc.id.clone());
        says(&drawn(&mut page, &pc), &["Asking the machine", "Network name"]);
        page.health = example();
        let shown = drawn(&mut page, &pc);
        says(&shown, &["PC  ● online  Arch Linux", "42%", "50%", "8.0 GB of 16.0 GB", "2.0 KB/s in", "The last hour"]);
        says(&shown, &["1 d 2 h", "100 GB free of 500 GB", "7%, 51 °C, Radeon", "Framework Laptop 13"]);
        assert!(shown.find("cc ").unwrap() < shown.find("firefox").unwrap(), "{shown}");

        page.key(KeyCode::Right, &pc).unwrap();
        let first = |shown: String| shown.lines().nth(4).unwrap().trim_matches('"').split_whitespace().next().unwrap().to_owned();
        assert_eq!(first(drawn(&mut page, &pc)), "cc");
        page.key(KeyCode::Char('o'), &pc).unwrap();
        assert_eq!(first(drawn(&mut page, &pc)), "idle");
        for key in "/fire".chars() {
            page.key(KeyCode::Char(key), &pc).unwrap();
        }
        assert_eq!(page.len(), 1);
        // It empties the search first, and only then goes back.
        assert_eq!(page.key(KeyCode::Esc, &pc), Ok(Effect::None));
        assert_eq!(page.key(KeyCode::Esc, &pc), Ok(Effect::Close));

        page.key(KeyCode::Right, &pc).unwrap();
        says(&drawn(&mut page, &pc), &["Computer    Framework Laptop 13", "WD, 1.0 TB NVMe", "8 cores, 16 threads"]);
        page.key(KeyCode::Right, &pc).unwrap();
        says(&drawn(&mut page, &pc), &["2 programs", "zsh", "7.0 MB"]);

        assert_eq!(page.wants_activity(), None);
        page.key(KeyCode::Right, &pc).unwrap();
        page.key(KeyCode::Right, &pc).unwrap();
        says(&drawn(&mut page, &pc), &["Asking the relay"]);
        assert_eq!((page.wants_activity(), page.wants_activity()), (Some(None), None));
        let event = json!({ "at": 1_000, "kind": "shell_used", "userEmail": "sam@example.com", "details": {} });
        page.happened(Ok(serde_json::from_value(json!({ "events": [event], "next": 7 })).unwrap()));
        says(&drawn(&mut page, &pc), &["2 h ago", "Used a shell", "sam@example.com"]);
        assert_eq!(page.wants_activity(), Some(Some(7)));
        page.happened(Err("no".into()));
        assert_eq!(page.wants_activity(), None);
        page.key(KeyCode::Char('r'), &pc).unwrap();
        assert_eq!(page.wants_activity(), Some(None));
    }

    #[test]
    fn only_what_they_may_see() {
        let names = |machine: &Machine| Tab::all(machine).into_iter().map(Tab::name).collect::<Vec<_>>();
        assert_eq!(names(&pc("health.numbers,health.programs")), ["Overview", "Programs", "Alerts", "Activity"]);
        let mut shared = pc("screen.watch");
        shared.owner = false;
        assert_eq!(names(&shared), ["Overview", "Activity"]);
        assert!(no_numbers(&pc("screen.watch")).unwrap().contains("may not"));
        let mut once = pc(ALL);
        once.single_view = true;
        assert!(no_numbers(&once).unwrap().contains("one visit"));
        let mut page = Page::new("id-PC".into());
        says(&drawn(&mut page, &pc("screen.watch")), &["You may not see how PC is doing"]);
        assert!(page.key(KeyCode::Char('t'), &pc("screen.watch")).unwrap_err().contains("may not open terminals"));
        let mut off = pc(ALL);
        off.online = false;
        says(&drawn(&mut page, &off), &["offline, 2 h ago", "PC is offline."]);
        page.refused("no\x1b".into());
        says(&drawn(&mut page, &pc(ALL)), &["It doesn't say: no"]);
    }

    fn let_in(page: &mut Page, may: &str) {
        let answer = hawk_client::protocol::Answer {
            statement: String::new(),
            signature: String::new(),
            wrapped_key: String::new(),
            clipboard: Default::default(),
            files: false,
            shell: false,
            analytics: true,
            clipboard_images: false,
        };
        page.hear(Update::Accepted { permissions: Permissions::read(may).unwrap(), answer });
    }

    fn told(header: &Value) -> Update {
        Update::Message(Reply::Config, hawk_client::session::Message { op: 0, header: header.clone(), data: Vec::new() })
    }

    fn press(page: &mut Page, machine: &Machine, keys: &str) -> Effect {
        let key = |key| match key {
            '\n' => KeyCode::Enter,
            '\x1b' => KeyCode::Esc,
            '>' => KeyCode::Right,
            'v' => KeyCode::Down,
            key => KeyCode::Char(key),
        };
        keys.chars().map(|one| page.key(key(one), machine).unwrap()).last().unwrap()
    }

    #[test]
    fn a_setting_is_changed_once_its_agreed_to_and_there_was_a_code() {
        let may = "config.see,config.change";
        let mut pc = pc(may);
        pc.config = true;
        let mut page = Page::new(pc.id.clone());
        let_in(&mut page, may);
        page.hear(Update::Elevated(false));
        press(&mut page, &pc, ">");
        assert!(page.wants_recommended() && !page.wants_recommended());
        assert_eq!(page.says(), [Say::ConfigGet]);
        says(&drawn(&mut page, &pc), &["Asking the machine"]);
        let mut config = crate::config::tests::example();
        page.hear(told(&config));
        says(&drawn(&mut page, &pc), &["What it allows", "Terminals and scripts", "As whoever is signed in there"]);

        // What it can't be from here says why, and the rest turns.
        press(&mut page, &pc, "v\n");
        says(page.note.as_ref().unwrap(), &["Its fleet can change it"]);
        press(&mut page, &pc, "v\n");
        says(&drawn(&mut page, &pc), &["changed", "put files on this computer"]);
        // A number is typed, and has to be one.
        press(&mut page, &pc, "vvvv\n0\n");
        says(&drawn(&mut page, &pc), &["stream.fps", "> 300_", "A whole number from 1 to 60"]);
        page.key(KeyCode::Backspace, &pc).unwrap();
        page.key(KeyCode::Backspace, &pc).unwrap();
        press(&mut page, &pc, "1\n");
        assert_eq!(page.draft.len(), 2, "{:?}", page.draft);

        press(&mut page, &pc, "w");
        says(&drawn(&mut page, &pc), &["Change this on PC?", "Files: Off → On", "30 pictures a second → 31"]);
        press(&mut page, &pc, "y");
        assert!(page.says().is_empty());
        says(&drawn(&mut page, &pc), &["Code from your authenticator app"]);
        assert_eq!(press(&mut page, &pc, "123456\n"), Effect::Code("123456".into()));
        page.code(Err("That's not it".into()));
        says(&drawn(&mut page, &pc), &["That's not it"]);
        press(&mut page, &pc, "654321\n");
        page.code(Ok(()));
        assert_eq!(page.says(), [Say::Elevate]);
        page.hear(Update::Elevated(true));
        let [Say::ConfigSet(change)] = &page.says()[..] else { panic!("nothing was sent") };
        assert!(change.contains("\"files.enabled\":true") && change.contains("\"stream.fps\":31"), "{change}");

        // Refused, it stays to be tried again; saved, it's gone.
        config["error"] = json!("it changed on the machine meanwhile");
        page.hear(told(&config));
        says(page.note.as_ref().unwrap(), &["Not saved: it changed"]);
        press(&mut page, &pc, "wy");
        assert_eq!(page.says().len(), 1);
        config["error"] = json!("");
        // Somebody else's change is no answer to it.
        page.hear(told(&config));
        assert_eq!((page.note.as_ref(), page.draft.len()), (None, 2));
        config["settings"][0]["value"] = json!(31);
        config["settings"][3]["value"] = json!(true);
        page.hear(told(&config));
        says(page.note.as_ref().unwrap(), &["Saved. Some of it counts once its agent starts again."]);
        assert!(page.draft.is_empty());

        // First it drops what's changed, and only then goes back.
        press(&mut page, &pc, "\n");
        assert_eq!(press(&mut page, &pc, "\x1b"), Effect::None);
        assert_eq!(press(&mut page, &pc, "\x1b"), Effect::Close);
    }

    #[test]
    fn what_was_asked_for_isnt_done_later_by_surprise() {
        let may = "power.restart,machine.update";
        let mut pc = pc(may);
        (pc.power, pc.update_available) = (true, Some("2.0.0".into()));
        let mut page = Page::new(pc.id.clone());
        press(&mut page, &pc, "p\ny");
        says(page.note.as_ref().unwrap(), &["isn't connected"]);
        // Before it's known whether it takes a code, it waits to be told.
        let_in(&mut page, may);
        press(&mut page, &pc, "p\ny");
        assert!(page.says().is_empty());
        page.lost();
        says(page.note.as_ref().unwrap(), &["connection was lost"]);
        let_in(&mut page, may);
        page.hear(Update::Elevated(true));
        assert!(page.says().is_empty());
        press(&mut page, &pc, "p\ny");
        assert_eq!(page.says(), [Say::Power(PowerAction::Restart)]);
        says(page.note.as_ref().unwrap(), &["PC restarts"]);
        press(&mut page, &pc, "p\n\x1b");
        press(&mut page, &pc, "u");
        says(&drawn(&mut page, &pc), &["Install Hawk 2.0.0 on PC?", "It has 1.0.0."]);
        press(&mut page, &pc, "y");
        assert_eq!(page.says(), [Say::Update]);
        // A code that was cancelled does nothing once it's checked.
        page.hear(Update::Elevated(false));
        press(&mut page, &pc, "p\ny\x1b");
        page.code(Ok(()));
        page.hear(Update::Elevated(true));
        assert!(page.says().is_empty());
    }

    #[test]
    fn the_cursor_stays_on_its_process() {
        let may = format!("{ALL},health.end@user");
        let mut pc = pc(&may);
        pc.end_process = true;
        let mut page = Page::new(pc.id.clone());
        let_in(&mut page, &may);
        page.hear(Update::Elevated(true));
        page.health = example();
        press(&mut page, &pc, ">v");
        drawn(&mut page, &pc);
        assert_eq!(page.chosen_process().unwrap().name, "firefox");
        page.health.processes.as_mut().unwrap()[0].cpu = 99.0;
        drawn(&mut page, &pc);
        press(&mut page, &pc, "x");
        says(&drawn(&mut page, &pc), &["End firefox?", "PID 8, running as kim"]);
        press(&mut page, &pc, "y");
        assert!(page.says().contains(&Say::End(json!({ "pid": 8, "started": 0 }).to_string())));
        page.hear(Update::ProcessEnded(ProcessEnded { ended: false, pid: 8, started: 0, name: String::new(), error: "it's not yours".into() }));
        says(page.note.as_ref().unwrap(), &["Process 8 wasn't ended: it's not yours"]);
    }

    #[test]
    fn a_way_to_be_told_waits_for_a_code_too() {
        let may = "alerts.see,alerts.change";
        let pc = pc(may);
        let mut page = Page::new(pc.id.clone());
        let_in(&mut page, may);
        page.hear(Update::Elevated(false));
        press(&mut page, &pc, ">");
        assert_eq!(page.asks(), [Ask::Look]);
        page.answered(alerts::tests::looked());
        says(&drawn(&mut page, &pc), &["Tell me when", "5 min", "My phone", "Asking the machine", "Ways to tell you", "Add a way"]);
        page.hear(Update::Message(Reply::Metrics, alerts::tests::told(&alerts::tests::rules())));
        says(&drawn(&mut page, &pc), &["90% for 60 s", "nobody yet", "Told without details"]);
        press(&mut page, &pc, "vvvvvvvv\n");
        says(&drawn(&mut page, &pc), &["ntfy", "Send a test", "Remove it"]);
        press(&mut page, &pc, "v\n");
        says(&drawn(&mut page, &pc), &["Remove ntfy?"]);
        press(&mut page, &pc, "y");
        let remove = Ask::Remove("w2".into());
        assert_eq!(page.asks(), std::slice::from_ref(&remove));
        page.answered(Answer::wants_code(remove.clone()));
        says(&drawn(&mut page, &pc), &["Code from your authenticator app"]);
        // That the machine is gone is nothing to the relay.
        page.lost();
        assert_eq!(press(&mut page, &pc, "123456\n"), Effect::Code("123456".into()));
        page.code(Ok(()));
        assert_eq!(page.asks(), [remove]);
        assert!(page.panel.is_none() && page.held.is_none());
    }

    /// However small the window.
    #[test]
    fn it_fits_anywhere() {
        let mut pc = pc(&format!("{ALL},config.see"));
        pc.config = true;
        let mut page = Page::new("id-PC".into());
        page.health = example();
        page.hear(told(&crate::config::tests::example()));
        page.answered(alerts::tests::looked());
        for _ in Tab::all(&pc) {
            for (width, height) in [(1, 1), (10, 3), (40, 8), (250, 70)] {
                let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
                terminal.draw(|frame| page.draw(frame, frame.area(), &pc, 0)).unwrap();
            }
            page.key(KeyCode::Right, &pc).unwrap();
        }
    }
}
