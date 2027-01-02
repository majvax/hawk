//! The real agent and a real relay, with the apps' own code as the viewer:
//! enrolling, a shell, coming back to it, being cut off, and scripts.
//!
//!   cargo build -p hawk-relay
//!   HAWK_RELAY_BIN=target/debug/hawk-relay cargo test -p hawk-agent -- --ignored
//!
//! The agent never sees the desktop this runs on: it would show it, and take
//! its pointer. For the screen, start one just for this and say where:
//!
//!   WLR_BACKENDS=headless WLR_RENDERER=pixman sway -c agent/linux/tests/sway.conf
//!   HAWK_TEST_DESKTOP=$XDG_RUNTIME_DIR/wayland-N ...
//!
//! The clipboard's needs wl-clipboard too, for programs to copy and paste in.
//! The sound's needs a sound server, where it makes outputs of its own, and
//! pactl and ffmpeg:
//!
//!   pulseaudio -n -L module-native-protocol-unix --exit-idle-time=-1
//!   HAWK_TEST_SOUND=$XDG_RUNTIME_DIR/pulse/native ...
//!
//! Installing it as a service is tried in a container: service/run.sh.
#![cfg(target_os = "linux")]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command as Process, Stdio};
use std::time::{Duration, Instant};

use hawk_client::account::Identity;
use hawk_client::api::{Api, LogIn, RelayAddress};
use hawk_client::crypto::{from_base64, sha256, to_base64};
use hawk_client::enrollment::Code;
use hawk_client::results::{Handed, Key, Part};
use hawk_client::protocol::{Answer, ClipboardAccess, Command, Event, Machine, PowerAction, Wants};
use hawk_client::session::{Frame, Message, Reply, Request};
use hawk_client::setup_file::Contents;
use hawk_client::socket::{self, Incoming, Receiver, Sender};
use hawk_client::statement::Signed;
use hawk_client::view::{Update, View};
use hawk_client::waiting::{Header, Mailbox, about, leave};
use hawk_client::{fleets, trust};
use reqwest::Method;
use serde_json::{Value, json};

const CODE: &str = "0123456789ABCDEFGHJKMNPQR";
const EMAIL: &str = "owner@example.com";
const PASSWORD: &str = "a long enough password";

/// Everything the test started, stopped and cleaned up when it's over.
struct World {
    folder: PathBuf,
    address: String,
    relay: Child,
    agent: Option<Child>,
    /// The only one the agent may show.
    desktop: Option<PathBuf>,
    /// The sound server it may hear.
    sound: Option<PathBuf>,
}

impl Drop for World {
    fn drop(&mut self) {
        for process in self.agent.iter_mut().chain([&mut self.relay]) {
            let _ = process.kill();
            let _ = process.wait();
        }
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

impl World {
    /// A relay, and the invite for its first account.
    fn start() -> (Self, String) {
        let binary = std::env::var("HAWK_RELAY_BIN").expect("set HAWK_RELAY_BIN to a built hawk-relay");
        // One at a time, until it has its port: another would find it free too.
        static STARTING: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _starting = STARTING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let folder = std::env::temp_dir().join(format!("hawk-agent-relay-{}-{port}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let address = format!("http://localhost:{port}");
        let mut relay = Process::new(PathBuf::from("../..").join(binary))
            .env_clear()
            .env("HOST", "127.0.0.1")
            .env("PORT", port.to_string())
            .env("PUBLIC_URL", &address)
            .env("HAWK_SERVER_ROOT", &folder)
            .env("HAWK_DB_PATH", folder.join("hawk.db"))
            .env("NO_COLOR", "1")
            // The stand-ins for services outside are on this computer.
            .env("HAWK_ALERTS_PRIVATE", "1")
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(relay.stdout.take().unwrap()).lines();
        let invite = lines
            .by_ref()
            .map_while(Result::ok)
            .find_map(|line| line.split_once("/invite/").map(|(_, token)| token.trim().to_owned()))
            .expect("the relay prints an invite for its first account");
        std::thread::spawn(move || lines.for_each(drop));
        for _ in 0..100 {
            if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        (Self { folder, address, relay, agent: None, desktop: None, sound: None }, invite)
    }

    fn agent(&self, arguments: &[&str]) -> Process {
        let mut agent = Process::new(env!("CARGO_BIN_EXE_hawk-agent"));
        agent.env_remove("WAYLAND_DISPLAY").env_remove("XDG_RUNTIME_DIR").env_remove("PULSE_SERVER");
        agent.envs(self.sound.as_ref().map(|sound| ("PULSE_SERVER", sound)));
        if let Some(desktop) = &self.desktop {
            agent.env("XDG_RUNTIME_DIR", desktop.parent().unwrap()).env("WAYLAND_DISPLAY", desktop.file_name().unwrap());
        }
        agent.arg("--state").arg(self.folder.join("agent")).args(arguments);
        agent
    }

    /// CI's containers are root. The shell is the real user's, in their home:
    /// what's typed here mustn't end up in their history.
    fn run_agent(&mut self) {
        self.agent = Some(self.agent(&["run", "--as-self"]).env("HISTFILE", "/dev/null").spawn().unwrap());
    }
}

async fn soon<T>(future: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(15), future).await.expect("nothing came within 15 seconds")
}

async fn event<T>(receiver: &mut Receiver, wanted: impl Fn(Event) -> Option<T>) -> T {
    soon(async {
        loop {
            if let Incoming::Event(event) = receiver.next().await.unwrap()
                && let Some(found) = wanted(*event)
            {
                return found;
            }
        }
    })
    .await
}

struct Viewer {
    sender: Sender,
    receiver: Receiver,
    view: View,
    /// The machine's id.
    machine: String,
    /// Whether it can be restarted and the like.
    has_power: bool,
}

impl Viewer {
    async fn connect(api: &Api, me: &Identity) -> Self {
        let (viewer, machine, answer) = Self::meet(api, me).await;
        assert!(answer.shell && answer.analytics);
        assert_eq!(machine.scripts, ["shell"]);
        viewer
    }

    async fn meet(api: &Api, me: &Identity) -> (Self, Machine, Answer) {
        let (mut sender, mut receiver) = socket::connect(api).await.unwrap();
        let machine = event(&mut receiver, |event| match event {
            Event::Snapshot { mut machines, .. } => machines.pop().filter(|machine| machine.online),
            Event::MachineUpdated { machine } if machine.online => Some(*machine),
            _ => None,
        })
        .await;
        let list = fleets::read(api, machine.fleet.as_ref().unwrap(), None, 0).await.unwrap();
        let pinned = Some(from_base64(&list.fleet.owner).unwrap());
        let (view, join) = View::start(me, trust::check(me, &machine, &list.fleet, pinned.as_deref()).unwrap(), Wants::Screen);
        sender.send(&join).await.unwrap();
        sender.send(&Command::elevate(&machine.id)).await.unwrap();
        let mut viewer = Self { sender, receiver, view, machine: machine.id.clone(), has_power: machine.power };
        let Update::Accepted { answer, .. } = viewer.update(|update| matches!(update, Update::Accepted { .. })).await
        else {
            unreachable!()
        };
        let screen = machine.features.as_ref().unwrap().iter().any(|feature| feature == "screen");
        assert!(answer.wrapped_key.is_empty() != screen);
        // What this relay offers a Windows machine's viewers.
        assert!(!machine.sas && machine.audio_devices == screen && machine.config && machine.end_process);
        assert!(machine.quality == screen && machine.text == screen && machine.displays == screen);
        (viewer, machine, answer)
    }

    async fn update(&mut self, wanted: impl Fn(&Update) -> bool) -> Update {
        soon(async {
            loop {
                match self.receiver.next().await.unwrap() {
                    Incoming::Frame(frame) => self.view.on_frame(frame),
                    Incoming::Event(event) => {
                        if let Some(update) = self.view.on_event(&event).unwrap().filter(&wanted) {
                            return update;
                        }
                    }
                }
            }
        })
        .await
    }

    async fn power(&mut self, action: PowerAction) {
        let command = self.view.power(action).unwrap();
        self.sender.send(&command).await.unwrap();
    }

    async fn picture(&mut self) -> Frame {
        soon(async {
            loop {
                if let Some(frame) = self.view.next_frame() {
                    return frame;
                }
                match self.receiver.next().await.unwrap() {
                    Incoming::Frame(frame) => self.view.on_frame(frame),
                    Incoming::Event(event) => drop(self.view.on_event(&event).unwrap()),
                }
            }
        })
        .await
    }

    /// What the sound is, in Hz, once a third of a second of it came. None
    /// when none does for as long.
    async fn hears(&mut self) -> Option<u32> {
        let (mut samples, mut before, mut left) = (Vec::new(), None, Duration::from_millis(350));
        let mut decoder = Decoder::new();
        while samples.len() < 16_000 {
            let asked = Instant::now();
            let Ok(frame) = tokio::time::timeout(left, self.picture()).await else { return None };
            left = left.saturating_sub(asked.elapsed());
            if !frame.audio {
                continue;
            }
            // One after another, unless it was quiet between them.
            let step = before.map_or(20_000, |before| frame.timestamp - before);
            assert!(step > 19_000, "{step}");
            if !(19_000..21_000).contains(&step) {
                samples.clear();
            }
            (before, left) = (Some(frame.timestamp), Duration::from_millis(350));
            samples.extend(decoder.decode(&frame.data));
        }
        let crossings = samples.windows(2).filter(|pair| pair[0] < 0.0 && pair[1] >= 0.0).count();
        Some(u32::try_from(crossings * 48_000 / samples.len()).unwrap())
    }

    /// Waits for that sound: what was played before may still be on its way.
    async fn comes_to_hear(&mut self, wanted: Option<u32>) {
        let near = |heard: Option<u32>| heard.zip(wanted).map_or(heard == wanted, |(heard, wanted)| heard.abs_diff(wanted) < 15);
        let mut heard = None;
        for _ in 0..40 {
            heard = self.hears().await;
            if near(heard) {
                return;
            }
        }
        panic!("{heard:?} instead of {wanted:?}");
    }

    async fn outputs(&mut self) -> Value {
        let Update::Message(_, list) = self.update(|update| matches!(update, Update::Message(Reply::Audio, _))).await else {
            unreachable!()
        };
        list.header
    }

    async fn copied(&mut self) -> (String, bool) {
        let Update::Clipboard { text, pushed } = self.update(|update| matches!(update, Update::Clipboard { .. })).await else {
            unreachable!()
        };
        (text, pushed)
    }

    async fn paste(&mut self, text: &str) {
        let command = self.view.paste(text).unwrap();
        self.sender.send(&command).await.unwrap();
    }

    async fn read_clipboard(&mut self) {
        let command = self.view.read_clipboard().unwrap();
        self.sender.send(&command).await.unwrap();
    }

    async fn about_picture(&mut self, request: Request, op: u8, header: Value, data: &[u8]) {
        let command = self.view.message(request, op, &header, data).unwrap();
        self.sender.send(&command).await.unwrap();
    }

    /// The whole of one, and whether it was pushed.
    async fn copied_picture(&mut self) -> (Vec<u8>, bool) {
        let mut png = Vec::new();
        loop {
            let chunk = |update: &Update| matches!(update, Update::Message(Reply::ClipboardImage, _));
            let Update::Message(_, chunk) = self.update(chunk).await else { unreachable!() };
            assert_eq!((chunk.op, &chunk.header["offset"]), (17, &json!(png.len())));
            png.extend(chunk.data);
            self.about_picture(Request::ClipboardImage, 2, json!({ "id": chunk.header["id"], "received": png.len() }), &[]).await;
            if chunk.header["size"] == json!(png.len()) {
                return (png, chunk.header["pushed"] == true);
            }
        }
    }

    /// Whether it went on the clipboard, or what was said.
    async fn paste_picture(&mut self, png: &[u8]) -> Result<(), String> {
        for (at, chunk) in png.chunks(64 * 1024).enumerate() {
            let header = json!({ "id": "p1", "offset": at * 64 * 1024, "size": png.len() });
            self.about_picture(Request::ClipboardImagePut, 4, header, chunk).await;
        }
        let over = |update: &Update| matches!(update, Update::Message(Reply::ClipboardImageReply, answer) if answer.op != 19);
        let Update::Message(_, answer) = self.update(over).await else { unreachable!() };
        if answer.op == 20 { Ok(()) } else { Err(answer.header["message"].as_str().unwrap().to_owned()) }
    }

    async fn ask(&mut self, op: u8, header: Value, data: &[u8]) {
        let command = self.view.message(Request::Shell, op, &header, data).unwrap();
        self.sender.send(&command).await.unwrap();
    }

    async fn shell(&mut self) -> Message {
        let Update::Message(_, message) =
            self.update(|update| matches!(update, Update::Message(Reply::Shell, _))).await
        else {
            unreachable!()
        };
        message
    }

    async fn config(&mut self, request: Request, change: &str) -> Value {
        let command = self.view.request(request, change.as_bytes()).unwrap();
        self.sender.send(&command).await.unwrap();
        let config = |update: &Update| matches!(update, Update::Message(Reply::Config, _));
        let Update::Message(_, message) = self.update(config).await else { unreachable!() };
        message.header
    }

    async fn file(&mut self, op: u8, header: Value, data: &[u8]) {
        let command = self.view.message(Request::File, op, &header, data).unwrap();
        self.sender.send(&command).await.unwrap();
    }

    async fn filed(&mut self) -> (u8, Value, Vec<u8>) {
        let Update::Message(_, message) =
            self.update(|update| matches!(update, Update::Message(Reply::File, _))).await
        else {
            unreachable!()
        };
        (message.op, message.header, message.data)
    }

    async fn numbers(&mut self, op: u8, header: Value) -> Value {
        let command = self.view.message(Request::Metrics, op, &header, &[]).unwrap();
        self.sender.send(&command).await.unwrap();
        self.next_numbers().await.1
    }

    async fn next_numbers(&mut self) -> (u8, Value) {
        let Update::Message(_, message) =
            self.update(|update| matches!(update, Update::Message(Reply::Metrics, _))).await
        else {
            unreachable!()
        };
        (message.op, serde_json::from_slice(&message.data).unwrap_or_default())
    }

    async fn output(&mut self, wanted: &str) {
        let mut seen = String::new();
        while !seen.contains(wanted) {
            let message = self.shell().await;
            assert_eq!(message.op, 18, "{message:?} after {seen}");
            seen.push_str(&String::from_utf8_lossy(&message.data));
        }
    }
}

fn now() -> i64 {
    i64::try_from(std::time::UNIX_EPOCH.elapsed().unwrap().as_secs()).unwrap()
}

/// A relay with an account, and a code to enroll with.
async fn signed_up() -> (World, Api, Identity) {
    let (world, invite) = World::start();
    let api = Api::new(RelayAddress::parse(&world.address).unwrap(), None, None).unwrap();
    api.sign_up(Some(&invite), EMAIL, PASSWORD, None).await.unwrap();
    let Ok(LogIn::Done(me)) = api.log_in(EMAIL, PASSWORD).await else { panic!("sign-in failed") };
    let me = me.identity;

    // The owner's half of enrolling, as the dashboard does it.
    let (code, list) = (Code::parse(CODE), fleets::own(&api, &me, EMAIL, now()).await.unwrap());
    let _: Value = fleets::register(&api, &list, &list.fleet.id, &code).await.unwrap();
    (world, api, me)
}

/// The owner puts the machine that used the code in their fleet.
async fn add(api: &Api, me: &Identity) {
    let machine = machine(api).await;
    let mut list = fleets::own(api, me, EMAIL, now()).await.unwrap();
    let into = list.fleet.id.clone();
    fleets::add_machine(api, me, &mut list, now(), &machine, &Code::parse(CODE), &into).await.unwrap();
}

/// The account's only one.
async fn machine(api: &Api) -> Machine {
    let (_, mut receiver) = socket::connect(api).await.unwrap();
    event(&mut receiver, |event| match event {
        Event::Snapshot { mut machines, .. } => machines.pop(),
        _ => None,
    })
    .await
}

/// A relay with an account that has this computer, which is running.
async fn enrolled(desktop: Option<PathBuf>) -> (World, Api, Identity) {
    enrolled_with(desktop, None).await
}

async fn enrolled_with(desktop: Option<PathBuf>, sound: Option<PathBuf>) -> (World, Api, Identity) {
    let (mut world, api, me) = signed_up().await;
    (world.desktop, world.sound) = (desktop, sound);
    let enroll = |code: &str| {
        let relay = world.address.clone();
        world.agent(&["enroll", "--relay", &relay, "--code", code, "--shell", "on", "--files", "on"]).output().unwrap()
    };
    let wrong = enroll("not-the-code");
    assert!(!wrong.status.success() && String::from_utf8_lossy(&wrong.stderr).contains("refused the code"));
    // Typed by hand: in lower case, in groups, with an O for the zero.
    let enrolled = enroll("o1234-56789-abcde-fghjk-mnpqr");
    assert!(enrolled.status.success(), "{}", String::from_utf8_lossy(&enrolled.stderr));
    // Not the real user's downloads.
    let config = world.folder.join("agent/config.toml");
    let written = std::fs::read_to_string(&config).unwrap();
    let drop = format!("drop_dir = \"{}\"", world.folder.join("drop").display());
    assert!(written.contains("drop_dir = \"\""));
    std::fs::write(&config, written.replace("drop_dir = \"\"", &drop)).unwrap();
    let shown = world.agent(&["fingerprint"]).output().unwrap();
    assert!(String::from_utf8_lossy(&enrolled.stdout).contains(String::from_utf8_lossy(&shown.stdout).trim()));
    world.run_agent();
    add(&api, &me).await;
    (world, api, me)
}

/// The programs on that desktop that copy and paste.
struct Programs(PathBuf);

impl Programs {
    fn start(&self, name: &str, kind: &str) -> Process {
        let mut program = Process::new(name);
        program.env("XDG_RUNTIME_DIR", self.0.parent().unwrap()).env("WAYLAND_DISPLAY", self.0.file_name().unwrap());
        program.args(["--type", kind]).stderr(Stdio::null());
        program
    }

    /// It stays, to be asked for it.
    fn copy(&self, kind: &str, data: &[u8]) {
        let mut program = self.start("wl-copy", kind).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().expect("wl-clipboard is installed");
        program.stdin.take().unwrap().write_all(data).unwrap();
        assert!(program.wait().unwrap().success());
    }

    fn paste(&self, kind: &str) -> Vec<u8> {
        self.start("wl-paste", kind).arg("--no-newline").output().expect("wl-clipboard is installed").stdout
    }

    async fn pastes(&self, kind: &str, wanted: &[u8]) {
        soon(async {
            while self.paste(kind) != wanted {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;
    }
}

/// The left side of it.
struct Decoder(*mut opusic_sys::OpusDecoder);

// SAFETY: it's only used by whoever has it.
unsafe impl Send for Decoder {}

impl Decoder {
    fn new() -> Self {
        let mut error = 0;
        // SAFETY: it only writes the error, which is checked.
        let decoder = Self(unsafe { opusic_sys::opus_decoder_create(48_000, 2, &raw mut error) });
        assert_eq!(error, 0);
        decoder
    }

    fn decode(&mut self, packet: &[u8]) -> Vec<f32> {
        let (mut samples, length) = (vec![0.0; 960 * 2], i32::try_from(packet.len()).unwrap());
        // SAFETY: both lengths are true.
        let decoded = unsafe { opusic_sys::opus_decode_float(self.0, packet.as_ptr(), length, samples.as_mut_ptr(), 960, 0) };
        assert_eq!(decoded, 960);
        samples.into_iter().step_by(2).collect()
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: made by opus_decoder_create, and not used after this.
        unsafe { opusic_sys::opus_decoder_destroy(self.0) }
    }
}

/// An output made for the test, with a tone played on it.
struct Speakers {
    server: PathBuf,
    name: String,
    module: String,
    playing: Option<Child>,
}

fn pactl(server: &PathBuf, arguments: &[&str]) -> String {
    let said = Process::new("pactl").env("PULSE_SERVER", server).args(arguments).output().expect("pactl is installed");
    assert!(said.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&said.stderr));
    String::from_utf8(said.stdout).unwrap().trim().to_owned()
}

impl Speakers {
    fn new(server: &PathBuf, name: &str, hertz: u32) -> Self {
        let about = [format!("sink_name={name}"), format!("sink_properties=device.description={name}-speakers")];
        let module = pactl(server, &["load-module", "module-null-sink", &about[0], &about[1]]);
        let mut speakers = Self { server: server.clone(), name: name.to_owned(), module, playing: None };
        speakers.play(hertz);
        speakers
    }

    fn play(&mut self, hertz: u32) {
        let tone = format!("sine={hertz}:duration=90");
        let mut playing = Process::new("ffmpeg");
        playing.env("PULSE_SERVER", &self.server).args(["-loglevel", "error", "-re", "-f", "lavfi", "-i", &tone]);
        playing.args(["-ac", "2", "-f", "pulse", "-device", &self.name, "tone"]).stdin(Stdio::null());
        self.playing = Some(playing.spawn().expect("ffmpeg is installed"));
    }

    fn stop(&mut self) {
        if let Some(mut playing) = self.playing.take() {
            let _ = playing.kill();
            let _ = playing.wait();
        }
    }
}

impl Drop for Speakers {
    fn drop(&mut self) {
        self.stop();
        pactl(&self.server, &["unload-module", &self.module]);
    }
}

/// As much of a PNG as is looked at on its way.
fn png(length: usize) -> Vec<u8> {
    let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\x02\x80\0\0\x01\xe0".to_vec();
    png.extend((png.len()..length).map(|at| (at % 251) as u8));
    png
}

/// The same file on every computer, and twice on one of them.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a built relay in HAWK_RELAY_BIN"]
async fn computers_add_themselves_with_one_file() {
    let (world, api, me) = signed_up().await;
    let mut list = fleets::own(&api, &me, EMAIL, now()).await.unwrap();
    let (into, until) = (list.fleet.id.clone(), now() + 3600);
    let terms = fleets::KeyTerms { name: "Desks".into(), into, machines: 3, until };
    let (key, _) = fleets::add_key(&api, &me, &mut list, now(), &terms).await.unwrap();
    let settings = [("remote.loosen", "auto"), ("files.enabled", "true")].map(|(key, value)| (key.into(), value.into()));
    let file = world.folder.join("hawk-setup.json");
    let contents = Contents::new(world.address.clone(), None, key.to_string(), until, settings.into());
    std::fs::write(&file, contents.text()).unwrap();
    let desk = |number: u32| {
        let folder = world.folder.join(format!("desk-{number}"));
        let mut agent = Process::new(env!("CARGO_BIN_EXE_hawk-agent"));
        agent.args(["enroll", "--shell", "on", "--setup-file"]).arg(&file).arg("--state").arg(&folder);
        (agent, folder)
    };
    let done = |agent: std::process::Output| {
        assert!(agent.status.success(), "{}", String::from_utf8_lossy(&agent.stderr));
        String::from_utf8(agent.stdout).unwrap()
    };
    let started: Vec<_> = (1..3).map(|number| desk(number).0.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap()).collect();
    for agent in started {
        assert!(done(agent.wait_with_output().unwrap()).contains("Enrolled."));
    }
    let config = std::fs::read_to_string(desk(1).1.join("config.toml")).unwrap();
    assert!(config.contains("loosen = \"auto\"") && config.contains("[[shell]]\nenabled = true"), "{config}");

    assert!(done(desk(1).0.output().unwrap()).contains("in that fleet already"));
    // What it's for fills in what isn't said, on one that was set up before.
    let (mut agent, folder) = (Process::new(env!("CARGO_BIN_EXE_hawk-agent")), desk(1).1);
    agent.args(["enroll", "--profile", "server", "--files", "off", "--state"]).arg(&folder);
    assert!(done(agent.output().unwrap()).contains("Terminals as System: on."));
    let config = std::fs::read_to_string(folder.join("config.toml")).unwrap();
    assert!(config.contains("loosen = \"wait\"") && config.contains("system = true"), "{config}");
    assert!(config.split("[[files]]").nth(1).unwrap().trim_start().starts_with("enabled = false"), "{config}");
    list = fleets::read(&api, &list.fleet.id, None, 0).await.unwrap();
    assert_eq!((list.fleet.machines.len(), list.fleet.keys.values().next().unwrap().used), (2, 2));
    // Somebody removed them, and one is set up again: that's the last.
    for id in list.fleet.machines.clone().keys() {
        fleets::change(&api, &me, &mut list, now(), "remove-machine", &[("id", id)]).await.unwrap();
    }
    assert!(done(desk(2).0.output().unwrap()).contains("Enrolled."));
    let more = desk(1).0.output().unwrap();
    assert!(!more.status.success() && String::from_utf8_lossy(&more.stderr).contains("as many machines as it's for"));
    assert!(done(desk(2).0.output().unwrap()).contains("in that fleet already"));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a built relay in HAWK_RELAY_BIN"]
async fn a_screen_through_a_real_relay() {
    let Some(desktop) = std::env::var_os("HAWK_TEST_DESKTOP").map(PathBuf::from) else {
        return eprintln!("skipped: HAWK_TEST_DESKTOP names no desktop to show");
    };
    let (world, api, me) = enrolled(Some(desktop)).await;
    let mut viewer = Viewer::connect(&api, &me).await;
    let displays = |update: &Update| matches!(update, Update::Displays { .. });
    let Update::Displays { displays: all, current } = viewer.update(displays).await else { unreachable!() };
    assert!(all.iter().any(|display| display.id == current && display.primary));
    // Four seconds between keyframes, and this starts with one.
    let first = viewer.picture().await;
    assert!(first.keyframe && first.data.starts_with(&[0, 0, 0, 1]));
    // A still screen goes on.
    for _ in 0..5 {
        let next = viewer.picture().await;
        assert!(!next.keyframe && next.timestamp > first.timestamp);
    }

    let low = viewer.view.request(Request::Quality, b"low").unwrap();
    viewer.sender.send(&low).await.unwrap();
    let lowered = |update: &Update| matches!(update, Update::Quality { preset, fps: 30, .. } if preset == "low");
    viewer.update(lowered).await;
    if let Some(other) = all.iter().find(|display| display.id != current) {
        let choice = viewer.view.select_display(&other.id).unwrap();
        viewer.sender.send(&choice).await.unwrap();
        let shown = |update: &Update| matches!(update, Update::Displays { current, .. } if *current == other.id);
        viewer.update(shown).await;
        while !viewer.picture().await.keyframe {}
    }

    // A process of this test's own is ended from the list.
    let mut child = Process::new("sleep").arg("60").spawn().unwrap();
    let listed = viewer.numbers(4, json!({})).await;
    let listed = listed["processes"].as_array().unwrap().iter().find(|process| process["pid"] == child.id()).unwrap();
    let target = json!({ "pid": child.id(), "started": listed["started"] }).to_string();
    let command = viewer.view.request(Request::EndProcess, target.as_bytes()).unwrap();
    viewer.sender.send(&command).await.unwrap();
    assert!(!tokio::task::spawn_blocking(move || child.wait().unwrap()).await.unwrap().success());

    // Someone else comes, and starts with a whole picture too.
    let mut second = Viewer::connect(&api, &me).await;
    assert!(second.picture().await.keyframe);
    drop(second);
    // The key changed as they left; this viewer was told.
    let told = viewer.picture().await.timestamp;
    while viewer.picture().await.timestamp < told + 1_000_000 {}

    // Back to one display, at once, whichever was chosen.
    let file = world.folder.join("agent/config.toml");
    let written = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, written + "\n[[locked]]\nkeys = []\n").unwrap();
    let shown = viewer.config(Request::ConfigGet, "").await;
    let changes = json!({ "displays.shareable": "primary", "stream.quality": "high" });
    let change = json!({ "version": shown["version"], "changes": changes }).to_string();
    assert_eq!(viewer.config(Request::ConfigSet, &change).await["saved"], true);
    if all.len() > 1 {
        let only = |update: &Update| matches!(update, Update::Displays { displays, .. } if displays.len() == 1);
        let Update::Displays { displays, current } = viewer.update(only).await else { unreachable!() };
        assert!(displays[0].primary && displays[0].id == current);
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a built relay in HAWK_RELAY_BIN"]
async fn the_clipboard_through_a_real_relay() {
    let Some(desktop) = std::env::var_os("HAWK_TEST_DESKTOP").map(PathBuf::from) else {
        return eprintln!("skipped: HAWK_TEST_DESKTOP names no desktop to show");
    };
    let text = "text/plain;charset=utf-8";
    let programs = Programs(desktop.clone());
    programs.copy(text, b"from before");
    let (world, api, me) = enrolled(Some(desktop)).await;
    let (mut viewer, _, answer) = Viewer::meet(&api, &me).await;
    assert!(answer.clipboard == ClipboardAccess::Pull && answer.clipboard_images);
    viewer.about_picture(Request::ClipboardImage, 1, json!({}), &[]).await;
    viewer.picture().await;

    viewer.read_clipboard().await;
    assert_eq!(viewer.copied().await, ("from before".into(), false));
    viewer.paste("h\u{e9} \u{1f985}\r\nthere").await;
    programs.pastes(text, "h\u{e9} \u{1f985}\nthere".as_bytes()).await;
    // Its own is there to be read as well.
    viewer.read_clipboard().await;
    assert_eq!(viewer.copied().await, ("h\u{e9} \u{1f985}\nthere".into(), false));
    programs.copy(text, b"from here");
    viewer.read_clipboard().await;
    assert_eq!(viewer.copied().await, ("from here".into(), false));

    let (small, large) = (png(500), png(600_000));
    programs.copy("image/png", &large);
    viewer.read_clipboard().await;
    assert!(viewer.copied_picture().await == (large.clone(), false));
    assert_eq!(viewer.paste_picture(&small).await, Ok(()));
    programs.pastes("image/png", &small).await;
    assert_eq!(viewer.paste_picture(&large).await, Ok(()));
    programs.pastes("image/png", &large).await;
    assert!(viewer.paste_picture(b"GIF89a").await.unwrap_err().contains("isn't a PNG"));
    programs.copy("application/x-else", b"something else");
    // The relay passes on a few of these in a row, and then no more for a moment.
    tokio::time::sleep(Duration::from_secs(1)).await;
    viewer.read_clipboard().await;
    assert_eq!(viewer.copied().await, (String::new(), false));

    // Every copy, once its config says so; but not what was pasted here, or
    // was there before.
    let shown = viewer.config(Request::ConfigGet, "").await;
    let change = json!({ "version": shown["version"], "changes": { "clipboard.mode": "sync" } }).to_string();
    assert_eq!(viewer.config(Request::ConfigSet, &change).await["saved"], true);
    drop(viewer);
    let (mut viewer, answer) = soon(async {
        loop {
            let (viewer, _, answer) = Viewer::meet(&api, &me).await;
            if answer.clipboard == ClipboardAccess::Sync {
                return (viewer, answer);
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    assert!(answer.clipboard_images);
    viewer.about_picture(Request::ClipboardImage, 1, json!({}), &[]).await;
    viewer.picture().await;
    viewer.paste("from afar").await;
    programs.pastes(text, b"from afar").await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    programs.copy(text, b"copied here");
    assert_eq!(viewer.copied().await, ("copied here".into(), true));
    programs.copy("image/png", &large);
    assert!(viewer.copied_picture().await == (large, true));

    // What was pasted stays after everyone left, until something else is copied.
    viewer.paste("left behind").await;
    programs.pastes(text, b"left behind").await;
    drop(viewer);
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(programs.paste(text), b"left behind");
    programs.copy(text, b"the last");
    assert_eq!(programs.paste(text), b"the last");
    drop(world);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a built relay in HAWK_RELAY_BIN"]
async fn the_sound_through_a_real_relay() {
    let from = |name: &str| std::env::var_os(name).map(PathBuf::from);
    let (Some(desktop), Some(server)) = (from("HAWK_TEST_DESKTOP"), from("HAWK_TEST_SOUND")) else {
        return eprintln!("skipped: HAWK_TEST_DESKTOP and HAWK_TEST_SOUND name nothing to watch and hear");
    };
    let mut desk = Speakers::new(&server, "hawk-desk", 440);
    let mut phones = Speakers::new(&server, "hawk-phones", 1000);
    pactl(&server, &["set-default-sink", "hawk-desk"]);
    let (_world, api, me) = enrolled_with(Some(desktop), Some(server.clone())).await;
    let mut viewer = Viewer::connect(&api, &me).await;
    viewer.comes_to_hear(Some(440)).await;

    let list = viewer.view.request(Request::AudioDevices, &[]).unwrap();
    viewer.sender.send(&list).await.unwrap();
    let outputs = viewer.outputs().await;
    assert!(outputs["sound"] == true && outputs["selected"] == "", "{outputs}");
    let named = |outputs: &Value, id: &str| outputs["devices"].as_array().unwrap().iter().find(|output| output["id"] == id).cloned();
    let expected = json!({ "id": "hawk-desk", "name": "hawk-desk-speakers", "default": true });
    assert_eq!(named(&outputs, "hawk-desk"), Some(expected), "{outputs}");

    // Another one, for everyone; one that isn't there changes nothing.
    for (id, now) in [("hawk-phones", "hawk-phones"), ("gone", "hawk-phones"), ("", "")] {
        let choice = viewer.view.request(Request::AudioSelect, id.as_bytes()).unwrap();
        viewer.sender.send(&choice).await.unwrap();
        assert_eq!(viewer.outputs().await["selected"], now);
        viewer.comes_to_hear(Some(if now.is_empty() { 440 } else { 1000 })).await;
    }

    // The default is followed, also when it goes away; silence isn't sent.
    // PipeWire would move the tone there too.
    desk.stop();
    pactl(&server, &["set-default-sink", "hawk-phones"]);
    viewer.comes_to_hear(Some(1000)).await;
    phones.stop();
    viewer.comes_to_hear(None).await;
    drop(phones);
    desk.play(440);
    viewer.comes_to_hear(Some(440)).await;

    for on in [false, true] {
        let shown = viewer.config(Request::ConfigGet, "").await;
        let change = json!({ "version": shown["version"], "changes": { "audio.enabled": on } }).to_string();
        assert_eq!(viewer.config(Request::ConfigSet, &change).await["saved"], true);
        assert_eq!(viewer.outputs().await["sound"], on);
        viewer.comes_to_hear(on.then_some(440)).await;
    }
    drop(desk);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a built relay in HAWK_RELAY_BIN"]
async fn the_numbers_through_a_real_relay() {
    let (_world, api, me) = enrolled(None).await;
    let mut viewer = Viewer::connect(&api, &me).await;
    let info = viewer.numbers(1, json!({})).await;
    assert!(info["memory"].as_u64().unwrap() > 0 && info["ranges"].as_array().unwrap().contains(&json!("7d")));
    // Every second, for as long as they're wanted.
    let mut times = Vec::new();
    while times.len() < 3 {
        let (op, sample) = viewer.next_numbers().await;
        assert!(op == 18 && sample["mem_used"].as_u64().unwrap() > 0, "{sample}");
        times.push(sample["t"].as_i64().unwrap());
    }
    assert!(times.is_sorted() && times[2] - times[1] > 500, "{times:?}");
    let command = viewer.view.message(Request::Metrics, 2, &json!({}), &[]).unwrap();
    viewer.sender.send(&command).await.unwrap();
    let history = loop {
        let found = viewer.numbers(3, json!({ "range": "5m" })).await;
        if found["range"] == "5m" {
            break found;
        }
    };
    assert!(history["t"].as_array().unwrap().len() >= 2 && history["cpu"].is_array(), "{history}");
    let listed = viewer.numbers(4, json!({})).await;
    let agent = |process: &&Value| process["name"] == "hawk-agent";
    assert!(listed["processes"].as_array().unwrap().iter().find(agent).unwrap()["memory"].as_u64().unwrap() > 0);
    assert_eq!(info["inventory"], true);
    let inside = viewer.numbers(7, json!({})).await;
    assert!(inside["memory"] == info["memory"] && inside["programs"].is_array(), "{}", inside["os"]);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a built relay in HAWK_RELAY_BIN"]
async fn its_config_through_a_real_relay() {
    let (mut world, api, me) = enrolled(None).await;
    // Someone at the machine turns the shells off, and the agent starts over.
    let file = world.folder.join("agent/config.toml");
    let written = std::fs::read_to_string(&file).unwrap();
    assert!(written.contains("enabled = true"), "{written}");
    std::fs::write(&file, written.replace("enabled = true", "enabled = false")).unwrap();
    let agent = world.agent.as_mut().unwrap();
    agent.kill().unwrap();
    agent.wait().unwrap();
    // Until the relay has noticed.
    tokio::time::sleep(Duration::from_secs(1)).await;
    world.run_agent();

    let (mut viewer, machine, answer) = Viewer::meet(&api, &me).await;
    assert!(!answer.shell && answer.analytics && machine.scripts.is_empty());
    let shown = viewer.config(Request::ConfigGet, "").await;
    assert_eq!((&shown["writable"], &shown["error"]), (&json!(true), &json!("")));
    let setting = |shown: &Value, key: &str| {
        shown["settings"].as_array().unwrap().iter().find(|setting| setting["key"] == key).unwrap().clone()
    };
    let shell = setting(&shown, "shell.enabled");
    assert_eq!((&shell["value"], &shell["refused"]), (&json!(false), &json!([true])));

    let change = |changes: Value| json!({ "version": shown["version"], "changes": changes }).to_string();
    let refused = viewer.config(Request::ConfigSet, &change(json!({ "shell.enabled": true }))).await;
    assert!(refused["error"].as_str().unwrap().contains("at the machine") && refused["saved"] == false, "{refused}");
    let saved = viewer.config(Request::ConfigSet, &change(json!({ "metrics.history_days": 14 }))).await;
    assert_eq!((&saved["saved"], &setting(&saved, "metrics.history_days")["value"]), (&json!(true), &json!(14)));
    let written = std::fs::read_to_string(&file).unwrap();
    assert!(written.contains("history_days = 14") && written.contains("enabled = false"), "{written}");
}

/// The owner's change, once the machine has made a new connection because of it.
async fn told(api: &Api, me: &Identity, viewer: Viewer, settings: &str) -> (Viewer, Machine, Answer) {
    let mut list = fleets::own(api, me, EMAIL, now()).await.unwrap();
    let id = list.fleet.id.clone();
    let mut receiver = viewer.receiver;
    fleets::change(api, me, &mut list, now(), "settings", &[("id", &id), ("settings", settings)]).await.unwrap();
    event(&mut receiver, |event| matches!(event, Event::MachineUpdated { machine } if !machine.online).then_some(())).await;
    Viewer::meet(api, me).await
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a built relay in HAWK_RELAY_BIN"]
async fn a_fleets_settings_through_a_real_relay() {
    let (mut world, api, me) = enrolled(None).await;
    let file = world.folder.join("agent/config.toml");
    let written = std::fs::read_to_string(&file).unwrap();
    assert!(written.contains("loosen = \"machine\""));
    std::fs::write(&file, written.replace("loosen = \"machine\"", "loosen = \"auto\"")).unwrap();
    let agent = world.agent.as_mut().unwrap();
    agent.kill().unwrap();
    agent.wait().unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    world.run_agent();
    let viewer = Viewer::connect(&api, &me).await;

    // All off, without anyone going there or starting anything over.
    let off = "shell.enabled=false,scripts.enabled=false,files.enabled=false,metrics.enabled=false";
    let (viewer, machine, answer) = told(&api, &me, viewer, off).await;
    assert!(!answer.shell && !answer.files && !answer.analytics && machine.scripts.is_empty());
    assert!(world.agent.as_mut().unwrap().try_wait().unwrap().is_none(), "it's still the same one");

    // And on.
    let on = "+shell.enabled=true,stream.quality=low";
    let (mut viewer, machine, answer) = told(&api, &me, viewer, on).await;
    assert!(answer.shell && answer.files && answer.analytics && machine.scripts == ["shell"]);
    viewer.ask(1, json!({ "id": "a", "cols": 80, "rows": 24, "keep": true }), &[]).await;
    assert_eq!(viewer.shell().await.op, 17);
    let shown = viewer.config(Request::ConfigGet, "").await;
    let setting = |shown: &Value, key: &str| {
        shown["settings"].as_array().unwrap().iter().find(|setting| setting["key"] == key).unwrap().clone()
    };
    let quality = setting(&shown, "stream.quality");
    assert_eq!((&quality["value"], quality["fleet"].is_string()), (&json!("low"), true), "{quality}");

    // Someone at the machine reads the same, and who says so.
    let status = world.agent(&["status"]).stdout(Stdio::piped()).output().unwrap();
    let status = String::from_utf8(status.stdout).unwrap();
    assert!(status.contains("Terminals and scripts: On (set by ") && status.contains("Files: On\n"), "{status}");

    // Something else about them leaves an open shell alone.
    let (mut viewer, _, _) = told(&api, &me, viewer, &format!("{on},files.enabled=false")).await;
    viewer.ask(7, json!({ "id": "a" }), &[]).await;
    assert_eq!(viewer.shell().await.op, 22, "it's still there");

    // The config from afar does the same, both ways while the machine lets it.
    let change = |shown: &Value, changes: Value| json!({ "version": shown["version"], "changes": changes }).to_string();
    let saved = viewer.config(Request::ConfigSet, &change(&shown, json!({ "remote.loosen": "machine" }))).await;
    assert_eq!((&saved["saved"], &setting(&saved, "remote.loosen")["refused"]), (&json!(true), &json!(["auto", "wait"])));
    let (_, _, answer) = told(&api, &me, viewer, "shell.enabled=false").await;
    assert!(!answer.shell && answer.files);
}

/// What lets people do more, on a machine that wants to see it accepted or wait.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a built relay in HAWK_RELAY_BIN"]
async fn what_is_new_waits_through_a_real_relay() {
    let (mut world, api, me) = enrolled(None).await;
    let (address, heard) = ntfy();
    let way = json!({ "kind": "ntfy", "name": "Phone", "address": address });
    let _: Value = api.post("/api/alert-ways", &way).await.unwrap();
    let file = world.folder.join("agent/config.toml");
    let mut written = std::fs::read_to_string(&file).unwrap();
    let changes =
        [("\nenabled = true", "\nenabled = false"), ("\nloosen = \"machine\"", "\nloosen = \"wait\""), ("\naccess = \"auto\"", "\naccess = \"accept\"")];
    for (from, to) in changes {
        assert!(written.contains(from), "{from}");
        written = written.replace(from, to);
    }
    std::fs::write(&file, written).unwrap();
    let agent = world.agent.as_mut().unwrap();
    agent.kill().unwrap();
    agent.wait().unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    world.run_agent();
    let (mut viewer, _, answer) = Viewer::meet(&api, &me).await;
    assert!(!answer.shell);

    let mut list = fleets::own(&api, &me, EMAIL, now()).await.unwrap();
    let (id, before) = (list.fleet.id.clone(), now());
    fleets::change(&api, &me, &mut list, now(), "settings", &[("id", &id), ("settings", "+shell.enabled=true")]).await.unwrap();
    let is_waiting = |event| matches!(event, Event::MachineUpdated { ref machine } if !machine.waiting.is_empty()).then_some(event);
    let Event::MachineUpdated { machine } = event(&mut viewer.receiver, is_waiting).await else { unreachable!() };
    let [ref waiting] = machine.waiting[..] else { panic!("{:?}", machine.waiting) };
    assert_eq!((waiting.by.as_str(), waiting.settings.as_str(), waiting.people.len()), (EMAIL, "+shell.enabled=true", 0));
    assert!(waiting.until.is_some_and(|until| (before + 86_400..before + 86_500).contains(&until)));
    let said = tokio::task::spawn_blocking(move || heard.recv_timeout(Duration::from_secs(10)).unwrap()).await.unwrap();
    assert!(said.contains(&format!("{EMAIL} turned on terminals for 1 machine")), "{said}");
    let shown = viewer.config(Request::ConfigGet, "").await;
    let shell = shown["settings"].as_array().unwrap().iter().find(|setting| setting["key"] == "shell.enabled").unwrap();
    assert_eq!((&shell["value"], &shell["fleet"]), (&json!(false), &Value::Null));

    // Someone at the machine looks, and says it's fine.
    let looked = world.agent(&["waiting"]).stdout(Stdio::piped()).output().unwrap();
    let looked = String::from_utf8(looked.stdout).unwrap();
    assert!(looked.contains("shell.enabled=true") && looked.contains("It counts in 2"), "{looked}");
    assert!(world.agent(&["waiting", "--accept"]).status().unwrap().success());
    event(&mut viewer.receiver, |event| matches!(event, Event::MachineUpdated { machine } if !machine.online).then_some(())).await;
    let (_, machine, answer) = Viewer::meet(&api, &me).await;
    assert!(answer.shell && machine.waiting.is_empty());
}

/// Somewhere to be told, on this computer: the body of every call to it.
fn ntfy() -> (String, std::sync::mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}/topic", listener.local_addr().unwrap());
    let (told, heard) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for socket in listener.incoming() {
            let mut reader = BufReader::new(socket.unwrap());
            let head: Vec<String> = reader.by_ref().lines().map_while(Result::ok).take_while(|line| !line.is_empty()).collect();
            let length = head.iter().find_map(|line| line.to_lowercase().strip_prefix("content-length: ")?.parse().ok());
            let mut body = vec![0; length.unwrap()];
            reader.read_exact(&mut body).unwrap();
            reader.into_inner().write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").unwrap();
            if told.send(String::from_utf8(body).unwrap()).is_err() {
                return;
            }
        }
    });
    (address, heard)
}

/// With nobody connected, which is what they're for.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a built relay in HAWK_RELAY_BIN"]
async fn an_alert_reaches_its_owner() {
    let (_world, api, me) = enrolled(None).await;
    let (address, heard) = ntfy();
    let mut ways = Vec::new();
    for name in ["Phone", "Office"] {
        let way = json!({ "kind": "ntfy", "name": name, "address": address });
        let added: Value = api.post("/api/alert-ways", &way).await.unwrap();
        ways.push(added["id"].as_str().unwrap().to_owned());
    }
    let hear = || heard.recv_timeout(Duration::from_secs(20)).unwrap();
    api.submit(Method::POST, &format!("/api/alert-ways/{}/test", ways[0]), &json!({})).await.unwrap();
    assert!(hear().starts_with("This is a test"));

    let mut viewer = Viewer::connect(&api, &me).await;
    let before = viewer.numbers(5, json!({})).await;
    assert_eq!((&before["rules"]["memory"]["enabled"], &before["log"]), (&json!(false), &json!([])));
    let mut rules = before["rules"].clone();
    rules["memory"] = json!({ "enabled": true, "limit": 1, "seconds": 0, "tell": ways });
    rules["discreet"] = json!([ways[1]]);
    let set = viewer.numbers(6, json!({ "rules": rules })).await;
    assert_eq!(set["rules"]["memory"]["tell"], json!(ways));
    drop(viewer);

    let mut told = [hear(), hear()];
    told.sort_by_key(|text| text.ends_with("needs attention"));
    assert!(told[0].to_lowercase().contains("memory") && told[0].contains('%'), "{told:?}");
    assert!(told[1].ends_with(" needs attention"), "{told:?}");

    let mut viewer = Viewer::connect(&api, &me).await;
    let after = viewer.numbers(5, json!({})).await;
    assert_eq!(after["active"], json!(["memory"]));
    assert_eq!(after["log"].as_array().unwrap().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a built relay in HAWK_RELAY_BIN"]
async fn files_through_a_real_relay() {
    const PIECE: usize = 64 * 1024;
    let (world, api, me) = enrolled(None).await;
    let contents: Vec<u8> = (0..20 * PIECE + 9).map(|at| u8::try_from(at % 249).unwrap()).collect();
    let hash = to_base64(&sha256(&contents));
    let offer = json!({ "id": "a", "name": "a film.mkv", "size": contents.len(), "sha256": hash });
    let mut viewer = Viewer::connect(&api, &me).await;
    viewer.file(2, offer.clone(), &[]).await;
    assert_eq!(viewer.filed().await, (18, json!({ "id": "a", "offset": 0 }), vec![]));
    viewer.file(3, json!({ "id": "a", "offset": 0 }), &contents[..PIECE]).await;
    assert_eq!(viewer.filed().await.1["received"], PIECE);

    // The viewer is cut off, comes back, and goes on from there.
    drop(viewer);
    let mut viewer = Viewer::connect(&api, &me).await;
    let mut offset = loop {
        viewer.file(2, offer.clone(), &[]).await;
        match viewer.filed().await {
            (18, accepted, _) => break usize::try_from(accepted["offset"].as_u64().unwrap()).unwrap(),
            // The machine hasn't heard yet that the last one is gone.
            _ => tokio::time::sleep(Duration::from_millis(100)).await,
        }
    };
    assert_eq!(offset, PIECE);
    while offset < contents.len() {
        let piece = &contents[offset..contents.len().min(offset + PIECE)];
        viewer.file(3, json!({ "id": "a", "offset": offset }), piece).await;
        offset += piece.len();
        assert_eq!(viewer.filed().await.1["received"], offset);
    }
    assert_eq!(viewer.filed().await, (20, json!({ "id": "a", "name": "a film.mkv" }), vec![]));
    assert_eq!(std::fs::read(world.folder.join("drop/a film.mkv")).unwrap(), contents);

    viewer.file(1, json!({}), &[]).await;
    let (op, listing, _) = viewer.filed().await;
    assert_eq!((op, &listing["files"][0]["name"], &listing["files"][0]["size"]), (17, &json!("a film.mkv"), &json!(contents.len())));
    viewer.file(4, json!({ "id": "b", "name": "a film.mkv", "offset": 0 }), &[]).await;
    assert_eq!(viewer.filed().await, (21, json!({ "id": "b", "size": contents.len(), "sha256": hash }), vec![]));
    let mut got = Vec::new();
    while got.len() < contents.len() {
        let (op, header, data) = viewer.filed().await;
        assert_eq!((op, &header["offset"]), (22, &json!(got.len())));
        got.extend(data);
        viewer.file(5, json!({ "id": "b", "received": got.len() }), &[]).await;
    }
    assert!(got == contents);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a built relay in HAWK_RELAY_BIN"]
async fn a_shell_through_a_real_relay() {
    let (_world, api, me) = enrolled(None).await;
    let mut viewer = Viewer::connect(&api, &me).await;
    // Not by an agent that somebody runs: it'd be their own computer.
    assert!(!viewer.has_power);
    viewer.ask(1, json!({ "id": "a", "cols": 80, "rows": 24, "keep": true }), &[]).await;
    assert_eq!(viewer.shell().await.op, 17);
    viewer.ask(2, json!({ "id": "a" }), b"echo it-w$((1))rks\n").await;
    viewer.output("it-w1rks").await;

    // The viewer drops, and the shell is there when they're back.
    drop(viewer);
    let mut viewer = Viewer::connect(&api, &me).await;
    viewer.ask(6, json!({ "id": "list" }), &[]).await;
    let listed: Value = serde_json::from_slice(&viewer.shell().await.data).unwrap();
    assert_eq!(listed["running"][0]["id"], "a");
    viewer.ask(7, json!({ "id": "a" }), &[]).await;
    assert_eq!(viewer.shell().await.op, 22);
    viewer.output("it-w1rks").await;
    viewer.ask(2, json!({ "id": "a" }), b"exit 3\n").await;
    loop {
        let message = viewer.shell().await;
        if message.op == 19 {
            assert_eq!(message.header["code"], 3);
            break;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a built relay in HAWK_RELAY_BIN"]
async fn a_script_through_a_real_relay() {
    let (_world, api, me) = enrolled(None).await;
    let mut viewer = Viewer::connect(&api, &me).await;
    // In two parts, as a long one comes.
    let (start, rest) = ("echo it-w$((1))rks; ", "sleep 1; echo and-goes-$((1))n; exit 3");
    let header = json!({
        "id": "s1", "name": "Try", "language": "shell", "minutes": 1, "length": start.len() + rest.len(),
        "copy": Handed::new(&me, &viewer.machine),
    });
    viewer.ask(32, header, start.as_bytes()).await;
    viewer.ask(33, json!({ "id": "s1", "offset": start.len() }), rest.as_bytes()).await;
    assert_eq!(viewer.shell().await.header["state"], "waiting");
    assert_eq!(viewer.shell().await.header["state"], "running");
    let output = viewer.shell().await;
    assert_eq!((output.op, output.data.as_slice()), (49, b"it-w1rks\n".as_slice()));

    // The viewer drops. The script goes on, and what it said is still there.
    drop(viewer);
    let mut viewer = Viewer::connect(&api, &me).await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    viewer.ask(37, json!({ "id": "runs" }), &[]).await;
    let listed: Value = serde_json::from_slice(&viewer.shell().await.data).unwrap();
    assert_eq!((&listed[0]["id"], &listed[0]["state"], &listed[0]["code"]), (&json!("s1"), &json!("done"), &json!(3)));
    viewer.ask(34, json!({ "id": "s1" }), &[]).await;
    assert_eq!(viewer.shell().await.header["mine"], true);
    assert_eq!(viewer.shell().await.data, b"it-w1rks\nand-goes-1n\n");

    // The relay has a copy, which only this account opens.
    let copies = soon(async {
        loop {
            let copies: Value = api.get("/api/account/results").await.unwrap();
            if copies != json!([]) {
                return copies;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    let copy = &copies[0];
    assert_eq!((&copy["machine"], &copy["run"]), (&json!(viewer.machine), &json!("s1")));
    let bytes = |value: &Value| from_base64(value.as_str().unwrap()).unwrap();
    let key = Key::unseal(&me, &viewer.machine, &bytes(&copy["key"])).unwrap();
    let about: Value = serde_json::from_slice(&key.open("s1", Part::About, &bytes(&copy["about"])).unwrap()).unwrap();
    assert_eq!((&about["name"], &about["code"]), (&json!("Try"), &json!(3)));
    let output: Value = api.get(&format!("/api/account/results/{}/s1", viewer.machine)).await.unwrap();
    let output = key.open("s1", Part::Output, &bytes(&output["output"])).unwrap();
    assert_eq!(output, b"it-w1rks\nand-goes-1n\n");
    api.text(Method::DELETE, "/api/account/results/s1", None::<&Value>).await.unwrap();
    assert_eq!(api.get::<Value>("/api/account/results").await.unwrap(), json!([]));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a built relay in HAWK_RELAY_BIN"]
async fn a_script_waits_for_this_computer_on_a_real_relay() {
    let (mut world, api, me) = enrolled(None).await;
    let listed = async || api.get::<Value>("/api/account/waiting").await.unwrap();
    let mailbox = soon(async {
        loop {
            if let Some(mailbox) = listed().await["mailboxes"].get(0) {
                return mailbox.clone();
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    let id = mailbox["machine"].as_str().unwrap();
    let (_, mut receiver) = socket::connect(&api).await.unwrap();
    let machine: Machine = event(&mut receiver, |event| match event {
        Event::Snapshot { mut machines, .. } => machines.pop(),
        _ => None,
    })
    .await;
    let key = from_base64(machine.public_key.as_ref().unwrap()).unwrap();
    let signed: Signed = serde_json::from_value(mailbox.clone()).unwrap();
    let mailbox = Mailbox::read(id, &key, &signed).unwrap();
    assert_eq!(mailbox.scripts, ["shell"]);

    // Off.
    let mut agent = world.agent.take().unwrap();
    agent.kill().unwrap();
    agent.wait().unwrap();
    let ran = world.folder.join("ran");
    let now = i64::try_from(std::time::UNIX_EPOCH.elapsed().unwrap().as_millis()).unwrap();
    let header = Header { name: "Later".into(), language: "shell".into(), minutes: 1, account: None, copy: None };
    let leave_it = async |run: &str| {
        let script = format!("echo {run} >> '{}'; echo it-w$((1))rks", ran.display());
        let left = leave(&me, &mailbox, run, &header, script.as_bytes(), now, now / 1000 + 3600).unwrap();
        api.submit(Method::PUT, &format!("/api/machines/{id}/waiting/{run}"), &left).await
    };
    for run in ["one", "two", "three", "four", "five"] {
        leave_it(run).await.unwrap();
    }
    assert!(leave_it("six").await.unwrap_err().to_string().contains("wait for this machine already"));
    api.text(Method::DELETE, &format!("/api/machines/{id}/waiting/two"), None::<&Value>).await.unwrap();
    let waiting = listed().await["scripts"].clone();
    assert_eq!(waiting.as_array().unwrap().len(), 4);
    let text = |name: &str| waiting[3][name].as_str().unwrap();
    let known = about(&me, id, "one", text("key"), text("about")).unwrap();
    assert_eq!((&known["name"], &waiting[3]["run"]), (&json!("Later"), &json!("one")));

    // Back, and one more now that it's here.
    world.run_agent();
    let done = async |copies: usize| {
        soon(async {
            loop {
                let kept: Value = api.get("/api/account/results").await.unwrap();
                if kept.as_array().unwrap().len() == copies && listed().await["scripts"] == json!([]) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await;
    };
    done(4).await;
    assert_eq!(std::fs::read_to_string(&ran).unwrap(), "one\nthree\nfour\nfive\n");
    leave_it("six").await.unwrap();
    done(5).await;
    // The same again, as after an answer that got lost: it's known.
    leave_it("six").await.unwrap();
    done(5).await;
    assert_eq!(std::fs::read_to_string(&ran).unwrap(), "one\nthree\nfour\nfive\nsix\n");
}

/// Removes the service again, whatever happened.
struct Service;

impl Service {
    fn agent(arguments: &[&str]) -> std::process::Output {
        Process::new(env!("CARGO_BIN_EXE_hawk-agent")).args(arguments).env_remove("SUDO_USER").output().unwrap()
    }

    fn systemctl(arguments: &[&str]) {
        assert!(Process::new("systemctl").args(arguments).status().unwrap().success(), "systemctl {arguments:?}");
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        Self::agent(&["uninstall"]);
    }
}

impl Viewer {
    /// The next one about this shell or script: an ended one may still have
    /// had something to say.
    async fn about(&mut self, id: &str) -> Message {
        loop {
            let message = self.shell().await;
            if message.header["id"] == id {
                return message;
            }
        }
    }

    /// What a line typed in a new shell comes to.
    async fn typed(&mut self, id: &str, account: &str, line: &str) -> String {
        self.ask(1, json!({ "id": id, "cols": 200, "rows": 24, "account": account }), &[]).await;
        let opened = self.about(id).await;
        if opened.op != 17 {
            return opened.header["message"].as_str().unwrap().to_owned();
        }
        self.ask(2, json!({ "id": id }), format!("{line}; echo the-e$((1))nd\n").as_bytes()).await;
        let mut seen = String::new();
        while !seen.contains("the-e1nd") {
            seen.push_str(&String::from_utf8_lossy(&self.about(id).await.data));
        }
        self.ask(5, json!({ "id": id }), &[]).await;
        seen
    }

    /// What a script printed, and how it ended.
    async fn ran(&mut self, id: &str, account: Option<&str>, script: &str) -> (String, Value) {
        let header = json!({
            "id": id, "name": "Try", "language": "shell", "minutes": 1, "length": script.len(), "account": account,
        });
        self.ask(32, header, script.as_bytes()).await;
        let mut seen = String::new();
        loop {
            let message = self.about(id).await;
            match message.op {
                49 => seen.push_str(&String::from_utf8_lossy(&message.data)),
                51 => return (seen, message.header),
                48 if message.header["ended"].is_number() => return (seen, message.header),
                _ => {}
            }
        }
    }
}

impl Viewer {
    /// What's wrong with a password, if something is.
    async fn sign_in(&mut self, account: &str, password: &str) -> Value {
        self.ask(64, json!({ "id": "sign-in", "account": account }), password.as_bytes()).await;
        let answer = self.about("sign-in").await;
        assert_eq!((answer.op, &answer.header["account"]), (65, &json!(account)));
        answer.header["problem"].clone()
    }
}

/// Installs the service on this very computer, and removes it: only for one
/// that's thrown away afterwards, such as CI's.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a built relay in HAWK_RELAY_BIN, and to be root"]
async fn a_service_through_a_real_relay() {
    let Ok(user) = std::env::var("HAWK_TEST_SERVICE") else {
        return eprintln!("skipped: HAWK_TEST_SERVICE names no user for the service's shells");
    };
    let theirs = format!("account:{user}");
    let theirs = theirs.as_str();
    let (world, api, me) = signed_up().await;
    let _service = Service;
    let refused = Service::agent(&["install"]);
    assert!(!refused.status.success() && String::from_utf8_lossy(&refused.stderr).contains("isn't enrolled yet"));
    // A new machine starts as its relay recommends, and says what's looser.
    let recommended = json!({ "recommended.displays.shareable": "primary" });
    api.text(Method::PUT, "/api/admin/settings", Some(&recommended)).await.unwrap();
    let installed =
        Service::agent(&["install", "--relay", &world.address, "--code", CODE, "--shell", "on", "--files", "on"]);
    assert!(installed.status.success(), "{}", String::from_utf8_lossy(&installed.stderr));
    let said = String::from_utf8_lossy(&installed.stdout);
    let (_, looser) = said.split_once("More than recommended:").unwrap();
    assert!(looser.contains("Terminals and scripts: on.") && looser.contains("Files: on."), "{said}");
    assert!(!looser.contains("Screens"), "{said}");
    assert!(std::fs::read_to_string("/etc/hawk-agent/config.toml").unwrap().contains("shareable = \"primary\""));
    add(&api, &me).await;

    // Shells are of the user that's named, and what decides about them is out of reach.
    let mut viewer = Viewer::connect(&api, &me).await;
    assert!(viewer.has_power);
    let seen = viewer.typed("a", theirs, "echo $(id -un) $HOME $(stat -c %U $(tty)); touch ~/.hawk-test && rm ~/.hawk-test").await;
    let entry = Process::new("getent").args(["passwd", &user]).output().unwrap().stdout;
    let home = String::from_utf8(entry).unwrap().split(':').nth(5).unwrap().to_owned();
    assert!(seen.contains(&format!("{user} {home} {user}")) && !seen.contains("cannot touch"), "{seen}");
    let files = "cat /var/lib/hawk-agent/machine.json; echo >> /etc/hawk-agent/config.toml; cat /proc/$(pidof -s hawk-agent)/environ";
    let seen = viewer.typed("b", theirs, files).await;
    assert_eq!(seen.to_lowercase().matches("permission denied").count(), 3, "{seen}");
    let groups = Process::new("id").args(["-G", &user]).output().unwrap().stdout;
    let (seen, ended) = viewer.ran("c", Some(theirs), "id -un; id -G; pwd; cat \"$0\"").await;
    let expected = format!("{user}\n{}{home}\nid -un", String::from_utf8(groups).unwrap());
    assert!(seen.starts_with(&expected) && ended["code"] == 0, "{seen} {ended}");
    assert_eq!(std::fs::read_dir("/run/hawk-agent").unwrap().count(), 0, "the script is gone with its run");

    // So are the files, which land in their downloads, and only where they
    // could put them: root would follow this link into /etc.
    let hash = to_base64(&sha256(b"hello"));
    let offer = json!({ "id": "f", "name": "a note", "size": 5, "sha256": hash, "account": theirs });
    viewer.file(2, offer.clone(), &[]).await;
    assert_eq!(viewer.filed().await.0, 18);
    viewer.file(3, json!({ "id": "f", "offset": 0, "account": theirs }), b"hello").await;
    viewer.filed().await;
    assert_eq!(viewer.filed().await.1["name"], "a note");
    let (seen, _) = viewer.ran("i", Some(theirs), "cd ~/Downloads/Hawk && stat -c '%U %s' 'a note' && cd .. && mv Hawk was && ln -s /etc Hawk").await;
    assert_eq!(seen, format!("{user} 5\n"));
    viewer.file(2, offer, &[]).await;
    let (op, refused, _) = viewer.filed().await;
    assert!(op == 23 && refused["message"].as_str().unwrap().contains("ermission denied"), "{refused}");
    assert!(!std::fs::read_dir("/etc").unwrap().any(|entry| entry.unwrap().file_name().to_string_lossy().starts_with(".hawk-")));
    viewer.ran("j", Some(theirs), "cd ~/Downloads && rm Hawk && mv was Hawk").await;
    let helper = Process::new("pgrep").args(["-u", &user, "-f", "exe files"]).output().unwrap();
    assert!(helper.status.success(), "the files' helper isn't root");

    // Nobody is signed in, and root isn't to be had by its name.
    if std::env::var("HAWK_TEST_SESSION").is_ok() {
        assert!(viewer.typed("k", "user", "id").await.contains("nobody is signed in"));
    }
    assert!(viewer.typed("l", "account:root", "id").await.contains("no account of that name"));

    // The computer itself says whether a password is right.
    let secret = "it's a \"right\" one $9";
    let made = format!("useradd -m -s /bin/bash hawk-try && echo 'hawk-try:{}' | chpasswd", secret.replace('\'', r"'\''"));
    assert!(Process::new("sh").args(["-c", &made]).status().unwrap().success());
    assert_eq!(viewer.sign_in("account:hawk-try", secret).await, Value::Null);
    // All at once, as a refusal takes a while; and as long for a name nobody has.
    let asked = std::time::Instant::now();
    let wrong = [("account:hawk-try", "a wrong one"), ("account:root", secret), ("account:hawk-tri", secret)];
    for (account, password) in wrong {
        viewer.ask(64, json!({ "id": account, "account": account }), password.as_bytes()).await;
    }
    for _ in wrong {
        let answer = viewer.shell().await;
        let after = asked.elapsed().as_secs_f32();
        let problem = answer.header["problem"].as_str().unwrap_or_default();
        assert!(answer.op == 65 && problem.contains("password is wrong"), "{}", answer.header);
        assert!((6.9..7.9).contains(&after), "{} was refused after {after} s", answer.header);
    }
    assert!(viewer.sign_in("system", secret).await.as_str().unwrap().contains("by its name"));
    let log = Process::new("journalctl").args(["-u", "hawk-agent", "-o", "cat"]).output().unwrap().stdout;
    assert!(!String::from_utf8_lossy(&log).contains("right"), "a password in the log");
    Process::new("userdel").args(["-r", "hawk-try"]).output().unwrap();

    // Root's are the owner's once somebody at the computer says so.
    assert!(viewer.typed("d", "system", "id").await.contains("config doesn't allow"));
    assert!(viewer.ran("e", Some("system"), "id").await.1["message"].as_str().unwrap().contains("as root"));
    drop(viewer);
    let file = "/etc/hawk-agent/config.toml";
    let written = std::fs::read_to_string(file).unwrap();
    std::fs::write(file, written.replacen("system = false", "system = true", 1)).unwrap();
    // Installed again, it stays enrolled and keeps what's set.
    let again = Service::agent(&["install"]);
    assert!(again.status.success(), "{}", String::from_utf8_lossy(&again.stderr));
    let mut viewer = Viewer::connect(&api, &me).await;
    assert!(viewer.typed("f", "system", "id -u; echo $HOME").await.contains("/root"));
    let (seen, _) = viewer.ran("g", Some("system"), "id -u; id -G").await;
    assert_eq!(seen, "0\n0\n");
    assert!(viewer.typed("h", theirs, "id -un").await.contains(&user));

    // Somebody signs in at the screen: it's theirs to show, and so are the
    // shells.
    if let Ok(session) = std::env::var("HAWK_TEST_SESSION") {
        let (unit, someone) = session.split_once('=').unwrap();
        drop(viewer);
        Service::systemctl(&["start", unit]);
        let (_, mut receiver) = socket::connect(&api).await.unwrap();
        let screen = |machine: &Machine| machine.online && machine.has_screen();
        tokio::time::timeout(Duration::from_secs(40), async {
            loop {
                match receiver.next().await.unwrap() {
                    Incoming::Event(event) => match *event {
                        Event::Snapshot { machines, .. } if machines.iter().any(screen) => return,
                        Event::MachineUpdated { machine } if screen(&machine) => return,
                        _ => {}
                    },
                    Incoming::Frame(_) => {}
                }
            }
        })
        .await
        .expect("the screen never showed");
        let mut viewer = Viewer::connect(&api, &me).await;
        assert!(viewer.picture().await.keyframe);
        assert!(viewer.typed("i", "user", "id -un").await.contains(someone));
        viewer.paste("for whoever sits there").await;
        viewer.read_clipboard().await;
        assert_eq!(viewer.copied().await, ("for whoever sits there".into(), false));
        // And so is what it plays. Their sound server starts when it's first asked.
        let id = Process::new("id").args(["-u", someone]).output().unwrap().stdout;
        let server = PathBuf::from(format!("/run/user/{}/pulse/native", String::from_utf8(id).unwrap().trim()));
        let speakers = Speakers::new(&server, "hawk-desk", 440);
        pactl(&server, &["set-default-sink", "hawk-desk"]);
        viewer.comes_to_hear(Some(440)).await;
        drop(speakers);
        let helper = Process::new("pgrep").args(["-u", someone, "-f", "exe desktop"]).output().unwrap();
        assert!(helper.status.success(), "the desktop's helper isn't root");
        viewer.file(1, json!({}), &[]).await;
        let (op, listing, _) = viewer.filed().await;
        let theirs = format!("/{someone}/Downloads/Hawk");
        assert!(op == 17 && listing["dir"].as_str().unwrap().ends_with(&theirs) && listing["files"] == json!([]), "{listing}");

        // Their desktop is told to lock. Then they're signed out.
        let mut told = Process::new("dbus-monitor").args(["--system", "type='signal',member='Lock'"]).stdout(Stdio::piped()).spawn().unwrap();
        tokio::time::sleep(Duration::from_secs(1)).await;
        viewer.power(PowerAction::Lock).await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        told.kill().unwrap();
        let told = String::from_utf8(told.wait_with_output().unwrap().stdout).unwrap();
        assert!(told.contains("member=Lock"), "{told}");
        viewer.power(PowerAction::SignOut).await;
        tokio::time::sleep(Duration::from_secs(4)).await;
        let desk = Process::new("systemctl").args(["is-active", unit]).output().unwrap().stdout;
        assert!(!desk.starts_with(b"active"), "{someone} is still signed in");
        assert!(viewer.typed("j", "user", "id -un").await.contains("nobody is signed in"));
    }

    match std::env::var("HAWK_TEST_RELEASE") {
        Ok(built) => updates(&api, &PathBuf::from(built)).await,
        Err(_) => drop(Service),
    }
    let unit = "/etc/systemd/system/hawk-agent.service";
    for left in ["/var/lib/hawk-agent", "/etc/hawk-agent", "/usr/local/bin/hawk-agent", "/usr/local/bin/hawk-setup", unit] {
        assert!(!PathBuf::from(left).exists(), "{left}");
    }
    assert_eq!(std::fs::read_dir("/usr/local/bin").unwrap().count(), 0);
}

/// Releases made here, each signed and in the same folder.
struct Releases {
    built: PathBuf,
    folder: PathBuf,
    keys: minisign::KeyPair,
}

impl Releases {
    /// As this build is, but for the version it says it is.
    fn agent(&self, version: &str) -> Vec<u8> {
        let mut program = std::fs::read(self.built.join("hawk-agent")).unwrap();
        let (ours, new) = (env!("CARGO_PKG_VERSION").as_bytes(), version.as_bytes());
        assert_eq!(ours.len(), new.len());
        let found: Vec<_> = program.windows(ours.len()).enumerate().filter(|(_, at)| *at == ours).map(|(at, _)| at).collect();
        assert!(!found.is_empty());
        found.into_iter().for_each(|at| program[at..at + new.len()].copy_from_slice(new));
        program
    }

    /// Puts one out. Its hawk-setup is the real one, looking in the folder in
    /// place of the internet.
    fn put_out(&self, version: &str, agent: &[u8]) {
        let (folder, real) = (self.folder.display(), self.built.join("hawk-setup"));
        let setup = format!(
            "#!/bin/sh\ncase $1 in\n--version) echo 'hawk-setup {version}' ;;\n\
             update) exec '{0}' \"$@\" --from '{folder}' ;;\n*) exec '{0}' \"$@\" ;;\nesac\n",
            real.display(),
        );
        let arch = if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" };
        let mut artifacts = serde_json::Map::new();
        for (part, program) in [("agent", agent), ("setup", setup.as_bytes())] {
            let name = format!("hawk-{part}-{version}-linux-{arch}");
            std::fs::write(self.folder.join(&name), program).unwrap();
            let hash: String = sha256(program).iter().map(|byte| format!("{byte:02x}")).collect();
            let artifact = json!({ "url": format!("https://example.com/{name}"), "sha256": hash, "size": program.len() });
            artifacts.insert(format!("{part}-linux-{arch}"), artifact);
        }
        let manifest = json!({
            "version": version, "channel": "stable", "protocol": 1, "released_at": "2026-10-13T00:00:00Z", "artifacts": artifacts,
        });
        let manifest = manifest.to_string();
        let signed = minisign::sign(Some(&self.keys.pk), &self.keys.sk, manifest.as_bytes(), None, None).unwrap();
        std::fs::write(self.folder.join("hawk-stable.json"), manifest).unwrap();
        std::fs::write(self.folder.join("hawk-stable.json.minisig"), signed.to_string()).unwrap();
    }
}

/// Until the relay says so of this machine.
async fn until(api: &Api, what: &str, is_so: impl Fn(&Machine) -> bool) {
    let (_, mut receiver) = socket::connect(api).await.unwrap();
    let heard = async {
        loop {
            let Incoming::Event(event) = receiver.next().await.unwrap() else { continue };
            let so = match &*event {
                Event::Snapshot { machines, .. } => machines.iter().any(&is_so),
                Event::MachineUpdated { machine } => is_so(machine),
                _ => false,
            };
            if so {
                return;
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(60), heard).await.unwrap_or_else(|_| panic!("it never was {what}"));
}

/// The service, with hawk-setup: installed again by it, updated from afar, one
/// that doesn't work taken back, updated by itself, and removed.
async fn updates(api: &Api, built: &std::path::Path) {
    let ours = env!("CARGO_PKG_VERSION");
    let (next, last) = (format!("8{}", &ours[1..]), format!("9{}", &ours[1..]));
    let folder = std::env::temp_dir().join("hawk-releases");
    std::fs::create_dir_all(&folder).unwrap();
    let keys = minisign::KeyPair::generate_unencrypted_keypair().unwrap();
    let releases = Releases { built: built.to_owned(), folder: folder.clone(), keys };
    let setup = |arguments: &[&str]| {
        let done = Process::new("/usr/local/bin/hawk-setup").args(arguments).output().unwrap();
        let said = [done.stdout, done.stderr].map(|said| String::from_utf8(said).unwrap()).concat();
        (done.status.success(), said)
    };
    let version = || Process::new("/usr/local/bin/hawk-agent").arg("--version").output().unwrap().stdout;
    let config = "/etc/hawk-agent/config.toml";

    // Not with another key, and nothing changes then.
    releases.put_out(ours, &releases.agent(ours));
    let install = |key: &str| {
        let mut command = Process::new(built.join("hawk-setup"));
        command.args(["install", "agent", "--updates", "notify", "--files", "off", "--channel", "stable", "--public-key", key]);
        command.arg("--from").arg(&folder).output().unwrap()
    };
    let other = minisign::KeyPair::generate_unencrypted_keypair().unwrap();
    let refused = install(&other.pk.to_base64());
    assert!(!refused.status.success() && String::from_utf8_lossy(&refused.stderr).contains("signature"), "{refused:?}");
    assert!(std::fs::read_to_string(config).unwrap().contains("[[files]]\nenabled = true"));
    let key = releases.keys.pk.to_base64();
    let installed = install(&key);
    assert!(installed.status.success() && String::from_utf8_lossy(&installed.stdout).contains("Connected to the relay"), "{installed:?}");
    let written = std::fs::read_to_string(config).unwrap();
    assert!(written.contains(&format!("public_key = \"{key}\"")) && written.contains("[[files]]\nenabled = false"), "{written}");
    let (done, said) = setup(&["update", "agent"]);
    assert!(done && said.contains("Up to date"), "{said}");
    let (_, said) = setup(&["status"]);
    assert!(said.contains(&format!("version   {ours}")) && said.contains("connected to the relay") && said.contains("New versions"), "{said}");

    assert!(setup(&["waiting"]).1.contains("Nothing is waiting"));

    // It finds one, says so, and installs it once somebody far away asks.
    std::fs::create_dir_all("/etc/systemd/system/hawk-agent.service.d").unwrap();
    std::fs::write("/etc/systemd/system/hawk-agent.service.d/test.conf", "[Service]\nEnvironment=HAWK_TEST_FIRST_LOOK=1\n").unwrap();
    Service::systemctl(&["daemon-reload"]);
    releases.put_out(&next, &releases.agent(&next));
    Service::systemctl(&["restart", "hawk-agent"]);
    until(api, "told of the next version", |machine| machine.update_available.as_ref() == Some(&next)).await;
    let (mut sender, _receiver) = socket::connect(api).await.unwrap();
    let id = machine(api).await.id;
    sender.send(&Command::install_update(&id)).await.unwrap();
    let is = |version: &str, machine: &Machine| machine.online && machine.version.as_deref() == Some(version);
    until(api, "the next version", |machine| is(&next, machine) && machine.update_available.is_none()).await;
    // It's good once it has run for a while, and hawk-setup is replaced then.
    for _ in 0..100 {
        if setup(&["--version"]).1.contains(&next) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert!(setup(&["--version"]).1.contains(&next));

    // One that doesn't run for long.
    let bad = format!(
        "#!/bin/sh\ncase $1 in\n--version) echo 'hawk-agent {last}' ;;\n\
         place) cp \"$0\" /usr/local/bin/new && mv /usr/local/bin/new /usr/local/bin/hawk-agent && systemctl restart hawk-agent ;;\n\
         *) sleep 1; exit 1 ;;\nesac\n"
    );
    releases.put_out(&last, bad.as_bytes());
    let (done, said) = setup(&["update", "agent"]);
    assert!(!done && said.contains("the service stopped") && said.contains("rolled back"), "{said}");
    assert_eq!(version(), format!("hawk-agent {next}\n").as_bytes());
    until(api, "the version before again", |machine| is(&next, machine)).await;
    // Nor one that isn't what was signed.
    releases.put_out(&last, &releases.agent(&last));
    let arch = if cfg!(target_arch = "aarch64") { "arm64" } else { "x64" };
    let program = folder.join(format!("hawk-agent-{last}-linux-{arch}"));
    let good = std::fs::read(&program).unwrap();
    std::fs::write(&program, [&good[1..], b"x"].concat()).unwrap();
    let (done, said) = setup(&["update", "agent"]);
    assert!(!done && said.contains("SHA-256"), "{said}");
    assert_eq!(version(), format!("hawk-agent {next}\n").as_bytes());
    std::fs::write(&program, good).unwrap();

    // By itself, where that's allowed.
    let written = std::fs::read_to_string(config).unwrap();
    std::fs::write(config, written.replacen("policy = \"notify\"", "policy = \"auto\"", 1)).unwrap();
    Service::systemctl(&["restart", "hawk-agent"]);
    until(api, "the last version", |machine| is(&last, machine)).await;
    // Once that's over, all of it goes.
    while Process::new("systemctl").args(["is-active", "--quiet", "hawk-agent-update"]).status().unwrap().success() {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    std::fs::remove_dir_all("/etc/systemd/system/hawk-agent.service.d").unwrap();
    let (done, said) = setup(&["uninstall", "agent"]);
    assert!(done, "{said}");
    std::fs::remove_dir_all(folder).unwrap();
}
