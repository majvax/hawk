//! The machine's sound: 20 ms packets of Opus (agent/windows/capture/audio.cpp), decoded
//! and played on a thread of their own.
//!
//! They play as soon as they can, a little apart from the picture, as in the
//! dashboard's default mode (dashboard/src/stream/soundMode.ts). A quiet machine
//! sends nothing.

use std::collections::VecDeque;
use std::ffi::CStr;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};

#[cfg(target_os = "android")]
#[path = "android.rs"]
mod output;
#[cfg(any(target_os = "linux", windows))]
#[path = "desktop.rs"]
mod output;
#[cfg(not(any(target_os = "android", target_os = "linux", windows)))]
#[path = "none.rs"]
mod output;

use output::Output;

const RATE: u32 = 48_000;
const CHANNELS: usize = 2;

const fn samples(ms: usize) -> usize {
    RATE as usize / 1000 * ms * CHANNELS
}

/// Held before the first sound after a gap, for the network to be late with
/// the next ones.
const CUSHION: usize = samples(80);

/// With more than this waiting, the oldest is skipped, down to the cushion:
/// what a stall delays would stay late for as long as there's sound.
const MOST: usize = samples(240);

/// A smaller delay is worked off a little at a time: if there was more than
/// the cushion and this much waiting all through so many packets (2 s), this
/// much is skipped.
const STEP: usize = samples(20);
const WATCHED: usize = 100;

/// Packets waiting for the decoder, which only opening the speakers keeps
/// from taking them at once.
const MAX_WAITING: usize = 50;

/// The speakers are let go of after this long without sound.
const QUIET: Duration = Duration::from_secs(10);

/// Before trying again to open speakers that don't.
const RETRY: Duration = Duration::from_secs(5);

/// Decoded, on its way to the speakers.
#[derive(Default)]
struct Queue {
    sound: VecDeque<f32>,
    /// The least there was waiting before a packet, and how many packets
    /// that's been watched for.
    least: usize,
    watched: usize,
}

impl Queue {
    fn push(&mut self, sound: &[f32]) {
        let waiting = self.sound.len();
        if waiting == 0 {
            self.sound.extend([0.0; CUSHION]);
        }
        self.sound.extend(sound);
        if self.sound.len() > MOST {
            self.sound.drain(..self.sound.len() - CUSHION);
            self.watched = 0;
            return;
        }
        self.least = if self.watched == 0 { waiting } else { self.least.min(waiting) };
        self.watched += 1;
        if self.watched == WATCHED {
            if self.least >= CUSHION + STEP {
                self.sound.drain(..STEP);
            }
            self.watched = 0;
        }
    }

    fn fill(&mut self, speakers: &mut [f32]) {
        for sample in speakers {
            *sample = self.sound.pop_front().unwrap_or_default();
        }
    }
}

/// Between the thread, the speakers and the app.
struct Shared {
    muted: Arc<AtomicBool>,
    queue: Mutex<Queue>,
    failure: Mutex<Option<String>>,
}

impl Shared {
    fn queue<T>(&self, act: impl FnOnce(&mut Queue) -> T) -> T {
        act(&mut self.queue.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// What the speakers play next: both channels, one after the other.
    fn fill(&self, speakers: &mut [f32]) {
        self.queue(|queue| queue.fill(speakers));
        if self.muted.load(Ordering::Relaxed) {
            speakers.fill(0.0);
        }
    }
}

pub struct Sound {
    packets: SyncSender<Vec<u8>>,
    shared: Arc<Shared>,
}

impl Sound {
    /// The thread ends when this is dropped, and the sound with it.
    pub fn start(muted: Arc<AtomicBool>) -> Self {
        let (packets, waiting) = sync_channel(MAX_WAITING);
        let shared = Arc::new(Shared { muted, queue: Mutex::default(), failure: Mutex::default() });
        let theirs = shared.clone();
        std::thread::Builder::new()
            .name("sound".into())
            .spawn(move || {
                if let Err(error) = play(&waiting, &theirs) {
                    theirs.failed(&error);
                }
            })
            .expect("the system can start a thread");
        Self { packets, shared }
    }

    pub fn push(&self, packet: Vec<u8>) {
        if !self.shared.muted.load(Ordering::Relaxed) {
            // One that doesn't fit is a click, not a delay.
            let _ = self.packets.try_send(packet);
        }
    }

    /// The sound on its way to the speakers; None while it's quiet.
    pub fn waiting(&self) -> Option<Duration> {
        let samples = self.shared.queue(|queue| queue.sound.len());
        let ms = samples / self::samples(1);
        (ms > 0).then(|| Duration::from_millis(ms as u64))
    }

    /// Why nothing is heard, once.
    pub fn take_failure(&self) -> Option<String> {
        self.shared.failure.lock().unwrap_or_else(PoisonError::into_inner).take()
    }
}

impl Shared {
    fn failed(&self, error: &anyhow::Error) {
        log::error!("no sound: {error:#}");
        *self.failure.lock().unwrap_or_else(PoisonError::into_inner) = Some(format!("{error:#}"));
    }
}

fn play(packets: &Receiver<Vec<u8>>, shared: &Arc<Shared>) -> Result<()> {
    let mut decoder = Decoder::new()?;
    let mut output = None::<Output>;
    let (mut heard, mut tried) = (Instant::now(), None::<Instant>);
    let mut told = false;
    loop {
        match packets.recv_timeout(QUIET / 20) {
            Ok(mut packet) => {
                heard = Instant::now();
                // Unplugged, say. Another may have taken its place.
                if output.as_ref().is_some_and(Output::is_broken) {
                    output = None;
                }
                if output.is_none() && tried.is_none_or(|at| at.elapsed() > RETRY) {
                    tried = Some(Instant::now());
                    match Output::open(shared.clone()) {
                        Ok(opened) => {
                            (output, tried) = (Some(opened), None);
                            // What came meanwhile is late already.
                            while let Ok(newer) = packets.try_recv() {
                                packet = newer;
                            }
                        }
                        Err(error) if !told => {
                            shared.failed(&error);
                            told = true;
                        }
                        Err(_) => {}
                    }
                }
                match decoder.decode(&packet) {
                    Ok(sound) if output.is_some() => shared.queue(|queue| queue.push(sound)),
                    Ok(_) => {}
                    Err(error) => log::warn!("a packet of sound: {error}"),
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                if heard.elapsed() > QUIET || shared.muted.load(Ordering::Relaxed) {
                    output = None;
                    shared.queue(|queue| queue.sound.clear());
                }
            }
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
    }
}

/// libopus's.
struct Decoder {
    state: NonNull<opusic_sys::OpusDecoder>,
    sound: Vec<f32>,
}

impl Decoder {
    fn new() -> Result<Self> {
        let mut error = 0;
        // SAFETY: it only writes the error, and what it returns is checked.
        let state = unsafe { opusic_sys::opus_decoder_create(RATE as _, CHANNELS as _, &mut error) };
        match NonNull::new(state) {
            // The longest packet there is.
            Some(state) if error == 0 => Ok(Self { state, sound: vec![0.0; samples(120)] }),
            _ => bail!("the decoder: {}", explain(error)),
        }
    }

    fn decode(&mut self, packet: &[u8]) -> Result<&[f32]> {
        // Without data it would make something up for a lost packet.
        if packet.is_empty() {
            bail!("it's empty");
        }
        let room = self.sound.len() / CHANNELS;
        // SAFETY: the state is ours alone, and both lengths are true.
        let decoded = unsafe {
            opusic_sys::opus_decode_float(
                self.state.as_ptr(),
                packet.as_ptr(),
                packet.len().try_into()?,
                self.sound.as_mut_ptr(),
                room.try_into()?,
                0,
            )
        };
        match usize::try_from(decoded) {
            Ok(decoded) => Ok(&self.sound[..decoded * CHANNELS]),
            Err(_) => bail!(explain(decoded)),
        }
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: made by opus_decoder_create, and not used after this.
        unsafe { opusic_sys::opus_decoder_destroy(self.state.as_ptr()) }
    }
}

fn explain(error: i32) -> String {
    // SAFETY: it's one of the library's own texts, which are there for good.
    unsafe { CStr::from_ptr(opusic_sys::opus_strerror(error)) }.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Half a second at 96 kbit/s, as a machine encodes it: 440 Hz on the
    /// left, 660 Hz on the right. Each packet after its length, in two bytes.
    const TONES: &[u8] = include_bytes!("tones.bin");

    fn packets() -> Vec<&'static [u8]> {
        let mut rest = TONES;
        std::iter::from_fn(|| {
            let (length, after) = rest.split_first_chunk::<2>()?;
            let (packet, after) = after.split_at(usize::from(u16::from_le_bytes(*length)));
            rest = after;
            Some(packet)
        })
        .collect()
    }

    /// How loud this frequency is in a channel.
    fn level(sound: &[f32], channel: usize, frequency: f32) -> f32 {
        let channel: Vec<_> = sound.iter().skip(channel).step_by(CHANNELS).collect();
        let (mut sine, mut cosine) = (0.0, 0.0);
        for (at, sample) in channel.iter().enumerate() {
            let turn = at as f32 / RATE as f32 * frequency * std::f32::consts::TAU;
            sine += *sample * turn.sin();
            cosine += *sample * turn.cos();
        }
        2.0 * sine.hypot(cosine) / channel.len() as f32
    }

    #[test]
    fn each_channel_has_its_own_sound() {
        let mut decoder = Decoder::new().unwrap();
        let mut sound = Vec::new();
        for packet in packets() {
            let decoded = decoder.decode(packet).unwrap();
            assert_eq!(decoded.len(), samples(20));
            sound.extend_from_slice(decoded);
        }
        // Past the start, a whole number of both waves.
        let sound = &sound[samples(100)..samples(400)];
        assert!((level(sound, 0, 440.0) - 0.4).abs() < 0.02, "{}", level(sound, 0, 440.0));
        assert!((level(sound, 1, 660.0) - 0.3).abs() < 0.02, "{}", level(sound, 1, 660.0));
        assert!(level(sound, 0, 660.0) < 0.01 && level(sound, 1, 440.0) < 0.01);
    }

    #[test]
    fn a_broken_packet_is_refused_and_the_next_one_plays() {
        let mut decoder = Decoder::new().unwrap();
        assert!(decoder.decode(&[]).is_err());
        assert!(decoder.decode(&[0xff; 3]).is_err());
        assert_eq!(decoder.decode(packets()[0]).unwrap().len(), samples(20));
    }

    #[test]
    fn a_gap_is_silent_and_starts_a_new_cushion() {
        let mut queue = Queue::default();
        let mut speakers = vec![9.0; samples(100)];
        queue.push(&[0.5; samples(20)]);
        queue.fill(&mut speakers);
        assert!(speakers[..CUSHION].iter().all(|sample| *sample == 0.0));
        assert!(speakers[CUSHION..].iter().all(|sample| *sample == 0.5));
        queue.fill(&mut speakers);
        assert!(speakers.iter().all(|sample| *sample == 0.0));
        queue.push(&[0.5; samples(20)]);
        assert_eq!(queue.sound.len(), CUSHION + samples(20));
    }

    #[test]
    fn what_a_stall_delayed_is_skipped() {
        let mut queue = Queue::default();
        let mut most = 0;
        for packet in 0..50_u8 {
            queue.push(&[f32::from(packet); samples(20)]);
            most = most.max(queue.sound.len());
        }
        assert!(most <= MOST);
        // What's left is the newest.
        assert_eq!(queue.sound.back(), Some(&49.0));
        assert!(queue.sound.len() >= CUSHION);
    }

    /// Packets and speakers in step, for this many seconds. What's waiting
    /// at the end.
    fn play_on(queue: &mut Queue, seconds: usize) -> usize {
        for _ in 0..seconds * 50 {
            queue.push(&[0.5; samples(20)]);
            queue.fill(&mut [0.0; samples(20)]);
        }
        queue.sound.len()
    }

    #[test]
    fn a_smaller_delay_is_worked_off_and_the_cushion_stays() {
        let mut queue = Queue::default();
        let usual = play_on(&mut queue, 10);
        assert_eq!(usual, CUSHION);
        for _ in 0..5 {
            queue.push(&[0.5; samples(20)]);
        }
        assert!(play_on(&mut queue, 1) > usual + STEP);
        let after = play_on(&mut queue, 12);
        assert!((usual..usual + STEP).contains(&after), "{after}");
        assert_eq!(play_on(&mut queue, 20), after);
    }

    #[test]
    fn muted_it_is_silent_at_once() {
        let muted = Arc::new(AtomicBool::new(false));
        let shared = Shared { muted: muted.clone(), queue: Mutex::default(), failure: Mutex::default() };
        shared.queue(|queue| queue.sound.extend([0.5; 8]));
        let mut speakers = [9.0; 4];
        shared.fill(&mut speakers);
        assert_eq!(speakers, [0.5; 4]);
        muted.store(true, Ordering::Relaxed);
        shared.fill(&mut speakers);
        assert_eq!(speakers, [0.0; 4]);
    }
}
