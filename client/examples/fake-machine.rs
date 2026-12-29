//! A pretend machine, to try an app on without a Windows machine: it enrolls
//! itself with a relay, plays an H.264 file to whoever watches, and prints
//! what they type and click. For development relays only: it adds a machine
//! to the account each time it runs, and removes it when stopped.
//!
//!   ffmpeg -f lavfi -i testsrc2=size=1920x1080:rate=60 -t 10 -c:v libx264 -profile:v main \
//!     -pix_fmt yuv420p -tune zerolatency -x264-params keyint=60:aud=1 test.h264
//!   HAWK_EMAIL=… HAWK_PASSWORD=… cargo run -p hawk-client --example fake-machine -- http://localhost:8080 test.h264
//!
//! `--sound FILE` plays too: packets of 20 ms of Opus, each after its length
//! in two bytes (little-endian), such as app/rust/src/sound/tones.bin.
//!
//! `--picture FILE.png` is on its clipboard, instead of text.
//!
//! `--files FOLDER` is its drop folder: files can be sent there and fetched.
//!
//! `--code CODE` joins with a code from *Add machine* instead, as a real machine
//! would: it needs no account, and stays in the list when stopped.
//!
//! `--invite TOKEN` creates the account first, and `--pin PIN` is for a
//! self-signed relay. The file needs access unit delimiters (`aud=1`).

use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::path::{Path, PathBuf};
use std::time::Duration;

use hawk_client::api::{Api, LogIn, RelayAddress};
use hawk_client::crypto::{sha256, to_base64};
use hawk_client::enrollment::Code;
use hawk_client::session::Message;
use hawk_client::fleets;
use hawk_client::tls::{self, Pin};
use serde_json::{Value, json};

#[path = "../tests/fake/mod.rs"]
mod fake;

use fake::{FakeMachine, Viewer};

const FPS: u32 = 60;

/// The file's pictures, split where each access unit's delimiter starts,
/// with whether each is a keyframe.
fn access_units(file: &[u8]) -> Vec<(bool, Vec<u8>)> {
    let mut starts: Vec<usize> =
        file.windows(5).enumerate().filter(|(_, bytes)| bytes[..4] == [0, 0, 0, 1] && bytes[4] & 0x1f == 9).map(|(at, _)| at).collect();
    starts.push(file.len());
    starts
        .windows(2)
        .map(|ends| {
            let unit = &file[ends[0]..ends[1]];
            (unit.windows(4).any(|bytes| bytes[..3] == [0, 0, 1] && bytes[3] & 0x1f == 5), unit.to_vec())
        })
        .collect()
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let mut places = Vec::new();
    let (mut pin, mut invite, mut code, mut sound, mut folder, mut copied) = (None, None, None, Vec::new(), None, None);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--pin" => pin = Some(args.next().as_deref().and_then(Pin::parse).ok_or("--pin takes a relay's pin")?),
            "--code" => code = Some(Code::parse(&args.next().ok_or("--code takes an enrollment code")?)),
            "--invite" => invite = args.next(),
            "--picture" => copied = Some(std::fs::read(args.next().ok_or("--picture takes a PNG")?)?),
            "--files" => folder = args.next().map(PathBuf::from),
            "--sound" => sound = packets(&std::fs::read(args.next().ok_or("--sound takes a file")?)?),
            _ => places.push(arg),
        }
    }
    let [relay, video] = places.as_slice() else {
        return Err("usage: fake-machine RELAY FILE.h264 [--sound FILE] [--files FOLDER] [--picture FILE.png] [--pin PIN] [--invite TOKEN | --code CODE]".into());
    };
    let pictures = access_units(&std::fs::read(video)?);
    if pictures.is_empty() {
        return Err("no access unit delimiters in that file: encode it with aud=1".into());
    }
    let relay = RelayAddress::parse(relay)?;
    if let Some(code) = code {
        let mut machine = FakeMachine::enroll(&relay.to_string(), tls::config(pin), &code, "NEW-PC").await;
        println!("NEW-PC is online with {} pictures. Ctrl+C stops it.", pictures.len());
        tokio::select! {
            () = play(&mut machine, &pictures, &sound, folder, copied) => println!("the relay hung up"),
            _ = tokio::signal::ctrl_c() => {}
        }
        return Ok(());
    }
    let (email, password) = (std::env::var("HAWK_EMAIL")?, std::env::var("HAWK_PASSWORD")?);
    let api = Api::new(relay.clone(), pin, None)?;
    let me = if let Some(invite) = invite {
        api.sign_up(&invite, &email, &password).await?
    } else {
        match api.log_in(&email, &password).await? {
            LogIn::Done(me) => me,
            LogIn::NeedsCode(_) => return Err("use an account without a second factor".into()),
        }
    };
    let code = Code::generate();
    let now = i64::try_from(std::time::UNIX_EPOCH.elapsed()?.as_secs())?;
    let mut list = fleets::own(&api, &me.identity, &email, now).await?;
    let binding = code.fleet_binding(&list.first.statement);
    let body = json!({ "codeHash": code.hash(), "fleet": list.fleet.id, "fleetBinding": binding });
    let _: Value = api.post("/api/machines/enroll", &body).await?;
    let mut machine = FakeMachine::enroll(&relay.to_string(), tls::config(pin), &code, "FAKE-PC").await;
    let (id, key, into) = (machine.id.clone(), machine.public_key(), list.fleet.id.clone());
    let fields = [("id", id.as_str()), ("key", &key), ("into", &into)];
    fleets::change(&api, &me.identity, &mut list, now, "add-machine", &fields).await?;
    println!("FAKE-PC is online with {} pictures. Ctrl+C stops it.", pictures.len());

    tokio::select! {
        () = play(&mut machine, &pictures, &sound, folder, copied) => println!("the relay hung up"),
        _ = tokio::signal::ctrl_c() => {}
    }
    fleets::change(&api, &me.identity, &mut list, now, "remove-machine", &[("id", &id)]).await?;
    api.log_out().await?;
    Ok(())
}

fn packets(mut file: &[u8]) -> Vec<Vec<u8>> {
    std::iter::from_fn(|| {
        let (length, rest) = file.split_first_chunk::<2>()?;
        let (packet, rest) = rest.split_at_checked(usize::from(u16::from_le_bytes(*length)))?;
        file = rest;
        Some(packet.to_vec())
    })
    .collect()
}

/// A chunk of the clipboard's picture, from this offset.
fn picture_chunk(viewer: &Viewer, counter: u64, picture: &[u8], at: usize) -> String {
    let end = picture.len().min(at + 64 * 1024);
    let header = json!({ "id": format!("picture of {}", picture.len()), "offset": at, "size": picture.len(), "pushed": false });
    viewer.seal_picture(counter, &header, &picture[at..end])
}

/// The machine's side of agent/windows/service/files.hpp, for files that fit in
/// memory.
#[derive(Default)]
struct Folder {
    path: PathBuf,
    /// What's on its way here: its name, size and hash, by id.
    coming: HashMap<String, (String, u64, String)>,
    /// Those that are folders, packed.
    folders: HashSet<String>,
    /// What came so far, by hash, for when the view drops.
    partial: HashMap<String, Vec<u8>>,
    /// What's on its way there, and how much of it was sent.
    going: HashMap<String, (Vec<u8>, usize)>,
    /// Where files on their way are to be dropped on the screen.
    places: HashMap<String, String>,
}

/// A folder, as agent/windows/service/folder.cpp does it but trusting it.
fn unpack(pack: &[u8], to: &Path) -> Option<()> {
    let (length, rest) = pack.split_first_chunk()?;
    let (index, mut rest) = rest.split_at_checked(usize::try_from(u64::from_le_bytes(*length)).ok()?)?;
    std::fs::create_dir_all(to).ok()?;
    for entry in serde_json::from_slice::<Vec<Value>>(index).ok()? {
        let path = to.join(entry["path"].as_str()?);
        println!("  {}", path.strip_prefix(to).ok()?.display());
        let Some(size) = entry["size"].as_u64() else {
            std::fs::create_dir_all(path).ok()?;
            continue;
        };
        let (data, left) = rest.split_at_checked(usize::try_from(size).ok()?)?;
        rest = left;
        std::fs::create_dir_all(path.parent()?).ok()?;
        std::fs::write(path, data).ok()?;
    }
    rest.is_empty().then_some(())
}

impl Folder {
    const CHUNK: usize = 64 * 1024;

    fn answer(&mut self, op: u8, header: &Value, data: &[u8]) -> Vec<(u8, Value, Vec<u8>)> {
        let id = header["id"].as_str().unwrap_or_default().to_owned();
        let name = header["name"].as_str().unwrap_or_default().replace(['/', '\\'], "_");
        let error = |why: &str| vec![(23, json!({ "id": id, "message": why }), Vec::new())];
        match op {
            1 => {
                let entries = std::fs::read_dir(&self.path).into_iter().flatten().flatten();
                let files: Vec<_> = entries
                    .filter_map(|entry| {
                        let about = entry.metadata().ok().filter(std::fs::Metadata::is_file)?;
                        let modified = about.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
                        let name = entry.file_name().into_string().ok()?;
                        Some(json!({ "name": name, "size": about.len(), "modified": modified }))
                    })
                    .collect();
                let dir = "C:\\Users\\you\\Downloads\\Hawk";
                vec![(17, json!({ "dir": dir, "files": files, "places": true, "folders": true }), Vec::new())]
            }
            2 => {
                let hash = header["sha256"].as_str().unwrap_or_default().to_owned();
                let had = self.partial.entry(hash.clone()).or_default().len();
                self.coming.insert(id.clone(), (name, header["size"].as_u64().unwrap_or_default(), hash));
                if header["folder"] == json!(true) {
                    self.folders.insert(id.clone());
                }
                let accepted = (18, json!({ "id": id, "offset": had }), Vec::new());
                [vec![accepted], self.complete(&id)].concat()
            }
            3 => {
                let Some(partial) = self.coming.get(&id).and_then(|(.., hash)| self.partial.get_mut(hash)) else {
                    return error("it wasn't offered");
                };
                if header["offset"].as_u64() != Some(partial.len() as u64) {
                    return error("a piece is missing");
                }
                partial.extend(data);
                let progress = (19, json!({ "id": id, "received": partial.len() }), Vec::new());
                [vec![progress], self.complete(&id)].concat()
            }
            4 => {
                let Ok(file) = std::fs::read(self.path.join(&name)) else { return error("there's no such file") };
                let from = usize::try_from(header["offset"].as_u64().unwrap_or_default()).unwrap_or_default();
                let meta = json!({ "id": id, "size": file.len(), "sha256": to_base64(&sha256(&file)) });
                self.going.insert(id.clone(), (file, from));
                [vec![(21, meta, Vec::new())], self.more(&id, from)].concat()
            }
            5 => self.more(&id, usize::try_from(header["received"].as_u64().unwrap_or_default()).unwrap_or_default()),
            7 => {
                let place = format!("{:.3}, {:.3} of {}", header["x"], header["y"], header["display"]);
                self.places.insert(id, place);
                Vec::new()
            }
            8 => match self.places.remove(&id) {
                Some(_) if header["names"] == json!([]) => Vec::new(),
                // Half of its screen takes files.
                Some(place) if place.as_str() < "0.5" => {
                    println!("{} dropped at {place}", header["names"]);
                    vec![(24, json!({ "id": id }), Vec::new())]
                }
                _ => error("what's there takes no files"),
            },
            _ => {
                self.going.remove(&id);
                Vec::new()
            }
        }
    }

    fn complete(&mut self, id: &str) -> Vec<(u8, Value, Vec<u8>)> {
        let (name, size, hash) = &self.coming[id];
        let data = &self.partial[hash];
        if data.len() as u64 != *size {
            return Vec::new();
        }
        let to = self.path.join(name);
        let saved = || if self.folders.contains(id) { unpack(data, &to) } else { std::fs::write(&to, data).ok() };
        let intact = to_base64(&sha256(data)) == *hash && saved().is_some();
        println!("{name} arrived, {size} bytes, {}", if intact { "intact" } else { "broken" });
        vec![if intact {
            (20, json!({ "id": id, "name": name }), Vec::new())
        } else {
            (23, json!({ "id": id, "message": "it didn't arrive intact" }), Vec::new())
        }]
    }

    /// Eight chunks past what was received.
    fn more(&mut self, id: &str, received: usize) -> Vec<(u8, Value, Vec<u8>)> {
        let Some((file, sent)) = self.going.get_mut(id) else { return Vec::new() };
        let mut chunks = Vec::new();
        while *sent < file.len() && *sent < received + 8 * Self::CHUNK {
            let end = file.len().min(*sent + Self::CHUNK);
            chunks.push((22, json!({ "id": id, "offset": *sent }), file[*sent..end].to_vec()));
            *sent = end;
        }
        chunks
    }
}

/// Two, though the pictures stay the same.
fn displays(current: &str) -> Value {
    let displays = json!([
        { "id": "DISPLAY1", "x": 0, "y": 0, "width": 2560, "height": 1440, "primary": true },
        { "id": "DISPLAY2", "x": -1080, "y": -300, "width": 1080, "height": 1920, "primary": false },
    ]);
    json!({ "type": "displays", "displays": displays, "current": current })
}

fn outputs(selected: &str, sound: bool) -> Value {
    json!({ "selected": selected, "sound": sound, "error": "", "devices": [
        { "id": "speakers", "name": "Speakers (Pretend Audio)", "default": true },
        { "id": "headset", "name": "Headset (Pretend USB)", "default": false },
    ] })
}

fn quality(preset: &str) -> Value {
    json!({ "type": "quality", "preset": preset, "bitrate": 8_000_000, "fps": FPS })
}

/// How a machine is doing, made up: agent/windows/service/metrics.hpp has the real one.
struct Health {
    processes: Vec<(u64, &'static str, &'static str, f64, u64)>,
    history_days: Value,
}

impl Health {
    const GB: f64 = 1_073_741_824.0;

    fn new() -> Self {
        let processes = vec![
            (4, "System", "SYSTEM", 0.4, 9),
            (1200, "editor.exe", "you", 2.1, 412),
            (1312, "browser.exe", "you", 7.8, 1630),
            (1408, "player.exe", "you", 3.2, 268),
            (2044, "svchost.exe", "SYSTEM", 0.6, 74),
        ];
        Self { processes, history_days: json!(90) }
    }

    fn now() -> i64 {
        let time = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        i64::try_from(time.as_secs()).unwrap_or_default()
    }

    #[allow(clippy::cast_precision_loss)]
    fn load(at: i64) -> f64 {
        let at = (at % 100_000) as f64;
        31.0 + 12.0 * (at / 37.0).sin() + 7.0 * (at / 5.0).sin()
    }

    fn sample(&self) -> Value {
        let (now, gb) = (Self::now(), Self::GB);
        let load = Self::load(now);
        let cores: Vec<_> = (0..8).map(|core| Self::load(now + core * 31)).collect();
        json!({
            "t": now * 1000, "cpu": load, "cores": cores, "mem_total": 32.0 * gb, "mem_used": (11.0 + load / 20.0) * gb,
            "commit_used": 18.0 * gb, "commit_limit": 40.0 * gb, "net_rx": load * 40e3, "net_tx": load * 9e3,
            "gpus": [{ "name": "Pretend GPU", "util": load / 2.0, "dedicated_used": 3.0 * gb, "dedicated_total": 12.0 * gb,
                       "shared_used": 0, "temp": 48.0 + load / 5.0 }],
            "adapters": [{ "name": "Ethernet", "rx": 0, "tx": 0 }], "disk_read": load * 12e4, "disk_write": load * 7e4,
            "volumes": [{ "name": "C:", "label": "System", "total": 512.0 * gb, "free": 60.0 * gb }],
            "uptime": 273_840, "processes": self.processes.len(),
        })
    }

    fn answer(&self, op: u8, header: &Value) -> Vec<(u8, Value)> {
        match op {
            1 => {
                let info = json!({
                    "hostname": "FAKE-PC", "os": "Windows 11 Pro", "memory": 32.0 * Self::GB, "gpus": [], "history_days": 90,
                    "cpu": { "name": "Pretend CPU", "cores": 4, "threads": 8 }, "ranges": ["5m", "1h", "24h", "7d", "30d", "90d"],
                });
                vec![(17, info), (18, self.sample())]
            }
            3 => {
                let range = header["range"].as_str().unwrap_or_default();
                let step = match range {
                    "5m" => 1,
                    "1h" => 10,
                    "24h" => 240,
                    "7d" => 1800,
                    "30d" => 7200,
                    _ => 21600,
                };
                let now = Self::now();
                let times: Vec<i64> = (0..360).rev().map(|point| now - point * step).collect();
                let of = |by: f64| times.iter().map(|at| Self::load(at / step) * by).collect::<Vec<_>>();
                let memory: Vec<_> = times.iter().map(|at| (11.0 + Self::load(at / step) / 20.0) * Self::GB).collect();
                vec![(19, json!({
                    "range": range, "step": step, "t": times, "cpu": of(1.0), "mem": memory, "gpu": of(0.5),
                    "vram": of(1e8), "rx": of(40e3), "tx": of(9e3), "read": of(12e4), "write": of(7e4),
                }))]
            }
            4 => {
                let list: Vec<_> = self.processes.iter().map(|(pid, name, user, cpu, megabytes)| json!({
                    "pid": pid, "parent": 0, "name": name, "user": user, "cpu": cpu, "memory": megabytes << 20,
                    "private_bytes": 0, "threads": 12, "handles": 0, "session": 1, "started": 1000 + pid,
                })).collect();
                vec![(20, json!({ "t": Self::now(), "processes": list }))]
            }
            _ => Vec::new(),
        }
    }

    /// Ends one, unless it's Windows itself.
    fn end(&mut self, target: &Value) -> (bool, Value) {
        let found = self.processes.iter().position(|process| target["pid"] == process.0 && target["started"] == 1000 + process.0);
        let mut about = json!({ "pid": target["pid"], "started": target["started"], "name": "", "error": "" });
        let Some(found) = found else {
            about["error"] = json!("it's not running any more");
            return (false, about);
        };
        about["name"] = json!(self.processes[found].1);
        if self.processes[found].0 == 4 {
            about["error"] = json!("Windows can't run without it");
            return (false, about);
        }
        self.processes.remove(found);
        (true, about)
    }

    fn config(&self, saved: bool) -> Value {
        json!({ "version": format!("v{}", self.history_days), "writable": true, "saved": saved, "error": "", "settings": [
            { "key": "clipboard.mode", "type": "choice", "description": "Whether viewers share its clipboard.",
              "choices": ["off", "pull", "sync"], "apply": "live", "locked": false, "value": "sync", "default": "pull" },
            { "key": "metrics.history_days", "type": "integer", "description": "How long it keeps its history.",
              "min": 1, "max": 365, "unit": "days", "apply": "restart", "locked": false, "value": self.history_days, "default": 90 },
            { "key": "shell.enabled", "type": "boolean", "description": "Whether it opens shells.",
              "apply": "live", "locked": true, "value": false, "default": false },
        ] })
    }
}

async fn play(
    machine: &mut FakeMachine,
    pictures: &[(bool, Vec<u8>)],
    sound: &[Vec<u8>],
    folder: Option<PathBuf>,
    // Copied there after its text, or pasted since.
    mut picture: Option<Vec<u8>>,
) {
    let mut files = folder.map(|path| Folder { path, ..Folder::default() });
    let mut file_answers = 0;
    let mut viewers = HashMap::<u64, Viewer>::new();
    let mut clock = tokio::time::interval(Duration::from_secs(1) / FPS);
    clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut beat = tokio::time::interval(Duration::from_millis(20));
    let start = clock.tick().await;
    let mut capturing = false;
    let mut display = "DISPLAY1".to_owned();
    let (mut output, mut output_answers) = (String::new(), 0);
    let (mut health, mut health_answers) = (Health::new(), 0);
    // Who gets a sample each second.
    let mut following = HashSet::<u64>::new();
    let mut second = tokio::time::interval(Duration::from_secs(1));
    let (mut clipboard, mut answers) = (b"copied on the pretend machine".to_vec(), 0);
    let (mut coming, mut picture_answers) = (Vec::new(), 0);
    let mut next = (0..pictures.len()).cycle();
    let mut next_sound = sound.iter().cycle();
    loop {
        tokio::select! {
            now = clock.tick(), if capturing => {
                let (keyframe, picture) = &pictures[next.next().unwrap_or_default()];
                let timestamp = i64::try_from((now - start).as_micros()).unwrap_or_default();
                machine.send_frame(*keyframe, timestamp, picture).await;
            }
            now = beat.tick(), if capturing && !sound.is_empty() => {
                let timestamp = i64::try_from((now - start).as_micros()).unwrap_or_default();
                machine.send_sound(timestamp, next_sound.next().map_or(&[], Vec::as_slice)).await;
            }
            _ = second.tick(), if !following.is_empty() => {
                for viewer in viewers.values().filter(|viewer| following.contains(&viewer.id)) {
                    health_answers += 1;
                    let sealed = viewer.seal_metrics(health_answers, 18, &json!({}), health.sample().to_string().as_bytes());
                    machine.say(json!({ "type": "metrics", "viewer": viewer.id, "sealed": sealed })).await;
                }
            }
            message = machine.next() => {
                let Some(message) = message else { return };
                let viewer = message["viewer"].as_u64().unwrap_or_default();
                match message["type"].as_str().unwrap_or_default() {
                    "start_capture" => {
                        // From the top: the file starts with a keyframe.
                        next = (0..pictures.len()).cycle();
                        capturing = true;
                        beat.reset();
                    }
                    "stop_capture" => capturing = false,
                    "viewer_join" => {
                        let accepted = machine.accept(&message).await;
                        println!("viewer {} is watching", accepted.id);
                        machine.say(displays(&display)).await;
                        machine.say(quality("auto")).await;
                        viewers.insert(accepted.id, accepted);
                    }
                    "viewer_left" => {
                        println!("viewer {viewer} left");
                        viewers.remove(&viewer);
                        following.remove(&viewer);
                    }
                    "input" => {
                        if let Some(viewer) = viewers.get(&viewer) {
                            println!("{}", String::from_utf8_lossy(&viewer.open_input(&message)));
                        }
                    }
                    "clipboard" => {
                        let Some(viewer) = viewers.get(&viewer) else { continue };
                        match viewer.open(&message, b"hawk-clipboard-v1").split_first() {
                            Some((1, text)) => {
                                (clipboard, picture) = (text.to_vec(), None);
                                println!("on the clipboard: {}", String::from_utf8_lossy(text));
                            }
                            _ if picture.is_some() => {
                                picture_answers += 1;
                                let sealed = picture_chunk(viewer, picture_answers, picture.as_deref().unwrap_or_default(), 0);
                                machine.say(json!({ "type": "clipboard_image", "viewer": viewer.id, "sealed": sealed })).await;
                            }
                            _ => {
                                answers += 1;
                                let sealed = viewer.seal_clipboard(answers, &clipboard);
                                machine.say(json!({ "type": "clipboard", "viewer": viewer.id, "sealed": sealed })).await;
                            }
                        }
                    }
                    // It sends the next chunk once the last was acknowledged.
                    "clipboard_image" => {
                        let (Some(viewer), Some(picture)) = (viewers.get(&viewer), &picture) else { continue };
                        let Some(asked) = Message::parse(&viewer.open(&message, b"hawk-clipboard-image-v1")) else { continue };
                        let received = asked.header["received"].as_u64().and_then(|at| usize::try_from(at).ok());
                        if let Some(at) = received.filter(|at| asked.op == 2 && *at < picture.len()) {
                            picture_answers += 1;
                            let sealed = picture_chunk(viewer, picture_answers, picture, at);
                            machine.say(json!({ "type": "clipboard_image", "viewer": viewer.id, "sealed": sealed })).await;
                        }
                    }
                    "clipboard_image_put" => {
                        let Some(viewer) = viewers.get(&viewer) else { continue };
                        let Some(chunk) = Message::parse(&viewer.open(&message, b"hawk-clipboard-image-put-v1")) else { continue };
                        if chunk.header["offset"] == 0 {
                            coming.clear();
                        }
                        coming.extend_from_slice(&chunk.data);
                        let (id, done) = (&chunk.header["id"], chunk.header["size"] == coming.len());
                        answers += 1;
                        let (op, header) = if done { (20, json!({ "id": id })) } else { (19, json!({ "id": id, "received": coming.len() })) };
                        let sealed = viewer.seal_picture_reply(answers, op, &header);
                        machine.say(json!({ "type": "clipboard_image_reply", "viewer": viewer.id, "sealed": sealed })).await;
                        if done {
                            println!("a picture of {} bytes is on the clipboard", coming.len());
                            picture = Some(std::mem::take(&mut coming));
                        }
                    }
                    "file" => {
                        let (Some(viewer), Some(files)) = (viewers.get(&viewer), &mut files) else { continue };
                        let Some(asked) = Message::parse(&viewer.open(&message, b"hawk-file-v1")) else { continue };
                        for (op, header, data) in files.answer(asked.op, &asked.header, &asked.data) {
                            file_answers += 1;
                            let sealed = viewer.seal_file(file_answers, op, &header, &data);
                            machine.say(json!({ "type": "file", "viewer": viewer.id, "sealed": sealed })).await;
                        }
                    }
                    "metrics" => {
                        let Some(viewer) = viewers.get(&viewer) else { continue };
                        let Some(asked) = Message::parse(&viewer.open(&message, b"hawk-metrics-v1")) else { continue };
                        match asked.op {
                            1 => println!("health followed: {}", following.insert(viewer.id)),
                            2 => println!("health left: {}", following.remove(&viewer.id)),
                            _ => {}
                        }
                        for (op, answer) in health.answer(asked.op, &asked.header) {
                            health_answers += 1;
                            let sealed = viewer.seal_metrics(health_answers, op, &json!({}), answer.to_string().as_bytes());
                            machine.say(json!({ "type": "metrics", "viewer": viewer.id, "sealed": sealed })).await;
                        }
                    }
                    kind @ ("config_get" | "config_set") => {
                        let Some(viewer) = viewers.get(&viewer) else { continue };
                        let set = kind == "config_set";
                        if set {
                            let change: Value =
                                serde_json::from_slice(&viewer.open(&message, b"hawk-config-set-v1")).unwrap_or_default();
                            println!("config {change}");
                            if let Some(days) = change["changes"].get("metrics.history_days") {
                                health.history_days = days.clone();
                            }
                        }
                        health_answers += 1;
                        let sealed = viewer.seal_config(health_answers, &health.config(set));
                        machine.say(json!({ "type": "config", "viewer": viewer.id, "sealed": sealed })).await;
                    }
                    "end_process" => {
                        let Some(viewer) = viewers.get(&viewer) else { continue };
                        let target = serde_json::from_slice(&viewer.open(&message, b"hawk-end-process-v1")).unwrap_or_default();
                        let (ended, about) = health.end(&target);
                        println!("end {about}");
                        answers += 1;
                        let sealed = viewer.seal_process_ended(answers, ended, &about);
                        machine.say(json!({ "type": "end_process", "viewer": viewer.id, "sealed": sealed })).await;
                    }
                    "display" => {
                        let Some(viewer) = viewers.get(&viewer) else { continue };
                        display = String::from_utf8_lossy(&viewer.open(&message, b"hawk-display-v1")).into_owned();
                        println!("shows {display}");
                        machine.say(displays(&display)).await;
                    }
                    "quality" => {
                        let Some(viewer) = viewers.get(&viewer) else { continue };
                        let preset = String::from_utf8_lossy(&viewer.open(&message, b"hawk-quality-v1")).into_owned();
                        println!("quality {preset}");
                        machine.say(quality(&preset)).await;
                    }
                    kind @ ("audio_devices" | "audio_select") => {
                        let Some(viewer) = viewers.get(&viewer) else { continue };
                        if kind == "audio_select" {
                            output = String::from_utf8_lossy(&viewer.open(&message, b"hawk-audio-select-v1")).into_owned();
                            println!("sound from {output:?}");
                        }
                        output_answers += 1;
                        let sealed = viewer.seal_outputs(output_answers, &outputs(&output, !sound.is_empty()));
                        machine.say(json!({ "type": "audio", "viewer": viewer.id, "sealed": sealed })).await;
                    }
                    "sas" => println!("Ctrl+Alt+Del"),
                    "power" => {
                        if let Some(viewer) = viewers.get(&viewer) {
                            println!("power action {:?}", viewer.open(&message, b"hawk-power-v1"));
                        }
                    }
                    "ping" => machine.say(json!({ "type": "pong", "viewer": viewer, "nonce": message["nonce"] })).await,
                    _ => {}
                }
            }
        }
    }
}
