//! The whole way through a real relay, over TLS with its key pinned: an
//! account, a machine (played by this test), the exchange, a frame, input
//! and a second factor.
//!
//!   cargo build -p hawk-relay
//!   HAWK_RELAY_BIN=target/debug/hawk-relay cargo test -p hawk-client -- --ignored

use std::io::{BufRead, BufReader};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command as Process, Stdio};
use std::sync::Arc;
use std::time::Duration;

use hawk_client::alerts::{Alerts, Heard};
use hawk_client::api::{Api, ApiError, Compatibility, LogIn, OperatorsSee, RelayAddress, SignUp, SignedIn, Waits, Who};
use hawk_client::account::Identity;
use hawk_client::client::{Client, News, Numbers, Settings};
use hawk_client::crypto::{AesKey, counter_nonce, from_base64, to_base64};
use hawk_client::enrollment::{Code, Key};
use hawk_client::fleet::{Fleet, Permissions};
use hawk_client::fleets::{self, FleetError, List, Made};
use hawk_client::protocol::{Command, Event, InputEvent, Machine, Wants};
use hawk_client::socket::{self, Incoming, Receiver};
use hawk_client::tls::Pin;
use hawk_client::view::{Update, View};
use hawk_client::{may, saved, trust};
use reqwest::Method;
use rustls::pki_types::CertificateDer;
use serde_json::{Value, json};

mod fake;

use fake::FakeMachine;

const EMAIL: &str = "owner@example.com";
const PASSWORD: &str = "a long enough password";

/// Stopped and cleaned up when dropped, whether the test passed or not.
struct Relay {
    process: Child,
    folder: PathBuf,
    address: String,
    pin: Pin,
    invite: String,
    certificate: CertificateDer<'static>,
}

impl Drop for Relay {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

impl Relay {
    fn start() -> Self {
        Self::start_with(&[])
    }

    fn start_with(settings: &[(&str, &str)]) -> Self {
        let binary = std::env::var("HAWK_RELAY_BIN").expect("set HAWK_RELAY_BIN to a built hawk-relay");
        // Cargo runs tests in the package's folder, but people give paths
        // from the workspace's.
        let binary = PathBuf::from("..").join(binary);
        // One at a time, until it has its port: another would find it free too.
        static STARTING: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _starting = STARTING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let folder = std::env::temp_dir().join(format!("hawk-client-test-{}-{port}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let made = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
        let (cert, key) = (folder.join("cert.pem"), folder.join("key.pem"));
        std::fs::write(&cert, made.cert.pem()).unwrap();
        std::fs::write(&key, made.signing_key.serialize_pem()).unwrap();
        let address = format!("https://localhost:{port}");
        let mut process = Process::new(binary)
            .env_clear()
            // Windows has no sockets without it.
            .envs(std::env::var_os("SystemRoot").map(|root| ("SystemRoot", root)))
            .env("HOST", "127.0.0.1")
            .env("PORT", port.to_string())
            .env("PUBLIC_URL", &address)
            .env("HAWK_SERVER_ROOT", &folder)
            .env("HAWK_DB_PATH", folder.join("hawk.db"))
            .env("TLS_CERT_PATH", &cert)
            .env("TLS_KEY_PATH", &key)
            .env("NO_COLOR", "1")
            .envs(settings.iter().copied())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(process.stdout.take().unwrap()).lines();
        let invite = lines
            .by_ref()
            .map_while(Result::ok)
            .find_map(|line| line.split_once("/invite/").map(|(_, token)| token.trim().to_owned()))
            .expect("the relay prints an invite for its first account");
        std::thread::spawn(move || lines.for_each(drop));
        for _ in 0..100 {
            if TcpStream::connect(("127.0.0.1", port)).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let certificate = made.cert.der().clone();
        let pin = Pin::of_certificate(&certificate).unwrap();
        Self { process, folder, address, pin, invite, certificate }
    }

    /// Trusts this relay's certificate the usual way, as a machine might.
    fn tls(&self) -> rustls::ClientConfig {
        let mut roots = rustls::RootCertStore::empty();
        roots.add(self.certificate.clone()).unwrap();
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth()
    }

    fn api(&self, pin: Option<Pin>) -> Api {
        Api::new(RelayAddress::parse(&self.address).unwrap(), pin, None).unwrap()
    }
}

async fn soon<T>(future: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(10), future).await.expect("nothing came within 10 seconds")
}

async fn next_event(receiver: &mut Receiver) -> Event {
    loop {
        if let Incoming::Event(event) = soon(receiver.next()).await.unwrap() {
            return *event;
        }
    }
}

/// The next update of a kind, taking frames as they come.
async fn update_where(receiver: &mut Receiver, view: &mut View, wanted: impl Fn(&Update) -> bool) -> Update {
    loop {
        match soon(receiver.next()).await.unwrap() {
            Incoming::Frame(frame) => view.on_frame(frame),
            Incoming::Event(event) => {
                if let Some(update) = view.on_event(&event).unwrap().filter(&wanted) {
                    return update;
                }
            }
        }
    }
}

/// What an authenticator app shows for a base32 secret.
fn totp(secret: &str) -> String {
    let (mut bits, mut buffer, mut key) = (0, 0u32, Vec::new());
    for symbol in secret.bytes().filter(|symbol| symbol.is_ascii_alphanumeric()) {
        let value = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567".iter().position(|known| *known == symbol).unwrap();
        buffer = (buffer << 5) | u32::try_from(value).unwrap();
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            key.push(((buffer >> bits) & 0xff) as u8);
        }
    }
    let step = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() / 30;
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, &key);
    let tag = ring::hmac::sign(&key, &step.to_be_bytes());
    let at = usize::from(tag.as_ref()[19] & 0xf);
    let number = u32::from_be_bytes(tag.as_ref()[at..at + 4].try_into().unwrap()) & 0x7fff_ffff;
    format!("{:06}", number % 1_000_000)
}

fn now() -> i64 {
    i64::try_from(std::time::UNIX_EPOCH.elapsed().unwrap().as_secs()).unwrap()
}

async fn enroll(relay: &Relay, api: &Api, owner: &Identity) -> (FakeMachine, Code) {
    let code = Code::generate();
    let list = fleets::own(api, owner, EMAIL, now()).await.unwrap();
    let registered: Value = fleets::register(api, &list, &list.fleet.id, &code).await.unwrap();
    assert_eq!(registered["relayPin"], relay.pin.to_string());
    (FakeMachine::enroll(&relay.address, relay.tls(), &code, "TEST-PC").await, code)
}

/// As the owner's client does, once the code shows that it's their machine.
async fn add(api: &Api, owner: &Identity, machine: &Machine, code: &Code) -> List {
    assert_eq!((machine.enroll_code_hash.as_ref(), &machine.fleet), (Some(&code.hash()), &None));
    let mut list = fleets::own(api, owner, EMAIL, now()).await.unwrap();
    let into = list.fleet.id.clone();
    let wrong = fleets::add_machine(api, owner, &mut list, now(), machine, &Code::generate(), &into).await;
    assert!(matches!(wrong, Err(FleetError::NotEnrolled)));
    fleets::add_machine(api, owner, &mut list, now(), machine, code, &into).await.unwrap();
    list
}

/// The next viewer's request, and the types of what the machine heard first.
async fn joined(machine: &mut FakeMachine) -> (Vec<String>, Value) {
    let mut before = Vec::new();
    loop {
        let message = soon(machine.next()).await.expect("the relay hung up");
        if message["type"] == "viewer_join" {
            return (before, message);
        }
        before.push(message["type"].as_str().unwrap().to_owned());
    }
}

/// A network between a client and the relay, to cut.
struct Link {
    port: u16,
    cut: tokio::sync::watch::Sender<()>,
}

impl Link {
    async fn to(relay: &Relay) -> Self {
        let relay_port = relay.address.rsplit(':').next().unwrap().parse::<u16>().unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (cut, _) = tokio::sync::watch::channel(());
        let cuts = cut.clone();
        tokio::spawn(async move {
            while let Ok((mut client, _)) = listener.accept().await {
                let mut cut = cuts.subscribe();
                tokio::spawn(async move {
                    let mut relay = tokio::net::TcpStream::connect(("127.0.0.1", relay_port)).await.unwrap();
                    tokio::select! {
                        _ = tokio::io::copy_bidirectional(&mut client, &mut relay) => {}
                        _ = cut.changed() => {}
                    }
                });
            }
        });
        Self { port, cut }
    }
}

async fn news<T>(told: &mut tokio::sync::mpsc::Receiver<News>, mut wanted: impl FnMut(News) -> Option<T>) -> T {
    soon(async {
        loop {
            if let Some(found) = wanted(told.recv().await.expect("the news ended")) {
                return found;
            }
        }
    })
    .await
}

async fn sign_up(relay: &Relay, api: &Api) -> SignedIn {
    api.sign_up(Some(&relay.invite), EMAIL, PASSWORD, None).await.unwrap().done().unwrap()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a built relay in HAWK_RELAY_BIN"]
async fn a_cut_link_comes_back_with_its_view() {
    let relay = Relay::start();
    let link = Link::to(&relay).await;
    let address = RelayAddress::parse(&format!("https://localhost:{}", link.port)).unwrap();
    let api = Arc::new(Api::new(address, Some(relay.pin), None).unwrap());
    sign_up(&relay, &api).await;
    let Ok(LogIn::Done(me)) = api.log_in(EMAIL, PASSWORD).await else { panic!("sign-in failed") };
    let (mut machine, code) = enroll(&relay, &api, &me.identity).await;
    let owner = Identity::from_pkcs8(me.identity.to_pkcs8(), me.identity.public_key()).unwrap();
    let (client, mut told) = Client::start(Arc::clone(&api), me.identity, Settings::default());
    let mine = news(&mut told, |news| if let News::Machines(mut all) = news { all.pop() } else { None }).await;
    add(&api, &owner, &mine, &code).await;
    client.watch(&machine.id);

    for picture in [b"before", b"after!"] {
        let request = machine.hear("viewer_join").await;
        let viewer = machine.accept(&request).await;
        machine.send_frame(true, 123_456, picture).await;
        let shown = news(&mut told, |news| if let News::Frame(frame) = news { Some(frame.data) } else { None }).await;
        assert_eq!(shown, picture);
        client.act(|view| view.input(&InputEvent::Key { code: "KeyA".into(), down: true })).await.unwrap();
        let heard = machine.hear("input").await;
        assert!(viewer.open_input(&heard).starts_with(b"{"));

        link.cut.send(()).unwrap();
        news(&mut told, |news| matches!(news, News::Reconnecting { .. }).then_some(())).await;
    }

    // Signed out elsewhere while the link was down.
    let token = api.token().unwrap().to_string();
    let elsewhere = Api::new(RelayAddress::parse(&relay.address).unwrap(), Some(relay.pin), Some(token)).unwrap();
    elsewhere.log_out().await.unwrap();
    client.retry_now();
    news(&mut told, |news| matches!(news, News::SignedOut).then_some(())).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a built relay in HAWK_RELAY_BIN"]
async fn a_machines_numbers_come_without_watching_it() {
    let relay = Relay::start();
    let api = Arc::new(relay.api(Some(relay.pin)));
    sign_up(&relay, &api).await;
    let Ok(LogIn::Done(me)) = api.log_in(EMAIL, PASSWORD).await else { panic!("sign-in failed") };
    let (mut machine, code) = enroll(&relay, &api, &me.identity).await;
    let owner = Identity::from_pkcs8(me.identity.to_pkcs8(), me.identity.public_key()).unwrap();
    let (client, mut told) = Client::start(Arc::clone(&api), me.identity, Settings::default());
    let mine = news(&mut told, |news| if let News::Machines(mut all) = news { all.pop() } else { None }).await;
    add(&api, &owner, &mine, &code).await;
    client.watch_numbers(true);

    let (before, request) = joined(&mut machine).await;
    assert!(!before.contains(&"start_capture".to_owned()), "{before:?}");
    let viewer = machine.accept(&request).await;
    let numbers = |news| if let News::Numbers { machine, numbers } = news { Some((machine, numbers)) } else { None };
    // It wasn't in the fleet yet when it was first tried.
    while news(&mut told, numbers).await != (mine.id.clone(), Numbers::Ready) {}
    client.ask_numbers(&mine.id, 1, json!({}));
    machine.hear("metrics").await;
    let sealed = viewer.seal_metrics(1, 18, &json!({ "cpu": 12.5 }), &[]);
    machine.say(json!({ "type": "metrics", "viewer": viewer.id, "sealed": sealed })).await;
    let (_, Numbers::Message(sample)) = news(&mut told, numbers).await else { panic!("no numbers") };
    assert_eq!((sample.op, &sample.header["cpu"]), (18, &json!(12.5)));

    // Opening the machine itself is another view. It captures only once its
    // screen is asked for, and it's the same view after.
    client.open(&mine.id, Wants::Tools);
    let (before, request) = joined(&mut machine).await;
    assert!(!before.contains(&"start_capture".to_owned()), "{before:?}");
    machine.accept(&request).await;
    let accepted = |news| matches!(news, News::View(Update::Accepted { .. })).then_some(());
    news(&mut told, accepted).await;
    client.open(&mine.id, Wants::Screen);
    machine.hear("start_capture").await;
    client.act(|view| view.input(&InputEvent::Key { code: "KeyA".into(), down: true })).await.unwrap();
    machine.hear("input").await;
    client.open(&mine.id, Wants::Tools);
    machine.hear("stop_capture").await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a built relay in HAWK_RELAY_BIN"]
async fn a_machines_shells_are_reached_beside_its_view() {
    let relay = Relay::start();
    let api = Arc::new(relay.api(Some(relay.pin)));
    sign_up(&relay, &api).await;
    let Ok(LogIn::Done(me)) = api.log_in(EMAIL, PASSWORD).await else { panic!("sign-in failed") };
    let (mut machine, code) = enroll(&relay, &api, &me.identity).await;
    let owner = Identity::from_pkcs8(me.identity.to_pkcs8(), me.identity.public_key()).unwrap();
    let (client, mut told) = Client::start(Arc::clone(&api), me.identity, Settings::default());
    let mine = news(&mut told, |news| if let News::Machines(mut all) = news { all.pop() } else { None }).await;
    add(&api, &owner, &mine, &code).await;
    let added = |news| matches!(news, News::Machines(all) if all[0].fleet.is_some()).then_some(());
    news(&mut told, added).await;

    // Another connection, as the app has: this one views the machine itself.
    machine.shells = true;
    client.watch(&mine.id);
    let (_, request) = joined(&mut machine).await;
    machine.accept(&request).await;
    let again = Identity::from_pkcs8(owner.to_pkcs8(), owner.public_key()).unwrap();
    let (scripts, mut said) = Client::start(Arc::clone(&api), again, Settings::default());
    scripts.watch_shells([mine.id.clone()].into());
    let (before, request) = joined(&mut machine).await;
    assert!(!before.contains(&"start_capture".to_owned()), "{before:?}");
    let viewer = machine.accept(&request).await;
    let numbers = |news| if let News::Numbers { numbers, .. } = news { Some(numbers) } else { None };
    let mut both = [news(&mut said, numbers).await, news(&mut said, numbers).await];
    both.sort_by_key(|numbers| *numbers == Numbers::Ready);
    // There's no second factor to prove again.
    assert_eq!(both, [Numbers::Elevated(true), Numbers::Ready]);

    scripts.tell_shells(&mine.id, 32, json!({ "id": "one" }), b"echo hi".to_vec());
    machine.hear("shell").await;
    let sealed = viewer.seal_shell(1, 49, &json!({ "id": "one", "offset": 0 }), b"hi\n");
    machine.say(json!({ "type": "shell", "viewer": viewer.id, "sealed": sealed })).await;
    let Numbers::Message(output) = news(&mut said, numbers).await else { panic!("no output") };
    assert_eq!((output.op, output.data.as_slice()), (49, b"hi\n".as_slice()));

    // Nobody waits for more: only that view ends.
    scripts.watch_shells(std::collections::HashSet::new());
    assert_eq!(machine.hear("viewer_left").await["viewer"], viewer.id);
    client.act(|view| view.input(&InputEvent::Key { code: "KeyA".into(), down: true })).await.unwrap();
    machine.hear("input").await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a built relay in HAWK_RELAY_BIN"]
async fn tags_come_back_with_the_machine() {
    let relay = Relay::start();
    let api = Arc::new(relay.api(Some(relay.pin)));
    sign_up(&relay, &api).await;
    let Ok(LogIn::Done(me)) = api.log_in(EMAIL, PASSWORD).await else { panic!("sign-in failed") };
    let (_machine, _) = enroll(&relay, &api, &me.identity).await;
    let (_client, mut told) = Client::start(Arc::clone(&api), me.identity, Settings::default());
    let tagged = |news| if let News::Machines(mut all) = news { all.pop() } else { None };
    let mine = news(&mut told, tagged).await;
    assert_eq!(mine.tags, Some(vec![]));
    let path = |id: &str| format!("/api/machines/{id}/tags");
    api.submit(Method::PUT, &path(&mine.id), &json!({ "tags": [" Work ", "work", "Home"] })).await.unwrap();
    while news(&mut told, tagged).await.tags != Some(vec!["Work".into(), "Home".into()]) {}
    assert!(api.submit(Method::PUT, &path(&mine.id), &json!({ "tags": [""] })).await.is_err());
    assert!(api.submit(Method::PUT, &path("another"), &json!({ "tags": ["Work"] })).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a built relay in HAWK_RELAY_BIN"]
async fn saved_scripts_are_there_after_signing_in_again() {
    let relay = Relay::start();
    let api = relay.api(Some(relay.pin));
    let me = sign_up(&relay, &api).await.identity;
    let save = async |header: &str, script: &str, replaces: Option<i64>| {
        let sealed = to_base64(&saved::seal(&me, "one", header, script));
        api.text(Method::PUT, "/api/account/scripts/one", Some(&json!({ "sealed": sealed, "replaces": replaces }))).await
    };
    // As long as one can be, and then its name changed.
    let script = "é".repeat(32 * 1024);
    save(r#"{"name":"Backup"}"#, &script, None).await.unwrap();
    save(r#"{"name":"Nightly backup"}"#, &script, Some(1)).await.unwrap();
    assert!(save("{}", "from an older one", Some(1)).await.is_err());
    api.change_password(EMAIL, PASSWORD, "another long password").await.unwrap();

    let elsewhere = relay.api(Some(relay.pin));
    assert!(elsewhere.get::<Value>("/api/account/scripts").await.is_err());
    let Ok(LogIn::Done(again)) = elsewhere.log_in(EMAIL, "another long password").await else { panic!("sign-in failed") };
    let kept: Value = elsewhere.get("/api/account/scripts").await.unwrap();
    let sealed = from_base64(kept[0]["sealed"].as_str().unwrap()).unwrap();
    let opened = saved::open(&again.identity, "one", &sealed).unwrap();
    assert_eq!((kept[0]["version"].as_i64(), opened.0.as_str()), (Some(2), r#"{"name":"Nightly backup"}"#));
    assert!(opened.1 == script);
    elsewhere.text(Method::DELETE, "/api/account/scripts/one", None::<&Value>).await.unwrap();
    assert_eq!(api.get::<Value>("/api/account/scripts").await.unwrap(), json!([]));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a built relay in HAWK_RELAY_BIN"]
async fn a_phone_hears_alerts_with_the_app_closed() {
    let relay = Relay::start();
    let api = relay.api(Some(relay.pin));
    sign_up(&relay, &api).await;
    let Ok(LogIn::Done(_)) = api.log_in(EMAIL, PASSWORD).await else { panic!("sign-in failed") };
    let added: Value = api.post("/api/alert-ways", &json!({ "kind": "app", "name": "Phone" })).await.unwrap();
    let (id, token) = (added["id"].as_str().unwrap(), added["token"].as_str().unwrap());
    let ring = || async { api.submit(Method::POST, &format!("/api/alert-ways/{id}/test"), &json!({})).await.unwrap() };

    let link = Link::to(&relay).await;
    let address = RelayAddress::parse(&format!("https://localhost:{}", link.port)).unwrap();
    let phone = || Alerts::new(address.clone(), Some(relay.pin), token.to_owned());
    let is_test = |heard| matches!(heard, Heard::Alert(alert) if alert.title == "Hawk" && alert.machine.is_empty());

    // One from before it was there, and one that comes while it is.
    ring().await;
    let mut listening = phone();
    assert_eq!(soon(listening.next()).await, Heard::Connected(true));
    assert!(is_test(soon(listening.next()).await));
    ring().await;
    assert!(is_test(soon(listening.next()).await));

    // The app died before it was shown, so it comes again, but not the first.
    drop(listening);
    let mut listening = phone();
    assert_eq!(soon(listening.next()).await, Heard::Connected(true));
    assert!(is_test(soon(listening.next()).await));
    assert!(tokio::time::timeout(Duration::from_millis(300), listening.next()).await.is_err());

    // What's told while the link is down waits.
    link.cut.send_replace(());
    ring().await;
    assert_eq!(soon(listening.next()).await, Heard::Connected(false));
    listening.again().notify_one();
    assert_eq!(soon(listening.next()).await, Heard::Connected(true));
    assert!(is_test(soon(listening.next()).await));

    // The token opens nothing else, and nothing once the phone is removed.
    let thief = Api::new(RelayAddress::parse(&relay.address).unwrap(), Some(relay.pin), Some(token.into())).unwrap();
    assert!(thief.get::<Value>("/api/alert-ways").await.is_err());
    assert!(hawk_client::socket::connect(&thief).await.is_err());
    api.submit(Method::DELETE, &format!("/api/alert-ways/{id}"), &json!({})).await.unwrap();
    assert_eq!(soon(listening.next()).await, Heard::Connected(false));
    assert_eq!(soon(listening.next()).await, Heard::Removed);

    // One whose user signs out removes itself.
    let added: Value = api.post("/api/alert-ways", &json!({ "kind": "app", "name": "Phone" })).await.unwrap();
    let mut leaving = Alerts::new(address, Some(relay.pin), added["token"].as_str().unwrap().to_owned());
    soon(leaving.leave()).await;
    let left: Value = api.get("/api/alert-ways").await.unwrap();
    assert_eq!(left["ways"], json!([]));
    assert_eq!(soon(leaving.next()).await, Heard::Removed);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a built relay in HAWK_RELAY_BIN"]
async fn an_owner_installs_an_update_without_a_view() {
    let relay = Relay::start();
    let api = Arc::new(relay.api(Some(relay.pin)));
    sign_up(&relay, &api).await;
    let Ok(LogIn::Done(me)) = api.log_in(EMAIL, PASSWORD).await else { panic!("sign-in failed") };
    let (mut machine, code) = enroll(&relay, &api, &me.identity).await;
    let owner = Identity::from_pkcs8(me.identity.to_pkcs8(), me.identity.public_key()).unwrap();
    let (client, mut told) = Client::start(Arc::clone(&api), me.identity, Settings::default());
    let mine = news(&mut told, |news| if let News::Machines(mut all) = news { all.pop() } else { None }).await;
    add(&api, &owner, &mine, &code).await;
    machine.say(json!({ "type": "update_status", "available": "9.9.9" })).await;
    news(&mut told, |news| match news {
        News::Machines(all) => (all.first()?.update_available.as_deref() == Some("9.9.9")).then_some(()),
        _ => None,
    })
    .await;
    client.install_update(&machine.id);
    machine.hear("install_update").await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a built relay in HAWK_RELAY_BIN"]
async fn a_client_signs_in_and_views_a_machine() {
    let relay = Relay::start();

    // Neither an unknown certificate nor another key's pin is let through.
    // They are told apart from a relay that is not there.
    assert!(matches!(relay.api(None).compatibility().await, Err(ApiError::Untrusted(_))));
    let other = Pin::parse(&to_base64(&[1; 32]));
    assert!(matches!(relay.api(other).compatibility().await, Err(ApiError::WrongPin)));
    let nowhere = Api::new(RelayAddress::parse("https://localhost:1").unwrap(), other, None).unwrap();
    assert!(matches!(nowhere.compatibility().await, Err(ApiError::Network(_))));

    let api = relay.api(Some(relay.pin));
    assert_eq!(api.compatibility().await.unwrap(), Compatibility::Same);
    assert_eq!(api.session().await.unwrap(), None);
    sign_up(&relay, &api).await;
    api.log_out().await.unwrap();
    assert!(api.token().is_none());

    let wrong = api.log_in(EMAIL, "not the password").await;
    assert!(matches!(wrong, Err(ApiError::Refused { status: 400, .. })));
    let Ok(LogIn::Done(me)) = api.log_in(&EMAIL.to_uppercase(), PASSWORD).await else { panic!("sign-in failed") };
    assert_eq!(api.session().await.unwrap().unwrap().email, EMAIL);

    // Enroll the machine and put it in the fleet.
    let (mut machine, code) = enroll(&relay, &api, &me.identity).await;

    let (mut sender, mut receiver) = socket::connect(&api).await.unwrap();
    let Event::Snapshot { machines, .. } = next_event(&mut receiver).await else { panic!("no snapshot first") };
    assert_eq!((machines[0].hostname.as_str(), machines[0].online), ("TEST-PC", true));
    let list = add(&api, &me.identity, &machines[0], &code).await;
    assert_eq!(trust::check(&me.identity, &machines[0], &list.fleet, None), Err(trust::TrustError::NotAdded));
    let added: Machine = loop {
        match next_event(&mut receiver).await {
            Event::MachineUpdated { machine } if machine.fleet.is_some() => break *machine,
            _ => {}
        }
    };

    // Watch it. The frame is sent right behind the answer.
    let trusted = trust::check(&me.identity, &added, &list.fleet, None).unwrap();
    let (mut view, join) = View::start(&me.identity, trusted, Wants::Screen);
    assert!(view.input(&InputEvent::MouseMove { x: 0.0, y: 0.0 }).is_err());
    sender.send(&join).await.unwrap();
    let request = machine.hear("viewer_join").await;
    let viewer = machine.accept(&request).await;
    machine.send_frame(true, 123_456, b"a picture").await;
    let accepted = update_where(&mut receiver, &mut view, |update| matches!(update, Update::Accepted { .. })).await;
    let Update::Accepted { permissions, answer } = accepted else { unreachable!() };
    assert!(permissions.has(may::CONTROL) && answer.files && !answer.shell);
    let frame = soon(async {
        loop {
            if let Some(frame) = view.next_frame() {
                return frame;
            }
            if let Incoming::Frame(frame) = receiver.next().await.unwrap() {
                view.on_frame(frame);
            }
        }
    })
    .await;
    assert_eq!((frame.keyframe, frame.timestamp, frame.data.as_slice()), (true, 123_456, b"a picture".as_slice()));

    // Type on it. No second factor yet, so nothing more to prove.
    for event in InputEvent::text("hello from the native client") {
        sender.send(&view.input(&event).unwrap()).await.unwrap();
        let heard = machine.hear("input").await;
        assert_eq!(heard["viewer"], viewer.id);
        assert_eq!(viewer.open_input(&heard), serde_json::to_vec(&event).unwrap());
    }

    // The machine's clipboard, and a ping.
    let sealed = AesKey::new(&viewer.keys[2]).encrypt(counter_nonce(1), b"\x04copied", b"hawk-clipboard-v1");
    let sealed = to_base64(&[1_u64.to_be_bytes().as_slice(), &sealed].concat());
    machine.say(json!({ "type": "clipboard", "viewer": viewer.id, "sealed": sealed })).await;
    let copied = update_where(&mut receiver, &mut view, |update| matches!(update, Update::Clipboard { .. })).await;
    assert_eq!(copied, Update::Clipboard { text: "copied".into(), pushed: true });
    sender.send(&Command::ping(view.machine_id(), "42")).await.unwrap();
    let nonce = machine.hear("ping").await["nonce"].clone();
    machine.say(json!({ "type": "pong", "viewer": viewer.id, "nonce": nonce })).await;
    update_where(&mut receiver, &mut view, |update| *update == Update::Pong("42".into())).await;

    sender.send(&view.stop()).await.unwrap();
    machine.hear("viewer_left").await;

    // With a second factor, signing in asks for a code.
    let setup: Value = api.post("/api/account/mfa/totp/setup", &json!({})).await.unwrap();
    let secret = setup["secret"].as_str().unwrap();
    let added: Value = api
        .post("/api/account/mfa/totp", &json!({
            "secret": secret, "code": totp(secret), "label": "test",
            "password": api.auth_key(EMAIL, PASSWORD).await.unwrap().as_str(),
        }))
        .await
        .unwrap();
    let second = relay.api(Some(relay.pin));
    let Ok(LogIn::NeedsCode(pending)) = second.log_in(EMAIL, PASSWORD).await else { panic!("no code asked for") };
    assert!(second.finish_log_in(&pending, "000000").await.is_err());
    assert!(matches!(socket::connect(&second).await, Err(socket::SocketError::SignedOut)));
    let recovery = |index: usize| added["recoveryCodes"][index].as_str().unwrap();
    let again = second.finish_log_in(&pending, recovery(0)).await.unwrap();
    assert_eq!(again.identity.public_key(), me.identity.public_key());
    second.step_up(recovery(1)).await.unwrap();

    // A new password signs in to the same key, and ends the other sessions.
    let next = "another long enough one";
    assert!(matches!(second.change_password(EMAIL, "not the password", next).await, Err(ApiError::WrongPassword)));
    second.change_password(EMAIL, PASSWORD, next).await.unwrap();
    assert_eq!(api.session().await.unwrap(), None);
    let third = relay.api(Some(relay.pin));
    assert!(third.log_in(EMAIL, PASSWORD).await.is_err());
    let Ok(LogIn::NeedsCode(pending)) = third.log_in(EMAIL, next).await else { panic!("no code asked for") };
    let after = third.finish_log_in(&pending, recovery(2)).await.unwrap();
    assert_eq!(after.identity.public_key(), me.identity.public_key());
    let sessions: Value = third.get("/api/sessions").await.unwrap();
    assert_eq!(sessions[0]["userAgent"], format!("Hawk/{} (Linux)", env!("CARGO_PKG_VERSION")));

    // A session kept from before still works, and one that's over says so.
    let token = second.token().unwrap().to_string();
    let kept = Api::new(RelayAddress::parse(&relay.address).unwrap(), Some(relay.pin), Some(token)).unwrap();
    assert!(kept.session().await.unwrap().is_some());
    second.log_out().await.unwrap();
    assert!(matches!(socket::connect(&kept).await, Err(socket::SocketError::SignedOut)));
    assert_eq!(kept.session().await.unwrap(), None);
    assert!(kept.token().is_none());
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a built relay in HAWK_RELAY_BIN"]
async fn the_relay_takes_what_who_may_signs() {
    let relay = Relay::start();
    let api = relay.api(Some(relay.pin));
    let me = sign_up(&relay, &api).await;
    let (_machine, code) = enroll(&relay, &api, &me.identity).await;
    let (_sender, mut receiver) = socket::connect(&api).await.unwrap();
    let Event::Snapshot { machines, .. } = next_event(&mut receiver).await else { panic!("no snapshot first") };
    let mut list = add(&api, &me.identity, &machines[0], &code).await;

    // Someone else, invited by the relay's admin.
    let invite: Value = api.post("/api/admin/invites", &json!({})).await.unwrap();
    let theirs = relay.api(Some(relay.pin));
    assert!(!theirs.invite(invite["token"].as_str().unwrap()).await.unwrap().grants_admin);
    // The admin's own is used up.
    assert!(matches!(theirs.invite(&relay.invite).await, Err(ApiError::DeadInvite)));
    let invite = invite["token"].as_str();
    let friend = theirs.sign_up(invite, "friend@example.com", PASSWORD, None).await.unwrap().done().unwrap();
    let person: Value = api.post("/api/users/lookup", &json!({ "email": "friend@example.com" })).await.unwrap();
    let key = person["publicKey"].as_str().unwrap();
    assert_eq!(key, to_base64(friend.identity.public_key()));

    let ends = Some(now() + 3600);
    let mut share = fleets::Share {
        id: fleets::new_id(),
        machine: machines[0].id.clone(),
        person: key.into(),
        address: "friend@example.com".into(),
        permissions: Permissions::parse(may::WATCH).unwrap(),
        from: None,
        until: None,
        once: true,
    };
    fleets::share(&api, &me.identity, &mut list, now(), &share).await.unwrap();
    // Only they, not whom it's with, may give more.
    let mut theirs_of_it = fleets::read(&theirs, &list.fleet.id, None, list.fleet.number).await.unwrap();
    assert_eq!(theirs_of_it, list);
    (share.permissions, share.until) = (Permissions::parse("screen.watch,screen.control").unwrap(), ends);
    let refused = fleets::share(&theirs, &friend.identity, &mut theirs_of_it, now(), &share).await;
    assert!(matches!(refused, Err(FleetError::Refused(_))), "{refused:?}");
    let forged = friend.identity.sign(list.fleet.next(key, now(), "remove-group", &[("id", &share.id)]));
    let path = format!("/api/fleets/{}/changes", list.fleet.id);
    assert!(theirs.submit(Method::POST, &path, &forged).await.is_err());
    // From a device that hasn't heard of the last change.
    let mut behind = List { fleet: Fleet::start(&list.first).unwrap(), first: list.first.clone() };
    behind.fleet.number = 1;
    fleets::change(&api, &me.identity, &mut behind, now(), "rename-fleet", &[("id", &list.fleet.id), ("name", "Home")])
        .await
        .unwrap();
    list = behind;
    fleets::share(&api, &me.identity, &mut list, now(), &share).await.unwrap();
    assert_eq!(fleets::shares(&list.fleet, &share.machine), [share.clone()]);

    let (_sender, mut seen) = socket::connect(&theirs).await.unwrap();
    let Event::Snapshot { machines: shared, .. } = next_event(&mut seen).await else { panic!("no snapshot first") };
    assert!(shared[0].permissions == share.permissions && shared[0].single_view && !shared[0].owner);
    assert_eq!(shared[0].access_expires_at, ends);
    trust::check(&friend.identity, &shared[0], &list.fleet, Some(me.identity.public_key())).unwrap();

    // With a second person for all that's large, more is only proposed.
    let rule = [("machines", "1"), ("hours", "24")];
    let made = fleets::change(&api, &me.identity, &mut list, now(), "second-person", &rule).await.unwrap();
    assert_eq!(made, Made::Now);
    let more = fleets::Share { permissions: Permissions::parse("power.lock").unwrap(), ..share.clone() };
    assert_eq!(fleets::share(&api, &me.identity, &mut list, now(), &more).await.unwrap(), Made::Proposed);
    assert_eq!(fleets::shares(&list.fleet, &share.machine), [share.clone()]);
    let number = list.fleet.number.to_string();
    let about = [("proposal", number.as_str())];
    let early = fleets::change(&api, &me.identity, &mut list, now(), "agree", &about).await;
    assert!(matches!(early, Err(FleetError::Refused(hawk_client::fleet::Refused::NotAllowed))), "{early:?}");
    fleets::change(&api, &me.identity, &mut list, now(), "drop", &about).await.unwrap();
    assert!(list.fleet.proposals.is_empty());

    fleets::change(&api, &me.identity, &mut list, now(), "remove-group", &[("id", &share.id)]).await.unwrap();
    assert_eq!(fleets::shares(&list.fleet, &share.machine), []);
    loop {
        if let Event::MachineRemoved { id } = next_event(&mut seen).await {
            break assert_eq!(id, share.machine);
        }
    }
    assert!(fleets::read(&theirs, &list.fleet.id, None, 0).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a built relay in HAWK_RELAY_BIN"]
async fn machines_add_themselves_with_one_file() {
    let relay = Relay::start_with(&[("HAWK_SETTINGS", "limits.machines=42")]);
    let api = relay.api(Some(relay.pin));
    let me = sign_up(&relay, &api).await.identity;
    let mut list = fleets::own(&api, &me, EMAIL, now()).await.unwrap();
    assert_eq!(fleets::relay_pin(&api, &list).await.unwrap(), Some(relay.pin.to_string()));
    let place = fleets::new_id();
    let top = list.fleet.id.clone();
    let inner = [("id", place.as_str()), ("name", "Classroom"), ("parent", &top)];
    fleets::change(&api, &me, &mut list, now(), "add-fleet", &inner).await.unwrap();
    let mut terms = fleets::KeyTerms { name: "Laptops".into(), into: place.clone(), machines: 30, until: now() + 3600 };
    let (key, _) = fleets::add_key(&api, &me, &mut list, now(), &terms).await.unwrap();

    // All at once.
    let join = |key: &Key, proves: &Key, name: String| {
        let (address, tls, texts) = (relay.address.clone(), relay.tls(), [key.to_string(), proves.to_string()]);
        async move {
            let [key, proves] = texts.map(|text| Key::parse(&text).unwrap());
            FakeMachine::join(&address, tls, (&key, &proves), &name).await
        }
    };
    let joining: Vec<_> = (0..30).map(|number| tokio::spawn(join(&key, &key, format!("PC-{number}")))).collect();
    let mut machines = Vec::new();
    for machine in joining {
        machines.push(tokio::time::timeout(Duration::from_secs(60), machine).await.unwrap().unwrap().unwrap());
    }
    list = fleets::read(&api, &top, None, 0).await.unwrap();
    assert_eq!(list.fleet.machines.len(), 30);
    for machine in &machines {
        let there = &list.fleet.machines[&machine.id];
        assert_eq!((&there.key, &there.fleet), (&machine.public_key(), &place));
    }
    // It's as many as it was for.
    assert!(join(&key, &key, "ONE-MORE".into()).await.is_none());
    let (_sender, mut receiver) = socket::connect(&api).await.unwrap();
    let Event::Snapshot { machines: shown, .. } = next_event(&mut receiver).await else { panic!("no snapshot first") };
    assert!(shown.len() == 30 && shown.iter().all(|machine| machine.fleet.as_ref() == Some(&top)));
    trust::check(&me, &shown[0], &list.fleet, Some(me.public_key())).unwrap();

    // Another key of the same fleet, which has to be held and not only known.
    terms = fleets::KeyTerms { name: "Desks".into(), into: top.clone(), machines: 30, ..terms };
    let (second, _) = fleets::add_key(&api, &me, &mut list, now(), &terms).await.unwrap();
    assert!(join(&second, &key, "KNOWS".into()).await.is_none());
    let one = join(&second, &second, "DESK".into()).await.unwrap();
    // Removed, it comes back with the same file.
    list = fleets::read(&api, &top, None, 0).await.unwrap();
    fleets::change(&api, &me, &mut list, now(), "remove-machine", &[("id", &one.id)]).await.unwrap();
    assert!(join(&second, &second, "DESK".into()).await.is_some());
    // Not past what the relay lets them have, and not once it's stopped.
    for number in 0..11 {
        assert!(join(&second, &second, format!("DESK-{number}")).await.is_some());
    }
    assert!(join(&second, &second, "TOO-MANY".into()).await.is_none());
    list = fleets::read(&api, &top, None, 0).await.unwrap();
    let (id, _) = list.fleet.keys.iter().find(|(_, key)| key.name == "Desks").unwrap();
    let id = id.clone();
    fleets::change(&api, &me, &mut list, now(), "remove-machine", &[("id", &machines[0].id)]).await.unwrap();
    fleets::change(&api, &me, &mut list, now(), "remove-key", &[("id", &id)]).await.unwrap();
    assert!(join(&second, &second, "STOPPED".into()).await.is_none());

    let events: Value = api.get("/api/audit").await.unwrap();
    let kinds = events.to_string();
    assert!(kinds.contains("enrollment_key_made") && kinds.contains("enrollment_key_stopped") && kinds.contains("Desks"));
}

/// What a company's relay was told at its install, made by its first
/// administrator's device.
#[tokio::test]
#[ignore = "needs a built relay in HAWK_RELAY_BIN"]
async fn the_first_administrator_makes_the_companys_fleet() {
    let relay = Relay::start_with(&[
        ("HAWK_COMPANY", "Example, Inc."),
        ("HAWK_SITES", "Paris, Lyon"),
        ("HAWK_FIRST_ADMIN", EMAIL),
        ("HAWK_START", "managed"),
        // Without a second factor to set up first.
        ("HAWK_SETTINGS", "security.two-factor=off"),
    ]);
    let api = relay.api(Some(relay.pin));
    let invite = api.invite(&relay.invite).await.unwrap();
    assert_eq!((invite.grants_admin, invite.email.as_deref()), (true, Some(EMAIL)));
    let other = api.sign_up(Some(&relay.invite), "kim@example.com", PASSWORD, None).await;
    assert!(matches!(other, Err(ApiError::Refused { status: 400, .. })));
    let me = sign_up(&relay, &api).await;
    let company = fleets::company(&api).await.unwrap().unwrap();
    assert_eq!((&*company.name, &*company.sites), ("Example, Inc.", &["Paris".to_owned(), "Lyon".to_owned()][..]));

    // Begun before, and stopped halfway: they had a fleet, with one of them.
    let mut list = fleets::own(&api, &me.identity, EMAIL, now()).await.unwrap();
    let top = list.fleet.id.clone();
    let paris = [("id", "paris"), ("name", "Paris"), ("parent", &*top)];
    fleets::change(&api, &me.identity, &mut list, now(), "add-fleet", &paris).await.unwrap();
    let list = fleets::set_up(&api, &me.identity, EMAIL, &company, now()).await.unwrap();
    let mut inside: Vec<_> = list.fleet.fleets.values().filter(|one| one.parent.is_some()).map(|one| &*one.name).collect();
    inside.sort_unstable();
    assert_eq!((&*list.fleet.id, &*list.fleet.fleets[&top].name, inside), (&*top, "Example, Inc.", vec!["Lyon", "Paris"]));
    assert_eq!(fleets::read(&api, &top, None, 0).await.unwrap(), list);
    assert_eq!(fleets::company(&api).await.unwrap(), None);
}

/// Without an invite, on a relay where people ask and are approved.
#[tokio::test]
#[ignore = "needs a built relay in HAWK_RELAY_BIN"]
async fn whoever_is_approved_can_sign_in() {
    let relay = Relay::start();
    let api = relay.api(Some(relay.pin));
    sign_up(&relay, &api).await;
    let theirs = relay.api(Some(relay.pin));
    let ask = async || theirs.sign_up(None, "kim@example.com", PASSWORD, Some("Kim, from work")).await;
    let joining = theirs.joining().await.unwrap();
    assert_eq!((joining.who, joining.operators), (Who::Invited, OperatorsSee { machines: false, actions: false }));
    assert!(matches!(ask().await, Err(ApiError::Refused { status: 403, .. })));

    api.submit(Method::PUT, "/api/admin/settings", &json!({ "joining.who": "approved" })).await.unwrap();
    api.submit(Method::PUT, "/api/admin/settings", &json!({ "operators.machines": "on" })).await.unwrap();
    let joining = theirs.joining().await.unwrap();
    assert_eq!((joining.who, joining.operators), (Who::Approved, OperatorsSee { machines: true, actions: false }));
    let Ok(SignUp::Waits(waits)) = ask().await else { panic!("in at once") };
    assert_eq!(waits, Waits { confirm: false, approval: true });
    assert!(theirs.token().is_none());
    let refused = theirs.log_in("kim@example.com", PASSWORD).await;
    assert!(matches!(refused, Err(ApiError::Refused { status: 403, .. })));

    let asking: Value = api.get("/api/admin/asking").await.unwrap();
    assert_eq!(asking["asking"][0]["note"], "Kim, from work");
    let path = format!("/api/admin/asking/{}", asking["asking"][0]["id"]);
    api.submit(Method::POST, &path, &json!({})).await.unwrap();
    // The key made when asking is there.
    assert!(matches!(theirs.log_in("kim@example.com", PASSWORD).await, Ok(LogIn::Done(_))));
}
