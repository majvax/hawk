//! A client without a UI, for trying the core against a real relay and
//! machine: lists machines, or records one's screen and types on it.
//!
//!   cargo run -p hawk-client --example hawk-view -- relay.example.com
//!   cargo run -p hawk-client --example hawk-view -- relay.example.com "My PC" --record out.h264 --seconds 10
//!
//! `ffplay out.h264` shows the recording. The email, password and code are
//! asked for, or taken from HAWK_EMAIL and HAWK_PASSWORD.

use std::error::Error;
use std::fs::File;
use std::io::{BufRead, Write};
use std::sync::Arc;
use std::time::Duration;

use hawk_client::api::{Api, Compatibility, LogIn, RelayAddress, SignedIn};
use hawk_client::client::{Client, News, Settings};
use hawk_client::crypto::fingerprint;
use hawk_client::protocol::{Command, InputEvent, Machine};
use hawk_client::tls::Pin;
use hawk_client::view::Update;

const USAGE: &str = "usage: hawk-view RELAY [MACHINE] [--pin PIN] [--record FILE] [--seconds N] [--type TEXT]";

struct Options {
    relay: String,
    machine: Option<String>,
    pin: Option<Pin>,
    record: Option<String>,
    seconds: u64,
    text: Option<String>,
}

fn options() -> Result<Options, Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let mut places = Vec::new();
    let (mut pin, mut record, mut seconds, mut text) = (None, None, 10, None);
    while let Some(arg) = args.next() {
        if !arg.starts_with("--") {
            places.push(arg);
            continue;
        }
        let value = args.next().ok_or(USAGE)?;
        match arg.as_str() {
            "--pin" => pin = Some(Pin::parse(&value).ok_or("that isn't a pin: it's 44 characters ending in \"=\"")?),
            "--record" => record = Some(value),
            "--seconds" => seconds = value.parse()?,
            "--type" => text = Some(value),
            _ => return Err(USAGE.into()),
        }
    }
    let mut places = places.into_iter();
    let options = Options { relay: places.next().ok_or(USAGE)?, machine: places.next(), pin, record, seconds, text };
    if places.next().is_some() { Err(USAGE.into()) } else { Ok(options) }
}

fn ask(question: &str) -> Result<String, Box<dyn Error>> {
    eprint!("{question}: ");
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line)?;
    Ok(line.trim().to_owned())
}

async fn sign_in(api: &Api) -> Result<SignedIn, Box<dyn Error>> {
    let email = std::env::var("HAWK_EMAIL").or_else(|_| ask("Email"))?;
    let password = match std::env::var("HAWK_PASSWORD") {
        Ok(password) => password,
        Err(_) => rpassword::prompt_password("Password: ")?,
    };
    match api.log_in(&email, &password).await? {
        LogIn::Done(signed_in) => Ok(signed_in),
        LogIn::NeedsCode(pending) => Ok(api.finish_log_in(&pending, &ask("Code")?).await?),
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let options = options()?;
    let relay = RelayAddress::parse(&options.relay)?;
    if !relay.is_encrypted() {
        eprintln!("warning: {relay} isn't encrypted; anyone on the way can take over this session");
    }
    let api = Arc::new(Api::new(relay, options.pin, None)?);
    match api.compatibility().await? {
        Compatibility::Same => {}
        Compatibility::RelayTooOld => return Err("this relay is older than this client: update the relay".into()),
        Compatibility::RelayTooNew => return Err("this relay is newer than this client: update the client".into()),
    }
    let me = sign_in(&api).await?;
    // Out again whatever happened, so no session is left behind.
    let result = run(&api, me, &options).await;
    api.log_out().await?;
    result
}

async fn run(api: &Arc<Api>, me: SignedIn, options: &Options) -> Result<(), Box<dyn Error>> {
    let (client, mut told) = Client::start(Arc::clone(api), me.identity, Settings::default());
    let machines = loop {
        match told.recv().await.ok_or("the connection ended")? {
            News::Machines(machines) => break machines,
            News::Reconnecting { reason, .. } => return Err(reason.into()),
            _ => {}
        }
    };
    let Some(wanted) = &options.machine else {
        for machine in &machines {
            let state = if machine.online { "online" } else { "offline" };
            println!("{}\t{}\t{state}\t{}\t{}", machine.id, machine.name, machine.permissions, machine.owner_email);
        }
        return Ok(());
    };
    let machine: &Machine = machines
        .iter()
        .find(|machine| machine.id == *wanted || machine.name.eq_ignore_ascii_case(wanted))
        .ok_or("no such machine")?;
    if !machine.online {
        return Err("the machine is offline".into());
    }
    client.watch(&machine.id);

    let (mut accepted, mut elevated, mut text) = (false, false, options.text.as_deref());
    let mut record = options.record.as_ref().map(File::create).transpose()?;
    let (mut frames, mut keyframes, mut sounds, mut size) = (0u64, 0u64, 0u64, 0usize);
    let deadline = tokio::time::sleep(Duration::from_secs(options.seconds));
    tokio::pin!(deadline);
    loop {
        let news = tokio::select! {
            () = &mut deadline => break,
            news = told.recv() => news.ok_or("the connection ended")?,
        };
        match news {
            News::Reconnecting { wait, reason } => eprintln!("{reason}; trying again in {} s", wait.as_secs_f32().ceil()),
            // An app remembers this key; this only shows it.
            News::OwnerSeen { email, key } => eprintln!("{email}'s key, to compare with them: {}", fingerprint(&key)),
            News::View(Update::Accepted { permissions, .. }) => {
                eprintln!("watching {} with {permissions}", machine.name);
                accepted = permissions.has(hawk_client::may::CONTROL);
            }
            News::View(Update::Ended) => eprintln!("the machine went away; waiting for it"),
            News::View(Update::Elevated(true)) => elevated = true,
            News::View(Update::Elevated(false)) if text.is_some() => {
                api.step_up(&ask("Code, to type on it")?).await?;
                client.act(|view| Ok(Command::elevate(view.machine_id()))).await?;
            }
            News::View(Update::Quality { preset, bitrate, fps }) => {
                eprintln!("{preset}: {} kbit/s, {fps} fps", bitrate / 1000);
            }
            News::Frame(frame) if frame.audio => sounds += 1,
            News::Frame(frame) => {
                // Nothing decodes before the first keyframe.
                keyframes += u64::from(frame.keyframe);
                if keyframes == 0 {
                    continue;
                }
                frames += 1;
                size += frame.data.len();
                if let Some(file) = &mut record {
                    file.write_all(&frame.data)?;
                }
            }
            News::Refused(reason) => return Err(reason.into()),
            News::Removed => return Err("the machine isn't shared with you any more".into()),
            News::SignedOut => return Err("the session is over: sign in again".into()),
            News::Incompatible(_) => return Err("the relay was updated: update this client".into()),
            _ => {}
        }
        // The two come in either order. Once, not again after reconnecting.
        if accepted && elevated {
            for event in text.take().iter().flat_map(|text| InputEvent::text(text)) {
                client.act(move |view| view.input(&event)).await?;
            }
        }
    }
    println!("{frames} frames ({keyframes} keyframes, {} kB) and {sounds} sound packets", size / 1000);
    Ok(())
}
