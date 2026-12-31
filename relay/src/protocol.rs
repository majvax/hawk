//! Wire messages. The JSON shapes must stay identical to
//! `dashboard/src/protocol.ts` and to the hello / RelayCommand handling in
//! `agent/windows/service/main.cpp`.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::{Deserialize, Serialize};

use crate::db::Signed;
use crate::quality::Preset;

/// Bumped when a message changes in a way an older dashboard or machine
/// can't follow. Must match `PROTOCOL_VERSION` in `dashboard/src/protocol.ts`
/// and `kProtocolVersion` in `agent/windows/service/main.cpp`.
pub const PROTOCOL_VERSION: u32 = 13;

/// What a machine can have. One that lists none in its hello has them all,
/// as every Windows machine does; `agent/` lists only the shell.
pub mod feature {
    pub const SCREEN: &str = "screen";
    pub const CONFIG: &str = "config";
    pub const METRICS: &str = "metrics";
    /// Choosing where its sound plays.
    pub const AUDIO: &str = "audio";
    pub const POWER: &str = "power";
    /// Ctrl+Alt+Del.
    pub const SAS: &str = "sas";
}

fn yes() -> bool {
    true
}

/// The ones a machine listed that could be names.
pub fn names(listed: &[String]) -> impl Iterator<Item = &str> {
    let named = |name: &&str| {
        (1..=24).contains(&name.len()) && name.bytes().all(|byte| byte.is_ascii_lowercase() || byte == b'_')
    };
    listed.iter().map(String::as_str).filter(named).take(16)
}

/// A hello's features as they're stored, with spaces between.
pub fn features_text(features: &[String]) -> String {
    names(features).collect::<Vec<_>>().join(" ")
}

/// The first protocol whose machines take power actions.
pub const POWER_PROTOCOL: u32 = 3;

/// The first protocol whose machines list their output devices and let a
/// viewer choose one.
pub const AUDIO_DEVICES_PROTOCOL: u32 = 5;

/// The first protocol whose machines answer a ping.
pub const PING_PROTOCOL: u32 = 5;

/// The first protocol whose machines show their config and let the owner
/// change it.
pub const CONFIG_PROTOCOL: u32 = 6;

/// The first protocol whose machines take a quality preset from a viewer,
/// say what they stream at, and follow the relay's bitrate on Auto.
pub const QUALITY_PROTOCOL: u32 = 7;

/// The first protocol whose machines press Ctrl+Alt+Del for a viewer.
pub const SAS_PROTOCOL: u32 = 8;

/// The first protocol whose machines put pictures on their clipboard and
/// send the ones copied there, in chunks over an image channel of their own.
pub const IMAGE_CLIPBOARD_PROTOCOL: u32 = 9;

/// The first protocol whose machines type text as characters, whatever
/// their keyboard layout (a `text` input event, sealed like the rest).
pub const TEXT_INPUT_PROTOCOL: u32 = 10;

/// The first protocol whose machines end a process for a viewer, named by
/// its PID and when it started. (Their samples also carry temperatures,
/// sealed like the rest, which an older dashboard ignores.)
pub const END_PROCESS_PROTOCOL: u32 = 11;

/// The first protocol whose machines list their displays and let a viewer
/// choose which one the stream shows.
pub const DISPLAYS_PROTOCOL: u32 = 12;

/// The first where a machine goes by its fleet's list. One before it can't
/// let anyone in.
pub const FLEETS_PROTOCOL: u32 = 13;

/// More screens than any machine drives; and longer than any display's name.
pub const MAX_DISPLAYS: usize = 16;
pub const MAX_DISPLAY_ID_LEN: usize = 31;

/// One of a machine's displays: its name and where it sits on the desktop,
/// in pixels.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Display {
    pub id: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub primary: bool,
}

/// Text messages a device sends. A connection opens with a hello, the relay
/// answers with a challenge, and the device signs it with its machine key:
///
/// - an enrolled machine names itself (`machine`) and signs with the key it
///   enrolled with;
/// - a new machine sends the hash of a one-time enrollment code plus the
///   public half of a key it just created, and signs with that key to
///   prove it holds it;
/// - one with an enrolment key names that (`enroll_key`) and its `fleet`, and
///   signs the challenge with it as well. It's then sent the fleet's list and a
///   `join`, and answers with the change that adds it, signed with that key.
///
/// After that it answers viewers' join requests. Those answers are for the
/// viewer's browser, which checks the machine's signature on them; the
/// relay only routes them by `viewer`.
#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DeviceMessage {
    Hello {
        /// The machine's hostname, shown to the owner.
        machine_id: String,
        /// The relay-assigned id of an enrolled machine.
        #[serde(default)]
        machine: Option<String>,
        /// The newest change to its fleet that it knows.
        #[serde(default)]
        fleet_number: u64,
        /// Base64 SHA-256 of the enrollment code's canonical form. The code
        /// itself never leaves the machine: it keys the bindings below.
        #[serde(default)]
        enroll_code_hash: Option<String>,
        /// The public half (base64) of an enrolment key, and the id of the top
        /// fleet that has it.
        #[serde(default)]
        enroll_key: Option<String>,
        #[serde(default)]
        fleet: Option<String>,
        /// Base64 uncompressed P-256 point; enrollment only.
        #[serde(default)]
        public_key: Option<String>,
        /// "tpm" or "software"; enrollment only.
        #[serde(default)]
        key_storage: Option<String>,
        /// Base64 HMAC of `public_key` under a key derived from the
        /// enrollment code, which the relay never sees; enrollment only.
        /// The owner's browser checks it before vouching for the key.
        #[serde(default)]
        binding: Option<String>,
        /// The service's release, e.g. "1.0.0", shown to the owner.
        #[serde(default)]
        version: Option<String>,
        /// The protocol the machine speaks; absent from one older than it.
        #[serde(default)]
        protocol: Option<u32>,
        /// Whether the machine can be put to sleep, and hibernated.
        #[serde(default)]
        sleep: bool,
        #[serde(default)]
        hibernate: bool,
        /// What the machine has ("shell"...); absent for everything.
        #[serde(default)]
        features: Option<Vec<String>>,
        /// The kinds of script it runs for whoever may open a shell
        /// ("shell", "powershell"...); none where that's off, or too old.
        #[serde(default)]
        scripts: Vec<String>,
    },
    /// The release the machine's updater found and is waiting to install
    /// (the machine's config says to ask first), or None once there's none.
    UpdateStatus {
        #[serde(default)]
        available: Option<String>,
    },
    /// Its numbers went past one of its owner's rules, or came back: to pass
    /// on by those of the owner's ways it names.
    Alert {
        /// Unix milliseconds.
        t: i64,
        #[serde(default)]
        over: bool,
        ways: Vec<crate::machine_alerts::Asked>,
    },
    /// The changes to its fleet that let people do more there and don't count
    /// yet, because the machine waits first or someone at it has to accept
    /// them. All of them each time.
    Waiting { changes: Vec<WaitingChange> },
    /// How a script went, sealed for the account that sent it (see
    /// crate::script_results), all in base64. Answered with a
    /// script_result_kept.
    ScriptResult {
        /// The account's identity key.
        to: String,
        run: String,
        key: String,
        about: String,
        output: String,
    },
    /// Where to leave scripts for this machine while it's off (see
    /// crate::waiting_scripts), signed with its key. Answered with those that
    /// wait.
    Mailbox { statement: String, signature: String },
    /// It has this waiting_script, or never will: `problem` says why.
    WaitingScriptDone {
        run: String,
        /// The sender's identity key.
        by: String,
        #[serde(default)]
        problem: Option<String>,
    },
    Proof {
        /// Base64 ECDSA P-256 signature, r||s, over
        /// [`machine_auth_message`] for the challenge.
        signature: String,
        /// The same by the enrolment key, from who has one.
        #[serde(default)]
        key_signature: Option<String>,
    },
    /// The change that adds the machine to its fleet, signed with the enrolment
    /// key: the answer to a `join`.
    Join { statement: String, signature: String },
    /// The machine accepted a viewer: its signed half of the key exchange,
    /// and the stream key wrapped for that viewer alone. `clipboard` is what
    /// the machine's config lets this viewer do with its clipboard ("off",
    /// "pull" or "sync"), for the dashboard's buttons; absent from a machine
    /// that predates it.
    ViewerAccept {
        viewer: u64,
        statement: String,
        signature: String,
        wrapped_key: String,
        #[serde(default)]
        clipboard: Option<String>,
        /// Whether this viewer may send and fetch files.
        #[serde(default)]
        files: Option<bool>,
        /// Whether this viewer may open shells.
        #[serde(default)]
        shell: Option<bool>,
        /// Whether this viewer may read the machine's analytics.
        #[serde(default)]
        analytics: Option<bool>,
        /// Whether pictures go with this viewer's clipboard.
        #[serde(default)]
        clipboard_images: Option<bool>,
    },
    /// The machine refused a viewer (they have no access, or not any more...).
    ViewerReject { viewer: u64, reason: String },
    /// A new stream key, wrapped for one viewer: sent to every remaining
    /// viewer when one leaves, so the one who left can't read what follows.
    StreamKey { viewer: u64, wrapped_key: String },
    /// Clipboard text sealed for one viewer: the answer to its request, or
    /// a copy made on the machine (sync mode). The relay can't read it.
    Clipboard { viewer: u64, sealed: String },
    /// An image-channel message sealed for one viewer: a chunk of a picture
    /// off the clipboard, or how its own paste is going. Queued with file
    /// data, so a large picture never holds up the events or the stream.
    ClipboardImage { viewer: u64, sealed: String },
    /// How a viewer's paste of a picture is going (progress, done, error),
    /// or word of a picture too large to send, sealed for that viewer on
    /// its reply key. Small, and passed on with the events, never dropped
    /// like a chunk could be.
    ClipboardImageReply { viewer: u64, sealed: String },
    /// A file-channel message sealed for one viewer: a listing, a transfer's
    /// progress, or a chunk of file data. Queued apart from everything else.
    File { viewer: u64, sealed: String },
    /// A shell-channel message sealed for one viewer: a shell's output, or
    /// that it opened or exited. Queued with file data.
    Shell { viewer: u64, sealed: String },
    /// A metrics-channel message sealed for one viewer: a sample, a range of
    /// history, the process list. Queued with file data.
    Metrics { viewer: u64, sealed: String },
    /// The machine's output devices, sealed for one viewer: the answer to
    /// its asking for them, or to its choosing one.
    Audio { viewer: u64, sealed: String },
    /// The machine's config and its schema, sealed for one viewer: the
    /// answer to its asking, or to its changing it.
    Config { viewer: u64, sealed: String },
    /// The echo of a viewer's ping, for its round trip.
    Pong { viewer: u64, nonce: String },
    /// What the stream is encoded at now: the preset (a viewer's choice,
    /// or the machine's config), its bitrate in bits per second (Auto's
    /// current target) and frame rate. Sent when capture starts and
    /// whenever one of them changes. Not sealed: the relay sees roughly
    /// this from the frames' sizes anyway, and runs Auto on it.
    Quality { preset: Preset, bitrate: u32, fps: u32 },
    /// The displays the machine shares, and the one its stream shows. Sent
    /// when capture starts and whenever either changes. Not sealed: only
    /// their sizes and places, and the relay can't act on it (a choice is
    /// sealed by the viewer).
    Displays { displays: Vec<Display>, current: String },
    /// Whether Ctrl+Alt+Del was pressed, and why not, sealed for the viewer
    /// that asked.
    Sas { viewer: u64, sealed: String },
    /// Whether a process was ended, and why not, sealed for the viewer that
    /// asked.
    EndProcess { viewer: u64, sealed: String },
    /// The machine is about to restart (or shut down): Windows has accepted
    /// it, and the connection drops shortly. Only ever about the machine
    /// itself, so nothing a viewer could be misled by.
    GoingDown {
        #[serde(default)]
        restart: bool,
    },
}

/// Messages the relay sends down to a device.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DeviceCommand {
    /// Base64 32 random bytes, fresh per connection.
    Challenge { nonce: String },
    /// To a machine with an enrolment key, after all of its fleet's list in
    /// `fleet_changes`: what it's called here, and the relay's time (unix
    /// seconds) for the change it signs. Again, after what's new, when something
    /// else came first.
    Join { machine_id: String, time: i64 },
    /// The enrollment went through; `machine_id` is what to send as
    /// `machine` in future hellos. `fleet` is the first change of its fleet's
    /// list and `binding` the HMAC of that under the enrollment code, which
    /// the machine checks before it pins the fleet. There's none for an
    /// enrolment key, whose setup file says what that change is.
    Enrolled {
        machine_id: String,
        fleet: hawk_client::statement::Signed,
        #[serde(skip_serializing_if = "Option::is_none")]
        binding: Option<String>,
    },
    /// `audio`: this relay passes the machine's sound on, so it may send
    /// it. A machine never sends it to a relay that didn't say so, whose
    /// dashboards would take it for video.
    StartCapture { audio: bool },
    StopCapture,
    /// A viewer asks for the stream: its signed join request. The
    /// machine checks it against its fleet's list and answers with a viewer_accept or
    /// viewer_reject. `viewer` is the relay's name for this viewer, only
    /// used to route the answer.
    ViewerJoin { viewer: u64, statement: String, signature: String },
    /// The viewer stopped watching: the machine lets go of whatever its
    /// input holds and moves the others to a new stream key.
    ViewerLeft { viewer: u64 },
    /// Input sealed by the viewer for the machine; the relay can't read it.
    Input { viewer: u64, sealed: String },
    /// A clipboard request sealed by the viewer (set or get); the machine
    /// decides whether the viewer's permissions and its config allow it.
    Clipboard { viewer: u64, sealed: String },
    /// An image-channel request sealed by the viewer (hello, ack, cancel).
    /// Passed on as clipboard requests are; the machine checks the rest.
    ClipboardImage { viewer: u64, sealed: String },
    /// A chunk of a picture the viewer pastes, sealed apart from the
    /// requests. Only passed on for control; the machine checks again.
    ClipboardImagePut { viewer: u64, sealed: String },
    /// A file-channel message sealed by the viewer (list, offer, a chunk of
    /// an upload, fetch, ack, cancel). Only passed on for control.
    File { viewer: u64, sealed: String },
    /// A shell-channel message sealed by the viewer (open, keystrokes,
    /// resize, ack, close). Only passed on for those who may have one.
    Shell { viewer: u64, sealed: String },
    /// A metrics-channel request sealed by the viewer. Only passed on for
    /// those who may see any of it.
    Metrics { viewer: u64, sealed: String },
    /// A power action (lock, sign out, restart, shut down, sleep, hibernate) sealed by the
    /// viewer. Only passed on for control, elevated; the machine checks again before acting on it.
    Power { viewer: u64, sealed: String },
    /// A request for the output devices, sealed by the viewer. Passed on for those with its sound; the machine checks again.
    AudioDevices { viewer: u64, sealed: String },
    /// A choice of output device, sealed by the viewer. Only passed on for those with its sound, elevated; the machine checks again.
    AudioSelect { viewer: u64, sealed: String },
    /// A request for the config, sealed by the viewer. Passed on for those who may see it; the machine checks again.
    ConfigGet { viewer: u64, sealed: String },
    /// A change to the config, sealed by the viewer. Only passed on for those who may change it, elevated; the machine checks again, and every value.
    ConfigSet { viewer: u64, sealed: String },
    /// A viewer's ping, for the machine to echo straight back as a pong.
    Ping { viewer: u64, nonce: String },
    /// A quality preset, sealed by the viewer. Only passed on for control
    /// (no fresh factor needed: it changes nothing but the picture); the machine checks again.
    Quality { viewer: u64, sealed: String },
    /// A display to show, sealed by the viewer. Passed on for control; the machine checks again, and
    /// that it shares that display.
    Display { viewer: u64, sealed: String },
    /// Ctrl+Alt+Del, sealed by the viewer. Passed on for control, elevated,
    /// as input is (it's a key press); the machine checks again.
    Sas { viewer: u64, sealed: String },
    /// A process to end, sealed by the viewer. Passed on for those who may, elevated; the machine checks again, and
    /// refuses anything Windows or Hawk can't do without.
    EndProcess { viewer: u64, sealed: String },
    /// Auto's new target, in bits per second, from the relay's controller
    /// (crate::quality). The machine ignores it on any other preset and
    /// keeps it within Auto's range: all a relay could do with it is make
    /// the picture worse, which it can by dropping frames anyway.
    Bitrate { bitrate: u32 },
    /// What its fleet's list has after what the machine said it knows, and
    /// from then on each new change; `more` follow at once. One that doesn't
    /// come next is ignored: they can cross.
    FleetChanges { changes: Vec<hawk_client::statement::Signed>, more: bool },
    /// Someone who may asks the machine to install the update it's holding now.
    /// The machine still checks the release's signature, and only ever
    /// moves forward, so a relay sending this on its own gains nothing.
    InstallUpdate,
    /// The machine needn't send this script_result again.
    ScriptResultKept { run: String },
    /// A script that was left for this machine, sealed for its mailbox and
    /// signed by its sender.
    /// Only for one that sent its mailbox, and answered with a
    /// waiting_script_done.
    WaitingScript { run: String, statement: String, signature: String, sealed: String },
    /// Its sender doesn't want that any more: `by` is their identity key.
    WaitingScriptWithdrawn { run: String, by: String },
}

/// A signed statement on the wire (see crate::e2e).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignedView {
    pub statement: String,
    /// Base64 r || s.
    pub signature: String,
}

impl From<&Signed> for SignedView {
    fn from(signed: &Signed) -> Self {
        Self { statement: signed.statement.clone(), signature: BASE64.encode(&signed.signature) }
    }
}

impl SignedView {
    /// None if the signature isn't base64, or either part is unreasonably
    /// long for what it carries.
    pub fn decode(&self) -> Option<Signed> {
        if self.statement.len() > MAX_STATEMENT_LEN || self.signature.len() > 128 {
            return None;
        }
        Some(Signed { statement: self.statement.clone(), signature: BASE64.decode(&self.signature).ok()? })
    }
}

/// Longer than any statement the dashboard or the machine writes.
pub const MAX_STATEMENT_LEN: usize = 1024;
/// A sealed input event: a JSON event of a few dozen bytes, plus counter
/// and tag, in base64.
pub const MAX_SEALED_INPUT_LEN: usize = 512;
/// A sealed power request: counter, one byte saying which action, and the
/// tag, in base64.
pub const MAX_SEALED_POWER_LEN: usize = (8 + 1 + 16_usize).div_ceil(3) * 4;
/// A sealed clipboard message, either way: counter, one byte saying what it
/// is, up to 256 KB of text and the tag, in base64.
pub const MAX_SEALED_CLIPBOARD_LEN: usize = (8 + 1 + 256 * 1024 + 16_usize).div_ceil(3) * 4;
/// A sealed image-channel message, either way: counter, op, header length,
/// a small header, up to 64 KB of PNG, and the tag, in base64. Pictures go
/// in chunks of these, apart from clipboard text and its budget.
pub const MAX_SEALED_CLIPBOARD_IMAGE_LEN: usize = (8 + 3 + 1024 + 64 * 1024 + 16_usize).div_ceil(3) * 4;
/// A viewer's image-channel request (hello, ack, cancel): only a small header.
pub const MAX_SEALED_CLIPBOARD_IMAGE_REQUEST_LEN: usize = (8 + 3 + 1024 + 16_usize).div_ceil(3) * 4;
/// The machine's word on a picture (progress, done, error, skipped): the
/// same small header, with no data.
pub const MAX_SEALED_CLIPBOARD_IMAGE_REPLY_LEN: usize = MAX_SEALED_CLIPBOARD_IMAGE_REQUEST_LEN;
/// A sealed file-channel message, either way: counter, op, header length,
/// a header of up to 64 KB (a listing) and up to 64 KB of file data, and
/// the tag, in base64.
pub const MAX_SEALED_FILE_LEN: usize = (8 + 3 + 65_535 + 65_536 + 16_usize).div_ceil(3) * 4;
/// A sealed shell-channel message, either way: counter, op, header length,
/// a small header, up to 16 KB of terminal bytes, and the tag, in base64.
pub const MAX_SEALED_SHELL_LEN: usize = (8 + 3 + 1024 + 16 * 1024 + 16_usize).div_ceil(3) * 4;
/// A sealed metrics-channel message from the machine: counter, op, header
/// length, a small header, a JSON body of up to 512 KB (a history range,
/// the process list), and the tag, in base64.
pub const MAX_SEALED_METRICS_LEN: usize = (8 + 3 + 1024 + 512 * 1024 + 16_usize).div_ceil(3) * 4;
/// A viewer's metrics request: only a small header.
pub const MAX_SEALED_METRICS_REQUEST_LEN: usize = (8 + 3 + 1024 + 16_usize).div_ceil(3) * 4;
/// A viewer's audio request: counter, an endpoint id (or nothing), and the
/// tag, in base64.
pub const MAX_SEALED_AUDIO_REQUEST_LEN: usize = (8 + 256 + 16_usize).div_ceil(3) * 4;
/// The machine's device list: counter, op, header length, a JSON header
/// of up to 64 KB, and the tag, in base64.
pub const MAX_SEALED_AUDIO_LEN: usize = (8 + 3 + 65_535 + 16_usize).div_ceil(3) * 4;
/// A viewer's config request: counter, a JSON change of up to 16 KB (or
/// nothing, to read it), and the tag, in base64.
pub const MAX_SEALED_CONFIG_REQUEST_LEN: usize = (8 + 16 * 1024 + 16_usize).div_ceil(3) * 4;
/// The machine's config: counter, op, header length, a JSON header of up to
/// 64 KB, and the tag, in base64.
pub const MAX_SEALED_CONFIG_LEN: usize = (8 + 3 + 65_535 + 16_usize).div_ceil(3) * 4;
/// A viewer's quality preset: counter, its name, and the tag, in base64.
pub const MAX_SEALED_QUALITY_LEN: usize = (8 + 16 + 16_usize).div_ceil(3) * 4;
/// A viewer's choice of display: counter, its name, and the tag, in base64.
pub const MAX_SEALED_DISPLAY_LEN: usize = (8 + MAX_DISPLAY_ID_LEN + 16_usize).div_ceil(3) * 4;
/// A viewer's Ctrl+Alt+Del: nothing but the counter and the tag, in base64.
pub const MAX_SEALED_SAS_LEN: usize = (8 + 16_usize).div_ceil(3) * 4;
/// The machine's answer to it: counter, a status byte, a reason of up to
/// 512 bytes, and the tag, in base64.
pub const MAX_SEALED_SAS_REPLY_LEN: usize = (8 + 1 + 512 + 16_usize).div_ceil(3) * 4;
/// A viewer's process to end: counter, a small JSON naming it (its PID and
/// when it started, well under 128 bytes), and the tag, in base64.
pub const MAX_SEALED_END_PROCESS_LEN: usize = (8 + 128 + 16_usize).div_ceil(3) * 4;
/// The machine's answer to it: counter, a status byte, a JSON of up to
/// 1 KB (the process, and why not), and the tag, in base64.
pub const MAX_SEALED_END_PROCESS_REPLY_LEN: usize = (8 + 1 + 1024 + 16_usize).div_ceil(3) * 4;
/// A ping's nonce, either way: a counter, in decimal.
pub const MAX_PING_NONCE_LEN: usize = 32;
/// What the machine sends a viewer: a signed accept and a wrapped key.
const MAX_ANSWER_LEN: usize = 2048;

/// What the machine said a viewer may do with its clipboard, as the
/// dashboard is told it: anything unexpected (or nothing) is "off".
pub fn clipboard_access(said: Option<&str>) -> &'static str {
    match said {
        Some("pull") => "pull",
        Some("sync") => "sync",
        _ => "off",
    }
}

/// True when everything the machine sent for a viewer is of a sane size;
/// the relay passes it on without reading it.
pub fn answer_fits(parts: &[&str]) -> bool {
    parts.iter().map(|part| part.len()).sum::<usize>() <= MAX_ANSWER_LEN
}

/// What a device signs to answer a challenge. The fixed prefix keeps the
/// signature from being valid for anything else the key might sign.
pub fn machine_auth_message(nonce: &[u8]) -> Vec<u8> {
    [b"hawk-machine-auth-v1\0".as_slice(), nonce].concat()
}

/// Messages a dashboard sends up: start/stop watching a machine, and input.
#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", rename_all_fields = "camelCase")]
pub enum DashboardCommand {
    /// `join` is the viewer's signed half of the key exchange, for the
    /// machine.
    StartView {
        device_id: String,
        join: SignedView,
        /// Only for the machine's analytics, or for scripts: no capture is
        /// started for it and it isn't watching anyone.
        #[serde(default)]
        numbers: bool,
        /// False to open the machine for the rest of it, a terminal say, with
        /// nothing captured until [`DashboardCommand::ShowScreen`].
        #[serde(default = "yes")]
        screen: bool,
    },
    /// Turns the picture of an open view on or off, and nothing else of it.
    ShowScreen { device_id: String, on: bool },
    StopView { device_id: String },
    /// Asks for input, files and shells on the view of this machine, which
    /// takes a recently proved second factor; answered with an elevation.
    Elevate { device_id: String },
    /// What follows is sealed for the machine, and only passed on while viewing
    /// it with the permission it takes. The machine checks that again.
    Input { device_id: String, sealed: String },
    /// A clipboard request, with either permission: which one it takes, only
    /// the machine can read.
    Clipboard { device_id: String, sealed: String },
    /// A sealed image-channel request: saying the dashboard takes pictures,
    /// acknowledging a chunk of one, giving up on one. Passed on while
    /// viewing the machine as clipboard requests are.
    ClipboardImage { device_id: String, sealed: String },
    /// A chunk of a picture to paste.
    ClipboardImagePut { device_id: String, sealed: String },
    /// A file-channel message, with any permission on files.
    File { device_id: String, sealed: String },
    /// A shell-channel message: terminals and scripts. Elevated.
    Shell { device_id: String, sealed: String },
    /// A metrics request, with any permission on health.
    Metrics { device_id: String, sealed: String },
    /// A power action, with any of those. Elevated.
    Power { device_id: String, sealed: String },
    /// A request for the output devices.
    AudioDevices { device_id: String, sealed: String },
    /// A choice of output device. Elevated.
    AudioSelect { device_id: String, sealed: String },
    /// A request for the machine's config.
    ConfigGet { device_id: String, sealed: String },
    /// A change to it. Elevated.
    ConfigSet { device_id: String, sealed: String },
    /// Asks the machine to echo `nonce` back, to time the round trip. Not
    /// sealed: it carries nothing. Only passed on while viewing the machine.
    Ping { device_id: String, nonce: String },
    /// A quality preset. It takes control: everyone watching sees it.
    Quality { device_id: String, sealed: String },
    /// A choice of display, likewise.
    Display { device_id: String, sealed: String },
    /// Ctrl+Alt+Del. Elevated, like input.
    Sas { device_id: String, sealed: String },
    /// A process to end. Elevated.
    EndProcess { device_id: String, sealed: String },
    /// Someone who may asks the machine to install the update it's holding.
    InstallUpdate { device_id: String },
}

/// A change to its fleet that a machine waits with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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

/// A machine as one dashboard's user sees it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MachineView {
    pub id: String,
    pub name: String,
    pub hostname: String,
    pub owner_email: String,
    /// Whether it's this user's own.
    pub owner: bool,
    /// The top fleet it's in; None until whoever enrolled it has put it in
    /// theirs, and then there's no access to it either.
    pub fleet: Option<String>,
    /// What this user may do on it, as far as the relay goes by it. The
    /// machine goes by the fleet's list, which their device can read too.
    pub permissions: Vec<String>,
    pub online: bool,
    /// RFC 3339; set while online.
    pub connected_at: Option<String>,
    /// Unix seconds.
    pub last_seen_at: Option<i64>,
    /// Where the machine keeps its key, as it reports it: "tpm" or
    /// "software". None means it must be re-enrolled before it can connect.
    pub key_storage: Option<String>,
    /// Unix seconds when the last of this user's access ends; None if it
    /// doesn't.
    pub access_expires_at: Option<i64>,
    /// This user's access is over once they leave.
    pub single_view: bool,
    /// Who is watching right now, for those who may see that.
    pub viewers: Option<Vec<String>>,
    /// Base64. The fleet's list has it too, and that's the one to trust.
    pub public_key: Option<String>,
    /// Until it's in the fleet: base64 hash of the enrollment code the
    /// machine used and the HMAC it answered with, for the browser that
    /// made the code to check.
    pub enroll_code_hash: Option<String>,
    pub enroll_binding: Option<String>,
    /// And the top fleet the code was for.
    pub enroll_fleet: Option<String>,
    /// Owner only, while online: the service's release, and a newer one
    /// its updater found and is holding until the owner says so.
    pub version: Option<String>,
    pub update_available: Option<String>,
    /// What doesn't count yet there, while online, for those who may see who
    /// has access.
    pub waiting: Vec<WaitingChange>,
    /// The machine said it's restarting, and hasn't come back yet. Cleared
    /// when it reconnects, or some minutes on if it doesn't.
    pub restarting: bool,
    /// While online, from here on: what the machine does and this user may.
    /// Power actions, any of them.
    pub power: bool,
    /// Those not every machine has.
    pub sleep: bool,
    pub hibernate: bool,
    /// It lists its output devices, and takes a choice of one.
    pub audio_devices: bool,
    /// It answers pings.
    pub ping: bool,
    /// It shows its config.
    pub config: bool,
    /// It takes a quality preset.
    pub quality: bool,
    /// It lists its displays, and takes a choice of one.
    pub displays: bool,
    /// It presses Ctrl+Alt+Del.
    pub sas: bool,
    /// It types text sent as characters.
    pub text: bool,
    /// It ends processes.
    pub end_process: bool,
    /// What the machine has ("screen", "shell"...), online or not; None for
    /// everything.
    pub features: Option<Vec<String>>,
    /// While online: the kinds of script the machine runs for this user.
    pub scripts: Vec<String>,
    /// What this user tagged it with; nobody else is told.
    pub tags: Vec<String>,
}

/// Messages pushed to connected dashboards.
#[derive(Debug, Clone, Serialize)]
#[allow(clippy::large_enum_variant)]
#[serde(tag = "type", rename_all = "snake_case", rename_all_fields = "camelCase")]
pub enum DashboardEvent {
    Snapshot {
        machines: Vec<MachineView>,
        /// This relay knows views that are only for a machine's numbers. One
        /// that doesn't would start capturing every screen.
        numbers: bool,
    },
    /// Added to this user's list, or changed (renamed, permissions, online state).
    MachineUpdated { machine: MachineView },
    /// No longer accessible: deleted, or access ended.
    MachineRemoved { id: String },
    /// The machine went away (or never had a capture running) while this
    /// dashboard was viewing it; the viewer should tear its decoder down.
    CaptureEnded { device_id: String },
    /// The machine's answer to this dashboard's join: its signed half of the
    /// key exchange and the stream key, wrapped for this viewer.
    ViewAccepted {
        device_id: String,
        statement: String,
        signature: String,
        wrapped_key: String,
        /// "off", "pull" or "sync": what the machine lets this viewer do
        /// with its clipboard. Only for showing the right buttons.
        clipboard: &'static str,
        /// Whether the machine lets this viewer send and fetch files.
        files: bool,
        /// Whether the machine lets this viewer open shells.
        shell: bool,
        /// Whether the machine lets this viewer read its analytics.
        analytics: bool,
        /// Whether pictures go with this viewer's clipboard.
        clipboard_images: bool,
    },
    /// The machine refused to stream to this viewer.
    ViewRejected { device_id: String, reason: String },
    /// Whether this view passes on input, files and shells. When it doesn't,
    /// the dashboard asks for a code, steps up and sends elevate.
    Elevation { device_id: String, elevated: bool },
    /// The stream moved to a new key, wrapped for this viewer.
    StreamKey { device_id: String, wrapped_key: String },
    /// Clipboard text the machine sealed for this viewer.
    Clipboard { device_id: String, sealed: String },
    /// An image-channel message the machine sealed for this viewer.
    ClipboardImage { device_id: String, sealed: String },
    /// The machine's word on a picture, sealed for this viewer's reply key.
    ClipboardImageReply { device_id: String, sealed: String },
    /// A file-channel message the machine sealed for this viewer.
    File { device_id: String, sealed: String },
    /// A shell-channel message the machine sealed for this viewer.
    Shell { device_id: String, sealed: String },
    /// A metrics-channel message the machine sealed for this viewer.
    Metrics { device_id: String, sealed: String },
    /// The machine's output devices, sealed for this viewer.
    Audio { device_id: String, sealed: String },
    /// The machine's config, sealed for this viewer.
    Config { device_id: String, sealed: String },
    /// The machine's echo of this dashboard's ping.
    Pong { device_id: String, nonce: String },
    /// What the stream this dashboard watches is encoded at (see
    /// DeviceMessage::Quality): when it starts watching, and on every change.
    Quality { device_id: String, preset: Preset, bitrate: u32, fps: u32 },
    /// The machine's displays, and the one this dashboard is watching: when
    /// it starts watching, and on every change.
    Displays { device_id: String, displays: Vec<Display>, current: String },
    /// The machine's answer to this dashboard's Ctrl+Alt+Del, sealed for it.
    Sas { device_id: String, sealed: String },
    /// The machine's answer to this dashboard's process to end, sealed for it.
    EndProcess { device_id: String, sealed: String },
}

/// Binary video frame produced by hawk-agent (BuildVideoFrame):
///   [0]     u8  kind (0x02 = H.264 Annex B, encrypted)
///   [1]     u8  flags (bit 0 = keyframe)
///   [2..9]  i64 timestamp, microseconds, little-endian
///   [10..]      key id, nonce and the encrypted access unit
/// The relay forwards frames verbatim and only reads the keyframe flag,
/// which stays readable so it can start new viewers on a keyframe.
pub fn is_keyframe(frame: &[u8]) -> bool {
    frame.get(1).is_some_and(|flags| flags & 0x01 != 0)
}

/// An Opus packet rather than video: the flag is in the clear, like the
/// keyframe one, so the relay can treat it apart.
pub fn is_audio(frame: &[u8]) -> bool {
    frame.get(1).is_some_and(|flags| flags & 0x02 != 0)
}

/// When the frame was captured, on the stream's clock: in the clear too,
/// for Auto to tell how long frames take to get here (crate::quality).
pub fn timestamp_us(frame: &[u8]) -> Option<i64> {
    frame.get(2..10).and_then(|bytes| bytes.try_into().ok()).map(i64::from_le_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dashboard_commands_parse() {
        let command: DashboardCommand = serde_json::from_str(
            r#"{"type":"input","deviceId":"m1","sealed":"AAAA"}"#,
        )
        .unwrap();
        let DashboardCommand::Input { device_id, sealed } = command else { panic!("not input") };
        assert_eq!((device_id.as_str(), sealed.as_str()), ("m1", "AAAA"));

        let command: DashboardCommand = serde_json::from_str(
            r#"{"type":"start_view","deviceId":"m1","join":{"statement":"s","signature":"AAAA"}}"#,
        )
        .unwrap();
        assert!(matches!(command, DashboardCommand::StartView { .. }));
    }

    #[test]
    fn device_commands_serialize() {
        let json = serde_json::to_value(DeviceCommand::Input { viewer: 7, sealed: "x".into() }).unwrap();
        assert_eq!(json, serde_json::json!({"type":"input","viewer":7,"sealed":"x"}));
        let json = serde_json::to_value(DeviceCommand::ViewerJoin {
            viewer: 1,
            statement: "s".into(),
            signature: "g".into(),
        })
        .unwrap();
        assert_eq!(json, serde_json::json!({"type":"viewer_join","viewer":1,"statement":"s","signature":"g"}));
    }

    #[test]
    fn device_answers_parse() {
        let message: DeviceMessage =
            serde_json::from_str(r#"{"type":"viewer_reject","viewer":3,"reason":"no access"}"#).unwrap();
        assert!(matches!(message, DeviceMessage::ViewerReject { viewer: 3, .. }));
    }

    #[test]
    fn clipboard_messages_round_trip() {
        let command: DashboardCommand =
            serde_json::from_str(r#"{"type":"clipboard","deviceId":"m1","sealed":"AAAA"}"#).unwrap();
        assert!(matches!(command, DashboardCommand::Clipboard { .. }));
        let json = serde_json::to_value(DeviceCommand::Clipboard { viewer: 7, sealed: "x".into() }).unwrap();
        assert_eq!(json, serde_json::json!({"type":"clipboard","viewer":7,"sealed":"x"}));
        let message: DeviceMessage =
            serde_json::from_str(r#"{"type":"clipboard","viewer":3,"sealed":"AAAA"}"#).unwrap();
        assert!(matches!(message, DeviceMessage::Clipboard { viewer: 3, .. }));
        let json = serde_json::to_value(DashboardEvent::Clipboard { device_id: "m1".into(), sealed: "x".into() })
            .unwrap();
        assert_eq!(json, serde_json::json!({"type":"clipboard","deviceId":"m1","sealed":"x"}));
    }

    #[test]
    fn accepts_carry_clipboard_access() {
        let message: DeviceMessage = serde_json::from_str(
            r#"{"type":"viewer_accept","viewer":1,"statement":"s","signature":"g","wrapped_key":"k"}"#,
        )
        .unwrap();
        let DeviceMessage::ViewerAccept { clipboard, .. } = message else { panic!("not an accept") };
        assert_eq!(clipboard_access(clipboard.as_deref()), "off");
        assert_eq!(clipboard_access(Some("sync")), "sync");
        assert_eq!(clipboard_access(Some("everything")), "off");
    }

    /// What the machine allows reaches the dashboard: a field dropped here
    /// leaves its tab saying the machine refused.
    #[test]
    fn accepts_carry_what_the_machine_allows() {
        let message: DeviceMessage = serde_json::from_str(
            r#"{"type":"viewer_accept","viewer":1,"statement":"s","signature":"g","wrapped_key":"k",
                "files":true,"shell":true,"analytics":true}"#,
        )
        .unwrap();
        let DeviceMessage::ViewerAccept { files, shell, analytics, .. } = message else { panic!("not an accept") };
        let json = serde_json::to_value(DashboardEvent::ViewAccepted {
            device_id: "m1".into(),
            statement: "s".into(),
            signature: "g".into(),
            wrapped_key: "k".into(),
            clipboard: "off",
            files: files.unwrap_or(false),
            shell: shell.unwrap_or(false),
            analytics: analytics.unwrap_or(false),
            clipboard_images: false,
        })
        .unwrap();
        assert_eq!(json["files"], true);
        assert_eq!(json["shell"], true);
        assert_eq!(json["analytics"], true);
    }

    /// The largest text the dashboard or the machine sends fits; a byte
    /// more of ciphertext doesn't.
    #[test]
    fn clipboard_cap_fits_the_largest_text() {
        let largest = BASE64.encode(vec![0u8; 8 + 1 + 256 * 1024 + 16]);
        assert!(largest.len() <= MAX_SEALED_CLIPBOARD_LEN);
        let over = BASE64.encode(vec![0u8; 8 + 1 + 256 * 1024 + 16 + 3]);
        assert!(over.len() > MAX_SEALED_CLIPBOARD_LEN);
    }

    #[test]
    fn clipboard_image_messages_round_trip() {
        let command: DashboardCommand =
            serde_json::from_str(r#"{"type":"clipboard_image","deviceId":"m1","sealed":"AAAA"}"#).unwrap();
        assert!(matches!(command, DashboardCommand::ClipboardImage { .. }));
        let command: DashboardCommand =
            serde_json::from_str(r#"{"type":"clipboard_image_put","deviceId":"m1","sealed":"AAAA"}"#).unwrap();
        assert!(matches!(command, DashboardCommand::ClipboardImagePut { .. }));
        let json = serde_json::to_value(DeviceCommand::ClipboardImagePut { viewer: 7, sealed: "x".into() }).unwrap();
        assert_eq!(json, serde_json::json!({"type":"clipboard_image_put","viewer":7,"sealed":"x"}));
        let json = serde_json::to_value(DeviceCommand::ClipboardImage { viewer: 7, sealed: "x".into() }).unwrap();
        assert_eq!(json, serde_json::json!({"type":"clipboard_image","viewer":7,"sealed":"x"}));
        let message: DeviceMessage =
            serde_json::from_str(r#"{"type":"clipboard_image","viewer":3,"sealed":"AAAA"}"#).unwrap();
        assert!(matches!(message, DeviceMessage::ClipboardImage { viewer: 3, .. }));
        let json = serde_json::to_value(DashboardEvent::ClipboardImage { device_id: "m1".into(), sealed: "x".into() })
            .unwrap();
        assert_eq!(json, serde_json::json!({"type":"clipboard_image","deviceId":"m1","sealed":"x"}));
    }

    #[test]
    fn clipboard_image_replies_round_trip() {
        let message: DeviceMessage =
            serde_json::from_str(r#"{"type":"clipboard_image_reply","viewer":3,"sealed":"AAAA"}"#).unwrap();
        assert!(matches!(message, DeviceMessage::ClipboardImageReply { viewer: 3, .. }));
        let json =
            serde_json::to_value(DashboardEvent::ClipboardImageReply { device_id: "m1".into(), sealed: "x".into() })
                .unwrap();
        assert_eq!(json, serde_json::json!({"type":"clipboard_image_reply","deviceId":"m1","sealed":"x"}));
        let largest = BASE64.encode(vec![0u8; 8 + 3 + 1024 + 16]);
        assert!(largest.len() <= MAX_SEALED_CLIPBOARD_IMAGE_REPLY_LEN);
    }

    /// A chunk with the largest header fits, a byte more doesn't; a request
    /// can't carry one; and neither touches the text cap.
    #[test]
    fn clipboard_image_caps_fit_one_chunk() {
        let largest = BASE64.encode(vec![0u8; 8 + 3 + 1024 + 64 * 1024 + 16]);
        assert!(largest.len() <= MAX_SEALED_CLIPBOARD_IMAGE_LEN);
        let over = BASE64.encode(vec![0u8; 8 + 3 + 1024 + 64 * 1024 + 16 + 3]);
        assert!(over.len() > MAX_SEALED_CLIPBOARD_IMAGE_LEN);
        let chunk = BASE64.encode(vec![0u8; 8 + 3 + 64 + 64 * 1024 + 16]);
        assert!(chunk.len() > MAX_SEALED_CLIPBOARD_IMAGE_REQUEST_LEN);
        // A whole 8 MB picture never travels as one message.
        const _: () = assert!(MAX_SEALED_CLIPBOARD_IMAGE_LEN < 8 * 1024 * 1024);
    }

    /// The machine's word on pictures reaches the dashboard; one that
    /// predates them says nothing, which is no.
    #[test]
    fn accepts_carry_clipboard_images() {
        let message: DeviceMessage = serde_json::from_str(
            r#"{"type":"viewer_accept","viewer":1,"statement":"s","signature":"g","wrapped_key":"k","clipboard_images":true}"#,
        )
        .unwrap();
        let DeviceMessage::ViewerAccept { clipboard_images, .. } = message else { panic!("not an accept") };
        assert_eq!(clipboard_images, Some(true));
        let message: DeviceMessage = serde_json::from_str(
            r#"{"type":"viewer_accept","viewer":1,"statement":"s","signature":"g","wrapped_key":"k"}"#,
        )
        .unwrap();
        let DeviceMessage::ViewerAccept { clipboard_images, .. } = message else { panic!("not an accept") };
        assert_eq!(clipboard_images, None);
        let json = serde_json::to_value(DashboardEvent::ViewAccepted {
            device_id: "m1".into(),
            statement: "s".into(),
            signature: "g".into(),
            wrapped_key: "k".into(),
            clipboard: "pull",
            files: false,
            shell: false,
            analytics: false,
            clipboard_images: true,
        })
        .unwrap();
        assert_eq!(json["clipboardImages"], true);
    }

    #[test]
    fn file_messages_round_trip() {
        let command: DashboardCommand =
            serde_json::from_str(r#"{"type":"file","deviceId":"m1","sealed":"AAAA"}"#).unwrap();
        assert!(matches!(command, DashboardCommand::File { .. }));
        let message: DeviceMessage = serde_json::from_str(r#"{"type":"file","viewer":3,"sealed":"AAAA"}"#).unwrap();
        assert!(matches!(message, DeviceMessage::File { viewer: 3, .. }));
        let largest = BASE64.encode(vec![0u8; 8 + 3 + 65_535 + 65_536 + 16]);
        assert!(largest.len() <= MAX_SEALED_FILE_LEN);
    }

    #[test]
    fn shell_messages_round_trip() {
        let command: DashboardCommand =
            serde_json::from_str(r#"{"type":"shell","deviceId":"m1","sealed":"AAAA"}"#).unwrap();
        assert!(matches!(command, DashboardCommand::Shell { .. }));
        let message: DeviceMessage = serde_json::from_str(r#"{"type":"shell","viewer":3,"sealed":"AAAA"}"#).unwrap();
        assert!(matches!(message, DeviceMessage::Shell { viewer: 3, .. }));
        let largest = BASE64.encode(vec![0u8; 8 + 3 + 1024 + 16 * 1024 + 16]);
        assert!(largest.len() <= MAX_SEALED_SHELL_LEN);
    }

    #[test]
    fn config_messages_round_trip() {
        let command: DashboardCommand =
            serde_json::from_str(r#"{"type":"config_set","deviceId":"m1","sealed":"AAAA"}"#).unwrap();
        assert!(matches!(command, DashboardCommand::ConfigSet { .. }));
        let command: DashboardCommand =
            serde_json::from_str(r#"{"type":"config_get","deviceId":"m1","sealed":"AAAA"}"#).unwrap();
        assert!(matches!(command, DashboardCommand::ConfigGet { .. }));
        let json = serde_json::to_value(DeviceCommand::ConfigSet { viewer: 3, sealed: "x".into() }).unwrap();
        assert_eq!(json, serde_json::json!({"type":"config_set","viewer":3,"sealed":"x"}));
        let message: DeviceMessage = serde_json::from_str(r#"{"type":"config","viewer":3,"sealed":"AAAA"}"#).unwrap();
        assert!(matches!(message, DeviceMessage::Config { viewer: 3, .. }));
        let json = serde_json::to_value(DashboardEvent::Config { device_id: "m1".into(), sealed: "x".into() }).unwrap();
        assert_eq!(json, serde_json::json!({"type":"config","deviceId":"m1","sealed":"x"}));
        let largest = BASE64.encode(vec![0u8; 8 + 16 * 1024 + 16]);
        assert!(largest.len() <= MAX_SEALED_CONFIG_REQUEST_LEN);
    }

    #[test]
    fn pings_round_trip() {
        let command: DashboardCommand =
            serde_json::from_str(r#"{"type":"ping","deviceId":"m1","nonce":"7"}"#).unwrap();
        assert!(matches!(command, DashboardCommand::Ping { .. }));
        let json = serde_json::to_value(DeviceCommand::Ping { viewer: 3, nonce: "7".into() }).unwrap();
        assert_eq!(json, serde_json::json!({"type":"ping","viewer":3,"nonce":"7"}));
        let message: DeviceMessage = serde_json::from_str(r#"{"type":"pong","viewer":3,"nonce":"7"}"#).unwrap();
        assert!(matches!(message, DeviceMessage::Pong { viewer: 3, .. }));
        let json = serde_json::to_value(DashboardEvent::Pong { device_id: "m1".into(), nonce: "7".into() }).unwrap();
        assert_eq!(json, serde_json::json!({"type":"pong","deviceId":"m1","nonce":"7"}));
    }

    #[test]
    fn quality_round_trips() {
        let command: DashboardCommand =
            serde_json::from_str(r#"{"type":"quality","deviceId":"m1","sealed":"AAAA"}"#).unwrap();
        assert!(matches!(command, DashboardCommand::Quality { .. }));
        let json = serde_json::to_value(DeviceCommand::Bitrate { bitrate: 2_000_000 }).unwrap();
        assert_eq!(json, serde_json::json!({"type":"bitrate","bitrate":2_000_000}));
        let message: DeviceMessage =
            serde_json::from_str(r#"{"type":"quality","preset":"auto","bitrate":4000000,"fps":60}"#).unwrap();
        assert!(matches!(message, DeviceMessage::Quality { preset: Preset::Auto, bitrate: 4_000_000, fps: 60 }));
        assert!(serde_json::from_str::<DeviceMessage>(r#"{"type":"quality","preset":"x","bitrate":1,"fps":1}"#).is_err());
        let event = DashboardEvent::Quality { device_id: "m1".into(), preset: Preset::Low, bitrate: 1_000_000, fps: 30 };
        assert_eq!(
            serde_json::to_value(event).unwrap(),
            serde_json::json!({"type":"quality","deviceId":"m1","preset":"low","bitrate":1_000_000,"fps":30})
        );
    }

    #[test]
    fn displays_round_trip() {
        let command: DashboardCommand =
            serde_json::from_str(r#"{"type":"display","deviceId":"m1","sealed":"AAAA"}"#).unwrap();
        assert!(matches!(command, DashboardCommand::Display { .. }));
        let list = r#"[{"id":"DISPLAY2","x":-1920,"y":0,"width":1920,"height":1080,"primary":false}]"#;
        let message: DeviceMessage =
            serde_json::from_str(&format!(r#"{{"type":"displays","displays":{list},"current":"DISPLAY2"}}"#)).unwrap();
        let DeviceMessage::Displays { displays, current } = message else { panic!("{message:?}") };
        assert_eq!(
            serde_json::to_value(DashboardEvent::Displays { device_id: "m1".into(), displays, current }).unwrap(),
            serde_json::json!({
                "type": "displays",
                "deviceId": "m1",
                "displays": serde_json::from_str::<serde_json::Value>(list).unwrap(),
                "current": "DISPLAY2",
            })
        );
    }

    #[test]
    fn the_longest_text_input_fits() {
        // 16 UTF-16 units of three-byte characters, the most a machine
        // takes in one event, with the counter and the tag.
        let json = format!(r#"{{"kind":"text","text":"{}"}}"#, "€".repeat(16));
        assert!(BASE64.encode(vec![0u8; 8 + json.len() + 16]).len() <= MAX_SEALED_INPUT_LEN);
    }

    #[test]
    fn sas_round_trips() {
        let command: DashboardCommand =
            serde_json::from_str(r#"{"type":"sas","deviceId":"m1","sealed":"AAAA"}"#).unwrap();
        assert!(matches!(command, DashboardCommand::Sas { .. }));
        let json = serde_json::to_value(DeviceCommand::Sas { viewer: 7, sealed: "x".into() }).unwrap();
        assert_eq!(json, serde_json::json!({"type":"sas","viewer":7,"sealed":"x"}));
        let message: DeviceMessage = serde_json::from_str(r#"{"type":"sas","viewer":3,"sealed":"y"}"#).unwrap();
        assert!(matches!(message, DeviceMessage::Sas { viewer: 3, .. }));
        let event = DashboardEvent::Sas { device_id: "m1".into(), sealed: "y".into() };
        assert_eq!(serde_json::to_value(event).unwrap(), serde_json::json!({"type":"sas","deviceId":"m1","sealed":"y"}));
        // The request is only a counter and a tag.
        assert_eq!(BASE64.encode([0u8; 8 + 16]).len(), MAX_SEALED_SAS_LEN);
    }

    #[test]
    fn end_process_round_trips() {
        let command: DashboardCommand =
            serde_json::from_str(r#"{"type":"end_process","deviceId":"m1","sealed":"AAAA"}"#).unwrap();
        assert!(matches!(command, DashboardCommand::EndProcess { .. }));
        let json = serde_json::to_value(DeviceCommand::EndProcess { viewer: 7, sealed: "x".into() }).unwrap();
        assert_eq!(json, serde_json::json!({"type":"end_process","viewer":7,"sealed":"x"}));
        let message: DeviceMessage =
            serde_json::from_str(r#"{"type":"end_process","viewer":3,"sealed":"y"}"#).unwrap();
        assert!(matches!(message, DeviceMessage::EndProcess { viewer: 3, .. }));
        let event = DashboardEvent::EndProcess { device_id: "m1".into(), sealed: "y".into() };
        assert_eq!(
            serde_json::to_value(event).unwrap(),
            serde_json::json!({"type":"end_process","deviceId":"m1","sealed":"y"})
        );
        // The longest request the dashboard seals fits: the largest PID and
        // a start time in milliseconds.
        let largest = r#"{"pid":4294967295,"started":-9223372036854775808}"#;
        assert!(BASE64.encode(vec![0u8; 8 + largest.len() + 16]).len() <= MAX_SEALED_END_PROCESS_LEN);
    }

    #[test]
    fn frames_say_when_they_were_captured() {
        let mut frame = vec![2, 1];
        frame.extend_from_slice(&1_234_567_i64.to_le_bytes());
        frame.push(9);
        assert_eq!(timestamp_us(&frame), Some(1_234_567));
        assert_eq!(timestamp_us(&frame[..9]), None);
    }

    #[test]
    fn oversized_statements_are_refused() {
        let view = SignedView { statement: "x".repeat(MAX_STATEMENT_LEN + 1), signature: String::new() };
        assert!(view.decode().is_none());
        let view = SignedView { statement: "ok".into(), signature: "not base64!".into() };
        assert!(view.decode().is_none());
    }
}
