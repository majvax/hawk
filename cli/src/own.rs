//! Own permissions only: whether groups that cover what a fleet or a machine is
//! in reach it too. Those that are ticked still do, and the owner always does.
//! As dashboard/src/pages/OwnPermissions.tsx: change them together.

use std::collections::BTreeSet;
use std::process::ExitCode;

use hawk_client::fleet::{Fleet, Group, Own, Place};
use hawk_client::may;
use hawk_client::protocol::Machine;
use ratatui::Frame;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::Line;
use ratatui::widgets::{Paragraph, Row, TableState, Wrap};

use crate::fleet::{self, change};
use crate::fleet_forms::Next;
use crate::form::{head, heading, is_back, is_enter};
use crate::groups::{self, Ask, Draft, can, holds, listed, may_make, name_of, named};
use crate::link::Link;
use crate::ui::{DIM, WARN, draw_titled, hints, steps};

/// A group that covers what a place is in.
struct Above<'a> {
    id: &'a str,
    group: &'a Group,
    /// The fleet it comes from, by its name.
    from: String,
    /// Keeping it out, or letting it in, is up to this person too.
    mine: bool,
}

fn fields(place: &Place, own: &Own) -> Vec<(&'static str, String)> {
    let kept: Vec<_> = own.iter().flatten().map(String::as_str).collect();
    vec![("place", place.to_string()), ("on", if own.is_some() { "1" } else { "0" }.into()), ("kept", kept.join(","))]
}

/// Those that reach it from above, or would, by name.
fn above<'a>(fleet: &'a Fleet, me: &str, place: &Place) -> Vec<Above<'a>> {
    let Some((own, above)) = fleet.own(place) else { return Vec::new() };
    let over = Place::Fleet(above.to_owned());
    let groups = fleet.groups.iter().filter(|(id, group)| {
        !name_of(group).is_empty() && !group.covers.contains(place) && fleet.reaches(id, &group.covers, &over)
    });
    let groups: Vec<_> = groups.collect();
    let now = own.clone().unwrap_or_else(|| groups.iter().map(|(id, _)| (*id).clone()).collect());
    let mut all: Vec<_> = groups
        .iter()
        .map(|(id, group)| {
            let mut other = now.clone();
            if !other.remove(*id) {
                other.insert((*id).clone());
            }
            let from = fleet.upwards(above).find(|(one, _)| group.covers.contains(&Place::Fleet((*one).to_owned())));
            Above {
                id,
                group,
                from: fleet::name(fleet, from.map_or(above, |(one, _)| one)),
                mine: can(may_make(fleet, me, "own", &fields(place, &Some(other)))),
            }
        })
        .collect();
    all.sort_by_key(|one| name_of(one.group).to_lowercase());
    all
}

pub fn may_change(fleet: &Fleet, me: &str, place: &Place) -> bool {
    fleet.own(place).is_some_and(|(_, above)| holds(fleet, me, &Place::Fleet(above.to_owned()), may::OWN))
}

/// Who won't reach it any more once that's saved, and who will.
fn said(fleet: &Fleet, me: &str, place: &Place, name: &str, own: &Own) -> Vec<String> {
    let after = fleet.with_own(place, own.clone());
    let (mut out, mut into) = (Vec::new(), Vec::new());
    for Above { id, group, .. } in above(fleet, me, place) {
        match (fleet.reaches(id, &group.covers, place), after.reaches(id, &group.covers, place)) {
            (true, false) => out.push(name_of(group)),
            (false, true) => into.push(name_of(group)),
            _ => {}
        }
    }
    let now = crate::now().max(fleet.time);
    let reached = |fleet: &Fleet| me == fleet.owner || fleet.permissions(me, place, now).iter().next().is_some();
    let neither = if reached(fleet) && !reached(&after) { ", and neither will you" } else { "" };
    let mut all = Vec::new();
    if !out.is_empty() {
        all.push(format!("{} won't reach {name} any more{neither}.", listed(&out)));
    }
    if !into.is_empty() {
        all.push(format!("{} will reach {name}.", listed(&into)));
    }
    if all.is_empty() {
        all.push("The same people reach it.".into());
    }
    if own.is_some() && fleet.own(place).is_some_and(|(before, _)| before.is_none()) {
        all.push("Groups made later for what it's in won't reach it.".into());
    }
    all
}

fn save(fleet: &Fleet, place: &Place, name: &str, own: &Own) -> Ask {
    let done = if own.is_some() { "has only permissions of its own now" } else { "is reached from above again" };
    change(fleet, "own", fields(place, own), format!("{name} {done}."))
}

/// For `hawk fleet show` and the list: none where there's nothing to say.
pub fn text(fleet: &Fleet, place: &Place) -> Option<String> {
    let (own, _) = fleet.own(place)?;
    let kept: Vec<_> = own.as_ref()?.iter().filter_map(|id| fleet.groups.get(id)).map(name_of).collect();
    Some(if kept.is_empty() { "only its own".into() } else { format!("its own, and {}", listed(&kept)) })
}

#[derive(clap::Args)]
pub struct Wanted {
    /// A fleet inside another, or a machine
    name: String,
    /// This group from above still reaches it
    #[arg(long, value_name = "GROUP")]
    keep: Vec<String>,
    /// Let all groups from above reach it again
    #[arg(long, conflicts_with = "keep")]
    off: bool,
    /// Without asking
    #[arg(long)]
    pub yes: bool,
}

/// What's asked for, and what to say of it first.
fn read(all: &groups::All, machines: &[Machine], wanted: &Wanted) -> Result<(Ask, Vec<String>, String), String> {
    let found = named(all, &wanted.name, machines);
    let (fleet, place) = match &found[..] {
        [(fleet, place, _)] => (*fleet, place),
        [] => return Err(format!("there's no fleet or machine called {}", wanted.name)),
        _ => {
            let list: String = found.iter().map(|(.., whole)| format!("\n  {whole}")).collect();
            return Err(format!("several are called {}. Say which by its whole name:{list}", wanted.name));
        }
    };
    let name = groups::place_name(fleet, place, machines);
    let (before, _) = fleet.own(place).ok_or_else(|| format!("nothing is above {name}"))?;
    if !may_change(fleet, &all.me, place) {
        return Err("you can't: that takes \"Own permissions only\" on the fleet above it".into());
    }
    let above = above(fleet, &all.me, place);
    let mut text = Vec::new();
    let own = if wanted.off {
        None
    } else {
        let mut kept = BTreeSet::new();
        for group in &wanted.keep {
            let one = above.iter().find(|one| name_of(one.group).to_lowercase() == group.trim().to_lowercase());
            let one = one.ok_or_else(|| {
                let names: Vec<_> = above.iter().map(|one| name_of(one.group)).collect();
                format!("no group from above is called {group}. Those are: {}", if names.is_empty() { "none".into() } else { listed(&names) })
            })?;
            kept.insert(one.id.to_owned());
        }
        // Whoever can't keep one out leaves it as it is.
        let fixed = |one: &&Above| !one.mine && fleet.reaches(one.id, &one.group.covers, place) && !kept.contains(one.id);
        let fixed: Vec<_> = above.iter().filter(fixed).collect();
        if !fixed.is_empty() {
            let names: Vec<_> = fixed.iter().map(|one| name_of(one.group)).collect();
            text.push(format!("{} still can: that's up to those who have all it gives, where it's from.", listed(&names)));
        }
        kept.extend(fixed.iter().map(|one| one.id.to_owned()));
        Some(kept)
    };
    if *before == own {
        return Err("that's how it is already".into());
    }
    if !can(may_make(fleet, &all.me, "own", &fields(place, &own))) {
        return Err("you can't: that's up to those who have all that these groups give, where they're from".into());
    }
    text.extend(said(fleet, &all.me, place, &name, &own));
    let question = format!("Save this for {name}?");
    Ok((save(fleet, place, &name, &own), text, question))
}

/// `hawk fleet own-only`.
pub async fn run(link: &mut Link, all: &groups::All, wanted: &Wanted) -> Result<ExitCode, String> {
    let (ask, text, question) = read(all, &link.machines, wanted)?;
    fleet::agreed(&text, &question, wanted.yes).await?;
    fleet::say(link, ask).await
}

pub struct OwnForm {
    /// Its top one.
    pub fleet: String,
    place: Place,
    /// None while it's as it was.
    draft: Option<Own>,
    at: usize,
    scroll: TableState,
    pub sent: bool,
}

impl OwnForm {
    pub fn new(fleet: &Fleet, place: Place) -> Self {
        Self { fleet: fleet.id.clone(), place, draft: None, at: 0, scroll: TableState::default(), sent: false }
    }

    fn own(&self, fleet: &Fleet) -> Own {
        self.draft.clone().unwrap_or_else(|| fleet.own(&self.place).and_then(|(own, _)| own.clone()))
    }

    fn is_changed(&self, fleet: &Fleet) -> bool {
        fleet.own(&self.place).is_some_and(|(before, _)| *before != self.own(fleet))
    }

    pub fn press(&mut self, key: KeyCode, fleet: &Fleet, me: &str, machines: &[Machine]) -> Next {
        let (above, own) = (above(fleet, me, &self.place), self.own(fleet));
        if let Some(by) = steps(key) {
            let last = if own.is_some() { above.len() } else { 0 };
            self.at = self.at.saturating_add_signed(by).min(last);
        } else if is_back(key) {
            if !self.is_changed(fleet) {
                return Next::Close;
            }
            (self.draft, self.at) = (None, 0);
        } else if key == KeyCode::Char('w') && !self.sent {
            if !self.is_changed(fleet) {
                return Next::Say("Nothing is changed.".into());
            }
            if !can(may_make(fleet, me, "own", &fields(&self.place, &own))) {
                return Next::Say("That's up to those who have all that these groups give, where they're from.".into());
            }
            self.sent = true;
            let name = groups::place_name(fleet, &self.place, machines);
            return Next::Do(save(fleet, &self.place, &name, &own));
        } else if is_enter(key) && !self.sent {
            if !may_change(fleet, me, &self.place) {
                return Next::Say("Changing it takes \"Own permissions only\" on the fleet above it.".into());
            }
            self.draft = Some(match (self.at.checked_sub(1), own) {
                (None, Some(_)) => None,
                // At first it keeps those they can't keep out, and what they
                // reach it by themselves.
                (None, None) => {
                    let kept = above.iter().filter(|one| !one.mine || one.group.people.contains_key(me));
                    let before = fleet.own(&self.place).and_then(|(own, _)| own.clone());
                    Some(before.unwrap_or_else(|| kept.map(|one| one.id.to_owned()).collect()))
                }
                (Some(at), own) => {
                    let Some(one) = above.get(at) else { return Next::Stay };
                    if !one.mine {
                        return Next::Say("That's up to those who may say so where the group is from, and have all that it gives.".into());
                    }
                    let mut kept = own.unwrap_or_default();
                    if !kept.remove(one.id) {
                        kept.insert(one.id.to_owned());
                    }
                    Some(kept)
                }
            });
        }
        Next::Stay
    }

    pub fn draw(&mut self, frame: &mut Frame, area: Rect, fleet: &Fleet, me: &str, machines: &[Machine]) {
        let [list, _, below] = Layout::vertical([Constraint::Min(0), Constraint::Length(1), Constraint::Length(4)]).areas(area);
        let name = groups::place_name(fleet, &self.place, machines);
        let list = heading(frame, list, format!("Who reaches {name} from above"));
        let (own, above) = (self.own(fleet), above(fleet, me, &self.place));
        let tick = |on: bool| if on { "x" } else { " " };
        let style = |mine: bool| if mine { Style::new() } else { DIM };
        let first = Row::new([format!("  [{}] Own permissions only", tick(own.is_some()))]).style(style(may_change(fleet, me, &self.place)));
        let mut rows = vec![(true, first)];
        if let Some(kept) = &own {
            rows.extend([(false, Row::new([""])), head("These still reach it")]);
            if above.is_empty() {
                rows.push((false, Row::new(["  No group covers what it's in."]).style(DIM)));
            }
            rows.extend(above.iter().map(|one| {
                let what = format!("{}: {}", one.from, groups::may_text(&Draft::of(one.group)));
                let cells = [Line::raw(format!("  [{}] {}", tick(kept.contains(one.id)), name_of(one.group))), Line::styled(what, DIM)];
                (true, Row::new(cells).style(style(one.mine)))
            }));
        }
        draw_titled(frame, list, rows, &[Constraint::Fill(1), Constraint::Fill(1)], self.at, &mut self.scroll);
        let mut about = Vec::new();
        if self.is_changed(fleet) {
            about.extend(said(fleet, me, &self.place, &name, &own).into_iter().map(Line::raw));
            about.extend(crate::fleets::verdict(fleet, me, "own", &fields(&self.place, &own)).map(|why| Line::styled(why, WARN)));
        } else {
            let text = "With it, groups that cover what this is in don't reach it, nor do those made later. The fleet's owner always does, and its settings still come from above.";
            about.push(Line::styled(text, DIM));
        }
        frame.render_widget(Paragraph::new(about).wrap(Wrap { trim: true }), below);
    }

    pub fn hints(&self, fleet: Option<&Fleet>) -> Line<'static> {
        if fleet.is_some_and(|fleet| self.is_changed(fleet)) {
            hints(&[("Space", "tick"), ("w", "save"), ("Esc", "drop changes")])
        } else {
            hints(&[("Space", "tick"), ("Esc", "back")])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::groups::tests::company;

    fn wanted(name: &str, keep: &[&str], off: bool) -> Wanted {
        Wanted { name: name.into(), keep: keep.iter().map(|one| (*one).to_owned()).collect(), off, yes: true }
    }

    #[test]
    fn who_reaches_it_from_above() {
        let (all, _, kim) = company();
        let fleet = &all.lists[0].fleet;
        let laptop = Place::Machine("id-laptop".into());
        let names: Vec<_> = above(fleet, &all.me, &laptop).iter().map(|one| (name_of(one.group), one.from.clone(), one.mine)).collect();
        assert_eq!(names, [("IT".into(), "Company".into(), true), ("Technicians".into(), "Paris".into(), true)]);
        assert_eq!(text(fleet, &laptop).as_deref(), Some("its own, and Technicians"));
        assert_eq!(text(fleet, &Place::Machine("id-PC".into())), None);
        assert!(!may_change(fleet, &kim, &laptop) && !may_change(fleet, &all.me, &Place::Fleet("top".into())));
        // Without a say above, nobody is theirs to keep out.
        assert!(above(fleet, &kim, &laptop).iter().all(|one| !one.mine));
    }

    #[test]
    fn as_a_command() {
        let (all, machines, _) = company();
        let said = |name: &str, keep: &[&str], off| read(&all, &machines, &wanted(name, keep, off)).map(|(ask, text, _)| (ask, text.join(" ")));
        let (ask, text) = said("Paris", &[], false).unwrap();
        assert!(text.starts_with("IT won't reach Paris any more. Groups made later"), "{text}");
        let Ask::Change { kind: "own", fields, .. } = ask else { panic!("{ask:?}") };
        assert_eq!(fields, [("place", "fleet:paris".into()), ("on", "1".into()), ("kept", String::new())]);
        assert!(said("Paris", &["it"], false).unwrap().1.starts_with("The same people reach it."));
        assert!(said("laptop", &[], true).unwrap().1.starts_with("IT will reach laptop."));
        assert!(said("laptop", &["IT", "Technicians"], false).unwrap().1.starts_with("IT will reach laptop."));
        assert!(said("laptop", &["technicians"], false).unwrap_err().contains("already"));
        assert!(said("laptop", &["Nobody"], false).unwrap_err().contains("Those are: IT and Technicians"));
        assert!(said("Company", &[], false).unwrap_err().contains("nothing is above"));
        assert!(said("Lyon", &[], false).unwrap_err().contains("no fleet or machine"));
    }

    #[test]
    fn as_a_form() {
        use KeyCode::{Char, Down, Esc};
        let (all, machines, kim) = company();
        let fleet = &all.lists[0].fleet;
        let mut form = OwnForm::new(fleet, Place::Fleet("paris".into()));
        let drawn = |form: &mut OwnForm, me: &str| {
            let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(90, 16)).unwrap();
            terminal.draw(|frame| form.draw(frame, frame.area(), fleet, me, &machines)).unwrap();
            terminal.backend().to_string()
        };
        assert!(drawn(&mut form, &all.me).contains("[ ] Own permissions only"));
        assert!(matches!(form.press(Char(' '), fleet, &kim, &machines), Next::Say(_)));
        assert!(matches!(form.press(Char('w'), fleet, &all.me, &machines), Next::Say(_)));
        form.press(Char(' '), fleet, &all.me, &machines);
        let text = drawn(&mut form, &all.me);
        assert!(text.contains("[x] Own") && text.contains("[ ] IT") && text.contains("IT won't reach Paris any more."), "{text}");
        assert!(!text.contains("Technicians"), "it covers Paris itself: {text}");
        for key in [Down, Char(' ')] {
            form.press(key, fleet, &all.me, &machines);
        }
        assert!(drawn(&mut form, &all.me).contains("[x] IT"));
        form.press(Char(' '), fleet, &all.me, &machines);
        // Esc drops it first.
        form.press(Esc, fleet, &all.me, &machines);
        assert!(!form.is_changed(fleet) && matches!(form.press(Esc, fleet, &all.me, &machines), Next::Close));
        form.press(Char(' '), fleet, &all.me, &machines);
        assert!(matches!(form.press(Char('w'), fleet, &all.me, &machines), Next::Do(Ask::Change { kind: "own", .. })));
        assert!(matches!(form.press(Char('w'), fleet, &all.me, &machines), Next::Stay));
    }
}
