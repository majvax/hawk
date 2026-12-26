//! MediaCodec, drawing straight onto the Surface behind Flutter's texture.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;

use anyhow::{Result, anyhow};
use jni_sys::{JNIEnv, jobject};
use ndk::media::media_codec::{
    DequeuedInputBufferResult, DequeuedOutputBufferInfoResult, InputBuffer, MediaCodec, MediaCodecDirection,
};
use ndk::media::media_format::MediaFormat;
use ndk::media_error::MediaError;
use ndk::native_window::NativeWindow;

use super::pace::Pace;
use super::{Picture, Pictures, Progress};

/// The Surface to draw on, and how many there have been: Android takes it
/// away while the app is in the background and gives another one later.
static SURFACE: Mutex<(u64, Option<NativeWindow>)> = Mutex::new((0, None));
static CHANGED: Condvar = Condvar::new();

/// How long to wait before looking at whether the surface or view is gone.
const CHECK_EVERY: Duration = Duration::from_millis(50);

/// `MainActivity.setSurface`; null when Android takes the surface away.
///
/// # Safety
/// Called by the Java runtime, with a valid environment and Surface.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_io_github_majvax_hawk_MainActivity_setSurface(
    env: *mut JNIEnv,
    _activity: jobject,
    surface: jobject,
) {
    // SAFETY: as above; a null surface isn't looked at.
    let window = if surface.is_null() { None } else { unsafe { NativeWindow::from_surface(env, surface) } };
    let mut current = SURFACE.lock().unwrap_or_else(PoisonError::into_inner);
    *current = (current.0 + 1, window);
    CHANGED.notify_all();
}

fn generation() -> u64 {
    SURFACE.lock().unwrap_or_else(PoisonError::into_inner).0
}

/// The codec, shared by the thread that feeds it and the one that empties
/// it.
struct Shared(MediaCodec);

// SAFETY: AMediaCodec may be used from several threads at once: its input
// and output sides are made for that.
unsafe impl Sync for Shared {}

pub fn decode(pictures: &Pictures, progress: &Progress) {
    loop {
        // Whatever comes while there's nowhere to draw is thrown away.
        let current = SURFACE.lock().unwrap_or_else(PoisonError::into_inner);
        let (current, _) = CHANGED.wait_timeout(current, CHECK_EVERY).unwrap_or_else(PoisonError::into_inner);
        let (generation, window) = (current.0, current.1.clone());
        drop(current);
        let Some(window) = window else {
            if drain(pictures) {
                continue;
            }
            return;
        };
        match play(pictures, progress, &window, generation) {
            Ok(true) => {}
            Ok(false) => return,
            Err(error) => {
                progress.failed(error);
                std::thread::sleep(CHECK_EVERY);
            }
        }
    }
}

/// False once the view is over.
fn drain(pictures: &Pictures) -> bool {
    loop {
        match pictures.try_recv() {
            Ok(_) => {}
            Err(std::sync::mpsc::TryRecvError::Empty) => return true,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => return false,
        }
    }
}

/// Until the surface changes (true) or the view is over (false).
fn play(pictures: &Pictures, progress: &Progress, window: &NativeWindow, surface: u64) -> Result<bool> {
    let mut format = MediaFormat::new();
    format.set_str("mime", "video/avc");
    // A guess: the stream itself says, and MediaCodec follows it.
    format.set_i32("width", 1920);
    format.set_i32("height", 1080);
    // No holding pictures back for reordering; the stream has none.
    format.set_i32("low-latency", 1);
    format.set_i32("priority", 0);
    let codec =
        MediaCodec::from_decoder_type("video/avc").ok_or_else(|| anyhow!("this device has no H.264 decoder"))?;
    codec.configure(&format, Some(window), MediaCodecDirection::Decoder)?;
    codec.start()?;
    let codec = Shared(codec);
    let stopping = AtomicBool::new(false);
    let result = std::thread::scope(|scope| {
        let output = scope.spawn(|| show(&codec, progress, &stopping));
        let result = feed(pictures, progress, &codec, surface, &output);
        stopping.store(true, Ordering::Relaxed);
        match output.join() {
            Ok(shown) => shown.and(result).map_err(Into::into),
            Err(panic) => std::panic::resume_unwind(panic),
        }
    });
    let _ = codec.0.stop();
    result
}

fn feed(
    pictures: &Pictures,
    progress: &Progress,
    codec: &Shared,
    surface: u64,
    output: &std::thread::ScopedJoinHandle<'_, Result<(), MediaError>>,
) -> Result<bool, MediaError> {
    // This codec hasn't seen the pictures before, wherever the stream is.
    let mut needs_keyframe = true;
    let over = || generation() != surface || output.is_finished();
    loop {
        if over() {
            return Ok(true);
        }
        let picture = match pictures.recv_timeout(CHECK_EVERY) {
            Ok(picture) => picture,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return Ok(false),
        };
        if needs_keyframe && !picture.keyframe {
            continue;
        }
        // One that just started can take a while to have room, and without its
        // first picture it could do nothing with the next ones.
        let input = loop {
            match codec.0.dequeue_input_buffer(CHECK_EVERY)? {
                DequeuedInputBufferResult::Buffer(input) => break input,
                DequeuedInputBufferResult::TryAgainLater if over() => return Ok(true),
                DequeuedInputBufferResult::TryAgainLater => {}
            }
        };
        needs_keyframe = !queue(codec, progress, &picture, input)?;
    }
}

/// False if the picture is too large to go in.
fn queue(
    codec: &Shared,
    progress: &Progress,
    picture: &Picture,
    mut input: InputBuffer<'_>,
) -> Result<bool, MediaError> {
    let room = input.buffer_mut();
    let fits = picture.data.len() <= room.len();
    if fits {
        for (to, from) in room.iter_mut().zip(&picture.data) {
            to.write(*from);
        }
        progress.decoding(picture);
    }
    let size = if fits { picture.data.len() } else { 0 };
    codec.0.queue_input_buffer(input, 0, size, picture.timestamp.cast_unsigned(), 0)?;
    Ok(fits)
}

/// Draws each picture as soon as it's decoded, unless it's late.
fn show(codec: &Shared, progress: &Progress, stopping: &AtomicBool) -> Result<(), MediaError> {
    let mut pace = Pace::default();
    while !stopping.load(Ordering::Relaxed) {
        match codec.0.dequeue_output_buffer(CHECK_EVERY)? {
            DequeuedOutputBufferInfoResult::Buffer(picture) => {
                let timestamp = picture.info().presentation_time_us();
                let delay = progress.decoded(timestamp);
                let draw = delay.is_none_or(|delay| pace.should_draw(delay));
                codec.0.release_output_buffer(picture, draw)?;
                if draw {
                    progress.shown(delay);
                }
            }
            DequeuedOutputBufferInfoResult::OutputFormatChanged => {
                let format = codec.0.output_format();
                // The buffer can be larger than the picture in it (1088 rows
                // for 1080).
                let side = |name: &str, from: &str, to: &str| match (format.i32(from), format.i32(to)) {
                    (Some(from), Some(to)) => Some(to - from + 1),
                    _ => format.i32(name),
                };
                let (width, height) =
                    (side("width", "crop-left", "crop-right"), side("height", "crop-top", "crop-bottom"));
                if let (Some(Ok(width)), Some(Ok(height))) = (width.map(u32::try_from), height.map(u32::try_from)) {
                    progress.size(width, height);
                }
            }
            DequeuedOutputBufferInfoResult::TryAgainLater | DequeuedOutputBufferInfoResult::OutputBuffersChanged => {}
        }
    }
    Ok(())
}
