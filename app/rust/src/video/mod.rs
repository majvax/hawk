//! Decoding, on a thread of its own, into whatever texture the platform
//! gave Flutter.

use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use crate::api::Stats;

#[cfg(target_os = "android")]
mod android;
#[cfg(target_os = "android")]
use android as platform;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as platform;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as platform;

#[cfg(not(any(windows, target_os = "android", target_os = "linux")))]
mod none;
#[cfg(any(target_os = "android", test))]
mod pace;
#[cfg(any(windows, test))]
mod rgb;
#[cfg(not(any(windows, target_os = "android", target_os = "linux")))]
use none as platform;

/// Pictures waiting for the decoder. More than this and it isn't keeping up:
/// showing them late would only make the delay permanent.
const MAX_WAITING: usize = 16;

/// But this many more while it starts, which can take a phone half a second.
/// It then catches up, where without its first keyframe it would wait for the
/// next one.
const MAX_EARLY: usize = 120;

/// Pictures inside the decoder whose arrival is remembered.
const MAX_DECODING: usize = 64;

/// An H.264 access unit, Annex B.
pub struct Picture {
    pub keyframe: bool,
    pub timestamp: i64,
    pub data: Vec<u8>,
    pub received: Instant,
}

/// What the decoder thread and the connection tell each other.
#[derive(Default)]
pub struct Progress(Mutex<Counts>);

#[derive(Default)]
struct Counts {
    received: u32,
    bytes: usize,
    shown: u32,
    delay: Duration,
    decoding: VecDeque<(i64, Instant)>,
    size: Option<(u32, u32)>,
    size_is_new: bool,
    failure: Option<String>,
    /// A picture has come out of the decoder.
    started: bool,
}

impl Progress {
    fn with<T>(&self, change: impl FnOnce(&mut Counts) -> T) -> T {
        change(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// The decoder took this picture in.
    pub fn decoding(&self, picture: &Picture) {
        self.with(|counts| {
            if counts.decoding.len() == MAX_DECODING {
                counts.decoding.pop_front();
            }
            counts.decoding.push_back((picture.timestamp, picture.received));
        });
    }

    /// The picture with this timestamp is out of the decoder. Gives back how
    /// long ago it arrived.
    pub fn decoded(&self, timestamp: i64) -> Option<Duration> {
        self.with(|counts| {
            counts.started = true;
            let at = counts.decoding.iter().position(|(known, _)| *known == timestamp)?;
            // Those before it are out of the decoder too, or never will be.
            counts.decoding.drain(..=at).next_back().map(|(_, received)| received.elapsed())
        })
    }

    /// A picture was handed to the screen, this long after it arrived.
    pub fn shown(&self, delay: Option<Duration>) {
        self.with(|counts| {
            counts.shown += 1;
            counts.delay += delay.unwrap_or_default();
        });
    }

    /// Decoding stopped for good, or keeps failing.
    #[cfg_attr(not(any(windows, target_os = "android", target_os = "linux")), expect(dead_code))]
    pub fn failed(&self, error: impl std::fmt::Display) {
        log::error!("the video decoder failed: {error}");
        self.with(|counts| counts.failure = Some(error.to_string()));
    }

    #[cfg_attr(not(any(windows, target_os = "android", target_os = "linux")), expect(dead_code))]
    pub fn size(&self, width: u32, height: u32) {
        self.with(|counts| {
            counts.size_is_new |= counts.size != Some((width, height));
            counts.size = Some((width, height));
        });
    }
}

pub struct Video {
    pictures: SyncSender<Picture>,
    progress: Arc<Progress>,
    /// Pictures only build on the one before: after a gap, nothing decodes
    /// until the next keyframe.
    needs_keyframe: bool,
    /// Those that came while the decoder starts, and don't fit in `pictures`.
    early: VecDeque<Picture>,
    /// Pictures in a row that did fit since it started. It has caught up
    /// after as many as `pictures` holds.
    fitting: usize,
}

impl Video {
    /// The thread ends when this is dropped.
    pub fn start() -> Self {
        let (pictures, waiting) = sync_channel(MAX_WAITING);
        let progress = Arc::new(Progress::default());
        let shared = progress.clone();
        std::thread::Builder::new()
            .name("video".into())
            .spawn(move || platform::decode(&waiting, &shared))
            .expect("the system can start a thread");
        Self::new(pictures, progress)
    }

    fn new(pictures: SyncSender<Picture>, progress: Arc<Progress>) -> Self {
        Self { pictures, progress, needs_keyframe: true, early: VecDeque::new(), fitting: 0 }
    }

    pub fn push(&mut self, picture: Picture) {
        let started = self.progress.with(|counts| {
            counts.received += 1;
            counts.bytes += picture.data.len();
            counts.started
        });
        if self.needs_keyframe && !picture.keyframe {
            return;
        }
        self.early.push_back(picture);
        while let Some(picture) = self.early.pop_front() {
            if let Err(TrySendError::Full(picture) | TrySendError::Disconnected(picture)) =
                self.pictures.try_send(picture)
            {
                self.early.push_front(picture);
                break;
            }
        }
        self.needs_keyframe = self.early.len() > if self.fitting < MAX_WAITING { MAX_EARLY } else { 0 };
        if self.needs_keyframe {
            log::info!("the decoder isn't keeping up: waiting for a keyframe");
            self.early.clear();
        }
        if self.fitting < MAX_WAITING {
            self.fitting = if started && self.early.is_empty() { self.fitting + 1 } else { 0 };
        }
    }

    /// Since the last call, which is about a second.
    pub fn take_stats(&self) -> Stats {
        self.progress.with(|counts| {
            let shown = counts.shown;
            let stats = Stats {
                received: counts.received,
                shown,
                kbps: u32::try_from(counts.bytes * 8 / 1000).unwrap_or(u32::MAX),
                decode_ms: counts.delay.as_secs_f64() * 1000.0 / f64::from(shown.max(1)),
                round_trip_ms: None,
                sound_ms: None,
            };
            (counts.received, counts.shown, counts.bytes, counts.delay) = (0, 0, 0, Duration::ZERO);
            stats
        })
    }

    pub fn take_failure(&self) -> Option<String> {
        self.progress.with(|counts| counts.failure.take())
    }

    pub fn take_new_size(&self) -> Option<(u32, u32)> {
        self.progress.with(|counts| std::mem::take(&mut counts.size_is_new).then_some(counts.size).flatten())
    }
}

/// What each platform's `decode` is given.
type Pictures = Receiver<Picture>;

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(timestamp: i64) -> Picture {
        Picture { keyframe: timestamp % 1000 == 0, timestamp, data: Vec::new(), received: Instant::now() }
    }

    fn taken(pictures: &Pictures) -> Vec<i64> {
        pictures.try_iter().map(|picture| picture.timestamp).collect()
    }

    #[test]
    fn nothing_is_lost_while_the_decoder_starts() {
        let (sender, pictures) = sync_channel(MAX_WAITING);
        let mut video = Video::new(sender, Arc::default());
        (0..50).for_each(|at| video.push(picture(at)));
        let mut seen = taken(&pictures);
        video.progress.decoded(0);
        for at in 50..100 {
            video.push(picture(at));
            // Slow again, just as it had them all.
            if !(53..58).contains(&at) {
                seen.extend(taken(&pictures));
            }
        }
        assert_eq!(seen, (0..100).collect::<Vec<_>>());
    }

    #[test]
    fn a_decoder_that_falls_behind_waits_for_a_keyframe() {
        let (sender, pictures) = sync_channel(MAX_WAITING);
        let mut video = Video::new(sender, Arc::default());
        video.progress.decoded(0);
        for at in 0..20 {
            video.push(picture(at));
            assert_eq!(taken(&pictures), [at]);
        }
        (20..50).for_each(|at| video.push(picture(at)));
        assert_eq!(taken(&pictures), (20..36).collect::<Vec<_>>());
        (998..1002).for_each(|at| video.push(picture(at)));
        assert_eq!(taken(&pictures), [1000, 1001]);
    }

    #[test]
    fn one_that_never_starts_does_not_pile_them_up() {
        let (sender, _pictures) = sync_channel(MAX_WAITING);
        let mut video = Video::new(sender, Arc::default());
        for at in 0..5000 {
            video.push(picture(at));
            assert!(video.early.len() <= MAX_EARLY);
        }
    }
}
