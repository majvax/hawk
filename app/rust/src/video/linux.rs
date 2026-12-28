//! The system's FFmpeg, converted to pixels that Flutter copies to the
//! graphics card (app/linux/runner/video_texture.cc).
//!
//! It's opened while the app runs, so that one build works with the versions
//! of every distribution. Hence only functions, and the few fields that have
//! been in the same place since FFmpeg 4.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::ptr::{null, null_mut};
use std::sync::{Mutex, PoisonError};

use anyhow::{Context, Result, anyhow, bail};
use libloading::{Library, Symbol};

use super::{Picture, Pictures, Progress};

/// Versions of libavcodec, libavutil and libswscale that belong together:
/// FFmpeg 9 back to 4.
const VERSIONS: [(u32, u32, u32); 6] = [(63, 61, 10), (62, 60, 9), (61, 59, 8), (60, 58, 7), (59, 57, 6), (58, 56, 5)];

const BT709: c_int = 1; // SWS_CS_ITU709
const FAST_BILINEAR: c_int = 1; // SWS_FAST_BILINEAR
/// 1.0, as swscale writes contrast and saturation.
const UNCHANGED: c_int = 1 << 16;

/// The start of an `AVPacket`.
#[repr(C)]
struct Packet {
    buffer: *mut c_void,
    pts: i64,
    dts: i64,
    data: *mut u8,
    size: c_int,
}

/// The start of an `AVFrame`.
#[repr(C)]
struct Frame {
    data: [*mut u8; 8],
    line_size: [c_int; 8],
    extended_data: *mut *mut u8,
    width: c_int,
    height: c_int,
    samples: c_int,
    format: c_int,
}

/// What Flutter copies, RGBA.
#[derive(Default)]
struct Pixels {
    data: Vec<u8>,
    width: u32,
    height: u32,
}

struct Output {
    /// The newest picture, until Flutter takes it.
    ready: Option<Pixels>,
    /// What Flutter was last given. It stays as it is until Flutter asks
    /// again, on the one thread it draws from.
    shown: Pixels,
    /// To write the next one in.
    spare: Pixels,
    /// Told about each new picture, with its context.
    listener: Option<(extern "C" fn(*mut c_void), *mut c_void)>,
}

// SAFETY: the listener's context is only passed back to it, under the lock.
unsafe impl Send for Output {}

const NOTHING: Pixels = Pixels { data: Vec::new(), width: 0, height: 0 };
static OUTPUT: Mutex<Output> = Mutex::new(Output { ready: None, shown: NOTHING, spare: NOTHING, listener: None });

/// Sets what's called, from the decoder's thread, when there's a new picture
/// to draw. Null for nothing: once this returns, the old one isn't called.
#[unsafe(no_mangle)]
pub extern "C" fn hawk_video_listen(listener: Option<extern "C" fn(*mut c_void)>, context: *mut c_void) {
    OUTPUT.lock().unwrap_or_else(PoisonError::into_inner).listener = listener.map(|listener| (listener, context));
}

/// The newest picture's pixels, good until the next call. False when there
/// has been none.
///
/// # Safety
/// The three pointers must be good to write to.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn hawk_video_pixels(data: *mut *const u8, width: *mut u32, height: *mut u32) -> bool {
    let mut output = OUTPUT.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(ready) = output.ready.take() {
        output.spare = std::mem::replace(&mut output.shown, ready);
    }
    if output.shown.data.is_empty() {
        return false;
    }
    // SAFETY: as above.
    unsafe {
        *data = output.shown.data.as_ptr();
        *width = output.shown.width;
        *height = output.shown.height;
    }
    true
}

fn show(pixels: Pixels) {
    let mut output = OUTPUT.lock().unwrap_or_else(PoisonError::into_inner);
    // One Flutter never came for: a newer one takes its place.
    if let Some(missed) = output.ready.replace(pixels) {
        output.spare = missed;
    }
    if let Some((listener, context)) = output.listener {
        listener(context);
    }
}

pub fn decode(pictures: &Pictures, progress: &Progress) {
    if let Err(error) = play(pictures, progress) {
        progress.failed(format!("{error:#}"));
    }
}

fn play(pictures: &Pictures, progress: &Progress) -> Result<()> {
    let ffmpeg = Ffmpeg::open()?;
    let mut decoder = Decoder::new(&ffmpeg)?;
    let mut needs_keyframe = true;
    for picture in pictures {
        if needs_keyframe && !picture.keyframe {
            continue;
        }
        progress.decoding(&picture);
        needs_keyframe = match decoder.decode(&picture, progress) {
            Ok(()) => false,
            Err(error) => {
                progress.failed(error);
                decoder = Decoder::new(&ffmpeg)?;
                true
            }
        };
    }
    Ok(())
}

/// Declares the functions once, for both their types and their names.
macro_rules! functions {
    ($($library:ident { $($name:ident($($argument:ty),*) $(-> $result:ty)?;)* })*) => {
        #[derive(Clone, Copy)]
        #[allow(non_snake_case, reason = "FFmpeg's own names")]
        struct Functions {
            $($($name: unsafe extern "C" fn($($argument),*) $(-> $result)?,)*)*
        }

        impl Functions {
            fn find(libraries: &Libraries) -> Result<Self> {
                // SAFETY: these are their types in FFmpeg's headers, and the
                // libraries outlive them (`Ffmpeg` holds both).
                unsafe {
                    Ok(Self {
                        $($($name: {
                            let name = concat!(stringify!($name), "\0");
                            let found: Symbol<unsafe extern "C" fn($($argument),*) $(-> $result)?> =
                                libraries.$library.get(name.as_bytes())?;
                            *found
                        },)*)*
                    })
                }
            }
        }
    };
}

functions! {
    codec {
        avcodec_find_decoder_by_name(*const c_char) -> *const c_void;
        avcodec_alloc_context3(*const c_void) -> *mut c_void;
        avcodec_free_context(*mut *mut c_void);
        avcodec_open2(*mut c_void, *const c_void, *mut *mut c_void) -> c_int;
        avcodec_send_packet(*mut c_void, *const Packet) -> c_int;
        avcodec_receive_frame(*mut c_void, *mut Frame) -> c_int;
        av_packet_alloc() -> *mut Packet;
        av_packet_free(*mut *mut Packet);
        av_new_packet(*mut Packet, c_int) -> c_int;
        av_packet_unref(*mut Packet);
    }
    util {
        av_frame_alloc() -> *mut Frame;
        av_frame_free(*mut *mut Frame);
        av_get_pix_fmt(*const c_char) -> c_int;
        av_opt_set(*mut c_void, *const c_char, *const c_char, c_int) -> c_int;
        av_strerror(c_int, *mut c_char, usize) -> c_int;
        av_log_set_level(c_int);
    }
    scale {
        sws_getContext(c_int, c_int, c_int, c_int, c_int, c_int, c_int, *mut c_void, *mut c_void, *const f64) -> *mut c_void;
        sws_freeContext(*mut c_void);
        sws_getCoefficients(c_int) -> *const c_int;
        sws_setColorspaceDetails(*mut c_void, *const c_int, c_int, *const c_int, c_int, c_int, c_int, c_int) -> c_int;
        sws_scale(*mut c_void, *const *const u8, *const c_int, c_int, c_int, *const *mut u8, *const c_int) -> c_int;
    }
}

struct Libraries {
    codec: Library,
    util: Library,
    scale: Library,
}

struct Ffmpeg {
    call: Functions,
    _libraries: Libraries,
}

impl Ffmpeg {
    fn open() -> Result<Self> {
        let libraries = VERSIONS.iter().find_map(|(codec, util, scale)| {
            // SAFETY: loading FFmpeg runs nothing that needs care.
            unsafe {
                Some(Libraries {
                    util: Library::new(format!("libavutil.so.{util}")).ok()?,
                    codec: Library::new(format!("libavcodec.so.{codec}")).ok()?,
                    scale: Library::new(format!("libswscale.so.{scale}")).ok()?,
                })
            }
        });
        let libraries = libraries.context("it needs FFmpeg: install your distribution's ffmpeg package")?;
        let call = Functions::find(&libraries)?;
        // SAFETY: a number for how much it writes: errors only.
        unsafe { (call.av_log_set_level)(16) };
        Ok(Self { call, _libraries: libraries })
    }

    fn check(&self, code: c_int) -> Result<()> {
        if code >= 0 {
            return Ok(());
        }
        let mut text = [0u8; 64]; // AV_ERROR_MAX_STRING_SIZE
        // SAFETY: it writes at most that much, and ends it with a zero.
        unsafe { (self.call.av_strerror)(code, text.as_mut_ptr().cast(), text.len()) };
        Err(anyhow!("{}", CStr::from_bytes_until_nul(&text).unwrap_or_default().to_string_lossy()))
    }
}

struct Decoder<'a> {
    ffmpeg: &'a Ffmpeg,
    context: *mut c_void,
    packet: *mut Packet,
    frame: *mut Frame,
    /// For pictures of one size and format.
    scaler: *mut c_void,
    source: (c_int, c_int, c_int),
}

impl<'a> Decoder<'a> {
    fn new(ffmpeg: &'a Ffmpeg) -> Result<Self> {
        let call = &ffmpeg.call;
        // SAFETY: each pointer comes from FFmpeg and is checked before it's
        // used; what's made so far is freed by `drop`.
        unsafe {
            let codec = (call.avcodec_find_decoder_by_name)(c"h264".as_ptr());
            if codec.is_null() {
                bail!("this system's FFmpeg has no H.264 decoder");
            }
            let decoder = Self {
                ffmpeg,
                context: (call.avcodec_alloc_context3)(codec),
                packet: (call.av_packet_alloc)(),
                frame: (call.av_frame_alloc)(),
                scaler: null_mut(),
                source: (0, 0, 0),
            };
            if decoder.context.is_null() || decoder.packet.is_null() || decoder.frame.is_null() {
                bail!("out of memory");
            }
            // Threads share one picture rather than each taking one, which
            // would hold pictures back.
            for (name, value) in [(c"flags", c"low_delay"), (c"thread_type", c"slice"), (c"threads", c"4")] {
                ffmpeg.check((call.av_opt_set)(decoder.context, name.as_ptr(), value.as_ptr(), 0))?;
            }
            ffmpeg.check((call.avcodec_open2)(decoder.context, codec, null_mut()))?;
            Ok(decoder)
        }
    }

    fn decode(&mut self, picture: &Picture, progress: &Progress) -> Result<()> {
        let (ffmpeg, call) = (self.ffmpeg, &self.ffmpeg.call);
        // SAFETY: the packet's data is as long as was asked for, and the
        // frame is only read after FFmpeg has filled it.
        unsafe {
            ffmpeg.check((call.av_new_packet)(self.packet, c_int::try_from(picture.data.len())?))?;
            (*self.packet).data.copy_from_nonoverlapping(picture.data.as_ptr(), picture.data.len());
            let sent = (call.avcodec_send_packet)(self.context, self.packet);
            (call.av_packet_unref)(self.packet);
            ffmpeg.check(sent)?;
            // Nothing is held back, so a picture comes out as it goes in.
            // Anything else that isn't one is told by the next one sent.
            while (call.avcodec_receive_frame)(self.context, self.frame) == 0 {
                let pixels = self.convert()?;
                progress.size(pixels.width, pixels.height);
                let delay = progress.decoded(picture.timestamp);
                show(pixels);
                progress.shown(delay);
            }
        }
        Ok(())
    }

    /// From the decoder's YUV to what Flutter draws.
    fn convert(&mut self) -> Result<Pixels> {
        let call = &self.ffmpeg.call;
        // SAFETY: `decode` just had it filled.
        let frame = unsafe { &*self.frame };
        let (width, height, format) = (frame.width, frame.height, frame.format);
        if self.source != (width, height, format) {
            // SAFETY: the old one isn't used again, and the new one is
            // checked. The tables are FFmpeg's own.
            unsafe {
                (call.sws_freeContext)(self.scaler);
                let rgba = (call.av_get_pix_fmt)(c"rgba".as_ptr());
                self.source = (0, 0, 0);
                self.scaler = (call.sws_getContext)(
                    width, height, format, width, height, rgba, FAST_BILINEAR, null_mut(), null_mut(), null(),
                );
                if self.scaler.is_null() {
                    bail!("it can't show pictures of this kind");
                }
                // The stream is studio-range BT.709, the screen full-range
                // RGB, as in agent/windows/capture/encoder.cpp.
                let table = (call.sws_getCoefficients)(BT709);
                (call.sws_setColorspaceDetails)(self.scaler, table, 0, table, 1, 0, UNCHANGED, UNCHANGED);
            }
            self.source = (width, height, format);
        }
        let mut pixels = std::mem::take(&mut OUTPUT.lock().unwrap_or_else(PoisonError::into_inner).spare);
        (pixels.width, pixels.height) = (u32::try_from(width)?, u32::try_from(height)?);
        let row = usize::try_from(width)? * 4;
        pixels.data.resize(row * usize::try_from(height)?, 0);
        let rows = [pixels.data.as_mut_ptr(), null_mut(), null_mut(), null_mut()];
        let strides = [c_int::try_from(row)?, 0, 0, 0];
        // SAFETY: the target is as large as the scaler was told, and the
        // source is the frame's own.
        let done = unsafe {
            let source = frame.data.as_ptr().cast::<*const u8>();
            (call.sws_scale)(self.scaler, source, frame.line_size.as_ptr(), 0, height, rows.as_ptr(), strides.as_ptr())
        };
        self.ffmpeg.check(done)?;
        Ok(pixels)
    }
}

impl Drop for Decoder<'_> {
    fn drop(&mut self) {
        let call = &self.ffmpeg.call;
        // SAFETY: all of them take what's null, and nothing is used again.
        unsafe {
            (call.sws_freeContext)(self.scaler);
            (call.av_frame_free)(&raw mut self.frame);
            (call.av_packet_free)(&raw mut self.packet);
            (call.avcodec_free_context)(&raw mut self.context);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    /// The colours along the bottom, where the test picture has bars, from
    /// the last picture: half a second in, nothing that moves is there.
    ///
    ///   ffmpeg -f lavfi -i testsrc2=size=1920x1080:rate=60 -t 0.5 -c:v libx264 -profile:v main \
    ///     -pix_fmt yuv420p -tune zerolatency -colorspace bt709 -vf scale=out_color_matrix=bt709 \
    ///     -x264-params aud=1 bars.h264
    #[test]
    #[ignore = "needs FFmpeg, and a video in HAWK_TEST_VIDEO"]
    fn decodes_every_picture_in_the_right_colours() {
        let file = std::fs::read(std::env::var_os("HAWK_TEST_VIDEO").unwrap()).unwrap();
        let mut starts: Vec<_> = (0..file.len() - 4).filter(|at| file[*at..].starts_with(&[0, 0, 0, 1, 9])).collect();
        starts.push(file.len());
        let (sender, pictures) = std::sync::mpsc::channel();
        for (index, ends) in starts.windows(2).enumerate() {
            let data = file[ends[0]..ends[1]].to_vec();
            let timestamp = i64::try_from(index).unwrap() * 16_667;
            sender.send(Picture { keyframe: index == 0, timestamp, data, received: Instant::now() }).unwrap();
        }
        drop(sender);
        let progress = Progress::default();
        let start = Instant::now();
        decode(&pictures, &progress);
        let (failure, shown) = progress.with(|counts| (counts.failure.take(), counts.shown));
        assert_eq!(failure, None);
        println!("{shown} pictures, {:.2} ms each", start.elapsed().as_secs_f64() * 1000.0 / f64::from(shown));
        assert_eq!(shown as usize, starts.len() - 1);

        let (mut data, mut width, mut height) = (null(), 0, 0);
        // SAFETY: three places to write to, and nothing else asks meanwhile.
        let pixels = unsafe {
            assert!(hawk_video_pixels(&raw mut data, &raw mut width, &raw mut height));
            std::slice::from_raw_parts(data, (width * height * 4) as usize)
        };
        let bars = [[255, 0, 0], [0, 255, 0], [255, 255, 0], [0, 0, 255], [255, 0, 255], [0, 255, 255]];
        for (column, bar) in bars.iter().enumerate() {
            let at = ((height * 19 / 20 * width) as usize + width as usize * (column * 2 + 1) / 12) * 4;
            let seen = &pixels[at..at + 3];
            assert!(seen.iter().zip(bar).all(|(seen, bar)| seen.abs_diff(*bar) < 12), "{seen:?} isn't {bar:?}");
        }
    }
}
