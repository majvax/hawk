//! The pages for running a relay: what can be asked of it, how the answers
//! read, and [`screen`], all of it on one screen. `hawk-relay` asks the relay
//! beside it over a socket, and `hawk` one that's far away over its API, as an
//! account that may. Each only says how it asks ([`screen::Relay`]), so a page
//! is the same in both.

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use time::OffsetDateTime;

use crate::relay_settings::Kind;

pub mod screen;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "command", rename_all = "snake_case")]
pub enum Request {
    Status,
    Users,
    Machines,
    Activity,
    Invite,
    /// The links nobody has used yet.
    Invites,
    Revoke { id: i64 },
    /// Those who wait to be approved.
    Asking,
    Answer { email: String, approve: bool },
    SetDisabled { email: String, disabled: bool },
    ResetTwoFactor { email: String },
    /// Lifts its limits on where it can be used from.
    ClearNetworks { email: String },
    /// What an account can take up.
    Limits { email: String },
    /// None for what everyone may.
    Limit { email: String, limit: String, value: Option<String> },
    Groups,
    SetMember { email: String, group: String, member: bool },
    Settings,
    /// None for what it is until somebody changes it.
    Set { setting: String, value: Option<String> },
    Backup,
}

// ---- what `--json` prints ------------------------------------------------

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub version: String,
    pub protocol: u32,
    pub started_at: i64,
    pub address: String,
    /// None when the relay serves plain HTTP, for a proxy in front.
    pub tls: Option<Tls>,
    pub users: usize,
    pub disabled_users: usize,
    pub pending_invites: usize,
    pub asking: usize,
    pub machines: usize,
    pub machines_online: usize,
    pub dashboards: usize,
    pub views: usize,
    pub database_bytes: i64,
    /// None when they're off.
    pub backups: Option<Backups>,
    pub mail: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tls {
    pub pin: String,
    /// None when the certificate's dates can't be read, or it's the
    /// self-signed one of a relay still waiting for its first.
    pub expires_at: Option<i64>,
    /// The relay gets its certificate itself.
    #[serde(default)]
    pub automatic: bool,
    /// Why there's no (new) certificate, and when it's tried again.
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub next_try: Option<i64>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Backups {
    pub dir: String,
    pub every_hours: u64,
    pub keep: usize,
    pub last_at: Option<i64>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserLine {
    pub email: String,
    /// Of those who run the relay.
    pub groups: Vec<String>,
    pub disabled: bool,
    pub two_factor: bool,
    pub limited_networks: bool,
    /// Limits of its own on what it can take up.
    pub own_limits: bool,
    pub created_at: i64,
    /// None when whoever asks may not know.
    pub machines: Option<usize>,
    /// None when the settings don't show which are online.
    pub machines_online: Option<usize>,
    /// It may do more than whoever asks: only they can do something to it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub above: bool,
}

/// Of those who run the relay.
#[derive(Debug, Serialize, Deserialize)]
pub struct GroupLine {
    pub name: String,
    /// `*` for everything.
    pub permissions: Vec<String>,
    pub people: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityLine {
    pub at: i64,
    pub kind: String,
    /// The account that did it. None for an unknown one, or the terminal.
    pub who: Option<String>,
    pub from_terminal: bool,
    /// The account it was done to, when that's another.
    pub about: Option<String>,
    pub machine: Option<String>,
    pub ip: Option<String>,
    pub reason: Option<String>,
    /// What it's called: the setting, the group, the machine's new name.
    pub name: Option<String>,
    /// What that setting is now.
    pub value: Option<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Activity {
    /// Newest first.
    pub events: Vec<ActivityLine>,
    /// Whether what's done on machines is in there.
    pub machines: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Invite {
    pub url: String,
    pub expires_at: i64,
}

/// One nobody has used yet. Its link isn't shown again.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenInvite {
    pub id: i64,
    pub created_at: i64,
    pub expires_at: i64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Written {
    pub path: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MachineLine {
    pub name: String,
    pub owner: String,
    pub online: bool,
    /// None if it's online now, or never was.
    pub last_seen_at: Option<i64>,
    /// Its release, while it's online.
    pub version: Option<String>,
    /// None when what's done on machines isn't shown.
    pub viewers: Option<usize>,
}

/// Somebody who asked to join.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AskingView {
    pub id: i64,
    pub email: String,
    /// What they say about themselves.
    pub note: Option<String>,
    pub asked_at: i64,
    /// Their address is, or doesn't have to be.
    pub confirmed: bool,
}

/// One of the relay's settings, or an account's limit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingView {
    pub id: String,
    pub part: String,
    pub label: String,
    pub hint: String,
    pub kind: Kind,
    pub value: String,
    /// For people.
    pub shown: String,
    /// What it is until somebody changes it, for people.
    pub start: String,
    pub changed: bool,
    /// Whether whoever asked may change it.
    pub may: bool,
}

/// Less than this left and the screen shows the certificate as a problem:
/// certbot renews at 30 days.
pub const CERTIFICATE_SOON: i64 = 14 * 86400;
// ---- for people ----------------------------------------------------------

/// Without control characters, or those that turn text around: root's
/// terminal shouldn't act on what someone called their machine, nor show it as
/// something else.
pub fn printable(text: &str) -> String {
    let turns = |character| matches!(character, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    text.chars().filter(|character| !character.is_control() && !turns(*character)).collect()
}

/// An answer with every text in it printable, on one line each.
pub fn clean(value: Value) -> Value {
    match value {
        Value::String(text) => Value::String(printable(&text)),
        Value::Array(items) => Value::Array(items.into_iter().map(clean).collect()),
        Value::Object(fields) => fields.into_iter().map(|(name, field)| (name, clean(field))).collect(),
        other => other,
    }
}

/// `program` is what they'd type to change a setting: `hawk-relay`.
pub fn describe(request: &Request, value: Value, now: i64, program: &str) -> serde_json::Result<String> {
    use serde_json::from_value;
    Ok(match request {
        Request::Status => describe_status(&from_value(value)?, now),
        Request::Users => describe_users(&from_value::<Vec<UserLine>>(value)?),
        Request::Machines => describe_machines(from_value::<Option<Vec<MachineLine>>>(value)?.as_deref(), now, program),
        Request::Activity => describe_activity(&from_value(value)?, program),
        Request::Invite => {
            let invite: Invite = from_value(value)?;
            format!("{}\nFor one new account, until {}.", invite.url, day(invite.expires_at))
        }
        Request::Invites => describe_invites(&from_value::<Vec<OpenInvite>>(value)?, now),
        Request::Revoke { .. } => "That invite link doesn't work any more".to_owned(),
        Request::Asking => describe_asking(&from_value::<Vec<AskingView>>(value)?, now),
        Request::Answer { email, approve: true } => format!("{email} can sign in now"),
        Request::Answer { email, approve: false } => format!("{email} was refused, and what they entered is deleted"),
        Request::SetDisabled { email, disabled: true } => format!("{email} is signed out and can't sign in"),
        Request::SetDisabled { email, disabled: false } => format!("{email} can sign in again"),
        Request::Limits { .. } => describe_limits(&from_value::<Vec<SettingView>>(value)?),
        Request::Limit { email, .. } => {
            let now: SettingView = from_value(value)?;
            format!("{} for {email}: {}{}", now.label, now.shown, if now.changed { "" } else { ", as everyone's" })
        }
        Request::ResetTwoFactor { email } => {
            format!("{email} has no second factor any more, and is signed out: their password is enough to sign in")
        }
        Request::ClearNetworks { email } => format!("{email} can be used from anywhere again"),
        Request::Groups => describe_groups(&from_value::<Vec<GroupLine>>(value)?),
        Request::SetMember { email, group, member: true } => format!("{email} is in {group}"),
        Request::SetMember { email, group, member: false } => format!("{email} is no longer in {group}"),
        Request::Settings => describe_settings(&from_value::<Vec<SettingView>>(value)?),
        Request::Set { .. } => {
            let now: SettingView = from_value(value)?;
            format!("{}: {}", now.label, now.shown)
        }
        Request::Backup => from_value::<Written>(value)?.path,
    })
}

/// `2026-12-23`, in UTC.
pub fn day(at: i64) -> String {
    OffsetDateTime::from_unix_timestamp(at).map_or_else(|_| "?".to_owned(), |at| at.date().to_string())
}

/// `2026-12-23 14:05`, in UTC.
pub fn minute(at: i64) -> String {
    let clock = OffsetDateTime::from_unix_timestamp(at).map_or((0, 0), |at| (at.hour(), at.minute()));
    format!("{} {:02}:{:02}", day(at), clock.0, clock.1)
}

/// `3 days`, `1 hour`, `5 minutes`.
pub fn span(seconds: i64) -> String {
    if seconds < 60 {
        return "under a minute".to_owned();
    }
    let (count, unit) = match seconds {
        seconds if seconds >= 2 * 86400 => (seconds / 86400, "day"),
        seconds if seconds >= 3600 => (seconds / 3600, "hour"),
        seconds => (seconds / 60, "minute"),
    };
    format!("{count} {unit}{}", if count == 1 { "" } else { "s" })
}

pub fn size(bytes: i64) -> String {
    let mut whole = bytes.max(0);
    let mut units = ["B", "KB", "MB", "GB", "TB"].into_iter();
    let mut unit = units.next().unwrap_or_default();
    while whole >= 1024 {
        let Some(next) = units.next() else { break };
        whole /= 1024;
        unit = next;
    }
    format!("{whole} {unit}")
}

/// The status as named lines, for the command and for the screen.
pub fn status_lines(status: &Status, now: i64) -> Vec<(&'static str, String)> {
    let mut certificate = match &status.tls {
        None => "none: plain HTTP, for a proxy in front".to_owned(),
        Some(Tls { expires_at: None, automatic: true, .. }) => "self-signed, until there's one".to_owned(),
        Some(Tls { expires_at: None, .. }) => "in use".to_owned(),
        Some(Tls { expires_at: Some(at), .. }) if *at <= now => format!("EXPIRED on {}", day(*at)),
        Some(Tls { expires_at: Some(at), .. }) => format!("until {} ({} left)", day(*at), span(at - now)),
    };
    if let Some(Tls { error: Some(error), next_try, .. }) = &status.tls {
        certificate += &format!(". {}", printable(error));
        if let Some(at) = next_try {
            certificate += &format!(". Trying again in {}", span((at - now).max(0)));
        }
    }
    let backups = match &status.backups {
        None => "off (set HAWK_BACKUP_DIR)".to_owned(),
        Some(backups) => {
            let last = match backups.last_at {
                Some(at) => format!("last {} ago", span(now - at)),
                None => "none yet".to_owned(),
            };
            format!("{last}, every {} h, {} kept in {}", backups.every_hours, backups.keep, backups.dir)
        }
    };
    let mut users = status.users.to_string();
    if status.disabled_users > 0 {
        let _ = write!(users, ", {} disabled", status.disabled_users);
    }
    if status.pending_invites > 0 {
        let _ = write!(users, ", {} open invite{}", status.pending_invites, if status.pending_invites == 1 { "" } else { "s" });
    }
    if status.asking > 0 {
        let _ = write!(users, ", {} asking to join", status.asking);
    }
    let mut lines = vec![
        ("Relay", format!("{} (protocol {}), up {}", status.version, status.protocol, span(now - status.started_at))),
        ("Address", status.address.clone()),
        ("Certificate", certificate),
    ];
    if let Some(tls) = &status.tls {
        lines.push(("Pin", tls.pin.clone()));
    }
    lines.extend([
        ("Users", users),
        ("Machines", format!("{} online of {}", status.machines_online, status.machines)),
        ("Dashboards", format!("{} open, {} watching a machine", status.dashboards, status.views)),
        ("Database", size(status.database_bytes)),
        ("Backups", backups),
        ("Mail", if status.mail { "on" } else { "off" }.to_owned()),
    ]);
    lines
}

pub fn describe_status(status: &Status, now: i64) -> String {
    let lines = status_lines(status, now).into_iter().map(|(name, value)| format!("{name:<12} {value}"));
    lines.collect::<Vec<_>>().join("\n")
}

/// Why something isn't there, and what shows it.
pub fn machines_hidden(program: &str) -> String {
    format!("The settings don't show machines to those who run this relay. To see them:\n{program} set operators.machines on")
}

pub fn actions_hidden(program: &str) -> String {
    format!("Without what's done on machines: it isn't shown to you. If the settings don't show it:\n{program} set operators.actions on")
}

impl UserLine {
    /// `1 of 3`, online; only how many when that isn't shown.
    pub fn machines(&self) -> String {
        match (self.machines_online, self.machines) {
            (Some(online), Some(all)) => format!("{online} of {all}"),
            (None, Some(all)) => all.to_string(),
            (_, None) => String::new(),
        }
    }

    pub fn notes(&self) -> String {
        let notes = [
            (self.disabled, "disabled"),
            (!self.two_factor, "no two-factor"),
            (self.limited_networks, "limited networks"),
            (self.own_limits, "own limits"),
        ];
        let notes = notes.iter().filter(|(is, _)| *is).map(|(_, note)| *note);
        self.groups.iter().map(String::as_str).chain(notes).collect::<Vec<_>>().join(", ")
    }
}

impl GroupLine {
    pub fn cells(&self) -> [String; 3] {
        let may = if self.permissions == ["*"] { "everything".to_owned() } else { self.permissions.join(", ") };
        let people = if self.people.is_empty() { "nobody".to_owned() } else { self.people.join(", ") };
        [self.name.clone(), people, may]
    }
}

pub fn describe_groups(groups: &[GroupLine]) -> String {
    table(["GROUP", "PEOPLE", "MAY DO"], groups.iter().map(GroupLine::cells))
}

pub fn describe_settings(settings: &[SettingView]) -> String {
    let row = |setting: &SettingView| {
        let start = if setting.changed { format!("was {}", setting.start) } else { String::new() };
        [setting.id.clone(), format!("{}: {}", setting.part, setting.label), setting.shown.clone(), start]
    };
    table(["SETTING", "WHAT IT IS", "NOW", ""], settings.iter().map(row))
}

pub fn describe_limits(limits: &[SettingView]) -> String {
    let row = |limit: &SettingView| {
        let everyones = if limit.changed { format!("everyone's is {}", limit.start) } else { String::new() };
        [limit.id.clone(), limit.label.clone(), limit.shown.clone(), everyones]
    };
    table(["LIMIT", "WHAT IT IS", "NOW", ""], limits.iter().map(row))
}

impl AskingView {
    pub fn cells(&self, now: i64) -> [String; 4] {
        let confirmed = if self.confirmed { "" } else { "email not confirmed" };
        [
            self.email.clone(),
            format!("{} ago", span(now - self.asked_at)),
            self.note.clone().unwrap_or_default(),
            confirmed.to_owned(),
        ]
    }
}

pub fn describe_asking(asking: &[AskingView], now: i64) -> String {
    if asking.is_empty() {
        return "Nobody waits for an answer.".to_owned();
    }
    table(["EMAIL", "ASKED", "WHO THEY SAY THEY ARE", ""], asking.iter().map(|one| one.cells(now)))
}

impl OpenInvite {
    pub fn cells(&self, now: i64) -> [String; 3] {
        [self.id.to_string(), format!("{} ago", span(now - self.created_at)), day(self.expires_at)]
    }
}

pub fn describe_invites(invites: &[OpenInvite], now: i64) -> String {
    if invites.is_empty() {
        return "No open invites.".to_owned();
    }
    table(["INVITE", "MADE", "WORKS UNTIL"], invites.iter().map(|one| one.cells(now)))
}

pub fn describe_users(users: &[UserLine]) -> String {
    let rows = users.iter().map(|user| {
        [
            user.email.clone(),
            user.machines(),
            day(user.created_at),
            user.notes(),
        ]
    });
    table(["EMAIL", "MACHINES", "SINCE", ""], rows)
}

impl MachineLine {
    pub fn watching(&self) -> String {
        self.viewers.filter(|viewers| *viewers > 0).map_or_else(String::new, |viewers| format!("{viewers} watching"))
    }

    /// `online`, `3 days ago`, `never connected`.
    pub fn seen(&self, now: i64) -> String {
        match self.last_seen_at {
            _ if self.online => "online".to_owned(),
            Some(at) => format!("{} ago", span(now - at)),
            None => "never connected".to_owned(),
        }
    }
}

pub fn describe_machines(machines: Option<&[MachineLine]>, now: i64, program: &str) -> String {
    let Some(machines) = machines else { return machines_hidden(program) };
    if machines.is_empty() {
        return "No machines yet.".to_owned();
    }
    let rows = machines.iter().map(|machine| {
        [
            machine.name.clone(),
            machine.owner.clone(),
            machine.seen(now),
            machine.version.clone().unwrap_or_default(),
            machine.watching(),
        ]
    });
    table(["MACHINE", "OWNER", "SEEN", "RELEASE", ""], rows)
}

impl ActivityLine {
    pub fn who(&self) -> &str {
        match &self.who {
            Some(email) => email,
            None if self.from_terminal => "the relay's terminal",
            None => "unknown account",
        }
    }

    pub fn what(&self) -> String {
        self.kind.replace('_', " ")
    }

    /// Whom or what it was about, and why.
    pub fn about(&self) -> String {
        [&self.about, &self.machine, &self.name, &self.value, &self.reason].into_iter().flatten().cloned().collect::<Vec<_>>().join(", ")
    }
}

/// Oldest first, as a log reads.
pub fn describe_activity(activity: &Activity, program: &str) -> String {
    let hidden = if activity.machines { String::new() } else { format!("\n\n{}", actions_hidden(program)) };
    if activity.events.is_empty() {
        return format!("Nothing recorded.{hidden}");
    }
    let rows = activity.events.iter().rev().map(|line| {
        [minute(line.at), line.who().to_owned(), line.what(), line.about(), line.ip.clone().unwrap_or_default()]
    });
    table(["WHEN (UTC)", "WHO", "WHAT", "ABOUT", "FROM"], rows) + &hidden
}

pub fn table<const COLUMNS: usize>(header: [&str; COLUMNS], rows: impl Iterator<Item = [String; COLUMNS]>) -> String {
    let mut lines = vec![header.map(str::to_owned)];
    lines.extend(rows);
    let widths: [usize; COLUMNS] =
        std::array::from_fn(|column| lines.iter().map(|line| line[column].chars().count()).max().unwrap_or(0));
    let line = |cells: &[String; COLUMNS]| {
        let padded: Vec<String> = cells.iter().zip(widths).map(|(cell, width)| format!("{cell:<width$}")).collect();
        padded.join("  ").trim_end().to_owned()
    };
    lines.iter().map(line).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn status_reads_well() {
        let day = 86400;
        let mut status = Status {
            version: "1.2.3".into(),
            protocol: 9,
            started_at: 0,
            address: "https://relay.example.com".into(),
            tls: Some(Tls { pin: "abc=".into(), expires_at: Some(40 * day), automatic: false, error: None, next_try: None }),
            users: 3,
            disabled_users: 1,
            pending_invites: 1,
            asking: 0,
            machines: 5,
            machines_online: 2,
            dashboards: 1,
            views: 1,
            database_bytes: 3 * 1024 * 1024,
            backups: Some(Backups { dir: "/b".into(), every_hours: 24, keep: 7, last_at: Some(9 * day) }),
            mail: false,
        };
        let text = describe_status(&status, 10 * day);
        for line in [
            "Relay        1.2.3 (protocol 9), up 10 days",
            "Certificate  until 1970-02-10 (30 days left)",
            "Users        3, 1 disabled, 1 open invite",
            "Machines     2 online of 5",
            "Database     3 MB",
            "Backups      last 24 hours ago, every 24 h, 7 kept in /b",
        ] {
            assert!(text.lines().any(|found| found == line), "{line:?} in\n{text}");
        }
        status.tls = Some(Tls {
            pin: "abc=".into(),
            expires_at: Some(10 * day),
            automatic: true,
            error: None,
            next_try: None,
        });
        assert!(describe_status(&status, 10 * day).contains("EXPIRED"));
        assert_eq!([span(-5), span(60), span(3 * 3600)], ["under a minute", "1 minute", "3 hours"]);
    }

    #[test]
    fn a_table_lines_up_and_control_characters_go() {
        let rows = [["a".to_owned(), "1".to_owned()], ["long".to_owned(), String::new()]];
        assert_eq!(table(["X", "Y"], rows.into_iter()), "X     Y\na     1\nlong");
        assert_eq!(printable("a\x1b[2Jb\nc\u{9b}\u{202e}"), "a[2Jbc");
        // A machine's name can't add a line of its own to the list, or colours.
        let name = json!([{ "name": "x\nroot  admin", "owner": "\u{1b}[31ma" }]);
        assert_eq!(clean(name), json!([{ "name": "xroot  admin", "owner": "[31ma" }]));
    }
}
