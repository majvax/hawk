//! A pretend PC, to try an app on without a Windows machine: it enrolls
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
//! `--files FOLDER` is its drop folder: files can be sent there and fetched.
//!
//! `--invite TOKEN` creates the account first, and `--pin PIN` is for a
//! self-signed relay. The file needs access unit delimiters (`aud=1`).

use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::path::{Path, PathBuf};
use std::time::Duration;

use hawk_client::api::{Api, LogIn, RelayAddress};
use hawk_client::crypto::{random, sha256, to_base64};
use hawk_client::session::Message;
use hawk_client::statement;
use hawk_client::tls::{self, Pin};
use reqwest::Method;
use serde_json::{Value, json};

#[path = "../tests/fake/mod.rs"]
mod fake;

use fake::{FakeMachine, Viewer, binding};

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
    let (mut pin, mut invite, mut sound, mut folder) = (None, None, Vec::new(), None);
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--pin" => pin = Some(args.next().as_deref().and_then(Pin::parse).ok_or("--pin takes a relay's pin")?),
            "--invite" => invite = args.next(),
            "--files" => folder = args.next().map(PathBuf::from),
            "--sound" => sound = packets(&std::fs::read(args.next().ok_or("--sound takes a file")?)?),
            _ => places.push(arg),
        }
    }
    let [relay, video] = places.as_slice() else {
        return Err("usage: fake-machine RELAY FILE.h264 [--sound FILE] [--files FOLDER] [--pin PIN] [--invite TOKEN]".into());
    };
    let pictures = access_units(&std::fs::read(video)?);
    if pictures.is_empty() {
        return Err("no access unit delimiters in that file: encode it with aud=1".into());
    }
    let (email, password) = (std::env::var("HAWK_EMAIL")?, std::env::var("HAWK_PASSWORD")?);

    let relay = RelayAddress::parse(relay)?;
    let api = Api::new(relay.clone(), pin, None)?;
    let me = if let Some(invite) = invite {
        api.sign_up(&invite, &email, &password).await?
    } else {
        match api.log_in(&email, &password).await? {
            LogIn::Done(me) => me,
            LogIn::NeedsCode(_) => return Err("use an account without a second factor".into()),
        }
    };
    let code: String = random::<25>().iter().map(|byte| char::from(b"0123456789ABCDEFGHJKMNPQRSTVWXYZ"[usize::from(byte & 31)])).collect();
    let owner = binding(&code, "hawk-enroll-owner-v1\0", me.identity.public_key());
    let hash = to_base64(&sha256(code.as_bytes()));
    let _: Value =
        api.post("/api/machines/enroll", &json!({ "codeHash": hash, "ownerBinding": to_base64(&owner) })).await?;
    let mut machine = FakeMachine::enroll(&relay.to_string(), tls::config(pin), &code, "FAKE-PC").await;
    let endorsement = me.identity.sign(statement::machine(&machine.id, &machine.public_key()));
    let path = format!("/api/machines/{}", machine.id);
    let body = json!({ "signature": endorsement.signature });
    api.submit(Method::POST, &format!("{path}/endorsement"), &body).await?;
    println!("FAKE-PC is online with {} pictures. Ctrl+C stops it.", pictures.len());

    tokio::select! {
        () = play(&mut machine, &pictures, &sound, folder) => println!("the relay hung up"),
        _ = tokio::signal::ctrl_c() => {}
    }
    api.submit(Method::DELETE, &path, &json!({})).await?;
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

/// The machine's side of machine/service/files.hpp, for files that fit in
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

/// A folder, as machine/service/folder.cpp does it but trusting it.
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

fn quality(preset: &str) -> Value {
    json!({ "type": "quality", "preset": preset, "bitrate": 8_000_000, "fps": FPS })
}

async fn play(
    machine: &mut FakeMachine,
    pictures: &[(bool, Vec<u8>)],
    sound: &[Vec<u8>],
    folder: Option<PathBuf>,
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
    let (mut clipboard, mut answers) = (b"copied on the pretend PC".to_vec(), 0);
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
                                clipboard = text.to_vec();
                                println!("on the clipboard: {}", String::from_utf8_lossy(text));
                            }
                            _ => {
                                answers += 1;
                                let sealed = viewer.seal_clipboard(answers, &clipboard);
                                machine.say(json!({ "type": "clipboard", "viewer": viewer.id, "sealed": sealed })).await;
                            }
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
