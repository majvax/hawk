//! AAudio, which picks the speaker or headphones and converts to their rate.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Result;
use ndk::audio::{
    AudioCallbackResult, AudioFormat, AudioPerformanceMode, AudioSharingMode, AudioStream, AudioStreamBuilder,
};

use super::{CHANNELS, RATE, Shared};

pub struct Output {
    broken: Arc<AtomicBool>,
    /// Plays until it's dropped.
    _stream: AudioStream,
}

impl Output {
    pub fn open(shared: Arc<Shared>) -> Result<Self> {
        let broken = Arc::new(AtomicBool::new(false));
        let theirs = broken.clone();
        let stream = AudioStreamBuilder::new()?
            .sample_rate(RATE as i32)
            .channel_count(CHANNELS as i32)
            .format(AudioFormat::PCM_Float)
            .performance_mode(AudioPerformanceMode::LowLatency)
            .sharing_mode(AudioSharingMode::Shared)
            .data_callback(Box::new(move |_, speakers, frames| {
                let length = usize::try_from(frames).unwrap_or_default() * CHANNELS;
                // SAFETY: AAudio's own buffer, of this many frames in the
                // format asked for, ours until this returns.
                shared.fill(unsafe { std::slice::from_raw_parts_mut(speakers.cast::<f32>(), length) });
                AudioCallbackResult::Continue
            }))
            // As when headphones are plugged in or out.
            .error_callback(Box::new(move |_, error| {
                log::info!("the speakers: {error}");
                theirs.store(true, Ordering::Relaxed);
            }))
            .open_stream()?;
        stream.request_start()?;
        Ok(Self { broken, _stream: stream })
    }

    pub fn is_broken(&self) -> bool {
        self.broken.load(Ordering::Relaxed)
    }
}
