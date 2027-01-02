//! This computer's screen: pictures of it, and the pointer and keyboard.
//! Each has a thread and a connection to the desktop of its own, so that a
//! slow picture never holds up a key. So have the clipboard (clipboard.rs) and
//! what it plays (sound.rs).

mod capture;
pub mod clipboard;
mod ffmpeg;
mod flv;
mod inject;
pub mod input;
mod keymap;
pub mod sound;
mod wayland;

use std::sync::mpsc::{Sender, channel};
use std::thread;
use std::time::Instant;

use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::{Receiver, channel as events_channel};

use clipboard::{Clip, Clipboard, Rules};
pub use ffmpeg::Rate;
use inject::Action;
use sound::{Ask, Listener, Outputs};

/// More than a few waiting only makes what's shown older: the encoder waits
/// for the network instead.
const WAITING: usize = 4;
/// In packets of 20 ms. What comes after them is dropped.
const SOUND_WAITING: usize = 10;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Display {
    pub id: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub primary: bool,
}

pub enum Event {
    /// An H.264 access unit, and when it was taken in microseconds.
    Picture { keyframe: bool, time: i64, data: Vec<u8> },
    /// An Opus packet, and when it was played on the same clock.
    Sound { time: i64, data: Vec<u8> },
    /// What the sound can come from, as it was asked for.
    Outputs(Outputs),
    /// The displays, and which is shown.
    Displays(Vec<Display>, String),
    /// What it's encoded at now.
    Rate(Rate),
    /// What's on the clipboard: as it was asked for, or because it was copied.
    Copied { pushed: bool, clip: Clip },
    /// It can't go on.
    Failed(String),
}

enum Order {
    Display(String),
    OnlyPrimary(bool),
    Rate(Rate),
    Keyframe,
}

/// Whether there's a desktop here to watch and control. Takes a moment the
/// first time.
pub fn is_there() -> Result<(), String> {
    wayland::Desktop::open()?;
    if ffmpeg::is_there() { Ok(()) } else { Err("there's no H.264 encoder".to_owned()) }
}

/// The screen of the user this runs as (desk.rs has it for the agent).
/// Dropping it ends it, and lets go of whatever is held down.
pub struct Local {
    orders: Sender<Order>,
    actions: Sender<Action>,
    /// None where it's off.
    clipboard: Option<Clipboard>,
    sound: Sender<Ask>,
    events: Receiver<Event>,
    packets: Receiver<Event>,
    /// The one shown, as far as was heard.
    shown: String,
}

impl Local {
    pub fn start(display: Option<String>, only_primary: bool, rate: Rate, clipboard: Option<Rules>, sound: bool) -> Self {
        let (sender, events) = events_channel(WAITING);
        let (orders, to_capture) = channel();
        let (actions, to_inject) = channel();
        let failures = sender.clone();
        let clipboard = clipboard.and_then(|rules| {
            let started = Clipboard::start(rules, sender.clone());
            started.inspect_err(|why| tracing::warn!("the clipboard can't be used: {why}")).ok()
        });
        let start = Instant::now();
        let (packet, packets) = events_channel(SOUND_WAITING);
        let (ask, asks) = channel();
        let listener = Listener::new(start, sound, packet, sender.clone());
        thread::spawn(move || listener.run(&asks));
        thread::spawn(move || {
            let ended = capture::Capture::new(display, only_primary, rate, start, sender.clone()).and_then(|capture| capture.run(&to_capture));
            if let Err(why) = ended {
                let _ = sender.blocking_send(Event::Failed(why));
            }
        });
        thread::spawn(move || {
            let ended = inject::Injector::new().and_then(|injector| injector.run(&to_inject));
            if let Err(why) = ended {
                let _ = failures.blocking_send(Event::Failed(why));
            }
        });
        Self { orders, actions, clipboard, sound: ask, events, packets, shown: String::new() }
    }

    /// Dropping the future loses nothing.
    pub async fn next_event(&mut self) -> Event {
        let event = tokio::select! {
            biased;
            Some(packet) = self.packets.recv() => return packet,
            event = self.events.recv() => event.unwrap_or_else(|| Event::Failed("it stopped".to_owned())),
        };
        if let Event::Displays(_, shown) = &event {
            shown.clone_into(&mut self.shown);
            let _ = self.actions.send(Action::Screen(shown.clone()));
        }
        event
    }

    /// `display` is the one its viewer was looking at: on another, the same
    /// spot is something else.
    pub fn act(&self, input: input::Input, display: &str) {
        let aimed = matches!(
            input,
            input::Input::Move { .. }
                | input::Input::Wheel { .. }
                | input::Input::Hold { what: input::Held::Button(_), down: true }
        );
        if aimed && !display.is_empty() && display != self.shown {
            return;
        }
        let _ = self.actions.send(Action::Do(input));
    }

    /// Done once it's there, so that a key pressed after it pastes it.
    pub async fn put(&self, clip: Clip) {
        if let Some(clipboard) = &self.clipboard {
            clipboard.put(clip).await;
        }
    }

    /// Answered with [`Event::Copied`].
    pub fn read_clipboard(&self) {
        if let Some(clipboard) = &self.clipboard {
            clipboard.read();
        }
    }

    pub fn sound(&self, ask: Ask) {
        let _ = self.sound.send(ask);
    }

    pub fn show(&self, display: String) {
        let _ = self.orders.send(Order::Display(display));
    }

    /// Whether to keep to the primary one, whichever was chosen.
    pub fn only_primary(&self, only: bool) {
        let _ = self.orders.send(Order::OnlyPrimary(only));
    }

    pub fn set_rate(&self, rate: Rate) {
        let _ = self.orders.send(Order::Rate(rate));
    }

    /// For someone new.
    pub fn keyframe(&self) {
        let _ = self.orders.send(Order::Keyframe);
    }
}
