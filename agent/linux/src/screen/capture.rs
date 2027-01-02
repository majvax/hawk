//! Takes pictures of a screen and has them encoded, for as long as someone
//! watches.

use std::fs::File;
use std::os::fd::AsFd;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use tokio::sync::mpsc::Sender;
use wayland_client::protocol::{wl_buffer, wl_output, wl_shm};
use wayland_protocols_wlr::screencopy::v1::client::{zwlr_screencopy_frame_v1, zwlr_screencopy_manager_v1};

use super::ffmpeg::{Encoder, Rate, Source};
use super::wayland::{Desktop, PATIENCE, Taking, memory};
use super::{Display, Event, Order};

/// Between two pictures of a screen where nothing moves: the later ones are
/// sharper, and they show that the stream is alive.
const STILL: Duration = Duration::from_millis(100);
/// A new bitrate takes a new encoder and so a keyframe: not for every little
/// step of Auto's.
const RATE_SETTLES: Duration = Duration::from_secs(2);
const RETRY: Duration = Duration::from_millis(250);

/// FFmpeg's name for what the desktop draws in.
fn format_name(format: wl_shm::Format) -> Option<&'static str> {
    Some(match format {
        wl_shm::Format::Xrgb8888 | wl_shm::Format::Argb8888 => "bgr0",
        wl_shm::Format::Xbgr8888 | wl_shm::Format::Abgr8888 => "rgb0",
        wl_shm::Format::Rgbx8888 | wl_shm::Format::Rgba8888 => "0bgr",
        wl_shm::Format::Bgrx8888 | wl_shm::Format::Bgra8888 => "0rgb",
        wl_shm::Format::Xrgb2101010 | wl_shm::Format::Argb2101010 => "x2rgb10le",
        wl_shm::Format::Xbgr2101010 | wl_shm::Format::Abgr2101010 => "x2bgr10le",
        _ => return None,
    })
}

struct Buffer {
    file: File,
    buffer: wl_buffer::WlBuffer,
}

impl Drop for Buffer {
    fn drop(&mut self) {
        self.buffer.destroy();
    }
}

pub struct Capture {
    desktop: Desktop,
    manager: zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1,
    memory: wl_shm::WlShm,
    events: Sender<Event>,
    /// The display chosen; it may not be there.
    chosen: Option<String>,
    /// Never show, or name, any other than the primary one.
    only_primary: bool,
    /// What was last said of the displays.
    told: Option<(Vec<Display>, String)>,
    rate: Rate,
    encoder: Option<Encoder>,
    /// Two, so that one holds the last picture while the next is taken.
    buffers: Option<[Buffer; 2]>,
    layout: Option<(wl_shm::Format, u32, u32, u32)>,
    newest: usize,
    start: Instant,
    sent: Instant,
}

impl Capture {
    /// `start` is what the pictures' times count from.
    pub fn new(
        chosen: Option<String>,
        only_primary: bool,
        rate: Rate,
        start: Instant,
        events: Sender<Event>,
    ) -> Result<Self, String> {
        let desktop = Desktop::open()?;
        let (manager, memory) = (desktop.bind()?, desktop.bind()?);
        Ok(Self {
            desktop,
            manager,
            memory,
            events,
            chosen,
            only_primary,
            told: None,
            rate,
            encoder: None,
            buffers: None,
            layout: None,
            newest: 0,
            start,
            sent: Instant::now(),
        })
    }

    /// Until the orders end, or the desktop does.
    pub fn run(mut self, orders: &Receiver<Order>) -> Result<(), String> {
        // Of which screen the last picture was.
        let mut shown = None;
        let mut next = Instant::now();
        loop {
            if !self.follow(orders) {
                return Ok(());
            }
            let Some(output) = self.choose()? else {
                self.desktop.listen(Instant::now() + PATIENCE)?;
                continue;
            };
            while Instant::now() < next {
                self.desktop.listen(next)?;
            }
            next = Instant::now() + Duration::from_secs(1) / self.rate.fps;
            // The first of a screen is taken as it is; those after it once
            // something changed.
            let first = self.encoder.is_none() || shown.as_ref() != Some(&output);
            match self.take(&output, first, orders)? {
                Took::Picture => shown = Some(output),
                // Being turned off, or unplugged.
                Took::Nothing => next = Instant::now() + RETRY,
                Took::Stop => return Ok(()),
            }
        }
    }

    /// Does as told; false to stop.
    fn follow(&mut self, orders: &Receiver<Order>) -> bool {
        use std::sync::mpsc::TryRecvError;
        loop {
            match orders.try_recv() {
                Ok(Order::Display(name)) => self.chosen = Some(name),
                Ok(Order::OnlyPrimary(only)) => self.only_primary = only,
                Ok(Order::Rate(rate)) => self.rate = rate,
                // A new encoder starts with one.
                Ok(Order::Keyframe) => self.encoder = None,
                Err(TryRecvError::Empty) => return true,
                Err(TryRecvError::Disconnected) => return false,
            }
        }
    }

    /// The screen to show, telling who watches if that's news.
    fn choose(&mut self) -> Result<Option<wl_output::WlOutput>, String> {
        let outputs = &self.desktop.state.outputs;
        let mut ready: Vec<_> = outputs.iter().collect();
        ready.sort_by_key(|output| (output.position != (0, 0), output.position));
        if self.only_primary {
            ready.truncate(1);
        }
        // One just plugged in says its size a moment later.
        ready.retain(|output| output.size.0 > 0 && output.size.1 > 0);
        let named = |name: &String| ready.iter().find(|output| output.name == *name);
        // One that isn't there changes nothing: unplugged, or all of them at
        // once, which only Windows machines show.
        let shown = self.told.as_ref().and_then(|(_, shown)| named(shown));
        let Some(output) = self.chosen.as_ref().and_then(named).or(shown).or(ready.first()) else { return Ok(None) };
        let displays = ready
            .iter()
            .enumerate()
            .map(|(index, output)| Display {
                id: output.name.clone(),
                x: output.position.0,
                y: output.position.1,
                width: output.size.0,
                height: output.size.1,
                primary: index == 0,
            })
            .collect();
        let news = (displays, output.name.clone());
        let output = output.proxy.clone();
        if self.told.as_ref() != Some(&news) {
            self.told = Some(news.clone());
            self.say(Event::Displays(news.0, news.1))?;
        }
        Ok(Some(output))
    }

    fn say(&self, event: Event) -> Result<(), String> {
        // Nobody listens once it's told to stop, which it then sees.
        let _ = self.events.blocking_send(event);
        Ok(())
    }

    /// Takes a picture and has it encoded.
    fn take(&mut self, output: &wl_output::WlOutput, first: bool, orders: &Receiver<Order>) -> Result<Took, String> {
        self.desktop.state.taking = Taking::default();
        let handle = self.desktop.queue.handle();
        // With the pointer in it.
        let frame = Frame(self.manager.capture_output(1, output, &handle, ()));
        while !self.desktop.state.taking.offered && self.desktop.state.taking.done.is_none() {
            self.desktop.listen(Instant::now() + PATIENCE)?;
            if !self.follow(orders) {
                return Ok(Took::Stop);
            }
        }
        let Some(layout) = self.desktop.state.taking.buffer.filter(|_| self.desktop.state.taking.done.is_none()) else {
            return Ok(Took::Nothing);
        };
        if self.layout != Some(layout) || self.buffers.is_none() {
            self.buffers = Some([self.buffer(layout)?, self.buffer(layout)?]);
            self.layout = Some(layout);
            self.encoder = None;
        }
        let into = 1 - self.newest;
        if let Some(buffers) = &self.buffers {
            let buffer = &buffers[into].buffer;
            if first { frame.0.copy(buffer) } else { frame.0.copy_with_damage(buffer) }
        }
        let done = loop {
            if let Some(done) = self.desktop.state.taking.done {
                break done;
            }
            // What was last shown stays good meanwhile, unless it was
            // another screen's.
            if !first && self.sent.elapsed() >= STILL {
                self.encode(output, layout)?;
            }
            let until = if first { Instant::now() + PATIENCE } else { self.sent + STILL };
            self.desktop.listen(until)?;
            if !self.follow(orders) {
                return Ok(Took::Stop);
            }
            // Another screen was chosen, or this one went.
            if self.choose()?.as_ref() != Some(output) {
                return Ok(Took::Nothing);
            }
        };
        if !done {
            return Ok(Took::Nothing);
        }
        self.newest = into;
        self.encode(output, layout)?;
        Ok(Took::Picture)
    }

    fn buffer(&self, (format, width, height, stride): (wl_shm::Format, u32, u32, u32)) -> Result<Buffer, String> {
        if format_name(format).is_none() || stride % 4 != 0 || stride / 4 < width {
            return Err(format!("the desktop draws in {format:?}, which isn't supported yet"));
        }
        let small = |number: u32| i32::try_from(number).map_err(|_| "the screen is too large".to_owned());
        let length = stride.checked_mul(height).ok_or("the screen is too large")?;
        let file = memory(c"hawk-screen", length.into())?;
        let handle = self.desktop.queue.handle();
        let pool = self.memory.create_pool(file.as_fd(), small(length)?, &handle, ());
        let buffer = pool.create_buffer(0, small(width)?, small(height)?, small(stride)?, format, &handle, ());
        pool.destroy();
        Ok(Buffer { file, buffer })
    }

    /// Hands the newest picture to an encoder that suits it.
    fn encode(
        &mut self,
        output: &wl_output::WlOutput,
        (format, width, height, stride): (wl_shm::Format, u32, u32, u32),
    ) -> Result<(), String> {
        let turn = self.desktop.state.outputs.iter().find(|one| one.proxy == *output).map(|one| one.turn);
        let source = Source {
            format: format_name(format).unwrap_or("bgr0"),
            width,
            height,
            stride,
            upside_down: self.desktop.state.taking.upside_down,
            turn: turn.unwrap_or_default(),
        };
        let rate = self.rate;
        let good = self.encoder.as_ref().is_some_and(|encoder| {
            let near = encoder.rate.bitrate.abs_diff(rate.bitrate) < encoder.rate.bitrate / 5;
            let settled = near || encoder.started.elapsed() < RATE_SETTLES;
            encoder.source == source && encoder.rate.fps == rate.fps && (settled || encoder.rate.bitrate == rate.bitrate)
        });
        if !good {
            self.encoder = None;
            let events = self.events.clone();
            let encoder = Encoder::start(source, rate, move |picture, time| {
                events.blocking_send(Event::Picture { keyframe: picture.keyframe, time, data: picture.data }).is_ok()
            });
            self.encoder = Some(encoder.map_err(|error| format!("couldn't start ffmpeg: {error}"))?);
            self.say(Event::Rate(rate))?;
        }
        let time = i64::try_from(self.start.elapsed().as_micros()).unwrap_or(i64::MAX);
        if let (Some(encoder), Some(buffers)) = (&mut self.encoder, &self.buffers)
            && let Err(error) = encoder.encode(&buffers[self.newest].file, time)
        {
            self.encoder = None;
            return Err(format!("ffmpeg stopped: {error}"));
        }
        self.sent = Instant::now();
        Ok(())
    }
}

enum Took {
    Picture,
    Nothing,
    Stop,
}

/// Lets go of it however taking the picture went.
struct Frame(zwlr_screencopy_frame_v1::ZwlrScreencopyFrameV1);

impl Drop for Frame {
    fn drop(&mut self) {
        self.0.destroy();
    }
}
