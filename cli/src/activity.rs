//! What happened on a machine, as the relay wrote it down, in the words of
//! dashboard/src/activity.ts.

use hawk_client::api::Api;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::machines::{clean, size};

/// Those about a machine; any other is as it's spelled.
const LABELS: [(&str, &str); 21] = [
    ("machine_enrolled", "Machine enrolled"),
    ("machine_renamed", "Machine renamed"),
    ("machine_moved", "Machine moved"),
    ("share_granted", "Shared"),
    ("share_revoked", "Share revoked"),
    ("group_joined", "Put in a group"),
    ("group_left", "Taken out of a group"),
    ("view_started", "View started"),
    ("view_ended", "View ended"),
    ("view_rejected", "Refused by the machine"),
    ("view_elevated", "Took control"),
    ("shell_used", "Used a shell"),
    ("script_left", "Left a script for when it's back"),
    ("files_used", "Used files"),
    ("clipboard_image_pasted", "Pasted a picture"),
    ("power", "Power action"),
    ("ctrl_alt_del", "Ctrl+Alt+Del"),
    ("end_process", "Ended a process"),
    ("config_changed", "Changed the config"),
    ("update_install", "Installed an update"),
    ("own_permissions_changed", "Permissions from above changed"),
];

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Happening {
    /// Unix seconds.
    pub at: i64,
    kind: String,
    user_id: Option<i64>,
    user_email: Option<String>,
    subject_id: Option<i64>,
    subject_email: Option<String>,
    through: Option<String>,
    details: Map<String, Value>,
}

#[derive(Debug, Default, Deserialize)]
pub struct Page {
    pub events: Vec<Happening>,
    /// What to ask for those before.
    pub next: Option<i64>,
}

pub async fn load(api: &Api, machine: &str, before: Option<i64>) -> Result<Page, String> {
    let before = before.map_or_else(String::new, |before| format!("&before={before}"));
    api.get(&format!("/api/audit?machine={machine}&limit=100{before}")).await.map_err(|error| clean(&error.to_string()))
}

impl Happening {
    pub fn label(&self) -> String {
        let known = LABELS.iter().find(|(kind, _)| *kind == self.kind).map(|(_, label)| (*label).to_owned());
        known.unwrap_or_else(|| clean(&self.kind.replace('_', " ")))
    }

    /// For programs: the relay's own words.
    pub fn to_json(&self) -> Value {
        json!({
            "at": self.at, "kind": self.kind, "who": self.user_email, "about": self.subject_email, "through": self.through,
            "details": self.details, "text": format!("{} {}", self.label(), self.details()).trim(),
        })
    }

    pub fn who(&self) -> String {
        let terminal = || (self.details.get("terminal") == Some(&Value::Bool(true))).then(|| "the relay's terminal".to_owned());
        clean(&self.user_email.clone().or_else(terminal).unwrap_or_default())
    }

    /// The particulars in a few words.
    pub fn details(&self) -> String {
        let text = |name: &str| self.details.get(name).and_then(Value::as_str);
        let mut parts: Vec<String> = Vec::new();
        parts.extend(self.subject_email.clone().filter(|_| self.subject_id != self.user_id));
        if let Some(through) = self.through.as_deref().filter(|_| self.kind != "view_ended") {
            parts.push(match through {
                "owner" => "as the owner".into(),
                "share" => "by a share".into(),
                _ => format!("by {through}"),
            });
        }
        parts.extend(text("reason").map(str::to_owned));
        parts.extend(text("factor").map(|factor| if factor == "passkey" { "with a passkey".into() } else { "with a code".into() }));
        // Of these, the name is the new one, or where it went.
        let to = if matches!(self.kind.as_str(), "machine_renamed" | "machine_moved") { "to " } else { "" };
        parts.extend(text("name").map(|name| format!("{to}\"{name}\"")));
        parts.extend(self.details.get("seconds").and_then(Value::as_u64).map(lasted));
        for (key, name) in [("shellUp", "shell ↑"), ("shellDown", "shell ↓"), ("filesUp", "files ↑"), ("filesDown", "files ↓")] {
            parts.extend(self.details.get(key).and_then(Value::as_u64).map(|bytes| format!("{name} {}", size(bytes))));
        }
        for (key, is, said) in [("elevated", false, "not elevated"), ("singleView", true, "one visit")] {
            parts.extend((self.details.get(key) == Some(&Value::Bool(is))).then(|| said.to_owned()));
        }
        parts.extend(text("value").map(str::to_owned));
        clean(&parts.join(" · "))
    }
}

/// "1h 04m", "3m 12s", "8s".
fn lasted(seconds: u64) -> String {
    match (seconds / 3600, seconds / 60 % 60, seconds % 60) {
        (0, 0, rest) => format!("{rest}s"),
        (0, minutes, rest) => format!("{minutes}m {rest:02}s"),
        (hours, minutes, _) => format!("{hours}h {minutes:02}m"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_happened_in_words() {
        let page: Page = serde_json::from_value(json!({ "next": 4, "sees": {}, "events": [
            { "id": 9, "at": 5, "kind": "view_ended", "userId": 1, "userEmail": "me@example.com", "subjectId": 1, "through": "owner",
              "details": { "seconds": 3_840, "shellDown": 2_048 } },
            { "id": 8, "at": 4, "kind": "share_granted", "userId": 1, "userEmail": "me@example.com", "subjectId": 2, "subjectEmail": "sam@example.com", "details": {} },
            { "id": 7, "at": 3, "kind": "machine_renamed", "details": { "name": "Office", "terminal": true } },
            { "id": 6, "at": 2, "kind": "something_new", "details": {} },
        ] }))
        .unwrap();
        let said: Vec<_> = page.events.iter().map(|event| format!("{}|{}|{}", event.label(), event.who(), event.details())).collect();
        assert_eq!(said[0], "View ended|me@example.com|1h 04m · shell ↓ 2.0 KB");
        assert_eq!(said[1], "Shared|me@example.com|sam@example.com");
        assert_eq!(said[2], "Machine renamed|the relay's terminal|to \"Office\"");
        assert_eq!(said[3], "something new||");
    }
}
