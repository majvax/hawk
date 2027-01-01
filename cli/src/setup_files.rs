//! Setup files for many machines: each has an enrolment key that adds machines
//! to one fleet, and does nothing else. The fleet's list says which there are;
//! the key itself is only ever in the file. As
//! dashboard/src/pages/SetupFiles.tsx: change them together.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::process::ExitCode;

use clap::{Subcommand, ValueEnum};
use hawk_client::fleet::{Fleet, Key, Place};
use hawk_client::fleets::{self, KeyTerms, List, Made};
use hawk_client::may;
use hawk_client::recommended::{PROFILES, Profile};
use hawk_client::setup_file::Contents;
use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::text::Line;
use ratatui::widgets::{Paragraph, Row, TableState, Wrap};
use serde_json::json;

use crate::add;
use crate::fleet::{self, called, change, name, say};
use crate::fleet_forms::Next;
use crate::form::{Typed, heading, is_back, is_enter, one};
use crate::groups::{self, All, Ask, columns, counted, holds, look, name_problem, sure};
use crate::link::Link;
use crate::machines::clean;
use crate::printed;
use crate::sharing::{No, Signer};
use crate::times;
use crate::ui::{DIM, draw_titled, hints, step, steps};

const DAY: i64 = 24 * 3600;
const LASTS: [(i64, &str); 5] = [(DAY, "a day"), (7 * DAY, "a week"), (30 * DAY, "30 days"), (90 * DAY, "90 days"), (365 * DAY, "a year")];
const MOST: u64 = 100_000;

/// Whether terminals, files and the rest can be turned on later from the
/// fleet's settings. Nobody has one chosen for them: it can't be widened
/// without going to each machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Later {
    /// From the fleet's settings, for all of them
    AtOnce,
    /// The same, but it counts a day later: time to stop it
    #[value(name = "a-day-later")]
    Wait,
    /// Somebody has to turn them on at each computer
    Never,
}

impl Later {
    const ALL: [(Self, &'static str, &'static str); 3] = [
        (Self::AtOnce, "At once", "You, and whoever may change this fleet's settings, can turn them on for all of these machines."),
        (Self::Wait, "A day later", "The same, but it counts a day later: time to stop it if it wasn't one of you."),
        (Self::Never, "Never", "Somebody has to turn them on at each computer."),
    ];

    /// As the machine's config has it.
    fn value(self) -> &'static str {
        match self {
            Self::AtOnce => "auto",
            Self::Wait => "wait",
            Self::Never => "machine",
        }
    }
}

/// One to make.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    /// The top one, and the one its machines go in.
    pub fleet: String,
    into: String,
    name: String,
    machines: u64,
    /// For how many seconds it works.
    lasts: i64,
    /// By its name.
    profile: &'static str,
    later: Later,
}

/// In the folder this was started in, for this user alone. It can't be made
/// again, so one that's there is never written over.
fn open(path: &Path) -> Result<std::fs::File, No> {
    let file = std::fs::File::options().write(true).create_new(true).mode(0o600).open(path);
    file.map_err(|error| {
        let why = if error.kind() == std::io::ErrorKind::AlreadyExists { "it's there already: move it away first".into() } else { error.to_string() };
        No::Because(format!("{}: {why}", path.display()))
    })
}

/// Makes it, and says what to do with it.
pub async fn make(signer: &Signer, list: &mut List, wanted: &File) -> Result<String, No> {
    let relay = add::host(&signer.api.relay().to_string()).to_owned();
    let pin = fleets::relay_pin(&signer.api, list).await?;
    let profile = Profile::named(wanted.profile).unwrap_or(&PROFILES[0]);
    let mut settings = profile.own(&fleet::recommended(&signer.api).await);
    settings.insert("remote.loosen".into(), wanted.later.value().into());
    let folder = std::env::current_dir().map_err(|error| No::Because(error.to_string()))?;
    let path = folder.join(add::file_name(&relay));
    // Before it's signed: then nothing is left over if it can't be written.
    let mut file = open(&path)?;
    let until = crate::now() + wanted.lasts;
    let terms = KeyTerms { name: wanted.name.clone(), into: wanted.into.clone(), machines: wanted.machines, until };
    let made = fleets::add_key(&signer.api, &signer.identity, list, crate::now(), &terms).await;
    let (key, made) = match made {
        Ok(made) => made,
        Err(error) => {
            let _ = std::fs::remove_file(&path);
            return Err(error.into());
        }
    };
    let text = Contents::new(relay, pin, key.to_string(), until, settings).text();
    file.write_all(text.as_bytes()).and_then(|()| file.sync_all()).map_err(|error| {
        No::Because(format!("{}: {error}. Stop {} and make another", path.display(), clean(&wanted.name)))
    })?;
    Ok(ready(&list.fleet, wanted, &path, until, made == Made::Proposed))
}

fn ready(fleet: &Fleet, wanted: &File, path: &Path, until: i64, proposed: bool) -> String {
    let file = path.file_name().map(|name| name.to_string_lossy()).unwrap_or_default();
    let waits = if proposed { "It works once a second person agrees to it.\n" } else { "" };
    format!(
        "{} is ready: {}\n{waits}It adds up to {} until {}. It can't be made again. Keep it where only those who set up computers can read it, and stop it once they're done.\n\n\
         On each computer, with the file in the same folder, as an administrator:\n\n  hawk-setup install agent --setup-file {file}\n\nOn Linux:\n\n  sudo ./hawk-agent install --setup-file {file}\n\n\
         They're in {} by themselves, with nothing to approve.",
        clean(&wanted.name),
        path.display(),
        counted(usize::try_from(wanted.machines).unwrap_or(usize::MAX), "machine", "machines"),
        times::shown(until, crate::now()),
        name(fleet, &wanted.into),
    )
}

pub fn may_add(fleet: &Fleet, me: &str, id: &str) -> bool {
    holds(fleet, me, &Place::Fleet(id.to_owned()), may::MACHINES_ADD)
}

/// Those of a fleet, the newest first.
pub fn of<'a>(fleet: &'a Fleet, id: &str) -> Vec<(&'a str, &'a Key)> {
    let mut all: Vec<_> = fleet.keys.iter().filter(|(_, key)| key.into == id).map(|(id, key)| (id.as_str(), key)).collect();
    all.sort_by_key(|(_, key)| std::cmp::Reverse(key.until));
    all
}

pub fn added(key: &Key) -> String {
    format!("{} of {}", key.used, counted(usize::try_from(key.machines).unwrap_or(usize::MAX), "machine", "machines"))
}

/// How long it works, or why it doesn't any more.
pub fn state(fleet: &Fleet, key: &Key) -> String {
    let now = crate::now();
    if key.used >= key.machines {
        "used up".into()
    } else if key.until <= now {
        "over".into()
    } else if fleet.works(key, now.max(fleet.time)) {
        format!("until {}", times::shown(key.until, now))
    } else {
        "its maker may no longer add machines".into()
    }
}

pub fn stop(fleet: &Fleet, id: &str, key: &Key) -> Ask {
    change(fleet, "remove-key", vec![("id", id.into())], format!("{} is stopped: it adds no more machines.", clean(&key.name)))
}

pub const STOPPING: &str = "It adds no more machines. Those it added stay where they are.";

/// `hawk setup-file …`.
#[derive(Subcommand)]
pub enum Task {
    /// Make one file that adds many machines to a fleet
    ///
    /// It's written in the folder you're in, for a deployment tool or an image. Whoever has it can add a machine to that fleet.
    New {
        /// The fleet they go in
        fleet: String,
        /// How many it may add at most
        #[arg(long, value_parser = clap::value_parser!(u64).range(1..=MOST))]
        machines: u64,
        /// Whether terminals, files and the rest can be turned on later for all of them, from the fleet's settings
        #[arg(long, value_enum)]
        later: Later,
        /// What it's for, to tell it from others, such as "Laptops, January" [default: the fleet's name]
        #[arg(long)]
        name: Option<String>,
        /// What they're for: it fills in what they allow from the start
        #[arg(long = "for", value_name = "WHAT", default_value = "recommended", value_parser = add::profiles())]
        profile: &'static Profile,
        /// For how long it works, like 7d or 12w
        #[arg(long, value_name = "TIME", default_value = "30d")]
        lasts: String,
    },
    /// Stop one: it adds no more machines, and those it added stay
    Stop {
        /// Its name, as `hawk setup-files` lists it
        name: String,
        /// Without asking
        #[arg(long)]
        yes: bool,
    },
}

/// `hawk setup-files`.
pub async fn list(link: &mut Link, as_json: bool) -> Result<ExitCode, String> {
    let all = look(link).await?;
    if as_json {
        let now = crate::now();
        let one = |(fleet, id, key): (&Fleet, &str, &Key)| {
            json!({
                "id": id, "name": clean(&key.name), "fleet": fleet::path(fleet, &key.into), "machines": key.machines, "added": key.used,
                "until": key.until, "works": key.used < key.machines && key.until > now && fleet.works(key, now.max(fleet.time)),
                "by": fleet.address(&key.by).map(clean),
            })
        };
        return printed(&every(&all).into_iter().map(one).collect());
    }
    let mut rows = vec![["NAME", "FLEET", "ADDED", "WORKS", "MADE BY"].map(str::to_owned).to_vec()];
    for (fleet, _, key) in every(&all) {
        let by = if key.by == all.me { "you".into() } else { clean(fleet.address(&key.by).unwrap_or("someone who isn't in it any more")) };
        rows.push(vec![clean(&key.name), fleet::path(fleet, &key.into), added(key), state(fleet, key), by]);
    }
    if rows.len() == 1 {
        eprintln!("No setup files for many machines: `hawk setup-file new` makes one.");
    } else {
        crate::print(&columns(&rows));
    }
    Ok(ExitCode::SUCCESS)
}

/// Where this account may add machines.
fn every(all: &All) -> Vec<(&Fleet, &str, &Key)> {
    let in_one = |fleet| groups::tree(fleet).into_iter().filter(|(id, ..)| may_add(fleet, &all.me, id)).flat_map(|(id, ..)| of(fleet, &id)).map(move |(id, key)| (fleet, id, key));
    all.lists.iter().flat_map(|list| in_one(&list.fleet)).collect()
}

/// By its name, or its id.
fn find<'a>(all: &'a All, wanted: &str) -> Result<(&'a Fleet, &'a str, &'a Key), String> {
    let tidy = wanted.trim().to_lowercase();
    let found: Vec<_> = every(all).into_iter().filter(|(_, id, key)| *id == wanted || clean(&key.name).to_lowercase() == tidy).collect();
    match found[..] {
        [one] => Ok(one),
        [] => Err(format!("there's no setup file called {wanted}: `hawk setup-files` lists them")),
        _ => {
            let list: String = found.iter().map(|(fleet, id, key)| format!("\n  {id}  for {}, {}, {}", name(fleet, &key.into), added(key), state(fleet, key))).collect();
            Err(format!("several are called that. Say which by its id:{list}"))
        }
    }
}

pub async fn one_of(link: &mut Link, task: Task) -> Result<ExitCode, String> {
    let all = look(link).await?;
    let ask = match task {
        Task::New { fleet, machines, later, name: wanted, profile, lasts } => {
            let (fleet, into) = called(&all, &fleet)?;
            if !may_add(fleet, &all.me, &into) {
                return Err(format!("you may not add machines to {}", name(fleet, &into)));
            }
            let wanted = wanted.unwrap_or_else(|| name(fleet, &into)).trim().to_owned();
            if let Some(why) = name_problem(&wanted) {
                return Err(why.trim_end_matches('.').to_lowercase());
            }
            let lasts = times::duration(&lasts)?;
            Ask::SetupFile(File { fleet: fleet.id.clone(), into, name: wanted, machines, lasts, profile: profile.name, later })
        }
        Task::Stop { name, yes } => {
            let (fleet, id, key) = find(&all, &name)?;
            eprintln!("{STOPPING}");
            sure(&format!("Stop {}?", clean(&key.name)), yes).await?;
            stop(fleet, id, key)
        }
    };
    say(link, ask).await
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Over {
    Lasts,
    For,
    Later,
}

/// One to make, line by line.
pub struct FileForm {
    /// Its top one.
    pub fleet: String,
    into: String,
    name: String,
    machines: Option<u64>,
    lasts: usize,
    profile: usize,
    later: Option<usize>,
    at: usize,
    typed: Option<Typed>,
    over: Option<(Over, TableState)>,
    pub sent: bool,
}

impl FileForm {
    pub fn new(fleet: &Fleet, into: &str) -> Self {
        Self {
            fleet: fleet.id.clone(),
            into: into.to_owned(),
            name: String::new(),
            machines: None,
            lasts: 2,
            profile: 0,
            later: None,
            at: 0,
            typed: None,
            over: None,
            sent: false,
        }
    }

    fn choices(over: Over) -> Vec<&'static str> {
        match over {
            Over::Lasts => LASTS.iter().map(|(_, name)| *name).collect(),
            Over::For => PROFILES.iter().map(|one| one.label).collect(),
            Over::Later => Later::ALL.iter().map(|(_, name, _)| *name).collect(),
        }
    }

    fn done(&self) -> Result<Ask, &'static str> {
        if self.name.is_empty() {
            return Err("Give it a name first.");
        }
        let machines = self.machines.ok_or("Say how many machines it may add first.")?;
        let (later, ..) = Later::ALL[self.later.ok_or("Choose whether the rest can be turned on later: it can't be widened without going to each computer.")?];
        Ok(Ask::SetupFile(File {
            fleet: self.fleet.clone(),
            into: self.into.clone(),
            name: self.name.clone(),
            machines,
            lasts: LASTS[self.lasts].0,
            profile: PROFILES[self.profile].name,
            later,
        }))
    }

    pub fn press(&mut self, key: KeyCode) -> Next {
        if let Some(typed) = &mut self.typed {
            if key == KeyCode::Esc {
                self.typed = None;
            } else if let Some(text) = typed.key(key) {
                let why = if self.at == 0 {
                    name_problem(&text).map(str::to_owned).or_else(|| {
                        self.name.clone_from(&text);
                        None
                    })
                } else {
                    self.machines = text.parse().ok().filter(|count| (1..=MOST).contains(count));
                    self.machines.is_none().then(|| format!("Type a number from 1 to {MOST}."))
                };
                match why {
                    None => self.typed = None,
                    why => typed.why = why,
                }
            }
            return Next::Stay;
        }
        if let Some((over, at)) = &mut self.over {
            if let Some(by) = steps(key) {
                step(at, Self::choices(*over).len(), by);
            } else if is_back(key) {
                self.over = None;
            } else if is_enter(key) {
                let at = at.selected().unwrap_or(0);
                match over {
                    Over::Lasts => self.lasts = at,
                    Over::For => self.profile = at,
                    Over::Later => self.later = Some(at),
                }
                self.over = None;
            }
            return Next::Stay;
        }
        let on = |at: usize| TableState::default().with_selected(Some(at));
        if let Some(by) = steps(key) {
            self.at = self.at.saturating_add_signed(by).min(4);
        } else if is_back(key) {
            return Next::Close;
        } else if self.sent {
        } else if key == KeyCode::Char('w') {
            return match self.done() {
                Ok(ask) => {
                    self.sent = true;
                    Next::Do(ask)
                }
                Err(why) => Next::Say(why.into()),
            };
        } else if is_enter(key) {
            match self.at {
                0 => self.typed = Some(Typed::with(&self.name)),
                1 => self.typed = Some(Typed::with(&self.machines.map_or_else(String::new, |count| count.to_string()))),
                2 => self.over = Some((Over::Lasts, on(self.lasts))),
                3 => self.over = Some((Over::For, on(self.profile))),
                _ => self.over = Some((Over::Later, on(self.later.unwrap_or(0)))),
            }
        }
        Next::Stay
    }

    pub fn draw(&mut self, frame: &mut Frame, area: Rect, fleet: &Fleet) {
        let [list, _, below] = Layout::vertical([Constraint::Min(0), Constraint::Length(1), Constraint::Length(4)]).areas(area);
        let into = name(fleet, &self.into);
        if let Some(typed) = &self.typed {
            let (title, hint) = if self.at == 0 {
                ("What the file is called", "To tell it from others, like Laptops, January.")
            } else {
                ("How many machines it may add", "It stops by itself after that many.")
            };
            return typed.draw(frame, area, title, hint);
        }
        let about = |frame: &mut Frame, text: String| frame.render_widget(Paragraph::new(Line::styled(text, DIM)).wrap(Wrap { trim: true }), below);
        if let Some((over, at)) = &self.over {
            let at = at.selected().unwrap_or(0);
            let (title, text) = match over {
                Over::Lasts => ("How long it works", "Stop it before that once you don't need it."),
                Over::For => ("What they're for", PROFILES[at].about),
                Over::Later => ("Turning on terminals, files and the rest later, for all of them", Later::ALL[at].2),
            };
            let list = heading(frame, list, title.into());
            let rows = Self::choices(*over).into_iter().map(one).collect();
            draw_titled(frame, list, rows, &[Constraint::Fill(1)], at, &mut TableState::default());
            return about(frame, text.into());
        }
        let list = heading(frame, list, format!("A setup file for many machines, into {into}"));
        let unset = || "…".to_owned();
        let rows = [
            ("Name", if self.name.is_empty() { unset() } else { clean(&self.name) }),
            ("Machines, at most", self.machines.map_or_else(unset, |count| count.to_string())),
            ("Works for", LASTS[self.lasts].1.into()),
            ("What they're for", PROFILES[self.profile].label.into()),
            ("Allow more later", self.later.map_or_else(unset, |at| Later::ALL[at].1.into())),
        ];
        let rows = rows.into_iter().map(|(label, value)| (true, Row::new([format!("  {label}"), value]))).collect();
        draw_titled(frame, list, rows, &[Constraint::Length(20), Constraint::Fill(1)], self.at, &mut TableState::default());
        let text = match self.at {
            4 => self.later.map_or("Whether terminals, files and the rest can be turned on later for all of them, from the fleet's settings.", |at| Later::ALL[at].2).into(),
            _ => format!("Whoever has the file can add a machine to {into}, and see from there who is in the fleet. It can't be used to see or control the others."),
        };
        about(frame, if self.sent { "Signing…".into() } else { text });
    }

    pub fn hints(&self) -> Line<'static> {
        match (&self.typed, &self.over) {
            (Some(_), _) => hints(&[("Enter", "done"), ("Esc", "cancel")]),
            (None, Some(_)) => hints(&[("Enter", "choose"), ("Esc", "back")]),
            (None, None) => hints(&[("Enter", "change"), ("w", "make the file"), ("Esc", "back")]),
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::groups::tests::company;

    /// Two for Paris, of which one is used up.
    pub fn with_files() -> (All, [hawk_client::protocol::Machine; 2], String) {
        let (mut all, machines, kim) = company();
        let me = all.me.clone();
        let key = |name: &str, used, until| Key { name: name.into(), key: "k".into(), into: "paris".into(), by: me.clone(), machines: 500, used, until };
        let soon = crate::now() + 3 * DAY;
        all.lists[0].fleet.keys = [("one".into(), key("Laptops", 3, soon)), ("two".into(), key("Old ones", 500, soon - 1))].into();
        (all, machines, kim)
    }

    #[test]
    fn those_there_are() {
        let (mut all, _, kim) = with_files();
        let fleet = &all.lists[0].fleet;
        let (_, laptops) = of(fleet, "paris")[0];
        assert_eq!((added(laptops).as_str(), state(fleet, laptops).starts_with("until ")), ("3 of 500 machines", true));
        assert_eq!(state(fleet, of(fleet, "paris")[1].1), "used up");
        assert!(of(fleet, "top").is_empty());
        assert_eq!(find(&all, "laptops").unwrap().1, "one");
        assert!(find(&all, "others").is_err());
        let wanted = File { fleet: "top".into(), into: "paris".into(), name: "L".into(), machines: 1, lasts: DAY, profile: "server", later: Later::Never };
        let text = ready(fleet, &wanted, Path::new("/home/me/hawk-setup-relay.json"), crate::now() + DAY, true);
        assert!(text.starts_with("L is ready: /home/me/hawk-setup-relay.json\nIt works once a second person") && text.contains("up to 1 machine until"), "{text}");
        assert!(text.contains("hawk-agent install --setup-file hawk-setup-relay.json\n") && text.ends_with("They're in Paris by themselves, with nothing to approve."), "{text}");
        all.me = kim;
        assert!(every(&all).is_empty());
    }

    #[test]
    fn one_line_by_line() {
        use KeyCode::{Char, Down, Enter};
        let (all, ..) = with_files();
        let mut form = FileForm::new(&all.lists[0].fleet, "paris");
        let typed = |form: &mut FileForm, text: &str| {
            form.press(Enter);
            text.chars().for_each(|one| _ = form.press(Char(one)));
            form.press(Enter);
        };
        assert!(matches!(form.press(Char('w')), Next::Say(why) if why.contains("name")));
        typed(&mut form, "Laptops");
        form.press(Down);
        typed(&mut form, "0");
        assert!(form.typed.as_ref().unwrap().why.is_some());
        form.press(KeyCode::Backspace);
        form.press(Char('9'));
        form.press(Enter);
        assert!(matches!(form.press(Char('w')), Next::Say(why) if why.contains("later")));
        for key in [Down, Enter, Down, Enter, Down, Down, Enter, Down, Enter] {
            form.press(key);
        }
        let Next::Do(Ask::SetupFile(file)) = form.press(Char('w')) else { panic!("it isn't made") };
        assert_eq!((file.name.as_str(), file.machines, file.lasts, file.later), ("Laptops", 9, 90 * DAY, Later::Wait));
        // Once.
        assert!(matches!(form.press(Char('w')), Next::Stay));
        for (width, height) in [(1, 1), (30, 5), (90, 20)] {
            let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
            terminal.draw(|frame| form.draw(frame, frame.area(), &all.lists[0].fleet)).unwrap();
        }
    }
}
