//! What the agent last said it was doing: WriteStatus in
//! agent/windows/service/main.cpp, and `say` in agent/linux/src/state.rs.

use std::path::Path;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ServiceStatus {
    pub state: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub at: i64,
}

impl ServiceStatus {
    pub fn read(path: &Path) -> Option<Self> {
        serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
    }
}

/// Plain words for a status.
pub fn describe(status: &ServiceStatus) -> String {
    let detail = if status.detail.is_empty() { String::new() } else { format!(" ({})", status.detail) };
    match status.state.as_str() {
        "connecting" => format!("connecting to the relay{detail}"),
        "connected" => "connected to the relay".into(),
        "enrolled" => "enrolled: the machine is in your dashboard".into(),
        "not_enrolled" => "waiting for an enrollment code".into(),
        "unreachable" => format!("can't reach the relay{detail}"),
        "pin_mismatch" => format!("the relay's key doesn't match the pin{detail}"),
        "rejected" => format!("the relay refused the enrollment{detail}"),
        "refused" => format!("the relay refused this machine{detail}"),
        "misconfigured" => format!("not set up{detail}"),
        other => format!("{other}{detail}"),
    }
}
