//! Live state: which machines are connected, which dashboards are open, what
//! each dashboard's user may access, and who is watching what. The database
//! is the source of truth for access; API handlers mirror every change into
//! the registry so open dashboards update (and lose access) immediately.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use bytes::Bytes;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use tokio::sync::mpsc;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use hawk_client::fleet::Permissions;
use hawk_client::may;
use hawk_client::statement::Signed;

use crate::access::{AccessLists, Address};
use crate::audit::{AuditLog, Client, Event, Kind, Use, ViewContext, ViewLog};
use crate::auth::{self, STEP_UP_WINDOW};
use crate::db::MachineRow;
use crate::metrics::{self, METRICS};
use crate::protocol::{
    AUDIO_DEVICES_PROTOCOL, CONFIG_PROTOCOL, DashboardEvent, DeviceCommand, END_PROCESS_PROTOCOL, IMAGE_CLIPBOARD_PROTOCOL, MachineView,
    DISPLAYS_PROTOCOL, Display, PING_PROTOCOL, POWER_PROTOCOL, QUALITY_PROTOCOL, SAS_PROTOCOL, SignedView, TEXT_INPUT_PROTOCOL, WaitingChange, feature, is_audio, is_keyframe, timestamp_us,
};
use crate::quality::{Meter, Preset, RateController, TICK_US};

pub type DashboardId = u64;

/// Changes to a fleet in one message to a machine: each can be 64 KB.
const CHANGES_AT_ONCE: usize = 32;

/// A fleet's changes as a machine is sent them. With nothing new there's one
/// that says so: only then does it let anyone in.
pub fn in_parts(changes: &[Signed]) -> impl Iterator<Item = DeviceCommand> {
    let parts = changes.len().div_ceil(CHANGES_AT_ONCE).max(1);
    let part = move |at: usize| changes.iter().skip(at * CHANGES_AT_ONCE).take(CHANGES_AT_ONCE).cloned().collect();
    (0..parts).map(move |at| DeviceCommand::FleetChanges { changes: part(at), more: at + 1 < parts })
}

fn has_clipboard(may: &Permissions) -> bool {
    may.has(may::CLIPBOARD_READ) || may.has(may::CLIPBOARD_PASTE)
}

/// What the relay pushes to a dashboard's socket task besides frames.
pub enum Outbound {
    Event(Box<DashboardEvent>),
    /// The session behind this dashboard ended (logout, account disabled):
    /// close the socket.
    Close,
    /// The relay is stopping: close the socket as going away, and the
    /// dashboard reconnects on its usual backoff.
    GoingAway,
}

/// What the relay pushes to a device's socket task.
pub enum DeviceOutbound {
    Command(DeviceCommand),
    /// Disconnect the device (machine removed, owner disabled, replaced by a
    /// newer connection with the same credential).
    Close(u16, &'static str),
}

/// A viewer with a share for one visit stopped watching. `immediate` when they
/// pressed stop; otherwise their dashboard went away, and the share is only
/// used up if they don't come back to it (see machines::spawn_single_view_watch).
pub struct ViewEnded {
    pub user_id: i64,
    pub machine_id: String,
    pub immediate: bool,
}

/// How a dashboard's socket task is reached, and who is behind it. Events
/// are rare and must not be lost, so their queue is unbounded; frames are
/// bounded so a slow viewer can't make the relay buffer video without limit.
pub struct DashboardHandle {
    pub events: mpsc::UnboundedSender<Outbound>,
    pub frames: mpsc::Sender<Bytes>,
    /// File and shell messages from machines: bounded like frames, and sent
    /// after both events and frames, so a download or a shell's output never
    /// holds up the picture. The machine keeps only a small window of each
    /// unacknowledged, so an honest one never fills it; what overflows is
    /// dropped, and the transfer stalls and is retried from where it got to.
    pub bulk: mpsc::Sender<DashboardEvent>,
    pub user_id: i64,
    pub session_id: i64,
    pub email: String,
    pub step_up: StepUp,
    /// Where the dashboard connected from, for the audit log.
    pub client: Client,
}

/// Where the session behind a dashboard stands on step-up: whether its
/// account has a second factor to prove, and when it last did.
#[derive(Debug, Clone, Copy, Default)]
pub struct StepUp {
    pub mfa: bool,
    pub at: Option<i64>,
}

impl StepUp {
    /// Whether control, files and shells may be opened right now.
    fn allows(self, now: i64) -> bool {
        !self.mfa || self.at.is_some_and(|at| now - at < STEP_UP_WINDOW)
    }
}

impl DashboardHandle {
    fn send(&self, event: DashboardEvent) {
        let _ = self.events.send(Outbound::Event(Box::new(event)));
    }
}

struct Dashboard {
    handle: DashboardHandle,
    /// Machines this dashboard's user may access, by machine id.
    access: HashMap<String, MachineRow>,
}

/// What a view is opened for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wants {
    /// The machine, with its screen if they may watch it.
    Screen,
    /// The machine without its screen, for now.
    Tools,
    /// Only its numbers and its config, or a script: that's not watching anyone.
    Numbers,
}

struct Viewer {
    frames: mpsc::Sender<Bytes>,
    email: String,
    // Whether this viewer watches the screen. One that may not, or has only
    // a terminal open, neither starts capture nor gets frames.
    video: bool,
    // Here for the machine's analytics or a script alone, like a page with
    // all the machines on it.
    numbers: bool,
    // Set for a new viewer and whenever its queue overflowed: a dropped
    // frame breaks every delta after it, so skip ahead to the next keyframe.
    awaiting_keyframe: bool,
    // Whether input, files and shells are passed on for this view: set when
    // the view starts or is elevated within the step-up window, and kept
    // until the view ends.
    elevated: bool,
    // What the audit log hears about this view.
    log: ViewLog,
}

struct Device {
    /// Distinguishes this connection from a newer one for the same machine.
    connection: u64,
    owner_id: i64,
    /// Where it connected from.
    address: Address,
    connected_at: OffsetDateTime,
    outbound: mpsc::UnboundedSender<DeviceOutbound>,
    viewers: HashMap<DashboardId, Viewer>,
    /// As the machine reports them: its release, and an update it holds.
    version: Option<String>,
    update_available: Option<String>,
    waiting: Vec<WaitingChange>,
    /// The protocol the machine said it speaks in its hello.
    protocol: u32,
    sleep: bool,
    hibernate: bool,
    scripts: Vec<String>,
    /// It said where to leave scripts for it, so it knows what to do with one.
    mailbox: bool,
    /// What the relay's clock measures frames' arrival from.
    epoch: Instant,
    stream: Stream,
}

/// A machine that's connected, for `hawk-relay machines`.
pub struct OnlineMachine {
    pub owner_id: i64,
    pub version: Option<String>,
    pub viewers: usize,
}

/// What the machine said its stream is encoded at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamQuality {
    pub preset: Preset,
    pub bitrate: u32,
    pub fps: u32,
}

/// The displays a machine shares, and the one its stream shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamDisplays {
    pub displays: Vec<Display>,
    pub current: String,
}

/// The machine's stream, while it captures: what it's encoded at, and on
/// Auto, the controller steering its bitrate and what it measures.
/// Everyone watching shares the one stream, so the slowest viewer's queue
/// is what counts. Forgotten when capture stops.
#[derive(Default)]
struct Stream {
    quality: Option<StreamQuality>,
    displays: Option<StreamDisplays>,
    controller: Option<RateController>,
    meter: Meter,
    next_tick_us: Option<i64>,
}

impl Stream {
    fn event(&self, device_id: &str) -> Option<DashboardEvent> {
        self.quality.map(|quality| DashboardEvent::Quality {
            device_id: device_id.to_owned(),
            preset: quality.preset,
            bitrate: quality.bitrate,
            fps: quality.fps,
        })
    }

    fn displays_event(&self, device_id: &str) -> Option<DashboardEvent> {
        self.displays.clone().map(|StreamDisplays { displays, current }| DashboardEvent::Displays {
            device_id: device_id.to_owned(),
            displays,
            current,
        })
    }
}

/// What a machine says about itself in its hello.
#[derive(Debug, Clone, Default)]
pub struct DeviceInfo {
    /// Its release, e.g. "1.0.0".
    pub version: Option<String>,
    /// The protocol it speaks; 0 for one older than the field.
    pub protocol: u32,
    /// Whether it can be put to sleep, and hibernated.
    pub sleep: bool,
    pub hibernate: bool,
    /// The kinds of script it runs.
    pub scripts: Vec<String>,
    /// The newest change to its fleet that it knows.
    pub fleet_number: u64,
    /// Where it connected from, as the relay sees it.
    pub address: Address,
}

/// How long a machine that said it's restarting shows as such before it's
/// simply offline. A restart with updates to install can take a while.
pub const RESTART_GRACE: i64 = 10 * 60;

impl Device {
    fn send(&self, command: DeviceCommand) {
        let _ = self.outbound.send(DeviceOutbound::Command(command));
    }

    fn stop_unwatched(&mut self) {
        if !self.viewers.values().any(|viewer| viewer.video) {
            self.send(DeviceCommand::StopCapture);
            self.stream = Stream::default();
        }
    }
}

/// What the machine sent for one of its viewers.
pub enum Answer {
    Accept {
        statement: String,
        signature: String,
        wrapped_key: String,
        clipboard: &'static str,
        files: bool,
        shell: bool,
        analytics: bool,
        clipboard_images: bool,
    },
    Reject { reason: String },
    StreamKey { wrapped_key: String },
    Clipboard { sealed: String },
    Pong { nonce: String },
    Sas { sealed: String },
    EndProcess { sealed: String },
    ClipboardImageReply { sealed: String },
}

#[derive(Default)]
struct Inner {
    devices: HashMap<String, Device>,
    /// Machines that said they're restarting: until when to show them so.
    /// Kept apart from `devices`, since they're mostly offline meanwhile.
    restarting: HashMap<String, i64>,
    dashboards: HashMap<DashboardId, Dashboard>,
    /// Where single-view endings are reported; unset in a registry that
    /// nothing listens to.
    view_ended: Option<mpsc::UnboundedSender<ViewEnded>>,
    /// Where views and what's done in them are recorded; unset likewise.
    audit: Option<Arc<AuditLog>>,
}

impl Inner {
    /// How many machines the account has open, in all its dashboards, but for
    /// that one. Not those it only has the numbers of.
    fn views_of(&self, user: i64, but: (DashboardId, &str)) -> usize {
        let theirs = |id: &DashboardId| self.dashboards.get(id).is_some_and(|dashboard| dashboard.handle.user_id == user);
        let views = self.devices.iter().flat_map(|(machine, device)| {
            device.viewers.iter().filter(|(_, viewer)| !viewer.numbers).map(move |(id, _)| (*id, machine.as_str()))
        });
        views.filter(|view| *view != but && theirs(&view.0)).count()
    }

    fn view(&self, row: &MachineRow) -> MachineView {
        let device = self.devices.get(&row.public_id);
        MachineView {
            id: row.public_id.clone(),
            name: row.name.clone(),
            hostname: row.hostname.clone(),
            owner_email: row.owner_email.clone(),
            owner: row.is_owner(),
            fleet: row.access.as_ref().map(|access| access.fleet.clone()),
            permissions: row
                .access
                .as_ref()
                .map(|access| access.permissions.iter().map(str::to_owned).collect())
                .unwrap_or_default(),
            online: device.is_some(),
            connected_at: device.map(|device| device.connected_at.format(&Rfc3339).unwrap_or_default()),
            last_seen_at: row.last_seen_at,
            key_storage: row.key_storage.clone(),
            access_expires_at: row.access.as_ref().and_then(|access| access.until),
            single_view: row.is_once(),
            viewers: row.has_permission(may::VIEWERS_SEE).then(|| {
                let mut emails: Vec<String> = device
                    .map(|device| {
                        let watching = device.viewers.values().filter(|viewer| !viewer.numbers);
                        watching.map(|viewer| viewer.email.clone()).collect()
                    })
                    .unwrap_or_default();
                emails.sort();
                emails.dedup();
                emails
            }),
            public_key: row.public_key.as_ref().map(|key| BASE64.encode(key)),
            enroll_code_hash: row.enroll_code_hash.as_ref().map(|hash| BASE64.encode(hash)),
            enroll_binding: row.enroll_binding.as_ref().map(|binding| BASE64.encode(binding)),
            enroll_fleet: row.enroll_fleet.clone(),
            version: device.filter(|_| row.has_permission(may::UPDATE)).and_then(|device| device.version.clone()),
            update_available: device
                .filter(|_| row.has_permission(may::UPDATE))
                .and_then(|device| device.update_available.clone()),
            waiting: device
                .filter(|_| row.has_permission(may::ACCESS_SEE))
                .map(|device| device.waiting.clone())
                .unwrap_or_default(),
            restarting: self.restarting.get(&row.public_id).is_some_and(|until| *until > auth::now()),
            power: row.may(Permissions::has_power)
                && row.has(feature::POWER)
                && device.is_some_and(|device| device.protocol >= POWER_PROTOCOL),
            sleep: row.has_permission(may::SLEEP) && device.is_some_and(|device| device.sleep),
            hibernate: row.has_permission(may::SLEEP) && device.is_some_and(|device| device.hibernate),
            audio_devices: row.has_permission(may::SOUND)
                && row.has(feature::AUDIO)
                && device.is_some_and(|device| device.protocol >= AUDIO_DEVICES_PROTOCOL),
            ping: device.is_some_and(|device| device.protocol >= PING_PROTOCOL),
            config: row.has_permission(may::CONFIG_SEE)
                && row.has(feature::CONFIG)
                && device.is_some_and(|device| device.protocol >= CONFIG_PROTOCOL),
            displays: row.has_permission(may::CONTROL)
                && row.has(feature::SCREEN)
                && device.is_some_and(|device| device.protocol >= DISPLAYS_PROTOCOL),
            quality: row.has_permission(may::CONTROL)
                && row.has(feature::SCREEN)
                && device.is_some_and(|device| device.protocol >= QUALITY_PROTOCOL),
            sas: row.has_permission(may::SAS)
                && row.has(feature::SAS)
                && device.is_some_and(|device| device.protocol >= SAS_PROTOCOL),
            text: row.has_permission(may::CONTROL)
                && row.has(feature::SCREEN)
                && device.is_some_and(|device| device.protocol >= TEXT_INPUT_PROTOCOL),
            end_process: row.may(|may| may.has_as_any(may::END_PROCESSES))
                && row.has(feature::METRICS)
                && device.is_some_and(|device| device.protocol >= END_PROCESS_PROTOCOL),
            features: row
                .features
                .as_ref()
                .map(|features| features.split_whitespace().map(str::to_owned).collect()),
            scripts: device.filter(|_| row.may(|may| may.has_as_any(may::SCRIPTS))).map(|device| device.scripts.clone()).unwrap_or_default(),
            tags: row.tags.clone(),
        }
    }

    /// Re-sends the machine to every dashboard that can access it.
    fn publish(&self, machine_id: &str) {
        for dashboard in self.dashboards.values() {
            if let Some(row) = dashboard.access.get(machine_id) {
                dashboard.handle.send(DashboardEvent::MachineUpdated { machine: self.view(row) });
            }
        }
    }

    /// Stops `dashboard` watching `machine_id`. The machine lets go of its
    /// input and rekeys the stream for whoever is left; the last viewer
    /// leaving stops capture. Returns whether it was watching.
    fn detach(&mut self, dashboard: DashboardId, machine_id: &str) -> bool {
        let Some(device) = self.devices.get_mut(machine_id) else { return false };
        let Some(left) = device.viewers.remove(&dashboard) else { return false };
        device.send(DeviceCommand::ViewerLeft { viewer: dashboard });
        if left.video {
            device.stop_unwatched();
        }
        if let Some(event) = left.log.ended(auth::now()) {
            self.record(event);
        }
        if !left.numbers {
            self.publish(machine_id); // the owner's viewer list changed
        }
        true
    }

    /// Queues an event for the audit log, never waiting for it.
    fn record(&self, event: Event) {
        if let Some(audit) = &self.audit {
            audit.record(event);
        }
    }

    /// Takes `machine_id` away from one dashboard.
    fn revoke_dashboard(&mut self, dashboard_id: DashboardId, machine_id: &str) {
        let Some(dashboard) = self.dashboards.get_mut(&dashboard_id) else { return };
        if dashboard.access.remove(machine_id).is_none() {
            return;
        }
        let was_viewing = self.detach(dashboard_id, machine_id);
        if let Some(dashboard) = self.dashboards.get(&dashboard_id) {
            if was_viewing {
                dashboard.handle.send(DashboardEvent::CaptureEnded { device_id: machine_id.to_owned() });
            }
            dashboard.handle.send(DashboardEvent::MachineRemoved { id: machine_id.to_owned() });
        }
    }

    fn remove_dashboard(&mut self, id: DashboardId) -> Option<Dashboard> {
        let dashboard = self.dashboards.remove(&id)?;
        for (machine_id, row) in &dashboard.access {
            if self.detach(id, machine_id) && row.is_once() {
                self.report_view_ended(dashboard.handle.user_id, machine_id, false);
            }
        }
        Some(dashboard)
    }

    fn report_view_ended(&self, user_id: i64, machine_id: &str, immediate: bool) {
        if let Some(view_ended) = &self.view_ended {
            let _ = view_ended.send(ViewEnded { user_id, machine_id: machine_id.to_owned(), immediate });
        }
    }

    fn close_dashboards_where(&mut self, predicate: impl Fn(&DashboardHandle) -> bool) {
        let ids: Vec<DashboardId> =
            self.dashboards.iter().filter(|(_, dashboard)| predicate(&dashboard.handle)).map(|(id, _)| *id).collect();
        for id in ids {
            if let Some(dashboard) = self.remove_dashboard(id) {
                let _ = dashboard.handle.events.send(Outbound::Close);
            }
        }
    }

    /// Drops a device connection and tells its viewers the stream ended.
    fn drop_device(&mut self, machine_id: &str) -> Option<Device> {
        let device = self.devices.remove(machine_id)?;
        let now = auth::now();
        for (dashboard_id, viewer) in &device.viewers {
            if let Some(dashboard) = self.dashboards.get(dashboard_id) {
                dashboard.handle.send(DashboardEvent::CaptureEnded { device_id: machine_id.to_owned() });
            }
            if let Some(event) = viewer.log.ended(now) {
                self.record(event);
            }
        }
        Some(device)
    }
}

#[derive(Default)]
pub struct Registry {
    inner: Mutex<Inner>,
    next_id: AtomicU64,
}

impl Registry {
    /// A registry that reports single-view endings to `view_ended`, and
    /// records views in `audit`.
    pub fn new(view_ended: mpsc::UnboundedSender<ViewEnded>, audit: Arc<AuditLog>) -> Self {
        Self {
            inner: Mutex::new(Inner { view_ended: Some(view_ended), audit: Some(audit), ..Inner::default() }),
            next_id: AtomicU64::new(0),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        // A panic while holding the lock leaves plain maps behind, which are
        // still consistent enough to keep serving.
        self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn next_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    // ---- devices ----------------------------------------------------------

    /// Registers an authenticated machine connection and returns its
    /// connection id. A previous connection for the same machine is closed.
    pub fn add_device(
        &self,
        machine_id: &str,
        owner_id: i64,
        info: DeviceInfo,
        outbound: mpsc::UnboundedSender<DeviceOutbound>,
    ) -> u64 {
        let connection = self.next_id();
        let mut inner = self.lock();
        if let Some(previous) = inner.drop_device(machine_id) {
            let _ = previous.outbound.send(DeviceOutbound::Close(1008, "replaced by a newer connection"));
        }
        let device = Device {
            connection,
            owner_id,
            address: info.address,
            connected_at: OffsetDateTime::now_utc(),
            outbound,
            viewers: HashMap::new(),
            version: info.version,
            update_available: None,
            waiting: Vec::new(),
            protocol: info.protocol,
            sleep: info.sleep,
            hibernate: info.hibernate,
            scripts: info.scripts,
            mailbox: false,
            epoch: Instant::now(),
            stream: Stream::default(),
        };
        inner.devices.insert(machine_id.to_owned(), device);
        inner.restarting.remove(machine_id); // it's back
        inner.publish(machine_id);
        connection
    }

    /// Unregisters a machine connection (if it's still the current one) and
    /// records when it was last seen.
    pub fn remove_device(&self, machine_id: &str, connection: u64, last_seen_at: i64) {
        let mut inner = self.lock();
        if inner.devices.get(machine_id).is_none_or(|device| device.connection != connection) {
            return;
        }
        inner.drop_device(machine_id);
        for dashboard in inner.dashboards.values_mut() {
            if let Some(row) = dashboard.access.get_mut(machine_id) {
                row.last_seen_at = Some(last_seen_at);
            }
        }
        inner.publish(machine_id);
    }

    /// Fans one video frame out to the machine's viewers without blocking: a
    /// viewer whose queue is full loses frames until the next keyframe.
    pub fn forward_frame(&self, machine_id: &str, frame: Bytes) {
        self.forward_frame_at(machine_id, frame, Instant::now());
    }

    /// The same, for a frame that arrived at `now`. On Auto, what it shows
    /// of the queues goes to the stream's meter, and once a tick the
    /// controller may tell the machine a new bitrate.
    fn forward_frame_at(&self, machine_id: &str, frame: Bytes, now: Instant) {
        let keyframe = is_keyframe(&frame);
        let audio = is_audio(&frame);
        let mut inner = self.lock();
        let Some(device) = inner.devices.get_mut(machine_id) else { return };
        let auto = device.stream.controller.is_some();
        for viewer in device.viewers.values_mut().filter(|viewer| viewer.video) {
            if audio {
                // Each packet stands alone: a lost one is a click, not a
                // broken picture, so it never waits for a keyframe.
                let _ = viewer.frames.try_send(frame.clone());
                continue;
            }
            if viewer.awaiting_keyframe && !keyframe {
                continue;
            }
            let dropped = viewer.frames.try_send(frame.clone()).is_err();
            viewer.awaiting_keyframe = dropped;
            if dropped {
                METRICS.frame_dropped();
            }
            if auto {
                let waiting = viewer.frames.max_capacity() - viewer.frames.capacity();
                device.stream.meter.queue(waiting, dropped);
            }
        }
        if !auto || audio {
            return;
        }
        let arrival_us = i64::try_from(now.saturating_duration_since(device.epoch).as_micros()).unwrap_or(i64::MAX);
        if let Some(timestamp) = timestamp_us(&frame) {
            device.stream.meter.frame(arrival_us, timestamp, frame.len());
        }
        let stream = &mut device.stream;
        let Some(due) = stream.next_tick_us else {
            stream.next_tick_us = Some(arrival_us + TICK_US);
            return;
        };
        if arrival_us < due {
            return;
        }
        let signals = stream.meter.take(arrival_us - due + TICK_US);
        stream.next_tick_us = Some(arrival_us + TICK_US);
        let Some(controller) = stream.controller.as_mut() else { return };
        let before = controller.target();
        let target = controller.tick(&signals);
        if target != before {
            device.send(DeviceCommand::Bitrate { bitrate: target });
        }
    }

    /// The machine says what its stream is encoded at now. On Auto, the
    /// controller starts from there, or carries on if that's where it had
    /// the machine; on anything else it stops. Everyone watching is told.
    pub fn set_quality(&self, machine_id: &str, connection: u64, quality: StreamQuality) {
        let mut inner = self.lock();
        let Some(device) = inner
            .devices
            .get_mut(machine_id)
            .filter(|device| device.connection == connection && device.protocol >= QUALITY_PROTOCOL)
        else {
            return;
        };
        let stream = &mut device.stream;
        stream.quality = Some(quality);
        if quality.preset != Preset::Auto {
            stream.controller = None;
        } else if stream.controller.is_none() {
            stream.controller = Some(RateController::new(quality.bitrate));
            stream.meter = Meter::default();
            stream.next_tick_us = None;
        } else if stream.controller.as_ref().is_some_and(|controller| controller.target() != quality.bitrate) {
            // Not what it was told (the machine started over): follow it.
            stream.controller = Some(RateController::new(quality.bitrate));
        }
        let Some(event) = stream.event(machine_id) else { return };
        let watchers: Vec<DashboardId> =
            device.viewers.iter().filter(|(_, viewer)| viewer.video).map(|(id, _)| *id).collect();
        for id in watchers {
            if let Some(dashboard) = inner.dashboards.get(&id) {
                dashboard.handle.send(event.clone());
            }
        }
    }

    // ---- dashboards -------------------------------------------------------

    /// Registers a dashboard with the machines its user may access, and
    /// queues its initial snapshot under the same lock, so no update can
    /// slip in before it.
    pub fn add_dashboard(&self, handle: DashboardHandle, machines: Vec<MachineRow>) -> DashboardId {
        let id = self.next_id();
        let mut inner = self.lock();
        let snapshot = machines.iter().map(|row| inner.view(row)).collect();
        handle.send(DashboardEvent::Snapshot { machines: snapshot, numbers: true });
        let access = machines.into_iter().map(|row| (row.public_id.clone(), row)).collect();
        inner.dashboards.insert(id, Dashboard { handle, access });
        id
    }

    /// The machine says which displays it shares and which one its stream
    /// shows now. Everyone watching is told.
    pub fn set_displays(&self, machine_id: &str, connection: u64, displays: StreamDisplays) {
        let mut inner = self.lock();
        let Some(device) = inner
            .devices
            .get_mut(machine_id)
            .filter(|device| device.connection == connection && device.protocol >= DISPLAYS_PROTOCOL)
        else {
            return;
        };
        device.stream.displays = Some(displays);
        let Some(event) = device.stream.displays_event(machine_id) else { return };
        let watchers: Vec<DashboardId> =
            device.viewers.iter().filter(|(_, viewer)| viewer.video).map(|(id, _)| *id).collect();
        for id in watchers {
            if let Some(dashboard) = inner.dashboards.get(&id) {
                dashboard.handle.send(event.clone());
            }
        }
    }

    /// Drops a dashboard and detaches it from everything it was watching.
    pub fn remove_dashboard(&self, id: DashboardId) {
        self.lock().remove_dashboard(id);
    }

    /// Closes the dashboards opened with this session (logout).
    pub fn close_session(&self, session_id: i64) {
        self.lock().close_dashboards_where(|handle| handle.session_id == session_id);
    }

    /// Closes the user's dashboards opened with any session but `keep`
    /// (signed out everywhere else, or the password changed).
    pub fn close_other_sessions(&self, user_id: i64, keep: i64) {
        self.lock().close_dashboards_where(|handle| handle.user_id == user_id && handle.session_id != keep);
    }

    /// Closes the user's dashboards that are open from somewhere they may no
    /// longer be.
    pub fn close_dashboards_from(&self, user_id: i64, refused: impl Fn(&Client) -> bool) {
        self.lock().close_dashboards_where(|handle| handle.user_id == user_id && refused(&handle.client));
    }

    /// The relay's address lists changed: closes what they no longer let in.
    pub fn close_refused(&self, access: &AccessLists) {
        let mut inner = self.lock();
        inner.close_dashboards_where(|handle| {
            let address = handle.client.ip.as_deref().and_then(|ip| ip.parse().ok());
            access.keeps_out(Address(address))
        });
        let refused = |(id, device): (&String, &Device)| access.keeps_machine_out(device.address).then(|| id.clone());
        for machine_id in inner.devices.iter().filter_map(refused).collect::<Vec<_>>() {
            if let Some(device) = inner.drop_device(&machine_id) {
                let _ = device.outbound.send(DeviceOutbound::Close(1008, "this relay no longer lets this address in"));
            }
            inner.publish(&machine_id);
        }
    }

    /// Account disabled: closes the user's dashboards and disconnects the
    /// machines they own.
    pub fn close_user(&self, user_id: i64) {
        let mut inner = self.lock();
        inner.close_dashboards_where(|handle| handle.user_id == user_id);
        let owned: Vec<String> = inner
            .devices
            .iter()
            .filter(|(_, device)| device.owner_id == user_id)
            .map(|(machine_id, _)| machine_id.clone())
            .collect();
        for machine_id in owned {
            if let Some(device) = inner.drop_device(&machine_id) {
                let _ = device.outbound.send(DeviceOutbound::Close(1008, "owner disabled"));
            }
            inner.publish(&machine_id);
        }
    }

    #[cfg(test)]
    pub fn start_view(&self, dashboard_id: DashboardId, machine_id: &str, join: SignedView, numbers: bool) -> bool {
        let wants = if numbers { Wants::Numbers } else { Wants::Screen };
        self.start_view_within(dashboard_id, machine_id, join, wants, 0)
    }

    /// The first viewer makes the machine start capturing; later viewers just
    /// attach to the stream. Either way the machine is handed the viewer's
    /// signed join request, and only streams to it once it has checked that
    /// against its fleet's list (see [`Registry::answer`]). Returns false if the
    /// machine is offline or this dashboard has no access to it. An account
    /// that has `most` machines open already (0 for no limit) is told so.
    pub fn start_view_within(
        &self,
        dashboard_id: DashboardId,
        machine_id: &str,
        join: SignedView,
        wants: Wants,
        most: u32,
    ) -> bool {
        let numbers = wants == Wants::Numbers;
        let mut inner = self.lock();
        let Some(dashboard) = inner.dashboards.get(&dashboard_id) else { return false };
        let Some(row) = dashboard.access.get(machine_id) else { return false };
        if !row.may(|may| if numbers { may.has_health() || may.has_shells() || may.has(may::CONFIG_SEE) } else { !may.is_empty() }) {
            return false;
        }
        if !numbers && most > 0 && inner.views_of(dashboard.handle.user_id, (dashboard_id, machine_id)) >= most as usize {
            let reason = format!(
                "your account has {most} machine{} open, the most this relay allows at once. Close one first",
                if most == 1 { "" } else { "s" }
            );
            dashboard.handle.send(DashboardEvent::ViewRejected { device_id: machine_id.to_owned(), reason });
            return true;
        }
        let video = wants == Wants::Screen && row.may_watch();
        let context = ViewContext::new(dashboard.handle.user_id, &dashboard.handle.client, row);
        // Owners looking at how their own machines do aren't news.
        let log = if numbers && row.is_owner() { ViewLog::quiet(context) } else { ViewLog::new(context) };
        let elevated = dashboard.handle.step_up.allows(auth::now());
        let viewer = Viewer {
            frames: dashboard.handle.frames.clone(),
            email: dashboard.handle.email.clone(),
            video,
            numbers,
            awaiting_keyframe: true,
            elevated,
            log,
        };
        let Some(device) = inner.devices.get_mut(machine_id) else { return false };
        // From the numbers to the machine itself: another view.
        let only_numbers = device.viewers.get(&dashboard_id).is_some_and(|viewer| viewer.numbers);
        let before = if only_numbers && !numbers { device.viewers.remove(&dashboard_id) } else { None };
        // Capture starts with the first viewer that watches the screen.
        let was_idle = video && !device.viewers.values().any(|viewer| viewer.video);
        // Asked again while already watching (a fresh key exchange): start
        // over from the next keyframe, and stay elevated if it was.
        let mut elevated = elevated;
        let mut took_control = None;
        device
            .viewers
            .entry(dashboard_id)
            .and_modify(|viewer| {
                viewer.video |= video;
                viewer.awaiting_keyframe = true;
                if elevated && !viewer.elevated {
                    took_control = Some(viewer.log.elevated());
                }
                viewer.elevated |= elevated;
                elevated = viewer.elevated;
            })
            .or_insert(viewer);
        if was_idle {
            device.send(DeviceCommand::StartCapture { audio: true });
        }
        device.send(DeviceCommand::ViewerJoin {
            viewer: dashboard_id,
            statement: join.statement,
            signature: join.signature,
        });
        let quality = if video { device.stream.event(machine_id) } else { None };
        let displays = if video { device.stream.displays_event(machine_id) } else { None };
        if let Some(dashboard) = inner.dashboards.get(&dashboard_id) {
            dashboard.handle.send(DashboardEvent::Elevation { device_id: machine_id.to_owned(), elevated });
            // A stream already running: what it's encoded at, for the stats.
            if let Some(quality) = quality {
                dashboard.handle.send(quality);
            }
            if let Some(displays) = displays {
                dashboard.handle.send(displays);
            }
        }
        if let Some(event) = before.and_then(|viewer| viewer.log.ended(auth::now())) {
            inner.record(event);
        }
        if let Some(event) = took_control {
            inner.record(event);
        }
        if !numbers {
            inner.publish(machine_id);
        }
        true
    }

    /// Turns the picture of this dashboard's view on or off; the rest of it,
    /// its terminals too, goes on. Nobody watching any more stops capture.
    pub fn show_screen(&self, dashboard_id: DashboardId, machine_id: &str, on: bool) {
        let mut inner = self.lock();
        let Some(dashboard) = inner.dashboards.get(&dashboard_id) else { return };
        let may = dashboard.access.get(machine_id).is_some_and(MachineRow::may_watch);
        let Some(device) = inner.devices.get_mut(machine_id) else { return };
        let Some(viewer) = device.viewers.get_mut(&dashboard_id).filter(|viewer| !viewer.numbers) else { return };
        if viewer.video == on || (on && !may) {
            return;
        }
        viewer.video = on;
        viewer.awaiting_keyframe = true;
        if !on {
            return device.stop_unwatched();
        }
        // Also when it captures already: this one waits for a keyframe.
        device.send(DeviceCommand::StartCapture { audio: true });
        let known = [device.stream.event(machine_id), device.stream.displays_event(machine_id)];
        if let Some(dashboard) = inner.dashboards.get(&dashboard_id) {
            known.into_iter().flatten().for_each(|event| dashboard.handle.send(event));
        }
    }

    /// What a machine that's about to be added says it has, for the
    /// dashboards already open.
    pub fn set_features(&self, machine_id: &str, features: Option<&str>) {
        for dashboard in self.lock().dashboards.values_mut() {
            if let Some(row) = dashboard.access.get_mut(machine_id) {
                row.features = features.map(str::to_owned);
            }
        }
    }

    /// Lets this dashboard's view of the machine pass on input, files and
    /// shells, if its session has proved a second factor within the window
    /// (or has none to prove). Answers with an elevation event either way;
    /// a refused one tells the dashboard to ask for a code.
    pub fn elevate(&self, dashboard_id: DashboardId, machine_id: &str) {
        let mut inner = self.lock();
        let Some(dashboard) = inner.dashboards.get(&dashboard_id) else { return };
        let allowed = dashboard.handle.step_up.allows(auth::now());
        let Some(viewer) = inner.devices.get_mut(machine_id).and_then(|device| device.viewers.get_mut(&dashboard_id))
        else {
            return;
        };
        // Control taken mid-view; a view that started elevated says so as it
        // starts.
        let event = (allowed && !viewer.elevated).then(|| viewer.log.elevated());
        viewer.elevated |= allowed;
        let elevated = viewer.elevated;
        if let Some(dashboard) = inner.dashboards.get(&dashboard_id) {
            dashboard.handle.send(DashboardEvent::Elevation { device_id: machine_id.to_owned(), elevated });
        }
        if let Some(event) = event {
            inner.record(event);
        }
    }

    /// The session proved a second factor at `at`.
    pub fn note_step_up(&self, session_id: i64, at: i64) {
        let mut inner = self.lock();
        for dashboard in inner.dashboards.values_mut().filter(|dashboard| dashboard.handle.session_id == session_id) {
            dashboard.handle.step_up.at = Some(at);
        }
    }

    /// The user gained their first second factor, or lost their last.
    pub fn set_mfa(&self, user_id: i64, mfa: bool) {
        let mut inner = self.lock();
        for dashboard in inner.dashboards.values_mut().filter(|dashboard| dashboard.handle.user_id == user_id) {
            dashboard.handle.step_up.mfa = mfa;
        }
    }

    /// Passes sealed input on to the machine if this dashboard may control
    /// it and is watching it right now. The machine checks that again
    /// against its fleet's list before acting on it. Returns whether it was passed on.
    pub fn input(&self, dashboard_id: DashboardId, machine_id: &str, sealed: String) -> bool {
        let command = DeviceCommand::Input { viewer: dashboard_id, sealed };
        self.pass_on(dashboard_id, machine_id, |may| may.has(may::CONTROL), command, None)
    }

    /// Passes a sealed clipboard request on to the machine if this dashboard
    /// is watching it and may do either thing with it: which one it asks for,
    /// only the machine can read, and checks. Returns whether it was passed on.
    pub fn clipboard(&self, dashboard_id: DashboardId, machine_id: &str, sealed: String) -> bool {
        let inner = self.lock();
        let has_access =
            inner.dashboards.get(&dashboard_id).is_some_and(|dashboard| dashboard.access.get(machine_id).is_some_and(|row| row.may(has_clipboard)));
        let Some(device) = inner.devices.get(machine_id) else { return false };
        if !has_access || !device.viewers.contains_key(&dashboard_id) {
            return false;
        }
        device.send(DeviceCommand::Clipboard { viewer: dashboard_id, sealed });
        true
    }

    /// Passes a sealed image-channel request on to the machine if this
    /// dashboard is watching it, as clipboard requests
    /// are, and the machine is new enough to have the channel.
    pub fn clipboard_image(&self, dashboard_id: DashboardId, machine_id: &str, sealed: String) -> bool {
        let inner = self.lock();
        let has_access =
            inner.dashboards.get(&dashboard_id).is_some_and(|dashboard| dashboard.access.get(machine_id).is_some_and(|row| row.may(has_clipboard)));
        let Some(device) = inner.devices.get(machine_id) else { return false };
        if !has_access || !device.viewers.contains_key(&dashboard_id) || device.protocol < IMAGE_CLIPBOARD_PROTOCOL {
            return false;
        }
        device.send(DeviceCommand::ClipboardImage { viewer: dashboard_id, sealed });
        true
    }

    /// Passes a sealed chunk of a picture to paste on if this dashboard may
    /// control the machine and is watching it: pasting needs control, and
    /// the chunks are sealed apart from the requests, so whoever may only read can't
    /// pass one off as an ack. No fresh factor, as with pasting text. The
    /// machine checks again.
    pub fn clipboard_image_put(&self, dashboard_id: DashboardId, machine_id: &str, sealed: String) -> bool {
        let mut inner = self.lock();
        let may = inner
            .dashboards
            .get(&dashboard_id)
            .and_then(|dashboard| dashboard.access.get(machine_id))
            .is_some_and(|row| row.has_permission(may::CLIPBOARD_PASTE));
        let inner = &mut *inner;
        let Some(device) = inner.devices.get_mut(machine_id) else { return false };
        if !may || !device.viewers.contains_key(&dashboard_id) || device.protocol < IMAGE_CLIPBOARD_PROTOCOL {
            return false;
        }
        device.send(DeviceCommand::ClipboardImagePut { viewer: dashboard_id, sealed });
        // Once per view, at the first chunk of its first picture.
        if let Some(event) = device.viewers.get_mut(&dashboard_id).and_then(|viewer| viewer.log.used(Use::ClipboardImage))
            && let Some(audit) = &inner.audit
        {
            audit.record(event);
        }
        true
    }

    /// Passes a sealed file-channel message on to the machine if this
    /// dashboard may control it and is watching it. Returns whether it was.
    pub fn file(&self, dashboard_id: DashboardId, machine_id: &str, sealed: String) -> bool {
        let used = Use::Files(sealed.len());
        let command = DeviceCommand::File { viewer: dashboard_id, sealed };
        self.pass_on(dashboard_id, machine_id, Permissions::has_files, command, Some(used))
    }

    /// Passes a sealed shell-channel message on to the machine if this
    /// dashboard may open shells there and is watching it, elevated.
    pub fn shell(&self, dashboard_id: DashboardId, machine_id: &str, sealed: String) -> bool {
        let used = Use::Shell(sealed.len());
        let command = DeviceCommand::Shell { viewer: dashboard_id, sealed };
        self.pass_on(dashboard_id, machine_id, Permissions::has_shells, command, Some(used))
    }

    /// Passes a sealed metrics request on to the machine if this dashboard
    /// may see any of it, and is watching it.
    pub fn metrics(&self, dashboard_id: DashboardId, machine_id: &str, sealed: String) -> bool {
        let inner = self.lock();
        let may = inner
            .dashboards
            .get(&dashboard_id)
            .and_then(|dashboard| dashboard.access.get(machine_id))
            .is_some_and(|row| row.may(Permissions::has_health));
        let Some(device) = inner.devices.get(machine_id) else { return false };
        if !may || !device.viewers.contains_key(&dashboard_id) {
            return false;
        }
        device.send(DeviceCommand::Metrics { viewer: dashboard_id, sealed });
        true
    }

    /// Passes `command` on if the dashboard's user is `allowed` and its view
    /// of the machine is elevated, and tells the view's log it was `used`.
    fn pass_on(
        &self,
        dashboard_id: DashboardId,
        machine_id: &str,
        allowed: fn(&Permissions) -> bool,
        command: DeviceCommand,
        used: Option<Use>,
    ) -> bool {
        let mut inner = self.lock();
        let may = inner
            .dashboards
            .get(&dashboard_id)
            .and_then(|dashboard| dashboard.access.get(machine_id))
            .is_some_and(|row| row.may(allowed));
        let inner = &mut *inner;
        let Some(device) = inner.devices.get_mut(machine_id) else { return false };
        // Not elevated: the session owes a fresh second factor first.
        if !may || !device.viewers.get(&dashboard_id).is_some_and(|viewer| viewer.elevated) {
            return false;
        }
        device.send(command);
        if let Some(used) = used
            && let Some(event) = device.viewers.get_mut(&dashboard_id).and_then(|viewer| viewer.log.used(used))
            && let Some(audit) = &inner.audit
        {
            audit.record(event);
        }
        true
    }

    /// Queues a machine's file or shell message for one of its viewers,
    /// without waiting: false when that viewer isn't watching or its queue
    /// is full.
    pub fn forward_bulk(&self, machine_id: &str, viewer: DashboardId, event: DashboardEvent) -> bool {
        let mut inner = self.lock();
        let inner = &mut *inner;
        let Some(watcher) = inner.devices.get_mut(machine_id).and_then(|device| device.viewers.get_mut(&viewer)) else {
            return false;
        };
        let Some(dashboard) = inner.dashboards.get(&viewer) else { return false };
        // Counted for the log as it goes: how much came down, never what.
        let (shell, files) = match &event {
            DashboardEvent::Shell { sealed, .. } => (sealed.len(), 0),
            DashboardEvent::File { sealed, .. } => (0, sealed.len()),
            _ => (0, 0),
        };
        if dashboard.handle.bulk.try_send(event).is_err() {
            return false;
        }
        watcher.log.shell_received(shell);
        watcher.log.files_received(files);
        true
    }

    /// Routes the machine's answer to one of its viewers. A refused viewer
    /// stops being sent frames, and is told why.
    pub fn answer(&self, machine_id: &str, viewer: DashboardId, answer: Answer) {
        let mut inner = self.lock();
        let watching = inner.devices.get(machine_id).is_some_and(|device| device.viewers.contains_key(&viewer));
        if !watching {
            return;
        }
        let device_id = machine_id.to_owned();
        let event = match answer {
            Answer::Accept { statement, signature, wrapped_key, clipboard, files, shell, analytics, clipboard_images } => {
                let started = inner
                    .devices
                    .get_mut(machine_id)
                    .and_then(|device| device.viewers.get_mut(&viewer))
                    .and_then(|watcher| watcher.log.accepted(watcher.elevated, auth::now()));
                if let Some(started) = started {
                    inner.record(started);
                }
                DashboardEvent::ViewAccepted {
                    device_id,
                    statement,
                    signature,
                    wrapped_key,
                    clipboard,
                    files,
                    shell,
                    analytics,
                    clipboard_images,
                }
            }
            Answer::StreamKey { wrapped_key } => DashboardEvent::StreamKey { device_id, wrapped_key },
            Answer::Clipboard { sealed } => DashboardEvent::Clipboard { device_id, sealed },
            Answer::Pong { nonce } => DashboardEvent::Pong { device_id, nonce },
            Answer::Sas { sealed } => DashboardEvent::Sas { device_id, sealed },
            Answer::EndProcess { sealed } => DashboardEvent::EndProcess { device_id, sealed },
            Answer::ClipboardImageReply { sealed } => DashboardEvent::ClipboardImageReply { device_id, sealed },
            Answer::Reject { reason } => {
                let refused = inner
                    .devices
                    .get(machine_id)
                    .and_then(|device| device.viewers.get(&viewer))
                    .map(|watcher| watcher.log.rejected(&reason));
                if let Some(refused) = refused {
                    inner.record(refused);
                }
                inner.detach(viewer, machine_id);
                DashboardEvent::ViewRejected { device_id, reason }
            }
        };
        if let Some(dashboard) = inner.dashboards.get(&viewer) {
            dashboard.handle.send(event);
        }
    }

    /// Hands a machine what its fleet's list has after what it knows.
    pub fn send_changes(&self, machine_id: &str, connection: u64, changes: &[Signed]) {
        let inner = self.lock();
        let Some(device) = inner.devices.get(machine_id).filter(|device| device.connection == connection) else { return };
        in_parts(changes).for_each(|part| device.send(part));
    }

    /// Only to the connection that sent it.
    pub fn script_result_kept(&self, machine_id: &str, connection: u64, run: String) {
        let inner = self.lock();
        if let Some(device) = inner.devices.get(machine_id).filter(|device| device.connection == connection) {
            device.send(DeviceCommand::ScriptResultKept { run });
        }
    }

    /// The machine takes scripts left for it, on this connection.
    pub fn open_mailbox(&self, machine_id: &str, connection: u64) {
        let mut inner = self.lock();
        if let Some(device) = inner.devices.get_mut(machine_id).filter(|device| device.connection == connection) {
            device.mailbox = true;
        }
    }

    /// Something about scripts left for the machine, if it's here to take it.
    pub fn hand_over(&self, machine_id: &str, command: DeviceCommand) {
        let inner = self.lock();
        if let Some(device) = inner.devices.get(machine_id).filter(|device| device.mailbox) {
            device.send(command);
        }
    }

    /// The machine's updater found a release it's holding for the owner, or
    /// no longer has one.
    pub fn set_update_available(&self, machine_id: &str, connection: u64, available: Option<String>) {
        let mut inner = self.lock();
        let Some(device) = inner.devices.get_mut(machine_id).filter(|device| device.connection == connection) else {
            return;
        };
        if device.update_available != available {
            device.update_available = available;
            inner.publish(machine_id);
        }
    }

    /// What the machine waits with now.
    pub fn set_waiting(&self, machine_id: &str, connection: u64, waiting: Vec<WaitingChange>) {
        let mut inner = self.lock();
        let Some(device) = inner.devices.get_mut(machine_id).filter(|device| device.connection == connection) else {
            return;
        };
        if device.waiting != waiting {
            device.waiting = waiting;
            inner.publish(machine_id);
        }
    }

    /// The machine said it's restarting: show it so until it's back, or
    /// for RESTART_GRACE. Only from its current connection.
    pub fn going_down(&self, machine_id: &str, connection: u64, restart: bool) {
        let mut inner = self.lock();
        if !restart || inner.devices.get(machine_id).is_none_or(|device| device.connection != connection) {
            return;
        }
        inner.restarting.insert(machine_id.to_owned(), auth::now() + RESTART_GRACE);
        inner.publish(machine_id);
    }

    /// A restarting machine's grace ran out: if it isn't back, show it as
    /// just offline.
    pub fn restart_overdue(&self, machine_id: &str) {
        let mut inner = self.lock();
        let now = auth::now();
        if inner.restarting.get(machine_id).is_some_and(|until| *until <= now) {
            inner.restarting.remove(machine_id);
            inner.publish(machine_id);
        }
    }

    /// Passes a sealed power action on to the machine if this dashboard may
    /// control it and is watching it, elevated.
    pub fn power(&self, dashboard_id: DashboardId, machine_id: &str, sealed: String) -> bool {
        let command = DeviceCommand::Power { viewer: dashboard_id, sealed };
        self.pass_on(dashboard_id, machine_id, Permissions::has_power, command, Some(Use::Power))
    }

    /// Passes a sealed request for the output devices on to the machine if
    /// this dashboard is watching it and has its sound.
    pub fn audio_devices(&self, dashboard_id: DashboardId, machine_id: &str, sealed: String) -> bool {
        let inner = self.lock();
        let has_access =
            inner.dashboards.get(&dashboard_id).is_some_and(|dashboard| dashboard.access.get(machine_id).is_some_and(|row| row.has_permission(may::SOUND)));
        let Some(device) = inner.devices.get(machine_id) else { return false };
        if !has_access || !device.viewers.contains_key(&dashboard_id) {
            return false;
        }
        device.send(DeviceCommand::AudioDevices { viewer: dashboard_id, sealed });
        true
    }

    /// Passes a ping on to the machine if this dashboard is watching it,
    /// and the machine is new enough to answer it.
    /// Returns whether it was passed on.
    pub fn ping(&self, dashboard_id: DashboardId, machine_id: &str, nonce: String) -> bool {
        let inner = self.lock();
        let has_access =
            inner.dashboards.get(&dashboard_id).is_some_and(|dashboard| dashboard.access.contains_key(machine_id));
        let Some(device) = inner.devices.get(machine_id) else { return false };
        if !has_access || !device.viewers.contains_key(&dashboard_id) || device.protocol < PING_PROTOCOL {
            return false;
        }
        device.send(DeviceCommand::Ping { viewer: dashboard_id, nonce });
        true
    }

    /// Passes a sealed choice of output device on to the machine if this
    /// dashboard may control it and is watching it, elevated: it changes
    /// what everyone watching hears.
    pub fn audio_select(&self, dashboard_id: DashboardId, machine_id: &str, sealed: String) -> bool {
        self.pass_on(
            dashboard_id,
            machine_id,
            |may| may.has(may::SOUND),
            DeviceCommand::AudioSelect { viewer: dashboard_id, sealed },
            None,
        )
    }

    /// Passes a sealed request for the machine's config on if this
    /// dashboard may control the machine and is watching it. Reading it
    /// needs no fresh factor; the machine checks again.
    pub fn config_get(&self, dashboard_id: DashboardId, machine_id: &str, sealed: String) -> bool {
        let inner = self.lock();
        let may = inner
            .dashboards
            .get(&dashboard_id)
            .and_then(|dashboard| dashboard.access.get(machine_id))
            .is_some_and(|row| row.has_permission(may::CONFIG_SEE));
        let Some(device) = inner.devices.get(machine_id) else { return false };
        if !may || !device.viewers.contains_key(&dashboard_id) || device.protocol < CONFIG_PROTOCOL {
            return false;
        }
        device.send(DeviceCommand::ConfigGet { viewer: dashboard_id, sealed });
        true
    }

    /// Passes a sealed change to the config on if this dashboard may change it
    /// and is watching it, elevated: it's the machine's rules for everyone it's
    /// shared with.
    pub fn config_set(&self, dashboard_id: DashboardId, machine_id: &str, sealed: String) -> bool {
        // A machine too old to have the config channel isn't sent one.
        if self.lock().devices.get(machine_id).is_none_or(|device| device.protocol < CONFIG_PROTOCOL) {
            return false;
        }
        self.pass_on(
            dashboard_id,
            machine_id,
            |may| may.has(may::CONFIG_CHANGE),
            DeviceCommand::ConfigSet { viewer: dashboard_id, sealed },
            Some(Use::ConfigChange),
        )
    }

    /// Passes a sealed choice of display on to the machine if this dashboard
    /// may control it and is watching it. No fresh factor, as with quality:
    /// it changes only what's shown, for everyone watching, among displays
    /// the machine shares with all of them. The machine checks again.
    pub fn display(&self, dashboard_id: DashboardId, machine_id: &str, sealed: String) -> bool {
        let inner = self.lock();
        let may = inner
            .dashboards
            .get(&dashboard_id)
            .and_then(|dashboard| dashboard.access.get(machine_id))
            .is_some_and(|row| row.has_permission(may::CONTROL));
        let Some(device) = inner.devices.get(machine_id) else { return false };
        if !may || !device.viewers.contains_key(&dashboard_id) || device.protocol < DISPLAYS_PROTOCOL {
            return false;
        }
        device.send(DeviceCommand::Display { viewer: dashboard_id, sealed });
        true
    }

    /// Passes a sealed quality preset on to the machine if this dashboard
    /// may control it and is watching it. No fresh factor: it changes only
    /// how the picture is encoded, for everyone watching. The machine
    /// checks again.
    pub fn quality(&self, dashboard_id: DashboardId, machine_id: &str, sealed: String) -> bool {
        let inner = self.lock();
        let may = inner
            .dashboards
            .get(&dashboard_id)
            .and_then(|dashboard| dashboard.access.get(machine_id))
            .is_some_and(|row| row.has_permission(may::CONTROL));
        let Some(device) = inner.devices.get(machine_id) else { return false };
        if !may || !device.viewers.contains_key(&dashboard_id) || device.protocol < QUALITY_PROTOCOL {
            return false;
        }
        device.send(DeviceCommand::Quality { viewer: dashboard_id, sealed });
        true
    }

    /// Passes a sealed Ctrl+Alt+Del on to the machine if this dashboard may
    /// control it and is watching it, elevated: the gate input has, since
    /// it's a key press, and no more. Everything the screen it brings up
    /// offers (lock, sign out, Task Manager) input reaches anyway. The
    /// machine checks again.
    pub fn sas(&self, dashboard_id: DashboardId, machine_id: &str, sealed: String) -> bool {
        let new_enough = self.lock().devices.get(machine_id).is_some_and(|device| device.protocol >= SAS_PROTOCOL);
        let command = DeviceCommand::Sas { viewer: dashboard_id, sealed };
        new_enough && self.pass_on(dashboard_id, machine_id, |may| may.has(may::SAS), command, Some(Use::CtrlAltDel))
    }

    /// Passes a sealed process to end on to the machine if this dashboard's
    /// user may end any and it's watching the
    /// machine, elevated, as for power actions: a fresh second factor
    /// first. The relay can't see which process; the machine checks again and refuses those Windows or Hawk can't do without.
    pub fn end_process(&self, dashboard_id: DashboardId, machine_id: &str, sealed: String) -> bool {
        let new_enough =
            self.lock().devices.get(machine_id).is_some_and(|device| device.protocol >= END_PROCESS_PROTOCOL);
        let command = DeviceCommand::EndProcess { viewer: dashboard_id, sealed };
        new_enough && self.pass_on(dashboard_id, machine_id, |may| may.has_as_any(may::END_PROCESSES), command, Some(Use::EndProcess))
    }

    /// Passes the owner's go-ahead for an update on. Anyone else is ignored.
    pub fn install_update(&self, dashboard_id: DashboardId, machine_id: &str) {
        let inner = self.lock();
        let Some(dashboard) = inner.dashboards.get(&dashboard_id) else { return };
        let Some(row) = dashboard.access.get(machine_id).filter(|row| row.has_permission(may::UPDATE)) else { return };
        if let Some(device) = inner.devices.get(machine_id) {
            device.send(DeviceCommand::InstallUpdate);
            let context = ViewContext::new(dashboard.handle.user_id, &dashboard.handle.client, row);
            inner.record(context.event(Kind::UpdateInstall));
        }
    }

    pub fn stop_view(&self, dashboard_id: DashboardId, machine_id: &str) {
        let mut inner = self.lock();
        let Some(dashboard) = inner.dashboards.get(&dashboard_id) else { return };
        let user_id = dashboard.handle.user_id;
        let single_view = dashboard.access.get(machine_id).is_some_and(MachineRow::is_once);
        if inner.detach(dashboard_id, machine_id) && single_view {
            inner.report_view_ended(user_id, machine_id, true);
        }
    }

    /// Whether any open dashboard of `user_id` is watching the machine.
    pub fn is_watching(&self, user_id: i64, machine_id: &str) -> bool {
        let inner = self.lock();
        inner.devices.get(machine_id).is_some_and(|device| {
            device.viewers.keys().any(|id| inner.dashboards.get(id).is_some_and(|d| d.handle.user_id == user_id))
        })
    }

    // ---- access changes (mirrors of committed database changes) -----------

    pub fn has_dashboard(&self, user_id: i64) -> bool {
        self.lock().dashboards.values().any(|dashboard| dashboard.handle.user_id == user_id)
    }

    /// Those with an open dashboard.
    pub fn users(&self) -> HashSet<i64> {
        self.lock().dashboards.values().map(|dashboard| dashboard.handle.user_id).collect()
    }

    /// The machines `user_id` can reach now, for every dashboard of theirs.
    /// Views of those they can't any more end; where what they may do is
    /// different they start over, so that the machine goes by it as well.
    pub fn set_access(&self, user_id: i64, machines: Vec<MachineRow>) {
        let mut inner = self.lock();
        let ids: Vec<DashboardId> = inner
            .dashboards
            .iter()
            .filter(|(_, dashboard)| dashboard.handle.user_id == user_id)
            .map(|(id, _)| *id)
            .collect();
        let now: HashSet<&str> = machines.iter().map(|row| row.public_id.as_str()).collect();
        for id in ids {
            let Some(dashboard) = inner.dashboards.get(&id) else { continue };
            let gone: Vec<String> =
                dashboard.access.keys().filter(|machine| !now.contains(machine.as_str())).cloned().collect();
            for machine in gone {
                inner.revoke_dashboard(id, &machine);
            }
            for row in &machines {
                let Some(dashboard) = inner.dashboards.get_mut(&id) else { break };
                let before = dashboard.access.insert(row.public_id.clone(), row.clone());
                if before.is_some_and(|before| before.access == row.access) {
                    continue;
                }
                let was_viewing = inner.detach(id, &row.public_id);
                if let Some(dashboard) = inner.dashboards.get(&id) {
                    if was_viewing {
                        // It asks again once it hears the machine is online.
                        dashboard.handle.send(DashboardEvent::CaptureEnded { device_id: row.public_id.clone() });
                    }
                    dashboard.handle.send(DashboardEvent::MachineUpdated { machine: inner.view(row) });
                }
            }
        }
    }

    /// Passes a fleet's newest change on to those of its machines that are
    /// online. They're its owner's, if that's an account here: one that was just
    /// put in was whoever's enrolled it.
    pub fn fleet_changed<'a>(
        &self,
        machines: impl Iterator<Item = &'a String>,
        change: &Signed,
        owner_id: Option<i64>,
    ) {
        let mut inner = self.lock();
        for machine in machines {
            let Some(device) = inner.devices.get_mut(machine) else { continue };
            device.owner_id = owner_id.unwrap_or(device.owner_id);
            device.send(DeviceCommand::FleetChanges { changes: vec![change.clone()], more: false });
        }
    }

    pub fn rename(&self, machine_id: &str, name: &str) {
        let mut inner = self.lock();
        for dashboard in inner.dashboards.values_mut() {
            if let Some(row) = dashboard.access.get_mut(machine_id) {
                row.name = name.to_owned();
            }
        }
        inner.publish(machine_id);
    }

    /// What one user tagged a machine with, which only they are told.
    pub fn set_tags(&self, user_id: i64, machine_id: &str, tags: &[String]) {
        let mut inner = self.lock();
        for dashboard in inner.dashboards.values_mut().filter(|dashboard| dashboard.handle.user_id == user_id) {
            if let Some(row) = dashboard.access.get_mut(machine_id) {
                row.tags = tags.to_vec();
            }
        }
        let theirs = inner.dashboards.values().filter(|dashboard| dashboard.handle.user_id == user_id);
        for dashboard in theirs {
            if let Some(row) = dashboard.access.get(machine_id) {
                dashboard.handle.send(DashboardEvent::MachineUpdated { machine: inner.view(row) });
            }
        }
    }

    // ---- operations -------------------------------------------------------

    /// What's connected, for the metrics: counts only.
    pub fn counts(&self) -> metrics::Live {
        let inner = self.lock();
        let mut live = metrics::Live {
            machines: inner.devices.len(),
            dashboards: inner.dashboards.len(),
            ..metrics::Live::default()
        };
        for viewer in inner.devices.values().flat_map(|device| device.viewers.values()) {
            live.add_view(viewer.log.is_owner());
        }
        live
    }

    /// The machines online, by their public ids.
    pub fn online(&self) -> HashMap<String, OnlineMachine> {
        let inner = self.lock();
        let online = inner.devices.iter().map(|(id, device)| {
            let machine = OnlineMachine {
                owner_id: device.owner_id,
                version: device.version.clone(),
                viewers: device.viewers.len(),
            };
            (id.clone(), machine)
        });
        online.collect()
    }

    /// The relay is stopping: asks every socket to close, as going away.
    /// Each one's task then cleans up as it would on any disconnect.
    /// Machines reconnect straight away, dashboards on their backoff.
    pub fn close_all(&self) {
        let inner = self.lock();
        for device in inner.devices.values() {
            let _ = device.outbound.send(DeviceOutbound::Close(1001, "relay shutting down"));
        }
        for dashboard in inner.dashboards.values() {
            let _ = dashboard.handle.events.send(Outbound::GoingAway);
        }
    }

    /// Whether every socket is gone.
    pub fn is_empty(&self) -> bool {
        let inner = self.lock();
        inner.devices.is_empty() && inner.dashboards.is_empty()
    }

    /// Forgets the sockets that didn't close in time, ending their views
    /// in the audit log as a disconnect would.
    pub fn drop_all(&self) {
        let mut inner = self.lock();
        let dashboards: Vec<DashboardId> = inner.dashboards.keys().copied().collect();
        for id in dashboards {
            inner.remove_dashboard(id);
        }
        let devices: Vec<String> = inner.devices.keys().cloned().collect();
        for machine_id in devices {
            inner.drop_device(&machine_id);
        }
    }

    /// The machine was deleted: disconnect it and take it away from everyone.
    pub fn remove_machine(&self, machine_id: &str) {
        let mut inner = self.lock();
        if let Some(device) = inner.drop_device(machine_id) {
            let _ = device.outbound.send(DeviceOutbound::Close(1008, "machine removed"));
        }
        let ids: Vec<DashboardId> = inner
            .dashboards
            .iter()
            .filter(|(_, dashboard)| dashboard.access.contains_key(machine_id))
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            inner.revoke_dashboard(id, machine_id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client_ip::Network;
    use crate::fleets::tests::{CONTROL, DEV, OWNER, VIEW, access};

    const MACHINE: &str = "machine-1";

    fn row(role: &str) -> MachineRow {
        MachineRow {
            public_id: MACHINE.to_owned(),
            owner_id: 1,
            owner_email: "owner@example.com".to_owned(),
            name: "desk".to_owned(),
            hostname: "desk".to_owned(),
            last_seen_at: None,
            key_storage: Some("tpm".to_owned()),
            access: Some(access(role)),
            public_key: None,
            enroll_code_hash: None,
            enroll_binding: None,
            enroll_fleet: None,
            features: None,
            tags: Vec::new(),
        }
    }

    fn handle(user_id: i64) -> (DashboardHandle, mpsc::UnboundedReceiver<Outbound>) {
        let (events, events_rx) = mpsc::unbounded_channel();
        let (frames, _) = mpsc::channel(1);
        let (bulk, _) = mpsc::channel(1);
        let handle = DashboardHandle {
            events,
            frames,
            bulk,
            user_id,
            session_id: user_id,
            email: format!("user{user_id}@example.com"),
            step_up: StepUp::default(),
            client: Client::default(),
        };
        (handle, events_rx)
    }

    /// By account, in all its dashboards; the same view again, the numbers
    /// alone and other people's don't count.
    #[test]
    fn an_account_opens_only_so_many_machines_at_once() {
        let registry = Registry::default();
        let rows = || ["m1", "m2", "m3"].map(|id| MachineRow { public_id: id.to_owned(), ..row(DEV) }).to_vec();
        let mut devices = Vec::new();
        for id in ["m1", "m2", "m3"] {
            let (outbound, device) = mpsc::unbounded_channel();
            registry.add_device(id, 1, DeviceInfo::default(), outbound);
            devices.push(device);
        }
        let open = |user| {
            let (handle, events) = handle(user);
            (registry.add_dashboard(handle, rows()), events)
        };
        let ((one, _one), (two, mut told), (other, mut others)) = (open(2), open(2), open(3));
        let refused = |events: &mut mpsc::UnboundedReceiver<Outbound>| {
            let events = std::iter::from_fn(|| events.try_recv().ok()).collect::<Vec<_>>();
            events.iter().any(|event| {
                matches!(event, Outbound::Event(event) if matches!(&**event, DashboardEvent::ViewRejected { reason, .. } if reason.contains("2 machines open")))
            })
        };
        let start = |dashboard, machine, numbers| {
            let wants = if numbers { Wants::Numbers } else { Wants::Tools };
            assert!(registry.start_view_within(dashboard, machine, join(), wants, 2));
        };
        start(one, "m1", false);
        start(one, "m3", true);
        start(two, "m2", false);
        assert!(!refused(&mut told));
        start(two, "m2", false);
        start(two, "m3", true);
        assert!(!refused(&mut told));
        start(two, "m3", false);
        assert!(refused(&mut told));
        start(other, "m3", false);
        assert!(!refused(&mut others));
        registry.stop_view(one, "m1");
        start(two, "m3", false);
        assert!(!refused(&mut told));
    }

    fn join() -> SignedView {
        SignedView { statement: "hawk-join-v1".to_owned(), signature: "c2ln".to_owned() }
    }

    fn next(device_rx: &mut mpsc::UnboundedReceiver<DeviceOutbound>) -> Option<DeviceCommand> {
        match device_rx.try_recv() {
            Ok(DeviceOutbound::Command(command)) => Some(command),
            _ => None,
        }
    }

    /// A registry with the machine connected and one dashboard of `role`
    /// watching it, plus the receiving ends of the device's commands (start
    /// and join already taken off) and of the dashboard's events.
    fn watching(
        role: &str,
    ) -> (Registry, DashboardId, mpsc::UnboundedReceiver<DeviceOutbound>, mpsc::UnboundedReceiver<Outbound>) {
        watching_on(role, CONFIG_PROTOCOL)
    }

    /// The same, with a machine that speaks `protocol`.
    fn watching_on(
        role: &str,
        protocol: u32,
    ) -> (Registry, DashboardId, mpsc::UnboundedReceiver<DeviceOutbound>, mpsc::UnboundedReceiver<Outbound>) {
        let registry = Registry::default();
        let user_id = if role == OWNER { 1 } else { 2 };
        let (handle, events_rx) = handle(user_id);
        let dashboard = registry.add_dashboard(handle, vec![row(role)]);
        let (outbound, mut device_rx) = mpsc::unbounded_channel();
        registry.add_device(MACHINE, 1, DeviceInfo { version: None, protocol, ..DeviceInfo::default() }, outbound);
        assert!(registry.start_view(dashboard, MACHINE, join(), false));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::StartCapture { .. })));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::ViewerJoin { .. })));
        (registry, dashboard, device_rx, events_rx)
    }

    #[test]
    fn whoever_the_new_lists_refuse_is_cut_off() {
        let list = |text| Network::parse_list(Some(text)).unwrap();
        let from = |address: &str| Address(Some(address.parse().unwrap()));
        for (deny, allow, machine_stays, dashboard_stays) in [
            ("198.51.100.0/24", "", true, true),
            ("192.0.2.7", "", false, true),
            ("203.0.113.0/24", "", true, false),
            // For dashboards only.
            ("", "198.51.100.1", true, false),
        ] {
            let registry = Registry::default();
            let (mut handle, mut events) = handle(1);
            handle.client.ip = Some("203.0.113.9".to_owned());
            registry.add_dashboard(handle, vec![row(OWNER)]);
            let (outbound, mut device_rx) = mpsc::unbounded_channel();
            let info = DeviceInfo { address: from("192.0.2.7"), ..DeviceInfo::default() };
            registry.add_device(MACHINE, 1, info, outbound);
            registry.close_refused(&AccessLists::new(list(deny), list(allow)));
            let closed = std::iter::from_fn(|| events.try_recv().ok()).any(|event| matches!(event, Outbound::Close));
            assert_eq!(!closed, dashboard_stays, "{deny} {allow}");
            assert_eq!(registry.online().contains_key(MACHINE), machine_stays, "{deny} {allow}");
            assert_eq!(!matches!(device_rx.try_recv(), Ok(DeviceOutbound::Close(..))), machine_stays);
        }
    }

    /// The protocol says what came later for every machine; what a machine
    /// hasn't got at all, its features leave out.
    #[test]
    fn a_linux_machine_offers_only_what_it_has() {
        let registry = Registry::default();
        let (handle, mut events) = handle(1);
        registry.add_dashboard(handle, vec![row(OWNER)]);
        let (outbound, _device_rx) = mpsc::unbounded_channel();
        let info = DeviceInfo { version: None, protocol: DISPLAYS_PROTOCOL, ..DeviceInfo::default() };
        registry.add_device(MACHINE, 1, info, outbound);
        let windows = last_view(&mut events).unwrap();
        assert!(windows.power && windows.sas && windows.config && windows.end_process && windows.audio_devices);

        registry.set_features(MACHINE, Some("screen shell"));
        let (outbound, _device_rx) = mpsc::unbounded_channel();
        let info = DeviceInfo { version: None, protocol: DISPLAYS_PROTOCOL, ..DeviceInfo::default() };
        registry.add_device(MACHINE, 2, info, outbound);
        let linux = last_view(&mut events).unwrap();
        assert!(!linux.power && !linux.sas && !linux.config && !linux.end_process && !linux.audio_devices);
        assert!(linux.quality && linux.displays && linux.text && linux.ping);

        registry.set_features(MACHINE, Some("shell metrics config"));
        let (outbound, _device_rx) = mpsc::unbounded_channel();
        let info = DeviceInfo { version: None, protocol: DISPLAYS_PROTOCOL, ..DeviceInfo::default() };
        registry.add_device(MACHINE, 3, info, outbound);
        let server = last_view(&mut events).unwrap();
        assert!(server.config && server.end_process && server.ping);
        assert!(!server.quality && !server.displays && !server.text);
    }

    /// A machine without a screen isn't asked to capture one, and says what
    /// it has whether or not it's online.
    #[test]
    fn a_machine_without_a_screen_is_never_captured() {
        let registry = Registry::default();
        let (handle, mut events) = handle(1);
        let dashboard = registry.add_dashboard(handle, vec![row(OWNER)]);
        assert_eq!(last_view(&mut events).unwrap().features, None);
        registry.set_features(MACHINE, Some("shell"));
        let (outbound, mut device_rx) = mpsc::unbounded_channel();
        registry.add_device(MACHINE, 1, DeviceInfo { version: None, protocol: 2, ..DeviceInfo::default() }, outbound);
        assert_eq!(last_view(&mut events).unwrap().features, Some(vec!["shell".to_owned()]));
        assert!(registry.start_view(dashboard, MACHINE, join(), false));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::ViewerJoin { .. })));
    }

    /// The counts the metrics see; stopping asks every socket to go away
    /// as such (never 1008, which a machine takes as a refusal), and what
    /// stays is forgotten.
    #[test]
    fn counts_and_closes_everything_for_shutdown() {
        let (registry, _dashboard, mut device_rx, mut events) = watching(CONTROL);
        let (idle, _idle_events) = handle(3);
        registry.add_dashboard(idle, Vec::new());
        let live = registry.counts();
        assert_eq!((live.machines, live.dashboards), (1, 2));
        assert_eq!((live.views_by_owner, live.views_by_others), (0, 1));

        registry.close_all();
        assert!(matches!(device_rx.try_recv(), Ok(DeviceOutbound::Close(1001, _))));
        let mut going_away = false;
        while let Ok(outbound) = events.try_recv() {
            assert!(!matches!(outbound, Outbound::Close), "a logout's close");
            going_away |= matches!(outbound, Outbound::GoingAway);
        }
        assert!(going_away);
        assert!(!registry.is_empty(), "the sockets close themselves");
        registry.drop_all();
        assert!(registry.is_empty());
        assert_eq!(registry.counts(), metrics::Live::default());
    }

    /// Also when there's nothing new: it waits for that before it lets anyone
    /// in.
    #[test]
    fn a_machine_is_told_what_its_fleet_has() {
        let registry = Registry::default();
        let (outbound, mut device_rx) = mpsc::unbounded_channel();
        let connection = registry.add_device(MACHINE, 1, DeviceInfo::default(), outbound);
        let mut told = || match next(&mut device_rx) {
            Some(DeviceCommand::FleetChanges { changes, more }) => Some((changes.len(), more)),
            _ => None,
        };
        let change = Signed { statement: "hawk-fleet-v1".to_owned(), signature: "c2ln".to_owned() };
        registry.send_changes(MACHINE, connection, &[]);
        assert_eq!(told(), Some((0, false)));
        registry.send_changes(MACHINE, connection, &vec![change.clone(); CHANGES_AT_ONCE + 1]);
        assert_eq!((told(), told(), told()), (Some((CHANGES_AT_ONCE, true)), Some((1, false)), None));
        registry.send_changes(MACHINE, connection + 1, &[]);
        assert_eq!(told(), None, "that connection is gone");
        registry.fleet_changed(["offline".to_owned(), MACHINE.to_owned()].iter(), &change, None);
        assert_eq!((told(), told()), (Some((1, false)), None));
    }

    #[test]
    fn control_input_reaches_the_machine() {
        let (registry, dashboard, mut device_rx, _events) = watching(CONTROL);
        assert!(registry.input(dashboard, MACHINE, "sealed".to_owned()));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::Input { viewer, .. }) if viewer == dashboard));
    }

    fn next_elevation(events: &mut mpsc::UnboundedReceiver<Outbound>) -> Option<bool> {
        while let Ok(outbound) = events.try_recv() {
            if let Outbound::Event(event) = outbound
                && let DashboardEvent::Elevation { elevated, .. } = *event
            {
                return Some(elevated);
            }
        }
        None
    }

    /// Control taken by joining again after a step-up is in the audit log,
    /// once, as it is when asked for with elevate.
    #[test]
    fn elevation_by_a_rejoin_is_recorded() {
        let (audit, mut recorded) = crate::audit::AuditLog::new(16);
        let (view_ended, _) = mpsc::unbounded_channel();
        let registry = Registry::new(view_ended, std::sync::Arc::new(audit));
        let (mut handle, _events) = handle(1);
        handle.step_up = StepUp { mfa: true, at: None };
        let dashboard = registry.add_dashboard(handle, vec![row(OWNER)]);
        let (outbound, _device_rx) = mpsc::unbounded_channel();
        registry.add_device(MACHINE, 1, DeviceInfo { version: None, protocol: CONFIG_PROTOCOL, ..DeviceInfo::default() }, outbound);
        let mut kinds = || {
            let mut kinds = Vec::new();
            while let Ok(event) = recorded.try_recv() {
                kinds.push(event.kind);
            }
            kinds
        };
        assert!(registry.start_view(dashboard, MACHINE, join(), false));
        assert!(registry.start_view(dashboard, MACHINE, join(), false));
        assert_eq!(kinds(), []);

        registry.note_step_up(1, auth::now());
        assert!(registry.start_view(dashboard, MACHINE, join(), false));
        assert_eq!(kinds(), [Kind::ViewElevated]);
        assert!(registry.start_view(dashboard, MACHINE, join(), false));
        registry.elevate(dashboard, MACHINE);
        assert_eq!(kinds(), []);
    }

    /// A session that owes a second factor watches, but its input, files
    /// and shells go nowhere until it steps up and asks again.
    #[test]
    fn control_waits_for_step_up() {
        let registry = Registry::default();
        let (mut handle, mut events) = handle(1);
        handle.step_up = StepUp { mfa: true, at: None };
        let dashboard = registry.add_dashboard(handle, vec![row(OWNER)]);
        let (outbound, mut device_rx) = mpsc::unbounded_channel();
        registry.add_device(MACHINE, 1, DeviceInfo { version: None, protocol: CONFIG_PROTOCOL, ..DeviceInfo::default() }, outbound);
        assert!(registry.start_view(dashboard, MACHINE, join(), false));
        assert_eq!(next_elevation(&mut events), Some(false));
        while next(&mut device_rx).is_some() {}

        assert!(!registry.input(dashboard, MACHINE, "sealed".to_owned()));
        assert!(!registry.shell(dashboard, MACHINE, "sealed".to_owned()));
        assert!(!registry.power(dashboard, MACHINE, "sealed".to_owned()));
        assert!(!registry.config_set(dashboard, MACHINE, "sealed".to_owned()));
        registry.elevate(dashboard, MACHINE);
        assert_eq!(next_elevation(&mut events), Some(false));

        registry.note_step_up(1, auth::now());
        registry.elevate(dashboard, MACHINE);
        assert_eq!(next_elevation(&mut events), Some(true));
        assert!(registry.input(dashboard, MACHINE, "sealed".to_owned()));
        assert!(registry.shell(dashboard, MACHINE, "sealed".to_owned()));
        assert!(registry.power(dashboard, MACHINE, "sealed".to_owned()));
        assert!(registry.config_set(dashboard, MACHINE, "sealed".to_owned()));
    }

    /// Control reads the config; only the owner changes it, and a view
    /// share does neither.
    #[test]
    fn changing_the_config_needs_the_owner() {
        let (registry, dashboard, mut device_rx, _events) = watching(VIEW);
        assert!(!registry.config_get(dashboard, MACHINE, "sealed".to_owned()));
        assert!(!registry.config_set(dashboard, MACHINE, "sealed".to_owned()));
        assert!(next(&mut device_rx).is_none());

        let (registry, dashboard, mut device_rx, _events) = watching(CONTROL);
        assert!(registry.config_get(dashboard, MACHINE, "sealed".to_owned()));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::ConfigGet { viewer, .. }) if viewer == dashboard));
        assert!(!registry.config_set(dashboard, MACHINE, "sealed".to_owned()));
        assert!(next(&mut device_rx).is_none());

        let (registry, dashboard, mut device_rx, _events) = watching(OWNER);
        assert!(registry.config_set(dashboard, MACHINE, "sealed".to_owned()));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::ConfigSet { viewer, .. }) if viewer == dashboard));
    }

    /// Neither reading nor changing the config reaches a machine this
    /// dashboard isn't watching, a dev share, or a machine too old for it.
    #[test]
    fn config_needs_a_watching_viewer_on_a_new_machine() {
        // Owner access, the machine online, but no view.
        let registry = Registry::default();
        let (owner, _events) = handle(1);
        let dashboard = registry.add_dashboard(owner, vec![row(OWNER)]);
        let (outbound, mut device_rx) = mpsc::unbounded_channel();
        registry.add_device(MACHINE, 1, DeviceInfo { version: None, protocol: CONFIG_PROTOCOL, ..DeviceInfo::default() }, outbound);
        registry.elevate(dashboard, MACHINE);
        assert!(!registry.config_get(dashboard, MACHINE, "sealed".to_owned()));
        assert!(!registry.config_set(dashboard, MACHINE, "sealed".to_owned()));
        assert!(next(&mut device_rx).is_none());

        // Watching, then stopped.
        let (registry, dashboard, mut device_rx, _events) = watching(OWNER);
        registry.stop_view(dashboard, MACHINE);
        while next(&mut device_rx).is_some() {}
        assert!(!registry.config_get(dashboard, MACHINE, "sealed".to_owned()));
        assert!(!registry.config_set(dashboard, MACHINE, "sealed".to_owned()));
        assert!(next(&mut device_rx).is_none());

        // An unknown (or offline) machine.
        let (registry, dashboard, _device_rx, _events) = watching(OWNER);
        assert!(!registry.config_get(dashboard, "other", "sealed".to_owned()));
        assert!(!registry.config_set(dashboard, "other", "sealed".to_owned()));

        // A dev share neither reads nor changes it.
        let registry = Registry::default();
        let (shared, _events) = handle(2);
        let dashboard = registry.add_dashboard(shared, vec![row(DEV)]);
        let (outbound, mut device_rx) = mpsc::unbounded_channel();
        registry.add_device(MACHINE, 1, DeviceInfo { version: None, protocol: CONFIG_PROTOCOL, ..DeviceInfo::default() }, outbound);
        assert!(registry.start_view(dashboard, MACHINE, join(), false));
        registry.elevate(dashboard, MACHINE);
        while next(&mut device_rx).is_some() {}
        assert!(!registry.config_get(dashboard, MACHINE, "sealed".to_owned()));
        assert!(!registry.config_set(dashboard, MACHINE, "sealed".to_owned()));
        assert!(next(&mut device_rx).is_none());

        // Control, elevated, still can't change it.
        let (registry, dashboard, mut device_rx, _events) = watching(CONTROL);
        registry.elevate(dashboard, MACHINE);
        while next(&mut device_rx).is_some() {}
        assert!(!registry.config_set(dashboard, MACHINE, "sealed".to_owned()));
        assert!(next(&mut device_rx).is_none());

        // The owner, watching and elevated, of a machine below CONFIG_PROTOCOL.
        let registry = Registry::default();
        let (owner, _events) = handle(1);
        let dashboard = registry.add_dashboard(owner, vec![row(OWNER)]);
        let (outbound, mut device_rx) = mpsc::unbounded_channel();
        registry.add_device(MACHINE, 1, DeviceInfo { version: None, protocol: CONFIG_PROTOCOL - 1, ..DeviceInfo::default() }, outbound);
        assert!(registry.start_view(dashboard, MACHINE, join(), false));
        registry.elevate(dashboard, MACHINE);
        while next(&mut device_rx).is_some() {}
        assert!(registry.power(dashboard, MACHINE, "sealed".to_owned()), "the owner is elevated");
        while next(&mut device_rx).is_some() {}
        assert!(!registry.config_get(dashboard, MACHINE, "sealed".to_owned()));
        assert!(!registry.config_set(dashboard, MACHINE, "sealed".to_owned()));
        assert!(next(&mut device_rx).is_none());
    }

    /// Only machines new enough to have a config editor offer it, and only
    /// to control and the owner.
    #[test]
    fn config_follows_the_protocol() {
        let registry = Registry::default();
        let (owner, mut events) = handle(1);
        registry.add_dashboard(owner, vec![row(OWNER)]);
        let (outbound, _device_rx) = mpsc::unbounded_channel();
        let info = DeviceInfo { version: None, protocol: PING_PROTOCOL, ..DeviceInfo::default() };
        let connection = registry.add_device(MACHINE, 1, info, outbound);
        assert!(last_view(&mut events).is_some_and(|view| !view.config));
        registry.remove_device(MACHINE, connection, auth::now());
        let (outbound, _device_rx) = mpsc::unbounded_channel();
        let info = DeviceInfo { version: None, protocol: CONFIG_PROTOCOL, ..DeviceInfo::default() };
        registry.add_device(MACHINE, 1, info, outbound);
        assert!(last_view(&mut events).is_some_and(|view| view.config));

        let registry = Registry::default();
        let (shared, mut events) = handle(2);
        registry.add_dashboard(shared, vec![row(VIEW)]);
        let (outbound, _device_rx) = mpsc::unbounded_channel();
        registry.add_device(MACHINE, 1, DeviceInfo { version: None, protocol: CONFIG_PROTOCOL, ..DeviceInfo::default() }, outbound);
        assert!(last_view(&mut events).is_some_and(|view| !view.config));
    }

    /// Restarting or signing out is control's to ask for, never a view
    /// share's or a dev share's.
    #[test]
    fn power_needs_control() {
        let (registry, dashboard, mut device_rx, _events) = watching(CONTROL);
        assert!(registry.power(dashboard, MACHINE, "sealed".to_owned()));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::Power { viewer, .. }) if viewer == dashboard));

        // From the machine's own page too, which only has its numbers.
        assert!(registry.start_view(dashboard, MACHINE, join(), true));
        while next(&mut device_rx).is_some() {}
        assert!(registry.power(dashboard, MACHINE, "sealed".to_owned()));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::Power { viewer, .. }) if viewer == dashboard));

        let (registry, dashboard, mut device_rx, _events) = watching(VIEW);
        assert!(!registry.power(dashboard, MACHINE, "sealed".to_owned()));
        assert!(next(&mut device_rx).is_none());

        // A dev share watches no stream, so it isn't `watching`'s shape.
        let registry = Registry::default();
        let (handle, _events) = handle(2);
        let dashboard = registry.add_dashboard(handle, vec![row(DEV)]);
        let (outbound, mut device_rx) = mpsc::unbounded_channel();
        registry.add_device(MACHINE, 1, DeviceInfo::default(), outbound);
        assert!(registry.start_view(dashboard, MACHINE, join(), false));
        while next(&mut device_rx).is_some() {}
        assert!(!registry.power(dashboard, MACHINE, "sealed".to_owned()));
        assert!(next(&mut device_rx).is_none());
    }

    /// Text input is offered to control (and the owner) on a machine new
    /// enough to type it; older machines get keys instead.
    #[test]
    fn text_input_follows_the_role_and_the_protocol() {
        for (role, protocol, offered) in [
            (OWNER, TEXT_INPUT_PROTOCOL, true),
            (CONTROL, TEXT_INPUT_PROTOCOL, true),
            (VIEW, TEXT_INPUT_PROTOCOL, false),
            (CONTROL, TEXT_INPUT_PROTOCOL - 1, false),
        ] {
            let registry = Registry::default();
            let (user, mut events) = handle(1);
            registry.add_dashboard(user, vec![row(role)]);
            let (outbound, _device_rx) = mpsc::unbounded_channel();
            registry.add_device(MACHINE, 1, DeviceInfo { version: None, protocol, ..DeviceInfo::default() }, outbound);
            assert_eq!(last_view(&mut events).map(|view| view.text), Some(offered), "{role:?} on {protocol}");
        }
    }

    /// Ctrl+Alt+Del has input's gate: control (or the owner), watching,
    /// elevated, on a machine new enough to press it.
    #[test]
    fn sas_needs_control_elevation_and_the_protocol() {
        let registry = Registry::default();
        let (mut owner, mut events) = handle(1);
        owner.step_up = StepUp { mfa: true, at: None };
        let dashboard = registry.add_dashboard(owner, vec![row(OWNER)]);
        let (outbound, mut device_rx) = mpsc::unbounded_channel();
        registry.add_device(MACHINE, 1, DeviceInfo { version: None, protocol: SAS_PROTOCOL, ..DeviceInfo::default() }, outbound);
        assert!(last_view(&mut events).is_some_and(|view| view.sas));
        assert!(!registry.sas(dashboard, MACHINE, "sealed".to_owned()), "not watching");
        assert!(registry.start_view(dashboard, MACHINE, join(), false));
        while next(&mut device_rx).is_some() {}
        assert!(!registry.sas(dashboard, MACHINE, "sealed".to_owned()), "not elevated");
        assert!(next(&mut device_rx).is_none());
        registry.note_step_up(1, auth::now());
        registry.elevate(dashboard, MACHINE);
        assert!(registry.sas(dashboard, MACHINE, "sealed".to_owned()));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::Sas { viewer, .. }) if viewer == dashboard));

        // A view share is never offered it, and the relay drops it anyway.
        let registry = Registry::default();
        let (handle, mut events) = handle(2);
        let dashboard = registry.add_dashboard(handle, vec![row(VIEW)]);
        let (outbound, mut device_rx) = mpsc::unbounded_channel();
        registry.add_device(MACHINE, 1, DeviceInfo { version: None, protocol: SAS_PROTOCOL, ..DeviceInfo::default() }, outbound);
        assert!(last_view(&mut events).is_some_and(|view| !view.sas));
        assert!(registry.start_view(dashboard, MACHINE, join(), false));
        while next(&mut device_rx).is_some() {}
        assert!(!registry.sas(dashboard, MACHINE, "sealed".to_owned()));
        assert!(next(&mut device_rx).is_none());

        // An older machine would ignore it; it isn't offered or passed on.
        let (registry, dashboard, _connection, mut device_rx, mut events) = watching_quality(CONTROL);
        assert!(last_view(&mut events).is_some_and(|view| !view.sas));
        assert!(!registry.sas(dashboard, MACHINE, "sealed".to_owned()));
        assert!(next(&mut device_rx).is_none());
    }

    /// The machine's answer goes to the viewer that asked, and nobody else.
    #[test]
    fn sas_answers_reach_only_the_viewer() {
        let (registry, dashboard, _device_rx, mut events) = watching(CONTROL);
        while events.try_recv().is_ok() {}
        registry.answer(MACHINE, dashboard, Answer::Sas { sealed: "done".to_owned() });
        let Ok(Outbound::Event(event)) = events.try_recv() else { panic!("no answer") };
        assert!(matches!(*event, DashboardEvent::Sas { ref sealed, .. } if sealed == "done"));
        registry.answer(MACHINE, dashboard + 1, Answer::Sas { sealed: "stray".to_owned() });
        assert!(events.try_recv().is_err());
    }

    fn sas_events(events: &mut mpsc::UnboundedReceiver<Outbound>) -> Vec<String> {
        let mut found = Vec::new();
        while let Ok(outbound) = events.try_recv() {
            if let Outbound::Event(event) = outbound
                && let DashboardEvent::Sas { sealed, .. } = *event
            {
                found.push(sealed);
            }
        }
        found
    }

    /// Two dashboards watching: the one that asked gets the answer, the
    /// other (the owner, even) sees none of it.
    #[test]
    fn sas_answers_skip_other_viewers() {
        let registry = Registry::default();
        let (owner, mut owner_events) = handle(1);
        let owner = registry.add_dashboard(owner, vec![row(OWNER)]);
        let (control, mut control_events) = handle(2);
        let control = registry.add_dashboard(control, vec![row(CONTROL)]);
        let (outbound, mut device_rx) = mpsc::unbounded_channel();
        registry.add_device(MACHINE, 1, DeviceInfo { version: None, protocol: SAS_PROTOCOL, ..DeviceInfo::default() }, outbound);
        assert!(registry.start_view(owner, MACHINE, join(), false));
        assert!(registry.start_view(control, MACHINE, join(), false));
        while next(&mut device_rx).is_some() {}
        assert!(registry.sas(control, MACHINE, "sealed".to_owned()));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::Sas { viewer, .. }) if viewer == control));
        sas_events(&mut owner_events);
        sas_events(&mut control_events);
        registry.answer(MACHINE, control, Answer::Sas { sealed: "pressed".to_owned() });
        assert_eq!(sas_events(&mut control_events), ["pressed"]);
        assert!(sas_events(&mut owner_events).is_empty());
    }

    /// Dev gets a shell and files, never input, so never Ctrl+Alt+Del; and
    /// a viewer that stopped watching can't press it any more.
    #[test]
    fn sas_refused_to_dev_and_after_watching_ends() {
        let registry = Registry::default();
        let (dev, mut events) = handle(2);
        let dev = registry.add_dashboard(dev, vec![row(DEV)]);
        let (outbound, mut device_rx) = mpsc::unbounded_channel();
        registry.add_device(MACHINE, 1, DeviceInfo { version: None, protocol: SAS_PROTOCOL, ..DeviceInfo::default() }, outbound);
        assert!(last_view(&mut events).is_some_and(|view| !view.sas));
        registry.start_view(dev, MACHINE, join(), false);
        while next(&mut device_rx).is_some() {}
        assert!(!registry.sas(dev, MACHINE, "sealed".to_owned()));
        assert!(next(&mut device_rx).is_none());

        let registry = Registry::default();
        let (control, _events) = handle(2);
        let control = registry.add_dashboard(control, vec![row(CONTROL)]);
        let (outbound, mut device_rx) = mpsc::unbounded_channel();
        registry.add_device(MACHINE, 1, DeviceInfo { version: None, protocol: SAS_PROTOCOL, ..DeviceInfo::default() }, outbound);
        assert!(registry.start_view(control, MACHINE, join(), false));
        assert!(registry.sas(control, MACHINE, "sealed".to_owned()));
        registry.stop_view(control, MACHINE);
        while next(&mut device_rx).is_some() {}
        assert!(!registry.sas(control, MACHINE, "sealed".to_owned()));
        assert!(next(&mut device_rx).is_none());
        // Nor on a machine that isn't connected.
        assert!(!registry.sas(control, "another-machine", "sealed".to_owned()));
    }

    /// Ending a process takes control, dev or the owner, watching, elevated,
    /// on a machine new enough to do it.
    #[test]
    fn end_process_needs_the_role_elevation_and_the_protocol() {
        let registry = Registry::default();
        let (mut owner, mut events) = handle(1);
        owner.step_up = StepUp { mfa: true, at: None };
        let dashboard = registry.add_dashboard(owner, vec![row(OWNER)]);
        let (outbound, mut device_rx) = mpsc::unbounded_channel();
        registry.add_device(MACHINE, 1, DeviceInfo { version: None, protocol: END_PROCESS_PROTOCOL, ..DeviceInfo::default() }, outbound);
        assert!(last_view(&mut events).is_some_and(|view| view.end_process));
        assert!(!registry.end_process(dashboard, MACHINE, "sealed".to_owned()), "not watching");
        assert!(registry.start_view(dashboard, MACHINE, join(), false));
        while next(&mut device_rx).is_some() {}
        assert!(!registry.end_process(dashboard, MACHINE, "sealed".to_owned()), "not elevated");
        assert!(next(&mut device_rx).is_none());
        registry.note_step_up(1, auth::now());
        registry.elevate(dashboard, MACHINE);
        assert!(registry.end_process(dashboard, MACHINE, "sealed".to_owned()));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::EndProcess { viewer, .. }) if viewer == dashboard));

        // A machine one protocol older would ignore it: not offered, not sent.
        let (registry, dashboard, mut device_rx, mut events) = watching_on(OWNER, END_PROCESS_PROTOCOL - 1);
        assert!(last_view(&mut events).is_some_and(|view| !view.end_process));
        assert!(!registry.end_process(dashboard, MACHINE, "sealed".to_owned()));
        assert!(next(&mut device_rx).is_none());
    }

    /// Control and dev may end processes as the owner may; a view share
    /// never, nor anyone who stopped watching or whose step-up ran out.
    #[test]
    fn end_process_follows_the_role() {
        for (role, allowed) in [(OWNER, true), (CONTROL, true), (DEV, true), (VIEW, false)] {
            let registry = Registry::default();
            let (user, mut events) = handle(if role == OWNER { 1 } else { 2 });
            let dashboard = registry.add_dashboard(user, vec![row(role)]);
            let (outbound, mut device_rx) = mpsc::unbounded_channel();
            registry.add_device(MACHINE, 1, DeviceInfo { version: None, protocol: END_PROCESS_PROTOCOL, ..DeviceInfo::default() }, outbound);
            assert_eq!(last_view(&mut events).map(|view| view.end_process), Some(allowed), "{role:?}");
            assert!(registry.start_view(dashboard, MACHINE, join(), false));
            while next(&mut device_rx).is_some() {}
            assert_eq!(registry.end_process(dashboard, MACHINE, "sealed".to_owned()), allowed, "{role:?}");
            assert_eq!(matches!(next(&mut device_rx), Some(DeviceCommand::EndProcess { .. })), allowed, "{role:?}");
            registry.stop_view(dashboard, MACHINE);
            while next(&mut device_rx).is_some() {}
            assert!(!registry.end_process(dashboard, MACHINE, "sealed".to_owned()), "{role:?} after watching");
        }

        // A step-up older than the window doesn't elevate the view.
        let registry = Registry::default();
        let (mut control, _events) = handle(2);
        control.step_up = StepUp { mfa: true, at: Some(auth::now() - STEP_UP_WINDOW - 1) };
        let dashboard = registry.add_dashboard(control, vec![row(CONTROL)]);
        let (outbound, mut device_rx) = mpsc::unbounded_channel();
        registry.add_device(MACHINE, 1, DeviceInfo { version: None, protocol: END_PROCESS_PROTOCOL, ..DeviceInfo::default() }, outbound);
        assert!(registry.start_view(dashboard, MACHINE, join(), false));
        registry.elevate(dashboard, MACHINE);
        while next(&mut device_rx).is_some() {}
        assert!(!registry.end_process(dashboard, MACHINE, "sealed".to_owned()), "stale step-up");
        assert!(next(&mut device_rx).is_none());
    }

    /// The machine's answer goes to the viewer that asked, and nobody else.
    #[test]
    fn end_process_answers_reach_only_the_viewer() {
        let (registry, dashboard, _device_rx, mut events) = watching(CONTROL);
        while events.try_recv().is_ok() {}
        registry.answer(MACHINE, dashboard, Answer::EndProcess { sealed: "ended".to_owned() });
        let Ok(Outbound::Event(event)) = events.try_recv() else { panic!("no answer") };
        assert!(matches!(*event, DashboardEvent::EndProcess { ref sealed, .. } if sealed == "ended"));
        registry.answer(MACHINE, dashboard + 1, Answer::EndProcess { sealed: "stray".to_owned() });
        assert!(events.try_recv().is_err());
    }

    /// Whoever hears the machine may choose what it plays on, and nobody else.
    #[test]
    fn the_output_device_goes_with_the_sound() {
        let (registry, dashboard, mut device_rx, _events) = watching("screen.watch,screen.control");
        assert!(!registry.audio_devices(dashboard, MACHINE, "sealed".to_owned()));
        assert!(!registry.audio_select(dashboard, MACHINE, "sealed".to_owned()));
        assert!(next(&mut device_rx).is_none());

        let (registry, dashboard, mut device_rx, _events) = watching(VIEW);
        assert!(registry.audio_devices(dashboard, MACHINE, "sealed".to_owned()));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::AudioDevices { viewer, .. }) if viewer == dashboard));
        assert!(registry.audio_select(dashboard, MACHINE, "sealed".to_owned()));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::AudioSelect { viewer, .. }) if viewer == dashboard));
    }

    /// Anyone watching may ping the machine, and only its own viewer hears
    /// the pong.
    #[test]
    fn pings_need_an_open_view() {
        let (registry, dashboard, mut device_rx, mut events) = watching(VIEW);
        assert!(registry.ping(dashboard, MACHINE, "1".to_owned()));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::Ping { viewer, .. }) if viewer == dashboard));
        while events.try_recv().is_ok() {}
        registry.answer(MACHINE, dashboard, Answer::Pong { nonce: "1".to_owned() });
        let event = events.try_recv().ok().and_then(|outbound| match outbound {
            Outbound::Event(event) => Some(*event),
            Outbound::Close | Outbound::GoingAway => None,
        });
        assert!(matches!(event, Some(DashboardEvent::Pong { nonce, .. }) if nonce == "1"));
        registry.stop_view(dashboard, MACHINE);
        assert!(!registry.ping(dashboard, MACHINE, "2".to_owned()));
    }

    /// A dashboard that isn't watching the machine, or can't see it at
    /// all, can't ping it, and a pong for it goes nowhere.
    #[test]
    fn pings_need_access_and_a_view() {
        let (registry, watcher, mut device_rx, _events) = watching(VIEW);
        // Can see the machine, but isn't watching it.
        let (idle_handle, mut idle_events) = handle(3);
        let idle = registry.add_dashboard(idle_handle, vec![row(VIEW)]);
        assert!(!registry.ping(idle, MACHINE, "1".to_owned()));
        // Can't see it at all.
        let (stranger_handle, _stranger_events) = handle(4);
        let stranger = registry.add_dashboard(stranger_handle, vec![]);
        assert!(!registry.ping(stranger, MACHINE, "1".to_owned()));
        // No such machine.
        assert!(!registry.ping(watcher, "machine-2", "1".to_owned()));
        assert!(next(&mut device_rx).is_none());
        // A pong addressed to a dashboard that isn't watching is dropped.
        while idle_events.try_recv().is_ok() {}
        registry.answer(MACHINE, idle, Answer::Pong { nonce: "1".to_owned() });
        assert!(idle_events.try_recv().is_err());
    }

    /// A machine too old to answer a ping is never sent one, and says so.
    #[test]
    fn pings_follow_the_protocol() {
        let registry = Registry::default();
        let (handle, mut events) = handle(2);
        let dashboard = registry.add_dashboard(handle, vec![row(VIEW)]);
        let (outbound, mut device_rx) = mpsc::unbounded_channel();
        registry.add_device(MACHINE, 1, DeviceInfo { version: None, protocol: POWER_PROTOCOL, ..DeviceInfo::default() }, outbound);
        assert!(last_view(&mut events).is_some_and(|view| !view.ping));
        assert!(registry.start_view(dashboard, MACHINE, join(), false));
        while next(&mut device_rx).is_some() {}
        assert!(!registry.ping(dashboard, MACHINE, "1".to_owned()));
        assert!(next(&mut device_rx).is_none());
    }

    /// Only machines new enough to list their devices offer the picker.
    #[test]
    fn audio_devices_follow_the_protocol() {
        let registry = Registry::default();
        let (handle, mut events) = handle(1);
        registry.add_dashboard(handle, vec![row(VIEW)]);
        let (outbound, _device_rx) = mpsc::unbounded_channel();
        let info = DeviceInfo { version: None, protocol: POWER_PROTOCOL, ..DeviceInfo::default() };
        let connection = registry.add_device(MACHINE, 1, info, outbound);
        assert!(last_view(&mut events).is_some_and(|view| !view.audio_devices));
        registry.remove_device(MACHINE, connection, auth::now());
        let (outbound, _device_rx) = mpsc::unbounded_channel();
        let info = DeviceInfo { version: None, protocol: AUDIO_DEVICES_PROTOCOL, ..DeviceInfo::default() };
        registry.add_device(MACHINE, 1, info, outbound);
        assert!(last_view(&mut events).is_some_and(|view| view.audio_devices));
    }

    /// The last machine view `events` carries.
    fn last_view(events: &mut mpsc::UnboundedReceiver<Outbound>) -> Option<MachineView> {
        let mut last = None;
        while let Ok(Outbound::Event(event)) = events.try_recv() {
            match *event {
                DashboardEvent::MachineUpdated { machine } => last = Some(machine),
                DashboardEvent::Snapshot { mut machines, .. } => last = machines.pop(),
                _ => {}
            }
        }
        last
    }

    /// A machine that said it's restarting shows so while it's gone, and
    /// stops the moment it's back.
    #[test]
    fn restarting_lasts_until_the_machine_is_back() {
        let registry = Registry::default();
        let (handle, mut events) = handle(1);
        registry.add_dashboard(handle, vec![row(OWNER)]);
        let (outbound, _device_rx) = mpsc::unbounded_channel();
        let info = DeviceInfo { version: None, protocol: POWER_PROTOCOL, ..DeviceInfo::default() };
        let connection = registry.add_device(MACHINE, 1, info.clone(), outbound);
        assert!(last_view(&mut events).is_some_and(|view| view.power && !view.restarting));

        registry.going_down(MACHINE, connection + 1, true); // not its connection
        assert!(last_view(&mut events).is_none());
        registry.going_down(MACHINE, connection, true);
        assert!(last_view(&mut events).is_some_and(|view| view.restarting));
        registry.remove_device(MACHINE, connection, auth::now());
        assert!(last_view(&mut events).is_some_and(|view| view.restarting && !view.online && !view.power));
        registry.restart_overdue(MACHINE); // not overdue yet
        assert!(last_view(&mut events).is_none());

        let (outbound, _device_rx) = mpsc::unbounded_channel();
        registry.add_device(MACHINE, 1, info, outbound);
        assert!(last_view(&mut events).is_some_and(|view| view.online && !view.restarting));
    }

    /// Only what the machine says it can do, and only to who may ask for it.
    #[test]
    fn sleep_is_offered_where_it_works() {
        let offered = |role, sleep, hibernate| {
            let registry = Registry::default();
            let (handle, mut events) = handle(1);
            registry.add_dashboard(handle, vec![row(role)]);
            let (outbound, _device_rx) = mpsc::unbounded_channel();
            let info = DeviceInfo { version: None, protocol: POWER_PROTOCOL, sleep, hibernate, ..DeviceInfo::default() };
            registry.add_device(MACHINE, 1, info, outbound);
            last_view(&mut events).map(|view| (view.sleep, view.hibernate))
        };
        assert_eq!(offered(OWNER, true, false), Some((true, false)));
        assert_eq!(offered(CONTROL, false, true), Some((false, true)));
        assert_eq!(offered(VIEW, true, true), Some((false, false)));
        assert_eq!(offered(DEV, true, true), Some((false, false)));
    }

    /// A shut down isn't a restart: the machine is just offline after it.
    #[test]
    fn shutting_down_is_not_restarting() {
        let registry = Registry::default();
        let (handle, mut events) = handle(1);
        registry.add_dashboard(handle, vec![row(OWNER)]);
        let (outbound, _device_rx) = mpsc::unbounded_channel();
        let connection = registry.add_device(MACHINE, 1, DeviceInfo::default(), outbound);
        assert!(last_view(&mut events).is_some_and(|view| !view.power));
        registry.going_down(MACHINE, connection, false);
        registry.remove_device(MACHINE, connection, auth::now());
        assert!(last_view(&mut events).is_some_and(|view| !view.restarting));
    }

    /// Sound gets through while the picture waits for its next keyframe.
    #[test]
    fn audio_never_waits_for_a_keyframe() {
        let registry = Registry::default();
        let (events, _events_rx) = mpsc::unbounded_channel();
        let (frames, mut frames_rx) = mpsc::channel(8);
        let (bulk, _) = mpsc::channel(1);
        let handle =
            DashboardHandle { events, frames, bulk, user_id: 1, session_id: 1, email: "o@example.com".to_owned(), step_up: StepUp::default(), client: Client::default() };
        let dashboard = registry.add_dashboard(handle, vec![row(OWNER)]);
        let (outbound, mut device_rx) = mpsc::unbounded_channel();
        registry.add_device(MACHINE, 1, DeviceInfo::default(), outbound);
        assert!(registry.start_view(dashboard, MACHINE, join(), false));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::StartCapture { audio: true })));

        registry.forward_frame(MACHINE, Bytes::from_static(&[2, 0, 1])); // a delta: dropped
        registry.forward_frame(MACHINE, Bytes::from_static(&[2, 2, 2])); // audio: through
        registry.forward_frame(MACHINE, Bytes::from_static(&[2, 1, 3])); // a keyframe: through
        assert_eq!(frames_rx.try_recv().ok().as_deref(), Some([2, 2, 2].as_slice()));
        assert_eq!(frames_rx.try_recv().ok().as_deref(), Some([2, 1, 3].as_slice()));
        assert!(frames_rx.try_recv().is_err());
    }

    #[test]
    fn view_only_input_is_dropped() {
        let (registry, dashboard, mut device_rx, _events) = watching(VIEW);
        assert!(!registry.input(dashboard, MACHINE, "sealed".to_owned()));
        assert!(next(&mut device_rx).is_none());
    }

    #[test]
    fn input_needs_an_open_view() {
        let (registry, dashboard, mut device_rx, _events) = watching(CONTROL);
        registry.stop_view(dashboard, MACHINE);
        assert!(!registry.input(dashboard, MACHINE, "sealed".to_owned()));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::ViewerLeft { viewer }) if viewer == dashboard));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::StopCapture)));
    }

    /// The machine hears who left before it's told to stop, so it can let
    /// go of their input and rekey the stream.
    #[test]
    fn leaving_tells_the_machine() {
        let (registry, dashboard, mut device_rx, _events) = watching(CONTROL);
        registry.remove_dashboard(dashboard);
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::ViewerLeft { viewer }) if viewer == dashboard));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::StopCapture)));
    }

    /// Other permissions end the view, so that it starts over with them.
    #[test]
    fn new_permissions_restart_the_view() {
        let (registry, dashboard, mut device_rx, mut events) = watching(CONTROL);
        // Something else in the fleet changed.
        registry.set_access(2, vec![row(CONTROL)]);
        registry.set_access(3, vec![row(VIEW)]);
        assert!(next(&mut device_rx).is_none());
        registry.set_access(2, vec![row(VIEW)]);
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::ViewerLeft { viewer }) if viewer == dashboard));
        let mut ended = false;
        while let Ok(Outbound::Event(event)) = events.try_recv() {
            ended |= matches!(*event, DashboardEvent::CaptureEnded { .. });
        }
        assert!(ended);
        assert!(!registry.input(dashboard, MACHINE, "sealed".to_owned()));

        assert!(registry.start_view(dashboard, MACHINE, join(), false));
        registry.set_access(2, Vec::new());
        let mut removed = false;
        while let Ok(Outbound::Event(event)) = events.try_recv() {
            removed |= matches!(*event, DashboardEvent::MachineRemoved { .. });
        }
        assert!(removed && !registry.is_watching(2, MACHINE));
        assert!(!registry.start_view(dashboard, MACHINE, join(), false));
    }

    /// One that isn't in a fleet yet is there to add, and no more.
    #[test]
    fn a_new_machine_does_nothing_yet() {
        let registry = Registry::default();
        let (handle, mut events) = handle(1);
        let dashboard = registry.add_dashboard(handle, vec![MachineRow { access: None, ..row(OWNER) }]);
        let (outbound, mut device_rx) = mpsc::unbounded_channel();
        registry.add_device(MACHINE, 1, DeviceInfo { protocol: DISPLAYS_PROTOCOL, ..DeviceInfo::default() }, outbound);
        let view = last_view(&mut events).unwrap();
        assert!(view.fleet.is_none() && view.permissions.is_empty() && !view.owner && !view.power && !view.config);
        assert!(!registry.start_view(dashboard, MACHINE, join(), false));
        assert!(!registry.start_view(dashboard, MACHINE, join(), true));
        assert!(next(&mut device_rx).is_none());
    }

    /// A refused viewer is told why and gets no more frames.
    #[test]
    fn rejected_viewers_are_detached() {
        let (registry, dashboard, mut device_rx, mut events) = watching(VIEW);
        registry.answer(MACHINE, dashboard, Answer::Reject { reason: "no grant".to_owned() });
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::ViewerLeft { .. })));
        let mut rejected = false;
        while let Ok(Outbound::Event(event)) = events.try_recv() {
            rejected |= matches!(*event, DashboardEvent::ViewRejected { .. });
        }
        assert!(rejected);
        assert!(!registry.is_watching(2, MACHINE));
    }

    /// A view share's request still reaches the machine, which decides from
    /// its config; it needs an open view all the same.
    #[test]
    fn clipboard_requests_need_an_open_view() {
        let (registry, dashboard, mut device_rx, _events) = watching(VIEW);
        assert!(registry.clipboard(dashboard, MACHINE, "sealed".to_owned()));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::Clipboard { viewer, .. }) if viewer == dashboard));
        registry.stop_view(dashboard, MACHINE);
        while next(&mut device_rx).is_some() {}
        assert!(!registry.clipboard(dashboard, MACHINE, "sealed".to_owned()));
        assert!(next(&mut device_rx).is_none());
    }

    /// Clipboard text goes to the viewer it was sealed for, and nobody else.
    #[test]
    fn clipboard_text_reaches_only_its_viewer() {
        let (registry, dashboard, _device_rx, mut events) = watching(CONTROL);
        let (handle, mut other_events) = handle(3);
        let other = registry.add_dashboard(handle, vec![row(CONTROL)]);
        assert!(registry.start_view(other, MACHINE, join(), false));
        while events.try_recv().is_ok() {}
        while other_events.try_recv().is_ok() {}

        registry.answer(MACHINE, dashboard, Answer::Clipboard { sealed: "text".to_owned() });
        let Ok(Outbound::Event(event)) = events.try_recv() else { panic!("no clipboard event") };
        assert!(matches!(*event, DashboardEvent::Clipboard { ref sealed, .. } if sealed == "text"));
        assert!(other_events.try_recv().is_err());
    }

    /// A picture's requests (hello, acks) pass for any role watching, as
    /// clipboard requests do: whether a view share may read pictures is the
    /// machine's config to say. Only to a machine that has the channel.
    #[test]
    fn clipboard_image_requests_need_an_open_view_and_the_protocol() {
        let (registry, dashboard, mut device_rx, _events) = watching_on(VIEW, IMAGE_CLIPBOARD_PROTOCOL);
        assert!(registry.clipboard_image(dashboard, MACHINE, "sealed".to_owned()));
        assert!(
            matches!(next(&mut device_rx), Some(DeviceCommand::ClipboardImage { viewer, .. }) if viewer == dashboard)
        );
        registry.stop_view(dashboard, MACHINE);
        while next(&mut device_rx).is_some() {}
        assert!(!registry.clipboard_image(dashboard, MACHINE, "sealed".to_owned()));
        assert!(next(&mut device_rx).is_none());

        // An older machine stays text-only: nothing it wouldn't know is sent.
        let (registry, dashboard, mut device_rx, _events) = watching_on(CONTROL, SAS_PROTOCOL);
        assert!(!registry.clipboard_image(dashboard, MACHINE, "sealed".to_owned()));
        assert!(!registry.clipboard_image_put(dashboard, MACHINE, "sealed".to_owned()));
        assert!(next(&mut device_rx).is_none());
        // Text still goes.
        assert!(registry.clipboard(dashboard, MACHINE, "sealed".to_owned()));
    }

    /// Pasting a picture needs control, as pasting text does on the
    /// machine, and an open view; no fresh factor, as with text.
    #[test]
    fn pasting_pictures_needs_control() {
        let (registry, dashboard, mut device_rx, _events) = watching_on(VIEW, IMAGE_CLIPBOARD_PROTOCOL);
        assert!(!registry.clipboard_image_put(dashboard, MACHINE, "sealed".to_owned()));
        assert!(next(&mut device_rx).is_none());

        let registry = Registry::default();
        let (mut owner, _events) = handle(1);
        owner.step_up = StepUp { mfa: true, at: None };
        let dashboard = registry.add_dashboard(owner, vec![row(CONTROL)]);
        let (outbound, mut device_rx) = mpsc::unbounded_channel();
        registry.add_device(MACHINE, 1, DeviceInfo { version: None, protocol: IMAGE_CLIPBOARD_PROTOCOL, ..DeviceInfo::default() }, outbound);
        assert!(!registry.clipboard_image_put(dashboard, MACHINE, "sealed".to_owned()), "not watching");
        assert!(registry.start_view(dashboard, MACHINE, join(), false));
        while next(&mut device_rx).is_some() {}
        assert!(registry.clipboard_image_put(dashboard, MACHINE, "sealed".to_owned()));
        assert!(
            matches!(next(&mut device_rx), Some(DeviceCommand::ClipboardImagePut { viewer, .. }) if viewer == dashboard)
        );
    }

    /// A picture's progress and outcome go with the events, to the viewer
    /// they're for alone, never on the droppable bulk queue.
    #[test]
    fn picture_replies_ride_the_events() {
        let (registry, dashboard, _device_rx, mut events) = watching_on(CONTROL, IMAGE_CLIPBOARD_PROTOCOL);
        while events.try_recv().is_ok() {}
        registry.answer(MACHINE, dashboard, Answer::ClipboardImageReply { sealed: "done".to_owned() });
        let Ok(Outbound::Event(event)) = events.try_recv() else { panic!("no reply") };
        assert!(matches!(*event, DashboardEvent::ClipboardImageReply { ref sealed, .. } if sealed == "done"));
        registry.answer(MACHINE, dashboard + 1, Answer::ClipboardImageReply { sealed: "stray".to_owned() });
        assert!(events.try_recv().is_err());
    }

    /// A picture's chunks go on the bounded queue of the viewer they're
    /// for, as file data does, never with the events text goes with.
    #[test]
    fn pictures_reach_only_their_viewer_on_the_bulk_queue() {
        let registry = Registry::default();
        let (events, mut events_rx) = mpsc::unbounded_channel();
        let (frames, _frames_rx) = mpsc::channel(1);
        let (bulk, mut bulk_rx) = mpsc::channel(4);
        let handle = DashboardHandle {
            events,
            frames,
            bulk,
            user_id: 2,
            session_id: 2,
            email: "user2@example.com".to_owned(),
            step_up: StepUp::default(),
            client: Client::default(),
        };
        let dashboard = registry.add_dashboard(handle, vec![row(VIEW)]);
        let (other_handle, mut other_events) = self::handle(3);
        let other = registry.add_dashboard(other_handle, vec![row(CONTROL)]);
        let (outbound, _device_rx) = mpsc::unbounded_channel();
        registry.add_device(MACHINE, 1, DeviceInfo { version: None, protocol: IMAGE_CLIPBOARD_PROTOCOL, ..DeviceInfo::default() }, outbound);
        let chunk = |sealed: &str| DashboardEvent::ClipboardImage { device_id: MACHINE.to_owned(), sealed: sealed.to_owned() };
        assert!(!registry.forward_bulk(MACHINE, dashboard, chunk("early")), "not watching");
        assert!(registry.start_view(dashboard, MACHINE, join(), false));
        assert!(registry.start_view(other, MACHINE, join(), false));
        while events_rx.try_recv().is_ok() {}
        while other_events.try_recv().is_ok() {}

        assert!(registry.forward_bulk(MACHINE, dashboard, chunk("a")));
        assert!(matches!(bulk_rx.try_recv(), Ok(DashboardEvent::ClipboardImage { ref sealed, .. }) if sealed == "a"));
        assert!(events_rx.try_recv().is_err());
        assert!(other_events.try_recv().is_err());
    }

    /// The owner pastes pictures too; nothing goes to a machine the
    /// dashboard has no access to, nor after the view stops, nor to one a
    /// protocol short of the channel.
    #[test]
    fn picture_gating_edges() {
        let (registry, dashboard, mut device_rx, _events) = watching_on(OWNER, IMAGE_CLIPBOARD_PROTOCOL);
        assert!(registry.clipboard_image_put(dashboard, MACHINE, "sealed".to_owned()));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::ClipboardImagePut { .. })));
        assert!(registry.clipboard_image(dashboard, MACHINE, "sealed".to_owned()));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::ClipboardImage { .. })));
        assert!(!registry.clipboard_image_put(dashboard, "machine-2", "sealed".to_owned()));
        assert!(!registry.clipboard_image(dashboard, "machine-2", "sealed".to_owned()));
        registry.stop_view(dashboard, MACHINE);
        while next(&mut device_rx).is_some() {}
        assert!(!registry.clipboard_image_put(dashboard, MACHINE, "sealed".to_owned()));
        assert!(!registry.clipboard_image(dashboard, MACHINE, "sealed".to_owned()));
        assert!(next(&mut device_rx).is_none());

        // One protocol short: neither requests nor chunks.
        let (registry, dashboard, mut device_rx, _events) = watching_on(OWNER, IMAGE_CLIPBOARD_PROTOCOL - 1);
        assert!(!registry.clipboard_image(dashboard, MACHINE, "sealed".to_owned()));
        assert!(!registry.clipboard_image_put(dashboard, MACHINE, "sealed".to_owned()));
        assert!(next(&mut device_rx).is_none());
    }

    /// A viewer whose bulk queue is full loses the chunk: it never spills
    /// into its events, and never reaches another viewer.
    #[test]
    fn pictures_for_a_full_bulk_queue_are_dropped() {
        let registry = Registry::default();
        let (events, mut events_rx) = mpsc::unbounded_channel();
        let (frames, _frames_rx) = mpsc::channel(1);
        let (bulk, mut bulk_rx) = mpsc::channel(1);
        let handle = DashboardHandle {
            events,
            frames,
            bulk,
            user_id: 2,
            session_id: 2,
            email: "user2@example.com".to_owned(),
            step_up: StepUp::default(),
            client: Client::default(),
        };
        let dashboard = registry.add_dashboard(handle, vec![row(CONTROL)]);
        let (outbound, _device_rx) = mpsc::unbounded_channel();
        registry.add_device(MACHINE, 1, DeviceInfo { version: None, protocol: IMAGE_CLIPBOARD_PROTOCOL, ..DeviceInfo::default() }, outbound);
        assert!(registry.start_view(dashboard, MACHINE, join(), false));
        while events_rx.try_recv().is_ok() {}
        let chunk =
            |sealed: &str| DashboardEvent::ClipboardImage { device_id: MACHINE.to_owned(), sealed: sealed.to_owned() };
        assert!(registry.forward_bulk(MACHINE, dashboard, chunk("1")));
        assert!(!registry.forward_bulk(MACHINE, dashboard, chunk("2")), "queue full");
        assert!(events_rx.try_recv().is_err());
        assert!(matches!(bulk_rx.try_recv(), Ok(DashboardEvent::ClipboardImage { ref sealed, .. }) if sealed == "1"));
        assert!(bulk_rx.try_recv().is_err());
        // To a viewer id that isn't watching: nothing.
        assert!(!registry.forward_bulk(MACHINE, dashboard + 1000, chunk("3")));
        // From a machine this dashboard isn't watching: nothing.
        assert!(!registry.forward_bulk("machine-2", dashboard, chunk("4")));
    }

    /// Files need control, and an open view.
    #[test]
    fn file_requests_need_control() {
        let (registry, dashboard, mut device_rx, _events) = watching(VIEW);
        assert!(!registry.file(dashboard, MACHINE, "sealed".to_owned()));
        assert!(next(&mut device_rx).is_none());

        let (registry, dashboard, mut device_rx, _events) = watching(CONTROL);
        assert!(registry.file(dashboard, MACHINE, "sealed".to_owned()));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::File { viewer, .. }) if viewer == dashboard));
        registry.stop_view(dashboard, MACHINE);
        while next(&mut device_rx).is_some() {}
        assert!(!registry.file(dashboard, MACHINE, "sealed".to_owned()));
    }

    /// File data goes on the bounded queue of the viewer it's for, and is
    /// dropped rather than queued without limit.
    #[test]
    fn file_data_is_bounded() {
        let registry = Registry::default();
        let (events, _events_rx) = mpsc::unbounded_channel();
        let (frames, _frames_rx) = mpsc::channel(1);
        let (bulk, mut files_rx) = mpsc::channel(2);
        let handle =
            DashboardHandle {
                events,
                frames,
                bulk,
                user_id: 2,
                session_id: 2,
                email: "user2@example.com".to_owned(),
                step_up: StepUp::default(),
                client: Client::default(),
            };
        let dashboard = registry.add_dashboard(handle, vec![row(CONTROL)]);
        let (outbound, _device_rx) = mpsc::unbounded_channel();
        registry.add_device(MACHINE, 1, DeviceInfo::default(), outbound);
        let file = |sealed: &str| DashboardEvent::File { device_id: MACHINE.to_owned(), sealed: sealed.to_owned() };
        assert!(!registry.forward_bulk(MACHINE, dashboard, file("early")));
        assert!(registry.start_view(dashboard, MACHINE, join(), false));

        assert!(registry.forward_bulk(MACHINE, dashboard, file("a")));
        assert!(registry.forward_bulk(MACHINE, dashboard, file("b")));
        assert!(!registry.forward_bulk(MACHINE, dashboard, file("c")));
        assert!(matches!(files_rx.try_recv(), Ok(DashboardEvent::File { ref sealed, .. }) if sealed == "a"));
    }

    /// A dev share is a viewer for its shell and files: it doesn't start
    /// capture, gets no frames, and can't send input.
    #[test]
    fn dev_shares_get_a_shell_and_no_video() {
        let registry = Registry::default();
        let (handle, _events) = handle(2);
        let dashboard = registry.add_dashboard(handle, vec![row(DEV)]);
        let (outbound, mut device_rx) = mpsc::unbounded_channel();
        registry.add_device(MACHINE, 1, DeviceInfo::default(), outbound);
        assert!(registry.start_view(dashboard, MACHINE, join(), false));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::ViewerJoin { .. })));
        assert!(next(&mut device_rx).is_none(), "no capture for a dev share");

        assert!(!registry.input(dashboard, MACHINE, "sealed".to_owned()));
        assert!(registry.shell(dashboard, MACHINE, "sealed".to_owned()));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::Shell { .. })));
        assert!(registry.file(dashboard, MACHINE, "sealed".to_owned()));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::File { .. })));

        registry.stop_view(dashboard, MACHINE);
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::ViewerLeft { .. })));
        assert!(next(&mut device_rx).is_none(), "nothing to stop");
    }

    /// What scripts it runs is for those who may have a shell. A view without
    /// watching is for them too, and for those who see its numbers or config.
    #[test]
    fn scripts_go_where_shells_may() {
        for (role, may) in [(OWNER, true), (DEV, true), (CONTROL, false), (VIEW, false)] {
            let opens = may || row(role).has_permission(may::CONFIG_SEE);
            assert_eq!(opens, role != VIEW);
            let registry = Registry::default();
            let (handle, mut events) = handle(1);
            let dashboard = registry.add_dashboard(handle, vec![row(role)]);
            let (outbound, mut device_rx) = mpsc::unbounded_channel();
            let scripts = vec!["shell".to_owned()];
            let connection =
                registry.add_device(MACHINE, 1, DeviceInfo { scripts: scripts.clone(), ..DeviceInfo::default() }, outbound);
            assert_eq!(last_view(&mut events).unwrap().scripts, if may { scripts } else { Vec::new() });
            assert_eq!(registry.start_view(dashboard, MACHINE, join(), true), opens);
            assert_eq!(matches!(next(&mut device_rx), Some(DeviceCommand::ViewerJoin { .. })), opens);
            assert_eq!(registry.shell(dashboard, MACHINE, "sealed".to_owned()), may);
            registry.remove_device(MACHINE, connection, auth::now());
            assert!(last_view(&mut events).unwrap().scripts.is_empty());
        }
    }

    /// Control has video and input, and no shell.
    #[test]
    fn control_shares_get_no_shell() {
        let (registry, dashboard, mut device_rx, _events) = watching(CONTROL);
        assert!(!registry.shell(dashboard, MACHINE, "sealed".to_owned()));
        assert!(next(&mut device_rx).is_none());
        let (registry, dashboard, mut device_rx, _events) = watching(OWNER);
        assert!(registry.shell(dashboard, MACHINE, "sealed".to_owned()));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::Shell { .. })));
    }

    /// Capture stops when the last viewer that watches leaves, even with a
    /// dev share still there for its shell.
    #[test]
    fn capture_stops_with_the_last_video_viewer() {
        let (registry, watcher, mut device_rx, _events) = watching(CONTROL);
        let (handle, _dev_events) = handle(3);
        let mut dev_row = row(DEV);
        dev_row.owner_id = 1;
        let dev = registry.add_dashboard(handle, vec![dev_row]);
        assert!(registry.start_view(dev, MACHINE, join(), false));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::ViewerJoin { .. })));
        registry.stop_view(watcher, MACHINE);
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::ViewerLeft { .. })));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::StopCapture)));
    }

    /// A terminal on its own has nothing captured. The screen comes and goes
    /// beside it, in the same view.
    #[test]
    fn a_view_shows_the_screen_only_when_asked() {
        let registry = Registry::default();
        let (handle, mut events) = handle(1);
        let dashboard = registry.add_dashboard(handle, vec![row(OWNER)]);
        let (outbound, mut device_rx) = mpsc::unbounded_channel();
        registry.add_device(MACHINE, 1, DeviceInfo { protocol: CONFIG_PROTOCOL, ..DeviceInfo::default() }, outbound);
        registry.show_screen(dashboard, MACHINE, true);
        assert!(next(&mut device_rx).is_none(), "there's no view to show it in");

        assert!(registry.start_view_within(dashboard, MACHINE, join(), Wants::Tools, 0));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::ViewerJoin { .. })));
        assert_eq!(last_view(&mut events).unwrap().viewers.unwrap().len(), 1, "it's open all the same");
        assert!(registry.shell(dashboard, MACHINE, "sealed".to_owned()));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::Shell { .. })));

        for _ in 0..2 {
            registry.show_screen(dashboard, MACHINE, true);
            registry.show_screen(dashboard, MACHINE, true);
            assert!(matches!(next(&mut device_rx), Some(DeviceCommand::StartCapture { audio: true })));
            assert!(next(&mut device_rx).is_none(), "once is enough");
            registry.show_screen(dashboard, MACHINE, false);
            assert!(matches!(next(&mut device_rx), Some(DeviceCommand::StopCapture)));
        }
        registry.stop_view(dashboard, MACHINE);
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::ViewerLeft { .. })));
        assert!(next(&mut device_rx).is_none(), "it had stopped already");
    }

    #[test]
    fn hiding_the_screen_leaves_it_to_the_others() {
        let (registry, watcher, mut device_rx, _events) = watching(CONTROL);
        let (handle, _their_events) = handle(1);
        let owner = registry.add_dashboard(handle, vec![row(OWNER)]);
        assert!(registry.start_view_within(owner, MACHINE, join(), Wants::Tools, 0));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::ViewerJoin { .. })));
        // It captures already, but this one needs a keyframe.
        registry.show_screen(owner, MACHINE, true);
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::StartCapture { .. })));
        registry.show_screen(owner, MACHINE, false);
        assert!(next(&mut device_rx).is_none());
        registry.show_screen(watcher, MACHINE, false);
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::StopCapture)));

        // Nor is it for those who may not watch.
        let (guest, _guest_events) = self::handle(3);
        let guest = registry.add_dashboard(guest, vec![MachineRow { owner_id: 1, ..row(DEV) }]);
        assert!(registry.start_view_within(guest, MACHINE, join(), Wants::Tools, 0));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::ViewerJoin { .. })));
        registry.show_screen(guest, MACHINE, true);
        assert!(next(&mut device_rx).is_none());
    }

    #[test]
    fn tags_are_only_told_to_whose_they_are() {
        let registry = Registry::default();
        let (mine, mut my_events) = handle(1);
        registry.add_dashboard(mine, vec![row(OWNER)]);
        let (theirs, mut their_events) = handle(2);
        registry.add_dashboard(theirs, vec![row(VIEW)]);
        last_view(&mut my_events);
        last_view(&mut their_events);
        registry.set_tags(1, MACHINE, &["Work".to_owned()]);
        assert_eq!(last_view(&mut my_events).unwrap().tags, ["Work"]);
        assert!(last_view(&mut their_events).is_none());
        // Nor with what comes later.
        registry.rename(MACHINE, "Another name");
        assert_eq!(last_view(&mut my_events).unwrap().tags, ["Work"]);
        assert!(last_view(&mut their_events).unwrap().tags.is_empty());
    }

    /// A page with every machine's numbers is no reason to capture anyone's
    /// screen, nor to say that someone is watching.
    #[test]
    fn numbers_alone_start_no_capture() {
        let registry = Registry::default();
        let (handle, mut events) = handle(1);
        let dashboard = registry.add_dashboard(handle, vec![row(OWNER)]);
        let (outbound, mut device_rx) = mpsc::unbounded_channel();
        registry.add_device(MACHINE, 1, DeviceInfo { version: None, protocol: 12, ..DeviceInfo::default() }, outbound);
        assert!(registry.start_view(dashboard, MACHINE, join(), true));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::ViewerJoin { .. })));
        assert!(registry.metrics(dashboard, MACHINE, "sealed".into()));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::Metrics { .. })));
        assert_eq!(last_view(&mut events).unwrap().viewers, Some(Vec::new()));

        // Then the machine itself is opened, on the same connection.
        assert!(registry.start_view(dashboard, MACHINE, join(), false));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::StartCapture { .. })));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::ViewerJoin { .. })));
        assert_eq!(last_view(&mut events).unwrap().viewers.unwrap().len(), 1);
        registry.stop_view(dashboard, MACHINE);
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::ViewerLeft { .. })));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::StopCapture)));

        // Its config is seen the same way, without the numbers too.
        let (reader, _reader_events) = self::handle(2);
        let reader = registry.add_dashboard(reader, vec![row("config.see")]);
        assert!(registry.start_view(reader, MACHINE, join(), true));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::ViewerJoin { .. })));
        assert!(registry.config_get(reader, MACHINE, "sealed".into()));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::ConfigGet { .. })));

        // Without the right to the numbers there's nothing to start.
        let (guest, _guest_events) = self::handle(2);
        let guest = registry.add_dashboard(guest, vec![row(VIEW)]);
        assert!(!registry.start_view(guest, MACHINE, join(), true));
        assert_eq!(next(&mut device_rx).map(|_| ()), None);
    }

    fn quality(preset: Preset, bitrate: u32) -> StreamQuality {
        StreamQuality { preset, bitrate, fps: 60 }
    }

    /// A registry with a machine on the quality protocol and one dashboard
    /// of `role` watching it. Its frame queue is closed, so every frame
    /// offered to it counts as dropped.
    fn watching_quality(
        role: &str,
    ) -> (Registry, DashboardId, u64, mpsc::UnboundedReceiver<DeviceOutbound>, mpsc::UnboundedReceiver<Outbound>) {
        let registry = Registry::default();
        let (handle, events) = handle(if role == OWNER { 1 } else { 2 });
        let dashboard = registry.add_dashboard(handle, vec![row(role)]);
        let (outbound, mut device_rx) = mpsc::unbounded_channel();
        let connection =
            registry.add_device(MACHINE, 1, DeviceInfo { version: None, protocol: QUALITY_PROTOCOL, ..DeviceInfo::default() }, outbound);
        assert!(registry.start_view(dashboard, MACHINE, join(), false));
        while next(&mut device_rx).is_some() {}
        (registry, dashboard, connection, device_rx, events)
    }

    fn next_quality(events: &mut mpsc::UnboundedReceiver<Outbound>) -> Option<(Preset, u32)> {
        while let Ok(outbound) = events.try_recv() {
            if let Outbound::Event(event) = outbound
                && let DashboardEvent::Quality { preset, bitrate, .. } = *event
            {
                return Some((preset, bitrate));
            }
        }
        None
    }

    /// A video frame captured at `timestamp_us`.
    fn video_frame(timestamp_us: i64) -> Bytes {
        let mut frame = vec![2, 1];
        frame.extend_from_slice(&timestamp_us.to_le_bytes());
        frame.extend_from_slice(&[0; 100]);
        Bytes::from(frame)
    }

    /// Control chooses the preset; a view share can't, and neither can
    /// anyone on a machine too old for it.
    #[test]
    fn quality_needs_control_and_the_protocol() {
        let (registry, dashboard, _connection, mut device_rx, mut events) = watching_quality(CONTROL);
        assert!(last_view(&mut events).is_some_and(|view| view.quality));
        assert!(registry.quality(dashboard, MACHINE, "sealed".to_owned()));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::Quality { viewer, .. }) if viewer == dashboard));
        registry.stop_view(dashboard, MACHINE);
        assert!(!registry.quality(dashboard, MACHINE, "sealed".to_owned()));

        let (registry, dashboard, _connection, mut device_rx, mut events) = watching_quality(VIEW);
        assert!(last_view(&mut events).is_some_and(|view| !view.quality));
        assert!(!registry.quality(dashboard, MACHINE, "sealed".to_owned()));
        assert!(next(&mut device_rx).is_none());

        let (registry, dashboard, mut device_rx, _events) = watching(OWNER);
        assert!(!registry.quality(dashboard, MACHINE, "sealed".to_owned()));
        assert!(next(&mut device_rx).is_none());
    }

    /// Everyone watching hears what the stream is encoded at, and a viewer
    /// joining later hears it on joining.
    #[test]
    fn quality_reaches_every_viewer() {
        let (registry, _dashboard, connection, _device_rx, mut events) = watching_quality(VIEW);
        registry.set_quality(MACHINE, connection, quality(Preset::High, 8_000_000));
        assert_eq!(next_quality(&mut events), Some((Preset::High, 8_000_000)));
        // An older connection's word doesn't count.
        registry.set_quality(MACHINE, connection + 100, quality(Preset::Low, 1_000_000));
        assert_eq!(next_quality(&mut events), None);

        let (handle, mut late_events) = handle(3);
        let late = registry.add_dashboard(handle, vec![row(VIEW)]);
        assert!(registry.start_view(late, MACHINE, join(), false));
        assert_eq!(next_quality(&mut late_events), Some((Preset::High, 8_000_000)));
    }

    /// Everyone watching hears which displays there are and which one is
    /// shown, a late viewer on joining; only control chooses, and only on a
    /// machine new enough.
    #[test]
    fn displays_reach_every_viewer_and_control_chooses() {
        fn next_current(events: &mut mpsc::UnboundedReceiver<Outbound>) -> Option<String> {
            while let Ok(outbound) = events.try_recv() {
                if let Outbound::Event(event) = outbound
                    && let DashboardEvent::Displays { current, .. } = *event
                {
                    return Some(current);
                }
            }
            None
        }
        let shown = |current: &str| StreamDisplays { displays: Vec::new(), current: current.to_owned() };

        let registry = Registry::default();
        let (viewer, mut events) = handle(2);
        let viewer = registry.add_dashboard(viewer, vec![row(VIEW)]);
        let (outbound, mut device_rx) = mpsc::unbounded_channel();
        let info = DeviceInfo { version: None, protocol: DISPLAYS_PROTOCOL, ..DeviceInfo::default() };
        let connection = registry.add_device(MACHINE, 1, info, outbound);
        assert!(registry.start_view(viewer, MACHINE, join(), false));
        registry.set_displays(MACHINE, connection, shown("DISPLAY1"));
        assert_eq!(next_current(&mut events).as_deref(), Some("DISPLAY1"));
        registry.set_displays(MACHINE, connection + 100, shown("DISPLAY2"));
        assert_eq!(next_current(&mut events), None);
        assert!(!registry.display(viewer, MACHINE, "sealed".to_owned()));

        let (control, mut events) = handle(3);
        let control = registry.add_dashboard(control, vec![row(CONTROL)]);
        assert!(!registry.display(control, MACHINE, "sealed".to_owned()), "not watching");
        assert!(registry.start_view(control, MACHINE, join(), false));
        assert_eq!(next_current(&mut events).as_deref(), Some("DISPLAY1"));
        while next(&mut device_rx).is_some() {}
        assert!(registry.display(control, MACHINE, "sealed".to_owned()));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::Display { viewer, .. }) if viewer == control));

        let (registry, dashboard, _connection, mut device_rx, _events) = watching_quality(OWNER);
        assert!(!registry.display(dashboard, MACHINE, "sealed".to_owned()));
        assert!(next(&mut device_rx).is_none());
    }

    /// On Auto, a viewer that can't keep up has the relay lower the
    /// machine's bitrate once a tick has gone by; on a fixed preset,
    /// nothing is touched.
    #[test]
    fn auto_lowers_the_bitrate_for_a_viewer_falling_behind() {
        let (registry, _dashboard, connection, mut device_rx, _events) = watching_quality(VIEW);
        let start = Instant::now();
        registry.set_quality(MACHINE, connection, quality(Preset::Balanced, 4_000_000));
        for tick in 0..3_i64 {
            let at = start + std::time::Duration::from_millis(1100 * tick.unsigned_abs());
            registry.forward_frame_at(MACHINE, video_frame(tick * 1_100_000), at);
        }
        assert!(next(&mut device_rx).is_none(), "a fixed preset is left alone");

        registry.set_quality(MACHINE, connection, quality(Preset::Auto, 4_000_000));
        for tick in 3..6_i64 {
            let at = start + std::time::Duration::from_millis(1100 * tick.unsigned_abs());
            registry.forward_frame_at(MACHINE, video_frame(tick * 1_100_000), at);
        }
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::Bitrate { bitrate: 2_800_000 })));
        // The machine confirms it; the controller carries on from there.
        registry.set_quality(MACHINE, connection, quality(Preset::Auto, 2_800_000));
        assert!(next(&mut device_rx).is_none());
    }

    /// Frames `ticks` seconds' worth apart from `from`, one per 1.1 s.
    fn frames_over(registry: &Registry, start: Instant, ticks: std::ops::Range<i64>) {
        for tick in ticks {
            let at = start + std::time::Duration::from_millis(1100 * tick.unsigned_abs());
            registry.forward_frame_at(MACHINE, video_frame(tick * 1_100_000), at);
        }
    }

    fn bitrates(device_rx: &mut mpsc::UnboundedReceiver<DeviceOutbound>) -> Vec<u32> {
        let mut found = Vec::new();
        while let Ok(outbound) = device_rx.try_recv() {
            if let DeviceOutbound::Command(DeviceCommand::Bitrate { bitrate }) = outbound {
                found.push(bitrate);
            }
        }
        found
    }

    /// Leaving Auto stops the relay steering at once, and coming back to it
    /// starts from where the machine says it is.
    #[test]
    fn bitrate_only_goes_out_on_auto() {
        let (registry, _dashboard, connection, mut device_rx, _events) = watching_quality(VIEW);
        let start = Instant::now();
        registry.set_quality(MACHINE, connection, quality(Preset::Auto, 4_000_000));
        frames_over(&registry, start, 0..3);
        assert_eq!(bitrates(&mut device_rx), vec![2_800_000]);
        for preset in [Preset::Low, Preset::Balanced, Preset::High, Preset::Max] {
            registry.set_quality(MACHINE, connection, quality(preset, 8_000_000));
            frames_over(&registry, start, 3..20);
            assert!(bitrates(&mut device_rx).is_empty(), "{preset:?} was steered");
        }
        registry.set_quality(MACHINE, connection, quality(Preset::Auto, 8_000_000));
        frames_over(&registry, start, 20..23);
        assert_eq!(bitrates(&mut device_rx), vec![5_600_000]);
    }

    /// A machine too old for presets never hears a bitrate, even if it
    /// somehow said what it streams at.
    #[test]
    fn an_old_machine_is_never_steered() {
        let (registry, _dashboard, mut device_rx, _events) = watching(OWNER);
        let start = Instant::now();
        registry.set_quality(MACHINE, 1, quality(Preset::Auto, 4_000_000));
        frames_over(&registry, start, 0..10);
        assert!(bitrates(&mut device_rx).is_empty());
    }

    /// Once nobody watches, the stream's quality and Auto's state go with
    /// it: whoever watches next starts afresh from what the machine says.
    #[test]
    fn the_stream_is_forgotten_when_the_last_viewer_leaves() {
        let (registry, dashboard, connection, mut device_rx, mut events) = watching_quality(CONTROL);
        let start = Instant::now();
        registry.set_quality(MACHINE, connection, quality(Preset::Auto, 4_000_000));
        assert!(next_quality(&mut events).is_some());
        frames_over(&registry, start, 0..2);
        let _ = bitrates(&mut device_rx);
        registry.stop_view(dashboard, MACHINE);
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::ViewerLeft { .. })));
        assert!(matches!(next(&mut device_rx), Some(DeviceCommand::StopCapture)));
        assert!(registry.start_view(dashboard, MACHINE, join(), false));
        assert_eq!(next_quality(&mut events), None, "a stale quality from the last stream");
        frames_over(&registry, start, 2..10);
        assert!(bitrates(&mut device_rx).is_empty(), "steered a stream nobody said was on Auto");
    }

    /// A viewer that couldn't keep up stops counting once it leaves: the
    /// others' healthy queues let the bitrate climb again.
    #[test]
    fn a_slow_viewer_leaving_stops_the_cuts() {
        let (registry, slow, connection, mut device_rx, _events) = watching_quality(VIEW);
        let (events, _events_rx) = mpsc::unbounded_channel();
        let (frames, mut frames_rx) = mpsc::channel(32);
        let (bulk, _bulk_rx) = mpsc::channel(1);
        let fast = registry.add_dashboard(
            DashboardHandle {
                events,
                frames,
                bulk,
                user_id: 3,
                session_id: 3,
                email: "fast@example.com".to_owned(),
                step_up: StepUp::default(),
                client: Client::default(),
            },
            vec![row(VIEW)],
        );
        assert!(registry.start_view(fast, MACHINE, join(), false));
        let start = Instant::now();
        let mut tick = 0_i64;
        let mut feed = |registry: &Registry, ticks: i64| {
            for _ in 0..ticks {
                let at = start + std::time::Duration::from_millis(1100 * tick.unsigned_abs());
                // Keyframes, so the healthy viewer takes every one.
                let mut frame = video_frame(tick * 1_100_000).to_vec();
                frame[1] |= 0x01;
                registry.forward_frame_at(MACHINE, Bytes::from(frame), at);
                while frames_rx.try_recv().is_ok() {}
                tick += 1;
            }
        };
        registry.set_quality(MACHINE, connection, quality(Preset::Auto, 4_000_000));
        feed(&registry, 6);
        assert!(!bitrates(&mut device_rx).is_empty(), "the slow viewer's drops didn't count");
        registry.stop_view(slow, MACHINE);
        let _ = bitrates(&mut device_rx);
        feed(&registry, 20);
        let after = bitrates(&mut device_rx);
        assert!(after.windows(2).all(|pair| pair[1] >= pair[0]), "still cut after it left: {after:?}");
    }
    /// Answers only go to a dashboard that is watching that machine.
    #[test]
    fn answers_for_strangers_are_dropped() {
        let (registry, _dashboard, _device_rx, _events) = watching(VIEW);
        let (handle, mut stranger_events) = handle(3);
        let stranger = registry.add_dashboard(handle, vec![]);
        while stranger_events.try_recv().is_ok() {}
        registry.answer(MACHINE, stranger, Answer::StreamKey { wrapped_key: "k".to_owned() });
        assert!(stranger_events.try_recv().is_err());
    }
}
