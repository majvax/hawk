//! Encodes pictures with the system's `ffmpeg` program: this one is static,
//! so it can't load FFmpeg's libraries, and the program works the same in
//! every distribution.

use std::fs::File;
use std::io;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::OnceLock;
use std::sync::mpsc::{Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use rustix::fs::sendfile;
use serde::{Deserialize, Serialize};

use super::flv;

/// The largest side hardware decoders take, as in
/// agent/windows/capture/encoder.cpp.
const MAX_SIDE: u32 = 4096;
/// A viewer who fell behind waits for the next one.
const KEYFRAME_SECONDS: u32 = 4;
const TEST_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Eq)]
enum Codec {
    Nvenc,
    Vaapi(PathBuf),
    X264,
    OpenH264,
}

/// How pictures come.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    /// FFmpeg's name for it, of 4 bytes a pixel.
    pub format: &'static str,
    pub width: u32,
    pub height: u32,
    /// Bytes from one row to the next.
    pub stride: u32,
    pub upside_down: bool,
    pub turn: Turn,
}

/// What puts a turned screen's picture upright again: a mirroring first,
/// then quarter turns clockwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Turn {
    pub mirrored: bool,
    pub quarters: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rate {
    pub bitrate: u32,
    pub fps: u32,
}

impl Source {
    /// What it's streamed at: upright, no larger than `MAX_SIDE`, and even.
    fn stream_size(&self) -> (u32, u32) {
        let (width, height) =
            if self.turn.quarters % 2 == 1 { (self.height, self.width) } else { (self.width, self.height) };
        let longest = width.max(height).max(1);
        let fit = |side: u32| {
            let side = if longest > MAX_SIDE { u64::from(side) * u64::from(MAX_SIDE) / u64::from(longest) } else { side.into() };
            u32::try_from(side).unwrap_or(MAX_SIDE).max(2) & !1
        };
        (fit(width), fit(height))
    }

    /// What's done to it before it's encoded.
    fn filters(&self, codec: &Codec) -> String {
        let mut filters = Vec::new();
        if self.stride != self.width * 4 {
            filters.push(format!("crop={}:{}:0:0", self.width, self.height));
        }
        if self.upside_down {
            filters.push("vflip".to_owned());
        }
        if self.turn.mirrored {
            filters.push("hflip".to_owned());
        }
        match self.turn.quarters % 4 {
            1 => filters.push("transpose=clock".to_owned()),
            2 => filters.extend(["hflip".to_owned(), "vflip".to_owned()]),
            3 => filters.push("transpose=cclock".to_owned()),
            _ => {}
        }
        let (width, height) = self.stream_size();
        // Studio-range BT.709, which every viewer takes it for.
        let colours = "out_color_matrix=bt709:out_range=tv";
        filters.push(match codec {
            // The conversion is the graphics card's too.
            Codec::Vaapi(_) => format!("format=bgr0,hwupload,scale_vaapi=w={width}:h={height}:format=nv12:{colours}"),
            Codec::Nvenc => format!("scale={width}:{height}:{colours},format=nv12"),
            Codec::X264 | Codec::OpenH264 => format!("scale={width}:{height}:{colours},format=yuv420p"),
        });
        filters.join(",")
    }
}

fn ffmpeg() -> Command {
    let mut command = Command::new("ffmpeg");
    command.args(["-hide_banner", "-loglevel", "error"]);
    command
}

impl Codec {
    fn device(&self, command: &mut Command) {
        if let Self::Vaapi(device) = self {
            command.arg("-vaapi_device").arg(device);
        }
    }

    fn encode(&self, command: &mut Command, rate: Rate) {
        command.args(match self {
            Self::Nvenc => ["-c:v", "h264_nvenc", "-preset", "p3", "-tune", "ull", "-rc", "cbr", "-delay", "0"].as_slice(),
            Self::Vaapi(_) => &["-c:v", "h264_vaapi", "-async_depth", "1"],
            Self::X264 => &["-c:v", "libx264", "-preset", "veryfast", "-tune", "zerolatency"],
            Self::OpenH264 => &["-c:v", "libopenh264"],
        });
        if *self != Self::OpenH264 {
            command.args(["-profile:v", "main", "-bf", "0"]);
        }
        let bitrate = rate.bitrate.to_string();
        // A quarter of a second's worth: one large picture is never late by
        // much more.
        command.args(["-b:v", &bitrate, "-maxrate", &bitrate, "-bufsize", &(rate.bitrate / 4).to_string()]);
        command.args(["-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709", "-color_range", "tv"]);
    }

    /// Whether it encodes a picture here.
    fn works(&self) -> bool {
        let source =
            Source { format: "bgr0", width: 640, height: 360, stride: 2560, upside_down: false, turn: Turn::default() };
        let mut command = ffmpeg();
        self.device(&mut command);
        command.args(["-f", "lavfi", "-i", "color=size=640x360:rate=30", "-frames:v", "2", "-vf", &source.filters(self)]);
        self.encode(&mut command, Rate { bitrate: 1_000_000, fps: 30 });
        command.args(["-f", "null", "-"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        let Ok(mut child) = command.spawn() else { return false };
        let start = Instant::now();
        while start.elapsed() < TEST_TIMEOUT {
            match child.try_wait() {
                Ok(Some(status)) => return status.success(),
                Ok(None) => thread::sleep(Duration::from_millis(10)),
                Err(_) => break,
            }
        }
        let _ = child.kill();
        let _ = child.wait();
        false
    }

    /// The first that works here: the graphics card's, or else the
    /// processor's.
    fn find() -> Option<Self> {
        let mut cards: Vec<_> = std::fs::read_dir("/dev/dri")
            .into_iter()
            .flatten()
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|path| path.file_name().is_some_and(|name| name.to_string_lossy().starts_with("renderD")))
            .collect();
        cards.sort();
        [Self::Nvenc]
            .into_iter()
            .chain(cards.into_iter().map(Self::Vaapi))
            .chain([Self::X264, Self::OpenH264])
            .find(Self::works)
    }
}

/// What this computer encodes with, tried out the first time it's asked.
fn codec() -> Option<&'static Codec> {
    static FOUND: OnceLock<Option<Codec>> = OnceLock::new();
    FOUND
        .get_or_init(|| {
            let found = Codec::find();
            match &found {
                Some(codec) => tracing::info!("the screen is encoded with {codec:?}"),
                None => tracing::warn!("no screen: it needs ffmpeg 5.1 or later, with an H.264 encoder"),
            }
            found
        })
        .as_ref()
}

pub fn is_there() -> bool {
    codec().is_some()
}

/// A running `ffmpeg`.
pub struct Encoder {
    child: Child,
    input: ChildStdin,
    /// When each picture that went in was taken, for when it comes out.
    taken: Sender<i64>,
    pub source: Source,
    pub rate: Rate,
    pub started: Instant,
}

impl Encoder {
    /// `on_picture` is called on a thread of its own with each picture and
    /// when it was taken, and says whether to go on.
    pub fn start(
        source: Source,
        rate: Rate,
        mut on_picture: impl FnMut(flv::Picture, i64) -> bool + Send + 'static,
    ) -> io::Result<Self> {
        let codec = codec().ok_or_else(|| io::Error::other("there's no encoder"))?;
        let mut command = ffmpeg();
        codec.device(&mut command);
        // Not `-fflags nobuffer`: it throws the first picture away.
        command.args(["-probesize", "32", "-analyzeduration", "0", "-use_wallclock_as_timestamps", "1"]);
        command.args(["-f", "rawvideo", "-pixel_format", source.format, "-framerate", &rate.fps.to_string()]);
        command.args(["-video_size", &format!("{}x{}", source.stride / 4, source.height), "-i", "pipe:0"]);
        command.args(["-fps_mode", "passthrough", "-enc_time_base", "1:1000", "-vf", &source.filters(codec)]);
        codec.encode(&mut command, rate);
        command.args(["-g", &(rate.fps * KEYFRAME_SECONDS).to_string()]);
        // By the clock too: a still screen has fewer pictures a second.
        command.args(["-force_key_frames", &format!("expr:gte(t,n_forced*{KEYFRAME_SECONDS})")]);
        command.args(["-flush_packets", "1", "-flvflags", "no_duration_filesize", "-f", "flv", "pipe:1"]);
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
        let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(io::Error::other("ffmpeg has no pipes"));
        };
        // Fewer, longer writes; the usual size does as well.
        let _ = rustix::pipe::fcntl_setpipe_size(&input, 1 << 20);
        let (taken, times) = channel();
        thread::spawn(move || {
            let mut pictures = match flv::Reader::new(io::BufReader::new(output)) {
                Ok(pictures) => pictures,
                Err(error) => return tracing::debug!("the encoder said nothing: {error}"),
            };
            while let Ok(picture) = pictures.next() {
                let Ok(time) = times.recv() else { return };
                if !on_picture(picture, time) {
                    // It's about to be ended, and would only complain that
                    // nobody listens.
                    while pictures.next().is_ok() {}
                    return;
                }
            }
        });
        Ok(Self { child, input, taken, source, rate, started: Instant::now() })
    }

    /// Encodes the picture in `file`. Once this returns the file is the
    /// encoder's no more than the last pipeful of it, which is gone when the
    /// next picture has been written.
    pub fn encode(&mut self, file: &File, time: i64) -> io::Result<()> {
        let _ = self.taken.send(time);
        let length = u64::from(self.source.stride) * u64::from(self.source.height);
        let mut offset = 0;
        while offset < length {
            let left = usize::try_from(length - offset).unwrap_or(usize::MAX);
            match sendfile(&self.input, file, Some(&mut offset), left) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(_) | Err(rustix::io::Errno::INTR) => {}
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::sync::mpsc;

    use super::*;

    fn screen(width: u32, height: u32) -> Source {
        Source { format: "bgr0", width, height, stride: width * 4, upside_down: false, turn: Turn::default() }
    }

    #[test]
    fn a_stream_fits_every_decoder() {
        assert_eq!(screen(1920, 1080).stream_size(), (1920, 1080));
        assert_eq!(screen(1367, 769).stream_size(), (1366, 768));
        assert_eq!(screen(5120, 1440).stream_size(), (4096, 1152));
        let turned = Source { turn: Turn { mirrored: false, quarters: 1 }, ..screen(2560, 1440) };
        assert_eq!(turned.stream_size(), (1440, 2560));
        assert!(turned.filters(&Codec::X264).starts_with("transpose=clock,scale=1440:2560:"));
        let padded = Source { stride: 1366 * 4 + 8, ..screen(1366, 768) };
        assert!(padded.filters(&Codec::X264).starts_with("crop=1366:768:0:0,scale="));
    }

    /// A still screen's first picture may be its only one.
    #[test]
    #[ignore = "needs ffmpeg"]
    fn every_picture_comes_out_without_waiting_for_the_next() {
        let (sender, pictures) = mpsc::channel();
        let rate = Rate { bitrate: 4_000_000, fps: 60 };
        let mut encoder =
            Encoder::start(screen(1280, 720), rate, move |picture, time| sender.send((picture, time)).is_ok()).unwrap();
        let path = std::env::temp_dir().join(format!("hawk-agent-picture-{}", std::process::id()));
        let mut file = File::options().create_new(true).read(true).write(true).open(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        file.write_all(&vec![90; 1280 * 720 * 4]).unwrap();
        for time in [5, 70, 900] {
            encoder.encode(&file, time).unwrap();
            let (picture, came) = pictures.recv_timeout(Duration::from_secs(5)).expect("a picture");
            assert_eq!((came, picture.keyframe), (time, time == 5));
            assert!(picture.data.starts_with(&[0, 0, 0, 1]));
        }
    }
}
