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

use bytes::Bytes;
use hawk_client::account::Identity;
use hawk_client::api::{Api, ApiError, Compatibility, LogIn, RelayAddress};
use hawk_client::client::{Client, News, Settings};
use hawk_client::crypto::{self, AesKey, counter_nonce, from_base64, hkdf, hmac, sha256, to_base64};
use hawk_client::protocol::{Command, Event, InputEvent, Machine};
use hawk_client::socket::{self, Incoming, Receiver};
use hawk_client::tls::Pin;
use hawk_client::view::{Update, View};
use hawk_client::{statement, trust};
use futures_util::{SinkExt, StreamExt};
use reqwest::Method;
use ring::agreement::{ECDH_P256, EphemeralPrivateKey, UnparsedPublicKey, agree_ephemeral};
use ring::rand::SystemRandom;
use rustls::pki_types::CertificateDer;
use serde_json::{Value, json};
use tokio::net::TcpStream as AsyncTcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{Connector, MaybeTlsStream, WebSocketStream, connect_async_tls_with_config};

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
        let binary = std::env::var("HAWK_RELAY_BIN").expect("set HAWK_RELAY_BIN to a built hawk-relay");
        // Cargo runs tests in the package's folder, but people give paths
        // from the workspace's.
        let binary = PathBuf::from("..").join(binary);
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

    fn api(&self, pin: Option<Pin>) -> Api {
        Api::new(RelayAddress::parse(&self.address).unwrap(), pin, None).unwrap()
    }
}

/// The machine's end, as machine/service does it.
struct FakeMachine {
    socket: WebSocketStream<MaybeTlsStream<AsyncTcpStream>>,
    key: Identity,
    id: String,
}

impl FakeMachine {
    async fn enroll(relay: &Relay, code: &str) -> Self {
        let mut roots = rustls::RootCertStore::empty();
        roots.add(relay.certificate.clone()).unwrap();
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let tls = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
        let url = format!("{}/v1/ws", relay.address.replacen("https", "wss", 1));
        let (socket, _) =
            connect_async_tls_with_config(url, None, true, Some(Connector::Rustls(Arc::new(tls)))).await.unwrap();
        let mut machine = Self { socket, key: Identity::generate(), id: String::new() };
        let public = machine.key.public_key().to_vec();
        machine
            .say(json!({
                "type": "hello", "machine_id": "TEST-PC", "enroll_code_hash": to_base64(&sha256(code.as_bytes())),
                "public_key": to_base64(&public), "key_storage": "software",
                "binding": to_base64(&binding(code, "hawk-enroll-machine-v1\0", &public)), "protocol": 11,
            }))
            .await;
        let nonce = from_base64(machine.hear("challenge").await["nonce"].as_str().unwrap()).unwrap();
        // Signed as a statement would be: the same bytes, the same key.
        let proof = machine.sign_bytes(&[b"hawk-machine-auth-v1\0".as_slice(), &nonce].concat());
        machine.say(json!({ "type": "proof", "signature": proof })).await;
        machine.id = machine.hear("enrolled").await["machine_id"].as_str().unwrap().to_owned();
        machine
    }

    fn sign_bytes(&self, message: &[u8]) -> String {
        use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair};
        let random = SystemRandom::new();
        let key = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, self.key.to_pkcs8(), &random).unwrap();
        to_base64(key.sign(&random, message).unwrap().as_ref())
    }

    async fn say(&mut self, message: Value) {
        self.socket.send(Message::Text(message.to_string().into())).await.unwrap();
    }

    /// The next message of this type, skipping others.
    async fn hear(&mut self, kind: &str) -> Value {
        soon(async {
            loop {
                if let Message::Text(text) = self.socket.next().await.unwrap().unwrap() {
                    let message: Value = serde_json::from_str(&text).unwrap();
                    if message["type"] == kind {
                        return message;
                    }
                }
            }
        })
        .await
    }

    /// Answers a join; gives back the session's keys.
    async fn accept(&mut self, stream_key: &[u8; 32]) -> (u64, Vec<[u8; 32]>) {
        let join = self.hear("viewer_join").await;
        let request = join["statement"].as_str().unwrap();
        let fields = statement::parse(request, "hawk-join-v1").unwrap();
        assert_eq!(fields["machine"], self.id);
        assert!(statement::verify(&from_base64(fields["viewer"]).unwrap(), request, join["signature"].as_str().unwrap()));
        let exchange = EphemeralPrivateKey::generate(&ECDH_P256, &SystemRandom::new()).unwrap();
        let hash = sha256(request.as_bytes());
        let answer = self.key.sign(statement::build(
            "hawk-accept-v1",
            &[
                ("machine", &self.id),
                ("join", &to_base64(&hash)),
                ("role", "owner"),
                ("ephemeral", &to_base64(exchange.compute_public_key().unwrap().as_ref())),
            ],
        ));
        let peer = UnparsedPublicKey::new(&ECDH_P256, from_base64(fields["ephemeral"]).unwrap());
        let keys = agree_ephemeral(exchange, &peer, |shared| hkdf::<288>(shared, &hash, "hawk-session-v1")).unwrap();
        let keys: Vec<[u8; 32]> = keys.chunks(32).map(|key| key.try_into().unwrap()).collect();
        let wrapped = AesKey::new(&keys[1]).seal(&[&[0, 0, 0, 1], stream_key.as_slice()].concat(), b"hawk-stream-key-v1");
        let viewer = join["viewer"].as_u64().unwrap();
        self.say(json!({
            "type": "viewer_accept", "viewer": viewer, "statement": answer.statement, "signature": answer.signature,
            "wrapped_key": to_base64(&wrapped), "clipboard": "sync", "files": true,
        }))
        .await;
        (viewer, keys)
    }

    async fn send_keyframe(&mut self, stream_key: &[u8; 32], picture: &[u8]) {
        let mut frame = vec![2, 1];
        frame.extend_from_slice(&123_456_i64.to_le_bytes());
        frame.extend_from_slice(&1_u32.to_be_bytes());
        let nonce = counter_nonce(1);
        let sealed = AesKey::new(stream_key).encrypt(nonce, picture, &frame);
        frame.extend_from_slice(&nonce);
        frame.extend_from_slice(&sealed);
        self.socket.send(Message::Binary(Bytes::from(frame))).await.unwrap();
    }
}

fn binding(code: &str, context: &str, public_key: &[u8]) -> [u8; 32] {
    let key = hkdf::<32>(code.as_bytes(), &[], "hawk-enroll-v1");
    hmac(key.as_slice(), &[context.as_bytes(), public_key].concat())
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

async fn enroll(relay: &Relay, api: &Api, owner: &Identity) -> FakeMachine {
    let code = "0123456789ABCDEFGHJKMNPQR";
    let owner_binding = binding(code, "hawk-enroll-owner-v1\0", owner.public_key());
    let registered: Value = api
        .post(
            "/api/machines/enroll",
            &json!({ "codeHash": to_base64(&sha256(code.as_bytes())), "ownerBinding": to_base64(&owner_binding) }),
        )
        .await
        .unwrap();
    assert_eq!(registered["relayPin"], relay.pin.to_string());
    FakeMachine::enroll(relay, code).await
}

async fn endorse(api: &Api, owner: &Identity, machine: &Machine) {
    let endorsement = owner.sign(statement::machine(&machine.id, machine.public_key.as_ref().unwrap()));
    let path = format!("/api/machines/{}/endorsement", machine.id);
    api.submit(Method::POST, &path, &json!({ "signature": endorsement.signature })).await.unwrap();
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
                    let mut relay = AsyncTcpStream::connect(("127.0.0.1", relay_port)).await.unwrap();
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

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a built relay in HAWK_RELAY_BIN"]
async fn a_cut_link_comes_back_with_its_view() {
    let relay = Relay::start();
    let link = Link::to(&relay).await;
    let address = RelayAddress::parse(&format!("https://localhost:{}", link.port)).unwrap();
    let api = Arc::new(Api::new(address, Some(relay.pin), None).unwrap());
    api.sign_up(&relay.invite, EMAIL, PASSWORD).await.unwrap();
    let Ok(LogIn::Done(me)) = api.log_in(EMAIL, PASSWORD).await else { panic!("sign-in failed") };
    let mut machine = enroll(&relay, &api, &me.identity).await;
    let owner = Identity::from_pkcs8(me.identity.to_pkcs8(), me.identity.public_key()).unwrap();
    let (client, mut told) = Client::start(Arc::clone(&api), me.identity, Settings::default());
    let mine = news(&mut told, |news| if let News::Machines(mut all) = news { all.pop() } else { None }).await;
    endorse(&api, &owner, &mine).await;
    client.watch(&machine.id);

    for picture in [b"before", b"after!"] {
        let stream_key = crypto::random();
        let (_, keys) = machine.accept(&stream_key).await;
        machine.send_keyframe(&stream_key, picture).await;
        let shown = news(&mut told, |news| if let News::Frame(frame) = news { Some(frame.data) } else { None }).await;
        assert_eq!(shown, picture);
        client.act(|view| view.input(&InputEvent::Key { code: "KeyA".into(), down: true })).await.unwrap();
        let sealed = from_base64(machine.hear("input").await["sealed"].as_str().unwrap()).unwrap();
        assert!(AesKey::new(&keys[0]).decrypt(counter_nonce(1), &sealed[8..], b"hawk-input-v1").is_ok());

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
async fn a_client_signs_in_and_views_a_machine() {
    let relay = Relay::start();

    // Neither an unknown certificate nor another key's pin is let through.
    for pin in [None, Pin::parse(&to_base64(&[1; 32]))] {
        assert!(matches!(relay.api(pin).compatibility().await, Err(ApiError::Network(_))));
    }

    let api = relay.api(Some(relay.pin));
    assert_eq!(api.compatibility().await.unwrap(), Compatibility::Same);
    assert_eq!(api.session().await.unwrap(), None);
    api.sign_up(&relay.invite, EMAIL, PASSWORD).await.unwrap();
    api.log_out().await.unwrap();
    assert!(api.token().is_none());

    let wrong = api.log_in(EMAIL, "not the password").await;
    assert!(matches!(wrong, Err(ApiError::Refused { status: 400, .. })));
    let Ok(LogIn::Done(me)) = api.log_in(&EMAIL.to_uppercase(), PASSWORD).await else { panic!("sign-in failed") };
    assert_eq!(api.session().await.unwrap().unwrap().email, EMAIL);

    // Enroll the machine and vouch for its key.
    let mut machine = enroll(&relay, &api, &me.identity).await;

    let (mut sender, mut receiver) = socket::connect(&api).await.unwrap();
    let Event::Snapshot { machines } = next_event(&mut receiver).await else { panic!("no snapshot first") };
    assert_eq!((machines[0].hostname.as_str(), machines[0].online), ("TEST-PC", true));
    assert_eq!(trust::check(&me.identity, &machines[0], None), Err(trust::TrustError::Unendorsed));
    endorse(&api, &me.identity, &machines[0]).await;
    let endorsed: Machine = loop {
        match next_event(&mut receiver).await {
            Event::MachineUpdated { machine } if machine.endorsement.is_some() => break *machine,
            _ => {}
        }
    };

    // Watch it. The frame is sent right behind the answer.
    let trusted = trust::check(&me.identity, &endorsed, None).unwrap();
    let (mut view, join) = View::start(&me.identity, trusted);
    assert!(view.input(&InputEvent::MouseMove { x: 0.0, y: 0.0 }).is_err());
    sender.send(&join).await.unwrap();
    let stream_key = crypto::random();
    let (viewer, keys) = machine.accept(&stream_key).await;
    machine.send_keyframe(&stream_key, b"a picture").await;
    let accepted = update_where(&mut receiver, &mut view, |update| matches!(update, Update::Accepted { .. })).await;
    let Update::Accepted { role, answer } = accepted else { unreachable!() };
    assert!(role.can_control() && answer.files && !answer.shell);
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
    for (number, event) in InputEvent::text("hello from the native client").iter().enumerate() {
        sender.send(&view.input(event).unwrap()).await.unwrap();
        let heard = machine.hear("input").await;
        assert_eq!(heard["viewer"], viewer);
        let sealed = from_base64(heard["sealed"].as_str().unwrap()).unwrap();
        let nonce = counter_nonce(number as u64 + 1);
        assert_eq!(sealed[..8], nonce[..8]);
        let plain = AesKey::new(&keys[0]).decrypt(nonce, &sealed[8..], b"hawk-input-v1").unwrap();
        assert_eq!(plain, serde_json::to_vec(event).unwrap());
    }

    // The machine's clipboard, and a ping.
    let sealed = AesKey::new(&keys[2]).encrypt(counter_nonce(1), b"\x04copied", b"hawk-clipboard-v1");
    let sealed = to_base64(&[1_u64.to_be_bytes().as_slice(), &sealed].concat());
    machine.say(json!({ "type": "clipboard", "viewer": viewer, "sealed": sealed })).await;
    let copied = update_where(&mut receiver, &mut view, |update| matches!(update, Update::Clipboard { .. })).await;
    assert_eq!(copied, Update::Clipboard { text: "copied".into(), pushed: true });
    sender.send(&Command::ping(view.machine_id(), "42")).await.unwrap();
    let nonce = machine.hear("ping").await["nonce"].clone();
    machine.say(json!({ "type": "pong", "viewer": viewer, "nonce": nonce })).await;
    update_where(&mut receiver, &mut view, |update| *update == Update::Pong("42".into())).await;

    sender.send(&view.stop()).await.unwrap();
    machine.hear("viewer_left").await;

    // With a second factor, signing in asks for a code.
    let setup: Value = api.post("/api/account/mfa/totp/setup", &json!({})).await.unwrap();
    let secret = setup["secret"].as_str().unwrap();
    let added: Value = api
        .post("/api/account/mfa/totp", &json!({
            "secret": secret, "code": totp(secret), "label": "test",
            "password": hawk_client::account::stretch(PASSWORD, EMAIL, 600_000.try_into().unwrap()).auth_key.as_str(),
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

    // A session kept from before still works, and one that's over says so.
    let token = second.token().unwrap().to_string();
    let kept = Api::new(RelayAddress::parse(&relay.address).unwrap(), Some(relay.pin), Some(token)).unwrap();
    assert!(kept.session().await.unwrap().is_some());
    second.log_out().await.unwrap();
    assert!(matches!(socket::connect(&kept).await, Err(socket::SocketError::SignedOut)));
    assert_eq!(kept.session().await.unwrap(), None);
    assert!(kept.token().is_none());
}
