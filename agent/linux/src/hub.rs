//! The viewers on one connection to the relay, and the keys each shares with
//! this machine. What the relay carries is sealed on both ends; the formats
//! are docs/003-encryption.md's.

use std::collections::HashMap;

use hawk_client::account::Identity;
use hawk_client::crypto::{
    AesKey, counter_nonce, fingerprint, from_base64, hkdf, is_public_key, random, sha256, to_base64,
};
use hawk_client::fleet::Permissions;
use hawk_client::statement::{self, Signed};
use ring::agreement::{ECDH_P256, EphemeralPrivateKey, UnparsedPublicKey, agree_ephemeral};
use ring::rand::SystemRandom;
use serde::Deserialize;
use serde::de::IgnoredAny;
use serde_json::{Value, json};

use hawk_client::may;
use hawk_client::protocol::PowerAction;

use crate::access::{Access, Admission};
use crate::account::As;
use crate::config::Clipboard;
use crate::metrics::Target;
use crate::power;
use crate::screen::clipboard::start_of;
use crate::screen::sound::Outputs;

pub const INPUT: &[u8] = b"hawk-input-v1";
pub const QUALITY: &[u8] = b"hawk-quality-v1";
pub const DISPLAY: &[u8] = b"hawk-display-v1";
pub const OUTPUTS: &[u8] = b"hawk-audio-list-v1";
pub const OUTPUT: &[u8] = b"hawk-audio-select-v1";
pub const CONFIG_GET: &[u8] = b"hawk-config-get-v1";
const CONFIG_SET: &[u8] = b"hawk-config-set-v1";
/// Text, either way.
const CLIPBOARD: &[u8] = b"hawk-clipboard-v1";
pub const POWER: &[u8] = b"hawk-power-v1";
const END_PROCESS: &[u8] = b"hawk-end-process-v1";

/// What carries messages both ways, each sealed under its own name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    File,
    Shell,
    Metrics,
    /// This one only answers.
    Config,
    /// Those on the clipboard (pictures.rs).
    Picture,
    /// More of one a viewer pastes: this one only asks.
    PicturePut,
    /// And this one only answers.
    PictureReply,
    /// So does this: what the sound can come from.
    Sound,
}

impl Channel {
    fn kind(self) -> &'static [u8] {
        match self {
            Self::File => b"hawk-file-v1",
            Self::Shell => b"hawk-shell-v1",
            Self::Metrics => b"hawk-metrics-v1",
            Self::Config => b"hawk-config-v1",
            Self::Picture => b"hawk-clipboard-image-v1",
            Self::PicturePut => b"hawk-clipboard-image-put-v1",
            Self::PictureReply => b"hawk-clipboard-image-reply-v1",
            Self::Sound => b"hawk-audio-v1",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Shell => "shell",
            Self::Metrics => "metrics",
            Self::Config => "config",
            Self::Picture => "clipboard_image",
            Self::PicturePut => "clipboard_image_put",
            Self::PictureReply => "clipboard_image_reply",
            Self::Sound => "audio",
        }
    }
}

/// Seals one kind of thing for a viewer, numbered.
struct Replies {
    key: AesKey,
    last: u64,
}

impl Replies {
    fn new(key: AesKey) -> Self {
        Self { key, last: 0 }
    }

    fn seal(&mut self, plain: &[u8], kind: &[u8]) -> String {
        self.last += 1;
        let sealed = self.key.encrypt(counter_nonce(self.last), plain, kind);
        to_base64(&[self.last.to_be_bytes().as_slice(), &sealed].concat())
    }
}

/// What the pictures are sealed under, for everyone watching; or the sound, for
/// those who may hear it.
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

    /// The pictures' keys have the odd numbers, and the sound's the even ones.
    fn next(&self) -> Self {
        Self::new(self.id.wrapping_add(2))
    }

    /// As docs/003-encryption.md has it.
    fn seal(&mut self, flags: u8, time: i64, data: &[u8]) -> Vec<u8> {
        self.frames += 1;
        let mut frame = vec![2, flags];
        frame.extend(time.to_le_bytes());
        frame.extend(self.id.to_be_bytes());
        let nonce = counter_nonce(self.frames);
        let sealed = self.key.encrypt(nonce, data, &frame);
        frame.extend(nonce);
        frame.extend(sealed);
        frame
    }
}

/// A message on a channel, either way.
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
    /// Seals what isn't on a channel.
    replies: Replies,
    file: Replies,
    shell: Replies,
    metrics: Replies,
    picture: Replies,
    sound: Replies,
    config: Replies,
    /// They asked for what's on the clipboard.
    awaits_clipboard: bool,
    /// They can take pictures from it.
    takes_pictures: bool,
    /// They are to be told what the sound can come from.
    awaits_outputs: bool,
}

/// What a viewer wants of the clipboard.
#[derive(Debug, PartialEq, Eq)]
pub enum ClipboardAsked {
    Read,
    Put(String),
}

impl Viewer {
    fn may_watch(&self) -> bool {
        self.admission.may(may::WATCH)
    }

    /// Sound comes with the picture, or not at all.
    fn may_hear(&self) -> bool {
        self.may_watch() && self.admission.may(may::SOUND)
    }

    fn has(&self) -> &Permissions {
        &self.admission.permissions
    }

    fn may_use_clipboard(&self) -> bool {
        self.admission.may(may::CLIPBOARD_READ) || self.admission.may(may::CLIPBOARD_PASTE)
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
    sound: Option<StreamKey>,
    allows: Allows,
}

/// What this computer lets those have who may.
#[derive(Debug, Default, Clone, Copy)]
pub struct Allows {
    /// There's one to watch.
    pub screen: bool,
    /// How it's doing.
    pub metrics: bool,
    /// Scripts too.
    pub shells: bool,
    pub files: bool,
    pub clipboard: Option<Clipboard>,
}

impl Hub {
    pub fn new(allows: Allows) -> Self {
        let key = |id| allows.screen.then(|| StreamKey::new(id));
        Self { viewers: HashMap::new(), stream: key(1), sound: key(2), allows }
    }

    pub fn is_empty(&self) -> bool {
        self.viewers.is_empty()
    }

    /// Whether anyone here watches the screen.
    pub fn watched(&self) -> bool {
        self.stream.is_some() && self.viewers.values().any(Viewer::may_watch)
    }

    /// Whether anyone who watches may have the sound too.
    pub fn heard(&self) -> bool {
        self.sound.is_some() && self.viewers.values().any(Viewer::may_hear)
    }

    /// Moves whoever still watches to new keys, once someone who had the old
    /// ones is gone. To be told before anything else is sealed. The pictures'
    /// go last: viewers keep the newest three, and what's on its way needs the
    /// old one.
    pub fn rekey(&mut self) -> Vec<Value> {
        let (Some(picture), Some(sound)) = (&mut self.stream, &mut self.sound) else { return Vec::new() };
        (*picture, *sound) = (picture.next(), sound.next());
        let hearing = self.viewers.iter().filter(|(_, viewer)| viewer.may_hear()).map(|(id, viewer)| stream_key(*id, viewer, sound));
        let watching = self.viewers.iter().filter(|(_, viewer)| viewer.may_watch()).map(|(id, viewer)| stream_key(*id, viewer, picture));
        hearing.chain(watching).collect()
    }

    /// What opens the sound, for someone just let in who may have it.
    pub fn sound_key(&self, viewer: u64) -> Option<Value> {
        let session = self.viewers.get(&viewer).filter(|session| session.may_hear())?;
        Some(stream_key(viewer, session, self.sound.as_ref()?))
    }

    /// A picture for everyone watching.
    pub fn seal_picture(&mut self, keyframe: bool, time: i64, picture: &[u8]) -> Option<Vec<u8>> {
        Some(self.stream.as_mut()?.seal(u8::from(keyframe), time, picture))
    }

    /// An Opus packet, for those of them who may have it.
    pub fn seal_sound(&mut self, time: i64, packet: &[u8]) -> Option<Vec<u8>> {
        Some(self.sound.as_mut()?.seal(2, time, packet))
    }

    /// Lets a viewer in, or doesn't: what to answer, and whether `access`
    /// has something new to keep.
    pub fn join(
        &mut self,
        machine: (&str, &Identity),
        access: &mut Access,
        viewer: u64,
        request: &Signed,
        now: i64,
    ) -> (Value, bool) {
        let mut news = false;
        let answer = self.admit(machine, access, viewer, request, now, &mut news);
        (answer.unwrap_or_else(|reason| reject(viewer, reason)), news)
    }

    fn admit(
        &mut self,
        (machine, key): (&str, &Identity),
        access: &mut Access,
        viewer: u64,
        request: &Signed,
        now: i64,
        news: &mut bool,
    ) -> Result<Value, &'static str> {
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
        let newest = fields.get("fleet_number").and_then(|number| number.parse().ok()).ok_or("malformed join request")?;
        let (admission, more) = access.admit(fields["viewer"], newest, now);
        *news = more;
        let admission = admission?;

        let exchange =
            EphemeralPrivateKey::generate(&ECDH_P256, &SystemRandom::new()).map_err(|_| "key exchange failed")?;
        let public = exchange.compute_public_key().map_err(|_| "key exchange failed")?;
        let hash = sha256(request.statement.as_bytes());
        // Nine keys of 32 bytes.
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
                ("permissions", &admission.permissions.to_string()),
            ],
        ));
        tracing::info!("viewer {viewer} ({}) let in to {}", fingerprint(&viewer_key), admission.permissions);
        let session = Viewer {
            admission,
            requests: nth(0),
            last_request: 0,
            wrap: nth(1),
            replies: Replies::new(nth(2)),
            file: Replies::new(nth(3)),
            shell: Replies::new(nth(4)),
            metrics: Replies::new(nth(5)),
            picture: Replies::new(nth(8)),
            sound: Replies::new(nth(6)),
            config: Replies::new(nth(7)),
            awaits_clipboard: false,
            takes_pictures: false,
            awaits_outputs: false,
        };
        let analytics = self.allows.metrics && session.has().has_health();
        let shell = self.allows.shells && session.has().has_shells();
        let files = self.allows.files && session.has().has_files();
        let shared = self.allows.clipboard.filter(|_| session.may_use_clipboard());
        let clipboard = shared.map_or("off", |clipboard| if clipboard.sync { "sync" } else { "pull" });
        let wrapped = self.stream.as_ref().filter(|_| session.may_watch()).map(|stream| session.wrap(stream));
        self.viewers.insert(viewer, session);
        let accept = json!({
            "type": "viewer_accept", "viewer": viewer, "statement": answer.statement, "signature": answer.signature,
            "wrapped_key": wrapped.unwrap_or_default(), "clipboard": clipboard,
            "clipboard_images": shared.is_some_and(|clipboard| clipboard.pictures), "files": files, "analytics": analytics, "shell": shell,
        });
        Ok(accept)
    }

    pub fn leave(&mut self, viewer: u64) -> Option<Admission> {
        self.viewers.remove(&viewer).map(|viewer| viewer.admission)
    }

    /// Goes by what everyone here may do now, and turns away who may do nothing
    /// any more: those, with what to tell the relay, and whether anyone can't
    /// watch or hear who could.
    pub fn turn_away(&mut self, access: &Access, now: i64) -> (Vec<(u64, Value)>, bool) {
        let (mut refused, mut fewer) = (Vec::new(), false);
        self.viewers.retain(|id, viewer| {
            let (watched, heard) = (viewer.may_watch(), viewer.may_hear());
            match access.again(&viewer.admission, now) {
                Ok(admission) => viewer.admission = admission,
                Err(reason) => {
                    refused.push((*id, reject(*id, reason)));
                    fewer |= watched;
                    return false;
                }
            }
            fewer |= watched && !viewer.may_watch() || heard && !viewer.may_hear();
            true
        });
        (refused, fewer)
    }

    pub fn admission(&self, viewer: u64) -> Option<&Admission> {
        self.viewers.get(&viewer).map(|viewer| &viewer.admission)
    }

    /// They gave the account's password. That's for as long as they're here.
    pub fn signed_in(&mut self, viewer: u64, person: &str, account: &As) {
        let viewer = self.viewers.get_mut(&viewer).filter(|viewer| viewer.admission.key == person);
        if let (Some(viewer), As::Named(name)) = (viewer, account) {
            viewer.admission.signed_in.insert(name.clone());
        }
    }

    /// What someone who has this permission sealed as `kind`.
    pub fn open_with(&mut self, viewer: u64, permission: &str, sealed: &str, kind: &[u8]) -> Option<Vec<u8>> {
        self.viewers.get(&viewer).filter(|viewer| viewer.admission.may(permission))?;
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

    /// A viewer's message on a channel they may use, for something or other:
    /// what it asks is for whoever does it to check.
    pub fn open(&mut self, viewer: u64, channel: Channel, sealed: &str) -> Option<Message> {
        let who = self.viewers.get(&viewer)?;
        let may = match channel {
            Channel::File => self.allows.files && who.has().has_files(),
            Channel::Shell => self.allows.shells && who.has().has_shells(),
            Channel::Metrics => self.allows.metrics && who.has().has_health(),
            Channel::Picture => self.allows.clipboard.is_some_and(|clipboard| clipboard.pictures) && who.may_use_clipboard(),
            // They're told why, if they may not.
            Channel::PicturePut => true,
            Channel::Config | Channel::PictureReply | Channel::Sound => false,
        };
        if !may {
            return None;
        }
        let plain = self.open_as(viewer, sealed, channel.kind())?;
        let (&[op, high, low], rest) = plain.split_first_chunk::<3>()?;
        let (header, data) = rest.split_at_checked(usize::from(u16::from_be_bytes([high, low])))?;
        Some(Message { op, header: header.to_vec(), data: data.to_vec() })
    }

    /// The other way; None if the viewer isn't here any more. Send them in
    /// the order they were sealed.
    pub fn seal(&mut self, viewer: u64, channel: Channel, message: &Message) -> Option<Value> {
        let session = self.viewers.get_mut(&viewer)?;
        let length = u16::try_from(message.header.len()).ok()?;
        let plain = [&[message.op], length.to_be_bytes().as_slice(), &message.header, &message.data].concat();
        let replies = match channel {
            Channel::File => &mut session.file,
            Channel::Shell => &mut session.shell,
            Channel::Metrics => &mut session.metrics,
            Channel::Config => &mut session.config,
            Channel::Picture => &mut session.picture,
            Channel::Sound => &mut session.sound,
            Channel::PicturePut | Channel::PictureReply => &mut session.replies,
        };
        Some(json!({ "type": channel.name(), "viewer": viewer, "sealed": replies.seal(&plain, channel.kind()) }))
    }

    /// What a viewer wants of the clipboard. Whether they may is for whoever
    /// does it to check.
    pub fn open_clipboard(&mut self, viewer: u64, sealed: &str) -> Option<ClipboardAsked> {
        let shared = self.allows.clipboard?;
        let plain = self.open_as(viewer, sealed, CLIPBOARD)?;
        match plain.split_first()? {
            (1, text) if text.len() <= shared.most_text => String::from_utf8(text.to_vec()).ok().map(ClipboardAsked::Put),
            (2, []) => Some(ClipboardAsked::Read),
            _ => None,
        }
    }

    /// They get the next answer about it.
    pub fn await_clipboard(&mut self, viewer: u64) {
        if let Some(viewer) = self.viewers.get_mut(&viewer) {
            viewer.awaits_clipboard = true;
        }
    }

    pub fn take_pictures(&mut self, viewer: u64) {
        if let Some(viewer) = self.viewers.get_mut(&viewer) {
            viewer.takes_pictures = true;
        }
    }

    /// Who is to have what's on the clipboard, each with whether they can take
    /// a picture: those who asked, or everyone when it was `pushed`.
    pub fn clipboard_readers(&mut self, pushed: bool) -> Vec<(u64, bool)> {
        let Some(shared) = self.allows.clipboard.filter(|shared| shared.sync || !pushed) else { return Vec::new() };
        let reads = |viewer: &mut Viewer| {
            (std::mem::take(&mut viewer.awaits_clipboard) || pushed) && viewer.admission.may(may::CLIPBOARD_READ)
        };
        let all = self.viewers.iter_mut();
        all.filter_map(|(id, viewer)| reads(viewer).then_some((*id, shared.pictures && viewer.takes_pictures))).collect()
    }

    /// As much of the text as they may have.
    pub fn seal_clipboard(&mut self, viewer: u64, pushed: bool, text: &str) -> Option<Value> {
        let text = start_of(text, self.allows.clipboard?.most_text);
        let plain = [&[if pushed { 4 } else { 3 }], text.as_bytes()].concat();
        let sealed = self.viewers.get_mut(&viewer)?.replies.seal(&plain, CLIPBOARD);
        Some(json!({ "type": "clipboard", "viewer": viewer, "sealed": sealed }))
    }

    /// They, or everyone who hears it, get the next list of what the sound can
    /// come from.
    pub fn await_outputs(&mut self, viewer: Option<u64>) {
        for (id, session) in &mut self.viewers {
            session.awaits_outputs |= session.may_hear() && viewer.is_none_or(|viewer| viewer == *id);
        }
    }

    pub fn outputs_awaited(&self) -> bool {
        self.viewers.values().any(|viewer| viewer.awaits_outputs)
    }

    /// For whoever waits for it. `sound` is whether any is sent at all.
    pub fn list_outputs(&mut self, outputs: &Outputs, sound: bool) -> Vec<(u64, Message)> {
        let header = json!({ "devices": outputs.outputs, "selected": outputs.chosen, "sound": sound, "error": outputs.error });
        let list = Message { op: 0, header: header.to_string().into_bytes(), data: Vec::new() };
        let waits = |viewer: &mut Viewer| std::mem::take(&mut viewer.awaits_outputs) && viewer.may_hear();
        self.viewers.iter_mut().filter_map(|(id, viewer)| waits(viewer).then(|| (*id, list.clone()))).collect()
    }

    /// Why this viewer can't paste a picture, if so.
    pub fn refuses_pictures(&self, viewer: u64) -> Option<&'static str> {
        let may = self.admission(viewer).is_some_and(|who| who.may(may::CLIPBOARD_PASTE));
        match self.allows.clipboard {
            Some(shared) if may && !shared.pictures => Some("the machine's config keeps its clipboard to text"),
            Some(_) if may => None,
            _ => Some("you may not paste into this machine's clipboard"),
        }
    }

    /// What a viewer wants done to the whole computer. Whether they may is for
    /// whoever does it to check: it depends on what it is.
    pub fn open_power(&mut self, viewer: u64, sealed: &str) -> Option<PowerAction> {
        self.viewers.get(&viewer).filter(|viewer| viewer.has().has_power())?;
        power::read(&self.open_as(viewer, sealed, POWER)?)
    }

    /// The change a viewer wants made to this machine's config.
    pub fn open_config_set(&mut self, viewer: u64, sealed: &str) -> Option<Vec<u8>> {
        self.open_with(viewer, may::CONFIG_CHANGE, sealed, CONFIG_SET)
    }

    /// The process a viewer wants ended.
    pub fn open_end_process(&mut self, viewer: u64, sealed: &str) -> Option<Target> {
        self.viewers.get(&viewer).filter(|viewer| viewer.has().has_as_any(may::END_PROCESSES))?;
        serde_json::from_slice(&self.open_as(viewer, sealed, END_PROCESS)?).ok()
    }

    /// Its name if it was, or why not.
    pub fn seal_end_process(&mut self, viewer: u64, target: Target, ended: &Result<String, String>) -> Option<Value> {
        let (op, name, error) = match ended {
            Ok(name) => (1, name.as_str(), ""),
            Err(why) => (2, "", why.as_str()),
        };
        let body = json!({ "pid": target.pid, "started": target.started, "name": name, "error": error });
        let plain = [&[op], body.to_string().as_bytes()].concat();
        let sealed = self.viewers.get_mut(&viewer)?.replies.seal(&plain, END_PROCESS);
        Some(json!({ "type": "end_process", "viewer": viewer, "sealed": sealed }))
    }
}

fn stream_key(viewer: u64, session: &Viewer, stream: &StreamKey) -> Value {
    json!({ "type": "stream_key", "viewer": viewer, "wrapped_key": session.wrap(stream) })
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
    /// The first change of its fleet, and the code's word for it.
    Enrolled { machine_id: String, fleet: Signed, binding: Option<String> },
    /// To one with an enrolment key: what it's called, and the relay's time.
    Join { machine_id: String, time: i64 },
    ViewerJoin { viewer: u64, statement: String, signature: String },
    ViewerLeft { viewer: u64 },
    File { viewer: u64, sealed: String },
    Shell { viewer: u64, sealed: String },
    Metrics { viewer: u64, sealed: String },
    EndProcess { viewer: u64, sealed: String },
    Power { viewer: u64, sealed: String },
    Clipboard { viewer: u64, sealed: String },
    ClipboardImage { viewer: u64, sealed: String },
    ClipboardImagePut { viewer: u64, sealed: String },
    ConfigGet { viewer: u64, sealed: String },
    ConfigSet { viewer: u64, sealed: String },
    StartCapture {},
    StopCapture {},
    Input { viewer: u64, sealed: String },
    /// Another preset for the stream.
    Quality { viewer: u64, sealed: String },
    /// Another display to show.
    Display { viewer: u64, sealed: String },
    AudioDevices { viewer: u64, sealed: String },
    /// Another output to hear.
    AudioSelect { viewer: u64, sealed: String },
    /// Auto's, from the relay.
    Bitrate { bitrate: u32 },
    Ping { viewer: u64, nonce: String },
    /// More of the fleet's list, and whether there's yet more to come.
    FleetChanges { changes: Vec<Signed>, more: bool },
    ScriptResultKept { run: String },
    /// One left for this computer, base64, and who left it (waiting.rs).
    WaitingScript { run: String, statement: String, signature: String, sealed: String },
    WaitingScriptWithdrawn { run: String, by: String },
    /// Somebody who may says so. hawk-setup checks the release whoever asked.
    InstallUpdate {},
    #[serde(untagged)]
    Other(IgnoredAny),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access::tests::Home;
    use hawk_client::fleet::Fleet;
    use hawk_client::protocol::{Answer, Machine};
    use hawk_client::session::{Reply, Request, ViewSession};
    use hawk_client::trust;

    const NOW: i64 = 1_800_000_000;

    struct Setting {
        home: Home,
        hub: Hub,
    }

    impl Setting {
        fn new() -> Self {
            Self { home: Home::new(), hub: Hub::new(Allows { shells: true, ..Allows::default() }) }
        }

        /// The viewer's side of a session, from the code the apps use.
        fn view(&self, identity: &Identity) -> ViewSession {
            let fleet = Fleet::read(&self.home.changes).0.unwrap();
            let machine: Machine = serde_json::from_value(json!({
                "id": "m1", "name": "box", "hostname": "box", "ownerEmail": "o@example.com",
                "owner": identity.public_key() == self.home.owner.public_key(), "fleet": "home", "permissions": [],
                "online": true,
            }))
            .unwrap();
            ViewSession::start(identity, trust::check(identity, &machine, &fleet, None).unwrap())
        }

        fn owners_view(&self) -> ViewSession {
            self.view(&self.home.owner)
        }

        fn join(&mut self, viewer: u64, request: &Signed) -> Value {
            self.hub.join(("m1", &self.home.machine), &mut self.home.access, viewer, request, NOW).0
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
        let mut view = setting.owners_view();
        let accept = setting.join(1, view.join());
        view.accept(&answer(&accept)).unwrap();

        let sealed = view.seal_message(Request::Shell, 2, &json!({ "id": "a" }), b"ls\n").unwrap();
        let opened = setting.hub.open(1, Channel::Shell, &sealed).unwrap();
        assert_eq!((opened.op, opened.data.as_slice()), (2, b"ls\n".as_slice()));
        assert_eq!(setting.hub.open(1, Channel::Shell, &sealed), None, "sent twice");
        assert_eq!(setting.hub.open(2, Channel::Shell, &sealed), None, "from a viewer that isn't here");
        // Input for a screen isn't a shell message, whatever the relay says.
        let input = view.seal(Request::Input, &[2, 0, 2, b'{', b'}']).unwrap();
        assert_eq!(setting.hub.open(1, Channel::Shell, &input), None);

        let output = Message { op: 18, header: b"{}".to_vec(), data: b"file".to_vec() };
        let sealed = setting.hub.seal(1, Channel::Shell, &output).unwrap();
        let shown = view.open_message(Reply::Shell, sealed["sealed"].as_str().unwrap()).unwrap();
        assert_eq!((shown.op, shown.data.as_slice()), (18, b"file".as_slice()));
        setting.hub.leave(1).unwrap();
        assert_eq!(setting.hub.seal(1, Channel::Shell, &output), None);
    }

    #[test]
    fn the_numbers_are_for_who_the_owner_said() {
        let mut setting = Setting::new();
        setting.hub = Hub::new(Allows { metrics: true, ..Allows::default() });
        let guest = Identity::generate();
        let ask = |view: &mut ViewSession| view.seal_message(Request::Metrics, 1, &json!({}), b"").unwrap();
        for (viewer, permissions, allowed) in [(1, "terminal.open@user", false), (2, "health.processes", true)] {
            setting.home.share(&guest, permissions, &[]);
            let mut view = setting.view(&guest);
            let accept = setting.join(viewer, view.join());
            assert_eq!(accept["analytics"], json!(allowed));
            view.accept(&answer(&accept)).unwrap();
            assert_eq!(setting.hub.open(viewer, Channel::Metrics, &ask(&mut view)).is_some(), allowed);
            if allowed {
                let sample = Message { op: 18, header: b"{}".to_vec(), data: b"{}".to_vec() };
                let sealed = setting.hub.seal(viewer, Channel::Metrics, &sample).unwrap();
                assert_eq!(sealed["type"], "metrics");
                assert_eq!(view.open_message(Reply::Metrics, sealed["sealed"].as_str().unwrap()).unwrap().op, 18);
                // Switched off here, whatever the owner said.
                setting.hub.allows.metrics = false;
                assert!(setting.hub.open(viewer, Channel::Metrics, &ask(&mut view)).is_none());
            }
        }
    }

    /// As on Windows (agent/windows/service/e2e.cpp).
    #[test]
    fn each_share_may_do_what_it_says() {
        let mut setting = Setting::new();
        setting.hub = Hub::new(Allows { screen: true, metrics: true, shells: true, files: true, clipboard: None });
        let may = |setting: &mut Setting, viewer: u64, permissions: &str| {
            let mut view = if permissions == "owner" {
                setting.owners_view()
            } else {
                let guest = Identity::generate();
                setting.home.share(&guest, permissions, &[]);
                setting.view(&guest)
            };
            let accept = setting.join(viewer, view.join());
            assert_eq!(accept["type"], "viewer_accept", "{permissions}: {accept}");
            view.accept(&answer(&accept)).unwrap();
            let end = view.seal(Request::EndProcess, br#"{"pid":1,"started":2}"#).unwrap();
            let get = view.seal(Request::ConfigGet, b"").unwrap();
            let set = view.seal(Request::ConfigSet, b"{}").unwrap();
            let shell = view.seal_message(Request::Shell, 6, &json!({ "id": "a" }), b"").unwrap();
            let hub = &mut setting.hub;
            let may = [
                accept["wrapped_key"] != "",
                hub.open_end_process(viewer, &end).is_some(),
                hub.open_with(viewer, may::CONFIG_SEE, &get, CONFIG_GET).is_some(),
                hub.open_config_set(viewer, &set).is_some(),
                hub.open(viewer, Channel::Shell, &shell).is_some(),
            ];
            assert_eq!(accept["shell"], json!(may[4]), "{permissions}");
            // It answers with its config under a key of its own.
            let reply = Message { op: 0, header: b"{}".to_vec(), data: Vec::new() };
            let sealed = hub.seal(viewer, Channel::Config, &reply).unwrap();
            assert_eq!(sealed["type"], "config");
            assert_eq!(view.open_message(Reply::Config, sealed["sealed"].as_str().unwrap()).unwrap().header, json!({}));
            may
        };
        // Watch, end a process, read the config, change it, open a shell.
        assert_eq!(may(&mut setting, 1, "owner"), [true; 5]);
        assert_eq!(may(&mut setting, 2, "screen.watch,health.end@user,config.see"), [true, true, true, false, false]);
        assert_eq!(may(&mut setting, 3, "screen.watch"), [true, false, false, false, false]);
        assert_eq!(may(&mut setting, 4, "terminal.open@user,config.change"), [false, false, false, true, true]);
        // Not even the owner, where the config has shells off.
        setting.hub.allows.shells = false;
        assert_eq!(may(&mut setting, 5, "owner"), [true, true, true, true, false]);
        assert_eq!(may(&mut setting, 6, "scripts.run@user"), [false; 5]);
    }

    #[test]
    fn files_have_a_channel_of_their_own_unless_they_are_off() {
        let mut setting = Setting::new();
        for files in [false, true] {
            setting.hub = Hub::new(Allows { files, ..Allows::default() });
            let mut view = setting.owners_view();
            let accept = setting.join(1, view.join());
            assert_eq!(accept["files"], json!(files));
            view.accept(&answer(&accept)).unwrap();
            let mut ask = |request| view.seal_message(request, 1, &json!({}), b"").unwrap();
            let (list, shell) = (ask(Request::File), ask(Request::Shell));
            assert_eq!(setting.hub.open(1, Channel::File, &shell), None, "sealed as something else");
            assert_eq!(setting.hub.open(1, Channel::File, &list).is_some(), files);
        }
    }

    #[test]
    fn the_clipboard_goes_to_who_may_read_it_and_asked() {
        let mut setting = Setting::new();
        let shared = Clipboard { sync: false, pictures: true, most_text: 5 };
        let join = |setting: &mut Setting, viewer: u64, permissions: &str| {
            let guest = Identity::generate();
            setting.home.share(&guest, permissions, &[]);
            let mut view = setting.view(&guest);
            let accept = setting.join(viewer, view.join());
            view.accept(&answer(&accept)).unwrap();
            (view, [accept["clipboard"].clone(), accept["clipboard_images"].clone()])
        };
        assert_eq!(join(&mut setting, 1, "screen.watch,clipboard.read").1, [json!("off"), json!(false)]);
        setting.hub = Hub::new(Allows { screen: true, clipboard: Some(shared), ..Allows::default() });
        assert_eq!(join(&mut setting, 1, "screen.watch").1, [json!("off"), json!(false)]);
        let (mut reader, said) = join(&mut setting, 2, "screen.watch,clipboard.read");
        assert_eq!(said, [json!("pull"), json!(true)]);
        let (mut paster, _) = join(&mut setting, 3, "screen.watch,clipboard.paste");

        let hub = &mut setting.hub;
        let put = |view: &mut ViewSession, text: &str| view.seal(Request::Clipboard, &[b"\x01", text.as_bytes()].concat()).unwrap();
        assert_eq!(hub.open_clipboard(3, &put(&mut paster, "h\u{e9}y")), Some(ClipboardAsked::Put("h\u{e9}y".into())));
        assert_eq!(hub.open_clipboard(3, &put(&mut paster, "too much")), None);
        assert_eq!(hub.open_clipboard(2, &reader.seal(Request::Clipboard, b"\x02").unwrap()), Some(ClipboardAsked::Read));
        assert!(hub.clipboard_readers(false).is_empty(), "nobody asked");
        hub.await_clipboard(2);
        hub.await_clipboard(3);
        assert_eq!(hub.clipboard_readers(false), [(2, false)]);
        assert!(hub.clipboard_readers(false).is_empty() && hub.clipboard_readers(true).is_empty());
        let sealed = hub.seal_clipboard(2, false, "abcd\u{e9}").unwrap();
        assert_eq!(reader.open(Reply::Clipboard, sealed["sealed"].as_str().unwrap()).unwrap(), b"\x03abcd");

        // Every copy, to all who may, and as a picture to those who can take it.
        hub.allows.clipboard = Some(Clipboard { sync: true, ..shared });
        let hello = reader.seal_message(Request::ClipboardImage, 1, &json!({}), b"").unwrap();
        assert_eq!(hub.open(2, Channel::Picture, &hello).unwrap().op, 1);
        hub.take_pictures(2);
        assert_eq!(hub.clipboard_readers(true), [(2, true)]);
        let chunk = Message { op: 17, header: b"{}".to_vec(), data: vec![1] };
        for (channel, reply) in [(Channel::Picture, Reply::ClipboardImage), (Channel::PictureReply, Reply::ClipboardImageReply)] {
            let sealed = hub.seal(2, channel, &chunk).unwrap();
            assert_eq!(sealed["type"], channel.name());
            assert_eq!(reader.open_message(reply, sealed["sealed"].as_str().unwrap()).unwrap().data, [1]);
        }
        let put = paster.seal_message(Request::ClipboardImagePut, 4, &json!({}), b"png").unwrap();
        assert_eq!(hub.open(3, Channel::PicturePut, &put).unwrap().data, b"png");
        assert!(hub.refuses_pictures(2).unwrap().contains("may not") && hub.refuses_pictures(3).is_none());
        hub.allows.clipboard = Some(Clipboard { pictures: false, ..shared });
        assert!(hub.refuses_pictures(3).unwrap().contains("to text"));
        assert!(hub.open(2, Channel::Picture, &reader.seal_message(Request::ClipboardImage, 1, &json!({}), b"").unwrap()).is_none());
    }

    #[test]
    fn only_who_may_watch_gets_the_pictures_and_only_until_they_leave() {
        let mut setting = Setting::new();
        setting.hub = Hub::new(Allows { screen: true, shells: true, ..Allows::default() });
        let mut view = setting.owners_view();
        assert!(!setting.hub.watched());
        let accept = setting.join(1, view.join());
        view.accept(&answer(&accept)).unwrap();
        assert!(setting.hub.watched());
        let first = setting.hub.seal_picture(true, 7, b"a picture").unwrap();
        let opened = view.open_frame(&first).unwrap();
        assert_eq!((opened.keyframe, opened.timestamp, opened.data.as_slice()), (true, 7, b"a picture".as_slice()));

        // Someone with only terminals gets neither pictures nor the pointer.
        let guest = Identity::generate();
        setting.home.share(&guest, "terminal.open@user", &[]);
        let mut dev = setting.view(&guest);
        let accept = setting.join(2, dev.join());
        assert_eq!((&accept["type"], &accept["wrapped_key"]), (&json!("viewer_accept"), &json!("")));
        dev.accept(&answer(&accept)).unwrap();
        let click = br#"{"kind":"mouse_button","button":"left","down":true}"#;
        assert_eq!(setting.hub.open_with(2, may::CONTROL, &dev.seal(Request::Input, click).unwrap(), INPUT), None);
        let sealed = view.seal(Request::Input, click).unwrap();
        assert_eq!(setting.hub.open_with(1, may::CONTROL, &sealed, QUALITY), None, "sealed as something else");
        assert_eq!(setting.hub.open_with(1, may::CONTROL, &sealed, INPUT).as_deref(), Some(click.as_slice()));

        setting.hub.leave(2).unwrap();
        let news = setting.hub.rekey();
        assert_eq!(news.len(), 2, "the sound's, and the pictures'");
        assert!(news.iter().all(|key| key["type"] == "stream_key" && key["viewer"] == 1));
        let second = setting.hub.seal_picture(false, 8, b"another").unwrap();
        assert!(view.open_frame(&second).is_none(), "the old key doesn't open it");
        view.add_stream_key(news[1]["wrapped_key"].as_str().unwrap()).unwrap();
        assert_eq!(view.open_frame(&second).unwrap().data, b"another");
    }

    #[test]
    fn the_sound_goes_to_who_may_hear_it() {
        let mut setting = Setting::new();
        setting.hub = Hub::new(Allows { screen: true, ..Allows::default() });
        let guest = Identity::generate();
        setting.home.share(&guest, "screen.watch", &[]);
        let mut watcher = setting.view(&guest);
        let accept = setting.join(2, watcher.join());
        watcher.accept(&answer(&accept)).unwrap();
        assert!(setting.hub.sound_key(2).is_none() && setting.hub.watched() && !setting.hub.heard());
        let mut view = setting.owners_view();
        let accept = setting.join(1, view.join());
        view.accept(&answer(&accept)).unwrap();
        let packet = setting.hub.seal_sound(5, b"opus").unwrap();
        assert!(view.open_frame(&packet).is_none(), "it has a key of its own");
        view.add_stream_key(setting.hub.sound_key(1).unwrap()["wrapped_key"].as_str().unwrap()).unwrap();
        let opened = view.open_frame(&packet).unwrap();
        assert_eq!((opened.audio, opened.keyframe, opened.timestamp, opened.data.as_slice()), (true, false, 5, b"opus".as_slice()));
        assert!(setting.hub.heard() && watcher.open_frame(&packet).is_none());

        let output = crate::screen::sound::Output { id: "desk".into(), name: "Desk".into(), default: true };
        let outputs = Outputs { outputs: vec![output], chosen: "desk".into(), error: String::new() };
        assert!(setting.hub.list_outputs(&outputs, true).is_empty(), "nobody asked");
        setting.hub.await_outputs(None);
        assert!(setting.hub.outputs_awaited());
        let [(1, list)] = &setting.hub.list_outputs(&outputs, true)[..] else { panic!("not for who can't hear it") };
        let sealed = setting.hub.seal(1, Channel::Sound, list).unwrap();
        assert_eq!(sealed["type"], "audio");
        let shown = view.open_message(Reply::Audio, sealed["sealed"].as_str().unwrap()).unwrap().header;
        let device = json!({ "id": "desk", "name": "Desk", "default": true });
        assert_eq!(shown, json!({ "devices": [device], "selected": "desk", "sound": true, "error": "" }));

        // Someone who may still watch but no longer hear has to lose the key.
        setting.home.share(&guest, "screen.watch,screen.sound", &[]);
        assert_eq!(setting.hub.turn_away(&setting.home.access, NOW), (Vec::new(), false));
        assert!(setting.hub.sound_key(2).is_some());
        setting.home.share(&guest, "screen.watch", &[]);
        assert_eq!(setting.hub.turn_away(&setting.home.access, NOW), (Vec::new(), true));
        assert_eq!(setting.hub.rekey().len(), 3);
    }

    #[test]
    fn a_join_has_to_be_its_viewers_own_and_who_has_nothing_left_is_put_out() {
        let mut setting = Setting::new();
        setting.hub = Hub::new(Allows { screen: true, shells: true, ..Allows::default() });
        let guest = Identity::generate();
        let view = setting.view(&guest);
        assert_eq!(setting.join(1, view.join())["type"], "viewer_reject");
        setting.home.share(&guest, "screen.watch,terminal.open@user", &[]);
        let forged = Identity::generate().sign(view.join().statement.clone());
        assert_eq!(setting.join(1, &forged)["type"], "viewer_reject");
        assert!(setting.hub.viewers.is_empty());
        assert_eq!(setting.join(1, view.join())["type"], "viewer_accept");
        assert_eq!(setting.hub.turn_away(&setting.home.access, NOW), (Vec::new(), false));

        // They stay with what they have left.
        setting.home.share(&guest, "terminal.open@user", &[]);
        assert_eq!(setting.hub.turn_away(&setting.home.access, NOW), (Vec::new(), true));
        assert!(!setting.hub.watched() && setting.hub.admission(1).unwrap().may("terminal.open@user"));
        let id = hawk_client::fleets::shares(&Fleet::read(&setting.home.changes).0.unwrap(), "m1").remove(0).id;
        setting.home.change("remove-group", &[("id", &id)]);
        let (refused, _) = setting.hub.turn_away(&setting.home.access, NOW);
        assert_eq!((refused[0].0, &refused[0].1["type"]), (1, &json!("viewer_reject")));
        assert!(setting.hub.admission(1).is_none());
    }

    #[test]
    fn commands_it_does_not_know_are_passed_over() {
        let read = |text| serde_json::from_str::<Command>(text).unwrap();
        assert!(matches!(read(r#"{"type":"sas","viewer":3,"sealed":"s"}"#), Command::Other(_)));
        assert!(matches!(read(r#"{"type":"start_capture","audio":true}"#), Command::StartCapture {}));
        assert!(matches!(read(r#"{"type":"stop_capture"}"#), Command::StopCapture {}));
        assert!(matches!(read(r#"{"type":"viewer_left","viewer":3}"#), Command::ViewerLeft { viewer: 3 }));
        assert!(matches!(
            read(r#"{"type":"viewer_join","viewer":3,"statement":"s","signature":"x"}"#),
            Command::ViewerJoin { viewer: 3, .. }
        ));
    }
}
