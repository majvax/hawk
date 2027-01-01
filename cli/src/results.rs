//! What many machines said, made short enough to read: the ones that failed
//! first, and machines that said the same thing as one entry.
//! dashboard/src/scripts/results.ts and app/lib/script_results.dart do the
//! same: change them together.

use std::collections::HashMap;
use std::sync::LazyLock;

use hawk_client::protocol::Machine;
use regex::{NoExpand, Regex};
use serde_json::{Value, json};

use crate::machines::clean;
use crate::times;

/// How it's going on one machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// It hasn't said yet that it has it.
    Sending,
    /// It never will run it.
    Refused,
    /// It's off, and the script waits for it on the relay.
    Left,
    Waiting,
    Running,
    /// By itself, well or not: the exit code says.
    Done,
    TimedOut,
    Stopped,
    /// It couldn't be started.
    Failed,
    /// The machine went down meanwhile.
    Interrupted,
}

impl Phase {
    /// As the machine calls it.
    pub fn named(state: &str) -> Option<Self> {
        Some(match state {
            "waiting" => Self::Waiting,
            "running" => Self::Running,
            "done" => Self::Done,
            "timed_out" => Self::TimedOut,
            "stopped" => Self::Stopped,
            "failed" => Self::Failed,
            "interrupted" => Self::Interrupted,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Sending => "sending",
            Self::Refused => "refused",
            Self::Left => "left",
            Self::Waiting => "waiting",
            Self::Running => "running",
            Self::Done => "done",
            Self::TimedOut => "timed_out",
            Self::Stopped => "stopped",
            Self::Failed => "failed",
            Self::Interrupted => "interrupted",
        }
    }

    pub fn is_going(self) -> bool {
        matches!(self, Self::Sending | Self::Waiting | Self::Running)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Bucket {
    Failed,
    Running,
    /// Its machine is off.
    Waiting,
    Done,
}

/// How one machine did.
#[derive(Debug, Clone)]
pub struct Outcome {
    pub id: String,
    pub machine: String,
    pub hostname: String,
    pub phase: Phase,
    /// Not reachable just now: the script goes on there regardless.
    pub away: bool,
    pub code: Option<i64>,
    pub message: Option<String>,
    /// Unix milliseconds.
    pub started: Option<i64>,
    pub ended: Option<i64>,
    /// How long it waits on the relay, in unix seconds.
    pub until: Option<i64>,
    pub output: Vec<u8>,
    /// The start of its output is gone.
    pub cut: bool,
}

impl Outcome {
    /// Of one that hasn't said anything yet.
    pub fn new(machine: &Machine, phase: Phase) -> Self {
        Self {
            id: machine.id.clone(),
            machine: machine.name.clone(),
            hostname: machine.hostname.clone(),
            phase,
            away: false,
            code: None,
            message: None,
            started: None,
            ended: None,
            until: None,
            output: Vec::new(),
            cut: false,
        }
    }

    pub fn refused(machine: &Machine, why: String) -> Self {
        Self { message: Some(why), ..Self::new(machine, Phase::Refused) }
    }

    pub fn bucket(&self) -> Bucket {
        match self.phase {
            phase if phase.is_going() => Bucket::Running,
            Phase::Left => Bucket::Waiting,
            Phase::Done if self.code == Some(0) => Bucket::Done,
            _ => Bucket::Failed,
        }
    }

    /// How it's going, in a few words.
    pub fn title(&self) -> String {
        match self.phase {
            Phase::Sending if self.away => "Out of reach".into(),
            Phase::Sending => "Sending".into(),
            Phase::Waiting => "Waiting for another script".into(),
            Phase::Running if self.away => "Running, out of reach".into(),
            Phase::Running => "Running".into(),
            Phase::Done if self.code == Some(0) => "Done".into(),
            Phase::Done => self.code.map_or_else(|| "Exit code unknown".into(), |code| format!("Exit code {code}")),
            Phase::TimedOut => "Out of time".into(),
            Phase::Stopped => "Stopped".into(),
            Phase::Failed => "Didn't start".into(),
            Phase::Interrupted => "Cut off by a restart".into(),
            Phase::Refused => "Not sent".into(),
            Phase::Left => format!("Waits for the machine until {}", times::shown(self.until.unwrap_or(0), crate::now())),
        }
    }

    pub fn text(&self) -> String {
        plain(&String::from_utf8_lossy(&self.output))
    }

    fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "machine": self.machine,
            "state": self.phase.name(),
            "code": self.code,
            "message": self.message,
            "started": self.started,
            "ended": self.ended,
            "until": self.until,
            "output": self.text(),
            "cut": self.cut,
        })
    }
}

pub fn to_json(results: &[Outcome]) -> Value {
    results.iter().map(Outcome::to_json).collect()
}

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("it's tested")
}

// Colours and cursor moves, which only mean something to a terminal.
static ESCAPES: LazyLock<Regex> =
    LazyLock::new(|| regex("\x1b(?:\\[[0-?]*[ -/]*[@-~]|\\][^\x07\x1b]*(?:\x07|\x1b\\\\)|[@-_])"));
static IDS: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?-u:\b)[0-9a-fA-F]{6,}(?:-[0-9a-fA-F]{4,})*(?-u:\b)"));
static NUMBERS: LazyLock<Regex> = LazyLock::new(|| regex(r"[0-9]+(?:[.,:][0-9]+)*"));
static SPACES: LazyLock<Regex> = LazyLock::new(|| regex(r"[ \t]+"));

/// As it would look on paper: a line that was drawn over and over (a progress
/// bar) as it was in the end.
pub fn plain(output: &str) -> String {
    let text = ESCAPES.replace_all(output, "");
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let (line, end) = line.strip_suffix('\n').map_or((line, ""), |line| (line, "\n"));
        let line = line.trim_end_matches('\r');
        let shown = line.rsplit('\r').next().unwrap_or(line);
        out.extend(shown.chars().filter(|one| *one == '\t' || !matches!(one, '\0'..='\x1f' | '\x7f')));
        out.push_str(end);
    }
    out
}

/// What's left once the machine's own name, and every number, time, address
/// and id, is taken for the same.
fn gist(result: &Outcome) -> String {
    let mut text = result.text();
    for name in [&result.hostname, &result.machine] {
        if name.chars().count() >= 2 {
            text = without_name(&text, name);
        }
    }
    let text = IDS.replace_all(&text, |found: &regex::Captures| {
        if found[0].contains(|one: char| one.is_ascii_digit()) { "#".to_owned() } else { found[0].to_owned() }
    });
    let text = NUMBERS.replace_all(&text, NoExpand("#"));
    SPACES.replace_all(&text, " ").trim().to_owned()
}

/// Not where it's part of a word.
fn without_name(text: &str, name: &str) -> String {
    let in_word = |one: Option<char>| one.is_some_and(|one| one.is_ascii_alphanumeric() || one == '_' || one == '-');
    let Ok(pattern) = Regex::new(&format!("(?i){}", regex::escape(name))) else { return text.to_owned() };
    pattern
        .replace_all(text, |found: &regex::Captures| {
            let all = found.get_match();
            let whole = !in_word(text[..all.start()].chars().next_back()) && !in_word(text[all.end()..].chars().next());
            if whole { "@".to_owned() } else { all.as_str().to_owned() }
        })
        .into_owned()
}

#[derive(Debug)]
pub struct Group<'a> {
    pub bucket: Bucket,
    pub title: String,
    pub results: Vec<&'a Outcome>,
}

pub fn grouped(results: &[Outcome]) -> Vec<Group<'_>> {
    let mut groups: HashMap<(Bucket, String, String), Group> = HashMap::new();
    for result in results {
        let (bucket, title) = (result.bucket(), result.title());
        // One that's still going says something else every moment.
        let said = match bucket {
            Bucket::Running | Bucket::Waiting => String::new(),
            _ => format!("{}\n{}", result.message.as_deref().unwrap_or_default(), gist(result)),
        };
        let group = groups.entry((bucket, title.clone(), said)).or_insert(Group { bucket, title, results: Vec::new() });
        group.results.push(result);
    }
    let mut groups: Vec<Group> = groups.into_values().collect();
    for group in &mut groups {
        group.results.sort_by_key(|result| result.machine.to_lowercase());
    }
    groups.sort_by(|a, b| {
        let size = b.results.len().cmp(&a.results.len());
        a.bucket.cmp(&b.bucket).then(size).then_with(|| a.results[0].machine.cmp(&b.results[0].machine))
    });
    groups
}

pub fn summary(results: &[Outcome]) -> String {
    let named = [(Bucket::Failed, "failed"), (Bucket::Running, "running"), (Bucket::Waiting, "waiting"), (Bucket::Done, "done")];
    let parts = named.iter().filter_map(|(bucket, name)| {
        let count = results.iter().filter(|result| result.bucket() == *bucket).count();
        (count > 0).then(|| format!("{count} {name}"))
    });
    parts.collect::<Vec<_>>().join(", ")
}

/// All of it, to read.
pub fn report(results: &[Outcome]) -> String {
    let mut out = String::new();
    for Group { title, results, .. } in grouped(results) {
        let first = results[0];
        let names: Vec<String> = results.iter().map(|result| clean(&result.machine)).collect();
        out += &format!("== {}: {title}\n", names.join(", "));
        if let Some(message) = &first.message {
            out += &format!("{}\n", clean(message));
        }
        let text = first.text();
        if results.iter().any(|result| result.text() != text) {
            out += &format!("(on {}; the others differ only in names and numbers)\n", names[0]);
        }
        if first.cut {
            out += "(the start of the output wasn't kept)\n";
        }
        let text = text.trim_end();
        if !text.is_empty() {
            out += &format!("{text}\n");
        } else if first.message.is_none() && first.phase != Phase::Left {
            out += "(no output)\n";
        }
        out.push('\n');
    }
    out
}

/// What to call a script that wasn't given a name: its first line that isn't
/// a comment.
pub fn name_of(script: &str) -> String {
    let is_comment = |line: &str| {
        let line = line.to_ascii_lowercase();
        let rem = line.strip_prefix("rem").is_some_and(|rest| !rest.starts_with(|one: char| one.is_ascii_alphanumeric() || one == '_'));
        rem || ["#", "::", "@echo off", "set -"].iter().any(|start| line.starts_with(start))
    };
    let line = script.lines().map(str::trim).find(|line| !line.is_empty() && !is_comment(line)).unwrap_or("Script");
    line.chars().take(60).collect()
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn result(machine: &str, output: &str, phase: Phase, code: Option<i64>) -> Outcome {
        Outcome {
            id: machine.into(),
            machine: machine.into(),
            hostname: machine.into(),
            phase,
            away: false,
            code,
            message: None,
            started: Some(1),
            ended: Some(2),
            until: None,
            output: output.into(),
            cut: false,
        }
    }

    fn done(machine: &str, output: &str) -> Outcome {
        result(machine, output, Phase::Done, Some(0))
    }

    #[test]
    fn the_same_output_is_one_entry_and_what_failed_goes_first() {
        let mut old = result("old", "", Phase::Refused, None);
        old.message = Some("too old".into());
        let results = [
            done("web-1", "Updated web-1 in 3.2s\n"),
            result("db", "tar: /srv: no space left on device\n", Phase::Done, Some(2)),
            done("web-2", "Updated web-2 in 14.75s\n"),
            result("nas", "still going 41%", Phase::Running, None),
            done("web-3", "Updated WEB-3 in 9s\n"),
            result("mail", "permission denied\n", Phase::Done, Some(2)),
            old,
        ];
        let groups: Vec<(String, Vec<&str>)> = grouped(&results)
            .into_iter()
            .map(|group| (group.title, group.results.iter().map(|result| result.machine.as_str()).collect()))
            .collect();
        let expected = [
            ("Exit code 2", vec!["db"]),
            ("Exit code 2", vec!["mail"]),
            ("Not sent", vec!["old"]),
            ("Running", vec!["nas"]),
            ("Done", vec!["web-1", "web-2", "web-3"]),
        ];
        assert_eq!(groups, expected.map(|(title, machines)| (title.to_owned(), machines)));
        assert_eq!(summary(&results), "3 failed, 1 running, 3 done");
        let report = report(&results);
        assert!(report.starts_with("== db: Exit code 2\ntar: /srv: no space left on device\n\n== mail"), "{report}");
        assert!(report.contains("== old: Not sent\ntoo old\n\n"), "{report}");
        let same = "== web-1, web-2, web-3: Done\n(on web-1; the others differ only in names and numbers)\nUpdated web-1 in 3.2s\n";
        assert!(report.contains(same), "{report}");
    }

    #[test]
    fn times_addresses_and_ids_dont_tell_two_apart_and_words_do() {
        let said = |output: &str| gist(&done("pc", output));
        assert_eq!(said("12:04:31 commit 9f1c2ab3 on 10.0.0.4"), said("08:59:02 commit 77aa01de on 192.168.1.20"));
        assert_ne!(said("3 packages updated"), said("3 packages failed"));
        assert_eq!(said("pcre is installed"), "pcre is installed");
        assert_eq!(said("a facade"), "a facade");
    }

    #[test]
    fn whats_meant_for_a_terminal_is_left_out() {
        assert_eq!(plain("\x1b[1;31merror\x1b[0m: no\r\n"), "error: no\n");
        assert_eq!(plain("10%\r50%\r100%\ndone"), "100%\ndone");
        assert_eq!(plain("\x1b]0;title\x07text\x07"), "text");
    }

    #[test]
    fn a_script_is_called_after_what_it_does() {
        assert_eq!(name_of("#!/bin/bash\n# updates\nset -e\n\n  apt upgrade -y\n"), "apt upgrade -y");
        assert_eq!(name_of("@echo off\r\nREM hello\r\nipconfig"), "ipconfig");
        assert_eq!(name_of("# nothing\n"), "Script");
    }
}
