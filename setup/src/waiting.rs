//! What's new in this PC's fleet and doesn't count yet, because it waits
//! first or has to be accepted here: the agent keeps it in access.json
//! (agent/windows/service/access.hpp), and reads what was accepted from
//! `accepted`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize)]
struct Notes {
    #[serde(default)]
    waiting: Vec<Change>,
}

#[derive(Debug, Deserialize)]
struct Change {
    number: u64,
    /// Since when it's here (unix seconds).
    seen: i64,
    by: String,
    people: BTreeMap<String, String>,
    settings: String,
    /// It was taken back since.
    #[serde(default)]
    gone: bool,
}

/// One of them, to show.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Waiting {
    pub number: u64,
    pub by: String,
    /// What it does, a line for each.
    pub lines: Vec<String>,
    /// The same as it was signed, for the window to put in words: who gets
    /// what, and the settings.
    pub people: BTreeMap<String, String>,
    pub settings: String,
    /// Seconds until it counts; None if it's for someone here to accept.
    pub left: Option<i64>,
}

/// By those notes, on a machine that has new access `accept`ed here, or waits
/// this many hours.
pub fn read(notes: &str, accept: bool, hours: i64, now: i64) -> Result<Vec<Waiting>, String> {
    let Notes { waiting } = serde_json::from_str(notes).map_err(|error| format!("access.json: {error}"))?;
    let given = |permissions: &str| match permissions.split(',').any(|one| one == "*@*") {
        true => "owns the fleet, and may do everything".to_owned(),
        false => format!("gets {}", permissions.replace(',', ", ")),
    };
    let shown = |Change { number, seen, by, people, settings, gone: _ }| {
        let lets_nobody_in = people.is_empty();
        let mut lines: Vec<String> =
            people.iter().map(|(person, permissions)| format!("{person} {}", given(permissions))).collect();
        if !settings.is_empty() {
            lines.push(format!("Turned on: {}", settings.replace('+', "").replace(',', ", ")));
        }
        let left = (lets_nobody_in || !accept).then(|| (seen + hours * 3600 - now).max(0));
        Waiting { number, by, lines, people, settings, left }
    };
    Ok(waiting.into_iter().filter(|change| !change.gone).map(shown).collect())
}

impl Waiting {
    pub fn when(&self) -> String {
        match self.left {
            Some(left) => format!("It counts in {} h {} min.", left / 3600, left % 3600 / 60),
            None => "It waits until it's accepted here.".to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_reads_what_the_agent_keeps() {
        let notes = r#"{"visits":{},"newest":4,"joined":true,"waiting":[
            {"number":3,"seen":1000,"by":"kim@example.com","people":{"ana@example.com":"files.get@user,screen.watch"},"settings":""},
            {"number":4,"seen":1000,"by":"lou@example.com","people":{"lou@example.com":"*,*@*"},"settings":""},
            {"number":4,"seen":1000,"by":"kim@example.com","people":{},"settings":"+audio.enabled=true","gone":true},
            {"number":5,"seen":1000,"by":"kim@example.com","people":{},"settings":"+files.enabled=true,+shell.enabled=true"}]}"#;
        let all = read(notes, true, 24, 1000 + 3660).unwrap();
        assert_eq!(all[0].lines, ["ana@example.com gets files.get@user, screen.watch"]);
        assert_eq!((all[0].number, all[0].when().as_str()), (3, "It waits until it's accepted here."));
        assert_eq!(all[1].lines, ["lou@example.com owns the fleet, and may do everything"]);
        assert_eq!(all[0].people["ana@example.com"], "files.get@user,screen.watch");
        assert_eq!(all[2].lines, ["Turned on: files.enabled=true, shell.enabled=true"]);
        assert_eq!(all[2].when(), "It counts in 22 h 59 min.");
        assert_eq!(read(notes, false, 24, i64::MAX / 2).unwrap()[0].left, Some(0));
        assert!(read("{}", true, 24, 0).unwrap().is_empty() && read("{", true, 24, 0).is_err());
    }
}
