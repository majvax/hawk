//! A stand-in for a machine, as agent/windows/service behaves towards the relay:
//! for tests/relay.rs, and examples/fake-machine.rs to try an app on.

// Each of the two uses its own part of it.
#![allow(dead_code)]

use std::sync::Arc;

use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use hawk_client::account::Identity;
use hawk_client::crypto::{AesKey, counter_nonce, from_base64, hkdf, sha256, to_base64};
use hawk_client::enrollment::{Code, Key};
use hawk_client::statement::{self, Signed};
use ring::agreement::{ECDH_P256, EphemeralPrivateKey, UnparsedPublicKey, agree_ephemeral};
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{Connector, MaybeTlsStream, WebSocketStream, connect_async_tls_with_config};

/// The only stream key it ever has.
const STREAM_KEY_ID: u32 = 1;

pub struct FakeMachine {
    socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
    key: Identity,
    pub id: String,
    pub stream_key: [u8; 32],
    /// Whether it lets viewers at its shells.
    pub shells: bool,
    frames: u64,
}

/// A viewer it accepted, and the keys they share.
pub struct Viewer {
    pub id: u64,
    pub keys: Vec<[u8; 32]>,
}

impl FakeMachine {
    /// `relay` is its https:// or http:// address, and `code` a registered
    /// enrollment code.
    pub async fn enroll(relay: &str, tls: rustls::ClientConfig, code: &Code, hostname: &str) -> Self {
        let mut machine = Self::connect(relay, tls).await;
        let public = machine.key.public_key().to_vec();
        machine
            .say(json!({
                "type": "hello", "machine_id": hostname, "enroll_code_hash": code.hash(),
                "public_key": to_base64(&public), "key_storage": "software",
                "binding": code.machine_binding(&public), "protocol": 13, "sleep": true, "hibernate": true,
            }))
            .await;
        let nonce = from_base64(machine.hear("challenge").await["nonce"].as_str().unwrap()).unwrap();
        let proof = machine.sign_bytes(&[b"hawk-machine-auth-v1\0".as_slice(), &nonce].concat());
        machine.say(json!({ "type": "proof", "signature": proof })).await;
        let enrolled = machine.hear("enrolled").await;
        assert!(code.is_for(enrolled["fleet"]["statement"].as_str().unwrap(), enrolled["binding"].as_str().unwrap()));
        machine.id = enrolled["machine_id"].as_str().unwrap().to_owned();
        machine
    }

    /// Adds itself with an enrolment key. None if the relay hangs up. `proves`
    /// is the key it signs the challenge with.
    pub async fn join(
        relay: &str,
        tls: rustls::ClientConfig,
        (key, proves): (&Key, &Key),
        hostname: &str,
    ) -> Option<Self> {
        let mut machine = Self::connect(relay, tls).await;
        let public = machine.public_key();
        machine
            .say(json!({
                "type": "hello", "machine_id": hostname, "enroll_key": key.public(), "fleet": key.fleet,
                "public_key": public, "key_storage": "software", "protocol": 13, "sleep": true, "hibernate": true,
            }))
            .await;
        let (mut nonce, mut list) = (Vec::new(), Vec::<Signed>::new());
        loop {
            let message = machine.next().await?;
            match message["type"].as_str().unwrap() {
                "challenge" => {
                    nonce = from_base64(message["nonce"].as_str().unwrap()).unwrap();
                    let challenge = [b"hawk-machine-auth-v1\0".as_slice(), &nonce].concat();
                    let (proof, with) = (machine.sign_bytes(&challenge), proves.sign_bytes(&challenge));
                    machine.say(json!({ "type": "proof", "signature": proof, "key_signature": with })).await;
                }
                "fleet_changes" => {
                    list.extend(serde_json::from_value::<Vec<Signed>>(message["changes"].clone()).unwrap());
                }
                "join" => {
                    let id = message["machine_id"].as_str().unwrap();
                    let change = key.join(&list, id, &public, message["time"].as_i64().unwrap()).unwrap();
                    machine
                        .say(json!({ "type": "join", "statement": change.statement, "signature": change.signature }))
                        .await;
                }
                "enrolled" => {
                    assert!(!nonce.is_empty() && message["binding"].is_null());
                    assert_eq!(message["fleet"]["statement"], list[0].statement);
                    machine.id = message["machine_id"].as_str().unwrap().to_owned();
                    return Some(machine);
                }
                other => panic!("a {other} while joining"),
            }
        }
    }

    async fn connect(relay: &str, tls: rustls::ClientConfig) -> Self {
        let url = format!("{}/v1/ws", relay.replacen("http", "ws", 1));
        let connector = Connector::Rustls(Arc::new(tls));
        let (socket, _) = connect_async_tls_with_config(url, None, true, Some(connector)).await.unwrap();
        Self {
            socket,
            key: Identity::generate(),
            id: String::new(),
            stream_key: hawk_client::crypto::random(),
            shells: false,
            frames: 0,
        }
    }

    pub fn public_key(&self) -> String {
        to_base64(self.key.public_key())
    }

    fn sign_bytes(&self, message: &[u8]) -> String {
        let random = SystemRandom::new();
        let key = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, self.key.to_pkcs8(), &random).unwrap();
        to_base64(key.sign(&random, message).unwrap().as_ref())
    }

    pub async fn say(&mut self, message: Value) {
        self.socket.send(Message::Text(message.to_string().into())).await.unwrap();
    }

    /// The next message; None once the relay is gone. Dropping the future
    /// loses nothing.
    pub async fn next(&mut self) -> Option<Value> {
        loop {
            if let Message::Text(text) = self.socket.next().await?.ok()? {
                return Some(serde_json::from_str(&text).unwrap());
            }
        }
    }

    /// The next message of this type, skipping others.
    pub async fn hear(&mut self, kind: &str) -> Value {
        let waiting = async {
            loop {
                let message = self.next().await.expect("the relay hung up");
                if message["type"] == kind {
                    return message;
                }
            }
        };
        let limit = std::time::Duration::from_secs(10);
        tokio::time::timeout(limit, waiting).await.unwrap_or_else(|_| panic!("no {kind} within 10 seconds"))
    }

    /// Lets in whoever sent this `viewer_join`, as the owner.
    pub async fn accept(&mut self, join: &Value) -> Viewer {
        let request = join["statement"].as_str().unwrap();
        let fields = statement::parse(request, "hawk-join-v1").unwrap();
        assert_eq!(fields["machine"], self.id);
        let viewer_key = from_base64(fields["viewer"]).unwrap();
        assert!(statement::verify(&viewer_key, request, join["signature"].as_str().unwrap()));
        let exchange = EphemeralPrivateKey::generate(&ECDH_P256, &SystemRandom::new()).unwrap();
        let hash = sha256(request.as_bytes());
        let answer = self.key.sign(statement::build(
            "hawk-accept-v1",
            &[
                ("machine", &self.id),
                ("join", &to_base64(&hash)),
                ("permissions", "*,*@*"),
                ("ephemeral", &to_base64(exchange.compute_public_key().unwrap().as_ref())),
            ],
        ));
        let peer = UnparsedPublicKey::new(&ECDH_P256, from_base64(fields["ephemeral"]).unwrap());
        let keys = agree_ephemeral(exchange, &peer, |shared| hkdf::<288>(shared, &hash, "hawk-session-v1")).unwrap();
        let keys: Vec<[u8; 32]> = keys.chunks(32).map(|key| key.try_into().unwrap()).collect();
        let stream_key = [STREAM_KEY_ID.to_be_bytes().as_slice(), &self.stream_key].concat();
        let wrapped = AesKey::new(&keys[1]).seal(&stream_key, b"hawk-stream-key-v1");
        let id = join["viewer"].as_u64().unwrap();
        self.say(json!({
            "type": "viewer_accept", "viewer": id, "statement": answer.statement, "signature": answer.signature,
            "wrapped_key": to_base64(&wrapped), "clipboard": "sync", "clipboard_images": true, "files": true,
            "analytics": true, "shell": self.shells,
        }))
        .await;
        Viewer { id, keys }
    }

    /// `picture` is an H.264 access unit, `timestamp` in microseconds.
    pub async fn send_frame(&mut self, keyframe: bool, timestamp: i64, picture: &[u8]) {
        self.send(u8::from(keyframe), timestamp, picture).await;
    }

    /// `packet` is 20 ms of Opus.
    #[allow(dead_code)] // Only by the pretend machine.
    pub async fn send_sound(&mut self, timestamp: i64, packet: &[u8]) {
        self.send(2, timestamp, packet).await;
    }

    async fn send(&mut self, flags: u8, timestamp: i64, data: &[u8]) {
        self.frames += 1;
        let mut frame = vec![2, flags];
        frame.extend_from_slice(&timestamp.to_le_bytes());
        frame.extend_from_slice(&STREAM_KEY_ID.to_be_bytes());
        let nonce = counter_nonce(self.frames);
        let sealed = AesKey::new(&self.stream_key).encrypt(nonce, data, &frame);
        frame.extend_from_slice(&nonce);
        frame.extend_from_slice(&sealed);
        self.socket.send(Message::Binary(Bytes::from(frame))).await.unwrap();
    }
}

impl Viewer {
    /// Text of the machine's clipboard, for the viewer who asked. `counter`
    /// goes up by one each time.
    #[allow(dead_code)] // Only by the pretend machine.
    pub fn seal_clipboard(&self, counter: u64, text: &[u8]) -> String {
        self.seal(2, counter, &[b"\x03", text].concat(), b"hawk-clipboard-v1")
    }

    /// A message of the file channel (agent/windows/service/files.hpp). `counter`
    /// is its own.
    #[allow(dead_code)] // Only by the pretend machine.
    pub fn seal_file(&self, counter: u64, op: u8, header: &Value, data: &[u8]) -> String {
        self.seal_message(3, counter, b"hawk-file-v1", op, header, data)
    }

    /// The same of the metrics channel (agent/windows/service/metrics.hpp).
    #[allow(dead_code)] // Only by the pretend machine.
    pub fn seal_metrics(&self, counter: u64, op: u8, header: &Value, data: &[u8]) -> String {
        self.seal_message(5, counter, b"hawk-metrics-v1", op, header, data)
    }

    /// The same of the shell channel (agent/windows/service/shell.hpp and scripts.hpp).
    #[allow(dead_code)] // Only by the tests.
    pub fn seal_shell(&self, counter: u64, op: u8, header: &Value, data: &[u8]) -> String {
        self.seal_message(4, counter, b"hawk-shell-v1", op, header, data)
    }

    /// A chunk of its clipboard's picture.
    #[allow(dead_code)] // Only by the pretend machine.
    pub fn seal_picture(&self, counter: u64, header: &Value, data: &[u8]) -> String {
        self.seal_message(8, counter, b"hawk-clipboard-image-v1", 17, header, data)
    }

    /// How a paste of one is going. `counter` is the clipboard's.
    #[allow(dead_code)] // Only by the pretend machine.
    pub fn seal_picture_reply(&self, counter: u64, op: u8, header: &Value) -> String {
        self.seal_message(2, counter, b"hawk-clipboard-image-reply-v1", op, header, &[])
    }

    /// The devices it can play on, in the header.
    #[allow(dead_code)] // Only by the pretend machine.
    pub fn seal_outputs(&self, counter: u64, outputs: &Value) -> String {
        self.seal_message(6, counter, b"hawk-audio-v1", 0, outputs, &[])
    }

    /// The whole config, in the header.
    #[allow(dead_code)] // Only by the pretend machine.
    pub fn seal_config(&self, counter: u64, config: &Value) -> String {
        self.seal_message(7, counter, b"hawk-config-v1", 1, config, &[])
    }

    /// `counter` is the clipboard's.
    #[allow(dead_code)] // Only by the pretend machine.
    pub fn seal_process_ended(&self, counter: u64, ended: bool, about: &Value) -> String {
        let plain = [&[if ended { 1 } else { 2 }], about.to_string().as_bytes()].concat();
        self.seal(2, counter, &plain, b"hawk-end-process-v1")
    }

    fn seal_message(&self, key: usize, counter: u64, kind: &[u8], op: u8, header: &Value, data: &[u8]) -> String {
        let header = header.to_string();
        let length = u16::try_from(header.len()).unwrap().to_be_bytes();
        self.seal(key, counter, &[&[op], length.as_slice(), header.as_bytes(), data].concat(), kind)
    }

    fn seal(&self, key: usize, counter: u64, plain: &[u8], kind: &[u8]) -> String {
        let sealed = AesKey::new(&self.keys[key]).encrypt(counter_nonce(counter), plain, kind);
        to_base64(&[counter.to_be_bytes().as_slice(), &sealed].concat())
    }

    /// The input event in an `input` message.
    pub fn open_input(&self, message: &Value) -> Vec<u8> {
        self.open(message, b"hawk-input-v1")
    }

    /// Any of this viewer's sealed requests, by what it was sealed as.
    pub fn open(&self, message: &Value, kind: &[u8]) -> Vec<u8> {
        let sealed = from_base64(message["sealed"].as_str().unwrap()).unwrap();
        let (counter, sealed) = sealed.split_first_chunk::<8>().unwrap();
        let nonce = counter_nonce(u64::from_be_bytes(*counter));
        AesKey::new(&self.keys[0]).decrypt(nonce, sealed, kind).unwrap()
    }
}
