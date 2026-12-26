//! The viewers on one connection to the relay, and the keys each shares with
//! this machine. What the relay carries is sealed on both ends; the formats
//! are docs/003-encryption.md's.

use std::collections::HashMap;

use hawk_client::account::Identity;
use hawk_client::crypto::{
    AesKey, counter_nonce, fingerprint, from_base64, hkdf, is_public_key, random, sha256, to_base64,
};
use hawk_client::statement::{self, Signed};
use ring::agreement::{ECDH_P256, EphemeralPrivateKey, UnparsedPublicKey, agree_ephemeral};
use ring::rand::SystemRandom;
use serde::Deserialize;
use serde::de::IgnoredAny;
use serde_json::{Value, json};

use crate::access::{Access, Admission};

const SHELL: &[u8] = b"hawk-shell-v1";
pub const INPUT: &[u8] = b"hawk-input-v1";
pub const QUALITY: &[u8] = b"hawk-quality-v1";
pub const DISPLAY: &[u8] = b"hawk-display-v1";

/// What the pictures are sealed under, for everyone watching.
struct StreamKey {
    id: u32,
    raw: [u8; 32],
    key: AesKey,
    /// The nonces' counter.
    frames: u64,
}

impl StreamKey {
    fn new(id: u32) -> Self {
        let raw = random();
        Self { id, raw, key: AesKey::new(&raw), frames: 0 }
    }
}

/// A shell message, either way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub op: u8,
    /// JSON.
    pub header: Vec<u8>,
    pub data: Vec<u8>,
}

struct Viewer {
    admission: Admission,
    /// Opens what the viewer sends.
    requests: AesKey,
    last_request: u64,
    /// Wraps the stream's key.
    wrap: AesKey,
    /// Seals the shells' side.
    replies: AesKey,
    last_reply: u64,
}

impl Viewer {
    /// A dev share has shells, and no screen.
    fn may_watch(&self) -> bool {
        self.admission.role != "dev"
    }

    fn may_control(&self) -> bool {
        matches!(self.admission.role, "owner" | "control")
    }

    /// The stream's key, for this viewer's eyes only.
    fn wrap(&self, stream: &StreamKey) -> String {
        to_base64(&self.wrap.seal(&[stream.id.to_be_bytes().as_slice(), &stream.raw].concat(), b"hawk-stream-key-v1"))
    }
}

#[derive(Default)]
pub struct Hub {
    viewers: HashMap<u64, Viewer>,
    /// None when there's no screen to watch.
    stream: Option<StreamKey>,
}

impl Hub {
    pub fn new(screen: bool) -> Self {
        Self { viewers: HashMap::new(), stream: screen.then(|| StreamKey::new(1)) }
    }

    pub fn is_empty(&self) -> bool {
        self.viewers.is_empty()
    }

    /// Whether anyone here watches the screen.
    pub fn watched(&self) -> bool {
        self.stream.is_some() && self.viewers.values().any(Viewer::may_watch)
    }

    /// Moves whoever still watches to a new key, once someone who had the
    /// old one is gone. To be told before the next picture is sealed.
    pub fn rekey(&mut self) -> Vec<Value> {
        let Some(stream) = &mut self.stream else { return Vec::new() };
        *stream = StreamKey::new(stream.id.wrapping_add(1));
        self.viewers
            .iter()
            .filter(|(_, viewer)| viewer.may_watch())
            .map(|(id, viewer)| json!({ "type": "stream_key", "viewer": id, "wrapped_key": viewer.wrap(stream) }))
            .collect()
    }

    /// A picture for everyone watching (docs/003-encryption.md).
    pub fn seal_picture(&mut self, keyframe: bool, time: i64, picture: &[u8]) -> Option<Vec<u8>> {
        let stream = self.stream.as_mut()?;
        stream.frames += 1;
        let mut frame = vec![2, u8::from(keyframe)];
        frame.extend(time.to_le_bytes());
        frame.extend(stream.id.to_be_bytes());
        let nonce = counter_nonce(stream.frames);
        let sealed = stream.key.encrypt(nonce, picture, &frame);
        frame.extend(nonce);
        frame.extend(sealed);
        Some(frame)
    }

    /// Lets a viewer in, or doesn't: what to answer, and whether `access`
    /// has something new to save.
    pub fn join(
        &mut self,
        machine: (&str, &Identity, &str),
        access: &mut Access,
        viewer: u64,
        request: &Signed,
        grant: Option<&Signed>,
        now: i64,
    ) -> (Value, bool) {
        match self.admit(machine, access, viewer, request, grant, now) {
            Ok((answer, news)) => (answer, news),
            Err(reason) => (reject(viewer, reason), false),
        }
    }

    fn admit(
        &mut self,
        (machine, key, owner_key): (&str, &Identity, &str),
        access: &mut Access,
        viewer: u64,
        request: &Signed,
        grant: Option<&Signed>,
        now: i64,
    ) -> Result<(Value, bool), &'static str> {
        // Whoever asks again starts over, let in or not.
        self.viewers.remove(&viewer);
        let fields = statement::parse(&request.statement, "hawk-join-v1")
            .filter(|fields| fields.get("machine") == Some(&machine))
            .ok_or("malformed join request")?;
        let public_key =
            |name| fields.get(name).and_then(|text| from_base64(text).ok()).filter(|bytes| is_public_key(bytes));
        let (Some(viewer_key), Some(ephemeral)) = (public_key("viewer"), public_key("ephemeral")) else {
            return Err("malformed join request");
        };
        if !statement::verify(&viewer_key, &request.statement, &request.signature) {
            return Err("the join request isn't signed by its viewer");
        }
        let (admission, news) = access.admit(machine, owner_key, fields["viewer"], grant, now)?;

        let exchange =
            EphemeralPrivateKey::generate(&ECDH_P256, &SystemRandom::new()).map_err(|_| "key exchange failed")?;
        let public = exchange.compute_public_key().map_err(|_| "key exchange failed")?;
        let hash = sha256(request.statement.as_bytes());
        // Nine keys of 32 bytes, of which this needs three.
        let keys = agree_ephemeral(exchange, &UnparsedPublicKey::new(&ECDH_P256, ephemeral), |shared| {
            hkdf::<288>(shared, &hash, "hawk-session-v1")
        })
        .map_err(|_| "key exchange failed")?;
        let nth = |n: usize| AesKey::new(keys[n * 32..][..32].try_into().expect("32 bytes"));
        let answer = key.sign(statement::build(
            "hawk-accept-v1",
            &[
                ("machine", machine),
                ("join", &to_base64(&hash)),
                ("ephemeral", &to_base64(public.as_ref())),
                ("role", admission.role),
            ],
        ));
        tracing::info!("viewer {viewer} ({}) let in as {}", fingerprint(&viewer_key), admission.role);
        let session =
            Viewer { admission, requests: nth(0), last_request: 0, wrap: nth(1), replies: nth(4), last_reply: 0 };
        let wrapped = self.stream.as_ref().filter(|_| session.may_watch()).map(|stream| session.wrap(stream));
        self.viewers.insert(viewer, session);
        let accept = json!({
            "type": "viewer_accept", "viewer": viewer, "statement": answer.statement, "signature": answer.signature,
            "wrapped_key": wrapped.unwrap_or_default(), "clipboard": "off", "files": false, "analytics": false, "shell": true,
        });
        Ok((accept, news))
    }

    pub fn leave(&mut self, viewer: u64) -> Option<Admission> {
        self.viewers.remove(&viewer).map(|viewer| viewer.admission)
    }

    /// Turns away everyone who may no longer stay, and what to tell the relay.
    pub fn turn_away(&mut self, access: &Access, now: i64) -> Vec<(u64, Value)> {
        let mut refused = Vec::new();
        self.viewers.retain(|id, viewer| match access.ended(&viewer.admission, now) {
            Some(reason) => {
                refused.push((*id, reject(*id, reason)));
                false
            }
            None => true,
        });
        refused
    }

    pub fn admission(&self, viewer: u64) -> Option<&Admission> {
        self.viewers.get(&viewer).map(|viewer| &viewer.admission)
    }

    /// What someone who may control this machine sealed as `kind`.
    pub fn open_control(&mut self, viewer: u64, sealed: &str, kind: &[u8]) -> Option<Vec<u8>> {
        self.viewers.get(&viewer).filter(|viewer| viewer.may_control())?;
        self.open_as(viewer, sealed, kind)
    }

    /// What a viewer sealed, if it's genuine and newer than the last: the
    /// relay can't make one, change one, or send one twice.
    fn open_as(&mut self, viewer: u64, sealed: &str, kind: &[u8]) -> Option<Vec<u8>> {
        let viewer = self.viewers.get_mut(&viewer)?;
        let sealed = from_base64(sealed).ok()?;
        let (counter, sealed) = sealed.split_first_chunk::<8>()?;
        let counter = u64::from_be_bytes(*counter);
        if counter <= viewer.last_request {
            return None;
        }
        let plain = viewer.requests.decrypt(counter_nonce(counter), sealed, kind).ok()?;
        viewer.last_request = counter;
        Some(plain)
    }

    /// A viewer's shell message.
    pub fn open(&mut self, viewer: u64, sealed: &str) -> Option<Message> {
        let plain = self.open_as(viewer, sealed, SHELL)?;
        let (&[op, high, low], rest) = plain.split_first_chunk::<3>()?;
        let (header, data) = rest.split_at_checked(usize::from(u16::from_be_bytes([high, low])))?;
        Some(Message { op, header: header.to_vec(), data: data.to_vec() })
    }

    /// The other way; None if the viewer isn't here any more. Send them in
    /// the order they were sealed.
    pub fn seal(&mut self, viewer: u64, message: &Message) -> Option<Value> {
        let session = self.viewers.get_mut(&viewer)?;
        let length = u16::try_from(message.header.len()).ok()?;
        session.last_reply += 1;
        let counter = session.last_reply;
        let plain = [&[message.op], length.to_be_bytes().as_slice(), &message.header, &message.data].concat();
        let sealed = session.replies.encrypt(counter_nonce(counter), &plain, SHELL);
        let sealed = to_base64(&[counter.to_be_bytes().as_slice(), &sealed].concat());
        Some(json!({ "type": "shell", "viewer": viewer, "sealed": sealed }))
    }
}

fn reject(viewer: u64, reason: &str) -> Value {
    tracing::info!("viewer {viewer} refused: {reason}");
    json!({ "type": "viewer_reject", "viewer": viewer, "reason": reason })
}

/// What the relay says to a machine, as far as this one listens.
#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Command {
    Challenge { nonce: String },
    Enrolled { machine_id: String, owner_key: String, owner_binding: String },
    ViewerJoin { viewer: u64, statement: String, signature: String, grant: Option<Signed> },
    ViewerLeft { viewer: u64 },
    Shell { viewer: u64, sealed: String },
    StartCapture {},
    StopCapture {},
    Input { viewer: u64, sealed: String },
    /// Another preset for the stream.
    Quality { viewer: u64, sealed: String },
    /// Another display to show.
    Display { viewer: u64, sealed: String },
    /// Auto's, from the relay.
    Bitrate { bitrate: u32 },
    Ping { viewer: u64, nonce: String },
    Revocations { revocations: Vec<Signed> },
    #[serde(untagged)]
    Other(IgnoredAny),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access::tests::{grant, revocation};
    use hawk_client::protocol::{Answer, Machine};
    use hawk_client::session::{Reply, Request, ViewSession};
    use hawk_client::trust;

    const NOW: i64 = 1_800_000_000;

    struct Setting {
        key: Identity,
        owner: Identity,
        access: Access,
        hub: Hub,
    }

    impl Setting {
        fn new() -> Self {
            Self { key: Identity::generate(), owner: Identity::generate(), access: Access::default(), hub: Hub::default() }
        }

        /// The viewer's side of a session, from the code the apps use.
        fn view(&self, identity: &Identity) -> ViewSession {
            let key = to_base64(self.key.public_key());
            let endorsement = self.owner.sign(statement::machine("m1", &key)).signature;
            let role = if identity.public_key() == self.owner.public_key() { "owner" } else { "dev" };
            let machine: Machine = serde_json::from_value(json!({
                "id": "m1", "name": "box", "hostname": "box", "ownerEmail": "o@example.com", "role": role,
                "online": true, "connectedAt": null, "lastSeenAt": null, "keyStorage": "software",
                "accessExpiresAt": null, "singleView": false, "viewers": null, "publicKey": key,
                "ownerPublicKey": to_base64(self.owner.public_key()), "endorsement": endorsement,
                "enrollCodeHash": null, "enrollBinding": null, "granted": true,
            }))
            .unwrap();
            ViewSession::start(identity, trust::check(identity, &machine, None).unwrap())
        }

        fn join(&mut self, viewer: u64, request: &Signed, grant: Option<&Signed>) -> Value {
            let owner = to_base64(self.owner.public_key());
            self.hub.join(("m1", &self.key, &owner), &mut self.access, viewer, request, grant, NOW).0
        }
    }

    fn answer(accept: &Value) -> Answer {
        serde_json::from_value(json!({
            "statement": accept["statement"], "signature": accept["signature"], "wrappedKey": accept["wrapped_key"],
            "clipboard": accept["clipboard"], "files": accept["files"], "shell": accept["shell"],
            "analytics": accept["analytics"], "clipboardImages": false,
        }))
        .unwrap()
    }

    #[test]
    fn a_viewer_and_the_machine_understand_each_other() {
        let mut setting = Setting::new();
        let owner = Identity::from_pkcs8(setting.owner.to_pkcs8(), setting.owner.public_key()).unwrap();
        let mut view = setting.view(&owner);
        let accept = setting.join(1, view.join(), None);
        view.accept(&answer(&accept)).unwrap();

        let sealed = view.seal_message(Request::Shell, 2, &json!({ "id": "a" }), b"ls\n").unwrap();
        let opened = setting.hub.open(1, &sealed).unwrap();
        assert_eq!((opened.op, opened.data.as_slice()), (2, b"ls\n".as_slice()));
        assert_eq!(setting.hub.open(1, &sealed), None, "sent twice");
        assert_eq!(setting.hub.open(2, &sealed), None, "from a viewer that isn't here");
        // Input for a screen isn't a shell message, whatever the relay says.
        let input = view.seal(Request::Input, &[2, 0, 2, b'{', b'}']).unwrap();
        assert_eq!(setting.hub.open(1, &input), None);

        let output = Message { op: 18, header: b"{}".to_vec(), data: b"file".to_vec() };
        let sealed = setting.hub.seal(1, &output).unwrap();
        let shown = view.open_message(Reply::Shell, sealed["sealed"].as_str().unwrap()).unwrap();
        assert_eq!((shown.op, shown.data.as_slice()), (18, b"file".as_slice()));
        setting.hub.leave(1).unwrap();
        assert_eq!(setting.hub.seal(1, &output), None);
    }

    #[test]
    fn only_who_may_watch_gets_the_pictures_and_only_until_they_leave() {
        let mut setting = Setting::new();
        setting.hub = Hub::new(true);
        let owner = Identity::from_pkcs8(setting.owner.to_pkcs8(), setting.owner.public_key()).unwrap();
        let mut view = setting.view(&owner);
        assert!(!setting.hub.watched());
        let accept = setting.join(1, view.join(), None);
        view.accept(&answer(&accept)).unwrap();
        assert!(setting.hub.watched());
        let first = setting.hub.seal_picture(true, 7, b"a picture").unwrap();
        let opened = view.open_frame(&first).unwrap();
        assert_eq!((opened.keyframe, opened.timestamp, opened.data.as_slice()), (true, 7, b"a picture".as_slice()));

        // A dev share has shells, and neither pictures nor the pointer.
        let guest = Identity::generate();
        let grant = grant(&setting.owner, &to_base64(guest.public_key()), &[("role", "dev")]);
        let mut dev = setting.view(&guest);
        let accept = setting.join(2, dev.join(), Some(&grant));
        assert_eq!((&accept["type"], &accept["wrapped_key"]), (&json!("viewer_accept"), &json!("")));
        dev.accept(&answer(&accept)).unwrap();
        let click = br#"{"kind":"mouse_button","button":"left","down":true}"#;
        assert_eq!(setting.hub.open_control(2, &dev.seal(Request::Input, click).unwrap(), INPUT), None);
        let sealed = view.seal(Request::Input, click).unwrap();
        assert_eq!(setting.hub.open_control(1, &sealed, QUALITY), None, "sealed as something else");
        assert_eq!(setting.hub.open_control(1, &sealed, INPUT).as_deref(), Some(click.as_slice()));

        setting.hub.leave(2).unwrap();
        let news = setting.hub.rekey();
        assert_eq!((news.len(), &news[0]["type"], &news[0]["viewer"]), (1, &json!("stream_key"), &json!(1)));
        let second = setting.hub.seal_picture(false, 8, b"another").unwrap();
        assert!(view.open_frame(&second).is_none(), "the old key doesn't open it");
        view.add_stream_key(news[0]["wrapped_key"].as_str().unwrap()).unwrap();
        assert_eq!(view.open_frame(&second).unwrap().data, b"another");
    }

    #[test]
    fn a_join_has_to_be_its_viewers_own_and_a_revoked_one_is_put_out() {
        let mut setting = Setting::new();
        let guest = Identity::generate();
        let guest_key = to_base64(guest.public_key());
        let view = setting.view(&guest);
        assert_eq!(setting.join(1, view.join(), None)["type"], "viewer_reject");
        let grant = grant(&setting.owner, &guest_key, &[]);
        let forged = Identity::generate().sign(view.join().statement.clone());
        assert_eq!(setting.join(1, &forged, Some(&grant))["type"], "viewer_reject");
        assert!(setting.hub.viewers.is_empty());
        assert_eq!(setting.join(1, view.join(), Some(&grant))["type"], "viewer_accept");
        assert!(setting.hub.turn_away(&setting.access, NOW).is_empty());

        let owner_key = to_base64(setting.owner.public_key());
        setting.access.revoke("m1", &owner_key, &[revocation(&setting.owner, &guest_key, "1000")]);
        let refused = setting.hub.turn_away(&setting.access, NOW);
        assert_eq!((refused[0].0, &refused[0].1["type"]), (1, &json!("viewer_reject")));
        assert!(setting.hub.admission(1).is_none());
    }

    #[test]
    fn commands_it_does_not_know_are_passed_over() {
        let read = |text| serde_json::from_str::<Command>(text).unwrap();
        assert!(matches!(read(r#"{"type":"power","viewer":3,"sealed":"s"}"#), Command::Other(_)));
        assert!(matches!(read(r#"{"type":"start_capture","audio":true}"#), Command::StartCapture {}));
        assert!(matches!(read(r#"{"type":"stop_capture"}"#), Command::StopCapture {}));
        assert!(matches!(read(r#"{"type":"viewer_left","viewer":3}"#), Command::ViewerLeft { viewer: 3 }));
        assert!(matches!(
            read(r#"{"type":"viewer_join","viewer":3,"statement":"s","signature":"x"}"#),
            Command::ViewerJoin { grant: None, .. }
        ));
    }
}
