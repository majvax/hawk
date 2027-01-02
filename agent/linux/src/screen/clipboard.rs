//! The desktop's clipboard: text, and pictures as PNG.
//!
//! On Wayland it's a promise. Whoever copied something is asked for it at every
//! paste, and it's gone once they are. So what a viewer pasted is kept here
//! until something else is copied, even after everyone stopped watching.

use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use rustix::event::{EventfdFlags, PollFd, PollFlags, Timespec, eventfd, poll};
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, oneshot};
use wayland_client::protocol::wl_seat;
use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop, event_created_child};
use wayland_protocols_wlr::data_control::v1::client::{
    zwlr_data_control_device_v1 as device, zwlr_data_control_manager_v1 as manager, zwlr_data_control_offer_v1 as offer,
    zwlr_data_control_source_v1 as source,
};

use super::Event;
use super::wayland::{Desktop, State};

/// As on Windows (agent/windows/common/clipboard_pipe.hpp).
pub const MOST_TEXT: usize = 256 * 1024;
pub const MOST_PICTURE: usize = 8 << 20;
const LONGEST_SIDE: u32 = 16384;
const MOST_PIXELS: u64 = 7680 * 4320;

/// What text is asked for as, the best first, and offered as.
const TEXT: [&str; 5] = ["text/plain;charset=utf-8", "text/plain;charset=UTF-8", "UTF8_STRING", "text/plain", "STRING"];
const PICTURE: &str = "image/png";

/// Some programs copy twice in a row: once is enough to hear of.
const SETTLE: Duration = Duration::from_millis(150);
/// For the program that copied it to hand it over. The viewers wait for 5 s.
const PATIENCE: Duration = Duration::from_secs(4);

/// What's on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Clip {
    /// Or nothing that can be sent.
    Empty,
    Text(String),
    /// PNG.
    Picture(Arc<[u8]>),
    /// A picture that is.
    TooLarge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rules {
    /// Every copy is told, without being asked.
    pub sync: bool,
    pub pictures: bool,
}

impl Clip {
    /// As it goes between the agent and its helper.
    pub fn frame(&self) -> Vec<u8> {
        let (kind, data) = match self {
            Self::Empty => (0, [].as_slice()),
            Self::Text(text) => (1, text.as_bytes()),
            Self::Picture(png) => (2, &png[..]),
            Self::TooLarge => (3, [].as_slice()),
        };
        [&[kind], data].concat()
    }

    pub fn read(frame: &[u8]) -> Option<Self> {
        match frame.split_first()? {
            (0, _) => Some(Self::Empty),
            (1, text) => String::from_utf8(text.to_vec()).ok().map(Self::Text),
            (2, png) => Some(Self::Picture(png.into())),
            (3, _) => Some(Self::TooLarge),
            _ => None,
        }
    }
}

/// What a PNG's header says of its width and height.
pub fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    let (head, _) = png.split_first_chunk::<24>()?;
    let side = |at: usize| u32::from_be_bytes(head[at..at + 4].try_into().expect("4 bytes"));
    head.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR").then(|| (side(16), side(20)))
}

/// Whether a picture of this size may go either way.
pub fn fits((width, height): (u32, u32)) -> bool {
    let side = 1..=LONGEST_SIDE;
    side.contains(&width) && side.contains(&height) && u64::from(width) * u64::from(height) <= MOST_PIXELS
}

/// The start of a text, cut between characters.
pub fn start_of(text: &str, most: usize) -> &str {
    let end = (0..=most.min(text.len())).rev().find(|end| text.is_char_boundary(*end)).unwrap_or(0);
    &text[..end]
}

// --- What the desktop says ---

/// What was put there, until it's replaced.
struct Ours {
    source: source::ZwlrDataControlSourceV1,
    data: Arc<[u8]>,
}

#[derive(Default)]
pub struct Seen {
    /// Each with what it can be had as.
    offers: Vec<(offer::ZwlrDataControlOfferV1, Vec<String>)>,
    current: Option<offer::ZwlrDataControlOfferV1>,
    /// When something was last copied that nobody has looked at.
    changed: Option<Instant>,
    ours: Option<Ours>,
}

impl Dispatch<device::ZwlrDataControlDeviceV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &device::ZwlrDataControlDeviceV1,
        event: device::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let seen = &mut state.clipboard;
        match event {
            device::Event::DataOffer { id } => seen.offers.push((id, Vec::new())),
            device::Event::Selection { id } => {
                seen.offers.retain(|(offer, _)| {
                    let stays = id.as_ref() == Some(offer);
                    if !stays {
                        offer.destroy();
                    }
                    stays
                });
                seen.current = id;
                seen.changed = Some(Instant::now());
            }
            _ => {}
        }
    }

    event_created_child!(State, device::ZwlrDataControlDeviceV1, [
        device::EVT_DATA_OFFER_OPCODE => (offer::ZwlrDataControlOfferV1, ()),
    ]);
}

impl Dispatch<offer::ZwlrDataControlOfferV1, ()> for State {
    fn event(
        state: &mut Self,
        of: &offer::ZwlrDataControlOfferV1,
        event: offer::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let offer::Event::Offer { mime_type } = event
            && let Some((_, kinds)) = state.clipboard.offers.iter_mut().find(|(offer, _)| offer == of)
        {
            kinds.push(mime_type);
        }
    }
}

impl Dispatch<source::ZwlrDataControlSourceV1, ()> for State {
    fn event(
        state: &mut Self,
        of: &source::ZwlrDataControlSourceV1,
        event: source::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let ours = &mut state.clipboard.ours;
        match event {
            source::Event::Send { fd, .. } => {
                if let Some(ours) = ours.as_ref().filter(|ours| ours.source == *of) {
                    hand_over(fd, Arc::clone(&ours.data));
                }
            }
            source::Event::Cancelled => {
                ours.take_if(|ours| ours.source == *of);
                of.destroy();
            }
            _ => {}
        }
    }
}

delegate_noop!(State: manager::ZwlrDataControlManagerV1);

/// To a program that pastes it, at whatever pace it reads.
fn hand_over(to: OwnedFd, data: Arc<[u8]>) {
    thread::spawn(move || {
        // It may have been made not to wait, by the other end.
        if let Ok(flags) = rustix::fs::fcntl_getfl(&to) {
            let _ = rustix::fs::fcntl_setfl(&to, flags - rustix::fs::OFlags::NONBLOCK);
        }
        let _ = File::from(to).write_all(&data);
    });
}

// --- The thread that has it ---

enum Order {
    /// Dropping the sender says that it's done.
    Put(Clip, oneshot::Sender<()>),
    Read,
    End,
}

/// The clipboard while someone watches.
pub struct Clipboard {
    orders: Sender<Order>,
    wake: Arc<OwnedFd>,
}

impl Clipboard {
    /// What's copied, and asked for, is told to `events`.
    pub fn start(rules: Rules, events: mpsc::Sender<Event>) -> Result<Self, String> {
        let wake = eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK).map_err(|error| error.to_string())?;
        let (wake, (orders, ordered)) = (Arc::new(wake), channel());
        let woken = Arc::clone(&wake);
        thread::spawn(move || {
            let keeper = Keeper::new(rules, events.clone(), woken);
            if let Err(why) = keeper.and_then(|keeper| keeper.run(&ordered)) {
                tracing::warn!("the clipboard can't be used: {why}");
            }
            // Whoever asks still gets an answer.
            for order in ordered {
                match order {
                    Order::Read if events.blocking_send(Event::Copied { pushed: false, clip: Clip::Empty }).is_ok() => {}
                    Order::Put(..) => {}
                    _ => return,
                }
            }
        });
        Ok(Self { orders, wake })
    }

    fn order(&self, order: Order) {
        let _ = self.orders.send(order);
        let _ = rustix::io::write(&self.wake, &1u64.to_ne_bytes());
    }

    /// Done once it's there to be pasted.
    pub async fn put(&self, clip: Clip) {
        let (done, is_done) = oneshot::channel();
        self.order(Order::Put(clip, done));
        let _ = tokio::time::timeout(Duration::from_secs(1), is_done).await;
    }

    /// Answered with [`Event::Copied`].
    pub fn read(&self) {
        self.order(Order::Read);
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        self.order(Order::End);
    }
}

struct Keeper {
    desktop: Desktop,
    manager: manager::ZwlrDataControlManagerV1,
    device: device::ZwlrDataControlDeviceV1,
    rules: Rules,
    events: mpsc::Sender<Event>,
    wake: Arc<OwnedFd>,
    /// What was last put there. A clipboard manager may copy it again, which
    /// is no news.
    put: Option<Clip>,
}

impl Keeper {
    fn new(rules: Rules, events: mpsc::Sender<Event>, wake: Arc<OwnedFd>) -> Result<Self, String> {
        let mut desktop = Desktop::open()?;
        let handle = desktop.queue.handle();
        let seat: wl_seat::WlSeat = desktop.bind()?;
        // The first version leaves out what's only selected.
        let manager: manager::ZwlrDataControlManagerV1 =
            desktop.globals.bind(&handle, 1..=1, ()).map_err(|error| format!("the desktop: {error}"))?;
        let device = manager.get_data_device(&seat, &handle, ());
        // It says what was copied before, which isn't news.
        desktop.settle()?;
        desktop.state.clipboard.changed = None;
        Ok(Self { desktop, manager, device, rules, events, wake, put: None })
    }

    /// Until it's told to end, and what it put there was replaced.
    fn run(mut self, orders: &Receiver<Order>) -> Result<(), String> {
        let mut over = false;
        loop {
            while let Ok(order) = orders.try_recv() {
                match order {
                    Order::Put(clip, _done) => self.put(clip)?,
                    Order::Read => {
                        self.desktop.settle()?;
                        let clip = self.read();
                        self.tell(false, clip);
                    }
                    Order::End => over = true,
                }
            }
            let seen = &mut self.desktop.state.clipboard;
            if over && seen.ours.is_none() {
                return Ok(());
            }
            let settled = seen.changed.map(|when| when + SETTLE);
            if settled.is_some_and(|when| when <= Instant::now()) {
                seen.changed = None;
                if self.rules.sync && !over && seen.ours.is_none() {
                    let clip = self.read();
                    if clip != Clip::Empty && self.put.as_ref() != Some(&clip) {
                        self.put = None;
                        self.tell(true, clip);
                    }
                }
                continue;
            }
            let deadline = settled.unwrap_or_else(|| Instant::now() + Duration::from_secs(60));
            self.desktop.listen_too(deadline, Some(self.wake.as_fd()))?;
            let _ = rustix::io::read(&self.wake, &mut [0; 8]);
        }
    }

    fn tell(&self, pushed: bool, clip: Clip) {
        let _ = self.events.blocking_send(Event::Copied { pushed, clip });
    }

    fn put(&mut self, clip: Clip) -> Result<(), String> {
        let (data, kinds): (Arc<[u8]>, &[&str]) = match &clip {
            Clip::Text(text) => (text.as_bytes().into(), &TEXT),
            Clip::Picture(png) => (Arc::clone(png), &[PICTURE]),
            Clip::Empty | Clip::TooLarge => return Ok(()),
        };
        let source = self.manager.create_data_source(&self.desktop.queue.handle(), ());
        for kind in kinds {
            source.offer((*kind).to_owned());
        }
        self.device.set_selection(Some(&source));
        // The one before is cancelled, and ends with that.
        self.desktop.state.clipboard.ours = Some(Ours { source, data });
        self.put = Some(clip);
        self.desktop.settle()
    }

    /// As of the last time it was heard.
    fn read(&self) -> Clip {
        let seen = &self.desktop.state.clipboard;
        // Asking ourselves would be waiting for ourselves.
        if let (Some(_), Some(put)) = (&seen.ours, &self.put) {
            return put.clone();
        }
        let current = seen.offers.iter().find(|(offer, _)| seen.current.as_ref() == Some(offer));
        let Some((offer, kinds)) = current else { return Clip::Empty };
        let has = |kind: &str| kinds.iter().any(|has| has == kind);
        let received = |kind: &str, most: usize| {
            self.receive(offer, kind, most).unwrap_or_else(|why| {
                tracing::warn!("what was copied couldn't be read: {why}");
                Vec::new()
            })
        };
        if let Some(kind) = TEXT.into_iter().find(|kind| has(kind)) {
            let text = received(kind, MOST_TEXT);
            if !text.is_empty() {
                return Clip::Text(whole(&text));
            }
        }
        if !self.rules.pictures || !has(PICTURE) {
            return Clip::Empty;
        }
        // One more than there may be tells that it's too large.
        let png = received(PICTURE, MOST_PICTURE + 1);
        match png_size(&png) {
            None => Clip::Empty,
            Some(size) if png.len() <= MOST_PICTURE && fits(size) => Clip::Picture(png.into()),
            Some(_) => Clip::TooLarge,
        }
    }

    /// No more than that much of it.
    fn receive(&self, offer: &offer::ZwlrDataControlOfferV1, kind: &str, most: usize) -> Result<Vec<u8>, String> {
        let failed = |error: rustix::io::Errno| error.to_string();
        let (from, to) = rustix::pipe::pipe_with(rustix::pipe::PipeFlags::CLOEXEC).map_err(failed)?;
        offer.receive(kind.to_owned(), to.as_fd());
        self.desktop.connection.flush().map_err(|error| error.to_string())?;
        // Or it would never end.
        drop(to);
        let (mut from, deadline) = (File::from(from), Instant::now() + PATIENCE);
        let (mut data, mut part) = (Vec::new(), vec![0; 64 * 1024]);
        while data.len() < most {
            let left = deadline.saturating_duration_since(Instant::now());
            let left = Timespec { tv_sec: left.as_secs().cast_signed(), tv_nsec: left.subsec_nanos().into() };
            match poll(&mut [PollFd::new(&from, PollFlags::IN)], Some(&left)) {
                Ok(0) => return Err("the program it was copied in didn't hand it over".to_owned()),
                Ok(_) => {}
                Err(rustix::io::Errno::INTR) => continue,
                Err(error) => return Err(failed(error)),
            }
            let room = part.len().min(most - data.len());
            match from.read(&mut part[..room]).map_err(|error| error.to_string())? {
                0 => break,
                read => data.extend_from_slice(&part[..read]),
            }
        }
        Ok(data)
    }
}

/// Text that may have been cut within a character.
fn whole(text: &[u8]) -> String {
    match std::str::from_utf8(text) {
        Err(error) if error.error_len().is_none() => String::from_utf8_lossy(&text[..error.valid_up_to()]).into_owned(),
        _ => String::from_utf8_lossy(text).into_owned(),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// As much of one as is looked at.
    pub fn png(width: u32, height: u32, length: usize) -> Vec<u8> {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend(width.to_be_bytes());
        png.extend(height.to_be_bytes());
        png.resize(length, 7);
        png
    }

    #[test]
    fn it_crosses_to_the_agent_and_back() {
        for clip in [Clip::Empty, Clip::Text("é\n".into()), Clip::Picture(png(2, 3, 99).into()), Clip::TooLarge] {
            assert_eq!(Clip::read(&clip.frame()), Some(clip));
        }
        assert_eq!(Clip::read(&[]), None);
        assert_eq!(Clip::read(&[1, 0xff]), None);
        assert_eq!(Clip::read(&[9]), None);
    }

    #[test]
    fn pictures_past_the_limits_are_known_by_their_header() {
        assert_eq!(png_size(&png(640, 480, 24)), Some((640, 480)));
        assert_eq!(png_size(&png(640, 480, 24)[..23]), None);
        assert_eq!(png_size(b"GIF89a, which is something else"), None);
        assert!(fits((7680, 4320)) && fits((16384, 1)));
        assert!(!fits((7680, 4321)) && !fits((16385, 1)) && !fits((0, 5)));
    }

    #[test]
    fn text_is_cut_between_characters() {
        assert_eq!([start_of("aéb", 2), start_of("aéb", 3), start_of("aéb", 9), start_of("é", 1)], ["a", "aé", "aéb", ""]);
        assert_eq!(whole(&"aé".as_bytes()[..2]), "a");
        assert_eq!(whole(b"a\xffb"), "a\u{fffd}b");
    }
}
