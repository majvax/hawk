//! Moves the pointer and presses keys for the viewers.

use std::collections::BTreeSet;
use std::io::Write;
use std::os::fd::AsFd;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use wayland_client::protocol::{wl_keyboard, wl_pointer, wl_seat};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{zwp_virtual_keyboard_manager_v1, zwp_virtual_keyboard_v1};
use wayland_protocols_wlr::virtual_pointer::v1::client::{zwlr_virtual_pointer_manager_v1, zwlr_virtual_pointer_v1};

use super::input::{ALT, Button, CTRL, Held, Input, SHIFT, SUPER};
use super::keymap::{self, Typist};
use super::wayland::{Desktop, memory};

/// XKB's modifiers, which every layout has in these places.
mod mask {
    pub const SHIFT: u32 = 1;
    pub const LOCK: u32 = 2;
    pub const CONTROL: u32 = 4;
    pub const ALT: u32 = 8;
    pub const NUM: u32 = 16;
    pub const SUPER: u32 = 64;
    pub const LEVEL3: u32 = 128;
}

const CAPS_LOCK: u16 = 58;
const NUM_LOCK: u16 = 69;
/// How finely the pointer is placed.
const EXTENT: u32 = 1 << 16;
/// What a notch scrolls, as compositors have it for a real wheel.
const NOTCH: f64 = 15.0;

/// What a viewer did, or what the screen shown now is.
pub enum Action {
    Do(Input),
    Screen(String),
}

struct Keyboard(zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1);

impl Keyboard {
    fn lay_out(&self, layout: &str) -> Result<(), String> {
        let size = u32::try_from(layout.len() + 1).map_err(|_| "the keyboard layout is too long")?;
        let mut file = memory(c"hawk-keys", size.into())?;
        file.write_all(layout.as_bytes()).map_err(|error| error.to_string())?;
        self.0.keymap(wl_keyboard::KeymapFormat::XkbV1.into(), file.as_fd(), size);
        Ok(())
    }
}

pub struct Injector {
    desktop: Desktop,
    seat: wl_seat::WlSeat,
    pointers: zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1,
    pointer: zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1,
    /// The screen it's on.
    screen: String,
    /// With the desktop's own layout.
    keyboard: Keyboard,
    layout: String,
    alt_gr: bool,
    /// With the characters typed.
    typing: Keyboard,
    typist: Typist,
    held: BTreeSet<Held>,
    locked: u32,
    start: Instant,
}

impl Injector {
    pub fn new() -> Result<Self, String> {
        let mut desktop = Desktop::open()?;
        let handle = desktop.queue.handle();
        let seat: wl_seat::WlSeat = desktop.bind()?;
        // It says whether it has a keyboard, and then the keyboard's layout.
        desktop.settle()?;
        desktop.settle()?;
        let layout = desktop.state.layout.clone().unwrap_or_else(|| keymap::DEFAULT.to_owned());
        let pointers: zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1 = desktop.bind()?;
        let pointer = pointers.create_virtual_pointer(Some(&seat), &handle, ());
        let keyboards: zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1 = desktop.bind()?;
        let keyboard = Keyboard(keyboards.create_virtual_keyboard(&seat, &handle, ()));
        keyboard.lay_out(&layout)?;
        let typing = Keyboard(keyboards.create_virtual_keyboard(&seat, &handle, ()));
        let injector = Self {
            alt_gr: keymap::has_alt_gr(&layout),
            desktop,
            seat,
            pointers,
            pointer,
            screen: String::new(),
            keyboard,
            layout,
            typing,
            typist: Typist::default(),
            held: BTreeSet::new(),
            // The keypad types numbers.
            locked: mask::NUM,
            start: Instant::now(),
        };
        injector.modifiers();
        Ok(injector)
    }

    /// Until the actions end, or the desktop does.
    pub fn run(mut self, actions: &Receiver<Action>) -> Result<(), String> {
        loop {
            match actions.recv_timeout(Duration::from_secs(1)) {
                Ok(Action::Do(input)) => self.apply(input)?,
                Ok(Action::Screen(name)) => self.go_to(name),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            self.desktop.listen(Instant::now())?;
            self.desktop.connection.flush().map_err(|error| error.to_string())?;
        }
        for what in std::mem::take(&mut self.held) {
            self.hold(what, false);
        }
        self.desktop.settle()
    }

    fn time(&self) -> u32 {
        // It's meant to wrap around.
        self.start.elapsed().as_millis() as u32
    }

    fn go_to(&mut self, name: String) {
        let Some(output) = self.desktop.state.outputs.iter().find(|output| output.name == name) else { return };
        let handle = self.desktop.queue.handle();
        let pointer = self.pointers.create_virtual_pointer_with_output(Some(&self.seat), Some(&output.proxy), &handle, ());
        // A button held on the one before would stay down.
        for what in self.held.iter().copied().filter(|what| matches!(what, Held::Button(_))).collect::<Vec<_>>() {
            self.held.remove(&what);
            self.hold(what, false);
        }
        std::mem::replace(&mut self.pointer, pointer).destroy();
        self.screen = name;
    }

    fn apply(&mut self, input: Input) -> Result<(), String> {
        match input {
            Input::Move { x, y } => {
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "both are from 0 to 1")]
                let place = |at: f64| (at * f64::from(EXTENT - 1)).round() as u32;
                self.pointer.motion_absolute(self.time(), place(x), place(y), EXTENT, EXTENT);
                self.pointer.frame();
            }
            Input::Wheel { dx, dy } => {
                self.pointer.axis_source(wl_pointer::AxisSource::Wheel);
                // Wayland's go right and down.
                for (axis, by) in [(wl_pointer::Axis::HorizontalScroll, dx), (wl_pointer::Axis::VerticalScroll, -dy)] {
                    if by == 0 {
                        continue;
                    }
                    let distance = f64::from(by) / 120.0 * NOTCH;
                    if by % 120 == 0 {
                        self.pointer.axis_discrete(self.time(), axis, distance, by / 120);
                    } else {
                        self.pointer.axis(self.time(), axis, distance);
                    }
                }
                self.pointer.frame();
            }
            Input::Hold { what, down } => {
                let news = if down { self.held.insert(what) } else { self.held.remove(&what) };
                if news {
                    self.hold(what, down);
                }
            }
            Input::Text(text) => {
                self.learn(&text)?;
                for key in text.chars().filter_map(|character| self.typist.key(character)) {
                    self.tap(&self.typing, key);
                }
            }
            Input::Chord { character, modifiers } => {
                let mut held = [(CTRL, mask::CONTROL), (ALT, mask::ALT), (SHIFT, mask::SHIFT), (SUPER, mask::SUPER)]
                    .into_iter()
                    .filter(|(bit, _)| modifiers & bit != 0)
                    .fold(0, |all, (_, mask)| all | mask);
                // The desktop's own key for it, which its shortcuts go by.
                if let Some((key, shifted)) = keymap::find(&self.layout, character) {
                    if shifted {
                        held |= mask::SHIFT;
                    }
                    self.keyboard.0.modifiers(held, 0, 0, 0);
                    self.tap(&self.keyboard, key);
                    self.modifiers();
                } else {
                    self.learn(&character.to_string())?;
                    if let Some(key) = self.typist.key(character) {
                        self.typing.0.modifiers(held, 0, 0, 0);
                        self.tap(&self.typing, key);
                        self.typing.0.modifiers(0, 0, 0, 0);
                    }
                }
            }
        }
        Ok(())
    }

    fn learn(&mut self, text: &str) -> Result<(), String> {
        self.typist.learn(text).map_or(Ok(()), |layout| self.typing.lay_out(&layout))
    }

    fn tap(&self, keyboard: &Keyboard, key: u16) {
        for state in [wl_keyboard::KeyState::Pressed, wl_keyboard::KeyState::Released] {
            keyboard.0.key(self.time(), key.into(), state.into());
        }
    }

    fn hold(&mut self, what: Held, down: bool) {
        match what {
            Held::Button(button) => {
                // BTN_LEFT and the ones after it.
                let button = 0x110 + match button {
                    Button::Left => 0,
                    Button::Right => 1,
                    Button::Middle => 2,
                };
                let state = if down { wl_pointer::ButtonState::Pressed } else { wl_pointer::ButtonState::Released };
                self.pointer.button(self.time(), button, state);
                self.pointer.frame();
            }
            Held::Key(key) => {
                let state = if down { wl_keyboard::KeyState::Pressed } else { wl_keyboard::KeyState::Released };
                self.keyboard.0.key(self.time(), key.into(), state.into());
                match key {
                    CAPS_LOCK if down => self.locked ^= mask::LOCK,
                    NUM_LOCK if down => self.locked ^= mask::NUM,
                    _ => {}
                }
                self.modifiers();
            }
        }
    }

    /// Virtual keyboards don't work out their modifiers themselves.
    fn modifiers(&self) {
        let depressed = self.held.iter().fold(0, |all, held| {
            all | match held {
                Held::Key(42 | 54) => mask::SHIFT,
                Held::Key(29 | 97) => mask::CONTROL,
                Held::Key(100) if self.alt_gr => mask::LEVEL3,
                Held::Key(56 | 100) => mask::ALT,
                Held::Key(125 | 126) => mask::SUPER,
                _ => 0,
            }
        });
        self.keyboard.0.modifiers(depressed, 0, self.locked, 0);
    }
}
