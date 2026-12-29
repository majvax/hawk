//! One encrypted view of a machine: the signed key exchange that opens it,
//! then the frames, requests and replies under the keys that come out.

use std::collections::VecDeque;
use std::time::{SystemTime, UNIX_EPOCH};

use ring::agreement::{ECDH_P256, EphemeralPrivateKey, UnparsedPublicKey, agree_ephemeral};
use ring::rand::SystemRandom;
use serde::Serialize;
use serde_json::Value;

use crate::account::Identity;
use crate::crypto::{AesKey, CryptoError, TAG_LEN, counter_nonce, from_base64, hkdf, sha256, to_base64};
use crate::fleet::Permissions;
use crate::protocol::Answer;
use crate::statement::{self, Signed};
use crate::trust::TrustedMachine;

const COUNTER_LEN: usize = 8;

const FRAME_ENCRYPTED: u8 = 0x02;
const FRAME_KEYFRAME: u8 = 0x01;
const FRAME_AUDIO: u8 = 0x02;
/// Kind, flags, timestamp (LE) and key id (BE): readable by the relay, but
/// authenticated. A 12-byte IV follows, then the ciphertext and tag.
const FRAME_AAD_LEN: usize = 14;
const FRAME_HEADER_LEN: usize = FRAME_AAD_LEN + 12;

/// The newest stream key and the two before it, for frames in flight.
const STREAM_KEYS: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SessionError {
    #[error("the machine's answer isn't signed by its key")]
    BadSignature,
    #[error("the machine's answer doesn't match this request")]
    Mismatch,
    #[error("the machine sent a stream key that can't be read")]
    BadStreamKey,
    #[error("the machine hasn't accepted this view")]
    NotAccepted,
    #[error("the message is too long to send")]
    TooLong,
}

/// What a viewer seals for the machine. Each has associated data of its own,
/// so the relay can't pass one off as another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Request {
    Input,
    Clipboard,
    ClipboardImage,
    ClipboardImagePut,
    File,
    Shell,
    Metrics,
    Power,
    AudioDevices,
    AudioSelect,
    ConfigGet,
    ConfigSet,
    Quality,
    Display,
    Sas,
    EndProcess,
}

impl Request {
    /// The command it's sent as.
    pub(crate) fn kind(self) -> &'static str {
        match self {
            Self::Input => "input",
            Self::Clipboard => "clipboard",
            Self::ClipboardImage => "clipboard_image",
            Self::ClipboardImagePut => "clipboard_image_put",
            Self::File => "file",
            Self::Shell => "shell",
            Self::Metrics => "metrics",
            Self::Power => "power",
            Self::AudioDevices => "audio_devices",
            Self::AudioSelect => "audio_select",
            Self::ConfigGet => "config_get",
            Self::ConfigSet => "config_set",
            Self::Quality => "quality",
            Self::Display => "display",
            Self::Sas => "sas",
            Self::EndProcess => "end_process",
        }
    }

    fn aad(self) -> &'static [u8] {
        match self {
            Self::Input => b"hawk-input-v1",
            Self::Clipboard => b"hawk-clipboard-v1",
            Self::ClipboardImage => b"hawk-clipboard-image-v1",
            Self::ClipboardImagePut => b"hawk-clipboard-image-put-v1",
            Self::File => b"hawk-file-v1",
            Self::Shell => b"hawk-shell-v1",
            Self::Metrics => b"hawk-metrics-v1",
            Self::Power => b"hawk-power-v1",
            Self::AudioDevices => b"hawk-audio-list-v1",
            Self::AudioSelect => b"hawk-audio-select-v1",
            Self::ConfigGet => b"hawk-config-get-v1",
            Self::ConfigSet => b"hawk-config-set-v1",
            Self::Quality => b"hawk-quality-v1",
            Self::Display => b"hawk-display-v1",
            Self::Sas => b"hawk-sas-v1",
            Self::EndProcess => b"hawk-end-process-v1",
        }
    }
}

/// What the machine seals for a viewer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reply {
    Clipboard,
    ClipboardImage,
    ClipboardImageReply,
    File,
    Shell,
    Metrics,
    Audio,
    Config,
    Sas,
    EndProcess,
}

impl Reply {
    fn aad(self) -> &'static [u8] {
        match self {
            Self::Clipboard => b"hawk-clipboard-v1",
            Self::ClipboardImage => b"hawk-clipboard-image-v1",
            Self::ClipboardImageReply => b"hawk-clipboard-image-reply-v1",
            Self::File => b"hawk-file-v1",
            Self::Shell => b"hawk-shell-v1",
            Self::Metrics => b"hawk-metrics-v1",
            Self::Audio => b"hawk-audio-v1",
            Self::Config => b"hawk-config-v1",
            Self::Sas => b"hawk-sas-v1",
            Self::EndProcess => b"hawk-end-process-v1",
        }
    }

    /// Which of the receiving keys it's under. Those the relay queues apart
    /// have a key, and so a counter, of their own; the rest share one.
    fn key(self) -> usize {
        match self {
            Self::Clipboard | Self::ClipboardImageReply | Self::Sas | Self::EndProcess => 0,
            Self::File => 1,
            Self::Shell => 2,
            Self::Metrics => 3,
            Self::Audio => 4,
            Self::Config => 5,
            Self::ClipboardImage => 6,
        }
    }
}

/// A message on one of the channels that carry a header and data (files,
/// shells, metrics, sound devices, config, pictures).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub op: u8,
    pub header: Value,
    pub data: Vec<u8>,
}

impl Message {
    /// The other side of [`ViewSession::seal_message`].
    pub fn parse(plain: &[u8]) -> Option<Self> {
        let (&[op, high, low], rest) = plain.split_first_chunk::<3>()?;
        let (header, data) = rest.split_at_checked(usize::from(u16::from_be_bytes([high, low])))?;
        Some(Self { op, header: serde_json::from_slice(header).ok()?, data: data.to_vec() })
    }
}

/// A decrypted frame: an H.264 access unit (Annex B), or a packet of Opus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub keyframe: bool,
    pub audio: bool,
    /// Microseconds, on the machine's clock.
    pub timestamp: i64,
    pub data: Vec<u8>,
}

struct Receiving {
    key: AesKey,
    counter: u64,
}

struct Keys {
    permissions: Permissions,
    input: AesKey,
    counter: u64,
    wrap: AesKey,
    receiving: [Receiving; 7],
    stream: VecDeque<(u32, AesKey)>,
}

pub struct ViewSession {
    machine: TrustedMachine,
    join: Signed,
    /// Used up by the exchange.
    exchange: Option<EphemeralPrivateKey>,
    keys: Option<Keys>,
}

impl ViewSession {
    /// A signed request to view `machine`, with a fresh exchange key.
    ///
    /// # Panics
    /// If the operating system has no random numbers to give.
    pub fn start(identity: &Identity, machine: TrustedMachine) -> Self {
        let exchange = EphemeralPrivateKey::generate(&ECDH_P256, &SystemRandom::new())
            .expect("OS random number generator unavailable");
        let public = exchange.compute_public_key().expect("P-256 keys have a public half");
        let time = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
        let join = identity.sign(statement::build(
            "hawk-join-v1",
            &[
                ("machine", &machine.id),
                ("viewer", &to_base64(identity.public_key())),
                ("ephemeral", &to_base64(public.as_ref())),
                ("fleet_number", &machine.number.to_string()),
                ("time", &time.to_string()),
            ],
        ));
        Self { machine, join, exchange: Some(exchange), keys: None }
    }

    /// What to send the machine.
    pub fn join(&self) -> &Signed {
        &self.join
    }

    pub fn machine_id(&self) -> &str {
        &self.machine.id
    }

    /// What the machine lets this viewer do, once it accepted.
    pub fn permissions(&self) -> Option<&Permissions> {
        self.keys.as_ref().map(|keys| &keys.permissions)
    }

    /// Whether that's the answer to this request, and not to one before it.
    /// Says nothing about whether it holds up.
    pub fn is_answered_by(&self, answer: &Answer) -> bool {
        let join = to_base64(&sha256(self.join.statement.as_bytes()));
        statement::parse(&answer.statement, "hawk-accept-v1").is_some_and(|fields| fields.get("join") == Some(&join.as_str()))
    }

    /// Checks the machine's answer and derives the session's keys from it.
    pub fn accept(&mut self, answer: &Answer) -> Result<Permissions, SessionError> {
        if !statement::verify(&self.machine.key, &answer.statement, &answer.signature) {
            return Err(SessionError::BadSignature);
        }
        let join_hash = sha256(self.join.statement.as_bytes());
        let fields = statement::parse(&answer.statement, "hawk-accept-v1").ok_or(SessionError::Mismatch)?;
        let field = |name| fields.get(name).copied().ok_or(SessionError::Mismatch);
        if field("machine")? != self.machine.id || field("join")? != to_base64(&join_hash) {
            return Err(SessionError::Mismatch);
        }
        let permissions = Permissions::read(field("permissions")?).ok_or(SessionError::Mismatch)?;
        let peer = from_base64(field("ephemeral")?).map_err(|_| SessionError::Mismatch)?;
        // An answer that was already used can't be used again.
        let exchange = self.exchange.take().ok_or(SessionError::Mismatch)?;
        let mut keys = agree_ephemeral(exchange, &UnparsedPublicKey::new(&ECDH_P256, peer), |shared| {
            Keys::derive(shared, &join_hash, permissions.clone())
        })
        .map_err(|_| SessionError::Mismatch)?;
        // Someone who may not watch the screen is never given its key.
        if !answer.wrapped_key.is_empty() {
            keys.add_stream_key(&answer.wrapped_key)?;
        }
        self.keys = Some(keys);
        Ok(permissions)
    }

    /// Takes the key the stream moved to.
    pub fn add_stream_key(&mut self, wrapped: &str) -> Result<(), SessionError> {
        self.keys.as_mut().ok_or(SessionError::NotAccepted)?.add_stream_key(wrapped)
    }

    /// None for a frame this session can't open: under a key it was never
    /// given, or tampered with.
    pub fn open_frame(&self, bytes: &[u8]) -> Option<Frame> {
        self.keys.as_ref()?.open_frame(bytes)
    }

    /// Seals a request for the machine. The machine wants them in the order
    /// they were sealed, so send them in that order.
    pub fn seal(&mut self, request: Request, plain: &[u8]) -> Result<String, SessionError> {
        Ok(self.keys.as_mut().ok_or(SessionError::NotAccepted)?.seal(request, plain))
    }

    /// The same for a channel with headers.
    pub fn seal_message(
        &mut self,
        request: Request,
        op: u8,
        header: &impl Serialize,
        data: &[u8],
    ) -> Result<String, SessionError> {
        let header = serde_json::to_vec(header).map_err(|_| SessionError::TooLong)?;
        let length = u16::try_from(header.len()).map_err(|_| SessionError::TooLong)?;
        self.seal(request, &[&[op], length.to_be_bytes().as_slice(), &header, data].concat())
    }

    /// None for anything that doesn't open, or that was seen before. Call it
    /// in the order things arrived.
    pub fn open(&mut self, reply: Reply, sealed: &str) -> Option<Vec<u8>> {
        self.keys.as_mut()?.open(reply, sealed)
    }

    pub fn open_message(&mut self, reply: Reply, sealed: &str) -> Option<Message> {
        Message::parse(&self.open(reply, sealed)?)
    }
}

impl Keys {
    fn derive(shared: &[u8], join_hash: &[u8; 32], permissions: Permissions) -> Self {
        let keys = hkdf::<288>(shared, join_hash, "hawk-session-v1");
        let key = |index: usize| {
            let (keys, _) = keys.as_chunks::<32>();
            AesKey::new(&keys[index])
        };
        Self {
            permissions,
            input: key(0),
            counter: 0,
            wrap: key(1),
            receiving: std::array::from_fn(|index| Receiving { key: key(index + 2), counter: 0 }),
            stream: VecDeque::new(),
        }
    }

    fn add_stream_key(&mut self, wrapped: &str) -> Result<(), SessionError> {
        let opened = from_base64(wrapped).and_then(|wrapped| self.wrap.unseal(&wrapped, b"hawk-stream-key-v1"));
        let plain = zeroize::Zeroizing::new(opened.map_err(|_: CryptoError| SessionError::BadStreamKey)?);
        let (id, key) = plain.split_first_chunk::<4>().ok_or(SessionError::BadStreamKey)?;
        let id = u32::from_be_bytes(*id);
        let key = AesKey::new(key.try_into().map_err(|_| SessionError::BadStreamKey)?);
        self.stream.retain(|(known, _)| *known != id);
        self.stream.push_front((id, key));
        self.stream.truncate(STREAM_KEYS);
        Ok(())
    }

    fn open_frame(&self, bytes: &[u8]) -> Option<Frame> {
        if bytes.len() < FRAME_HEADER_LEN + TAG_LEN || bytes[0] != FRAME_ENCRYPTED {
            return None;
        }
        let (header, sealed) = bytes.split_at(FRAME_HEADER_LEN);
        let (aad, nonce) = header.split_at(FRAME_AAD_LEN);
        let id = u32::from_be_bytes(aad[10..14].try_into().ok()?);
        let (_, key) = self.stream.iter().find(|(known, _)| *known == id)?;
        Some(Frame {
            keyframe: aad[1] & FRAME_KEYFRAME != 0,
            audio: aad[1] & FRAME_AUDIO != 0,
            timestamp: i64::from_le_bytes(aad[2..10].try_into().ok()?),
            data: key.decrypt(nonce.try_into().ok()?, sealed, aad).ok()?,
        })
    }

    fn seal(&mut self, request: Request, plain: &[u8]) -> String {
        self.counter += 1;
        let sealed = self.input.encrypt(counter_nonce(self.counter), plain, request.aad());
        to_base64(&[self.counter.to_be_bytes().as_slice(), &sealed].concat())
    }

    fn open(&mut self, reply: Reply, sealed: &str) -> Option<Vec<u8>> {
        let bytes = from_base64(sealed).ok()?;
        let (counter, sealed) = bytes.split_first_chunk::<COUNTER_LEN>()?;
        let counter = u64::from_be_bytes(*counter);
        let receiving = &mut self.receiving[reply.key()];
        if counter <= receiving.counter {
            return None;
        }
        let plain = receiving.key.decrypt(counter_nonce(counter), sealed, reply.aad()).ok()?;
        receiving.counter = counter;
        Some(plain)
    }
}

#[cfg(test)]
mod tests;
