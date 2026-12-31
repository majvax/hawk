//! What travels on the dashboard socket. Mirrors relay/src/protocol.rs and
//! dashboard/src/protocol.ts.

use serde::{Deserialize, Deserializer, Serialize};

use crate::fleet::Permissions;
use crate::statement::Signed;

/// Bumped with relay/src/protocol.rs when a message changes in a way the
/// other side can't follow.
pub const PROTOCOL_VERSION: u32 = 13;

/// A change to its fleet that lets people do more on a machine, which it waits
/// with.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct WaitingChange {
    pub number: u64,
    /// Unix seconds; None until someone at the machine accepts it.
    pub until: Option<i64>,
    /// The address of who made it, and of those it lets do more: some of them,
    /// if they're many.
    pub by: String,
    pub people: Vec<String>,
    /// The settings that let people do more, as in the fleet's list.
    pub settings: String,
}

/// A machine as the signed-in user sees it. The flags at the end say what
/// it takes right now from this user; all are off while it's offline.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Machine {
    pub id: String,
    pub name: String,
    pub hostname: String,
    pub owner_email: String,
    /// Whether it's this user's own.
    pub owner: bool,
    /// The top fleet it's in; None until whoever enrolled it has added it,
    /// and then nothing can be done with it.
    pub fleet: Option<String>,
    /// What this user may do on it, as the relay sees it. The machine goes by
    /// the fleet's list.
    #[serde(deserialize_with = "permissions")]
    pub permissions: Permissions,
    pub online: bool,
    /// Unix seconds.
    pub last_seen_at: Option<i64>,
    /// Unix seconds, when the last of their access ends.
    pub access_expires_at: Option<i64>,
    /// Access ends when they leave.
    #[serde(default)]
    pub single_view: bool,
    /// Who is watching; only the owner is told.
    pub viewers: Option<Vec<String>>,
    /// Base64. The one to trust is in the fleet's list: [`crate::trust::check`].
    pub public_key: Option<String>,
    /// `tpm` or `software`; None if it must be enrolled again.
    #[serde(default)]
    pub key_storage: Option<String>,
    /// Base64, from a new machine until it's in a fleet: the
    /// one-time code it was added with, and its key bound to it. See
    /// [`crate::enrollment::Code::was_used_by`].
    pub enroll_code_hash: Option<String>,
    pub enroll_binding: Option<String>,
    /// And the top fleet the code was for.
    pub enroll_fleet: Option<String>,
    /// Since when it's online, as RFC 3339.
    pub connected_at: Option<String>,
    pub version: Option<String>,
    pub update_available: Option<String>,
    /// What doesn't count yet there, for those who may see who has access.
    #[serde(default)]
    pub waiting: Vec<WaitingChange>,
    #[serde(default)]
    pub restarting: bool,
    #[serde(default)]
    pub power: bool,
    #[serde(default)]
    pub sleep: bool,
    #[serde(default)]
    pub hibernate: bool,
    #[serde(default)]
    pub audio_devices: bool,
    #[serde(default)]
    pub ping: bool,
    #[serde(default)]
    pub config: bool,
    #[serde(default)]
    pub quality: bool,
    /// Lists its displays, and takes this user's choice of one.
    #[serde(default)]
    pub displays: bool,
    #[serde(default)]
    pub sas: bool,
    /// Types `text` events as characters, whatever its keyboard layout.
    #[serde(default)]
    pub text: bool,
    #[serde(default)]
    pub end_process: bool,
    /// What it has at all. None says everything, as every Windows machine.
    #[serde(default)]
    pub features: Option<Vec<String>>,
    /// While online: the kinds of script it runs for this user.
    #[serde(default)]
    pub scripts: Vec<String>,
    /// What this account calls it. None from a relay that doesn't keep any.
    #[serde(default)]
    pub tags: Option<Vec<String>>,
}

/// One this version can't read gives nothing.
fn permissions<'de, D: Deserializer<'de>>(given: D) -> Result<Permissions, D::Error> {
    let names = Vec::<String>::deserialize(given)?;
    let known: Vec<Permissions> = names.iter().filter_map(|name| Permissions::read(name)).collect();
    Ok(known.iter().collect())
}

impl Machine {
    /// Whether there's a screen to watch.
    pub fn has_screen(&self) -> bool {
        self.has("screen")
    }

    /// Whether it can have shells. Its config may still say no, which its
    /// [`Answer`] tells.
    pub fn has_shell(&self) -> bool {
        self.has("shell")
    }

    /// Whether it measures its health.
    pub fn has_metrics(&self) -> bool {
        self.has("metrics")
    }

    /// Whether it sends its config. An older one doesn't.
    pub fn has_config(&self) -> bool {
        self.config && self.has("config")
    }

    pub fn has_files(&self) -> bool {
        self.has("files")
    }

    fn has(&self, wanted: &str) -> bool {
        self.features.as_ref().is_none_or(|features| features.iter().any(|feature| feature == wanted))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClipboardAccess {
    #[default]
    Off,
    /// Read when asked.
    Pull,
    /// Copies made on the machine are also pushed.
    Sync,
}

/// The machine's answer to a join, as it arrives: worth nothing until
/// [`crate::session::ViewSession::accept`] has checked it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Answer {
    pub statement: String,
    pub signature: String,
    pub wrapped_key: String,
    #[serde(default)]
    pub clipboard: ClipboardAccess,
    #[serde(default)]
    pub files: bool,
    #[serde(default)]
    pub shell: bool,
    #[serde(default)]
    pub analytics: bool,
    #[serde(default)]
    pub clipboard_images: bool,
}

/// What the relay says on the socket.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", rename_all_fields = "camelCase")]
pub enum Event {
    Snapshot {
        machines: Vec<Machine>,
        /// Whether it knows views that are only for a machine's numbers.
        #[serde(default)]
        numbers: bool,
    },
    MachineUpdated { machine: Box<Machine> },
    MachineRemoved { id: String },
    /// The machine dropped off while it was being viewed.
    CaptureEnded { device_id: String },
    ViewAccepted {
        device_id: String,
        #[serde(flatten)]
        answer: Answer,
    },
    ViewRejected { device_id: String, reason: String },
    /// Whether the relay passes on this view's input, files and shells.
    Elevation { device_id: String, elevated: bool },
    StreamKey { device_id: String, wrapped_key: String },
    Clipboard { device_id: String, sealed: String },
    ClipboardImage { device_id: String, sealed: String },
    ClipboardImageReply { device_id: String, sealed: String },
    File { device_id: String, sealed: String },
    Shell { device_id: String, sealed: String },
    Metrics { device_id: String, sealed: String },
    Audio { device_id: String, sealed: String },
    Config { device_id: String, sealed: String },
    Sas { device_id: String, sealed: String },
    EndProcess { device_id: String, sealed: String },
    Pong { device_id: String, nonce: String },
    /// What the stream is encoded at: bits per second, frames per second.
    Quality { device_id: String, preset: String, bitrate: u32, fps: u32 },
    /// The machine's displays, and the one the stream shows.
    Displays { device_id: String, displays: Vec<Display>, current: String },
    /// Something a newer relay says that this client doesn't know.
    #[serde(other)]
    Unknown,
}

/// One of a machine's displays: where it sits on the desktop, in pixels.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Display {
    pub id: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub primary: bool,
}

/// What a view is opened for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wants {
    /// The machine, with its screen if it's shared.
    Screen,
    /// The machine without its screen, which can be turned on later: until
    /// then it captures nothing.
    Tools,
    /// Only how it's doing and its config, or for scripts: nobody is told
    /// that someone watches.
    Numbers,
}

/// A message to the relay.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Command {
    #[serde(rename = "type")]
    kind: &'static str,
    device_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    join: Option<Signed>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sealed: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    nonce: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    numbers: bool,
    /// Only said when it's not to be shown.
    #[serde(skip_serializing_if = "Option::is_none")]
    screen: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    on: Option<bool>,
}

impl Command {
    fn plain(kind: &'static str, machine: &str) -> Self {
        Self { kind, device_id: machine.to_owned(), join: None, sealed: None, nonce: None, numbers: false, screen: None, on: None }
    }

    pub fn start_view(machine: &str, join: Signed, wants: Wants) -> Self {
        let screen = (wants == Wants::Tools).then_some(false);
        Self { join: Some(join), numbers: wants == Wants::Numbers, screen, ..Self::plain("start_view", machine) }
    }

    /// Turns the picture of an open view on or off.
    pub fn show_screen(machine: &str, on: bool) -> Self {
        Self { on: Some(on), ..Self::plain("show_screen", machine) }
    }

    pub fn stop_view(machine: &str) -> Self {
        Self::plain("stop_view", machine)
    }

    /// Asks for input, files and shells on a view, once the session has
    /// proved a second factor lately. Answered with [`Event::Elevation`].
    pub fn elevate(machine: &str) -> Self {
        Self::plain("elevate", machine)
    }

    /// Asks the machine to echo `nonce`, to time the round trip.
    pub fn ping(machine: &str, nonce: &str) -> Self {
        Self { nonce: Some(nonce.to_owned()), ..Self::plain("ping", machine) }
    }

    /// Owner only: installs the update the machine is holding.
    pub fn install_update(machine: &str) -> Self {
        Self::plain("install_update", machine)
    }

    pub(crate) fn sealed(kind: &'static str, machine: &str, sealed: String) -> Self {
        Self { sealed: Some(sealed), ..Self::plain(kind, machine) }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

pub const MODIFIER_CTRL: u32 = 1;
pub const MODIFIER_ALT: u32 = 2;
pub const MODIFIER_SHIFT: u32 = 4;
pub const MODIFIER_WIN: u32 = 8;

/// The most UTF-16 units one text event carries.
pub const MAX_TEXT_UNITS: usize = 16;

/// One notch of the wheel.
pub const WHEEL_DELTA: i32 = 120;

/// One input event. Positions are a fraction of the captured screen, 0 to 1
/// from its top left. Keys are physical ones, named as in the web's
/// `KeyboardEvent.code`, and read through the machine's own layout.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum InputEvent {
    MouseMove { x: f64, y: f64 },
    MouseButton { button: MouseButton, down: bool },
    /// In [`WHEEL_DELTA`] units; positive is up and right.
    Wheel { dx: i32, dy: i32 },
    Key { code: String, down: bool },
    /// Characters to type as themselves; see [`InputEvent::text`].
    Text { text: String },
    /// The modifiers (`MODIFIER_*`) held while the machine presses whichever
    /// key types `text`, one character, in its own layout.
    Chord { text: String, modifiers: u32 },
}

/// An event as it's sent: a pointer one with the display it was aimed at, so
/// the machine can drop it when somebody has just switched to another.
#[derive(Serialize)]
pub(crate) struct AimedInput<'a> {
    #[serde(flatten)]
    event: &'a InputEvent,
    #[serde(skip_serializing_if = "Option::is_none")]
    display: Option<&'a str>,
}

impl InputEvent {
    pub(crate) fn aimed_at<'a>(&'a self, display: Option<&'a str>) -> AimedInput<'a> {
        let pointer = matches!(self, Self::MouseMove { .. } | Self::MouseButton { .. } | Self::Wheel { .. });
        AimedInput { event: self, display: display.filter(|_| pointer) }
    }

    /// `text` as events to send in turn, each short enough. Control
    /// characters are left out: Enter and Tab are keys.
    pub fn text(text: &str) -> Vec<Self> {
        let mut parts = Vec::new();
        let mut part = String::new();
        let mut units = 0;
        for character in text.chars().filter(|character| !character.is_control()) {
            if units + character.len_utf16() > MAX_TEXT_UNITS {
                parts.push(Self::Text { text: std::mem::take(&mut part) });
                units = 0;
            }
            units += character.len_utf16();
            part.push(character);
        }
        if !part.is_empty() {
            parts.push(Self::Text { text: part });
        }
        parts
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PowerAction {
    Lock = 1,
    SignOut = 2,
    Restart = 3,
    ShutDown = 4,
    /// For a machine that says it can ([`Machine::sleep`]).
    Sleep = 5,
    Hibernate = 6,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_events_and_shrugs_at_new_ones() {
        let accepted = r#"{"type":"view_accepted","deviceId":"m","statement":"s","signature":"x","wrappedKey":"k",
            "clipboard":"sync","files":true,"shell":false,"analytics":true,"clipboardImages":true}"#;
        let Event::ViewAccepted { device_id, answer } = serde_json::from_str(accepted).unwrap() else { panic!() };
        assert_eq!((device_id.as_str(), answer.clipboard, answer.files), ("m", ClipboardAccess::Sync, true));
        let unknown: Event = serde_json::from_str(r#"{"type":"from_the_future","deviceId":"m"}"#).unwrap();
        assert_eq!(unknown, Event::Unknown);
    }

    #[test]
    fn commands_have_only_their_own_fields() {
        let json = |command| serde_json::to_value(command).unwrap();
        assert_eq!(json(Command::stop_view("m")), serde_json::json!({"type": "stop_view", "deviceId": "m"}));
        assert_eq!(json(Command::ping("m", "7")), serde_json::json!({"type": "ping", "deviceId": "m", "nonce": "7"}));
    }

    #[test]
    fn long_text_is_split_between_characters() {
        let text = format!("{}\n{}", "a".repeat(15), "😀b");
        let parts = InputEvent::text(&text);
        assert_eq!(
            parts,
            [InputEvent::Text { text: "a".repeat(15) }, InputEvent::Text { text: "😀b".into() }]
        );
        assert!(InputEvent::text("\n").is_empty());
    }
}
