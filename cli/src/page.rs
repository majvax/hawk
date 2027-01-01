//! One machine's page: how it's doing, what runs on it, what it's made of and
//! what happened on it. Looking at it doesn't count as watching the machine.

use std::time::{Duration, Instant};

use hawk_client::may;
use hawk_client::protocol::Machine;
use hawk_client::view::Update;
use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Cell, Paragraph, Row, Sparkline, Table, TableState, Wrap};
use serde_json::Value;

use crate::activity::{self, Happening};
use crate::health::{Health, Now, Point, Process, whole};
use crate::machines::{ago, clean, no_terminal, size, state};
use crate::ui::{DIM, Effect, Search, hints, step, steps};

const BUSIEST: usize = 6;
const BOLD: Style = Style::new().add_modifier(Modifier::BOLD);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Overview,
    Processes,
    Hardware,
    Programs,
    Activity,
}

impl Tab {
    fn name(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Processes => "Processes",
            Self::Hardware => "Hardware",
            Self::Programs => "Programs",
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

/// Why a machine isn't asked how it is, if so.
pub fn no_numbers(machine: &Machine) -> Option<String> {
    let name = clean(&machine.name);
    if machine.fleet.is_none() {
        Some(format!("{name} hasn't been added to a fleet yet: add it in the dashboard or the app."))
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
        }
    }

    pub fn hear(&mut self, update: Update) {
        match update {
            Update::Accepted { permissions, answer } if answer.analytics => self.health = Health::start(permissions),
            Update::Accepted { .. } => self.refused("its settings keep its numbers to itself".into()),
            Update::Message(hawk_client::session::Reply::Metrics, message) => self.health.hear(&message),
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
    }

    pub fn asks(&mut self) -> Vec<(u8, Value)> {
        let every = match self.tab {
            Tab::Overview => Some(Duration::from_secs(5)),
            Tab::Processes => Some(Duration::from_secs(2)),
            _ => None,
        };
        self.health.asks(Instant::now(), every)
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
        self.looking = false;
        if self.unread.take().is_some() {
            self.next = Some(None);
            self.events.clear();
        }
    }

    pub fn key(&mut self, key: KeyCode, machine: &Machine) -> Result<Effect, String> {
        if matches!(self.tab, Tab::Processes | Tab::Programs | Tab::Activity) && self.search.takes(key) {
            self.table = TableState::default();
            return Ok(Effect::None);
        }
        if let Some(by) = steps(key).filter(|_| !self.search.typing || !matches!(key, KeyCode::Char(_))) {
            let len = self.len();
            step(&mut self.table, len, by);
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
            }
            KeyCode::Char(key @ ('t' | 'n')) => {
                return no_terminal(machine).map_or_else(|| Ok(Effect::Terminal { machine: machine.id.clone(), new: key == 'n' }), Err);
            }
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
        (self.search, self.table) = (Search::default(), TableState::default());
    }

    fn len(&self) -> usize {
        match self.tab {
            Tab::Processes => self.processes().len(),
            Tab::Programs => self.health.inventory.as_ref().map_or(0, |known| known.programs.iter().filter(|one| self.search.finds(&one.name)).count()),
            Tab::Activity => self.happenings().count(),
            Tab::Overview | Tab::Hardware => 0,
        }
    }

    fn processes(&self) -> Vec<&Process> {
        let found = |one: &&Process| self.search.finds(&format!("{} {} {}", one.name, one.user, one.pid));
        let mut all: Vec<&Process> = self.health.processes.iter().flatten().filter(found).collect();
        sort(&mut all, if self.tab == Tab::Overview { Sort::Cpu } else { self.sort });
        all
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
        match self.tab {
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
        self.draw_table(frame, area, Table::new(rows, widths).header(header.style(DIM)));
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
        if let Some(typed) = self.search.line() {
            return typed;
        }
        let mut all = vec![("← →", "pages")];
        if no_terminal(machine).is_none() {
            all.push(("t", "terminal"));
        }
        if machine.permissions.has_as_any(may::SCRIPTS) {
            all.push(("s", "script"));
        }
        if self.tab == Tab::Processes {
            all.push(("o", "sort"));
        }
        if matches!(self.tab, Tab::Processes | Tab::Programs | Tab::Activity) {
            all.push(("/", "search"));
        }
        if self.health.error.is_some() || self.unread.is_some() {
            all.push(("r", "try again"));
        }
        all.push(("Esc", if self.search.text.is_empty() { "back" } else { "show all" }));
        hints(&all)
    }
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
        assert_eq!(names(&pc("screen.watch")), ["Overview", "Activity"]);
        assert_eq!(names(&pc("health.numbers,health.programs")), ["Overview", "Programs", "Activity"]);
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

    /// However small the window.
    #[test]
    fn it_fits_anywhere() {
        let pc = pc(ALL);
        let mut page = Page::new("id-PC".into());
        page.health = example();
        for _ in Tab::all(&pc) {
            for (width, height) in [(1, 1), (10, 3), (40, 8), (250, 70)] {
                let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
                terminal.draw(|frame| page.draw(frame, frame.area(), &pc, 0)).unwrap();
            }
            page.key(KeyCode::Right, &pc).unwrap();
        }
    }
}
