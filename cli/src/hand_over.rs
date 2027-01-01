//! Whose a top fleet is: held out to somebody else, who takes it or not. Until
//! they do, nothing is different. As dashboard/src/pages/HandOver.tsx: change
//! them together.

use std::process::ExitCode;

use hawk_client::fleet::{Fleet, Offer};

use crate::fleet::{self, agreed, change, name, say};
use crate::form;
use crate::groups::{All, Ask, counted, listed, people_count, top_name};
use crate::link::Link;
use crate::machines::clean;
use crate::times;

/// None once it's over.
pub fn offer(fleet: &Fleet) -> Option<&Offer> {
    fleet.offer.as_ref().filter(|offer| crate::now() < offer.ends())
}

fn keeps(who: &str, stays: bool, until: &str) -> String {
    let stay = if who == "you" { "stay" } else { "stays" };
    if stays { format!("{who} {stay} as an administrator, until {until} otherwise") } else { format!("{who} can't reach it any more") }
}

pub fn until(offer: &Offer) -> String {
    times::shown(offer.ends(), crate::now())
}

/// What it comes to, before it's offered.
pub fn offering(fleet: &Fleet, stays: bool) -> Vec<String> {
    let machines = counted(fleet.machines.len(), "machine", "machines");
    vec![
        format!("Once they take it, they own {} with {machines}, and {}.", top_name(fleet), keeps("you", stays, "they say")),
        "Only they can give it back. Until then they see the whole list: its machines, its groups and who is in them.".into(),
    ]
}

/// Before it's taken over.
pub fn offered(fleet: &Fleet, offer: &Offer) -> Vec<String> {
    let mut people: std::collections::BTreeSet<_> = fleet.groups.values().flat_map(|group| group.people.keys()).collect();
    people.remove(&offer.to);
    let mut holds = vec![counted(fleet.machines.len(), "machine", "machines")];
    if fleet.fleets.len() > 1 {
        holds.push(format!("{} inside", counted(fleet.fleets.len() - 1, "fleet", "fleets")));
    }
    if !people.is_empty() {
        holds.push(format!("{} who {} access", people_count(people.len()), if people.len() == 1 { "has" } else { "have" }));
    }
    let owner = clean(&fleet.owner_address);
    vec![
        format!("{owner} offers you the fleet {}, with {}.", top_name(fleet), listed(&holds)),
        format!(
            "Take it over, and you own it: you may do everything in it, and its machines count as yours. Then {}.",
            keeps(&owner, offer.stays.is_some(), "you say")
        ),
        format!("Until {}. The others keep the access they have. Machines that wait with what's new let you in later.", until(offer)),
    ]
}

pub fn give(fleet: &Fleet, email: &str, stays: bool) -> Ask {
    Ask::Offer { fleet: fleet.id.clone(), email: email.into(), stays, trust: None }
}

pub fn take(fleet: &Fleet) -> Ask {
    Ask::TakeOver { fleet: fleet.id.clone(), trust: None }
}

/// Taken back, stopped, or turned down: whoever it is.
pub fn end(fleet: &Fleet) -> Ask {
    change(fleet, "end-offer", Vec::new(), format!("The offer is over: {} stays with {}.", top_name(fleet), clean(&fleet.owner_address)))
}

/// For `hawk fleets`.
pub fn notices(all: &All) -> Vec<String> {
    let one = |fleet: &Fleet| {
        let (offer, name) = (offer(fleet)?, top_name(fleet));
        Some(if offer.to == all.me {
            format!("{} offers you the fleet {name}: `hawk fleet take-over \"{name}\"` or `hawk fleet decline \"{name}\"`.", clean(&fleet.owner_address))
        } else {
            format!("{name} is offered to {}, who can take it over until {}.", clean(&offer.address), until(offer))
        })
    };
    all.lists.iter().filter_map(|list| one(&list.fleet)).collect()
}

fn top<'a>(all: &'a All, wanted: &str) -> Result<&'a Fleet, String> {
    let (fleet, id) = fleet::called(all, wanted)?;
    if id == fleet.id { Ok(fleet) } else { Err(format!("{} goes with the whole of {}", name(fleet, &id), top_name(fleet))) }
}

#[derive(clap::Args)]
pub struct Give {
    /// A top fleet of yours
    fleet: String,
    /// Their account's email
    #[arg(required_unless_present = "stop")]
    email: Option<String>,
    /// Stay as an administrator. Otherwise you keep nothing
    #[arg(long)]
    stay: bool,
    /// Take the offer back
    #[arg(long, conflicts_with_all = ["email", "stay"])]
    stop: bool,
    /// Without asking
    #[arg(long)]
    yes: bool,
}

pub async fn gives(link: &mut Link, all: &All, wanted: Give) -> Result<ExitCode, String> {
    let fleet = top(all, &wanted.fleet)?;
    let Some(email) = wanted.email else {
        offer(fleet).ok_or("it isn't offered to anyone")?;
        return say(link, end(fleet)).await;
    };
    let email = form::email(&email).map_err(|why| why.trim_end_matches('.').to_lowercase())?;
    if fleet.owner != all.me {
        return Err(format!("only its owner can: that's {}", clean(&fleet.owner_address)));
    }
    agreed(&offering(fleet, wanted.stay), &format!("Offer {} to {}?", top_name(fleet), clean(&email)), wanted.yes).await?;
    say(link, give(fleet, &email, wanted.stay)).await
}

fn mine<'a>(all: &'a All, wanted: &str) -> Result<(&'a Fleet, &'a Offer), String> {
    let fleet = top(all, wanted)?;
    let offer = offer(fleet).filter(|offer| offer.to == all.me);
    offer.map(|offer| (fleet, offer)).ok_or_else(|| format!("{} isn't offered to you", top_name(fleet)))
}

pub async fn takes(link: &mut Link, all: &All, wanted: &str, yes: bool) -> Result<ExitCode, String> {
    let (fleet, offer) = mine(all, wanted)?;
    agreed(&offered(fleet, offer), &format!("Take {} over?", top_name(fleet)), yes).await?;
    say(link, take(fleet)).await
}

pub async fn declines(link: &mut Link, all: &All, wanted: &str) -> Result<ExitCode, String> {
    say(link, end(mine(all, wanted)?.0)).await
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::groups::tests::company;

    /// Company, offered to Kim, who is in two of its groups.
    pub fn held_out() -> (All, [hawk_client::protocol::Machine; 2], String) {
        let (mut all, machines, kim) = company();
        let offer = Offer { to: kim.clone(), address: "kim@example.com".into(), stays: None, time: crate::now() };
        all.lists[0].fleet.offer = Some(offer);
        (all, machines, kim)
    }

    #[test]
    fn what_it_comes_to() {
        let (mut all, _, kim) = held_out();
        let fleet = &all.lists[0].fleet;
        assert!(offering(fleet, true)[0].ends_with("they own Company with 2 machines, and you stay as an administrator, until they say otherwise."));
        assert!(offering(fleet, false)[0].ends_with("and you can't reach it any more."));
        let text = offered(fleet, offer(fleet).unwrap()).join(" ");
        // Nobody else has access.
        assert!(text.starts_with("me@example.com offers you the fleet Company, with 2 machines and 1 fleet inside."), "{text}");
        assert!(text.contains("Then me@example.com can't reach it any more."), "{text}");
        assert!(notices(&all)[0].starts_with("Company is offered to kim@example.com"));
        assert!(mine(&all, "Company").is_err() && top(&all, "Paris").is_err());
        all.me = kim;
        assert!(notices(&all)[0].contains("hawk fleet take-over") && mine(&all, "company").is_ok());
        all.lists[0].fleet.offer.as_mut().unwrap().time = 0;
        assert!(notices(&all).is_empty() && mine(&all, "Company").is_err());
    }
}
