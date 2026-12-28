//! The connection to the relay: enrolling, proving which machine this is,
//! and carrying the viewers' messages.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use hawk_client::account::Identity;
use hawk_client::api::RelayAddress;
use hawk_client::crypto::{fingerprint, from_base64, hkdf, hmac, hmac_matches, is_public_key, sha256, to_base64};
use hawk_client::tls::{self, Pin};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::mpsc::{Receiver, unbounded_channel};
use tokio::sync::watch;
use tokio::time::{Instant, MissedTickBehavior, interval, sleep, timeout};
use tokio_tungstenite::tungstenite::{Message as Frame, protocol::frame::coding::CloseCode};
use tokio_tungstenite::{Connector, MaybeTlsStream, WebSocketStream, connect_async_tls_with_config};

use crate::access::{Access, unix_seconds};
use crate::config::Config;
use crate::desk::{Desk, Screen};
use crate::hub::{self, Allows, Channel, Command, Hub, Message};
use crate::metrics::{self, Lists, Metrics};
use crate::screen::input::{self, Held, Input};
use crate::screen::{Event, Rate};
use crate::scripts::{self, Scripts};
use crate::shells::{NOBODY, Reply, Shells};
use crate::state::{Folder, Machine};
use crate::transfers::Files;
use crate::waiting::{self, Left};

/// Up to a machine's displays. What Windows machines alone have of it, the
/// relay tells by the features.
const PROTOCOL: u32 = 12;

const ANSWER_TIMEOUT: Duration = Duration::from_secs(20);
const PING_EVERY: Duration = Duration::from_secs(20);
/// After this long without a word, not even an answer to a ping, the
/// connection is dead whatever TCP says.
const SILENCE: Duration = Duration::from_secs(60);
const RETRY: Duration = Duration::from_secs(5);
/// Before trying a screen that failed again.
const RETRY_SCREEN: Duration = Duration::from_secs(5);
/// After being turned away, which rarely changes by itself.
const RETRY_REFUSED: Duration = Duration::from_secs(60);

/// What this computer has, by the relay's names (`feature` in its
/// protocol.rs), whether or not its config lets anyone use it.
pub fn features(screen: bool) -> Vec<&'static str> {
    let mut had = vec!["shell", "metrics", "config", "files"];
    had.extend(screen.then_some("screen"));
    had
}

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

#[derive(Debug, PartialEq, Eq)]
pub enum Ended {
    /// The relay doesn't take this machine (or its code).
    Refused,
    Lost(String),
    /// This computer has a screen now, or hasn't any more, which the relay
    /// is told as it connects.
    Changed,
}

struct Link {
    sink: SplitSink<Socket, Frame>,
    stream: SplitStream<Socket>,
    heard: Instant,
}

impl Link {
    async fn open(relay: &RelayAddress, pin: Option<Pin>) -> Result<Self, Ended> {
        let connector = Connector::Rustls(Arc::new(tls::config(pin)));
        // No Nagle: a keystroke's echo goes out as it comes.
        let connecting = connect_async_tls_with_config(relay.machine_socket(), None, true, Some(connector));
        let (socket, _) = timeout(ANSWER_TIMEOUT, connecting)
            .await
            .map_err(|_| Ended::Lost(format!("{relay} didn't answer")))?
            .map_err(|error| Ended::Lost(format!("couldn't connect to {relay}: {error}")))?;
        let (sink, stream) = socket.split();
        Ok(Self { sink, stream, heard: Instant::now() })
    }

    async fn send(&mut self, frame: Frame) -> Result<(), Ended> {
        match timeout(ANSWER_TIMEOUT, self.sink.send(frame)).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(error)) => Err(Ended::Lost(error.to_string())),
            Err(_) => Err(Ended::Lost("the relay stopped taking messages".to_owned())),
        }
    }

    async fn say(&mut self, message: &Value) -> Result<(), Ended> {
        self.send(Frame::text(message.to_string())).await
    }

    /// Dropping the future loses nothing.
    async fn hear(&mut self) -> Result<Command, Ended> {
        loop {
            let frame = self.stream.next().await.ok_or_else(|| Ended::Lost("the connection closed".to_owned()))?;
            self.heard = Instant::now();
            match frame.map_err(|error| Ended::Lost(error.to_string()))? {
                Frame::Text(text) => match serde_json::from_str(&text) {
                    Ok(command) => return Ok(command),
                    Err(error) => tracing::warn!("the relay said something unreadable: {error}"),
                },
                Frame::Close(Some(close)) if close.code == CloseCode::Policy => return Err(Ended::Refused),
                Frame::Close(_) => return Err(Ended::Lost("the relay closed the connection".to_owned())),
                _ => {}
            }
        }
    }

    /// Says hello and proves this machine holds `key`.
    async fn introduce(&mut self, key: &Identity, features: &[&str], hello: Value) -> Result<(), Ended> {
        let mut message = json!({
            "type": "hello", "machine_id": hostname(), "version": env!("CARGO_PKG_VERSION"),
            "protocol": PROTOCOL, "features": features,
        });
        message.as_object_mut().expect("an object").extend(hello.as_object().expect("an object").clone());
        self.say(&message).await?;
        let Command::Challenge { nonce } = self.answer().await? else {
            return Err(Ended::Lost("the relay didn't ask for proof".to_owned()));
        };
        let nonce = from_base64(&nonce)
            .ok()
            .filter(|nonce| nonce.len() == 32)
            .ok_or_else(|| Ended::Lost("the relay's challenge is malformed".to_owned()))?;
        // The context keeps it from ever being a signature of anything else.
        let signature = key.sign_bytes(&[b"hawk-machine-auth-v1\0".as_slice(), &nonce].concat());
        self.say(&json!({ "type": "proof", "signature": signature })).await
    }

    async fn answer(&mut self) -> Result<Command, Ended> {
        timeout(ANSWER_TIMEOUT, self.hear()).await.map_err(|_| Ended::Lost("the relay didn't answer".to_owned()))?
    }
}

fn hostname() -> String {
    rustix::system::uname().nodename().to_string_lossy().into_owned()
}

/// As it's hashed and keyed with: however it was typed.
fn canonical(code: &str) -> String {
    let letter = |typed: char| match typed.to_ascii_uppercase() {
        'O' => '0',
        'I' | 'L' => '1',
        other => other,
    };
    code.chars().filter(char::is_ascii_alphanumeric).map(letter).collect()
}

/// The HMAC input and key by which the code's holder vouches for a key.
fn binding(code: &str, context: &str, public_key: &[u8]) -> ([u8; 32], Vec<u8>) {
    let key = *hkdf::<32>(code.as_bytes(), &[], "hawk-enroll-v1");
    (key, [context.as_bytes(), b"\0", public_key].concat())
}

/// Makes this a machine of the account that made `code`. The relay is never
/// told the code, only its hash, so it can't put its own key in the owner's
/// place.
pub async fn enroll(relay: &RelayAddress, pin: Option<Pin>, code: &str, features: Vec<&str>) -> Result<Machine, String> {
    let code = canonical(code);
    let key = Identity::generate();
    let (mac, message) = binding(&code, "hawk-enroll-machine-v1", key.public_key());
    let hello = json!({
        "enroll_code_hash": to_base64(&sha256(code.as_bytes())), "public_key": to_base64(key.public_key()),
        "key_storage": "software", "binding": to_base64(&hmac(&mac, &message)),
    });
    let enrolling = async {
        let mut link = Link::open(relay, pin).await?;
        link.introduce(&key, &features, hello).await?;
        loop {
            if let Command::Enrolled { machine_id, owner_key, owner_binding } = link.answer().await? {
                return Ok((machine_id, owner_key, owner_binding));
            }
        }
    };
    let (id, owner_key, owner_binding) = enrolling.await.map_err(|ended| match ended {
        Ended::Refused => "the relay refused the code: it's wrong, expired or already used".to_owned(),
        Ended::Lost(why) => why,
        Ended::Changed => "the connection ended".to_owned(),
    })?;
    let genuine = from_base64(&owner_key).ok().filter(|key| is_public_key(key)).is_some_and(|owner| {
        let (mac, message) = binding(&code, "hawk-enroll-owner-v1", &owner);
        from_base64(&owner_binding).is_ok_and(|tag| hmac_matches(&mac, &message, &tag))
    });
    if !genuine {
        return Err("the owner's key the relay sent doesn't match the code, so it isn't trusted. Remove the machine \
                    in the dashboard and enroll it again with a new code"
            .to_owned());
    }
    Ok(Machine { pin, id, key, owner_key })
}

pub struct Agent {
    folder: Folder,
    machine: Machine,
    relay: RelayAddress,
    /// As it runs; the file may be ahead of it.
    config: Config,
    access: Access,
    shells: Shells,
    /// None where they're turned off.
    scripts: Option<Scripts>,
    files: Option<Files>,
    desk: Desk,
    metrics: Option<Metrics>,
}

/// What an agent has for its viewers.
pub struct Has {
    pub shells: Shells,
    pub scripts: Option<Scripts>,
    pub files: Option<Files>,
    pub desk: Desk,
    pub metrics: Option<Metrics>,
}

/// The stream's presets, as in agent/windows/service/quality.hpp.
const PRESETS: [(&str, Rate); 5] = [
    ("auto", Rate { bitrate: 4_000_000, fps: 60 }),
    ("low", Rate { bitrate: 1_000_000, fps: 30 }),
    ("balanced", Rate { bitrate: 4_000_000, fps: 60 }),
    ("high", Rate { bitrate: 8_000_000, fps: 60 }),
    ("max", Rate { bitrate: 16_000_000, fps: 60 }),
];

/// Where the relay may move Auto's bitrate.
const AUTO_BITRATE: std::ops::RangeInclusive<u32> = 500_000..=12_000_000;

/// The viewers of one connection, and what they see and hold.
struct Views {
    hub: Hub,
    /// The relay has said whose access was taken away.
    known: bool,
    /// It has someone who wants pictures.
    wanted: bool,
    screen: Option<Screen>,
    failed: Option<Instant>,
    preset: &'static str,
    /// A viewer did, so the config's no longer counts.
    chose: bool,
    rate: Rate,
    display: Option<String>,
    only_primary: bool,
    held: HashMap<u64, BTreeSet<Held>>,
    /// Who gets each new sample.
    counting: HashSet<u64>,
    /// Where processes are listed to, for this connection's viewers.
    lists: Lists,
}

fn preset(name: &str) -> Option<(&'static str, Rate)> {
    PRESETS.into_iter().find(|(known, _)| *known == name)
}

impl Views {
    fn new(screen: bool, metrics: bool, config: &Config, lists: Lists) -> Self {
        let allows = Allows { screen, metrics, shells: config.shells(), files: config.files() };
        let (preset, rate) = preset(config.quality()).unwrap_or(PRESETS[0]);
        Self {
            hub: Hub::new(allows),
            known: false,
            wanted: false,
            screen: None,
            failed: None,
            preset,
            chose: false,
            rate,
            display: None,
            only_primary: config.only_primary(),
            held: HashMap::new(),
            counting: HashSet::new(),
            lists,
        }
    }

    /// Captures while someone let in watches, and at no other time.
    fn attend(&mut self, desk: &mut Desk) {
        if !self.wanted || !self.hub.watched() {
            if self.screen.take().is_some() {
                tracing::info!("nobody watches the screen any more");
            }
            self.failed = None;
        } else if self.screen.is_none() && self.failed.is_none_or(|when| when.elapsed() > RETRY_SCREEN) {
            tracing::info!("the screen is being watched");
            self.screen = Some(desk.watch(self.display.clone(), self.only_primary, self.rate));
        }
    }

    async fn next_event(&mut self) -> Event {
        match &mut self.screen {
            Some(screen) => screen.next_event().await,
            None => std::future::pending().await,
        }
    }

    fn set_rate(&mut self, rate: Rate) {
        self.rate = rate;
        if let Some(screen) = &self.screen {
            screen.set_rate(rate);
        }
    }

    /// What the config changes of it at once; true if that's the quality.
    fn follow(&mut self, config: &Config) -> bool {
        self.only_primary = config.only_primary();
        if let Some(screen) = &self.screen {
            screen.only_primary(self.only_primary);
        }
        let new = preset(config.quality()).filter(|(name, _)| !self.chose && *name != self.preset);
        if let Some((name, rate)) = new {
            self.preset = name;
            self.set_rate(rate);
        }
        new.is_some()
    }

    fn act(&mut self, viewer: u64, event: &[u8]) {
        let (Some(screen), Some((input, display))) = (&self.screen, input::parse(event)) else { return };
        if let Input::Hold { what, down } = input {
            let held = self.held.entry(viewer).or_default();
            if down {
                held.insert(what);
            } else {
                held.remove(&what);
            }
        }
        screen.act(input, &display);
    }

    /// Lets go of what only this viewer, who is gone, held down.
    fn let_go(&mut self, viewer: u64) {
        self.counting.remove(&viewer);
        for what in self.held.remove(&viewer).unwrap_or_default() {
            if let Some(screen) = &self.screen
                && !self.held.values().any(|held| held.contains(&what))
            {
                screen.act(Input::Hold { what, down: false }, "");
            }
        }
    }
}

impl Agent {
    pub fn new(folder: Folder, machine: Machine, config: Config, has: Has) -> Result<Self, String> {
        let access = folder.access()?;
        let relay = config.relay().ok_or("its config doesn't say where its relay is: url, in [[relay]]")?;
        let Has { shells, scripts, files, desk, metrics } = has;
        Ok(Self { folder, machine, relay, config, access, shells, scripts, files, desk, metrics })
    }

    /// Stays connected until `stop`, then ends every shell and script.
    pub async fn run(mut self, stop: impl Future<Output = ()>) {
        let connected = async {
            loop {
                let ended = self.connection().await;
                self.shells.drop_viewers();
                if let Some(scripts) = &mut self.scripts {
                    scripts.drop_viewers();
                }
                let wait = match ended {
                    Ended::Refused => {
                        tracing::error!(
                            "the relay refused this machine: it was removed, or its owner's account is disabled"
                        );
                        RETRY_REFUSED
                    }
                    Ended::Lost(why) => {
                        tracing::warn!("{why}; trying again in {} s", RETRY.as_secs());
                        RETRY
                    }
                    Ended::Changed => Duration::ZERO,
                };
                self.meanwhile(sleep(wait)).await;
            }
        };
        tokio::select! {
            () = connected => {}
            () = stop => {}
        }
        let scripts = async {
            if let Some(scripts) = self.scripts {
                scripts.close().await;
            }
        };
        tokio::join!(self.shells.close(), scripts);
    }

    /// Waits for `future` while the shells go on without a connection.
    async fn meanwhile<T>(&mut self, future: impl Future<Output = T>) -> T {
        tokio::pin!(future);
        let mut tick = interval(Duration::from_secs(1));
        loop {
            tokio::select! {
                output = &mut future => return output,
                event = self.shells.next_event() => {
                    self.shells.on_event(event);
                }
                event = next_script_event(&mut self.scripts) => drop(self.on_script_event(event)),
                _ = tick.tick() => drop(self.reap()),
            }
        }
    }

    fn on_script_event(&mut self, event: scripts::Event) -> Vec<Reply> {
        self.scripts.as_mut().map(|scripts| scripts.on_event(event)).unwrap_or_default()
    }

    /// Ends the shells and scripts there's no reason left to have, or that
    /// the owner's signatures no longer allow; and starts what's scheduled.
    fn reap(&mut self) -> Vec<Reply> {
        let now = unix_seconds();
        self.shells.reap(&self.access, now);
        self.scripts.as_mut().map(|scripts| scripts.tick(&self.access, scripts::now())).unwrap_or_default()
    }

    fn drop_viewer(&mut self, viewer: u64) {
        self.shells.drop_viewer(viewer);
        if let Some(scripts) = &mut self.scripts {
            scripts.drop_viewer(viewer);
        }
        if let Some(files) = &self.files {
            files.drop_viewer(viewer);
        }
    }

    async fn connection(&mut self) -> Ended {
        match self.connect_and_serve().await {
            Err(ended) => ended,
            Ok(never) => match never {},
        }
    }

    async fn connect_and_serve(&mut self) -> Result<std::convert::Infallible, Ended> {
        let (relay, pin) = (self.relay.clone(), self.machine.pin);
        let mut link = self.meanwhile(async move { Link::open(&relay, pin).await }).await?;
        let screen = self.desk.is_there();
        link.introduce(&self.machine.key, &features(screen), json!({
            "machine": self.machine.id, "scripts": if self.scripts.is_some() { &scripts::LANGUAGES[..] } else { &[] },
        })).await?;
        tracing::info!("connected to {}", self.relay);

        let (lists, mut listed) = unbounded_channel();
        let mut views = Views::new(screen, self.metrics.is_some(), &self.config, lists);
        let mut filed = self.files.as_ref().map(Files::connect);
        let mut samples = self.metrics.as_ref().map(|metrics| metrics.samples.clone());
        let mut noticed = self.metrics.as_ref().map(|metrics| metrics.noticed.clone());
        // What happened while the relay couldn't be reached.
        self.tell_alerts(&mut link).await?;
        let mut pinged = Instant::now();
        let mut tick = interval(Duration::from_secs(1));
        tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                command = link.hear() => {
                    self.on_command(command?, &mut views, &mut link).await?;
                    views.attend(&mut self.desk);
                }
                event = views.next_event() => on_screen(event, &mut views, &mut link).await?,
                event = self.shells.next_event() => {
                    let reply = self.shells.on_event(event);
                    send(&mut link, &mut views.hub, Channel::Shell, reply).await?;
                }
                event = next_script_event(&mut self.scripts) => {
                    let replies = self.on_script_event(event);
                    send(&mut link, &mut views.hub, Channel::Shell, replies).await?;
                }
                reply = next_file(&mut filed) => send(&mut link, &mut views.hub, Channel::File, [reply]).await?,
                Some(list) = listed.recv() => send(&mut link, &mut views.hub, Channel::Metrics, [list]).await?,
                sample = next_sample(&mut samples), if !views.counting.is_empty() => {
                    let to_all: Vec<Reply> = views.counting.iter().map(|viewer| (*viewer, sample.clone())).collect();
                    send(&mut link, &mut views.hub, Channel::Metrics, to_all).await?;
                }
                () = next_notice(&mut noticed) => self.tell_alerts(&mut link).await?,
                _ = tick.tick() => {
                    self.turn_away(&mut views, &mut link).await?;
                    self.leave_copy(&mut link).await?;
                    if views.known {
                        self.take_what_waits(&mut views.hub, &mut link).await?;
                    }
                    views.attend(&mut self.desk);
                    if views.hub.is_empty() && self.desk.is_there() != screen {
                        return Err(Ended::Changed);
                    }
                    if link.heard.elapsed() > SILENCE {
                        return Err(Ended::Lost("the relay went silent".to_owned()));
                    }
                    if pinged.elapsed() > PING_EVERY {
                        pinged = Instant::now();
                        link.send(Frame::Ping(Vec::new().into())).await?;
                    }
                }
            }
        }
    }

    async fn on_command(&mut self, command: Command, views: &mut Views, link: &mut Link) -> Result<(), Ended> {
        let hub = &mut views.hub;
        match command {
            Command::ViewerJoin { viewer, statement, signature, grant } => {
                let request = hawk_client::statement::Signed { statement, signature };
                let Machine { id, key, owner_key, .. } = &self.machine;
                let (answer, news) =
                    hub.join((id, key, owner_key), &mut self.access, viewer, &request, grant.as_ref(), unix_seconds());
                // Before the answer: a grant that isn't remembered could be
                // brought back after a newer one.
                if news {
                    self.save();
                }
                let refused = hub.admission(viewer).is_none();
                link.say(&answer).await?;
                if refused {
                    self.drop_viewer(viewer);
                    views.let_go(viewer);
                    rekey(views, link).await?;
                } else if let Some(screen) = &views.screen {
                    screen.keyframe();
                }
                // A newer grant ends the ones before it.
                self.turn_away(views, link).await
            }
            Command::ViewerLeft { viewer } => {
                if let Some(admission) = hub.leave(viewer)
                    && self.access.left(&admission, unix_seconds())
                {
                    self.save();
                }
                self.drop_viewer(viewer);
                views.let_go(viewer);
                rekey(views, link).await
            }
            Command::Revocations { revocations } => {
                if self.access.revoke(&self.machine.id, &self.machine.owner_key, &revocations) {
                    self.save();
                }
                self.turn_away(views, link).await?;
                // Only from here on may anyone's script be taken.
                if !std::mem::replace(&mut views.known, true) && self.scripts.is_none() {
                    return self.say_mailbox(None, link).await;
                }
                self.take_what_waits(&mut views.hub, link).await
            }
            Command::StartCapture {} => {
                views.wanted = true;
                Ok(())
            }
            Command::StopCapture {} => {
                views.wanted = false;
                Ok(())
            }
            Command::Input { viewer, sealed } => {
                if let Some(event) = self.opened(hub, viewer, &sealed, hub::INPUT) {
                    views.act(viewer, &event);
                }
                Ok(())
            }
            Command::Quality { viewer, sealed } => {
                let chosen = self.opened(hub, viewer, &sealed, hub::QUALITY).and_then(|name| String::from_utf8(name).ok());
                if let Some((name, rate)) = chosen.and_then(|name| preset(&name)) {
                    tracing::info!("viewer {viewer} chose the {name} quality");
                    (views.preset, views.chose) = (name, true);
                    views.set_rate(rate);
                    // The bitrate may be the same as before.
                    link.say(&quality(views.preset, views.rate)).await?;
                }
                Ok(())
            }
            Command::Display { viewer, sealed } => {
                let chosen = self.opened(hub, viewer, &sealed, hub::DISPLAY);
                if let Some(name) = chosen.and_then(|name| String::from_utf8(name).ok()) {
                    tracing::info!("viewer {viewer} chose the display {name:?}");
                    if let Some(screen) = &views.screen {
                        screen.show(name.clone());
                    }
                    views.display = Some(name);
                }
                Ok(())
            }
            // The relay's to say only on Auto, and only within its range.
            Command::Bitrate { bitrate } => {
                if views.preset == PRESETS[0].0 && views.screen.is_some() {
                    views.set_rate(Rate { bitrate: bitrate.clamp(*AUTO_BITRATE.start(), *AUTO_BITRATE.end()), ..views.rate });
                }
                Ok(())
            }
            Command::Ping { viewer, nonce } => {
                link.say(&json!({ "type": "pong", "viewer": viewer, "nonce": nonce })).await
            }
            Command::File { viewer, sealed } => {
                let Some(message) = hub.open(viewer, Channel::File, &sealed) else { return Ok(()) };
                if let (Some(files), Some(who)) = (&self.files, hub.admission(viewer))
                    && self.still_in(hub, viewer)
                {
                    files.handle(viewer, fingerprint(&from_base64(&who.key).unwrap_or_default()), message);
                }
                Ok(())
            }
            Command::Shell { viewer, sealed } => {
                let Some(message) = hub.open(viewer, Channel::Shell, &sealed) else { return Ok(()) };
                let now = unix_seconds();
                let Some(who) = hub.admission(viewer).filter(|who| self.access.ended(who, now).is_none()) else {
                    return Ok(());
                };
                let replies = match (&mut self.scripts, message.op) {
                    (Some(scripts), scripts::op::RUN..=scripts::op::SCRIPT) => scripts.handle(viewer, who, message),
                    _ => self.shells.handle(viewer, who, message),
                };
                send(link, hub, Channel::Shell, replies).await
            }
            Command::Metrics { viewer, sealed } => {
                let Some(asked) = hub.open(viewer, Channel::Metrics, &sealed) else { return Ok(()) };
                if !self.still_in(hub, viewer) {
                    return Ok(());
                }
                match asked.op {
                    metrics::op::SUBSCRIBE => drop(views.counting.insert(viewer)),
                    metrics::op::UNSUBSCRIBE => drop(views.counting.remove(&viewer)),
                    _ => {}
                }
                let owner = hub.admission(viewer).is_some_and(|who| who.role == "owner");
                let answers = self.metrics.as_ref().map(|metrics| metrics.answer(viewer, owner, &asked, &views.lists));
                let answers = answers.into_iter().flatten().map(|answer| (viewer, answer));
                send(link, hub, Channel::Metrics, answers).await
            }
            Command::EndProcess { viewer, sealed } => {
                let Some(target) = hub.open_end_process(viewer, &sealed) else { return Ok(()) };
                if !self.still_in(hub, viewer) {
                    return Ok(());
                }
                // A share ends what the user could; the owner, whatever can be.
                let ended = if hub.admission(viewer).is_some_and(|who| who.role == "owner") {
                    metrics::end(target, None)
                } else {
                    let user = self.shells.user().ok_or_else(|| NOBODY.to_owned());
                    user.and_then(|user| metrics::end(target, Some(user.uid)))
                };
                tracing::info!("viewer {viewer} asked to end process {}: {ended:?}", target.pid);
                match hub.seal_end_process(viewer, target, &ended) {
                    Some(answer) => link.say(&answer).await,
                    None => Ok(()),
                }
            }
            Command::ConfigGet { viewer, sealed } => {
                if self.opened(hub, viewer, &sealed, hub::CONFIG_GET).is_none() {
                    return Ok(());
                }
                let owner = hub.admission(viewer).is_some_and(|who| who.role == "owner");
                send(link, hub, Channel::Config, [(viewer, shown(self.folder.config().shown(owner, false, "")))]).await
            }
            Command::ConfigSet { viewer, sealed } => {
                let Some(asked) = hub.open_config_set(viewer, &sealed) else { return Ok(()) };
                if !self.still_in(hub, viewer) {
                    return Ok(());
                }
                let (answer, saved) = self.folder.config().change(&asked);
                send(link, hub, Channel::Config, [(viewer, shown(answer))]).await?;
                let Some(saved) = saved else { return Ok(()) };
                tracing::info!("viewer {viewer} changed the config");
                self.config.take_live(&saved);
                if views.follow(&self.config) {
                    link.say(&quality(views.preset, views.rate)).await?;
                }
                Ok(())
            }
            Command::ScriptResultKept { run } => {
                if let Some(scripts) = &mut self.scripts {
                    scripts.copied(&run);
                }
                self.leave_copy(link).await
            }
            Command::WaitingScript { run, statement, signature, grant, sealed } => {
                let (Some(scripts), Ok(sealed)) = (&mut self.scripts, from_base64(&sealed)) else { return Ok(()) };
                let signed = hawk_client::statement::Signed { statement, signature };
                scripts.hold(Left { run, signed, grant, sealed });
                self.take_what_waits(&mut views.hub, link).await
            }
            Command::WaitingScriptWithdrawn { run, by } => {
                if let Some(scripts) = &mut self.scripts {
                    scripts.withdraw(&run, &by);
                }
                Ok(())
            }
            Command::Challenge { .. } | Command::Enrolled { .. } | Command::Other(_) => Ok(()),
        }
    }

    /// What someone who may still control this computer sealed.
    fn opened(&self, hub: &mut Hub, viewer: u64, sealed: &str, kind: &[u8]) -> Option<Vec<u8>> {
        let event = hub.open_control(viewer, sealed, kind)?;
        self.still_in(hub, viewer).then_some(event)
    }

    /// Has the relay keep how a script went, for whoever sent it.
    async fn leave_copy(&mut self, link: &mut Link) -> Result<(), Ended> {
        match self.scripts.as_mut().and_then(Scripts::next_copy) {
            Some(copy) => link.say(&copy).await,
            None => Ok(()),
        }
    }

    async fn say_mailbox(&self, key: Option<&[u8]>, link: &mut Link) -> Result<(), Ended> {
        let signed = self.machine.key.sign(waiting::mailbox(&self.machine.id, key, scripts::now()));
        link.say(&json!({ "type": "mailbox", "statement": signed.statement, "signature": signed.signature })).await
    }

    /// Says where to leave scripts for this computer, and runs those that
    /// were.
    async fn take_what_waits(&mut self, hub: &mut Hub, link: &mut Link) -> Result<(), Ended> {
        let now = scripts::now();
        let Some(scripts) = &mut self.scripts else { return Ok(()) };
        let key = scripts.publish(now);
        let dealt = scripts.deal((&self.machine.id, &self.machine.owner_key), &mut self.access, now);
        if dealt.news {
            self.save();
        }
        if key.is_some() {
            self.say_mailbox(key.as_deref(), link).await?;
        }
        for said in &dealt.say {
            link.say(said).await?;
        }
        send(link, hub, Channel::Shell, dealt.replies).await
    }

    /// Has the relay pass on every alert it hasn't had.
    async fn tell_alerts(&self, link: &mut Link) -> Result<(), Ended> {
        let Some(metrics) = &self.metrics else { return Ok(()) };
        while let Some(notice) = metrics.notice() {
            let mut message = json!(notice);
            message["type"] = json!("alert");
            link.say(&message).await?;
            metrics.told();
        }
        Ok(())
    }

    /// Whether the owner's signatures still allow them here, right now.
    fn still_in(&self, hub: &Hub, viewer: u64) -> bool {
        hub.admission(viewer).is_some_and(|who| self.access.ended(who, unix_seconds()).is_none())
    }

    /// Ends what the owner's signatures no longer allow: viewers, shells and scripts.
    async fn turn_away(&mut self, views: &mut Views, link: &mut Link) -> Result<(), Ended> {
        let now = unix_seconds();
        let refused = views.hub.turn_away(&self.access, now);
        for (viewer, rejection) in &refused {
            self.drop_viewer(*viewer);
            views.let_go(*viewer);
            link.say(rejection).await?;
        }
        if !refused.is_empty() {
            rekey(views, link).await?;
        }
        let replies = self.reap();
        send(link, &mut views.hub, Channel::Shell, replies).await
    }

    fn save(&self) {
        if let Err(error) = self.folder.save_access(&self.access) {
            tracing::error!("couldn't save who has access: {error}");
        }
    }
}

/// So that whoever is gone can't read what follows.
async fn rekey(views: &mut Views, link: &mut Link) -> Result<(), Ended> {
    for key in views.hub.rekey() {
        link.say(&key).await?;
    }
    Ok(())
}

fn shown(config: Vec<u8>) -> Message {
    Message { op: 0, header: config, data: Vec::new() }
}

fn quality(preset: &str, rate: Rate) -> Value {
    json!({ "type": "quality", "preset": preset, "bitrate": rate.bitrate, "fps": rate.fps })
}

async fn on_screen(event: Event, views: &mut Views, link: &mut Link) -> Result<(), Ended> {
    match event {
        Event::Picture { keyframe, time, data } => match views.hub.seal_picture(keyframe, time, &data) {
            Some(frame) => link.send(Frame::binary(frame)).await,
            None => Ok(()),
        },
        Event::Displays(displays, current) => {
            link.say(&json!({ "type": "displays", "displays": displays, "current": current })).await
        }
        Event::Rate(rate) => link.say(&quality(views.preset, rate)).await,
        Event::Failed(why) => {
            tracing::warn!("the screen can't be shown: {why}");
            views.screen = None;
            views.failed = Some(Instant::now());
            Ok(())
        }
    }
}

async fn next_notice(noticed: &mut Option<watch::Receiver<()>>) {
    if let Some(noticed) = noticed
        && noticed.changed().await.is_ok()
    {
        return;
    }
    std::future::pending().await
}

async fn next_file(filed: &mut Option<Receiver<Reply>>) -> Reply {
    if let Some(filed) = filed
        && let Some(reply) = filed.recv().await
    {
        return reply;
    }
    std::future::pending().await
}

async fn next_script_event(scripts: &mut Option<Scripts>) -> scripts::Event {
    match scripts {
        Some(scripts) => scripts.next_event().await,
        None => std::future::pending().await,
    }
}

/// The next one, for as long as there are any.
async fn next_sample(samples: &mut Option<watch::Receiver<Vec<u8>>>) -> Message {
    if let Some(samples) = samples
        && samples.changed().await.is_ok()
    {
        return metrics::sampled(&samples.borrow_and_update());
    }
    std::future::pending().await
}

async fn send(
    link: &mut Link,
    hub: &mut Hub,
    channel: Channel,
    replies: impl IntoIterator<Item = Reply>,
) -> Result<(), Ended> {
    for (viewer, message) in replies {
        if let Some(sealed) = hub.seal(viewer, channel, &message) {
            link.say(&sealed).await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_is_the_same_however_it_is_typed() {
        assert_eq!(canonical(" 7k3qd-wx2mp-4hz8r-oIl "), "7K3QDWX2MP4HZ8R011");
    }
}
