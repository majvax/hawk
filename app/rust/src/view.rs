//! From the connection's news to the app's events, with the video and sound on
//! their way to the decoders.

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hawk_client::api::Compatibility;
use hawk_client::client::{Client as Connection, News, Numbers};
use hawk_client::crypto::to_base64;
use hawk_client::files::{AIM, Files};
use hawk_client::fleet::Permissions;
use hawk_client::may;
use hawk_client::protocol::{self, ClipboardAccess, Command};
use hawk_client::session::{Message, Reply, Request, SessionError};
use hawk_client::view::{ProcessEnded, Update, View};
use serde_json::{Value, json};
use tokio::sync::mpsc::Receiver;
use tokio::time::MissedTickBehavior;

use crate::api::{AppEvent, Machine, PcDisplay, ScriptEvent, SoundOutput, WaitingChange, lock};
use crate::files;
use crate::pictures::Pictures;
use crate::sound::Sound;
use crate::video::{Picture, Video};

/// What the app shows of the open view.
#[derive(Default)]
pub struct Screen {
    /// An answer to a view the app has left since doesn't start a decoder.
    pub wanted: bool,
    pub video: Option<Video>,
    pub sound: Option<Sound>,
    /// Stays from one view to the next.
    pub muted: Arc<AtomicBool>,
    /// From the first time the machine allows it, for as long as the view is
    /// open: transfers outlast a dropped connection.
    pub files: Option<Files>,
    /// While the machine shares them in the open view.
    pub pictures: Option<Pictures>,
    watching: bool,
    allows_files: bool,
    elevated: bool,
}

impl Screen {
    /// Lets go of what the last view had. The decoders' threads end with it.
    pub fn reset(&mut self, wanted: bool) {
        *self = Self { wanted, muted: self.muted.clone(), ..Self::default() };
    }

    /// Turns the picture and its sound on or off in the open view.
    pub fn show(&mut self, on: bool) {
        self.wanted = on;
        let on = on && self.watching;
        if on != self.video.is_some() {
            self.video = on.then(Video::start);
            self.sound = on.then(|| Sound::start(self.muted.clone()));
        }
    }

    fn stop(&mut self) {
        (self.video, self.sound) = (None, None);
        // The next view says again.
        (self.watching, self.allows_files, self.elevated) = (false, false, false);
        self.attach_files();
    }

    fn attach_files(&self) {
        if let Some(files) = &self.files {
            files.attach(self.allows_files && self.elevated);
        }
    }
}

/// Why this relay can't be used, if so.
pub fn incompatible(compatibility: Compatibility) -> Option<&'static str> {
    match compatibility {
        Compatibility::Same => None,
        Compatibility::RelayTooOld => Some("this relay is older than the app: update the relay"),
        Compatibility::RelayTooNew => Some("this relay is newer than the app: update the app"),
    }
}

/// Asks something of the open view. Without one, it's lost: input meant for
/// a moment ago would land on something else.
pub fn act(
    connection: &Mutex<Option<Connection>>,
    act: impl FnOnce(&mut View) -> Result<Command, SessionError> + Send + 'static,
) {
    if let Some(connection) = lock(connection).as_ref() {
        // It's on its way already; this would only wait for the answer.
        drop(connection.act(act));
    }
}

fn names(permissions: &Permissions) -> Vec<String> {
    permissions.iter().map(str::to_owned).collect()
}

fn waiting(change: &protocol::WaitingChange) -> WaitingChange {
    let protocol::WaitingChange { number, until, by, people, settings } = change.clone();
    WaitingChange { number: number.try_into().unwrap_or(i64::MAX), until, by, people, settings }
}

fn list(machines: &[protocol::Machine]) -> Vec<Machine> {
    let mut machines: Vec<_> = machines
        .iter()
        .map(|machine| Machine {
            id: machine.id.clone(),
            name: machine.name.clone(),
            owner: machine.owner_email.clone(),
            mine: machine.owner,
            fleet: machine.fleet.clone(),
            permissions: names(&machine.permissions),
            online: machine.online,
            can_view: machine.permissions.has(may::WATCH) && machine.has_screen(),
            hostname: machine.hostname.clone(),
            restarting: machine.restarting,
            has_screen: machine.has_screen(),
            has_shell: machine.has_shell(),
            has_files: machine.has_files(),
            can_use_files: machine.permissions.has_files() && machine.has_files(),
            can_shell: machine.permissions.has_as_any(may::TERMINAL) && machine.has_shell(),
            scripts: if machine.permissions.has_as_any(may::SCRIPTS) { machine.scripts.clone() } else { Vec::new() },
            can_power: machine.permissions.has_power() && machine.power,
            can_sleep: machine.sleep,
            can_hibernate: machine.hibernate,
            can_press_sas: machine.permissions.has(may::SAS) && machine.sas,
            lists_outputs: machine.audio_devices,
            version: machine.version.clone(),
            update: machine.update_available.clone(),
            has_metrics: machine.has_metrics(),
            can_see_config: machine.permissions.has(may::CONFIG_SEE) && machine.has_config(),
            can_end_processes: machine.permissions.has_as_any(may::END_PROCESSES) && machine.end_process,
            public_key: machine.public_key.clone(),
            key_storage: machine.key_storage.clone(),
            enroll_code: machine.enroll_code_hash.clone(),
            enroll_proof: machine.enroll_binding.clone(),
            enroll_fleet: machine.enroll_fleet.clone(),
            connected_at: machine.connected_at.clone(),
            last_seen: machine.last_seen_at,
            access_ends: machine.access_expires_at,
            single_view: machine.single_view,
            waiting: machine.waiting.iter().map(waiting).collect(),
            tags: machine.tags.clone(),
            watching: machine.viewers.clone(),
        })
        .collect();
    machines.sort_by_key(|machine| (!machine.online, machine.name.to_lowercase()));
    machines
}

/// None for what makes no sense.
fn outputs(header: &Value) -> Option<AppEvent> {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let output = |device: &Value| {
        let (id, name) = (device["id"].as_str()?.to_owned(), device["name"].as_str()?.to_owned());
        Some(SoundOutput { id, name, is_default: device["default"] == true })
    };
    Some(AppEvent::Outputs {
        outputs: header["devices"].as_array()?.iter().filter_map(output).collect(),
        selected: text(&header["selected"]),
        sound: header["sound"] == true,
        error: text(&header["error"]),
    })
}

/// Until the connection is over, or `report` says that nobody listens.
pub async fn run(
    mut news: Receiver<News>,
    connection: &Arc<Mutex<Option<Connection>>>,
    screen: &Mutex<Screen>,
    machines: &Mutex<Vec<protocol::Machine>>,
    report: impl Fn(AppEvent) -> bool,
) {
    let mut second = tokio::time::interval(Duration::from_secs(1));
    second.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let (mut pinged, mut round_trip) = (None::<Instant>, None);
    let (tell, mut from_files) = tokio::sync::mpsc::unbounded_channel();
    let start_files = |account: String| {
        let (connection, tell) = (connection.clone(), tell.clone());
        let send = move |op, mut header: Value, data: Vec<u8>| {
            act(&connection, move |view| {
                if op == AIM {
                    header["display"] = json!(view.display());
                }
                view.message(Request::File, op, &header, &data)
            });
        };
        Files::start(Box::new(send), account, move |now| drop(tell.send(AppEvent::Files { files: files::for_dart(now) })))
    };
    let start_pictures = || {
        let connection = connection.clone();
        Pictures::start(Box::new(move |request, op, header, data| {
            act(&connection, move |view| view.message(request, op, &header, &data));
        }))
    };
    loop {
        let mut events = tokio::select! {
            news = news.recv() => match news {
                None => return,
                Some(News::View(Update::Pong(_))) => {
                    round_trip = pinged.take().map(|sent| sent.elapsed());
                    Vec::new()
                }
                Some(news) => {
                    if let News::Machines(all) = &news {
                        lock(machines).clone_from(all);
                    }
                    on_news(news, screen, start_files, start_pictures).into_iter().collect()
                }
            },
            Some(files) = from_files.recv() => vec![files],
            _ = second.tick() => {
                let events = progress(screen, round_trip);
                if !events.is_empty() {
                    pinged = Some(Instant::now());
                    act(connection, |view| Ok(Command::ping(view.machine_id(), "app")));
                }
                events
            }
        };
        events.extend(end_pictures(screen));
        if !events.into_iter().all(&report) {
            return;
        }
    }
}

/// The same for the connection scripts go over.
pub async fn run_scripts(mut news: Receiver<News>, report: impl Fn(ScriptEvent) -> bool) {
    while let Some(news) = news.recv().await {
        let event = match news {
            News::Machines(machines) => ScriptEvent::Machines { machines: list(&machines) },
            News::Reconnecting { .. } => ScriptEvent::Reconnecting,
            News::OwnerSeen { email, key } => ScriptEvent::OwnerSeen { email, key: to_base64(&key) },
            News::ListSeen { fleet, number } => ScriptEvent::ListSeen { fleet, number: i64::try_from(number).unwrap_or(i64::MAX) },
            News::Numbers { machine, numbers } => match numbers {
                Numbers::Ready => ScriptEvent::Ready { machine },
                Numbers::Elevated(elevated) => ScriptEvent::Elevated { machine, elevated },
                Numbers::Message(Message { op, header, data }) => {
                    ScriptEvent::Message { machine, op, header: header.to_string(), data }
                }
                Numbers::Ended => ScriptEvent::Ended { machine },
                Numbers::Refused(reason) => ScriptEvent::Refused { machine, reason: Some(reason) },
                Numbers::Unsupported => ScriptEvent::Refused { machine, reason: None },
            },
            // The other connection says so too.
            _ => continue,
        };
        if !report(event) {
            return;
        }
    }
}

/// Of agent/linux/src/sign_in.rs, on both the shells' channel and the files'.
pub const SIGN_IN: u8 = 64;
const SIGNED_IN: u8 = 65;

/// What became of a picture that isn't on its way any more.
fn end_pictures(screen: &Mutex<Screen>) -> Option<AppEvent> {
    let mut screen = lock(screen);
    if screen.watching { screen.pictures.as_mut()?.give_up(Instant::now()) } else { screen.pictures.take()?.end() }
}

/// How the video and sound did in the last second. Nothing while there is none.
fn progress(screen: &Mutex<Screen>, round_trip: Option<Duration>) -> Vec<AppEvent> {
    let screen = lock(screen);
    let Some(video) = &screen.video else { return Vec::new() };
    let mut stats = video.take_stats();
    stats.round_trip_ms = round_trip.map(|time| time.as_secs_f64() * 1000.0);
    stats.sound_ms = screen.sound.as_ref().and_then(Sound::waiting).map(|time| time.as_secs_f64() * 1000.0);
    let size = video.take_new_size().map(|(width, height)| AppEvent::VideoSize { width, height });
    let failure = video.take_failure().map(|reason| AppEvent::VideoFailed { reason });
    let no_sound = screen.sound.as_ref().and_then(Sound::take_failure).map(|reason| AppEvent::SoundFailed { reason });
    [Some(AppEvent::Stats { stats }), size, failure, no_sound].into_iter().flatten().collect()
}

/// How a machine is doing, as JSON: in the data, or in the header if it's short.
fn metrics(message: Message) -> Option<String> {
    if message.data.is_empty() { Some(message.header.to_string()) } else { String::from_utf8(message.data).ok() }
}

fn on_news(
    news: News,
    screen: &Mutex<Screen>,
    start_files: impl FnOnce(String) -> Files,
    start_pictures: impl FnOnce() -> Pictures,
) -> Option<AppEvent> {
    let mut screen = lock(screen);
    match news {
        News::Frame(frame) => {
            if frame.audio {
                if let Some(sound) = &screen.sound {
                    sound.push(frame.data);
                }
            } else if let Some(video) = &mut screen.video {
                let (keyframe, timestamp) = (frame.keyframe, frame.timestamp);
                video.push(Picture { keyframe, timestamp, data: frame.data, received: Instant::now() });
            }
            None
        }
        News::View(Update::Accepted { permissions, answer }) => {
            (screen.video, screen.sound) = (None, None);
            screen.watching = true;
            let wanted = screen.wanted;
            screen.show(wanted);
            let files = permissions.has_files() && answer.files;
            screen.allows_files = files;
            if files && screen.files.is_none() {
                screen.files = Some(start_files(permissions.files_account().to_owned()));
            }
            screen.attach_files();
            let clipboard = answer.clipboard != ClipboardAccess::Off;
            let pictures = clipboard && answer.clipboard_images;
            screen.pictures = pictures.then(start_pictures);
            Some(AppEvent::Watching {
                files,
                clipboard,
                pictures,
                permissions: names(&permissions),
                shell: answer.shell,
                metrics: answer.analytics,
            })
        }
        News::View(Update::Message(Reply::Shell | Reply::File, message)) if message.op == SIGNED_IN => {
            let text = |name: &str| message.header[name].as_str().map(str::to_owned);
            Some(AppEvent::SignedIn { id: text("id")?, account: text("account")?, problem: text("problem") })
        }
        News::View(Update::Message(Reply::Shell, message)) => {
            Some(AppEvent::Shell { op: message.op, header: message.header.to_string(), data: message.data })
        }
        News::View(Update::Message(Reply::Metrics, message)) => {
            Some(AppEvent::Metrics { op: message.op, data: metrics(message)? })
        }
        News::Numbers { machine, numbers } => Some(match numbers {
            Numbers::Ready => AppEvent::NumbersReady { machine },
            Numbers::Message(message) => AppEvent::Numbers { machine, op: message.op, data: metrics(message)? },
            Numbers::Elevated(_) | Numbers::Ended => return None, // only for shells
            Numbers::Refused(reason) => AppEvent::NoNumbers { machine, reason: Some(reason) },
            Numbers::Unsupported => AppEvent::NoNumbers { machine, reason: None },
        }),
        News::View(Update::Message(Reply::Config, message)) => Some(AppEvent::Config { config: message.header.to_string() }),
        News::View(Update::Message(Reply::Audio, message)) => outputs(&message.header),
        News::View(Update::ProcessEnded(answer)) => {
            let ProcessEnded { ended, pid, name, error, .. } = answer;
            Some(AppEvent::ProcessEnded { pid: pid.into(), name, failure: (!ended).then_some(error) })
        }
        News::View(Update::Clipboard { text, pushed }) => Some(AppEvent::Clipboard { text, pushed }),
        News::View(Update::Quality { preset, bitrate, fps }) => Some(AppEvent::Quality { preset, bitrate, fps }),
        News::View(Update::Sas(pressed)) => Some(AppEvent::Sas { failure: pressed.err() }),
        News::View(Update::Displays { displays, current }) => {
            let display = |display: protocol::Display| {
                let (width, height) = (i32::try_from(display.width).ok()?, i32::try_from(display.height).ok()?);
                let sized = width > 0 && height > 0;
                let (id, x, y, primary) = (display.id, display.x, display.y, display.primary);
                sized.then_some(PcDisplay { id, x, y, width, height, primary })
            };
            Some(AppEvent::Displays { displays: displays.into_iter().filter_map(display).collect(), current })
        }
        News::View(Update::Message(Reply::File, message)) => {
            if let Some(files) = &screen.files {
                files.handle(message);
            }
            None
        }
        News::View(Update::Message(Reply::ClipboardImage | Reply::ClipboardImageReply, message)) => {
            screen.pictures.as_mut()?.handle(message)
        }
        News::View(Update::Elevated(elevated)) => {
            screen.elevated = elevated;
            screen.attach_files();
            Some(AppEvent::Elevated { elevated })
        }
        News::View(Update::Ended) => {
            screen.stop();
            Some(AppEvent::Offline)
        }
        News::Refused(reason) => {
            screen.stop();
            Some(AppEvent::Refused { reason })
        }
        News::Removed => {
            screen.stop();
            Some(AppEvent::Refused { reason: "You can't use this machine any more. It was removed, or your access to it ended.".into() })
        }
        News::Reconnecting { reason, .. } => {
            screen.stop();
            Some(AppEvent::Reconnecting { reason })
        }
        News::Connected => Some(AppEvent::Connected),
        News::Machines(machines) => Some(AppEvent::Machines { machines: list(&machines) }),
        News::SignedOut => Some(AppEvent::SignedOut { reason: "the session is over: sign in again".into(), over: true }),
        News::Incompatible(how) => {
            Some(AppEvent::SignedOut { reason: incompatible(how).unwrap_or_default().into(), over: false })
        }
        News::OwnerSeen { email, key } => Some(AppEvent::OwnerSeen { email, key: to_base64(&key) }),
        News::ListSeen { fleet, number } => {
            Some(AppEvent::ListSeen { fleet, number: i64::try_from(number).unwrap_or(i64::MAX) })
        }
        News::Connecting | News::View(_) => None,
    }
}
