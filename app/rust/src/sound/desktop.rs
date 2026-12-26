//! The speakers on Windows (WASAPI) and Linux (ALSA, which PipeWire and
//! PulseAudio answer for).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, ErrorKind, StreamConfig};

use super::{CHANNELS, RATE, Shared};

/// 10 ms at a time. The system's own choice can be ten times that.
const PERIOD: u32 = RATE / 100;

pub struct Output {
    broken: Arc<AtomicBool>,
    /// Plays until it's dropped.
    _stream: cpal::Stream,
}

impl Output {
    pub fn open(shared: Arc<Shared>) -> Result<Self> {
        let device = cpal::default_host().default_output_device().context("this computer has no speakers")?;
        let broken = Arc::new(AtomicBool::new(false));
        // Whatever the speakers' own rate, the system converts to it.
        let build = |buffer_size| {
            let (shared, broken) = (shared.clone(), broken.clone());
            device.build_output_stream(
                StreamConfig { channels: CHANNELS as u16, sample_rate: RATE, buffer_size },
                move |speakers: &mut [f32], _: &_| shared.fill(speakers),
                move |error| {
                    log::warn!("the speakers: {error}");
                    if matches!(
                        error.kind(),
                        ErrorKind::DeviceNotAvailable | ErrorKind::HostUnavailable | ErrorKind::StreamInvalidated
                    ) {
                        broken.store(true, Ordering::Relaxed);
                    }
                },
                None,
            )
        };
        let stream = build(BufferSize::Fixed(PERIOD)).or_else(|_| build(BufferSize::Default))?;
        stream.play()?;
        Ok(Self { broken, _stream: stream })
    }

    pub fn is_broken(&self) -> bool {
        self.broken.load(Ordering::Relaxed)
    }
}
