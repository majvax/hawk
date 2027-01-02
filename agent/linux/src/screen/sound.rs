//! What this computer plays, for the viewers, as in
//! agent/windows/capture/audio.cpp. It's taken from the sound server of whoever
//! this runs as, in PulseAudio's own protocol, which PipeWire speaks too: this
//! program is static, so it can't load their libraries.

use std::convert::Infallible;
use std::ffi::CString;
use std::io::{Cursor, Read};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::ptr::NonNull;
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError};
use std::time::{Duration, Instant};

use opusic_sys::{
    OPUS_APPLICATION_AUDIO, OPUS_SET_BITRATE_REQUEST, OpusEncoder, opus_encode_float, opus_encoder_create, opus_encoder_ctl,
    opus_encoder_destroy,
};
use pulseaudio::protocol::{
    self, AuthParams, AuthReply, ChannelMap, Command, CommandReply, CreateRecordStreamReply, Prop, Props, RecordStreamParams,
    SampleFormat, SampleSpec, ServerInfo, SetClientNameReply, SinkInfoList,
    stream::{BufferAttr, StreamFlags},
};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::{Sender, error::TrySendError};

use super::Event;

const RATE: u32 = 48_000;
const CHANNELS: u8 = 2;
/// 20 ms, a packet's worth.
const FRAME: usize = RATE as usize / 50;
const FRAME_TIME: i64 = 20_000;
const BITRATE: i32 = 96_000;
const MAX_PACKET: usize = 1500;
/// Below this a frame is silence, and isn't sent.
const SILENCE: f32 = 1.0e-5;
/// Between looks at which output is the default.
const LOOK: Duration = Duration::from_secs(2);
/// For the sound server to answer.
const PATIENCE: Duration = Duration::from_secs(1);
/// Without any sound, silence included. PulseAudio takes two seconds to start.
const QUIET: Duration = Duration::from_secs(5);
/// Between looks at what's asked, while none comes.
const WAIT: Duration = Duration::from_millis(100);
const RETRY: Duration = Duration::from_secs(1);
/// How far what arrives may be from when it was due, before that's believed.
const SLACK: i64 = 40_000;
const COOKIE: usize = 256;
const MAX_MESSAGE: usize = 16 << 20;
/// Of a message that isn't a stream's sound.
const NO_STREAM: u32 = u32::MAX;

/// What sound comes out of.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Output {
    pub id: String,
    pub name: String,
    pub default: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Outputs {
    pub outputs: Vec<Output>,
    /// Empty for the default, whichever that is.
    pub chosen: String,
    /// Why there are none.
    pub error: String,
}

pub enum Ask {
    /// Whether to listen at all.
    On(bool),
    /// Answered with [`Event::Outputs`], as is the next.
    Choose(String),
    List,
}

enum Ended {
    Stop,
    /// Something else is to be listened to.
    Again,
    Failed(String),
}

impl From<String> for Ended {
    fn from(why: String) -> Self {
        Self::Failed(why)
    }
}

// --- The sound server ---

struct Server {
    socket: UnixStream,
    version: u16,
    asked: u32,
}

/// Where it listens.
fn address() -> Option<PathBuf> {
    let said = std::env::var("PULSE_SERVER").ok();
    let said = said.as_deref().map(|said| said.strip_prefix("unix:").unwrap_or(said)).filter(|said| said.starts_with('/'));
    said.map(PathBuf::from).or_else(|| Some(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join("pulse/native")))
}

fn failed(error: impl std::fmt::Display) -> String {
    format!("the sound server: {error}")
}

fn text(text: Option<&CString>) -> String {
    text.map(|text| text.to_string_lossy().into_owned()).unwrap_or_default()
}

impl Server {
    fn connect() -> Result<Self, String> {
        let address = address().ok_or("there's no sound server")?;
        let socket = UnixStream::connect(&address).map_err(|error| format!("no sound server at {}: {error}", address.display()))?;
        socket.set_read_timeout(Some(PATIENCE)).and_then(|()| socket.set_write_timeout(Some(PATIENCE))).map_err(failed)?;
        let mut server = Self { socket, version: protocol::MAX_VERSION, asked: 0 };
        // PipeWire doesn't ask for it, and goes by whose program this is.
        let mut cookie = pulseaudio::cookie_path_from_env().and_then(|path| std::fs::read(path).ok()).unwrap_or_default();
        cookie.resize(COOKIE, 0);
        let hello = AuthParams { version: protocol::MAX_VERSION, supports_shm: false, supports_memfd: false, cookie };
        let answer: AuthReply = server.ask(&Command::Auth(hello))?;
        server.version = server.version.min(answer.version);
        let mut about = Props::new();
        about.set(Prop::ApplicationName, c"Hawk");
        let _: SetClientNameReply = server.ask(&Command::SetClientName(about))?;
        Ok(server)
    }

    /// The next message, whole, and which stream's sound it is.
    fn hear(&mut self) -> Result<(u32, Vec<u8>), String> {
        let mut message = vec![0; protocol::DESCRIPTOR_SIZE];
        self.socket.read_exact(&mut message).map_err(failed)?;
        let head = protocol::read_descriptor(&mut message.as_slice()).map_err(failed)?;
        let length = usize::try_from(head.length).ok().filter(|length| *length <= MAX_MESSAGE);
        message.resize(protocol::DESCRIPTOR_SIZE + length.ok_or("the sound server makes no sense")?, 0);
        self.socket.read_exact(&mut message[protocol::DESCRIPTOR_SIZE..]).map_err(failed)?;
        Ok((head.channel, message))
    }

    /// Whether there's something to hear, after a moment at most.
    fn has_more(&self) -> Result<bool, String> {
        let mut socket = [PollFd::new(&self.socket, PollFlags::IN)];
        let wait = Timespec { tv_sec: 0, tv_nsec: WAIT.as_nanos().try_into().expect("it's short") };
        match poll(&mut socket, Some(&wait)) {
            Ok(ready) => Ok(ready > 0),
            Err(Errno::INTR) => Ok(false),
            Err(error) => Err(failed(error)),
        }
    }

    /// What it says of its own accord, or answers. None for what isn't known.
    fn read(&self, message: &[u8]) -> Option<(u32, Command)> {
        protocol::read_command_message(&mut Cursor::new(message), self.version).ok()
    }

    fn ask<R: CommandReply>(&mut self, command: &Command) -> Result<R, String> {
        self.asked += 1;
        protocol::write_command_message(&mut self.socket, self.asked, command, self.version).map_err(failed)?;
        loop {
            let (stream, message) = self.hear()?;
            let Some((number, kind)) = self.read(&message).filter(|_| stream == NO_STREAM) else { continue };
            match kind {
                _ if number != self.asked => {}
                Command::Error(why) => return Err(failed(why)),
                Command::Reply => {
                    let answer = protocol::read_reply_message(&mut Cursor::new(message), self.version);
                    return answer.map(|(_, answer)| answer).map_err(failed);
                }
                _ => {}
            }
        }
    }

    fn outputs(&mut self) -> Result<Vec<Source>, String> {
        let about: ServerInfo = self.ask(&Command::GetServerInfo)?;
        let default = text(about.default_sink_name.as_ref());
        let all: SinkInfoList = self.ask(&Command::GetSinkInfoList)?;
        let source = |sink: protocol::SinkInfo| {
            let id = text(Some(&sink.name));
            let name = Some(text(sink.description.as_ref())).filter(|name| !name.is_empty()).unwrap_or_else(|| id.clone());
            Some(Source { monitor: sink.monitor_source_name?, output: Output { default: id == default, id, name } })
        };
        Ok(all.into_iter().filter_map(source).collect())
    }

    /// Has it send what goes to that output from now on.
    fn record(&mut self, source: &Source) -> Result<(), String> {
        let length = u32::try_from(FRAME * usize::from(CHANNELS) * size_of::<f32>()).expect("it's short");
        let wanted = RecordStreamParams {
            sample_spec: SampleSpec { format: SampleFormat::Float32Le, channels: CHANNELS, sample_rate: RATE },
            channel_map: ChannelMap::stereo(),
            source_name: Some(source.monitor.clone()),
            buffer_attr: BufferAttr { fragment_size: length, ..BufferAttr::default() },
            // Or once the output is gone it would go on with what there is
            // instead, such as the microphone.
            flags: StreamFlags { no_move: true, adjust_latency: true, ..StreamFlags::default() },
            ..RecordStreamParams::default()
        };
        let got: CreateRecordStreamReply = self.ask(&Command::CreateRecordStream(wanted))?;
        if got.sink_name.as_ref() != Some(&source.monitor) {
            return Err(format!("the sound server gave {:?} for {:?}", got.sink_name, source.monitor));
        }
        Ok(())
    }
}

/// An output, and what it plays is heard from.
struct Source {
    output: Output,
    monitor: CString,
}

/// The one to listen to: the one chosen while it's there, or else the default.
fn pick(sources: Vec<Source>, chosen: &str) -> Option<Source> {
    let wanted = |source: &Source| if chosen.is_empty() { source.output.default } else { source.output.id == chosen };
    let at = sources.iter().position(wanted).or_else(|| sources.iter().position(|source| source.output.default))?;
    sources.into_iter().nth(at)
}

// --- The encoder ---

/// libopus's.
struct Encoder(NonNull<OpusEncoder>);

impl Encoder {
    fn new() -> Result<Self, String> {
        let mut error = 0;
        // SAFETY: it only writes the error, and what it returns is checked.
        let state = unsafe { opus_encoder_create(RATE.cast_signed(), CHANNELS.into(), OPUS_APPLICATION_AUDIO, &raw mut error) };
        let encoder = NonNull::new(state).filter(|_| error == 0).map(Self).ok_or_else(|| format!("libopus: error {error}"))?;
        // SAFETY: that request takes one number.
        unsafe { opus_encoder_ctl(encoder.0.as_ptr(), OPUS_SET_BITRATE_REQUEST, BITRATE) };
        Ok(encoder)
    }

    fn encode(&mut self, frame: &[f32]) -> Option<Vec<u8>> {
        assert_eq!(frame.len(), FRAME * usize::from(CHANNELS));
        let mut packet = vec![0; MAX_PACKET];
        let (samples, room) = (i32::try_from(FRAME).ok()?, i32::try_from(MAX_PACKET).ok()?);
        // SAFETY: the state is ours alone, and both lengths are true.
        let length = unsafe { opus_encode_float(self.0.as_ptr(), frame.as_ptr(), samples, packet.as_mut_ptr(), room) };
        packet.truncate(usize::try_from(length).ok()?);
        Some(packet)
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        // SAFETY: made by opus_encoder_create, and not used after this.
        unsafe { opus_encoder_destroy(self.0.as_ptr()) }
    }
}

/// When each frame began, by when they arrive: that's a little early or late,
/// and the frames follow each other exactly.
#[derive(Default)]
struct Clock {
    next: Option<i64>,
}

impl Clock {
    fn stamp(&mut self, arrived: i64) -> i64 {
        let due = self.next.filter(|due| due.abs_diff(arrived) < SLACK.unsigned_abs());
        let stamp = due.map_or(arrived, |due| due + (arrived - due) / 32);
        self.next = Some(stamp + FRAME_TIME);
        stamp
    }
}

// --- Listening ---

pub struct Listener {
    /// What the pictures' times count from.
    start: Instant,
    on: bool,
    chosen: String,
    /// Apart from the events, and never waited for: late sound is worse than
    /// none.
    packets: Sender<Event>,
    events: Sender<Event>,
}

impl Listener {
    pub fn new(start: Instant, on: bool, packets: Sender<Event>, events: Sender<Event>) -> Self {
        Self { start, on, chosen: String::new(), packets, events }
    }

    /// Until nobody asks any more.
    pub fn run(mut self, asks: &Receiver<Ask>) {
        let mut said = None;
        loop {
            if !self.on {
                let Ok(ask) = asks.recv() else { return };
                self.answer(ask);
                continue;
            }
            let why = match self.listen(asks, &mut said) {
                Err(Ended::Stop) => return,
                Err(Ended::Again) => continue,
                Err(Ended::Failed(why)) => why,
                Ok(never) => match never {},
            };
            if said.as_ref() != Some(&why) {
                tracing::info!("no sound: {why}");
                said = Some(why);
            }
            match asks.recv_timeout(RETRY) {
                Ok(ask) => drop(self.answer(ask)),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    /// Whether something else is to be listened to now.
    fn answer(&mut self, ask: Ask) -> bool {
        let choice = match ask {
            Ask::On(on) => return std::mem::replace(&mut self.on, on) != on,
            Ask::Choose(choice) => Some(choice),
            Ask::List => None,
        };
        let found = Server::connect().and_then(|mut server| server.outputs());
        let (sources, error) = found.map_or_else(|why| (Vec::new(), why), |sources| (sources, String::new()));
        let outputs: Vec<_> = sources.into_iter().map(|source| source.output).collect();
        let news = choice.filter(|choice| *choice != self.chosen && (choice.is_empty() || outputs.iter().any(|output| output.id == *choice)));
        let changed = news.is_some();
        if let Some(choice) = news {
            self.chosen = choice;
        }
        let _ = self.events.blocking_send(Event::Outputs(Outputs { outputs, chosen: self.chosen.clone(), error }));
        changed
    }

    fn listen(&mut self, asks: &Receiver<Ask>, said: &mut Option<String>) -> Result<Infallible, Ended> {
        let mut server = Server::connect()?;
        let source = pick(server.outputs()?, &self.chosen).ok_or_else(|| "there's nothing to play it on".to_owned())?;
        // One of its own, which then says nothing else.
        let mut stream = Server::connect()?;
        stream.record(&source)?;
        let mut encoder = Encoder::new()?;
        tracing::info!("what {} plays is sent", source.output.name);
        *said = None;
        let (mut looked, mut heard) = (Instant::now(), Instant::now());
        let (mut clock, mut pending) = (Clock::default(), Vec::new());
        loop {
            loop {
                match asks.try_recv() {
                    Ok(ask) => {
                        if self.answer(ask) {
                            return Err(Ended::Again);
                        }
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return Err(Ended::Stop),
                }
            }
            if looked.elapsed() > LOOK {
                looked = Instant::now();
                if pick(server.outputs()?, &self.chosen).is_none_or(|now| now.output.id != source.output.id) {
                    return Err(Ended::Again);
                }
            }
            if !stream.has_more()? {
                if heard.elapsed() > QUIET {
                    return Err(Ended::Failed(format!("none comes from {}", source.output.name)));
                }
                continue;
            }
            let (from, message) = stream.hear()?;
            if from == NO_STREAM {
                if let Some((_, Command::RecordStreamKilled(_))) = stream.read(&message) {
                    return Err(Ended::Failed(format!("{} went away", source.output.name)));
                }
                continue;
            }
            heard = Instant::now();
            let (samples, _) = message[protocol::DESCRIPTOR_SIZE..].as_chunks::<4>();
            pending.extend(samples.iter().map(|sample| f32::from_le_bytes(*sample)));
            self.send(&mut pending, &mut encoder, &mut clock)?;
        }
    }

    /// Sends the whole frames there are, unless they're silent.
    fn send(&self, pending: &mut Vec<f32>, encoder: &mut Encoder, clock: &mut Clock) -> Result<(), Ended> {
        let now = i64::try_from(self.start.elapsed().as_micros()).unwrap_or(i64::MAX);
        let length = FRAME * usize::from(CHANNELS);
        let whole = pending.len() / length * length;
        for at in (0..whole).step_by(length) {
            let left = i64::try_from((pending.len() - at) / usize::from(CHANNELS)).unwrap_or(0);
            let time = clock.stamp(now - left * 1_000_000 / i64::from(RATE));
            let frame = &pending[at..at + length];
            if frame.iter().all(|sample| sample.abs() < SILENCE) {
                continue;
            }
            let Some(data) = encoder.encode(frame) else { continue };
            if let Err(TrySendError::Closed(_)) = self.packets.try_send(Event::Sound { time, data }) {
                return Err(Ended::Stop);
            }
        }
        pending.drain(..whole);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(id: &str, default: bool) -> Source {
        Source { output: Output { id: id.into(), name: id.to_uppercase(), default }, monitor: CString::new(format!("{id}.monitor")).unwrap() }
    }

    #[test]
    fn the_one_chosen_is_heard_while_it_is_there() {
        let pick = |chosen| pick(vec![source("desk", false), source("phones", true)], chosen).map(|source| source.output.id);
        assert_eq!(pick("").as_deref(), Some("phones"));
        assert_eq!(pick("desk").as_deref(), Some("desk"));
        assert_eq!(pick("gone").as_deref(), Some("phones"));
        assert!(super::pick(vec![source("desk", false)], "").is_none(), "never some other one");
    }

    #[test]
    fn frames_follow_each_other_whenever_they_arrive() {
        let mut clock = Clock::default();
        let stamps: Vec<_> = [1_000, 29_000, 38_000, 61_500].into_iter().map(|arrived| clock.stamp(arrived)).collect();
        for pair in stamps.windows(2) {
            assert!((pair[1] - pair[0] - FRAME_TIME).abs() < 400, "{stamps:?}");
        }
        assert_eq!(clock.stamp(500_000), 500_000, "after a gap");
    }

    #[test]
    fn it_encodes_what_it_is_given() {
        let mut encoder = Encoder::new().unwrap();
        let tone: Vec<f32> = (0..FRAME * 2).map(|at| (at as f32 / 30.0).sin() / 2.0).collect();
        let packets: Vec<_> = (0..50).map(|_| encoder.encode(&tone).unwrap()).collect();
        let bytes: usize = packets.iter().map(Vec::len).sum();
        assert!((4_000..30_000).contains(&bytes), "{bytes} in a second");
        // Packets of 20 ms, one frame in each (RFC 6716, 3.1).
        assert!(packets.iter().all(|packet| packet[0] & 3 == 0));
    }
}
