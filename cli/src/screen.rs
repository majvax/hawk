//! `hawk` on its own: the machines on one screen, kept up to date, and a way
//! to each. [`Screen`] holds what's shown and decides what a key does,
//! without touching a terminal; [`run`] is the loop around it.

use std::time::{Duration, Instant};

use hawk_client::protocol::Machine;
use ratatui::crossterm::event::{self, Event as Input, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Row, Table, TableState, Wrap};
use ratatui::{DefaultTerminal, Frame};
use tokio::runtime::Runtime;

use crate::link::{Heard, Link, State};
use crate::machines::{HEADER, cells, no_terminal};
use crate::shell::{self, Ended, Wanted};

/// How long it waits for a key before looking for news.
const TICK: Duration = Duration::from_millis(100);
/// How often it's drawn with nothing new, for how long ago things were.
const REDRAW: Duration = Duration::from_secs(20);
const DIM: Style = Style::new().fg(Color::DarkGray);

#[derive(Debug, PartialEq, Eq)]
enum Effect {
    None,
    Quit,
    /// Skips the rest of the wait for the relay.
    Retry,
    Terminal { machine: String, new: bool },
}

#[derive(Default)]
struct Screen {
    chosen: TableState,
    /// The machine the cursor is on: others come and go around it.
    on: Option<String>,
    search: String,
    searching: bool,
    /// How the last thing went, until the next key.
    note: Option<String>,
}

/// What's drawn of the [`Link`].
struct Seen<'a> {
    relay: &'a str,
    email: &'a str,
    state: &'a State,
    listed: bool,
    machines: &'a [Machine],
    now: i64,
}

impl Screen {
    fn found<'a>(&self, machines: &'a [Machine]) -> Vec<&'a Machine> {
        let words: Vec<String> = self.search.to_lowercase().split_whitespace().map(str::to_owned).collect();
        let matches = |machine: &&Machine| {
            let tags = machine.tags.as_deref().unwrap_or_default().join(" ");
            let text = format!("{} {} {} {tags}", machine.name, machine.hostname, machine.owner_email).to_lowercase();
            words.iter().all(|word| text.contains(word))
        };
        machines.iter().filter(matches).collect()
    }

    /// Keeps the cursor on its machine, or near where it was.
    fn settle(&mut self, found: &[&Machine]) {
        let at = self.on.as_ref().and_then(|on| found.iter().position(|machine| machine.id == *on));
        let at = at.or_else(|| Some(self.chosen.selected().unwrap_or(0).min(found.len().checked_sub(1)?)));
        self.chosen.select(at);
        self.on = at.map(|at| found[at].id.clone());
    }

    fn step(&mut self, found: &[&Machine], by: isize) {
        let at = self.chosen.selected().unwrap_or(0).saturating_add_signed(by).min(found.len().saturating_sub(1));
        self.on = found.get(at).map(|machine| machine.id.clone());
        self.settle(found);
    }

    fn key(&mut self, key: KeyEvent, machines: &[Machine]) -> Effect {
        self.note = None;
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            return if key.code == KeyCode::Char('c') { Effect::Quit } else { Effect::None };
        }
        let found = self.found(machines);
        self.settle(&found);
        match key.code {
            KeyCode::Down => self.step(&found, 1),
            KeyCode::Up => self.step(&found, -1),
            KeyCode::PageDown => self.step(&found, 10),
            KeyCode::PageUp => self.step(&found, -10),
            KeyCode::Enter => {
                self.searching = false;
                return self.terminal(&found, false);
            }
            KeyCode::Esc => (self.searching, self.search) = (false, String::new()),
            KeyCode::Backspace if self.searching => drop(self.search.pop()),
            KeyCode::Char(typed) if self.searching => self.search.push(typed),
            KeyCode::Char('j') => self.step(&found, 1),
            KeyCode::Char('k') => self.step(&found, -1),
            KeyCode::Home | KeyCode::Char('g') => self.step(&found, isize::MIN),
            KeyCode::End | KeyCode::Char('G') => self.step(&found, isize::MAX),
            KeyCode::Char('/') => self.searching = true,
            KeyCode::Char('n') => return self.terminal(&found, true),
            KeyCode::Char('r') => return Effect::Retry,
            KeyCode::Char('q') => return Effect::Quit,
            _ => {}
        }
        Effect::None
    }

    fn terminal(&mut self, found: &[&Machine], new: bool) -> Effect {
        let Some(machine) = found.iter().find(|machine| Some(&machine.id) == self.on.as_ref()) else { return Effect::None };
        self.note = no_terminal(machine);
        if self.note.is_some() { Effect::None } else { Effect::Terminal { machine: machine.id.clone(), new } }
    }

    fn draw(&mut self, frame: &mut Frame, seen: &Seen) {
        let [top, body, state, keys] =
            Layout::vertical([Constraint::Length(2), Constraint::Min(1), Constraint::Length(1), Constraint::Length(1)])
                .areas(frame.area());
        let (tone, link) = match seen.state {
            State::Connected => (Color::Green, "connected"),
            State::Connecting => (Color::Yellow, "connecting"),
            State::Lost(_) => (Color::Red, "not connected"),
        };
        let relay = seen.relay.trim_start_matches("https://");
        let title = Line::from(vec![
            Span::styled("HAWK", Style::new().add_modifier(Modifier::BOLD)),
            Span::raw(format!("  {relay}  ")),
            Span::styled("● ", Style::new().fg(tone)),
            Span::raw(link),
            Span::styled(format!("  {}", seen.email), DIM),
        ]);
        frame.render_widget(title, top);
        self.draw_machines(frame, body, seen);
        let note = match (&self.note, seen.state) {
            (Some(note), _) => Span::styled(note.as_str(), Style::new().fg(Color::Yellow)),
            (None, State::Lost(reason)) => Span::styled(format!("Trying again: {reason}"), Style::new().fg(Color::Yellow)),
            _ => Span::raw(""),
        };
        frame.render_widget(Line::from(note), state);
        if self.searching {
            frame.render_widget(Line::from(vec![Span::styled("/", Style::new().fg(Color::Cyan)), Span::raw(format!("{}_", self.search))]), keys);
            return;
        }
        let mut hints = vec![("Enter", "terminal"), ("n", "new terminal"), ("/", "search")];
        if !self.search.is_empty() {
            hints.push(("Esc", "show all"));
        }
        if matches!(seen.state, State::Lost(_)) {
            hints.push(("r", "try now"));
        }
        hints.push(("q", "quit"));
        let hints = hints.into_iter().flat_map(|(key, does)| {
            [Span::styled(key, Style::new().fg(Color::Cyan)), Span::styled(format!(" {does}   "), DIM)]
        });
        frame.render_widget(Line::from_iter(hints), keys);
    }

    fn draw_machines(&mut self, frame: &mut Frame, area: Rect, seen: &Seen) {
        let found = self.found(seen.machines);
        let empty = match (found.is_empty(), seen.machines.is_empty()) {
            (false, _) => None,
            (true, false) => Some("No machine matches."),
            (true, true) if seen.listed => {
                Some("No machines yet. Add one in the dashboard or the app, or ask someone to share one of theirs with you.")
            }
            (true, true) => Some("Waiting for the relay…"),
        };
        if let Some(text) = empty {
            frame.render_widget(Paragraph::new(text).wrap(Wrap { trim: false }), area);
            return;
        }
        self.settle(&found);
        let cells: Vec<_> = found.iter().map(|machine| (cells(machine, seen.now), machine.online)).collect();
        let version = cells.iter().map(|([.., version], _)| version.chars().count()).max().unwrap_or(0).max(HEADER[4].len());
        let version = Constraint::Length(u16::try_from(version).unwrap_or(u16::MAX).min(30));
        let widths = [Constraint::Fill(3), Constraint::Length(21), Constraint::Fill(2), Constraint::Fill(2), version];
        let rows = cells.into_iter().map(|(cells, online)| if online { Row::new(cells) } else { Row::new(cells).style(DIM) });
        let table = Table::new(rows, widths)
            .header(Row::new(HEADER).style(DIM))
            .column_spacing(2)
            .row_highlight_style(Style::new().add_modifier(Modifier::REVERSED));
        frame.render_stateful_widget(table, area, &mut self.chosen);
    }

    /// What's worth saying of a terminal once it's left.
    fn left(&mut self, name: &str, ended: Ended) {
        self.note = match ended {
            Ended::Cancelled | Ended::Exited(0) => None,
            Ended::Exited(code) => Some(format!("The terminal on {name} ended with {code}.")),
            Ended::Running(minutes) => Some(left_running(name, minutes)),
            Ended::Failed(why) => Some(format!("{name}: {why}")),
        };
    }
}

pub fn left_running(name: &str, minutes: u64) -> String {
    let time = match minutes {
        0 => return format!("The terminal on {name} was closed: you may not leave one running there."),
        1 => "a minute".into(),
        2..120 => format!("{minutes} minutes"),
        _ => format!("{} hours", minutes / 60),
    };
    format!("The terminal on {name} goes on for {time} without you. Open it again to come back to it.")
}

/// A blank full screen. The Linux console has no second one, so there it
/// still has what was printed.
fn start() -> std::io::Result<DefaultTerminal> {
    use ratatui::crossterm::terminal::{Clear, ClearType};
    let terminal = ratatui::try_init()?;
    ratatui::crossterm::execute!(std::io::stdout(), Clear(ClearType::All))?;
    Ok(terminal)
}

pub fn run(runtime: &Runtime, link: &mut Link) -> Result<(), String> {
    let ended = start().map_err(|error| error.to_string()).and_then(|mut terminal| main_loop(runtime, link, &mut terminal));
    ratatui::restore();
    ended
}

fn main_loop(runtime: &Runtime, link: &mut Link, terminal: &mut DefaultTerminal) -> Result<(), String> {
    let broken = |error: std::io::Error| format!("the terminal: {error}");
    let mut screen = Screen::default();
    let mut drawn: Option<Instant> = None;
    loop {
        {
            // What's kept of it is stored in the background.
            let _inside = runtime.enter();
            while let Some(heard) = link.try_next() {
                drawn = None;
                if let Heard::Over(reason) = heard {
                    return Err(reason);
                }
            }
        }
        if drawn.is_none_or(|drawn| drawn.elapsed() >= REDRAW) {
            let seen = Seen {
                relay: &link.relay,
                email: &link.email,
                state: &link.state,
                listed: link.listed,
                machines: &link.machines,
                now: crate::now(),
            };
            terminal.draw(|frame| screen.draw(frame, &seen)).map_err(broken)?;
            drawn = Some(Instant::now());
        }
        if !event::poll(TICK).map_err(broken)? {
            continue;
        }
        // A key, or another size.
        drawn = None;
        let effect = match event::read().map_err(broken)? {
            Input::Key(key) if key.kind != KeyEventKind::Release => screen.key(key, &link.machines),
            _ => Effect::None,
        };
        match effect {
            Effect::None => {}
            Effect::Quit => return Ok(()),
            Effect::Retry => link.client.retry_now(),
            Effect::Terminal { machine, new } => {
                let name = link.machine(&machine).map(|machine| crate::machines::clean(&machine.name)).unwrap_or_default();
                ratatui::try_restore().map_err(broken)?;
                let ended = runtime.block_on(shell::run(link, &machine, &Wanted { new, ..Wanted::default() }));
                screen.left(&name, ended);
                *terminal = start().map_err(broken)?;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use super::*;
    use crate::machines::tests::machine;

    fn press(screen: &mut Screen, code: KeyCode, machines: &[Machine]) -> Effect {
        screen.key(KeyEvent::new(code, KeyModifiers::NONE), machines)
    }

    fn drawn(screen: &mut Screen, machines: &[Machine], state: &State) -> String {
        let mut terminal = Terminal::new(TestBackend::new(90, 10)).unwrap();
        let seen =
            Seen { relay: "https://relay.example.com", email: "me@example.com", state, listed: true, machines, now: 8_200 };
        terminal.draw(|frame| screen.draw(frame, &seen)).unwrap();
        terminal.backend().to_string()
    }

    #[test]
    fn the_cursor_stays_on_its_machine() {
        let mut machines = vec![machine("B", true), machine("C", true)];
        let mut screen = Screen::default();
        press(&mut screen, KeyCode::Down, &machines);
        let on_c = Effect::Terminal { machine: "id-C".into(), new: false };
        assert_eq!(press(&mut screen, KeyCode::Enter, &machines), on_c);
        machines.insert(0, machine("A", true));
        assert_eq!(press(&mut screen, KeyCode::Enter, &machines), on_c);
        machines.pop();
        assert_eq!(press(&mut screen, KeyCode::Char('n'), &machines), Effect::Terminal { machine: "id-B".into(), new: true });
        assert_eq!(press(&mut screen, KeyCode::Enter, &[]), Effect::None);
    }

    #[test]
    fn searching_takes_the_letters_that_are_keys_otherwise() {
        let machines = [machine("Living room", true), machine("Quiet office", false)];
        let mut screen = Screen::default();
        press(&mut screen, KeyCode::Char('/'), &machines);
        for letter in "qui".chars() {
            assert_eq!(press(&mut screen, KeyCode::Char(letter), &machines), Effect::None);
        }
        let shown = drawn(&mut screen, &machines, &State::Connected);
        assert!(shown.contains("Quiet office") && !shown.contains("Living room") && shown.contains("/qui_"), "{shown}");
        assert_eq!(press(&mut screen, KeyCode::Enter, &machines), Effect::None);
        assert!(drawn(&mut screen, &machines, &State::Connected).contains("Quiet office is offline"));
        press(&mut screen, KeyCode::Esc, &machines);
        assert!(drawn(&mut screen, &machines, &State::Connected).contains("Living room"));
        assert_eq!(press(&mut screen, KeyCode::Char('q'), &machines), Effect::Quit);
    }

    #[test]
    fn it_says_how_things_are() {
        let machines = [machine("PC", true)];
        let mut screen = Screen::default();
        let shown = drawn(&mut screen, &machines, &State::Lost("no network".into()));
        for expected in ["relay.example.com  ● not connected  me@example.com", "Trying again: no network", "r try now"] {
            assert!(shown.contains(expected), "{expected:?} in\n{shown}");
        }
        assert!(drawn(&mut screen, &[], &State::Connected).contains("No machines yet"));
        screen.left("PC", Ended::Running(60));
        assert!(drawn(&mut screen, &machines, &State::Connected).contains("The terminal on PC goes on for 60 minutes"));
    }
}
