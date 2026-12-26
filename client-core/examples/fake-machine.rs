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
//! `--invite TOKEN` creates the account first, and `--pin PIN` is for a
//! self-signed relay. The file needs access unit delimiters (`aud=1`).

use std::collections::HashMap;
use std::error::Error;
use std::time::Duration;

use hawk_client::api::{Api, LogIn, RelayAddress};
use hawk_client::crypto::{random, sha256, to_base64};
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
    let (mut pin, mut invite, mut sound) = (None, None, Vec::new());
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--pin" => pin = Some(args.next().as_deref().and_then(Pin::parse).ok_or("--pin takes a relay's pin")?),
            "--invite" => invite = args.next(),
            "--sound" => sound = packets(&std::fs::read(args.next().ok_or("--sound takes a file")?)?),
            _ => places.push(arg),
        }
    }
    let [relay, video] = places.as_slice() else {
        return Err("usage: fake-machine RELAY FILE.h264 [--sound FILE] [--pin PIN] [--invite TOKEN]".into());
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
        () = play(&mut machine, &pictures, &sound) => println!("the relay hung up"),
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

async fn play(machine: &mut FakeMachine, pictures: &[(bool, Vec<u8>)], sound: &[Vec<u8>]) {
    let mut viewers = HashMap::<u64, Viewer>::new();
    let mut clock = tokio::time::interval(Duration::from_secs(1) / FPS);
    clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut beat = tokio::time::interval(Duration::from_millis(20));
    let start = clock.tick().await;
    let mut capturing = false;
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
