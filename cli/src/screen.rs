//! `hawk` on its own: the machines on one screen, kept up to date, a page for
//! each, and a way to run something on them. [`Screen`] holds what's shown and
//! decides what a key does, without touching a terminal; [`run`] is the loop
//! around it.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use hawk_client::protocol::{Command, Machine, Wants};
use hawk_client::recommended::{PROFILES, Profile, Said};
use hawk_client::session::Request;
use ratatui::crossterm::event::{self, Event as Input, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::crossterm::terminal::{disable_raw_mode, enable_raw_mode};
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Row, Table, TableState, Wrap};
use ratatui::{DefaultTerminal, Frame};
use tokio::runtime::Runtime;
use tokio::sync::mpsc;

use crate::activity;
use crate::add::{self, Check, Choose, Doing, No, Place};
use crate::alerts::{self, Answer};
use crate::change::Change;
use crate::fleet;
use crate::fleets::{Fleets, Want};
use crate::groups;
use crate::history;
use crate::link::{Heard, Link, State};
use crate::machines::{HEADER, cells, clean, no_terminal};
use crate::page::{Page, Say, can_look};
use crate::pick::Pick;
use crate::{relay, update};
use crate::run::{self, Saved};
use crate::schedule_page::Schedules;
use crate::schedules::{self, Act};
use crate::runs::{self, Runs, Told};
use crate::sharing::{self, Desk, Signer};
use crate::shell::{self, Ended, Wanted};
use crate::ui::{DIM, Effect, Search, WARN, fitted, step, steps};

/// How long it waits for a key before looking for news.
const TICK: Duration = Duration::from_millis(100);
/// How often it's drawn with nothing new, for how long ago things were.
const REDRAW: Duration = Duration::from_secs(20);

#[derive(Default)]
struct Screen {
    at: TableState,
    /// The machine the cursor is on: others come and go around it.
    on: Option<String>,
    /// Those to run a script on together.
    ticked: HashSet<String>,
    search: Search,
    /// Instead of the list.
    page: Option<Page>,
    /// Likewise.
    fleets: Option<Fleets>,
    runs: Option<Runs>,
    /// Over those, which they're reached from.
    schedules: Option<Schedules>,
    /// Instead of any of those.
    pick: Option<Pick>,
    /// Or of any of them.
    choose: Option<Choose>,
    /// A newer hawk, and how to have it.
    newer: Option<String>,
    /// This account has a part in running the relay.
    runs_relay: bool,
    /// How the last thing went, until the next key.
    note: Option<String>,
}

/// What was asked of the relay meanwhile.
enum Fetched {
    Activity { machine: String, page: Result<activity::Page, String> },
    Saved(Result<Vec<Saved>, String>),
    Runs(Told),
    Code { machine: String, checked: Result<(), String> },
    Recommended { machine: String, said: Said },
    Alerts { machine: String, answer: Answer },
    Access { machine: String, answer: Box<sharing::Answer> },
    Places(Result<Vec<Place>, String>),
    /// Or why the code that was typed for it is wrong.
    Fleets(Result<Box<groups::Answer>, String>),
    /// For a fleet's settings.
    ForFleets(Said),
    /// What this account may do on the relay itself.
    May(Vec<String>),
    Newer(String),
    /// With one that isn't in a fleet. Its code, if that's used up by it.
    Done { machine: Box<Machine>, doing: Doing, done: Result<String, No> },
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
        let matches = |machine: &&Machine| {
            let tags = machine.tags.as_deref().unwrap_or_default().join(" ");
            self.search.finds(&format!("{} {} {} {tags}", machine.name, machine.hostname, machine.owner_email))
        };
        machines.iter().filter(matches).collect()
    }

    /// Keeps the cursor on its machine, or near where it was.
    fn settle(&mut self, found: &[&Machine]) {
        let at = self.on.as_ref().and_then(|on| found.iter().position(|machine| machine.id == *on));
        let at = at.or_else(|| Some(self.at.selected().unwrap_or(0).min(found.len().checked_sub(1)?)));
        self.at.select(at);
        self.on = at.map(|at| found[at].id.clone());
    }

    fn step(&mut self, found: &[&Machine], by: isize) {
        step(&mut self.at, found.len(), by);
        self.on = self.at.selected().map(|at| found[at].id.clone());
    }

    /// Those that are ticked, or else the one the cursor is on.
    fn chosen(&self, machines: &[Machine]) -> Vec<String> {
        let has = |machine: &&Machine| if self.ticked.is_empty() { self.on.as_ref() == Some(&machine.id) } else { self.ticked.contains(&machine.id) };
        machines.iter().filter(has).map(|machine| machine.id.clone()).collect()
    }

    fn key(&mut self, key: KeyEvent, machines: &[Machine]) -> Effect {
        self.note = None;
        // With Alt it's AltGr, which types @ and the like on many keyboards.
        if key.modifiers.contains(KeyModifiers::CONTROL) && !key.modifiers.contains(KeyModifiers::ALT) {
            return if key.code == KeyCode::Char('c') { Effect::Quit } else { Effect::None };
        }
        if let Some(pick) = &mut self.pick {
            let Some(effect) = pick.key(key.code) else { return Effect::None };
            self.pick = None;
            return effect;
        }
        if let Some(choose) = &mut self.choose {
            let Some(effect) = choose.key(key.code) else { return Effect::None };
            self.choose = None;
            return effect;
        }
        if let Some(fleets) = &mut self.fleets {
            if fleets.key(key.code, machines) {
                self.fleets = None;
            }
            return Effect::None;
        }
        if let Some(schedules) = &mut self.schedules {
            let Some(effect) = schedules.key(key.code, machines) else { return Effect::None };
            if effect == Effect::None {
                self.schedules = None;
            }
            return effect;
        }
        if let Some(runs) = &mut self.runs {
            let Some(effect) = runs.key(key.code) else { return Effect::None };
            if effect == Effect::None {
                self.runs = None;
            }
            return effect;
        }
        if let Some(page) = &mut self.page {
            let Some(machine) = machines.iter().find(|machine| machine.id == page.machine) else { return Effect::Close };
            return page.key(key.code, machine).unwrap_or_else(|why| {
                self.note = Some(why);
                Effect::None
            });
        }
        if self.search.takes(key.code) {
            return Effect::None;
        }
        let found = self.found(machines);
        self.settle(&found);
        if let Some(by) = steps(key.code) {
            self.step(&found, by);
            return Effect::None;
        }
        let Some(machine) = found.iter().find(|machine| Some(&machine.id) == self.on.as_ref()) else {
            return match key.code {
                KeyCode::Char('a') => Effect::New,
                KeyCode::Char('f') => Effect::Fleets(None),
                KeyCode::Char('h') => Effect::Runs,
                KeyCode::Char('m') => Effect::Relay,
                KeyCode::Char('q') => Effect::Quit,
                KeyCode::Char('r') => Effect::Retry,
                _ => Effect::None,
            };
        };
        match key.code {
            KeyCode::Enter => return Effect::Open(machine.id.clone()),
            KeyCode::Char(key @ ('t' | 'n')) => {
                self.note = no_terminal(machine);
                if self.note.is_none() {
                    return Effect::Terminal { machine: machine.id.clone(), new: key == 'n' };
                }
            }
            KeyCode::Char(' ') => {
                if !self.ticked.remove(&machine.id) {
                    self.ticked.insert(machine.id.clone());
                }
                self.step(&found, 1);
            }
            KeyCode::Char('s') => return Effect::Pick(self.chosen(machines)),
            KeyCode::Esc => self.ticked.clear(),
            KeyCode::Char('a') => return Effect::New,
            KeyCode::Char('f') => return Effect::Fleets(None),
            KeyCode::Char('h') => return Effect::Runs,
            KeyCode::Char('m') => return Effect::Relay,
            KeyCode::Char('r') => return Effect::Retry,
            KeyCode::Char('q') => return Effect::Quit,
            _ => {}
        }
        Effect::None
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
        let on_page = self.page.as_ref().and_then(|page| seen.machines.iter().find(|machine| machine.id == page.machine));
        match (&mut self.pick, &mut self.page, on_page) {
            _ if self.choose.is_some() => self.choose.iter_mut().for_each(|choose| choose.draw(frame, body)),
            (Some(pick), _, _) => pick.draw(frame, body),
            _ if self.fleets.is_some() => self.fleets.iter_mut().for_each(|fleets| fleets.draw(frame, body, seen.machines, seen.now)),
            _ if self.schedules.is_some() => self.schedules.iter_mut().for_each(|all| all.draw(frame, body, seen.machines, seen.now)),
            _ if self.runs.is_some() => self.runs.iter_mut().for_each(|runs| runs.draw(frame, body, seen.now)),
            (None, Some(page), Some(machine)) => page.draw(frame, body, machine, seen.now),
            _ => self.draw_machines(frame, body, seen),
        }
        let on_fleets = self.fleets.as_ref().and_then(|fleets| fleets.note.as_ref());
        let on_runs = self.runs.as_ref().and_then(|runs| runs.note.as_ref());
        let on_schedules = self.schedules.as_ref().and_then(|schedules| schedules.note.as_ref());
        let note = self.note.as_ref().or(on_fleets).or(on_schedules).or(on_runs).or_else(|| self.page.as_ref()?.note.as_ref());
        let note = match (note, seen.state) {
            (Some(note), _) => Span::styled(note.as_str(), WARN),
            (None, State::Lost(reason)) => Span::styled(format!("Trying again: {reason}"), WARN),
            _ => Span::styled(self.newer.as_deref().unwrap_or_default(), DIM),
        };
        frame.render_widget(Line::from(note), state);
        let line = match (&self.pick, &self.page, on_page) {
            _ if self.choose.is_some() => self.choose.as_ref().map(Choose::hints).unwrap_or_default(),
            (Some(_), _, _) => Pick::hints(),
            _ if self.fleets.is_some() => self.fleets.as_ref().map(Fleets::hints).unwrap_or_default(),
            _ if self.schedules.is_some() => self.schedules.as_ref().map(Schedules::hints).unwrap_or_default(),
            _ if self.runs.is_some() => self.runs.as_ref().map(Runs::hints).unwrap_or_default(),
            (None, Some(page), Some(machine)) => page.hints(machine),
            _ => self.hints(seen, keys.width),
        };
        frame.render_widget(line, keys);
    }

    fn hints(&self, seen: &Seen, width: u16) -> Line<'_> {
        if let Some(typed) = self.search.line() {
            return typed;
        }
        let mut all = vec![("Enter", "open"), ("t", "terminal"), ("s", "script"), ("Space", "tick"), ("/", "search")];
        let lost = matches!(seen.state, State::Lost(_));
        if self.ticked.is_empty() && !lost {
            all.extend([("h", "history"), ("a", "add"), ("f", "fleets")]);
            if self.runs_relay {
                all.push(("m", "relay"));
            }
        }
        if !self.search.text.is_empty() {
            all.push(("Esc", "show all"));
        } else if !self.ticked.is_empty() {
            all.push(("Esc", "untick"));
        }
        if lost {
            all.push(("r", "try now"));
        }
        all.push(("q", "quit"));
        fitted(all, width)
    }

    fn draw_machines(&mut self, frame: &mut Frame, area: Rect, seen: &Seen) {
        let found = self.found(seen.machines);
        let empty = match (found.is_empty(), seen.machines.is_empty()) {
            (false, _) => None,
            (true, false) => Some("No machine matches."),
            (true, true) if seen.listed => {
                Some("No machines yet. Press a to add one, or ask someone to share one of theirs with you.")
            }
            (true, true) => Some("Waiting for the relay…"),
        };
        if let Some(text) = empty {
            frame.render_widget(Paragraph::new(text).wrap(Wrap { trim: false }), area);
            return;
        }
        self.settle(&found);
        let ticks = !self.ticked.is_empty();
        let cells = found.iter().map(|machine| {
            let mut cells = cells(machine, seen.now);
            if ticks {
                cells[0].insert_str(0, if self.ticked.contains(&machine.id) { "* " } else { "  " });
            }
            (cells, machine.online)
        });
        let cells: Vec<_> = cells.collect();
        let version = cells.iter().map(|([.., version], _)| version.chars().count()).max().unwrap_or(0).max(HEADER[4].len());
        let version = Constraint::Length(u16::try_from(version).unwrap_or(u16::MAX).min(30));
        let widths = [Constraint::Fill(3), Constraint::Length(21), Constraint::Fill(2), Constraint::Fill(2), version];
        let rows = cells.into_iter().map(|(cells, online)| if online { Row::new(cells) } else { Row::new(cells).style(DIM) });
        let table = Table::new(rows, widths)
            .header(Row::new(HEADER).style(DIM))
            .column_spacing(2)
            .row_highlight_style(Style::new().add_modifier(Modifier::REVERSED));
        frame.render_stateful_widget(table, area, &mut self.at);
    }

    /// From something that had the machine to itself.
    fn back(&mut self) {
        if let Some(page) = &mut self.page {
            page.lost();
            page.looking = false;
        }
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

/// What goes on beside the keys.
struct Around<'a> {
    runtime: &'a Runtime,
    link: &'a mut Link,
    fetched: mpsc::UnboundedReceiver<Fetched>,
    fetch: mpsc::UnboundedSender<Fetched>,
    /// New machines that were looked at already.
    met: HashSet<String>,
}

impl Around<'_> {
    /// Takes what's new. True if there was anything.
    fn news(&mut self, screen: &mut Screen) -> Result<bool, String> {
        // What's kept of it is stored in the background.
        let _inside = self.runtime.enter();
        let mut new = false;
        while let Some(heard) = self.link.try_next() {
            new = true;
            match (heard, &mut screen.page) {
                (Heard::Over(reason), _) => return Err(reason),
                (Heard::View(update), Some(page)) => page.hear(update),
                (Heard::Refused(reason), Some(page)) => page.refused(reason),
                (Heard::Changed, Some(page)) if !self.link.is_connected() => page.lost(),
                _ => {}
            }
        }
        self.meet(screen);
        while let Ok(fetched) = self.fetched.try_recv() {
            new = true;
            match (fetched, &mut screen.page, &mut screen.pick) {
                (Fetched::Places(places), _, _) => screen.choose.iter_mut().for_each(|choose| choose.loaded(places.clone())),
                (Fetched::Fleets(Ok(mut answer)), _, _) => {
                    if let Some((email, key)) = answer.met.take() {
                        self.link.met(&email, key);
                    }
                    answer.all.iter().flat_map(|all| &all.lists).for_each(|list| self.link.client.learn(list.clone()));
                    if let Some(fleets) = &mut screen.fleets {
                        fleets.answered(*answer);
                    }
                }
                (Fetched::Newer(newer), _, _) => screen.newer = Some(newer),
                (Fetched::May(may), _, _) => screen.runs_relay = !may.is_empty(),
                (Fetched::ForFleets(said), _, _) => screen.fleets.iter_mut().for_each(|fleets| fleets.recommends(said.clone())),
                (Fetched::Fleets(Err(why)), _, _) => screen.fleets.iter_mut().for_each(|fleets| fleets.wrong_code(why.clone())),
                (Fetched::Runs(told), _, _) => {
                    if let Some(runs) = &mut screen.runs {
                        runs.told(told);
                    }
                }
                (Fetched::Done { machine, doing, done }, _, _) => self.done(screen, &machine, doing, done),
                (Fetched::Activity { machine, page: events }, Some(page), _) if page.machine == machine => page.happened(events),
                (Fetched::Saved(saved), _, Some(pick)) => pick.loaded(saved),
                (Fetched::Saved(saved), _, None) => {
                    if let Some(schedules) = &mut screen.schedules {
                        schedules.loaded(saved);
                    }
                }
                (Fetched::Code { machine, checked }, Some(page), _) if page.machine == machine => page.code(checked),
                (Fetched::Recommended { machine, said }, Some(page), _) if page.machine == machine => page.recommends(&said),
                (Fetched::Access { machine, mut answer }, page, _) => {
                    if let Some((email, key)) = answer.met.take() {
                        self.link.met(&email, key);
                    }
                    if let Some(shared) = &answer.shared {
                        self.link.client.learn(shared.list.clone());
                    }
                    if let Some(page) = page.as_mut().filter(|page| page.machine == machine) {
                        page.access_answered(*answer);
                    }
                }
                (Fetched::Alerts { machine, answer }, Some(page), _) if page.machine == machine => page.answered(answer),
                _ => {}
            }
        }
        let noted = screen.page.as_ref().and_then(|page| page.note.clone());
        self.follow(screen);
        Ok(new || screen.page.as_ref().and_then(|page| page.note.clone()) != noted)
    }

    /// Adds new machines that used a code made here, unless it takes a fresh
    /// second factor: that's asked for on their page.
    fn meet(&mut self, screen: &mut Screen) {
        let new: Vec<Machine> = self.link.machines.iter().filter(|one| one.fleet.is_none() && !self.met.contains(&one.id)).cloned().collect();
        for machine in new {
            self.met.insert(machine.id.clone());
            match add::check(&machine, self.link.code_of(&machine)) {
                Check::Matches => self.start(machine, Doing::ByCode),
                Check::Mismatch => screen.note = Some(format!("{}: {}", clean(&machine.name), add::MISMATCH)),
                Check::Unknown => {}
            }
        }
    }

    fn start(&self, machine: Machine, doing: Doing) {
        let (api, identity, fetch) = (Arc::clone(&self.link.api), self.link.identity.clone(), self.fetch.clone());
        let (email, code, seen) = (self.link.email.clone(), self.link.code_of(&machine).cloned(), self.link.seen.clone());
        self.runtime.spawn(async move {
            let done = add::do_it(&api, &identity, &email, &machine, code.as_ref(), &doing, &seen).await;
            let _ = fetch.send(Fetched::Done { machine: Box::new(machine), doing, done });
        });
    }

    fn done(&mut self, screen: &mut Screen, machine: &Machine, doing: Doing, done: Result<String, No>) {
        let page = screen.page.as_mut().filter(|page| page.machine == machine.id);
        screen.note = Some(match done {
            Ok(done) => {
                if let Some(hash) = &machine.enroll_code_hash {
                    self.link.code_done(hash);
                }
                done
            }
            Err(No { code: true, .. }) => match page {
                Some(page) => return page.wants_code(Change::Machine(doing)),
                None => format!("{} connected with the code you made. Open it and press a to add it.", clean(&machine.name)),
            },
            Err(No { why, .. }) => format!("{}: {why}", clean(&machine.name)),
        });
    }

    /// Asks for what the open page shows.
    fn follow(&mut self, screen: &mut Screen) {
        if let Some(fleets) = &mut screen.fleets {
            if fleets.wants_recommended() {
                let (api, fetch) = (Arc::clone(&self.link.api), self.fetch.clone());
                self.runtime.spawn(async move { fetch.send(Fetched::ForFleets(fleet::recommended(&api).await)) });
            }
            for Want { ask, code } in fleets.wants() {
                let (signer, known, fetch) = (Signer::new(self.link), fleets.known(), self.fetch.clone());
                self.runtime.spawn(async move {
                    let checked = match code {
                        Some(code) => signer.api.step_up(&code).await.map_err(|error| error.to_string()),
                        None => Ok(()),
                    };
                    let answer = match checked {
                        Ok(()) => Ok(Box::new(groups::ask(signer, known, ask).await)),
                        Err(why) => Err(why),
                    };
                    let _ = fetch.send(Fetched::Fleets(answer));
                });
            }
        }
        if let Some(runs) = screen.runs.as_mut().filter(|_| self.link.listed) {
            for want in runs.wants() {
                let (api, identity, fetch) = (Arc::clone(&self.link.api), self.link.identity.clone(), self.fetch.clone());
                let machines = self.link.machines.clone();
                self.runtime.spawn(async move { fetch.send(Fetched::Runs(runs::get(&api, &identity, &machines, want).await)) });
            }
        }
        let Some(page) = &mut screen.page else { return };
        let Some(machine) = self.link.machine(&page.machine) else {
            if self.link.is_connected() {
                screen.note = Some("That machine was removed, or your access to it ended.".into());
                self.close(screen);
            }
            return;
        };
        if let Some(doing) = page.doing() {
            let machine = machine.clone();
            return self.start(machine, doing);
        }
        if !page.looking && can_look(machine) {
            page.looking = true;
            self.link.client.open(&machine.id, Wants::Numbers);
        }
        for say in page.says() {
            // It's on its way; what's dropped would only wait for the answer.
            drop(match say {
                Say::Update => {
                    self.link.client.install_update(&page.machine);
                    continue;
                }
                say => self.link.client.act(move |view| match &say {
                    Say::Metrics(op, header) => view.message(Request::Metrics, *op, header, &[]),
                    Say::Power(action) => view.power(*action),
                    Say::End(process) => view.request(Request::EndProcess, process.as_bytes()),
                    Say::ConfigGet => view.request(Request::ConfigGet, &[]),
                    Say::ConfigSet(change) => view.request(Request::ConfigSet, change.as_bytes()),
                    Say::Elevate | Say::Update => Ok(Command::elevate(view.machine_id())),
                }),
            });
        }
        for ask in page.asks() {
            let (api, machine, fetch) = (Arc::clone(&self.link.api), page.machine.clone(), self.fetch.clone());
            self.runtime.spawn(async move {
                let answer = alerts::ask(&api, &machine, ask).await;
                let _ = fetch.send(Fetched::Alerts { machine, answer });
            });
        }
        for ask in page.access_asks() {
            let Some(desk) = Desk::new(self.link, machine, page.access.known()) else { continue };
            let (machine, fetch) = (page.machine.clone(), self.fetch.clone());
            self.runtime.spawn(async move {
                let answer = Box::new(desk.ask(ask).await);
                let _ = fetch.send(Fetched::Access { machine, answer });
            });
        }
        if page.wants_recommended() {
            #[derive(serde::Deserialize)]
            struct Recommended {
                settings: Said,
            }
            let (api, machine, fetch) = (Arc::clone(&self.link.api), page.machine.clone(), self.fetch.clone());
            self.runtime.spawn(async move {
                if let Ok(Recommended { settings: said }) = api.get("/api/recommended").await {
                    let _ = fetch.send(Fetched::Recommended { machine, said });
                }
            });
        }
        if let Some(before) = page.wants_activity() {
            let (api, machine, fetch) = (Arc::clone(&self.link.api), page.machine.clone(), self.fetch.clone());
            self.runtime.spawn(async move {
                let page = activity::load(&api, &machine, before).await;
                let _ = fetch.send(Fetched::Activity { machine, page });
            });
        }
    }

    fn newer(&self) {
        let fetch = self.fetch.clone();
        self.runtime.spawn_blocking(move || {
            if let Some(newer) = update::notice() {
                let _ = fetch.send(Fetched::Newer(newer));
            }
        });
    }

    fn may(&self) {
        let (api, fetch) = (Arc::clone(&self.link.api), self.fetch.clone());
        self.runtime.spawn(async move {
            if let Ok(may) = relay::may(&api).await {
                let _ = fetch.send(Fetched::May(may));
            }
        });
    }

    /// The relay's own pages, in this window, with machines going on beside.
    fn relay(&mut self, terminal: &mut DefaultTerminal) -> Result<Option<String>, String> {
        let may = match self.runtime.block_on(relay::may(&self.link.api)) {
            Ok(may) if may.is_empty() => return Ok(Some(relay::NOT_YOURS.into())),
            Ok(may) => may,
            Err(why) => return Ok(Some(clean(&why))),
        };
        let (api, runtime) = (Arc::clone(&self.link.api), self.runtime);
        let mut over = None;
        let heard = || {
            let _inside = runtime.enter();
            while let Some(heard) = self.link.try_next() {
                if let Heard::Over(reason) = heard {
                    over = Some(reason);
                    return false;
                }
            }
            true
        };
        relay::pages(terminal, runtime.handle(), &api, may, heard).map_err(|error| format!("the terminal: {error}"))?;
        over.map_or(Ok(None), Err)
    }

    fn check(&self, machine: String, code: String) {
        let (api, fetch) = (Arc::clone(&self.link.api), self.fetch.clone());
        self.runtime.spawn(async move {
            let checked = api.step_up(&code).await.map_err(|error| error.to_string());
            let _ = fetch.send(Fetched::Code { machine, checked });
        });
    }

    fn close(&self, screen: &mut Screen) {
        screen.page = None;
        self.link.client.stop();
    }

    fn saved(&self) {
        let (api, identity, fetch) = (Arc::clone(&self.link.api), self.link.identity.clone(), self.fetch.clone());
        self.runtime.spawn(async move { fetch.send(Fetched::Saved(run::saved(&api, &identity).await)) });
    }

    fn pick(&self, machines: Vec<String>) -> Pick {
        self.saved();
        let chosen: Vec<_> = machines.iter().filter_map(|id| self.link.machine(id)).collect();
        let names = chosen.iter().map(|machine| clean(&machine.name)).collect();
        let off = chosen.iter().filter(|machine| !machine.online).map(|machine| clean(&machine.name)).collect();
        Pick::new(machines, names, off)
    }

    fn choose(&self) -> Choose {
        let (api, identity, fetch) = (Arc::clone(&self.link.api), self.link.identity.clone(), self.fetch.clone());
        let seen = self.link.seen.clone();
        self.runtime.spawn(async move { fetch.send(Fetched::Places(add::places(&api, &identity, &seen).await)) });
        Choose::default()
    }

    /// As one of the commands does it, in the window that was there before.
    fn as_command(&mut self, command: impl AsyncFnOnce(&mut Link) -> Result<(), String>) -> std::io::Result<()> {
        // It reaches machines by itself, and beside a page that would come twice.
        self.link.client.stop();
        if let Err(why) = self.runtime.block_on(command(self.link)) {
            eprintln!("{}", clean(&why));
        }
        eprint!("\nPress a key to go back.");
        enable_raw_mode()?;
        let pressed = loop {
            match event::read() {
                Ok(Input::Key(key)) if key.kind != KeyEventKind::Release => break Ok(()),
                Ok(_) => {}
                Err(error) => break Err(error),
            }
        };
        disable_raw_mode()?;
        eprintln!();
        pressed
    }
}

fn main_loop(runtime: &Runtime, link: &mut Link, terminal: &mut DefaultTerminal) -> Result<(), String> {
    let broken = |error: std::io::Error| format!("the terminal: {error}");
    let (fetch, fetched) = mpsc::unbounded_channel();
    let mut around = Around { runtime, link, fetched, fetch, met: HashSet::new() };
    let mut screen = Screen::default();
    let mut drawn: Option<Instant> = None;
    around.may();
    around.newer();
    loop {
        if around.news(&mut screen)? {
            drawn = None;
        }
        let link = &around.link;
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
        let effect = if effect == Effect::Schedules {
            screen.schedules = Some(Schedules::new(screen.chosen(&link.machines)));
            Effect::Schedule(Act::Look)
        } else {
            effect
        };
        match effect {
            Effect::None => {}
            Effect::Quit => return Ok(()),
            Effect::Retry => link.client.retry_now(),
            Effect::Open(machine) => screen.page = Some(Page::new(machine)),
            Effect::Close => around.close(&mut screen),
            Effect::Code(code) => {
                if let Some(page) = &screen.page {
                    around.check(page.machine.clone(), code);
                }
            }
            Effect::Pick(machines) => screen.pick = Some(around.pick(machines)),
            Effect::Terminal { machine, new } => {
                let name = link.machine(&machine).map(|machine| clean(&machine.name)).unwrap_or_default();
                ratatui::try_restore().map_err(broken)?;
                let ended = runtime.block_on(shell::run(around.link, &machine, &Wanted { new, ..Wanted::default() }));
                screen.left(&name, ended);
                *terminal = start().map_err(broken)?;
                screen.back();
            }
            Effect::New => screen.choose = Some(around.choose()),
            Effect::Fleets(machine) => screen.fleets = Some(machine.map_or_else(Fleets::default, Fleets::of)),
            Effect::Add { place, profile, setup_file } => {
                ratatui::try_restore().map_err(broken)?;
                let profile = Profile::named(profile).unwrap_or(&PROFILES[0]);
                let added = around.as_command(async |link| add::add(link, place, profile, setup_file).await);
                *terminal = start().map_err(broken)?;
                added.map_err(broken)?;
                screen.back();
            }
            Effect::Vouch => {
                let machine = screen.page.as_ref().and_then(|page| link.machine(&page.machine));
                let panel = machine.map(|machine| add::panel(machine, add::check(machine, link.code_of(machine))));
                match (panel, &mut screen.page) {
                    (Some(Ok(panel)), Some(page)) => page.open_panel(panel),
                    (Some(Err(why)), _) => screen.note = Some(why),
                    _ => {}
                }
            }
            Effect::Runs => screen.runs = Some(Runs::default()),
            Effect::AskRuns => {
                let Some(runs) = &mut screen.runs else { continue };
                ratatui::try_restore().map_err(broken)?;
                // It reaches them by itself, as a command does.
                around.link.client.stop();
                runs.asked(runtime.block_on(history::ask(around.link, runs.known())));
                *terminal = start().map_err(broken)?;
                screen.back();
            }
            Effect::Relay => screen.note = around.relay(terminal)?,
            Effect::Schedules => {}
            Effect::Schedule(act) => {
                let Some(schedules) = &mut screen.schedules else { continue };
                ratatui::try_restore().map_err(broken)?;
                around.link.client.stop();
                schedules.told(runtime.block_on(schedules::act(around.link, act)));
                *terminal = start().map_err(broken)?;
                screen.back();
            }
            Effect::Saved => around.saved(),
            Effect::Show(run) => {
                ratatui::try_restore().map_err(broken)?;
                let shown = around.as_command(async |link| history::show(link, Some(&run), true, false).await.map(drop));
                *terminal = start().map_err(broken)?;
                shown.map_err(broken)?;
                screen.back();
            }
            Effect::Run { machines, what, wait } => {
                ratatui::try_restore().map_err(broken)?;
                let wanted = run::Wanted::on(machines, what, wait);
                let ran = around.as_command(async |link| run::run(link, wanted).await.map(drop));
                *terminal = start().map_err(broken)?;
                ran.map_err(broken)?;
                screen.ticked.clear();
                screen.back();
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
    use crate::run::What;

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
        let on_c = Effect::Open("id-C".into());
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
        assert_eq!(press(&mut screen, KeyCode::Enter, &machines), Effect::Open("id-Quiet office".into()));
        assert_eq!(press(&mut screen, KeyCode::Char('t'), &machines), Effect::None);
        assert!(drawn(&mut screen, &machines, &State::Connected).contains("Quiet office is offline"));
        press(&mut screen, KeyCode::Esc, &machines);
        assert!(drawn(&mut screen, &machines, &State::Connected).contains("Living room"));
        // AltGr, as Windows tells of it.
        press(&mut screen, KeyCode::Char('/'), &machines);
        screen.key(KeyEvent::new(KeyCode::Char('@'), KeyModifiers::CONTROL | KeyModifiers::ALT), &machines);
        assert!(drawn(&mut screen, &machines, &State::Connected).contains("/@_"));
        press(&mut screen, KeyCode::Esc, &machines);
        assert_eq!(press(&mut screen, KeyCode::Char('q'), &machines), Effect::Quit);
    }

    #[test]
    fn a_newer_hawk_is_told_of_unless_theres_something_else_to_say() {
        let machines = [machine("A", false)];
        let mut screen = Screen { newer: Some("hawk 1.1.0 is out".into()), ..Screen::default() };
        assert!(drawn(&mut screen, &machines, &State::Connected).contains("hawk 1.1.0 is out"));
        assert!(!drawn(&mut screen, &machines, &State::Lost("no network".into())).contains("is out"));
        press(&mut screen, KeyCode::Char('t'), &machines);
        assert!(drawn(&mut screen, &machines, &State::Connected).contains("A is offline"));
        press(&mut screen, KeyCode::Down, &machines);
        assert!(drawn(&mut screen, &machines, &State::Connected).contains("is out"));
    }

    #[test]
    fn a_script_goes_to_those_that_are_ticked() {
        let machines = [machine("A", true), machine("B", true), machine("C", true)];
        let mut screen = Screen::default();
        assert_eq!(press(&mut screen, KeyCode::Char('s'), &machines), Effect::Pick(vec!["id-A".into()]));
        press(&mut screen, KeyCode::Char(' '), &machines);
        press(&mut screen, KeyCode::Char('j'), &machines);
        press(&mut screen, KeyCode::Char(' '), &machines);
        let shown = drawn(&mut screen, &machines, &State::Connected);
        assert!(shown.contains("* A") && shown.contains("  B") && shown.contains("* C") && shown.contains("Esc untick"), "{shown}");
        assert_eq!(press(&mut screen, KeyCode::Char('s'), &machines), Effect::Pick(vec!["id-A".into(), "id-C".into()]));
        screen.pick = Some(Pick::new(vec!["id-A".into(), "id-C".into()], vec!["A".into(), "C".into()], Vec::new()));
        assert!(drawn(&mut screen, &machines, &State::Connected).contains("Run on 2 machines: A, C"));
        press(&mut screen, KeyCode::Char('w'), &machines);
        let run = Effect::Run { machines: vec!["id-A".into(), "id-C".into()], what: What::Command("w".into()), wait: None };
        assert_eq!(press(&mut screen, KeyCode::Enter, &machines), run);
        press(&mut screen, KeyCode::Esc, &machines);
        assert!(screen.ticked.is_empty());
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
