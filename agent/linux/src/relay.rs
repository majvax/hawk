//! The connection to the relay: enrolling, proving which machine this is,
//! and carrying the viewers' messages.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use hawk_client::account::Identity;
use hawk_client::api::RelayAddress;
use hawk_client::crypto::{fingerprint, from_base64, to_base64};
use hawk_client::enrollment::{Code, Key};
use hawk_client::fleet::Fleet;
use hawk_client::may;
use hawk_client::protocol::PowerAction;
use hawk_client::statement::Signed;
use hawk_client::tls::{self, Pin};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::mpsc::{Receiver, UnboundedSender, unbounded_channel};
use tokio::sync::watch;
use tokio::time::{Instant, MissedTickBehavior, interval, sleep, timeout};
use tokio_tungstenite::tungstenite::{Message as Frame, protocol::frame::coding::CloseCode};
use tokio_tungstenite::{Connector, MaybeTlsStream, WebSocketStream, connect_async_tls_with_config};

use crate::access::{Access, Admission, unix_seconds};
use crate::account::{Accounts, As};
use crate::config::{Config, Editor, Parts};
use crate::desk::{Desk, Screen};
use crate::hub::{self, Allows, Channel, ClipboardAsked, Command, Hub, Message};
use crate::metrics::{self, Lists, Metrics};
use crate::pictures::{self, Pictures};
use crate::power;
use crate::screen::clipboard::{Clip, Rules};
use crate::screen::input::{self, Held, Input};
use crate::screen::{Event, Rate};
use crate::scripts::{self, Scripts};
use crate::shells::{Reply, Shells};
use crate::sign_in::{self, Checked, SignIns};
use crate::state::{Folder, Machine};
use crate::transfers::Files;
use crate::updater::{self, Updater};
use crate::waiting::{self, Left};

/// Up to going by its fleet's list. What Windows machines alone have of it, the
/// relay tells by the features.
const PROTOCOL: u32 = 13;

const ANSWER_TIMEOUT: Duration = Duration::from_secs(20);
/// A computer waits for those that add themselves with the same setup file.
const TURN_TIMEOUT: Duration = Duration::from_secs(150);
/// How often it tries, when many do at once.
const TRIES: u32 = 5;
const PING_EVERY: Duration = Duration::from_secs(20);
/// After this long without a word, not even an answer to a ping, the
/// connection is dead whatever TCP says.
const SILENCE: Duration = Duration::from_secs(60);
/// After this long asleep the connection is dead, though nothing says so.
const SLEPT: Duration = Duration::from_secs(5);
const RETRY: Duration = Duration::from_secs(5);
/// Before trying a screen that failed again.
const RETRY_SCREEN: Duration = Duration::from_secs(5);
/// After being turned away, which rarely changes by itself.
const RETRY_REFUSED: Duration = Duration::from_secs(60);
/// Of those a change is about, how many are named: whoever made it knows them.
const MOST_PEOPLE: usize = 20;

/// What this computer has, by the relay's names (`feature` in its
/// protocol.rs), whether or not its config lets anyone use it.
pub fn features(screen: bool, power: bool) -> Vec<&'static str> {
    let mut had = vec!["shell", "metrics", "config", "files"];
    had.extend(screen.then_some(["screen", "audio"]).into_iter().flatten());
    had.extend(power.then_some("power"));
    had
}

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

#[derive(Debug, PartialEq, Eq)]
pub enum Ended {
    /// The relay doesn't take this machine (or its code).
    Refused,
    Lost(String),
    /// This computer has something now, or hasn't any more, which the relay
    /// and the viewers are told as they connect.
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
        self.introduce_with(key, None, features, hello).await
    }

    /// And that whoever set it up had the enrolment key, if there's one.
    async fn introduce_with(
        &mut self,
        key: &Identity,
        with: Option<&Key>,
        features: &[&str],
        hello: Value,
    ) -> Result<(), Ended> {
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
        let challenge = [b"hawk-machine-auth-v1\0".as_slice(), &nonce].concat();
        let mut proof = json!({ "type": "proof", "signature": key.sign_bytes(&challenge) });
        if let Some(with) = with {
            proof["key_signature"] = with.sign_bytes(&challenge).into();
        }
        self.say(&proof).await
    }

    async fn answer(&mut self) -> Result<Command, Ended> {
        timeout(ANSWER_TIMEOUT, self.hear()).await.map_err(|_| Ended::Lost("the relay didn't answer".to_owned()))?
    }
}

fn hostname() -> String {
    rustix::system::uname().nodename().to_string_lossy().into_owned()
}

/// Makes this a machine of the account that made `code`. The relay is never
/// told the code, only its hash, so it can't put it in a fleet of its own. Also
/// gives the first change of the one it's in.
pub async fn enroll(
    relay: &RelayAddress,
    pin: Option<Pin>,
    code: &str,
    features: Vec<&str>,
) -> Result<(Machine, Signed), String> {
    let code = Code::parse(code);
    let key = Identity::generate();
    let hello = json!({
        "enroll_code_hash": code.hash(), "public_key": to_base64(key.public_key()),
        "key_storage": "software", "binding": code.machine_binding(key.public_key()),
    });
    let enrolling = async {
        let mut link = Link::open(relay, pin).await?;
        link.introduce(&key, &features, hello).await?;
        loop {
            if let Command::Enrolled { machine_id, fleet, binding } = link.answer().await? {
                return Ok((machine_id, fleet, binding.unwrap_or_default()));
            }
        }
    };
    let (id, first, binding) = enrolling.await.map_err(|ended| match ended {
        Ended::Refused => "the relay refused the code: it's wrong, expired or already used".to_owned(),
        Ended::Lost(why) => why,
        Ended::Changed => "the connection ended".to_owned(),
    })?;
    if !code.is_for(&first.statement, &binding) || Fleet::start(&first).is_err() {
        return Err("the fleet the relay named doesn't match the code, so it isn't trusted. Remove the machine \
                    in the dashboard and enroll it again with a new code"
            .to_owned());
    }
    Ok((Machine { pin, id, key }, first))
}

/// Whether the relay still has this machine. An error if it can't say.
pub async fn is_known(relay: &RelayAddress, machine: &Machine, features: &[&str]) -> Result<bool, String> {
    let asking = async {
        let mut link = Link::open(relay, machine.pin).await?;
        link.introduce(&machine.key, features, json!({ "machine": machine.id })).await?;
        link.answer().await
    };
    match asking.await {
        Ok(_) => Ok(true),
        Err(Ended::Refused) => Ok(false),
        Err(Ended::Lost(why)) => Err(why),
        Err(Ended::Changed) => Err("the connection ended".to_owned()),
    }
}

/// Has this computer add itself with an enrolment key, as many others may be
/// doing at the same time.
pub async fn join(
    relay: &RelayAddress,
    pin: Option<Pin>,
    with: &Key,
    features: &[&str],
) -> Result<(Machine, Signed), String> {
    let mut machine = Machine { pin, id: String::new(), key: Identity::generate() };
    let mut tries = 1;
    loop {
        let link = Link::open(relay, pin).await.map_err(|ended| match ended {
            Ended::Lost(why) => why,
            _ => "the relay refused the connection".to_owned(),
        })?;
        let mut asked = None;
        let why = match join_over(link, &mut machine, with, features, &mut asked).await {
            Ok(first) => return Ok((machine, first)),
            Err(NotIn::For(why)) => return Err(why),
            Err(NotIn::Yet(why)) => why,
        };
        // It may have been added, and the answer lost.
        if let Some(first) = asked
            && is_known(relay, &machine, features).await.unwrap_or_default()
        {
            return Ok((machine, first));
        }
        if tries == TRIES {
            return Err(why);
        }
        tracing::warn!("{why}; trying again");
        sleep(RETRY * tries + Duration::from_millis(u64::from(u16::from_le_bytes(hawk_client::crypto::random())) / 16)).await;
        tries += 1;
    }
}

enum NotIn {
    /// Trying again won't help.
    For(String),
    Yet(String),
}

/// Gives the fleet's first change. `asked` gets that once the relay was asked.
async fn join_over(
    mut link: Link,
    machine: &mut Machine,
    with: &Key,
    features: &[&str],
    asked: &mut Option<Signed>,
) -> Result<Signed, NotIn> {
    let ended = |ended| match ended {
        Ended::Refused => NotIn::For(
            "the relay refused the setup file: it's over, it was stopped, it has added as many machines as it's for, \
             or the relay takes no more machines"
                .to_owned(),
        ),
        Ended::Lost(why) => NotIn::Yet(why),
        Ended::Changed => NotIn::Yet("the connection ended".to_owned()),
    };
    let public = to_base64(machine.key.public_key());
    let hello = json!({
        "enroll_key": with.public(), "fleet": with.fleet, "public_key": public, "key_storage": "software",
    });
    link.introduce_with(&machine.key, Some(with), features, hello).await.map_err(ended)?;
    let mut list = Vec::new();
    loop {
        let heard = timeout(TURN_TIMEOUT, link.hear()).await;
        let heard = heard.unwrap_or_else(|_| Err(Ended::Lost("the relay didn't answer".to_owned())));
        match heard.map_err(ended)? {
            Command::FleetChanges { changes, .. } => list.extend(changes),
            Command::Join { machine_id, time } => {
                let change = with.join(&list, &machine_id, &public, time).map_err(|why| NotIn::For(why.to_string()))?;
                machine.id = machine_id;
                *asked = list.first().cloned();
                let answer = json!({ "type": "join", "statement": change.statement, "signature": change.signature });
                link.say(&answer).await.map_err(ended)?;
            }
            Command::Enrolled { machine_id, .. } if machine_id == machine.id => {
                return asked.clone().ok_or_else(|| NotIn::Yet("the relay didn't ask to be told".to_owned()));
            }
            _ => {}
        }
    }
}

pub struct Agent {
    folder: Folder,
    machine: Machine,
    relay: RelayAddress,
    /// As the file has it.
    file: Config,
    /// As it runs: with what its fleets say.
    config: Config,
    access: Access,
    accounts: Accounts,
    /// What of the config there is below.
    built: Option<Parts>,
    shells: Shells,
    /// None where they're turned off.
    scripts: Option<Scripts>,
    files: Option<Files>,
    desk: Desk,
    metrics: Option<Metrics>,
    sign_ins: SignIns,
    /// The service's alone: somebody running this themselves has it as they like.
    updater: Option<Updater>,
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
    /// The relay has said what's new in the fleet. Nobody is let in before,
    /// nor anyone's script taken.
    known: bool,
    /// Those who asked too early.
    early: Vec<(u64, Signed)>,
    /// What the relay was told doesn't count yet.
    waiting: Vec<Value>,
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
    /// None where it's off.
    clipboard: Option<Rules>,
    /// The config lets it out.
    sound: bool,
    /// It's being listened to.
    sounding: bool,
    pictures: Pictures,
    held: HashMap<u64, BTreeSet<Held>>,
    /// Who gets each new sample.
    counting: HashSet<u64>,
    /// Where processes are listed to, for this connection's viewers.
    lists: Lists,
    /// Where it's said what came of their passwords.
    checked: UnboundedSender<Checked>,
}

fn preset(name: &str) -> Option<(&'static str, Rate)> {
    PRESETS.into_iter().find(|(known, _)| *known == name)
}

impl Views {
    fn new(screen: bool, metrics: bool, config: &Config, lists: Lists, checked: UnboundedSender<Checked>) -> Self {
        // It's the desktop's.
        let clipboard = config.clipboard().filter(|_| screen);
        let allows = Allows { screen, metrics, shells: config.shells(), files: config.files(), clipboard };
        let (preset, rate) = preset(config.quality()).unwrap_or(PRESETS[0]);
        Self {
            hub: Hub::new(allows),
            known: false,
            early: Vec::new(),
            waiting: Vec::new(),
            wanted: false,
            screen: None,
            failed: None,
            preset,
            chose: false,
            rate,
            display: None,
            only_primary: config.only_primary(),
            clipboard: clipboard.map(|shared| Rules { sync: shared.sync, pictures: shared.pictures }),
            sound: config.sound(),
            sounding: false,
            pictures: Pictures::default(),
            held: HashMap::new(),
            counting: HashSet::new(),
            lists,
            checked,
        }
    }

    /// Captures while someone let in watches, and at no other time.
    fn attend(&mut self, desk: &mut Desk) {
        let sound = self.sound && self.hub.heard();
        if !self.wanted || !self.hub.watched() {
            if self.screen.take().is_some() {
                tracing::info!("nobody watches the screen any more");
            }
            self.failed = None;
        } else if self.screen.is_none() && self.failed.is_none_or(|when| when.elapsed() > RETRY_SCREEN) {
            tracing::info!("the screen is being watched");
            self.screen = Some(desk.watch(self.display.clone(), self.only_primary, self.rate, self.clipboard, sound));
            self.sounding = sound;
            self.list_outputs();
        } else if let Some(screen) = self.screen.as_ref().filter(|_| self.sounding != sound) {
            screen.sound(sound);
            self.sounding = sound;
        }
    }

    /// For who waits for it. That's once there's someone to ask.
    fn list_outputs(&self) {
        if let Some(screen) = self.screen.as_ref().filter(|_| self.hub.outputs_awaited()) {
            screen.list_outputs();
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
        if std::mem::replace(&mut self.sound, config.sound()) != self.sound {
            self.hub.await_outputs(None);
            self.list_outputs();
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

    /// They aren't here any more.
    fn forget(&mut self, viewer: u64) {
        self.pictures.drop_viewer(viewer);
        self.let_go(viewer);
    }

    /// Lets go of what only this viewer held down, who is gone or may no
    /// longer control the machine.
    fn let_go(&mut self, viewer: u64) {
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
    pub fn new(folder: Folder, machine: Machine, file: Config, accounts: Accounts, desk: Desk) -> Result<Self, String> {
        let (key, changes) = (to_base64(machine.key.public_key()), folder.changes()?);
        let access = Access::new(machine.id.clone(), key, &changes, folder.notes()?, file.terms())
            .map_err(|why| format!("what's kept of its fleet doesn't hold up ({why}); enroll again"))?;
        folder.keep_changes(usize::try_from(access.number()).unwrap_or(usize::MAX))?;
        let relay = file.relay().ok_or("its config doesn't say where its relay is: url, in [[relay]]")?;
        let config = file.within(&access.above(unix_seconds()));
        let shells = Shells::new(accounts.clone(), &config);
        let (built, scripts, files, metrics) = (None, None, None, None);
        let sign_ins = SignIns::default();
        let updater = matches!(accounts, Accounts::Service).then(|| Updater::start(config.updates()));
        let mut agent = Self {
            folder, machine, relay, file, config, access, accounts, built, shells, scripts, files, desk, metrics, sign_ins, updater,
        };
        agent.tighten();
        agent.folder.say("connecting", "");
        Ok(agent)
    }

    /// Starts and ends what the config turned on and off.
    async fn build(&mut self) {
        let parts = self.config.parts();
        let built = self.built.replace(parts.clone());
        if built.as_ref() == Some(&parts) {
            return;
        }
        let state = |on| if on { "on" } else { "off" };
        tracing::info!("shells are {}, files {}", state(parts.shells), state(parts.files.is_some()));
        if !parts.scripts {
            if let Some(scripts) = self.scripts.take() {
                scripts.close().await;
            }
        } else if self.scripts.is_none() {
            match self.folder.scripts() {
                Ok(folder) => self.scripts = Some(Scripts::new(folder, self.accounts.clone(), &self.config)),
                Err(why) => tracing::error!("scripts are off: {why}"),
            }
        }
        if built.as_ref().is_none_or(|built| built.files != parts.files) {
            self.files = parts.files.is_some().then(|| Files::start(self.accounts.clone(), &self.config));
        }
        if built.is_none_or(|built| built.history_days != parts.history_days) {
            if let Some(metrics) = self.metrics.take() {
                metrics.close();
            }
            self.metrics = parts.history_days.map(|days| Metrics::start(self.folder.metrics(), self.folder.alerts(), days));
        }
    }

    /// Writes down what its fleets closed for good, before anything opens it
    /// again.
    fn tighten(&mut self) {
        let changes = self.file.onwards(&self.access.above(unix_seconds()));
        if changes.is_empty() {
            return;
        }
        match self.folder.config().tighten(&changes) {
            Ok(file) => self.file = file,
            Err(why) => tracing::error!("couldn't keep what this machine's fleet closed for good: {why}"),
        }
        self.file.hold(&changes);
        self.access.go_by(self.file.terms());
        let keys: Vec<_> = changes.keys().map(String::as_str).collect();
        tracing::info!("{} stricter from now on, as its fleet says; only someone here can set it back", keys.join(", "));
    }

    /// Goes by the file and the fleets as they are now. That's a new connection
    /// if there's something viewers have to be told.
    async fn settle(&mut self, views: &mut Views, link: &mut Link) -> Result<(), Ended> {
        let now = unix_seconds();
        self.access.go_by(self.file.terms());
        if self.access.settle(None, now) {
            self.keep_notes();
        }
        self.say_waiting(views, link).await?;
        self.config = self.file.within(&self.access.above(now));
        self.shells.follow(&self.config);
        if let Some(updater) = &self.updater {
            updater.follow(self.config.updates());
        }
        if let Some(scripts) = &mut self.scripts {
            scripts.follow(&self.config);
        }
        if self.built.as_ref() != Some(&self.config.parts()) {
            return Err(Ended::Changed);
        }
        if views.follow(&self.config) {
            link.say(&quality(views.preset, views.rate)).await?;
        }
        Ok(())
    }

    /// Lets what waited for long enough count, or what was accepted here.
    async fn let_in(&mut self, views: &mut Views, link: &mut Link) -> Result<(), Ended> {
        if self.access.notes.waiting.is_empty() {
            return Ok(());
        }
        let accepted = self.folder.accepted();
        if !self.access.settle(accepted, unix_seconds()) {
            return Ok(());
        }
        tracing::info!("what's new in this machine's fleet counts now{}", if accepted.is_some() { ": it was accepted here" } else { "" });
        self.keep_notes();
        self.turn_away(views, link).await?;
        self.settle(views, link).await
    }

    /// Tells the relay what doesn't count yet, for those who can stop it.
    async fn say_waiting(&self, views: &mut Views, link: &mut Link) -> Result<(), Ended> {
        let changes: Vec<_> = self.access.waiting().map(|waiting| {
            let people: Vec<_> = waiting.people.keys().take(MOST_PEOPLE).collect();
            json!({
                "number": waiting.number, "until": self.access.until(waiting), "by": waiting.by, "people": people,
                "settings": waiting.settings,
            })
        }).collect();
        if changes == views.waiting {
            return Ok(());
        }
        link.say(&json!({ "type": "waiting", "changes": changes })).await?;
        views.waiting = changes;
        Ok(())
    }

    /// Stays connected until `stop`, then ends every shell and script.
    pub async fn run(mut self, stop: impl Future<Output = ()>) {
        let connected = async {
            loop {
                self.build().await;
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
                        self.folder.say("refused", "");
                        RETRY_REFUSED
                    }
                    Ended::Lost(why) => {
                        tracing::warn!("{why}; trying again in {} s", RETRY.as_secs());
                        self.folder.say("unreachable", &why);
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

    /// Ends the shells and scripts there's no reason left to have, or whose
    /// people may no longer have them; and starts what's scheduled.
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
        let accounts = self.accounts.clone();
        let sleeps = self.meanwhile(async move { power::sleeps(&accounts).await }).await;
        let slept = power::slept();
        link.introduce(&self.machine.key, &features(screen, power::is_there(&self.accounts)), json!({
            "machine": self.machine.id, "fleet_number": self.access.number(), "sleep": sleeps.sleep,
            "hibernate": sleeps.hibernate, "scripts": if self.scripts.is_some() { &scripts::LANGUAGES[..] } else { &[] },
        })).await?;
        tracing::info!("connected to {}", self.relay);
        self.folder.say("connected", "");

        let (lists, mut listed) = unbounded_channel();
        let (checked, mut passwords) = unbounded_channel();
        let mut views = Views::new(screen, self.metrics.is_some(), &self.config, lists, checked);
        let mut filed = self.files.as_ref().map(Files::connect);
        let mut samples = self.metrics.as_ref().map(|metrics| metrics.samples.clone());
        let mut noticed = self.metrics.as_ref().map(|metrics| metrics.noticed.clone());
        let mut newer = self.updater.as_ref().map(|updater| updater.available.clone());
        if let Some(newer) = &mut newer {
            newer.mark_changed();
        }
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
                Some(checked) = passwords.recv() => {
                    if checked.outcome.is_ok() {
                        self.sign_ins.was_right(&checked.person);
                        views.hub.signed_in(checked.viewer, &checked.person, &checked.account);
                    }
                    tracing::info!("viewer {} signing in to {}: {:?}", checked.viewer, checked.account, checked.outcome);
                    send(&mut link, &mut views.hub, checked.channel, [(checked.viewer, checked.reply())]).await?;
                }
                Some(list) = listed.recv() => send(&mut link, &mut views.hub, Channel::Metrics, [list]).await?,
                sample = next_sample(&mut samples), if !views.counting.is_empty() => {
                    let hub = &views.hub;
                    views.counting.retain(|viewer| hub.admission(*viewer).is_some_and(|who| who.may(may::NUMBERS)));
                    let to_all: Vec<Reply> = views.counting.iter().map(|viewer| (*viewer, sample.clone())).collect();
                    send(&mut link, &mut views.hub, Channel::Metrics, to_all).await?;
                }
                () = next_notice(&mut noticed) => self.tell_alerts(&mut link).await?,
                version = next_version(&mut newer) => {
                    link.say(&json!({ "type": "update_status", "available": version })).await?;
                }
                _ = tick.tick() => {
                    if views.known {
                        self.let_in(&mut views, &mut link).await?;
                    }
                    self.turn_away(&mut views, &mut link).await?;
                    self.leave_copy(&mut link).await?;
                    if views.known {
                        self.take_what_waits(&mut views.hub, &mut link).await?;
                    }
                    views.attend(&mut self.desk);
                    views.pictures.tick();
                    if views.hub.is_empty() && self.desk.is_there() != screen {
                        return Err(Ended::Changed);
                    }
                    if power::slept().saturating_sub(slept) > SLEPT {
                        tracing::info!("this computer was asleep: connecting again");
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
            Command::ViewerJoin { viewer, statement, signature } => {
                self.on_join(viewer, Signed { statement, signature }, views, link).await
            }
            Command::ViewerLeft { viewer } => {
                views.early.retain(|(early, _)| *early != viewer);
                if let Some(admission) = hub.leave(viewer)
                    && self.access.left(&admission, unix_seconds())
                {
                    self.keep_notes();
                }
                self.drop_viewer(viewer);
                views.forget(viewer);
                rekey(views, link).await
            }
            Command::FleetChanges { changes, more } => {
                let mut new = Vec::new();
                for change in changes {
                    let taken = self.access.take(vec![change], unix_seconds());
                    // Each may close something that the next one opens.
                    if !taken.is_empty() {
                        self.tighten();
                    }
                    new.extend(taken);
                }
                let joined = !more && self.access.caught_up();
                // First that they wait, or they wouldn't after a restart. They
                // count all the same if they aren't kept: some may take
                // something away.
                if !new.is_empty() || joined {
                    let kept = self.folder.save_notes(&self.access.notes).and_then(|()| self.folder.add_changes(&new));
                    if let Err(error) = kept {
                        tracing::error!("couldn't keep what's new in this machine's fleet: {error}");
                    }
                }
                self.turn_away(views, link).await?;
                if more {
                    return Ok(());
                }
                self.settle(views, link).await?;
                let first = !std::mem::replace(&mut views.known, true);
                for (viewer, request) in std::mem::take(&mut views.early) {
                    self.on_join(viewer, request, views, link).await?;
                }
                if first && self.scripts.is_none() {
                    return self.say_mailbox(None, link).await;
                }
                self.take_what_waits(&mut views.hub, link).await
            }
            Command::StartCapture {} => {
                views.wanted = true;
                // Again, for someone who only now turned the screen on.
                if let Some(screen) = &views.screen {
                    screen.keyframe();
                }
                Ok(())
            }
            Command::StopCapture {} => {
                views.wanted = false;
                Ok(())
            }
            Command::Input { viewer, sealed } => {
                if let Some(event) = self.opened(hub, viewer, may::CONTROL, &sealed, hub::INPUT) {
                    views.act(viewer, &event);
                }
                Ok(())
            }
            Command::Quality { viewer, sealed } => {
                let chosen = self.opened(hub, viewer, may::CONTROL, &sealed, hub::QUALITY).and_then(|name| String::from_utf8(name).ok());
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
                let chosen = self.opened(hub, viewer, may::CONTROL, &sealed, hub::DISPLAY);
                if let Some(name) = chosen.and_then(|name| String::from_utf8(name).ok()) {
                    tracing::info!("viewer {viewer} chose the display {name:?}");
                    if let Some(screen) = &views.screen {
                        screen.show(name.clone());
                    }
                    views.display = Some(name);
                }
                Ok(())
            }
            Command::AudioDevices { viewer, sealed } => {
                if self.opened(hub, viewer, may::SOUND, &sealed, hub::OUTPUTS).is_some() {
                    hub.await_outputs(Some(viewer));
                    views.list_outputs();
                }
                Ok(())
            }
            Command::AudioSelect { viewer, sealed } => {
                let chosen = self.opened(hub, viewer, may::SOUND, &sealed, hub::OUTPUT);
                let chosen = chosen.and_then(|id| String::from_utf8(id).ok());
                if let (Some(id), Some(screen)) = (chosen, &views.screen) {
                    tracing::info!("viewer {viewer} chose the output {id:?}");
                    // It's for everyone who hears it.
                    hub.await_outputs(None);
                    screen.choose_output(id);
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
                if message.op == sign_in::op::SIGN_IN {
                    self.sign_in(views, viewer, Channel::File, message);
                    return Ok(());
                }
                if let (Some(files), Some(who)) = (&self.files, self.now(hub, viewer)) {
                    let person = fingerprint(&from_base64(&who.key).unwrap_or_default());
                    if let Some(answer) = files.handle(viewer, &who, person, message) {
                        return send(link, hub, Channel::File, [(viewer, answer)]).await;
                    }
                }
                Ok(())
            }
            Command::Shell { viewer, sealed } => {
                let Some(message) = hub.open(viewer, Channel::Shell, &sealed) else { return Ok(()) };
                if message.op == sign_in::op::SIGN_IN {
                    self.sign_in(views, viewer, Channel::Shell, message);
                    return Ok(());
                }
                let Some(who) = self.now(hub, viewer) else { return Ok(()) };
                let replies = match (&mut self.scripts, message.op) {
                    (Some(scripts), scripts::op::RUN..=scripts::op::SCRIPT) => scripts.handle(viewer, &who, message),
                    _ => self.shells.handle(viewer, &who, message),
                };
                send(link, hub, Channel::Shell, replies).await
            }
            Command::Metrics { viewer, sealed } => {
                let Some(asked) = hub.open(viewer, Channel::Metrics, &sealed) else { return Ok(()) };
                let Some(who) = self.now(hub, viewer) else { return Ok(()) };
                match asked.op {
                    metrics::op::SUBSCRIBE if !who.may(may::NUMBERS) => {}
                    metrics::op::SUBSCRIBE => drop(views.counting.insert(viewer)),
                    metrics::op::UNSUBSCRIBE => drop(views.counting.remove(&viewer)),
                    _ => {}
                }
                let answers = self.metrics.as_ref().map(|metrics| metrics.answer(viewer, &who, &asked, &views.lists));
                let answers = answers.into_iter().flatten().map(|answer| (viewer, answer));
                send(link, hub, Channel::Metrics, answers).await
            }
            Command::EndProcess { viewer, sealed } => {
                let Some(target) = hub.open_end_process(viewer, &sealed) else { return Ok(()) };
                let Some(who) = self.now(hub, viewer) else { return Ok(()) };
                let ended = if who.may_as(may::END_PROCESSES, &As::System) {
                    metrics::end(target, |_| true)
                } else if who.permissions.has_as_any(may::END_PROCESSES) {
                    metrics::end(target, |uid| self.shells.accounts().may_as_uid(&who, may::END_PROCESSES, uid))
                } else {
                    Err("you may not end this computer's processes".to_owned())
                };
                tracing::info!("viewer {viewer} asked to end process {}: {ended:?}", target.pid);
                match hub.seal_end_process(viewer, target, &ended) {
                    Some(answer) => link.say(&answer).await,
                    None => Ok(()),
                }
            }
            Command::Power { viewer, sealed } => {
                let Some(action) = hub.open_power(viewer, &sealed) else { return Ok(()) };
                let allowed = self.now(hub, viewer).is_some_and(|who| who.may(power::permission(action)));
                tracing::info!("viewer {viewer} asked for {action:?}{}", if allowed { "" } else { ", which they may not" });
                if allowed { self.power(action, link).await } else { Ok(()) }
            }
            Command::Clipboard { viewer, sealed } => {
                let (Some(asked), Some(who)) = (hub.open_clipboard(viewer, &sealed), self.now(hub, viewer)) else {
                    return Ok(());
                };
                let Some(screen) = &views.screen else { return Ok(()) };
                match asked {
                    ClipboardAsked::Read if who.may(may::CLIPBOARD_READ) => {
                        tracing::info!("viewer {viewer} asked for the clipboard");
                        hub.await_clipboard(viewer);
                        screen.read_clipboard();
                    }
                    ClipboardAsked::Put(text) if who.may(may::CLIPBOARD_PASTE) => {
                        tracing::info!("viewer {viewer} set the clipboard ({} bytes)", text.len());
                        // As lines end here, wherever it was copied.
                        screen.put(Clip::Text(text.replace("\r\n", "\n")));
                    }
                    _ => tracing::warn!("viewer {viewer} may not do that with the clipboard"),
                }
                Ok(())
            }
            Command::ClipboardImage { viewer, sealed } => {
                let Some(answer) = hub.open(viewer, Channel::Picture, &sealed) else { return Ok(()) };
                let may_read = self.now(hub, viewer).is_some_and(|who| who.may(may::CLIPBOARD_READ));
                match answer.op {
                    pictures::op::HELLO => hub.take_pictures(viewer),
                    pictures::op::ACK if !may_read => views.pictures.drop_viewer(viewer),
                    pictures::op::ACK | pictures::op::CANCEL => {
                        let more = views.pictures.on_answer(viewer, &answer);
                        return send_pictures(link, hub, more).await;
                    }
                    _ => {}
                }
                Ok(())
            }
            Command::ClipboardImagePut { viewer, sealed } => {
                let Some(chunk) = hub.open(viewer, Channel::PicturePut, &sealed) else { return Ok(()) };
                let refusal = match &views.screen {
                    None => Some("the machine's clipboard isn't reachable right now"),
                    Some(_) => hub.refuses_pictures(viewer),
                };
                let (answer, whole) = views.pictures.receive(viewer, chunk, refusal);
                let done = whole.map(|(id, png)| {
                    tracing::info!("viewer {viewer} put a picture on the clipboard ({} bytes)", png.len());
                    if let Some(screen) = &views.screen {
                        screen.put(Clip::Picture(png));
                    }
                    pictures::done(viewer, &id)
                });
                send_pictures(link, hub, answer.into_iter().chain(done)).await
            }
            Command::ConfigGet { viewer, sealed } => {
                if self.opened(hub, viewer, may::CONFIG_SEE, &sealed, hub::CONFIG_GET).is_none() {
                    return Ok(());
                }
                let Some(who) = self.now(hub, viewer) else { return Ok(()) };
                let may = (who.may(may::CONFIG_CHANGE), who.may(may::CONFIG_LOOSEN));
                let config = self.folder.config().shown(&self.access.above(unix_seconds()), may, false, "");
                send(link, hub, Channel::Config, [(viewer, shown(config))]).await
            }
            Command::ConfigSet { viewer, sealed } => {
                let Some(asked) = hub.open_config_set(viewer, &sealed) else { return Ok(()) };
                let Some(who) = self.now(hub, viewer).filter(|who| who.may(may::CONFIG_CHANGE)) else { return Ok(()) };
                let (file, may_loosen) = (self.folder.config(), who.may(may::CONFIG_LOOSEN));
                let changed = file.change(&asked, Editor { may_loosen, running: &self.config });
                let error = changed.as_ref().err().map_or("", String::as_str);
                let answer = file.shown(&self.access.above(unix_seconds()), (true, may_loosen), changed.is_ok(), error);
                send(link, hub, Channel::Config, [(viewer, shown(answer))]).await?;
                let Ok(changed) = changed else { return Ok(()) };
                tracing::info!("viewer {viewer} changed the config");
                self.file = changed;
                self.settle(views, link).await
            }
            Command::ScriptResultKept { run } => {
                if let Some(scripts) = &mut self.scripts {
                    scripts.copied(&run);
                }
                self.leave_copy(link).await
            }
            Command::WaitingScript { run, statement, signature, sealed } => {
                let (Some(scripts), Ok(sealed)) = (&mut self.scripts, from_base64(&sealed)) else { return Ok(()) };
                scripts.hold(Left { run, signed: Signed { statement, signature }, sealed });
                self.take_what_waits(&mut views.hub, link).await
            }
            Command::WaitingScriptWithdrawn { run, by } => {
                if let Some(scripts) = &mut self.scripts {
                    scripts.withdraw(&run, &by);
                }
                Ok(())
            }
            Command::InstallUpdate {} => {
                if self.updater.is_some() {
                    tracing::info!("installing the newest version of Hawk, as somebody who may asked");
                    updater::install().await;
                }
                Ok(())
            }
            Command::Challenge { .. } | Command::Enrolled { .. } | Command::Join { .. } | Command::Other(_) => Ok(()),
        }
    }

    async fn power(&self, action: PowerAction, link: &mut Link) -> Result<(), Ended> {
        let goes_down = matches!(action, PowerAction::Restart | PowerAction::ShutDown);
        // First: this may be stopped before the order is even answered.
        if goes_down {
            link.say(&json!({ "type": "going_down", "restart": action == PowerAction::Restart })).await?;
        }
        match power::perform(action, &self.accounts).await {
            Err(why) => {
                tracing::error!("{action:?} didn't work: {why}");
                // Connecting again takes that back.
                if goes_down { Err(Ended::Changed) } else { Ok(()) }
            }
            // So that it's shown as offline at once: asleep, it can't say so.
            Ok(()) if matches!(action, PowerAction::Sleep | PowerAction::Hibernate) => {
                Err(Ended::Lost("this computer goes to sleep".to_owned()))
            }
            Ok(()) => Ok(()),
        }
    }

    /// The answer comes once it's checked.
    fn sign_in(&mut self, views: &Views, viewer: u64, channel: Channel, message: Message) {
        if let Some(who) = self.now(&views.hub, viewer) {
            self.sign_ins.check((viewer, channel), &who, &self.accounts, message, views.checked.clone());
        }
    }

    async fn on_join(&mut self, viewer: u64, request: Signed, views: &mut Views, link: &mut Link) -> Result<(), Ended> {
        if !views.known {
            views.early.retain(|(early, _)| *early != viewer);
            views.early.push((viewer, request));
            return Ok(());
        }
        let machine = (self.machine.id.as_str(), &self.machine.key);
        let (answer, news) = views.hub.join(machine, &mut self.access, viewer, &request, unix_seconds());
        if news {
            self.keep_notes();
        }
        let refused = views.hub.admission(viewer).is_none();
        link.say(&answer).await?;
        if let Some(key) = views.hub.sound_key(viewer) {
            link.say(&key).await?;
        }
        if refused {
            self.drop_viewer(viewer);
            views.forget(viewer);
            rekey(views, link).await?;
        } else if let Some(screen) = &views.screen {
            screen.keyframe();
        }
        // It may have brought word of changes that aren't here.
        self.turn_away(views, link).await
    }

    /// What someone sealed who may still do this.
    fn opened(&self, hub: &mut Hub, viewer: u64, permission: &str, sealed: &str, kind: &[u8]) -> Option<Vec<u8>> {
        let event = hub.open_with(viewer, permission, sealed, kind)?;
        self.now(hub, viewer).filter(|who| who.may(permission)).map(|_| event)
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
        let dealt = scripts.deal(&self.machine.id, &self.access, now);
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

    /// What a viewer may do right now, with a share that just ended counted too.
    fn now(&self, hub: &Hub, viewer: u64) -> Option<Admission> {
        self.access.again(hub.admission(viewer)?, unix_seconds()).ok()
    }

    /// Ends what the fleet's list no longer allows: viewers, shells and scripts.
    async fn turn_away(&mut self, views: &mut Views, link: &mut Link) -> Result<(), Ended> {
        let now = unix_seconds();
        let (refused, fewer) = views.hub.turn_away(&self.access, now);
        for (viewer, rejection) in &refused {
            self.drop_viewer(*viewer);
            views.forget(*viewer);
            link.say(rejection).await?;
        }
        let holding: Vec<u64> = views.held.keys().copied().collect();
        for viewer in holding {
            if views.hub.admission(viewer).is_none_or(|who| !who.may(may::CONTROL)) {
                views.let_go(viewer);
            }
        }
        if fewer {
            rekey(views, link).await?;
        }
        let replies = self.reap();
        send(link, &mut views.hub, Channel::Shell, replies).await
    }

    fn keep_notes(&self) {
        if let Err(error) = self.folder.save_notes(&self.access.notes) {
            tracing::error!("couldn't keep who was here: {error}");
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
        Event::Sound { time, data } => match views.hub.seal_sound(time, &data) {
            Some(packet) => link.send(Frame::binary(packet)).await,
            None => Ok(()),
        },
        Event::Outputs(outputs) => {
            let lists = views.hub.list_outputs(&outputs, views.sound);
            send(link, &mut views.hub, Channel::Sound, lists).await
        }
        Event::Displays(displays, current) => {
            link.say(&json!({ "type": "displays", "displays": displays, "current": current })).await
        }
        Event::Rate(rate) => link.say(&quality(views.preset, rate)).await,
        Event::Copied { pushed, clip } => on_copied(&clip, pushed, views, link).await,
        Event::Failed(why) => {
            tracing::warn!("the screen can't be shown: {why}");
            views.screen = None;
            views.failed = Some(Instant::now());
            Ok(())
        }
    }
}

/// Gives those who may what's on the clipboard.
async fn on_copied(clip: &Clip, pushed: bool, views: &mut Views, link: &mut Link) -> Result<(), Ended> {
    for (viewer, takes_pictures) in views.hub.clipboard_readers(pushed) {
        let pictures = match clip {
            Clip::Picture(png) if takes_pictures => {
                tracing::info!("viewer {viewer} gets the picture on the clipboard ({} bytes)", png.len());
                views.pictures.send(viewer, Arc::clone(png), pushed)
            }
            Clip::TooLarge if takes_pictures => vec![pictures::skipped(viewer, pushed)],
            _ => {
                let text = if let Clip::Text(text) = clip { text } else { "" };
                // That there's nothing is only said to who asked.
                if pushed && text.is_empty() {
                    continue;
                }
                if let Some(said) = views.hub.seal_clipboard(viewer, pushed, text) {
                    tracing::info!("viewer {viewer} gets the clipboard ({} bytes)", text.len());
                    link.say(&said).await?;
                }
                continue;
            }
        };
        send_pictures(link, &mut views.hub, pictures).await?;
    }
    Ok(())
}

async fn send_pictures(link: &mut Link, hub: &mut Hub, replies: impl IntoIterator<Item = Reply>) -> Result<(), Ended> {
    for (viewer, message) in replies {
        send(link, hub, pictures::channel(&message), [(viewer, message)]).await?;
    }
    Ok(())
}

async fn next_notice(noticed: &mut Option<watch::Receiver<()>>) {
    if let Some(noticed) = noticed
        && noticed.changed().await.is_ok()
    {
        return;
    }
    std::future::pending().await
}

/// The newer version of Hawk that waits, once that's another, or none any more.
async fn next_version(newer: &mut Option<watch::Receiver<Option<String>>>) -> Option<String> {
    let Some(newer) = newer else { return std::future::pending().await };
    if newer.changed().await.is_err() {
        return std::future::pending().await;
    }
    newer.borrow_and_update().clone()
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
