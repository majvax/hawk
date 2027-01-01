//! The functions and types Dart sees (flutter_rust_bridge reads this file).

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow};
use flutter_rust_bridge::frb;
use hawk_client::account::Identity;
use hawk_client::api::{Api, ApiError, LogIn, Method, PendingLogIn, RelayAddress, SignUp, Who, invite_token};
use hawk_client::client::{Client as Connection, Settings};
use hawk_client::crypto::{fingerprint, from_base64, to_base64};
use hawk_client::enrollment::Code;
use hawk_client::files::{Files, write_whole};
use hawk_client::fleet::{Kind, Permissions};
use hawk_client::fleets::{self, FleetError, KeyTerms, List};
use hawk_client::protocol::{self, Command, InputEvent};
use hawk_client::results::{Handed, Key, Part};
use hawk_client::saved;
use hawk_client::session::Request;
use hawk_client::setup_file::Contents;
use hawk_client::statement;
use hawk_client::tls::Pin;
use hawk_client::trust;
use hawk_client::vault;
use hawk_client::waiting::{self, Header, Mailbox};
use serde_json::json;

use crate::files;
use crate::frb_generated::StreamSink;
use crate::pictures;
use crate::update;
use crate::view::{self, SIGN_IN, Screen};

fn metrics_header(range: Option<String>) -> serde_json::Value {
    range.map_or(json!({}), |range| json!({ "range": range }))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Machine {
    pub id: String,
    pub name: String,
    pub hostname: String,
    /// The owner's address.
    pub owner: String,
    /// It's this account's own.
    pub mine: bool,
    /// The one it's in. None until whoever enrolled it has added it
    /// ([`Client::add_machine`]), and nobody has access before.
    pub fleet: Option<String>,
    /// What this account may do on it, by name, as the relay sees it
    /// (client/src/may.rs). The machine has the last word.
    pub permissions: Vec<String>,
    pub online: bool,
    /// On its way back from a restart it announced.
    pub restarting: bool,
    /// Whether there's a screen, and this account may watch it.
    pub can_view: bool,
    pub has_screen: bool,
    pub has_shell: bool,
    pub has_files: bool,
    /// Whether files can go to or from it, and this account may do something
    /// with them.
    pub can_use_files: bool,
    /// Whether it can have shells, and this account may open some.
    pub can_shell: bool,
    /// The kinds of script it runs for this account, while it's online.
    pub scripts: Vec<String>,
    /// Whether it takes these, and this account may ask for some of them.
    pub can_power: bool,
    pub can_sleep: bool,
    pub can_hibernate: bool,
    pub can_press_sas: bool,
    /// Whether it says which device its sound is taken from.
    pub lists_outputs: bool,
    pub version: Option<String>,
    /// The version it's ready to install; only the owner is told.
    pub update: Option<String>,
    /// Whether it measures its health.
    pub has_metrics: bool,
    /// Whether this account may read its config, or end processes.
    pub can_see_config: bool,
    pub can_end_processes: bool,
    /// Base64, as the relay has it. The one to trust is in the fleet's list:
    /// [`Client::machine_key`].
    pub public_key: Option<String>,
    /// Where it keeps the key: `tpm` or `software`. None if it must be enrolled
    /// again.
    pub key_storage: Option<String>,
    /// For [`Client::enrolled_with`], until it's in a fleet:
    /// what its one-time code is known by, and its proof that it had it.
    pub enroll_code: Option<String>,
    pub enroll_proof: Option<String>,
    /// And the top fleet the code was for.
    pub enroll_fleet: Option<String>,
    /// Since when it's online, as RFC 3339.
    pub connected_at: Option<String>,
    /// Unix seconds.
    pub last_seen: Option<i64>,
    /// Unix seconds, when a temporary share ends.
    pub access_ends: Option<i64>,
    /// The access ends with one visit.
    pub single_view: bool,
    /// What doesn't count yet there, for those who may see who has access.
    pub waiting: Vec<WaitingChange>,
    /// Who is watching; only the owner is told.
    pub watching: Option<Vec<String>>,
    /// What this account calls it, seen by nobody else. None from a relay
    /// that doesn't keep any.
    pub tags: Option<Vec<String>>,
}

/// A change to its fleet that lets people do more on a machine, which it waits
/// with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitingChange {
    pub number: i64,
    /// Unix seconds; None until someone at the machine accepts it.
    pub until: Option<i64>,
    /// The address of who made it, and of those it lets do more: some of them,
    /// if they're many.
    pub by: String,
    pub people: Vec<String>,
    /// The settings that let people do more, as in the fleet's list.
    pub settings: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AppEvent {
    Machines { machines: Vec<Machine> },
    /// The machine let us in, to do this. What its config says no to is off
    /// here: `shell` its terminals, `files`, `clipboard` and `pictures` on it,
    /// and `metrics` how it's doing.
    Watching { permissions: Vec<String>, shell: bool, clipboard: bool, pictures: bool, files: bool, metrics: bool },
    /// Whether input gets through; if not, ask for a code and step up.
    Elevated { elevated: bool },
    /// The picture's size, once it's known or when it changes.
    VideoSize { width: u32, height: u32 },
    /// The machine's displays, and the one it shows, or `all` for every one in
    /// one picture. Not told by an older one.
    Displays { displays: Vec<PcDisplay>, current: String },
    /// What the stream is encoded at: a preset, bits per second and frames per
    /// second. Not told by an older machine.
    Quality { preset: String, bitrate: u32, fps: u32 },
    /// Ctrl+Alt+Del was pressed, or why not.
    Sas { failure: Option<String> },
    /// The devices the machine can play on, and whose sound we hear: empty for
    /// its default. `sound` is whether the stream carries any.
    Outputs { outputs: Vec<SoundOutput>, selected: String, sound: bool, error: String },
    /// How the machine is doing, as JSON, by the ops of
    /// agent/windows/service/metrics.hpp.
    Metrics { op: u8, data: String },
    /// After [`Client::watch_numbers`], this one takes [`Client::ask_numbers`].
    /// It knows of nothing it was asked before.
    NumbersReady { machine: String },
    /// The same as [`AppEvent::Metrics`], from one of all the machines.
    Numbers { machine: String, op: u8, data: String },
    /// It has none for us, and why; without a reason, the relay is too old to
    /// pass them on.
    NoNumbers { machine: String, reason: Option<String> },
    /// Its config, as JSON: asked for, or as it is after a change.
    Config { config: String },
    /// Whether [`Client::end_process`] did, and if not why.
    ProcessEnded { pid: i64, name: String, failure: Option<String> },
    Stats { stats: Stats },
    /// From the machine's shells: an op, a JSON header and bytes, as in
    /// agent/windows/service/shell.hpp.
    Shell { op: u8, header: String, data: Vec<u8> },
    /// What came of [`Client::sign_in`]: the account by the name to ask for it
    /// with, or what's wrong.
    SignedIn { id: String, account: String, problem: Option<String> },
    /// The machine's drop folder, and what's on its way there and back.
    Files { files: FilesNow },
    /// The machine's clipboard: asked for, or pushed because its owner lets
    /// every copy made there go out. Empty when it holds no text.
    Clipboard { text: String, pushed: bool },
    /// The same for a picture, as PNG. One that was asked for and takes a while
    /// is announced.
    Picture { png: Vec<u8>, pushed: bool },
    PictureComing,
    /// The machine's clipboard has a picture that's too large to send.
    PictureTooLarge { pushed: bool },
    /// [`Client::paste_picture`]'s is on the machine's clipboard, or why not.
    PicturePasted { failure: Option<String> },
    /// This device can't show the video, and why.
    VideoFailed { reason: String },
    /// This device can't play the sound, and why. The video goes on.
    SoundFailed { reason: String },
    /// The machine being viewed went offline. Its view starts again by itself.
    Offline,
    /// The view was turned down, and why.
    Refused { reason: String },
    /// The machines follow, and the open view comes back.
    Connected,
    /// The link to the relay dropped; it's being made again.
    Reconnecting { reason: String },
    /// Someone's key, seen for the first time: keep it for [`Client::run`].
    OwnerSeen { email: String, key: String },
    /// The newest change to this fleet so far: keep its number for
    /// [`Client::run`].
    ListSeen { fleet: String, number: i64 },
    /// Back to signing in, and why. Nothing follows. Unless the session is
    /// `over`, it can still be resumed, say by a newer app.
    SignedOut { reason: String, over: bool },
}

/// From [`Client::run_scripts`]: the connection that scripts go over, beside
/// the one with the open view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptEvent {
    /// The machines, each time one changes.
    Machines { machines: Vec<Machine> },
    /// This one takes [`Client::send_script`], and knows of nothing it was
    /// asked before.
    Ready { machine: String },
    /// Whether that gets through; if not, ask for a code, step up, and
    /// [`Client::elevate_scripts`].
    Elevated { machine: String, elevated: bool },
    /// An op, a JSON header and bytes, as in agent/windows/service/scripts.hpp.
    Message { machine: String, op: u8, header: String, data: Vec<u8> },
    /// It went away. It's ready again once it's back.
    Ended { machine: String },
    /// It takes none from us, and why; without a reason, the relay is too old
    /// to pass them on.
    Refused { machine: String, reason: Option<String> },
    /// The link dropped; it's being made again. No machine is ready.
    Reconnecting,
    /// As [`AppEvent::OwnerSeen`].
    OwnerSeen { email: String, key: String },
    /// As [`AppEvent::ListSeen`].
    ListSeen { fleet: String, number: i64 },
}

/// The last second of the stream.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Stats {
    pub received: u32,
    pub shown: u32,
    pub kbps: u32,
    /// From a frame being decrypted to its picture being handed to the screen,
    /// on average.
    pub decode_ms: f64,
    /// To the machine and back, through the relay.
    pub round_trip_ms: Option<f64>,
    /// Sound received and not heard yet. None while the machine is quiet.
    pub sound_ms: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SoundOutput {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

/// One of a machine's displays: where it sits on the desktop, in pixels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PcDisplay {
    pub id: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub primary: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FilesNow {
    /// Whose drop folder it's about: `user`, or `account:NAME`.
    pub account: String,
    /// Those whose files they may do something with, once it was listed.
    pub accounts: Vec<OfferedAccount>,
    /// The drop folder's path there, once it was listed.
    pub dir: Option<String>,
    pub remote: Vec<RemoteFile>,
    /// Why the folder can't be listed.
    pub error: Option<String>,
    pub transfers: Vec<Transfer>,
    /// Whether files can go where they're let go on the screen.
    pub places: bool,
}

/// One of the machine's accounts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfferedAccount {
    pub id: String,
    /// None while nobody is signed in there.
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteFile {
    pub name: String,
    pub size: i64,
    /// Unix seconds.
    pub modified: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transfer {
    pub id: String,
    /// To the machine, rather than from it.
    pub up: bool,
    pub name: String,
    /// Whose folder it goes to or comes from.
    pub account: String,
    pub size: i64,
    pub moved: i64,
    pub state: TransferState,
    /// Why it failed.
    pub message: Option<String>,
    /// Whether one that failed can go on from where it stopped.
    pub retryable: bool,
    /// The name the machine gave it.
    pub saved_as: Option<String>,
    /// For one let go on the screen.
    pub placed: Option<Placed>,
}

/// Whether a file got where it was let go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Placed {
    Waiting,
    There,
    /// Why not: it's in the drop folder.
    Not(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferState {
    /// Until others are done.
    Queued,
    /// Read through before it's offered.
    Hashing,
    /// For the machine's answer.
    Waiting,
    Moving,
    /// Until the view is back.
    Interrupted,
    Done,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalFile {
    Path(String),
    /// Android's: open, and no longer the caller's to close.
    Descriptor(i32),
}

/// What a new machine is added with.
#[derive(Clone)]
pub struct Enrollment {
    /// Never for the relay.
    pub code: String,
    /// What the relay knows it by.
    pub hash: String,
    /// The one it's for: a top fleet, and the one inside, or that itself.
    pub fleet: String,
    pub into: String,
    /// What tells the machine so.
    pub fleet_binding: String,
    /// The top fleet's name, if this account has several and nobody said which
    /// it's for.
    pub fleet_name: Option<String>,
}

/// One top fleet, as its list has it (client/src/fleet.rs). Keys are base64,
/// and times Unix seconds.
#[frb]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fleet {
    pub id: String,
    /// The owner's key, and their address.
    pub owner: String,
    pub owner_address: String,
    /// This account's key, which it's in the groups by.
    pub me: String,
    /// That one, and those inside, at any depth.
    pub fleets: Vec<InnerFleet>,
    pub machines: Vec<ListedMachine>,
    pub groups: Vec<Group>,
    /// What takes a second person; None for nothing.
    pub second_person: Option<SecondPerson>,
    /// Those that aren't over, the oldest first.
    #[frb(default = "const []")]
    pub proposals: Vec<Proposal>,
    /// None if it isn't held out, or no more.
    pub offer: Option<Offer>,
    /// What machines add themselves with: a setup file's.
    #[frb(default = "const []")]
    pub keys: Vec<FleetKey>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FleetKey {
    pub id: String,
    pub name: String,
    /// The fleet they go in.
    pub into: String,
    /// Who made it: their key, and their address.
    pub by: String,
    pub by_address: String,
    /// For how many it is, and how many it added.
    pub machines: i64,
    pub used: i64,
    pub until: i64,
    /// Whether it still adds any.
    pub works: bool,
}

/// A setup file for many machines, just made.
#[derive(Clone)]
pub struct SetupFile {
    /// What's in it. It has the key: never for the relay.
    pub text: String,
    pub made: Made,
}

/// A top fleet, held out to who may be its next owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    /// Their key.
    pub to: String,
    pub address: String,
    /// Whether its owner is an administrator after that.
    pub stays: bool,
    pub until: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SecondPerson {
    /// Giving access to so many.
    pub machines: i64,
    /// After how many the owner may go ahead alone.
    pub hours: i64,
}

/// A large change that waits for a second person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposal {
    pub number: i64,
    /// Whose it is: their key.
    pub by: String,
    pub time: i64,
    /// As for [`Client::change_fleet`].
    pub kind: String,
    pub fields: HashMap<String, String>,
    /// Whether this account may, now.
    pub may_agree: bool,
    pub may_drop: bool,
    /// When whoever made it may go ahead by themselves; None if they can't.
    pub alone_from: Option<i64>,
}

/// Whether a change to a fleet counts now, or once somebody else agrees to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Made {
    Now,
    Proposed,
}

impl From<fleets::Made> for Made {
    fn from(made: fleets::Made) -> Self {
        match made {
            fleets::Made::Now => Self::Now,
            fleets::Made::Proposed => Self::Proposed,
        }
    }
}

#[frb]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InnerFleet {
    pub id: String,
    pub name: String,
    /// None for the top one.
    pub parent: Option<String>,
    /// What it says of its machines', and of those in the fleets inside that
    /// don't say otherwise; by name, `shell.enabled`.
    #[frb(default = "const []")]
    pub settings: Vec<FleetSetting>,
    /// With only permissions of its own, the groups from above that still reach
    /// it, by id. None while they all do.
    pub own: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FleetSetting {
    pub key: String,
    pub value: String,
    /// Whoever signed it says that it lets people do more.
    pub looser: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedMachine {
    pub id: String,
    pub fleet: String,
    /// As a fleet's.
    pub own: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub id: String,
    /// None for a share.
    pub name: Option<String>,
    pub permissions: Vec<String>,
    /// `fleet:ID`, with all that's in it, or `machine:ID`.
    pub covers: Vec<String>,
    pub people: Vec<Member>,
    /// A share that ends when they leave.
    pub once: bool,
    /// They did.
    pub used: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub person: String,
    pub address: String,
    /// None for right away.
    pub from: Option<i64>,
    /// None until they're taken out.
    pub until: Option<i64>,
}

/// Those that could be read, and why one couldn't.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fleets {
    pub all: Vec<Fleet>,
    pub problem: Option<String>,
}

/// `used` are the shares for one visit that had it.
fn fleet_shown(fleet: &hawk_client::fleet::Fleet, me: &str, used: &[String]) -> Fleet {
    let now = unix_seconds();
    let whole = |number: u64| i64::try_from(number).unwrap_or(i64::MAX);
    let kept = |own: &hawk_client::fleet::Own| own.as_ref().map(|kept| kept.iter().cloned().collect());
    let proposals = fleet.proposals.iter().filter(|(_, proposal)| now < proposal.ends()).map(|(number, proposal)| Proposal {
        number: whole(*number),
        by: proposal.by.clone(),
        time: proposal.time,
        kind: proposal.kind.clone(),
        fields: proposal.fields.clone().into_iter().collect(),
        may_agree: fleet.may_agree(*number, me, now),
        may_drop: fleet.may_drop(*number, me, now),
        alone_from: fleet.alone_from(*number),
    });
    let address = |person: &String| {
        let member = || fleet.groups.values().find_map(|group| Some(group.people.get(person)?.address.clone()));
        if *person == fleet.owner { Some(fleet.owner_address.clone()) } else { member() }
    };
    let keys = fleet.keys.iter().map(|(id, key)| FleetKey {
        id: id.clone(),
        name: key.name.clone(),
        into: key.into.clone(),
        by: key.by.clone(),
        by_address: address(&key.by).unwrap_or_else(|| "somebody who isn't in it any more".to_owned()),
        machines: whole(key.machines),
        used: whole(key.used),
        until: key.until,
        works: fleet.works(key, now),
    });
    let group = |(id, group): (&String, &hawk_client::fleet::Group)| Group {
        id: id.clone(),
        name: match &group.kind {
            Kind::Group { name } => Some(name.clone()),
            Kind::Share { .. } => None,
        },
        permissions: group.permissions.iter().map(str::to_owned).collect(),
        covers: group.covers.iter().map(ToString::to_string).collect(),
        people: group
            .people
            .iter()
            .map(|(person, member)| Member {
                person: person.clone(),
                address: member.address.clone(),
                from: member.from,
                until: member.until,
            })
            .collect(),
        once: matches!(group.kind, Kind::Share { once: Some(_) }),
        used: used.contains(id),
    };
    let inner = fleet.fleets.iter().map(|(id, inner)| InnerFleet {
        id: id.clone(),
        name: inner.name.clone(),
        parent: inner.parent.clone(),
        settings: inner
            .settings
            .iter()
            .map(|(key, setting)| FleetSetting {
                key: key.to_owned(),
                value: setting.value.clone(),
                looser: setting.looser,
            })
            .collect(),
        own: kept(&inner.own),
    });
    let machines = fleet.machines.iter().map(|(id, machine)| ListedMachine {
        id: id.clone(),
        fleet: machine.fleet.clone(),
        own: kept(&machine.own),
    });
    Fleet {
        id: fleet.id.clone(),
        owner: fleet.owner.clone(),
        owner_address: fleet.owner_address.clone(),
        me: me.to_owned(),
        fleets: inner.collect(),
        machines: machines.collect(),
        groups: fleet.groups.iter().map(group).collect(),
        second_person: fleet
            .second
            .map(|second| SecondPerson { machines: whole(second.machines), hours: second.hours }),
        proposals: proposals.collect(),
        offer: fleet.offer.as_ref().filter(|offer| now < offer.ends()).map(|offer| Offer {
            to: offer.to.clone(),
            address: offer.address.clone(),
            stays: offer.stays.is_some(),
            until: offer.ends(),
        }),
        keys: keys.collect(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerAction {
    Lock,
    SignOut,
    Sleep,
    Hibernate,
    Restart,
    ShutDown,
}

/// What a machine is opened for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wants {
    Screen,
    /// Its terminals and files: it captures nothing.
    Tools,
    /// How it's doing and its config: nobody is told that someone watches.
    Numbers,
}

impl From<Wants> for protocol::Wants {
    fn from(wants: Wants) -> Self {
        match wants {
            Wants::Screen => Self::Screen,
            Wants::Tools => Self::Tools,
            Wants::Numbers => Self::Numbers,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

/// Why the relay didn't do what [`Client::ask`] asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelayError {
    pub message: String,
    /// It wants a second factor proved again first: [`Client::step_up`].
    pub step_up: bool,
}

impl From<FleetError> for RelayError {
    fn from(error: FleetError) -> Self {
        match error {
            FleetError::Api(error) => error.into(),
            error => Self { step_up: false, message: error.to_string() },
        }
    }
}

impl From<ApiError> for RelayError {
    fn from(error: ApiError) -> Self {
        Self { step_up: matches!(error, ApiError::Refused { step_up: true, .. }), message: error.to_string() }
    }
}

/// A script the account keeps. Without a header and script, it's one that this
/// account's key doesn't open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedScript {
    pub id: String,
    pub version: i64,
    /// JSON.
    pub header: Option<String>,
    pub script: Option<String>,
}

/// What a machine is to seal a copy of a script's results with
/// (client/src/results.rs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandedKey {
    pub key: String,
    pub sealed: String,
}

/// How a script went, as its machine left it on the relay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultCopy {
    pub machine: String,
    pub run: String,
    /// What opens it, sealed for this account.
    pub key: String,
    /// JSON, as the machine tells it.
    pub about: String,
}

/// What to leave for a machine that's off, but for its id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftScript {
    pub name: String,
    pub language: String,
    pub minutes: u32,
    pub account: String,
    pub script: String,
}

/// One of this account's that a machine hasn't taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitingScript {
    pub machine: String,
    pub run: String,
    /// JSON, as a machine tells of a run; none if it doesn't open.
    pub about: Option<String>,
    /// Unix seconds: its last.
    pub until: i64,
    /// Why it came to nothing, if it did.
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitingScripts {
    pub scripts: Vec<WaitingScript>,
    /// The kinds of script each machine can be left while it's off.
    pub takes: HashMap<String, Vec<String>>,
    /// As [`AppEvent::OwnerSeen`]: keys by email.
    pub owners_seen: HashMap<String, String>,
}

/// One person's access to one machine. Times are Unix seconds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Share {
    pub id: String,
    /// Their public key, base64.
    pub person: String,
    pub address: String,
    pub permissions: Vec<String>,
    /// None for right away.
    pub from: Option<i64>,
    /// None until it's taken back.
    pub until: Option<i64>,
    /// It ends when they leave.
    pub once: bool,
    /// They did.
    pub used: bool,
}

fn to_give(machine: String, share: Share) -> Result<fleets::Share, RelayError> {
    let wrong = || RelayError { message: "that isn't something to allow".into(), step_up: false };
    let permissions = Permissions::parse(&share.permissions.join(",")).ok_or_else(wrong)?;
    let Share { id, person, address, from, until, once, .. } = share;
    Ok(fleets::Share { id, machine, person, address, permissions, from, until, once })
}

/// Who can have an account on a relay.
pub enum WhoCanJoin {
    /// Only with an invite link.
    Invited,
    /// Anyone, once somebody who runs the relay approves.
    Approved,
    Anyone,
}

/// An invite that can still be used.
pub struct Invite {
    /// It's for the account that manages the relay.
    pub grants_admin: bool,
    /// The only address it works for, if there's one.
    pub email: Option<String>,
}

/// The one a relay was set up for.
pub struct Company {
    /// Its fleet's.
    pub name: String,
    /// Each a fleet inside it.
    pub sites: Vec<String>,
}

/// What a relay says to whoever has no account yet.
pub struct Joining {
    pub who: WhoCanJoin,
    pub operators: OperatorsSee,
}

/// What those who run the relay are shown of people's machines.
pub struct OperatorsSee {
    /// Their names, and which are online.
    pub machines: bool,
    /// What's done on them.
    pub actions: bool,
}

/// What still has to happen before a new account can sign in.
pub struct Waits {
    /// Opening the link sent to its address.
    pub confirm: bool,
    pub approval: bool,
}

/// One relay, and the account signed in to it.
#[frb(opaque)]
pub struct Client {
    api: Arc<Api>,
    pin: Option<String>,
    pending: tokio::sync::Mutex<Option<Box<PendingLogIn>>>,
    identity: Mutex<Option<Identity>>,
    connection: Arc<Mutex<Option<Connection>>>,
    /// Another, for scripts: a machine keeps one view for each.
    scripts: Mutex<Option<Connection>>,
    /// As the relay last told of them.
    machines: Mutex<Vec<protocol::Machine>>,
    /// The fleets' lists of changes, as they were last read here, and the
    /// newest change each is known to have had, by id.
    lists: tokio::sync::Mutex<HashMap<String, List>>,
    seen: Mutex<HashMap<String, u64>>,
    /// Where to leave scripts, by machine: signed by it, and its key trusted.
    mailboxes: Mutex<HashMap<String, Mailbox>>,
    screen: Mutex<Screen>,
}

/// An owner's key that can't be read matches none: it isn't one never seen.
fn settings(owners: HashMap<String, String>, lists: HashMap<String, i64>) -> Settings {
    let owners = owners.into_iter().map(|(email, key)| (email, from_base64(&key).unwrap_or_default())).collect();
    let lists = lists.into_iter().map(|(fleet, number)| (fleet, u64::try_from(number).unwrap_or(0))).collect();
    Settings { owners, lists, ..Settings::default() }
}

fn unix_seconds() -> i64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    i64::try_from(now.as_secs()).unwrap_or(i64::MAX)
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Client {
    /// `pin` is the relay's key, for one with a self-signed certificate.
    #[frb(sync)]
    pub fn create(relay: String, pin: Option<String>) -> Result<Client> {
        Self::with(&relay, pin, None, None)
    }

    /// Signed in as when [`Client::session`] was called, if the session
    /// isn't over since: [`Client::run`] tells.
    #[frb(sync)]
    pub fn resume(session: String) -> Result<Client> {
        let kept: serde_json::Value = serde_json::from_str(&session).context("the kept session is broken")?;
        let text = |name: &str| kept[name].as_str().map(str::to_owned);
        let required = |name: &str| text(name).ok_or_else(|| anyhow!("the kept session is broken"));
        let key = |name: &str| from_base64(&required(name)?).map_err(|_| anyhow!("the kept session is broken"));
        let identity = Identity::from_pkcs8(&key("privateKey")?, &key("publicKey")?)
            .map_err(|_| anyhow!("the kept session is broken"))?;
        Self::with(&required("relay")?, text("pin"), Some(required("token")?), Some(identity))
    }

    fn with(relay: &str, pin: Option<String>, token: Option<String>, identity: Option<Identity>) -> Result<Client> {
        let parsed = pin.as_deref().map(|pin| Pin::parse(pin).ok_or_else(|| anyhow!("that pin isn't valid")));
        Ok(Self {
            api: Arc::new(Api::new(RelayAddress::parse(relay)?, parsed.transpose()?, token)?),
            pin,
            pending: tokio::sync::Mutex::new(None),
            identity: Mutex::new(identity),
            connection: Arc::default(),
            scripts: Mutex::default(),
            machines: Mutex::default(),
            lists: tokio::sync::Mutex::default(),
            seen: Mutex::default(),
            mailboxes: Mutex::default(),
            screen: Mutex::new(Screen::default()),
        })
    }

    /// For [`Client::resume`], between signing in and [`Client::run`]. Who
    /// has it is signed in and can prove to machines they're this account:
    /// only for the system's store for secrets ([`keep`]).
    #[frb(sync)]
    pub fn session(&self) -> Option<String> {
        let identity = lock(&self.identity);
        let (identity, token) = (identity.as_ref()?, self.api.token()?);
        let kept = serde_json::json!({
            "relay": self.api.relay().to_string(),
            "pin": self.pin,
            "token": token.as_str(),
            "privateKey": to_base64(identity.to_pkcs8()),
            "publicKey": to_base64(identity.public_key()),
        });
        Some(kept.to_string())
    }

    /// The relay's address, always written the same.
    #[frb(sync)]
    pub fn relay(&self) -> String {
        self.api.relay().to_string()
    }

    /// False for http://, which the app should warn about.
    #[frb(sync)]
    pub fn is_encrypted(&self) -> bool {
        self.api.relay().is_encrypted()
    }

    /// True when a code is needed next ([`Client::enter_code`]).
    pub async fn log_in(&self, email: String, password: String) -> Result<bool> {
        if let Some(reason) = view::incompatible(self.api.compatibility().await?) {
            return Err(anyhow!(reason));
        }
        match self.api.log_in(&email, &password).await? {
            LogIn::Done(signed_in) => {
                *lock(&self.identity) = Some(signed_in.identity);
                Ok(false)
            }
            LogIn::NeedsCode(pending) => {
                *self.pending.lock().await = Some(pending);
                Ok(true)
            }
        }
    }

    /// Whether the invite link can still be used; its relay is this client's.
    pub async fn check_invite(&self, link: String) -> Result<Invite> {
        let token = invite_token(&link)?;
        if let Some(reason) = view::incompatible(self.api.compatibility().await?) {
            return Err(anyhow!(reason));
        }
        let hawk_client::api::Invite { grants_admin, email } = self.api.invite(token).await?;
        Ok(Invite { grants_admin, email })
    }

    /// Whether people can make an account on this relay without an invite, and
    /// what those who run it will see.
    pub async fn joining(&self) -> Result<Joining> {
        if let Some(reason) = view::incompatible(self.api.compatibility().await?) {
            return Err(anyhow!(reason));
        }
        let joining = self.api.joining().await?;
        Ok(Joining {
            who: match joining.who {
                Who::Invited => WhoCanJoin::Invited,
                Who::Approved => WhoCanJoin::Approved,
                Who::Anyone => WhoCanJoin::Anyone,
            },
            operators: OperatorsSee { machines: joining.operators.machines, actions: joining.operators.actions },
        })
    }

    /// Makes the account the invite link is for, or one without a link where
    /// people can join. Signs in to it, or says what it waits for. `note` is
    /// for whoever approves it.
    pub async fn sign_up(
        &self,
        link: Option<String>,
        email: String,
        password: String,
        note: Option<String>,
    ) -> Result<Option<Waits>> {
        let invite = link.as_deref().map(invite_token).transpose()?;
        match self.api.sign_up(invite, &email, &password, note.as_deref()).await? {
            SignUp::Done(signed_in) => {
                *lock(&self.identity) = Some(signed_in.identity);
                Ok(None)
            }
            SignUp::Waits(waits) => Ok(Some(Waits { confirm: waits.confirm, approval: waits.approval })),
        }
    }

    pub async fn enter_code(&self, code: String) -> Result<()> {
        let mut pending = self.pending.lock().await;
        let waiting = pending.as_ref().ok_or_else(|| anyhow!("sign in first"))?;
        let signed_in = self.api.finish_log_in(waiting, &code).await?;
        *lock(&self.identity) = Some(signed_in.identity);
        *pending = None;
        Ok(())
    }

    /// Connects, once after signing in, and stays connected. Reports through
    /// `events` until [`AppEvent::SignedOut`] or [`Client::log_out`].
    ///
    /// `owners` has the keys of [`AppEvent::OwnerSeen`], by email. A machine whose
    /// owner's key is another one is refused. `lists` has the numbers of
    /// [`AppEvent::ListSeen`], by fleet: a list that has gone back since is, too.
    pub async fn run(
        &self,
        owners: HashMap<String, String>,
        lists: HashMap<String, i64>,
        events: StreamSink<AppEvent>,
    ) {
        let Some(identity) = lock(&self.identity).clone() else {
            let _ = events.add(AppEvent::SignedOut { reason: "sign in first".into(), over: true });
            return;
        };
        let settings = settings(owners, lists);
        lock(&self.seen).clone_from(&settings.lists);
        let (connection, news) = Connection::start(self.api.clone(), identity, settings);
        *lock(&self.connection) = Some(connection);
        view::run(news, &self.connection, &self.screen, &self.machines, |event| events.add(event).is_ok()).await;
        *lock(&self.connection) = None;
    }

    /// Connects once more, for scripts, until [`Client::stop_scripts`].
    /// `owners` and `lists` as for [`Client::run`].
    pub async fn run_scripts(
        &self,
        owners: HashMap<String, String>,
        lists: HashMap<String, i64>,
        events: StreamSink<ScriptEvent>,
    ) {
        let Some(identity) = lock(&self.identity).clone() else { return };
        let (connection, news) = Connection::start(self.api.clone(), identity, settings(owners, lists));
        *lock(&self.scripts) = Some(connection);
        view::run_scripts(news, |event| events.add(event).is_ok()).await;
    }

    /// Machines go on with what they have.
    #[frb(sync)]
    pub fn stop_scripts(&self) {
        *lock(&self.scripts) = None;
    }

    /// The machines to reach, each whenever it's online.
    #[frb(sync)]
    pub fn reach_scripts(&self, machines: Vec<String>) {
        if let Some(scripts) = lock(&self.scripts).as_ref() {
            scripts.watch_shells(machines.into_iter().collect());
        }
    }

    /// To one of those that's [`ScriptEvent::Ready`]; lost otherwise.
    #[frb(sync)]
    pub fn send_script(&self, machine: String, op: u8, header: String, data: Vec<u8>) -> Result<()> {
        let header: serde_json::Value = serde_json::from_str(&header)?;
        if let Some(scripts) = lock(&self.scripts).as_ref() {
            scripts.tell_shells(&machine, op, header, data);
        }
        Ok(())
    }

    /// After [`Client::step_up`].
    #[frb(sync)]
    pub fn elevate_scripts(&self, machine: String) {
        if let Some(scripts) = lock(&self.scripts).as_ref() {
            scripts.elevate(&machine);
        }
    }

    /// Any of the relay's routes, with JSON both ways.
    pub async fn ask(&self, method: String, path: String, body: Option<String>) -> Result<String, RelayError> {
        let wrong = |message: &str| RelayError { message: message.to_owned(), step_up: false };
        let method = Method::from_bytes(method.as_bytes()).map_err(|_| wrong("not a method"))?;
        let body: Option<serde_json::Value> =
            body.map(|body| serde_json::from_str(&body)).transpose().map_err(|_| wrong("not JSON"))?;
        Ok(self.api.text(method, &path, body.as_ref()).await?)
    }

    /// Those the account keeps on the relay, in no order. None if it's too old
    /// to keep any.
    pub async fn saved_scripts(&self) -> Result<Option<Vec<SavedScript>>, RelayError> {
        #[derive(serde::Deserialize)]
        struct Row {
            id: String,
            version: i64,
            sealed: String,
        }
        let rows: Vec<Row> = match self.api.get("/api/account/scripts").await {
            Err(ApiError::Refused { status: 404, .. }) => return Ok(None),
            rows => rows?,
        };
        let identity = self.identity()?;
        let open = |Row { id, version, sealed }| {
            let opened = from_base64(&sealed).and_then(|sealed| saved::open(&identity, &id, &sealed));
            let (header, script) = opened.ok().unzip();
            SavedScript { id, version, header, script }
        };
        Ok(Some(rows.into_iter().map(open).collect()))
    }

    /// `header` is JSON (client/src/saved.rs). `replaces` is the version
    /// it was made from; none for a new one. False if that isn't the latest any
    /// more.
    pub async fn save_script(
        &self,
        id: String,
        header: String,
        script: String,
        replaces: Option<i64>,
    ) -> Result<bool, RelayError> {
        let sealed = to_base64(&saved::seal(&self.identity()?, &id, &header, &script));
        let body = json!({ "sealed": sealed, "replaces": replaces });
        match self.api.text(Method::PUT, &format!("/api/account/scripts/{id}"), Some(&body)).await {
            Err(ApiError::Refused { status: 409, .. }) => Ok(false),
            done => Ok(done.map(|_| true)?),
        }
    }

    /// For this machine alone.
    #[frb(sync)]
    pub fn hand_key(&self, machine: String) -> Result<HandedKey, RelayError> {
        let Handed { key, sealed } = Handed::new(&self.identity()?, &machine);
        Ok(HandedKey { key, sealed })
    }

    /// The copies that open, the newest first. None if the relay keeps none.
    pub async fn script_results(&self) -> Result<Option<Vec<ResultCopy>>, RelayError> {
        #[derive(serde::Deserialize)]
        struct Row {
            machine: String,
            run: String,
            key: String,
            about: String,
        }
        let rows: Vec<Row> = match self.api.get("/api/account/results").await {
            Err(ApiError::Refused { status: 404, .. }) => return Ok(None),
            rows => rows?,
        };
        let identity = self.identity()?;
        let open = |Row { machine, run, key, about }| {
            let opener = Key::unseal(&identity, &machine, &from_base64(&key).ok()?).ok()?;
            let about = opener.open(&run, Part::About, &from_base64(&about).ok()?).ok()?;
            Some(ResultCopy { machine, run, key, about: String::from_utf8(about).ok()? })
        };
        Ok(Some(rows.into_iter().filter_map(open).collect()))
    }

    /// The output that goes with one of those.
    pub async fn script_result(&self, copy: ResultCopy) -> Result<Vec<u8>, RelayError> {
        #[derive(serde::Deserialize)]
        struct Sealed {
            output: String,
        }
        let ResultCopy { machine, run, key, .. } = copy;
        let sealed: Sealed = self.api.get(&format!("/api/account/results/{machine}/{run}")).await?;
        let identity = self.identity()?;
        let open = || {
            let opener = Key::unseal(&identity, &machine, &from_base64(&key)?)?;
            opener.open(&run, Part::Output, &from_base64(&sealed.output)?)
        };
        open().map_err(|_| RelayError { message: "it isn't what the machine sealed".into(), step_up: false })
    }

    /// What waits for machines that are off, and which can be left any. None
    /// from a relay that's too old to hold any. `owners` as for
    /// [`Client::run`], which has to have told of the machines.
    pub async fn waiting_scripts(&self, owners: HashMap<String, String>) -> Result<Option<WaitingScripts>, RelayError> {
        #[derive(serde::Deserialize)]
        struct Address {
            machine: String,
            statement: String,
            signature: String,
        }
        #[derive(serde::Deserialize)]
        struct Row {
            machine: String,
            run: String,
            key: String,
            about: String,
            until: i64,
            problem: Option<String>,
        }
        #[derive(serde::Deserialize)]
        struct Listed {
            mailboxes: Vec<Address>,
            scripts: Vec<Row>,
        }
        let listed: Listed = match self.api.get("/api/account/waiting").await {
            Err(ApiError::Refused { status: 404, .. }) => return Ok(None),
            listed => listed?,
        };
        let identity = self.identity()?;
        let owners = settings(owners, HashMap::new()).owners;
        let (mut mailboxes, mut owners_seen) = (HashMap::new(), HashMap::new());
        let machines = lock(&self.machines).clone();
        for Address { machine, statement, signature } in listed.mailboxes {
            let Some(known) = machines.iter().find(|known| known.id == machine) else { continue };
            let pinned = owners.get(&known.owner_email).map(Vec::as_slice);
            let Some(fleet) = &known.fleet else { continue };
            // Without its list there's no telling whose key it is.
            let Ok(list) = self.list(fleet).await else { continue };
            let Ok(trusted) = trust::check(&identity, known, &list.fleet, pinned) else { continue };
            if let Some(key) = &trusted.first_seen_owner {
                owners_seen.insert(known.owner_email.clone(), to_base64(key));
            }
            let signed = statement::Signed { statement, signature };
            if let Some(mailbox) = Mailbox::read(&machine, trusted.key(), &signed) {
                mailboxes.insert(machine, mailbox);
            }
        }
        let open = |Row { machine, run, key, about, until, problem }| {
            let about = waiting::about(&identity, &machine, &run, &key, &about).ok().map(|about| about.to_string());
            WaitingScript { machine, run, about, until, problem }
        };
        let scripts = listed.scripts.into_iter().map(open).collect();
        let takes = mailboxes.iter().map(|(machine, mailbox)| (machine.clone(), mailbox.scripts.clone())).collect();
        *lock(&self.mailboxes) = mailboxes;
        Ok(Some(WaitingScripts { scripts, takes, owners_seen }))
    }

    /// Leaves one on the relay for a machine that's off, until then (unix
    /// seconds): one of those [`Client::waiting_scripts`] said takes some.
    pub async fn leave_script(
        &self,
        machine: String,
        run: String,
        script: LeftScript,
        until: i64,
    ) -> Result<(), RelayError> {
        let wrong = |message: &str| RelayError { message: message.to_owned(), step_up: false };
        let mailbox = lock(&self.mailboxes).get(&machine).cloned();
        let mailbox = mailbox.ok_or_else(|| wrong("It's off, and hasn't said where to leave scripts for it."))?;
        let LeftScript { name, language, minutes, account, script } = script;
        let header = Header { name, language, minutes, account: Some(account), copy: None };
        let left = waiting::leave(&self.identity()?, &mailbox, &run, &header, script.as_bytes(), unix_seconds() * 1000, until)
            .map_err(|_| wrong("It couldn't be sealed for that machine."))?;
        self.api.text(Method::PUT, &format!("/api/machines/{machine}/waiting/{run}"), Some(&left)).await?;
        Ok(())
    }

    /// Signs out every other session. The account's key stays the same.
    pub async fn change_password(&self, email: String, current: String, next: String) -> Result<(), RelayError> {
        Ok(self.api.change_password(&email, &current, &next).await?)
    }

    /// What the relay takes as the password where it wants one.
    pub async fn auth_key(&self, email: String, password: String) -> Result<String, RelayError> {
        Ok(self.api.auth_key(&email, &password).await?.to_string())
    }

    fn identity(&self) -> Result<Identity, RelayError> {
        let missing = || RelayError { message: "sign in first".into(), step_up: false };
        lock(&self.identity).clone().ok_or_else(missing)
    }

    /// This account's own, for others to compare.
    #[frb(sync)]
    pub fn own_fingerprint(&self) -> Result<String> {
        Ok(fingerprint(lock(&self.identity).as_ref().ok_or_else(|| anyhow!("sign in first"))?.public_key()))
    }

    /// That fleet as of now.
    async fn list(&self, fleet: &str) -> Result<List, RelayError> {
        let mut lists = self.lists.lock().await;
        let seen = lock(&self.seen).get(fleet).copied().unwrap_or(0);
        let list = fleets::read(&self.api, fleet, lists.get(fleet).cloned(), seen).await?;
        lists.insert(fleet.to_owned(), list.clone());
        self.learn(&list);
        Ok(list)
    }

    /// This account's own. `email` is its address.
    async fn own_list(&self, email: &str) -> Result<List, RelayError> {
        let list = fleets::own(&self.api, &self.identity()?, email, unix_seconds()).await?;
        if lock(&self.seen).get(&list.fleet.id).is_some_and(|seen| list.fleet.number < *seen) {
            return Err(FleetError::Older.into());
        }
        self.learn(&list);
        Ok(list)
    }

    /// Signs a change to it and has the relay keep it.
    async fn change(&self, mut list: List, kind: &str, fields: &[(&str, &str)]) -> Result<Made, RelayError> {
        let made = fleets::change(&self.api, &self.identity()?, &mut list, unix_seconds(), kind, fields).await?;
        self.learn(&list);
        Ok(made.into())
    }

    fn learn(&self, list: &List) {
        lock(&self.seen).insert(list.fleet.id.clone(), list.fleet.number);
        if let Some(connection) = lock(&self.connection).as_ref() {
            connection.learn(list.clone());
        }
    }

    /// A new one-time code, for the relay to be told of: only its hash and
    /// the binding go there. It's for the fleet `into`, in the top one
    /// `fleet`. Without those it's for this account's own, made if there's
    /// none yet; `email` is its address.
    pub async fn new_enrollment(
        &self,
        email: String,
        fleet: Option<String>,
        into: Option<String>,
    ) -> Result<Enrollment, RelayError> {
        let list = match &fleet {
            Some(fleet) => self.list(fleet).await?,
            None => self.own_list(&email).await?,
        };
        // Another was handed over to them.
        let several = fleet.is_none() && fleets::all(&self.api).await?.iter().filter(|entry| entry.mine).count() > 1;
        let fleet_name = if several { list.fleet.fleets.get(&list.fleet.id).map(|top| top.name.clone()) } else { None };
        let code = Code::generate();
        let fleet_binding = code.fleet_binding(&list.first.statement);
        let into = into.unwrap_or_else(|| list.fleet.id.clone());
        Ok(Enrollment { code: code.to_string(), hash: code.hash(), fleet: list.fleet.id, into, fleet_binding, fleet_name })
    }

    /// Makes a setup file that adds up to `machines` to the fleet `into`, in the
    /// top one `fleet`, until then. `settings` are what a new machine allows, by
    /// the names its config has, and `relay` the address as hawk-setup takes it.
    #[allow(clippy::too_many_arguments)]
    pub async fn new_setup_file(
        &self,
        fleet: String,
        into: String,
        name: String,
        machines: i64,
        until: i64,
        settings: HashMap<String, String>,
        relay: String,
    ) -> Result<SetupFile, RelayError> {
        let mut list = self.list(&fleet).await?;
        let pin = fleets::relay_pin(&self.api, &list).await?;
        let terms = KeyTerms { name, into, machines: machines.unsigned_abs(), until };
        let (key, made) = fleets::add_key(&self.api, &self.identity()?, &mut list, unix_seconds(), &terms).await?;
        self.learn(&list);
        let settings = settings.into_iter().collect();
        Ok(SetupFile { text: Contents::new(relay, pin, key.to_string(), until, settings).text(), made: made.into() })
    }

    /// Those this account is in.
    pub async fn fleets(&self) -> Result<Fleets, RelayError> {
        let me = to_base64(self.identity()?.public_key());
        let mut fleets = Fleets { all: Vec::new(), problem: None };
        for entry in fleets::all(&self.api).await? {
            match self.list(&entry.id).await {
                Ok(list) => fleets.all.push(fleet_shown(&list.fleet, &me, &entry.used)),
                Err(error) => fleets.problem = Some(error.message),
            }
        }
        Ok(fleets)
    }

    /// Makes this account's own, if there's none yet. `email` is its address.
    pub async fn start_fleet(&self, email: String) -> Result<(), RelayError> {
        self.own_list(&email).await.map(drop)
    }

    /// The company this account still has to make the fleet of, if the relay
    /// was set up for one.
    pub async fn company(&self) -> Result<Option<Company>, RelayError> {
        let company = fleets::company(&self.api).await?;
        Ok(company.map(|company| Company { name: company.name, sites: company.sites }))
    }

    /// Makes its fleet, with one inside for each site. `email` is this
    /// account's address.
    pub async fn set_up_company(&self, email: String, company: Company) -> Result<(), RelayError> {
        let company = hawk_client::company::Company { name: company.name, sites: company.sites };
        let list = fleets::set_up(&self.api, &self.identity()?, &email, &company, unix_seconds()).await?;
        self.learn(&list);
        Ok(())
    }

    /// They'd rather not.
    pub async fn forget_company(&self) -> Result<(), RelayError> {
        Ok(fleets::forget_company(&self.api).await?)
    }

    /// Signs a change to a fleet, by the names client/src/fleet.rs has for
    /// them: what the list wouldn't take isn't sent, and what takes a second
    /// person is proposed.
    pub async fn change_fleet(
        &self,
        fleet: String,
        kind: String,
        fields: Vec<(String, String)>,
    ) -> Result<Made, RelayError> {
        let fields: Vec<(&str, &str)> = fields.iter().map(|(name, value)| (&**name, &**value)).collect();
        self.change(self.list(&fleet).await?, &kind, &fields).await
    }

    /// Whether [`Client::change_fleet`] would only propose this, by the list
    /// as it was last read here.
    pub async fn takes_another(
        &self,
        fleet: String,
        kind: String,
        fields: Vec<(String, String)>,
    ) -> Result<bool, RelayError> {
        let fields: Vec<(&str, &str)> = fields.iter().map(|(name, value)| (&**name, &**value)).collect();
        let me = to_base64(self.identity()?.public_key());
        let lists = self.lists.lock().await;
        Ok(lists.get(&fleet).is_some_and(|list| list.fleet.takes_another(&me, unix_seconds(), &kind, &fields)))
    }

    /// Whether the machine with this key had that code, going by its proof.
    #[frb(sync)]
    pub fn enrolled_with(&self, code: String, key: String, proof: String) -> bool {
        Code::parse(&code).was_used_by(&key, &proof)
    }

    /// Writes a whole file, over one that's there.
    pub async fn write_file(&self, to: LocalFile, text: String) -> Result<()> {
        write_whole(files::local(to)?, text.as_bytes())
    }

    /// Puts a machine in the fleet `into`, in the top one `fleet`; `key` is
    /// known to be its own.
    pub async fn add_machine(
        &self,
        fleet: String,
        into: String,
        machine: String,
        key: String,
    ) -> Result<(), RelayError> {
        let fields = [("id", &*machine), ("key", &*key), ("into", &*into)];
        self.change(self.list(&fleet).await?, "add-machine", &fields).await.map(drop)
    }

    /// Takes it out, and with it everyone's access.
    pub async fn remove_machine(&self, fleet: String, machine: String) -> Result<(), RelayError> {
        self.change(self.list(&fleet).await?, "remove-machine", &[("id", &machine)]).await.map(drop)
    }

    /// The key a machine has in its fleet's list, base64. None if it isn't
    /// there.
    pub async fn machine_key(&self, fleet: String, machine: String) -> Result<Option<String>, RelayError> {
        Ok(self.list(&fleet).await?.fleet.machines.get(&machine).map(|listed| listed.key.clone()))
    }

    /// Who that machine is shared with, by address.
    pub async fn shares(&self, fleet: String, machine: String) -> Result<Vec<Share>, RelayError> {
        let list = self.list(&fleet).await?;
        let all = fleets::all(&self.api).await?;
        let used = all.into_iter().find(|entry| entry.id == fleet).map(|entry| entry.used).unwrap_or_default();
        let share = |share: fleets::Share| Share {
            used: used.contains(&share.id),
            id: share.id,
            person: share.person,
            address: share.address,
            permissions: share.permissions.iter().map(str::to_owned).collect(),
            from: share.from,
            until: share.until,
            once: share.once,
        };
        Ok(fleets::shares(&list.fleet, &machine).into_iter().map(share).collect())
    }

    /// Gives someone access to a machine, in place of the share with the same
    /// id if there is one.
    pub async fn share(&self, fleet: String, machine: String, share: Share) -> Result<Made, RelayError> {
        let share = to_give(machine, share)?;
        let mut list = self.list(&fleet).await?;
        let made = fleets::share(&self.api, &self.identity()?, &mut list, unix_seconds(), &share).await?;
        self.learn(&list);
        Ok(made.into())
    }

    /// As [`Client::takes_another`], for [`Client::share`].
    pub async fn share_takes_another(
        &self,
        fleet: String,
        machine: String,
        share: Share,
    ) -> Result<bool, RelayError> {
        let share = to_give(machine, share)?;
        let me = to_base64(self.identity()?.public_key());
        let lists = self.lists.lock().await;
        let Some(list) = lists.get(&fleet) else { return Ok(false) };
        let fields = share.fields(&list.fleet)?;
        let fields: Vec<_> = fields.iter().map(|(name, value)| (*name, value.as_str())).collect();
        Ok(list.fleet.takes_another(&me, unix_seconds(), "share", &fields))
    }

    /// Takes a share back.
    pub async fn unshare(&self, fleet: String, share: String) -> Result<(), RelayError> {
        self.change(self.list(&fleet).await?, "remove-group", &[("id", &share)]).await.map(drop)
    }

    /// For a new fleet, group or [`Share`].
    #[frb(sync)]
    pub fn new_id(&self) -> String {
        fleets::new_id()
    }

    /// For people to compare two keys by.
    #[frb(sync)]
    pub fn fingerprint(&self, key: String) -> Result<String> {
        Ok(fingerprint(&from_base64(&key)?))
    }

    /// Goes by this key for that person from now on: see [`Client::run`].
    #[frb(sync)]
    pub fn trust(&self, email: String, key: String) -> Result<()> {
        let key = from_base64(&key)?;
        if let Some(connection) = lock(&self.connection).as_ref() {
            connection.trust(&email, key);
        }
        Ok(())
    }

    /// Skips the wait before reconnecting, say because the app is back on
    /// the screen.
    #[frb(sync)]
    pub fn retry_now(&self) {
        for connection in [&*self.connection, &self.scripts] {
            if let Some(connection) = lock(connection).as_ref() {
                connection.retry_now();
            }
        }
    }

    /// Has it install [`Machine::update`], then restart its service.
    #[frb(sync)]
    pub fn install_update(&self, machine: String) {
        if let Some(connection) = lock(&self.connection).as_ref() {
            connection.install_update(&machine);
        }
    }

    #[frb(sync)]
    pub fn watch(&self, machine: String, wants: Wants) {
        lock(&self.screen).reset(wants == Wants::Screen);
        if let Some(connection) = lock(&self.connection).as_ref() {
            connection.open(&machine, wants.into());
        }
    }

    /// Turns the picture and sound of the open view on or off. The rest of it,
    /// its terminals too, goes on.
    #[frb(sync)]
    pub fn show_screen(&self, machine: String, shown: bool) {
        lock(&self.screen).show(shown);
        if let Some(connection) = lock(&self.connection).as_ref() {
            connection.open(&machine, if shown { Wants::Screen } else { Wants::Tools }.into());
        }
    }

    #[frb(sync)]
    pub fn stop(&self) {
        if let Some(connection) = lock(&self.connection).as_ref() {
            connection.stop();
        }
        lock(&self.screen).reset(false);
    }

    /// The machine's sound, in this view and the next ones.
    #[frb(sync)]
    pub fn mute(&self, muted: bool) {
        lock(&self.screen).muted.store(muted, Ordering::Relaxed);
    }

    fn input(&self, event: InputEvent) {
        view::act(&self.connection, move |view| view.input(&event));
    }

    /// A fraction of the screen, from its top left.
    #[frb(sync)]
    pub fn move_mouse(&self, x: f64, y: f64) {
        if x.is_finite() && y.is_finite() {
            self.input(InputEvent::MouseMove { x: x.clamp(0.0, 1.0), y: y.clamp(0.0, 1.0) });
        }
    }

    #[frb(sync)]
    pub fn press_button(&self, button: MouseButton, down: bool) {
        let button = match button {
            MouseButton::Left => protocol::MouseButton::Left,
            MouseButton::Right => protocol::MouseButton::Right,
            MouseButton::Middle => protocol::MouseButton::Middle,
        };
        self.input(InputEvent::MouseButton { button, down });
    }

    /// In notches; positive is up and right.
    #[frb(sync)]
    pub fn turn_wheel(&self, x: f64, y: f64) {
        #[allow(clippy::cast_possible_truncation)]
        let units = |notches: f64| (notches * f64::from(protocol::WHEEL_DELTA)).round() as i32;
        self.input(InputEvent::Wheel { dx: units(x), dy: units(y) });
    }

    /// `code` names the physical key, as `KeyboardEvent.code` does.
    #[frb(sync)]
    pub fn press_key(&self, code: String, down: bool) {
        self.input(InputEvent::Key { code, down });
    }

    #[frb(sync)]
    pub fn type_text(&self, text: String) {
        for event in InputEvent::text(&text) {
            self.input(event);
        }
    }

    /// A shortcut: the machine presses whichever key types `text`, one
    /// character, in its own layout, with `held` (as [`Client::press_key`] names
    /// them) down. Without Shift among them a letter goes lower case: a phone
    /// capitalising it mustn't make Ctrl+C into Ctrl+Shift+C.
    #[frb(sync)]
    pub fn press_shortcut(&self, text: String, held: Vec<String>) {
        if let Some(chord) = chord(&text, &held) {
            self.input(chord);
        }
    }

    /// Puts text on the machine's clipboard, 256 KB at most.
    #[frb(sync)]
    pub fn paste(&self, text: String) {
        view::act(&self.connection, move |view| view.paste(&text));
    }

    /// Puts a PNG on the machine's clipboard. Fails for one it wouldn't take;
    /// otherwise answered with [`AppEvent::PicturePasted`].
    pub fn paste_picture(&self, png: Vec<u8>) -> Result<()> {
        if let Some(problem) = pictures::problem(&png) {
            return Err(anyhow!(problem));
        }
        lock(&self.screen).pictures.as_mut().context("the machine doesn't take pictures now")?.paste(png);
        Ok(())
    }

    /// Answered with [`AppEvent::Clipboard`], or [`AppEvent::Picture`] and the
    /// others about pictures.
    #[frb(sync)]
    pub fn read_clipboard(&self) {
        view::act(&self.connection, |view| view.read_clipboard());
    }

    /// Shows that display to everyone watching. Answered with
    /// [`AppEvent::Displays`].
    #[frb(sync)]
    pub fn select_display(&self, id: String) {
        view::act(&self.connection, move |view| view.select_display(&id));
    }

    /// Encodes the stream at that preset, for everyone watching. Answered with
    /// [`AppEvent::Quality`].
    #[frb(sync)]
    pub fn select_quality(&self, preset: String) {
        view::act(&self.connection, move |view| view.request(Request::Quality, preset.as_bytes()));
    }

    #[frb(sync)]
    pub fn power(&self, action: PowerAction) {
        view::act(&self.connection, move |view| {
            view.power(match action {
                PowerAction::Lock => protocol::PowerAction::Lock,
                PowerAction::SignOut => protocol::PowerAction::SignOut,
                PowerAction::Sleep => protocol::PowerAction::Sleep,
                PowerAction::Hibernate => protocol::PowerAction::Hibernate,
                PowerAction::Restart => protocol::PowerAction::Restart,
                PowerAction::ShutDown => protocol::PowerAction::ShutDown,
            })
        });
    }

    /// Asks how the machine is doing. Answered with [`AppEvent::Metrics`].
    #[frb(sync)]
    pub fn ask_metrics(&self, op: u8, range: Option<String>) {
        let header = metrics_header(range);
        view::act(&self.connection, move |view| view.message(Request::Metrics, op, &header, &[]));
    }

    /// Has the machine watch its own numbers by these rules, as JSON. Only its
    /// owner's. Answered with [`AppEvent::Metrics`], as asking for them is.
    #[frb(sync)]
    pub fn set_alerts(&self, rules: String) {
        const SET_ALERTS: u8 = 6;
        let Ok(rules) = serde_json::from_str::<serde_json::Value>(&rules) else { return };
        view::act(&self.connection, move |view| {
            view.message(Request::Metrics, SET_ALERTS, &json!({ "rules": rules }), &[])
        });
    }

    /// Whether to have the numbers of every machine that's online and shares
    /// them, beside those of the open view.
    #[frb(sync)]
    pub fn watch_numbers(&self, wanted: bool) {
        if let Some(connection) = lock(&self.connection).as_ref() {
            connection.watch_numbers(wanted);
        }
    }

    /// Asks one of those how it's doing, as [`Client::ask_metrics`]. Answered
    /// with [`AppEvent::Numbers`].
    #[frb(sync)]
    pub fn ask_numbers(&self, machine: String, op: u8, range: Option<String>) {
        if let Some(connection) = lock(&self.connection).as_ref() {
            connection.ask_numbers(&machine, op, metrics_header(range));
        }
    }

    /// Answered with [`AppEvent::Config`].
    #[frb(sync)]
    pub fn read_config(&self) {
        view::act(&self.connection, |view| view.request(Request::ConfigGet, &[]));
    }

    /// Changes it: JSON with the `version` it was made against and the
    /// `changes`. Answered the same.
    #[frb(sync)]
    pub fn change_config(&self, change: String) {
        view::act(&self.connection, move |view| view.request(Request::ConfigSet, change.as_bytes()));
    }

    /// `started` tells it from another that got its number since. Answered
    /// with [`AppEvent::ProcessEnded`].
    #[frb(sync)]
    pub fn end_process(&self, pid: i64, started: i64) {
        let target = json!({ "pid": pid, "started": started }).to_string();
        view::act(&self.connection, move |view| view.request(Request::EndProcess, target.as_bytes()));
    }

    /// Asks what it can play on. Answered with [`AppEvent::Outputs`].
    #[frb(sync)]
    pub fn ask_outputs(&self) {
        view::act(&self.connection, |view| view.request(Request::AudioDevices, &[]));
    }

    /// Hears another of them, for everyone watching; empty for its default.
    /// Takes control. Answered the same.
    #[frb(sync)]
    pub fn select_output(&self, id: String) {
        view::act(&self.connection, move |view| view.request(Request::AudioSelect, id.as_bytes()));
    }

    /// Presses Ctrl+Alt+Del. Answered with [`AppEvent::Sas`].
    #[frb(sync)]
    pub fn press_sas(&self) {
        view::act(&self.connection, |view| view.send_sas());
    }

    /// The machine's drop folder, again. Answered, as all about files, with
    /// [`AppEvent::Files`].
    #[frb(sync)]
    pub fn list_files(&self) {
        self.files(|files| files.list());
    }

    /// Another account's folder from here on.
    #[frb(sync)]
    pub fn choose_files(&self, account: String) {
        self.files(|files| files.choose(account));
    }

    /// Transfers last until the view is left. It goes to the account that's
    /// chosen, or else to this one. Gives back the transfer's id.
    pub fn upload(&self, name: String, from: LocalFile, account: Option<String>) -> Result<String> {
        lock(&self.screen).files.as_ref().context("the machine isn't connected")?.upload(name, files::local(from)?, account)
    }

    /// Of a file in the drop folder. Gives back the transfer's id.
    pub fn download(&self, name: String, size: i64, to: LocalFile) -> Result<String> {
        lock(&self.screen).files.as_ref().context("the machine isn't connected")?.download(name, size.try_into()?, files::local(to)?)
    }

    #[frb(sync)]
    pub fn cancel_transfer(&self, id: String) {
        self.files(|files| files.cancel(id));
    }

    #[frb(sync)]
    pub fn retry_transfer(&self, id: String) {
        self.files(|files| files.retry(id));
    }

    /// Has uploads go where they were let go on the screen: fractions of the
    /// picture, as with the mouse. To be called right then.
    #[frb(sync)]
    pub fn place_transfers(&self, ids: Vec<String>, x: f64, y: f64) {
        self.files(|files| files.place(ids, x, y));
    }

    /// Takes one that's over off the list.
    #[frb(sync)]
    pub fn dismiss_transfer(&self, id: String) {
        self.files(|files| files.dismiss(id));
    }

    fn files(&self, act: impl FnOnce(&Files)) {
        if let Some(files) = &lock(&self.screen).files {
            act(files);
        }
    }

    /// To the machine's shells, as [`AppEvent::Shell`] is from them.
    #[frb(sync)]
    pub fn send_shell(&self, op: u8, header: String, data: Vec<u8>) -> Result<()> {
        let header: serde_json::Value = serde_json::from_str(&header)?;
        view::act(&self.connection, move |view| view.message(Request::Shell, op, &header, &data));
        Ok(())
    }

    /// To one of the machine's accounts, with its password: for its files, or
    /// else its shells. It counts until the view ends. Answered with
    /// [`AppEvent::SignedIn`].
    #[frb(sync)]
    pub fn sign_in(&self, files: bool, id: String, account: String, password: String) {
        let channel = if files { Request::File } else { Request::Shell };
        let header = serde_json::json!({ "id": id, "account": account });
        view::act(&self.connection, move |view| view.message(channel, SIGN_IN, &header, password.as_bytes()));
    }

    /// Proves the second factor again, then asks for input to get through.
    pub async fn step_up(&self, code: String) -> Result<()> {
        self.api.step_up(&code).await?;
        view::act(&self.connection, |view| Ok(Command::elevate(view.machine_id())));
        Ok(())
    }

    pub async fn log_out(&self) -> Result<()> {
        self.stop();
        self.stop_scripts();
        // Letting go of it closes the connection, which ends run().
        *lock(&self.connection) = None;
        *lock(&self.identity) = None;
        Ok(self.api.log_out().await?)
    }
}

/// None for what no key types.
fn chord(text: &str, held: &[String]) -> Option<InputEvent> {
    let modifiers = held.iter().fold(0, |all, code| {
        all | match code.as_str() {
            "ControlLeft" => protocol::MODIFIER_CTRL,
            "AltLeft" => protocol::MODIFIER_ALT,
            "ShiftLeft" => protocol::MODIFIER_SHIFT,
            "MetaLeft" => protocol::MODIFIER_WIN,
            _ => 0,
        }
    });
    let one = |text: &str| text.encode_utf16().count() == 1 && !text.contains(char::is_control);
    let lower = text.to_lowercase();
    let text = if modifiers & protocol::MODIFIER_SHIFT == 0 && one(&lower) { lower } else { text.to_owned() };
    one(&text).then_some(InputEvent::Chord { text, modifiers })
}

/// What [`keep`] kept last. Not on Android: there it's Kotlin's (Vault.kt).
pub async fn load_kept() -> Result<Option<String>> {
    Ok(vault::load("app").await?)
}

/// In the system's store for secrets, in place of what was there.
pub async fn keep(value: String) -> Result<()> {
    Ok(vault::store("app", Some(&value)).await?)
}

/// Who puts a new version of the app in place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdatesBy {
    Itself,
    PackageManager,
    /// Whoever unpacked it.
    Hand,
}

/// Where releases are told of. What's empty is as this app was built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateFeed {
    /// `stable` or `beta`.
    pub channel: String,
    pub url: String,
    /// What releases are signed with.
    pub public_key: String,
}

/// A newer version of the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppUpdate {
    pub version: String,
    /// A page about it.
    pub notes: Option<String>,
}

#[frb(sync)]
pub fn app_version() -> String {
    update::VERSION.to_owned()
}

#[frb(sync)]
pub fn updates_by() -> UpdatesBy {
    update::updates_by()
}

/// None if this is the newest one.
pub fn find_app_update(feed: UpdateFeed) -> Result<Option<AppUpdate>> {
    update::find(&feed)
}

/// Fetches it and checks it. Nothing is changed yet.
pub fn fetch_app_update(feed: UpdateFeed, version: String) -> Result<()> {
    update::fetch(&feed, &version)
}

/// Puts what was fetched in place. The app has to close right after.
#[frb(sync)]
pub fn install_app_update(restart: bool) -> Result<()> {
    update::install(restart)
}

/// In the browser; only `https`.
#[frb(sync)]
pub fn open_link(link: String) -> Result<()> {
    update::open_link(&link)
}

#[frb(init)]
pub fn init_app() {
    flutter_rust_bridge::setup_default_user_utils();
    // Which lets everything through: the WebSocket library alone would write
    // each message to the system's log.
    log::set_max_level(log::LevelFilter::Info);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shortcut_is_one_character_with_what_is_held() {
        let chord = |text: &str, held: &[&str]| {
            match chord(text, &held.iter().map(|&code| code.to_owned()).collect::<Vec<_>>()) {
                Some(InputEvent::Chord { text, modifiers }) => Some((text, modifiers)),
                _ => None,
            }
        };
        assert_eq!(chord("C", &["ControlLeft"]), Some(("c".to_owned(), protocol::MODIFIER_CTRL)));
        let both = protocol::MODIFIER_CTRL | protocol::MODIFIER_SHIFT;
        assert_eq!(chord("C", &["ControlLeft", "ShiftLeft"]), Some(("C".to_owned(), both)));
        assert_eq!(chord("é", &["AltLeft"]), Some(("é".to_owned(), protocol::MODIFIER_ALT)));
        for no_key in ["", "\n", "ab", "😀"] {
            assert_eq!(chord(no_key, &["ControlLeft"]), None);
        }
    }

    #[test]
    fn a_session_is_resumed_as_the_same_account() {
        let identity = Identity::generate();
        let key = identity.public_key().to_vec();
        let token = Some("token".to_owned());
        let client = Client::with("Relay.example.com", None, token, Some(identity)).unwrap();
        let session = client.session().unwrap();
        let resumed = Client::resume(session.clone()).unwrap();
        assert_eq!(resumed.relay(), "https://relay.example.com");
        assert_eq!(resumed.api.token().unwrap().as_str(), "token");
        assert_eq!(lock(&resumed.identity).as_ref().unwrap().public_key(), key);
        assert_eq!(resumed.session(), Some(session));
    }

    #[test]
    fn without_a_session_there_is_none_to_keep() {
        assert_eq!(Client::create("relay.example.com".into(), None).unwrap().session(), None);
        for broken in ["", "{}", "[]", r#"{"relay":"r","token":"t","privateKey":"AA==","publicKey":"AA=="}"#] {
            assert!(Client::resume(broken.into()).is_err());
        }
    }
}
