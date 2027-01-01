//! What a schedule is to be, line by line: for a new one, or to change one.

use std::collections::BTreeSet;

use hawk_client::protocol::Machine;
use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Row, TableState, Wrap};

use crate::form::{Typed, head, heading, is_back, is_enter, one};
use crate::groups::listed;
use crate::machines::clean;
use crate::results::name_of;
use crate::run::{Saved, fits};
use crate::schedules::{Act, Every, HOURS_APART, Plan, Text, WEEK, closed, days_text, time};
use crate::ui::{DIM, Effect, WARN, draw_titled, hints, step, steps};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    Script,
    Name,
    Often,
    Day,
    Time,
    Machines,
    Account,
    Minutes,
    Missed,
}

impl Field {
    fn label(self) -> &'static str {
        match self {
            Self::Script => "Script",
            Self::Name => "Name",
            Self::Often => "How often",
            Self::Day => "On day",
            Self::Time => "At",
            Self::Machines => "Machines",
            Self::Account => "As",
            Self::Minutes => "Takes at most",
            Self::Missed => "If one is off then",
        }
    }
}

enum Over {
    Type(Field, Typed),
    /// A command that's typed, or one that was saved.
    Scripts(TableState),
    Often(TableState),
    Days(TableState),
    Machines(TableState),
}

pub struct Form {
    plan: Plan,
    /// Those that have it now.
    had: Vec<String>,
    /// What the script is called, when it was chosen here.
    script: Option<String>,
    /// The name is the script's until another is typed.
    named: bool,
    saved: Option<Result<Vec<Saved>, String>>,
    at: usize,
    over: Option<Over>,
}

fn at(row: usize) -> TableState {
    TableState::default().with_selected(Some(row))
}

/// How often, in the order they're listed. The days of the week are chosen
/// after that.
fn often(chosen: &Every) -> [(String, Every); 11] {
    let days = |days: &[i8]| Every::Days(days.iter().copied().collect());
    let certain = match chosen {
        Every::Days(days) if !matches!(days.len(), 5 | 7) || !days_text(days).contains(' ') => chosen.clone(),
        _ => days(&[1]),
    };
    let month = if matches!(chosen, Every::Month(_)) { chosen.clone() } else { Every::Month(1) };
    let hours = HOURS_APART.map(|hours| (if hours == 1 { "Every hour".into() } else { format!("Every {hours} hours") }, Every::Hours(hours)));
    let mut all = vec![
        ("Every day".to_owned(), days(&[1, 2, 3, 4, 5, 6, 7])),
        ("Monday to Friday".into(), days(&[1, 2, 3, 4, 5])),
        ("On certain days of the week…".into(), certain),
        ("Every month".into(), month),
    ];
    all.extend(hours);
    all.try_into().unwrap_or_else(|_| unreachable!("four and the hours"))
}

const CERTAIN: usize = 2;

/// Those it may go to, and those that have it.
fn offered<'a>(machines: &'a [Machine], had: &[String]) -> Vec<&'a Machine> {
    machines.iter().filter(|machine| had.contains(&machine.id) || crate::schedules::may_schedule(machine)).collect()
}

impl Form {
    /// For these machines, as far as they can have one.
    pub fn new(machines: Vec<String>, all: &[Machine]) -> Self {
        let can = |id: &String| all.iter().any(|machine| machine.id == *id && closed(machine).is_none());
        let plan = Plan::new(String::new(), String::new(), machines.into_iter().filter(can).collect());
        Self { plan, had: Vec::new(), script: None, named: false, saved: None, at: 0, over: None }
    }

    pub fn change(plan: Plan) -> Self {
        Self { had: plan.machines.clone(), plan, script: None, named: true, saved: None, at: 0, over: None }
    }

    pub fn loaded(&mut self, saved: Result<Vec<Saved>, String>) {
        self.saved = Some(saved);
    }

    fn all_saved(&self) -> &[Saved] {
        self.saved.as_ref().and_then(|saved| saved.as_deref().ok()).unwrap_or_default()
    }

    fn fields(&self) -> Vec<Field> {
        let day = matches!(self.plan.when.every, Every::Month(_)).then_some(Field::Day);
        let first = [Field::Script, Field::Name, Field::Often].into_iter().chain(day);
        first.chain([Field::Time, Field::Machines, Field::Account, Field::Minutes, Field::Missed]).collect()
    }

    fn value(&self, field: Field, machines: &[Machine]) -> String {
        let plan = &self.plan;
        match field {
            Field::Script => match (&self.script, &plan.script) {
                (Some(name), _) => clean(name),
                (None, Text::From(_)) => "the one it has".into(),
                (None, Text::Is(_)) => "choose one".into(),
            },
            Field::Name => clean(&plan.name),
            Field::Often => match &plan.when.every {
                Every::Days(days) => days_text(days),
                every => often(every).into_iter().find(|(_, one)| one == every).map_or_else(String::new, |(name, _)| name),
            },
            Field::Day => match plan.when.every {
                Every::Month(day) if day > 28 => format!("{day}, or the month's last"),
                Every::Month(day) => day.to_string(),
                _ => String::new(),
            },
            Field::Time if matches!(plan.when.every, Every::Hours(_)) => format!(":{:02}", plan.when.minute),
            Field::Time => plan.when.time(),
            Field::Machines => {
                let names: Vec<_> = machines.iter().filter(|machine| plan.machines.contains(&machine.id)).map(|machine| clean(&machine.name)).collect();
                if names.is_empty() { "choose them".into() } else { listed(&names) }
            }
            Field::Account => match plan.account.as_str() {
                "user" => "whoever is signed in there".into(),
                account => clean(account.strip_prefix("account:").unwrap_or(account)),
            },
            Field::Minutes if plan.minutes == 1 => "a minute".into(),
            Field::Minutes => format!("{} minutes", plan.minutes),
            Field::Missed if plan.catch_up => "it runs once that one is back".into(),
            Field::Missed => "that turn is left out".into(),
        }
    }

    fn open(&mut self, field: Field) -> Option<Effect> {
        let plan = &mut self.plan;
        let typed = |text: &str| Some(Over::Type(field, Typed::with(text)));
        self.over = match field {
            Field::Missed => {
                plan.catch_up = !plan.catch_up;
                None
            }
            Field::Script => {
                self.over = Some(Over::Scripts(at(0)));
                return Some(Effect::Saved);
            }
            Field::Often => {
                let now = often(&plan.when.every).iter().position(|(_, one)| *one == plan.when.every);
                Some(Over::Often(at(now.unwrap_or(0))))
            }
            Field::Machines => Some(Over::Machines(at(0))),
            Field::Name => typed(&plan.name),
            Field::Day => typed(&if let Every::Month(day) = plan.when.every { day.to_string() } else { String::new() }),
            Field::Time if matches!(plan.when.every, Every::Hours(_)) => typed(&format!(":{:02}", plan.when.minute)),
            Field::Time => typed(&plan.when.time()),
            Field::Account => typed(plan.account.strip_prefix("account:").unwrap_or(&plan.account)),
            Field::Minutes => typed(&plan.minutes.to_string()),
        };
        None
    }

    /// Takes what was typed, or says why not.
    fn typed(&mut self, field: Field, text: &str) -> Result<(), String> {
        let plan = &mut self.plan;
        let number = |last: u32| text.parse().ok().filter(|number| (1..=last).contains(number)).ok_or_else(|| format!("Type a number from 1 to {last}."));
        match field {
            Field::Script => {
                fits(text).map_err(|why| format!("It can't be that: {why}."))?;
                plan.script = Text::Is(text.to_owned());
                self.script = Some(name_of(text));
                if !self.named {
                    // A new one, of whatever its machines run.
                    (plan.name, plan.language) = (name_of(text), None);
                }
            }
            Field::Name => {
                if text.is_empty() {
                    return Err("Type a name for it.".into());
                }
                (plan.name, self.named) = (text.to_owned(), true);
            }
            Field::Day => plan.when.every = Every::Month(number(31)?.try_into().unwrap_or(1)),
            Field::Time => (plan.when.hour, plan.when.minute) = time(text, &plan.when.every).map_err(|why| format!("{why}."))?,
            Field::Account => {
                if text.is_empty() {
                    return Err("Type user, system, or an account's name.".into());
                }
                plan.account = crate::shell::account(text);
            }
            Field::Minutes => plan.minutes = number(1440)?,
            Field::Often | Field::Machines | Field::Missed => {}
        }
        Ok(())
    }

    fn over_key(&mut self, key: KeyCode, machines: &[Machine]) -> Option<String> {
        let saved = self.all_saved().len();
        match &mut self.over {
            None => {}
            Some(Over::Type(field, typed)) => {
                let field = *field;
                if key == KeyCode::Esc {
                    self.over = None;
                } else if let Some(text) = typed.key(key) {
                    let why = self.typed(field, &text).err();
                    match (&mut self.over, why) {
                        (Some(Over::Type(_, typed)), why @ Some(_)) => typed.why = why,
                        (over, _) => *over = None,
                    }
                }
            }
            Some(Over::Scripts(at)) => {
                if let Some(by) = steps(key) {
                    step(at, saved + 1, by);
                } else if is_back(key) {
                    self.over = None;
                } else if is_enter(key) {
                    let at = at.selected().unwrap_or(0);
                    let Some(Saved { name, language, minutes, account, script }) = at.checked_sub(1).and_then(|at| self.all_saved().get(at)).cloned() else {
                        let had = match &self.plan.script {
                            Text::Is(script) if !script.contains('\n') => script.as_str(),
                            _ => "",
                        };
                        self.over = Some(Over::Type(Field::Script, Typed::with(had)));
                        return None;
                    };
                    self.over = None;
                    if let Err(why) = fits(&script) {
                        return Some(format!("{}: {why}.", clean(&name)));
                    }
                    let plan = &mut self.plan;
                    plan.script = Text::Is(script);
                    plan.language = language.or(plan.language.take());
                    plan.minutes = minutes.unwrap_or(plan.minutes);
                    plan.account = account.unwrap_or_else(|| plan.account.clone());
                    if !self.named {
                        plan.name.clone_from(&name);
                    }
                    self.script = Some(name);
                }
            }
            Some(Over::Often(at)) => {
                if let Some(by) = steps(key) {
                    step(at, often(&self.plan.when.every).len(), by);
                } else if is_back(key) {
                    self.over = None;
                } else if is_enter(key) {
                    let chosen = at.selected().unwrap_or(0);
                    let when = &mut self.plan.when;
                    let (_, every) = often(&when.every)[chosen].clone();
                    let hourly = matches!(every, Every::Hours(_));
                    if hourly != matches!(when.every, Every::Hours(_)) {
                        (when.hour, when.minute) = (if hourly { 0 } else { 3 }, 0);
                    }
                    when.every = every;
                    self.over = (chosen == CERTAIN).then(|| Over::Days(TableState::default().with_selected(Some(0))));
                }
            }
            Some(Over::Days(at)) => {
                if let Some(by) = steps(key) {
                    step(at, WEEK.len(), by);
                } else if let (true, Every::Days(days)) = (key == KeyCode::Char(' '), &mut self.plan.when.every) {
                    toggle(days, (1..).nth(at.selected().unwrap_or(0)).unwrap_or(1));
                } else if is_back(key) || key == KeyCode::Enter {
                    if matches!(&self.plan.when.every, Every::Days(days) if days.is_empty()) {
                        return Some("Tick at least one day.".into());
                    }
                    self.over = None;
                }
            }
            Some(Over::Machines(at)) => {
                let all = offered(machines, &self.had);
                if let Some(by) = steps(key) {
                    step(at, all.len(), by);
                } else if let (KeyCode::Char(' '), Some(machine)) = (key, at.selected().and_then(|at| all.get(at))) {
                    if let Some(has) = self.plan.machines.iter().position(|id| *id == machine.id) {
                        self.plan.machines.remove(has);
                    } else if let Some(why) = closed(machine) {
                        return Some(format!("{}: {why}.", clean(&machine.name)));
                    } else {
                        self.plan.machines.push(machine.id.clone());
                    }
                } else if is_back(key) || key == KeyCode::Enter {
                    self.over = None;
                }
            }
        }
        None
    }

    /// With what there's to say. An effect of nothing leaves it.
    pub fn key(&mut self, key: KeyCode, machines: &[Machine]) -> (Option<Effect>, Option<String>) {
        if self.over.is_some() {
            return (None, self.over_key(key, machines));
        }
        let fields = self.fields();
        self.at = self.at.min(fields.len() - 1);
        if let Some(by) = steps(key) {
            self.at = self.at.saturating_add_signed(by).min(fields.len() - 1);
        } else if is_back(key) {
            return (Some(Effect::None), None);
        } else if is_enter(key) {
            return (self.open(fields[self.at]), None);
        } else if key == KeyCode::Char('w') {
            return match self.done() {
                Ok(plan) => (Some(Effect::Schedule(Act::Save(Box::new(plan)))), None),
                Err(why) => (None, Some(why.into())),
            };
        }
        (None, None)
    }

    fn done(&self) -> Result<Plan, &'static str> {
        if matches!(&self.plan.script, Text::Is(script) if script.is_empty()) {
            return Err("Choose its script first.");
        }
        if self.plan.machines.is_empty() {
            return Err(if self.had.is_empty() { "Choose its machines first." } else { "No machine would have it: go back and remove it instead." });
        }
        let drop = self.had.iter().filter(|id| !self.plan.machines.contains(id)).cloned().collect();
        Ok(Plan { drop, ..self.plan.clone() })
    }

    pub fn draw(&mut self, frame: &mut Frame, area: Rect, machines: &[Machine]) {
        let [list, _, below] = Layout::vertical([Constraint::Min(0), Constraint::Length(1), Constraint::Length(2)]).areas(area);
        let about = |frame: &mut Frame, text: &str| frame.render_widget(Paragraph::new(Line::styled(text.to_owned(), DIM)).wrap(Wrap { trim: true }), below);
        let ticked = |is: bool, label: &str| (true, Row::new([format!("  [{}] {label}", if is { "x" } else { " " })]));
        let saved = match &self.saved {
            None => Some(Span::styled("  Looking for the ones you saved…", DIM)),
            Some(Err(why)) => Some(Span::styled(format!("  The ones you saved can't be read: {}", clean(why)), WARN)),
            Some(Ok(_)) => None,
        };
        let names: Vec<_> = self.all_saved().iter().map(|saved| clean(&saved.name)).collect();
        match &mut self.over {
            None => {}
            Some(Over::Type(field, typed)) => {
                let (title, hint) = match field {
                    Field::Script => ("What to run", "A command. For a longer script, save it on the dashboard's Scripts page or use `hawk schedule new`."),
                    Field::Day => ("On which day of the month", "From 1 to 31. In a shorter month, its last."),
                    Field::Time if matches!(self.plan.when.every, Every::Hours(_)) => ("At which minute", "Like :30. The hours are counted from midnight."),
                    Field::Time => ("At what time", "Like 03:00, by each machine's own clock."),
                    Field::Account => ("As whom", "user for whoever is signed in there, system, or an account's name."),
                    Field::Minutes => ("How many minutes it may take", "It's stopped after that."),
                    _ => ("What to call it", "Its runs are listed by that name."),
                };
                return typed.draw(frame, area, title, hint);
            }
            Some(Over::Scripts(at)) => {
                let mut rows = vec![head("What to run"), one("Type a command…")];
                rows.extend(names.iter().map(|name| one(name)));
                rows.extend(saved.map(|said| (false, Row::new([Line::from(said)]))));
                return draw_titled(frame, list, rows, &[Constraint::Fill(1)], at.selected().unwrap_or(0), &mut TableState::default());
            }
            Some(Over::Often(at)) => {
                let all = often(&self.plan.when.every);
                let rows = [head("How often")].into_iter().chain(all.iter().map(|(name, _)| one(name))).collect();
                draw_titled(frame, list, rows, &[Constraint::Fill(1)], at.selected().unwrap_or(0), &mut TableState::default());
                return;
            }
            Some(Over::Days(at)) => {
                let Every::Days(days) = &self.plan.when.every else { return };
                let rows = (1..).zip(WEEK).map(|(day, name)| ticked(days.contains(&day), name));
                let rows = [head("On which days")].into_iter().chain(rows).collect();
                return draw_titled(frame, list, rows, &[Constraint::Fill(1)], at.selected().unwrap_or(0), &mut TableState::default());
            }
            Some(Over::Machines(at)) => {
                let rows = offered(machines, &self.had).into_iter().map(|machine| {
                    let (stops, row) = ticked(self.plan.machines.contains(&machine.id), &clean(&machine.name));
                    (stops, if closed(machine).is_some() { row.style(DIM) } else { row })
                });
                let rows = [head("Which machines")].into_iter().chain(rows).collect();
                draw_titled(frame, list, rows, &[Constraint::Fill(1)], at.selected().unwrap_or(0), &mut TableState::default());
                return about(frame, "Those you may schedule scripts on. One has to be on to be given it, and runs it by itself from then on.");
            }
        }
        let title = if self.plan.id.is_some() { format!("Change {}", clean(&self.plan.name)) } else { "Run a script by itself".into() };
        let list = heading(frame, list, title);
        let rows = self.fields().into_iter().map(|field| (true, Row::new([field.label().to_owned(), self.value(field, machines)])));
        draw_titled(frame, list, rows.collect(), &[Constraint::Length(18), Constraint::Fill(1)], self.at, &mut TableState::default());
        about(frame, &format!("{}, by each machine's own clock. They keep it, and run it also while you're signed out.", self.plan.when.words()));
    }

    pub fn hints(&self) -> Line<'static> {
        match &self.over {
            None => hints(&[("Enter", "change"), ("w", "save"), ("Esc", "leave it")]),
            Some(Over::Type(..)) => hints(&[("Enter", "done"), ("Esc", "back")]),
            Some(Over::Scripts(_) | Over::Often(_)) => hints(&[("Enter", "choose"), ("Esc", "back")]),
            Some(Over::Days(_) | Over::Machines(_)) => hints(&[("Space", "tick"), ("Enter", "done")]),
        }
    }
}

fn toggle(days: &mut BTreeSet<i8>, day: i8) {
    if !days.remove(&day) {
        days.insert(day);
    }
}

#[cfg(test)]
mod tests {
    use hawk_client::fleet::Permissions;

    use super::*;
    use crate::machines::tests::machine;

    pub fn machines() -> Vec<Machine> {
        [("db", true), ("nas", false), ("web", true)]
            .map(|(name, online)| Machine {
                permissions: Permissions::read("scripts.run@user,scripts.schedule").unwrap(),
                scripts: vec!["shell".into()],
                ..machine(name, online)
            })
            .into()
    }

    fn types(form: &mut Form, machines: &[Machine], keys: &str) -> Vec<String> {
        let code = |key| match key {
            '>' => KeyCode::Enter,
            'v' => KeyCode::Down,
            '^' => KeyCode::Up,
            '<' => KeyCode::Backspace,
            key => KeyCode::Char(key),
        };
        keys.chars().filter_map(|key| form.key(code(key), machines).1).collect()
    }

    #[test]
    fn a_new_one_line_by_line() {
        let machines = machines();
        let mut form = Form::new(vec!["id-web".into(), "id-nas".into()], &machines);
        assert_eq!(types(&mut form, &machines, "w"), ["Choose its script first."]);
        assert_eq!(form.key(KeyCode::Enter, &machines), (Some(Effect::Saved), None));
        let saved = |name: &str| Saved { name: name.into(), language: Some("shell".into()), minutes: Some(5), account: Some("system".into()), script: "tar".into() };
        form.loaded(Ok(vec![saved("Archive"), saved("Backup")]));
        types(&mut form, &machines, "vv>");
        // Mondays and Thursdays, then a time, of which the first is none.
        types(&mut form, &machines, "vv>vv>vvv >");
        types(&mut form, &machines, "v><<<<<25:00>");
        assert!(matches!(&form.over, Some(Over::Type(_, typed)) if typed.why.is_some()));
        types(&mut form, &machines, "<<<<<07:30>");
        // The one that's off can't be added, and wasn't taken either.
        assert!(types(&mut form, &machines, "v> v >")[0].starts_with("nas: it's offline"));
        let (Some(Effect::Schedule(Act::Save(plan))), None) = form.key(KeyCode::Char('w'), &machines) else { panic!("not saved") };
        assert_eq!((plan.name.as_str(), plan.account.as_str(), plan.minutes), ("Backup", "system", 5));
        assert_eq!(plan.when.words(), "Mon, Thu at 07:30");
        assert_eq!((plan.machines.as_slice(), plan.script), (&["id-web".to_owned(), "id-db".into()][..], Text::Is("tar".into())));
    }

    #[test]
    fn changing_one_keeps_the_rest() {
        let machines = machines();
        let had = Plan { id: Some("a".into()), script: Text::From("id-db".into()), ..Plan::new("Backup".into(), String::new(), vec!["id-db".into(), "id-web".into()]) };
        let mut form = Form::change(had.clone());
        types(&mut form, &machines, "vvvv> >");
        let (Some(Effect::Schedule(Act::Save(plan))), None) = form.key(KeyCode::Char('w'), &machines) else { panic!("not saved") };
        assert_eq!(*plan, Plan { machines: vec!["id-web".into()], drop: vec!["id-db".into()], ..had });
        assert!(types(&mut form, &machines, ">vv >w")[0].contains("remove it instead"));
        // Every two hours has no day, but a minute.
        types(&mut form, &machines, "^^>vvvvv>");
        assert_eq!(form.plan.when.words(), "Every 2 hours, from 00:00");
        types(&mut form, &machines, "v><<<:45>");
        assert_eq!(form.plan.when.words(), "Every 2 hours, from 00:45");
        types(&mut form, &machines, "^>^^>");
        assert_eq!(form.plan.when.words(), "On day 1 of the month at 03:00");
    }

    #[test]
    fn it_draws_at_any_size() {
        let machines = machines();
        for keys in ["", ">", ">>", "vv>", "vv>vv>", "vvvv>", "vvvvv>", "vv>vvv>v>"] {
            for (width, height) in [(1, 1), (30, 4), (90, 20)] {
                let mut form = Form::new(vec!["id-web".into()], &machines);
                types(&mut form, &machines, keys);
                let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height)).unwrap();
                terminal.draw(|frame| form.draw(frame, frame.area(), &machines)).unwrap();
            }
        }
    }
}
