//! What changes a machine from its page: it's chosen, it asks first, and it
//! waits for a fresh code where the account has a second factor.

use hawk_client::may;
use hawk_client::protocol::{Machine, PowerAction};
use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Row, Table, TableState, Wrap};

use crate::add::Doing;
use crate::alerts::Ask;
use crate::sharing;
use crate::config::Draft;
use crate::health::Process;
use crate::machines::clean;
use crate::ui::{DIM, KEY, WARN, hints, step};

/// Each with what it does, in the dashboard's words (dashboard/src/pages/Power.tsx):
/// what it may cost, if it's to be asked about, and who may.
pub struct Power {
    action: PowerAction,
    label: &'static str,
    warning: &'static str,
    may: &'static str,
    done: &'static str,
}

const POWER: [Power; 6] = [
    Power {
        action: PowerAction::Lock,
        label: "Lock",
        warning: "",
        may: may::LOCK,
        done: "is locked: its sign-in screen comes up, and the session waits behind it.",
    },
    Power {
        action: PowerAction::SignOut,
        label: "Sign out",
        warning: "Signs out whoever is using it; unsaved work is lost.",
        may: may::SIGN_OUT,
        done: "signs out whoever was using it.",
    },
    Power {
        action: PowerAction::Sleep,
        label: "Sleep",
        warning: "It can't be reached until someone wakes it.",
        may: may::SLEEP,
        done: "goes to sleep. Its apps stay open; it comes back online once it's woken.",
    },
    Power {
        action: PowerAction::Hibernate,
        label: "Hibernate",
        warning: "It can't be reached until someone turns it on.",
        may: may::SLEEP,
        done: "hibernates. Its apps stay open; it comes back online once it's turned on.",
    },
    Power {
        action: PowerAction::Restart,
        label: "Restart",
        warning: "Every app is closed, saved or not.",
        may: may::RESTART,
        done: "restarts, and comes back online by itself.",
    },
    Power {
        action: PowerAction::ShutDown,
        label: "Shut down",
        warning: "Every app is closed, and it stays off until someone turns it on.",
        may: may::SHUT_DOWN,
        done: "shuts down.",
    },
];

/// What can be done to it from here now.
pub fn powers(machine: &Machine) -> Vec<&'static Power> {
    let can = |power: &&Power| match power.action {
        PowerAction::Sleep => machine.sleep,
        PowerAction::Hibernate => machine.hibernate,
        _ => true,
    };
    let there = machine.power && machine.online && machine.fleet.is_some();
    POWER.iter().filter(|power| there && machine.permissions.has(power.may)).filter(can).collect()
}

/// What it's called and takes, if it can be done to it now.
pub fn can(machine: &Machine, action: PowerAction) -> Option<(&'static str, &'static str)> {
    powers(machine).into_iter().find(|power| power.action == action).map(|power| (power.label, power.may))
}

/// What it may cost; nothing where nobody has to be asked.
pub fn warning(action: PowerAction) -> &'static str {
    POWER.iter().find(|power| power.action == action).map_or("", |power| power.warning)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    Power(PowerAction),
    Update,
    End { pid: u64, started: i64 },
    Save(Draft),
    /// By which the account is told things. The relay asks for a code itself.
    Way(Ask),
    /// One that isn't in a fleet. So is this.
    Machine(Doing),
    /// And who it's shared with.
    Access(sharing::Ask),
}

impl Change {
    /// It's nothing to the machine, connected or not.
    pub fn is_the_relays(&self) -> bool {
        matches!(self, Self::Way(_) | Self::Machine(_) | Self::Access(_))
    }

    /// Whether it waits for a fresh code. An update is the machine's own
    /// business: it only installs what Hawk signed.
    pub fn needs_code(&self) -> bool {
        *self != Self::Update && !self.is_the_relays()
    }

    /// What to say once it's sent, where nothing answers.
    pub fn sent(&self, name: &str) -> Option<String> {
        match self {
            Self::Power(action) => POWER.iter().find(|power| power.action == *action).map(|power| format!("{name} {}", power.done)),
            Self::Update => Some(format!("{name} checks the release's signature, installs it and restarts its agent.")),
            Self::End { .. } | Self::Save(_) | Self::Way(_) | Self::Machine(_) | Self::Access(_) => None,
        }
    }
}

/// What's asked over a machine's page.
pub enum Panel {
    Powers { name: String, all: Vec<&'static Power>, at: TableState },
    Sure { title: String, lines: Vec<String>, change: Change },
    /// A fresh one. The last was wrong, and why; or it's on its way.
    Code { typed: String, why: Option<String>, sent: bool },
    /// The value of a setting.
    Value { key: String, label: String, typed: String, why: Option<String> },
}

/// What came of a key.
pub enum Next {
    Stay,
    Close,
    Do(Change),
    Code(String),
    Value { key: String, typed: String },
}

impl Panel {
    pub fn powers(machine: &Machine) -> Self {
        let at = TableState::default().with_selected(Some(0));
        Self::Powers { name: clean(&machine.name), all: powers(machine), at }
    }

    pub fn update(machine: &Machine) -> Option<Self> {
        let version = machine.update_available.as_ref().filter(|_| machine.online && machine.permissions.has(may::UPDATE))?;
        let lines = vec![
            format!("It has {}.", clean(machine.version.as_deref().unwrap_or("an older one"))),
            "It checks the release's signature before it installs it, then restarts its agent.".into(),
        ];
        let title = format!("Install Hawk {} on {}?", clean(version), clean(&machine.name));
        Some(Self::Sure { title, lines, change: Change::Update })
    }

    pub fn end(process: &Process) -> Self {
        let name = if process.name.is_empty() { "this process" } else { &process.name };
        let user = if process.user.is_empty() { String::new() } else { format!(", running as {}", process.user) };
        let lines = vec![
            format!("PID {}{user}. It stops at once: anything unsaved in it is lost.", process.pid),
            "The machine refuses those that it and Hawk can't run without.".into(),
        ];
        Self::Sure { title: format!("End {name}?"), lines, change: Change::End { pid: process.pid, started: process.started } }
    }

    pub fn code(why: Option<String>) -> Self {
        Self::Code { typed: String::new(), why, sent: false }
    }

    pub fn key(&mut self, key: KeyCode) -> Next {
        if key == KeyCode::Esc {
            return Next::Close;
        }
        match self {
            Self::Powers { name, all, at } => match key {
                KeyCode::Down | KeyCode::Char('j') => step(at, all.len(), 1),
                KeyCode::Up | KeyCode::Char('k') => step(at, all.len(), -1),
                KeyCode::Enter => {
                    let Some(power) = at.selected().and_then(|at| all.get(at)) else { return Next::Close };
                    let change = Change::Power(power.action);
                    if power.warning.is_empty() {
                        return Next::Do(change);
                    }
                    *self = Self::Sure { title: format!("{} {name}?", power.label), lines: vec![power.warning.into()], change };
                }
                _ => {}
            },
            // Another key than the one that came here: twice the same is easily pressed.
            Self::Sure { change, .. } => match key {
                KeyCode::Char('y' | 'Y') => return Next::Do(change.clone()),
                KeyCode::Char('n' | 'N') => return Next::Close,
                _ => {}
            },
            Self::Code { sent: true, .. } => {}
            Self::Code { typed, sent, .. } => match key {
                KeyCode::Char(one) => typed.push(one),
                KeyCode::Backspace => drop(typed.pop()),
                KeyCode::Enter if !typed.trim().is_empty() => {
                    *sent = true;
                    return Next::Code(typed.trim().to_owned());
                }
                _ => {}
            },
            Self::Value { key: of, typed, .. } => match key {
                KeyCode::Char(one) => typed.push(one),
                KeyCode::Backspace => drop(typed.pop()),
                KeyCode::Enter => return Next::Value { key: of.clone(), typed: typed.clone() },
                _ => {}
            },
        }
        Next::Stay
    }

    pub fn draw(&mut self, frame: &mut Frame, area: Rect) {
        let bold = Style::new().add_modifier(Modifier::BOLD);
        let typing = |title: &str, typed: &str, why: &Option<String>| {
            let why = why.iter().map(|why| Line::styled(clean(why), WARN));
            let typed = Line::from(vec![Span::styled("> ", KEY), Span::raw(clean(typed)), Span::raw("_")]);
            [Line::styled(title.to_owned(), bold), Line::raw(""), typed, Line::raw("")].into_iter().chain(why).collect::<Vec<_>>()
        };
        let lines = match self {
            Self::Powers { all, at, .. } => {
                let rows = all.iter().map(|power| Row::new([Line::raw(power.label), Line::styled(power.warning, DIM)]));
                let widths = [ratatui::layout::Constraint::Length(12), ratatui::layout::Constraint::Fill(1)];
                let table = Table::new(rows, widths).row_highlight_style(Style::new().add_modifier(Modifier::REVERSED));
                return frame.render_stateful_widget(table, area, at);
            }
            Self::Sure { title, lines, .. } => {
                let lines = lines.iter().map(|line| Line::raw(line.as_str()));
                [Line::styled(title.as_str(), bold), Line::raw("")].into_iter().chain(lines).collect()
            }
            Self::Code { sent: true, .. } => vec![Line::raw("Checking the code…")],
            Self::Code { typed, why, .. } => typing("Code from your authenticator app", typed, why),
            Self::Value { label, typed, why, .. } => typing(label, typed, why),
        };
        frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), area);
    }

    pub fn hints(&self) -> Line<'static> {
        match self {
            Self::Powers { .. } => hints(&[("Enter", "choose"), ("Esc", "back")]),
            Self::Sure { .. } => hints(&[("y", "yes"), ("Esc", "no")]),
            Self::Code { .. } | Self::Value { .. } => hints(&[("Enter", "done"), ("Esc", "cancel")]),
        }
    }
}

#[cfg(test)]
mod tests {
    use hawk_client::fleet::Permissions;

    use super::*;
    use crate::machines::tests::machine;

    #[test]
    fn what_a_machine_can_do_and_they_may() {
        let mut pc = machine("PC", true);
        let labels = |machine: &Machine| powers(machine).iter().map(|power| power.label).collect::<Vec<_>>();
        pc.permissions = Permissions::read("power.lock,power.sleep,power.restart").unwrap();
        assert!(labels(&pc).is_empty());
        pc.power = true;
        assert_eq!(labels(&pc), ["Lock", "Restart"]);
        pc.sleep = true;
        assert_eq!(labels(&pc), ["Lock", "Sleep", "Restart"]);
        pc.online = false;
        assert!(labels(&pc).is_empty());
    }

    #[test]
    fn what_cant_be_undone_asks_with_another_key() {
        let mut pc = machine("PC", true);
        pc.permissions = Permissions::read("power.lock,power.restart").unwrap();
        pc.power = true;
        let mut panel = Panel::powers(&pc);
        assert!(matches!(panel.key(KeyCode::Enter), Next::Do(Change::Power(PowerAction::Lock))));
        panel.key(KeyCode::Down);
        assert!(matches!(panel.key(KeyCode::Enter), Next::Stay));
        assert!(matches!(panel.key(KeyCode::Enter), Next::Stay));
        assert!(matches!(panel.key(KeyCode::Char('y')), Next::Do(Change::Power(PowerAction::Restart))));
        assert!(matches!(panel.key(KeyCode::Esc), Next::Close));
        assert!(Change::Power(PowerAction::Restart).sent("PC").unwrap().starts_with("PC restarts"));
        assert!(Panel::update(&pc).is_none());
    }

    #[test]
    fn a_code_is_sent_once() {
        let mut panel = Panel::code(None);
        assert!(matches!(panel.key(KeyCode::Enter), Next::Stay));
        for digit in "123 456".chars() {
            panel.key(KeyCode::Char(digit));
        }
        assert!(matches!(panel.key(KeyCode::Enter), Next::Code(code) if code == "123 456"));
        assert!(matches!(panel.key(KeyCode::Enter), Next::Stay));
    }
}
