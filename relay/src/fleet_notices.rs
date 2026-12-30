//! Telling the people who could stop it that somebody was given more on a
//! fleet's machines. When a setting lets people do more, at once. When it's
//! people who are given something, once a machine says that it waits with it:
//! that's what the wait is for.
//!
//! They're told by the ways their alerts go, or else by email. Whoever made
//! the change is told too: it may not have been them.

use std::collections::BTreeSet;

use hawk_client::fleet::{Fleet, Kind, Place, Proposal, Settings};
use hawk_client::may;
use rusqlite::{Connection, params};
use time::OffsetDateTime;
use time::macros::format_description;
use tracing::error;

use crate::AppState;
use crate::auth;
use crate::db;
use crate::machine_alerts::{self, tidy};
use crate::protocol::WaitingChange;

/// What a machine may say it waits with at once.
const MOST_WAITING: usize = 100;

/// Something to tell, and whom: accounts, by id.
#[derive(Debug, PartialEq, Eq)]
pub struct Notice {
    machine: String,
    /// The machine's name, or the fleet's.
    name: String,
    text: String,
    to: BTreeSet<i64>,
}

/// Settings of a fleet, as people know them.
fn names(settings: &Settings) -> String {
    let name = |key: &str| match key {
        "shell.enabled" => "terminals".to_owned(),
        "shell.system" => "System".to_owned(),
        "scripts.enabled" => "scripts".to_owned(),
        "files.enabled" => "files".to_owned(),
        "displays.shareable" => "every display".to_owned(),
        key => key.to_owned(),
    };
    settings.iter().map(|(key, _)| name(key)).collect::<Vec<_>>().join(", ")
}

/// The accounts of those who may do any of this there, now.
fn who_may(conn: &Connection, fleet: &Fleet, place: &Place, any: &[&str]) -> rusqlite::Result<BTreeSet<i64>> {
    let now = auth::now();
    let may = |person: &&str| {
        let held = fleet.permissions(person, place, now);
        any.iter().any(|permission| held.has(permission))
    };
    let people: Vec<&str> = crate::fleets::people(fleet).into_iter().filter(may).collect();
    Ok(db::users_with_keys(conn, people)?.into_values().collect())
}

/// Marks a change as told; whether it wasn't yet.
fn tell_once(conn: &Connection, fleet: &str, number: u64) -> rusqlite::Result<bool> {
    let number = i64::try_from(number).unwrap_or(i64::MAX);
    let update = "UPDATE fleet_changes SET told = 1 WHERE fleet_id = ?1 AND number = ?2 AND told = 0";
    Ok(conn.execute(update, params![fleet, number])? > 0)
}

/// What to tell of the change that made `before` into `after`, by `by`: that a
/// fleet's settings let people do more.
pub fn loosened(conn: &Connection, before: &Fleet, after: &Fleet, by: &str) -> rusqlite::Result<Vec<Notice>> {
    let mut notices = Vec::new();
    for (id, fleet) in &after.fleets {
        let Some(was) = before.fleets.get(id) else { continue };
        let looser = fleet.settings.looser_than(&was.settings);
        if looser.is_empty() {
            continue;
        }
        tell_once(conn, &after.id, after.number)?;
        let within = |fleet: &str| after.upwards(fleet).any(|(above, _)| above == id);
        let machines = after.machines.values().filter(|machine| within(&machine.fleet)).count();
        let machines = if machines == 1 { "1 machine".to_owned() } else { format!("{machines} machines") };
        notices.push(Notice {
            machine: String::new(),
            name: fleet.name.clone(),
            text: format!("{by} turned on {} for {machines}. If that's wrong, turn it off in the fleet's settings.", names(&looser)),
            to: who_may(conn, after, &Place::Fleet(id.clone()), &[may::CONFIG_LOOSEN])?,
        });
    }
    Ok(notices)
}

/// What to tell of the change that made `fleet` what it is, if it proposes one:
/// whoever could agree to it can also stop it.
pub fn proposed(conn: &Connection, fleet: &Fleet, by: &str) -> rusqlite::Result<Option<Notice>> {
    let Some(proposal) = fleet.proposals.get(&fleet.number) else { return Ok(None) };
    let now = auth::now();
    let mut people = crate::fleets::people(fleet);
    people.retain(|person| *person == proposal.by || fleet.may_agree(fleet.number, person, now));
    let alone = match fleet.alone_from(fleet.number) {
        Some(from) => format!(", or once the owner goes ahead alone, from {}", at(from)),
        None => String::new(),
    };
    Ok(Some(Notice {
        machine: String::new(),
        name: fleet.fleets.get(&fleet.id).map(|top| top.name.clone()).unwrap_or_default(),
        text: format!(
            "{by} wants to {}. It counts once somebody else who may do it agrees{alone}. Agree or turn it down under Fleets.",
            what(conn, fleet, proposal)?
        ),
        to: db::users_with_keys(conn, people)?.into_values().collect(),
    }))
}

/// What to tell of the change that made `before` into `after`, if it's about
/// whose it is: whoever it's held out to, and those who could stop that, or
/// could have.
pub fn handed_over(conn: &Connection, before: &Fleet, after: &Fleet) -> rusqlite::Result<Vec<Notice>> {
    let top = Place::Fleet(after.id.clone());
    let name = crate::fleets::top_name(after);
    let notice = |text, to| Notice { machine: String::new(), name: name.to_owned(), text, to };
    let mut in_charge = who_may(conn, before, &top, &["*"])?;
    let (was, now) = (&before.owner_address, &after.owner_address);
    if before.owner != after.owner {
        in_charge.extend(who_may(conn, after, &top, &["*"])?);
        let text = format!("{now} owns the fleet {name} now, and {was} doesn't any more.");
        return Ok(vec![notice(text, in_charge)]);
    }
    let Some(offer) = after.offer.as_ref().filter(|offer| before.offer.as_ref() != Some(offer)) else { return Ok(Vec::new()) };
    let next: BTreeSet<i64> = db::users_with_keys(conn, [offer.to.as_str()])?.into_values().collect();
    in_charge.retain(|user| !next.contains(user));
    let machines = after.machines.len();
    let machines = if machines == 1 { "1 machine".to_owned() } else { format!("{machines} machines") };
    let ends = at(offer.ends());
    Ok(vec![
        notice(format!("{was} offers you the fleet {name}, with {machines}. Take it over under Fleets, until {ends}, or turn it down."), next),
        notice(
            format!(
                "{was} offered the fleet {name} to {}, who may be its owner once they take it. If that's wrong, stop \
                 it under Fleets.",
                offer.address
            ),
            in_charge,
        ),
    ])
}

/// "put ana@example.com in Paris IT".
fn what(conn: &Connection, fleet: &Fleet, proposal: &Proposal) -> rusqlite::Result<String> {
    let get = |name: &str| proposal.fields.get(name).map_or("", String::as_str);
    let fleet_name = |id: &str| fleet.fleets.get(id).map_or("a fleet", |fleet| &fleet.name);
    Ok(match proposal.kind.as_str() {
        "settings" => {
            let before = fleet.fleets.get(get("id")).map(|fleet| fleet.settings.clone()).unwrap_or_default();
            let looser = Settings::parse(get("settings")).unwrap_or_default().looser_than(&before);
            let name = fleet_name(get("id"));
            // What held them back may only be gone.
            if looser.is_empty() { format!("let people do more in {name}") } else { format!("turn on {} in {name}", names(&looser)) }
        }
        "move-machine" => {
            let machine = db::machine_name(conn, get("id"))?.unwrap_or_default();
            format!("move {machine} to {}, whose settings let people do more", fleet_name(get("into")))
        }
        "own" => {
            let name = match Place::parse(get("place")) {
                Some(Place::Machine(id)) => db::machine_name(conn, &id)?.unwrap_or_default(),
                Some(Place::Fleet(id)) => fleet_name(&id).to_owned(),
                None => String::new(),
            };
            format!("let more groups from above reach {name}")
        }
        "group" => format!("let the group {} do more", get("name")),
        "put" => {
            let group = fleet.groups.get(get("group")).map(|group| &group.kind);
            let name = if let Some(Kind::Group { name }) = group { name.as_str() } else { "a group" };
            format!("put {} in {name}", get("address"))
        }
        "offer" => format!("hand the fleet {} over to {}", fleet_name(&fleet.id), get("address")),
        "share" => format!("share {} with {}", db::machine_name(conn, get("machine"))?.unwrap_or_default(), get("address")),
        _ => "change which changes take a second person".to_owned(),
    })
}

fn at(time: i64) -> String {
    let format = format_description!("[day padding:none] [month repr:long], [hour]:[minute] UTC");
    OffsetDateTime::from_unix_timestamp(time).ok().and_then(|time| time.format(format).ok()).unwrap_or_default()
}

/// A machine says what it waits with, all of it each time.
pub async fn on_waiting(state: &AppState, machine_id: &str, connection: u64, waiting: Vec<WaitingChange>) {
    let tidied = waiting.into_iter().take(MOST_WAITING).map(|change| WaitingChange {
        by: tidy(&change.by),
        people: change.people.iter().take(MOST_WAITING).map(|person| tidy(person)).collect(),
        settings: tidy(&change.settings),
        ..change
    });
    let waiting: Vec<_> = tidied.collect();
    state.registry.set_waiting(machine_id, connection, waiting.clone());
    let (fleets, machine) = (state.fleets.clone(), machine_id.to_owned());
    let notices = state.db.call(move |conn| {
        let Some((id, name)) = db::machine_fleet(conn, &machine)? else { return Ok(Vec::new()) };
        let Some(fleet) = fleets.get(conn, &id)? else { return Ok(Vec::new()) };
        let mut notices = Vec::new();
        for change in &waiting {
            if tell_once(conn, &id, change.number)? {
                let place = Place::Machine(machine.clone());
                notices.push(Notice {
                    machine: machine.clone(),
                    name: name.clone(),
                    text: waits(change, &fleet.owner_address),
                    to: who_may(conn, &fleet, &place, &[may::PEOPLE, may::GROUPS, may::SHARE])?,
                });
            }
        }
        Ok(notices)
    });
    match notices.await {
        Ok(notices) => tell(state, notices).await,
        Err(error) => error!(%error, "relay: reading what a machine waits with failed"),
    }
}

fn waits(change: &WaitingChange, owner: &str) -> String {
    let WaitingChange { until, by, people, settings, .. } = change;
    let what = match people.as_slice() {
        // Whoever owns it already has everything.
        [one] if one == by && by == owner => "took the fleet over".to_owned(),
        [] => format!("turned on {}", Settings::parse(settings).map(|settings| names(&settings)).unwrap_or_default()),
        [one] => format!("gave {one} access, or more of it"),
        [first, more @ ..] => format!("gave {first} and {} others access, or more of it", more.len()),
    };
    let when = match until {
        Some(until) => format!("from {}", at(*until)),
        None => "once someone at the machine accepts it".to_owned(),
    };
    let undo = if people.contains(by) && by == owner { "" } else { " If that's wrong, take it back before." };
    format!("{by} {what}. It counts {when}.{undo}")
}

/// In the background: whoever made the change needn't wait for it.
pub async fn tell(state: &AppState, notices: Vec<Notice>) {
    for Notice { machine, name, text, to } in notices {
        for user in to {
            if let Err(error) = machine_alerts::tell_account(state, user, (&machine, &name), &text).await {
                error!(%error, "relay: telling about a fleet's change failed");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fleets::tests::Home;

    fn waiting(people: &[&str], until: Option<i64>) -> WaitingChange {
        let people = people.iter().map(|person| (*person).to_owned()).collect();
        WaitingChange { number: 3, until, by: "kim@example.com".into(), people, settings: "+shell.enabled=true".into() }
    }

    #[tokio::test]
    async fn those_who_could_stop_it_are_told_once() {
        let test = |conn: &Connection| {
            let home = Home::new(conn, &["m1", "m2"]);
            let fleet = || home.fleets.get(conn, "home").unwrap().unwrap();
            home.change(conn, "add-fleet", &[("id", "paris"), ("name", "Paris"), ("parent", "home")]);
            home.change(conn, "move-machine", &[("id", "m1"), ("into", "paris")]);
            home.share(conn, "m1", 2, "access.see,access.share", None);
            let before = fleet();
            home.change(conn, "settings", &[("id", "home"), ("settings", "+shell.enabled=true,files.enabled=false")]);
            let [ref notice] = loosened(conn, &before, &fleet(), "kim@example.com").unwrap()[..] else { panic!("one") };
            assert!(notice.text.starts_with("kim@example.com turned on terminals for 2 machines."), "{}", notice.text);
            assert_eq!((notice.name.as_str(), &notice.to), ("Home", &BTreeSet::from([1])), "Ana has no say in it");
            assert!(!tell_once(conn, "home", fleet().number).unwrap(), "a machine that waits with it says no more");
            // Stricter, or something else, is nobody's business.
            let before = fleet();
            home.change(conn, "settings", &[("id", "home"), ("settings", "+shell.enabled=true,stream.quality=low")]);
            assert_eq!(loosened(conn, &before, &fleet(), "kim@example.com").unwrap(), []);

            home.share(conn, "m1", 3, "screen.watch", None);
            let stops = who_may(conn, &fleet(), &Place::Machine("m1".into()), &[may::PEOPLE, may::SHARE]).unwrap();
            assert_eq!(stops, BTreeSet::from([1, 2]));
            assert!(tell_once(conn, "home", fleet().number).unwrap() && !tell_once(conn, "home", fleet().number).unwrap());
            assert!(!tell_once(conn, "home", 99).unwrap(), "there's no such change");
        };
        db::Db::open_in_memory().call(move |conn| Ok(test(conn))).await.unwrap();
    }

    #[test]
    fn it_says_who_and_when() {
        assert_eq!(
            waits(&waiting(&["ana@example.com"], Some(1_800_000_000)), "kim@example.com"),
            "kim@example.com gave ana@example.com access, or more of it. It counts from 15 January, 08:00 UTC. If that's \
             wrong, take it back before."
        );
        assert!(waits(&waiting(&["kim@example.com"], None), "kim@example.com").starts_with(
            "kim@example.com took the fleet over. It counts once someone at the machine accepts it."
        ));
        let some = waits(&waiting(&["ana@example.com", "sam@example.com", "tom@example.com"], None), "kim@example.com");
        assert!(some.contains("ana@example.com and 2 others access") && some.contains("once someone at the machine accepts it"));
        assert!(waits(&waiting(&[], None), "kim@example.com").starts_with("kim@example.com turned on terminals."));
    }
}
