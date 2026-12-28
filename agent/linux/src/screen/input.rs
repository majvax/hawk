//! What viewers do with the mouse and keyboard, as they seal it
//! (dashboard/src/protocol.ts `InputEvent`), brought into range the way
//! agent/windows/service/e2e.cpp does.

use serde::{Deserialize, Serialize};

/// As many UTF-16 units as a Windows machine takes at once.
const MAX_TEXT: usize = 16;
const MAX_WHEEL: i32 = 120 * 100;

pub const CTRL: u8 = 1;
pub const ALT: u8 = 2;
pub const SHIFT: u8 = 4;
pub const SUPER: u8 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Button {
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Input {
    /// Fractions of the screen shown.
    Move { x: f64, y: f64 },
    /// 120 a notch, up and right.
    Wheel { dx: i32, dy: i32 },
    Hold { what: Held, down: bool },
    Text(String),
    /// The key that types this character, with these held.
    Chord { character: char, modifiers: u8 },
}

/// What can be held down.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Held {
    Button(Button),
    /// Its number in Linux' input-event-codes.h.
    Key(u16),
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Event {
    MouseMove { x: f64, y: f64 },
    MouseButton { button: Button, down: bool },
    Wheel { dx: i32, dy: i32 },
    Key { code: String, down: bool },
    Text { text: String },
    Chord { text: String, modifiers: u8 },
}

#[derive(Deserialize)]
struct Aimed {
    #[serde(default)]
    display: String,
}

/// An event, and the display its viewer was looking at if it says; None if
/// it makes no sense.
pub fn parse(json: &[u8]) -> Option<(Input, String)> {
    let Aimed { display } = serde_json::from_slice(json).ok()?;
    let input = match serde_json::from_slice(json).ok()? {
        Event::MouseMove { x, y } => {
            if !x.is_finite() || !y.is_finite() {
                return None;
            }
            Input::Move { x: x.clamp(0.0, 1.0), y: y.clamp(0.0, 1.0) }
        }
        Event::MouseButton { button, down } => Input::Hold { what: Held::Button(button), down },
        Event::Wheel { dx, dy } => {
            Input::Wheel { dx: dx.clamp(-MAX_WHEEL, MAX_WHEEL), dy: dy.clamp(-MAX_WHEEL, MAX_WHEEL) }
        }
        Event::Key { code, down } => Input::Hold { what: Held::Key(key(&code)?), down },
        Event::Text { text } => {
            // Line breaks and the like are keys, and sent as keys.
            if text.is_empty() || text.encode_utf16().count() > MAX_TEXT || text.chars().any(char::is_control) {
                return None;
            }
            Input::Text(text)
        }
        Event::Chord { text, modifiers } => {
            let mut characters = text.chars();
            let (Some(character), None) = (characters.next(), characters.next()) else { return None };
            // Shift alone is just typing.
            if character.is_control() || modifiers & !(CTRL | ALT | SHIFT | SUPER) != 0 || modifiers & !SHIFT == 0 {
                return None;
            }
            Input::Chord { character, modifiers }
        }
    };
    Some((input, display))
}

/// Which key a `KeyboardEvent.code` is. Power and sleep aren't here, as on
/// Windows: they'd end the session being used.
fn key(code: &str) -> Option<u16> {
    KEYS.iter().find(|(name, _)| *name == code).map(|(_, key)| *key)
}

#[rustfmt::skip]
const KEYS: [(&str, u16); 142] = [
    ("Escape", 1), ("Digit1", 2), ("Digit2", 3), ("Digit3", 4), ("Digit4", 5), ("Digit5", 6), ("Digit6", 7),
    ("Digit7", 8), ("Digit8", 9), ("Digit9", 10), ("Digit0", 11), ("Minus", 12), ("Equal", 13), ("Backspace", 14),
    ("Tab", 15), ("KeyQ", 16), ("KeyW", 17), ("KeyE", 18), ("KeyR", 19), ("KeyT", 20), ("KeyY", 21), ("KeyU", 22),
    ("KeyI", 23), ("KeyO", 24), ("KeyP", 25), ("BracketLeft", 26), ("BracketRight", 27), ("Enter", 28),
    ("ControlLeft", 29), ("KeyA", 30), ("KeyS", 31), ("KeyD", 32), ("KeyF", 33), ("KeyG", 34), ("KeyH", 35),
    ("KeyJ", 36), ("KeyK", 37), ("KeyL", 38), ("Semicolon", 39), ("Quote", 40), ("Backquote", 41), ("ShiftLeft", 42),
    ("Backslash", 43), ("KeyZ", 44), ("KeyX", 45), ("KeyC", 46), ("KeyV", 47), ("KeyB", 48), ("KeyN", 49),
    ("KeyM", 50), ("Comma", 51), ("Period", 52), ("Slash", 53), ("ShiftRight", 54), ("NumpadMultiply", 55),
    ("AltLeft", 56), ("Space", 57), ("CapsLock", 58), ("F1", 59), ("F2", 60), ("F3", 61), ("F4", 62), ("F5", 63),
    ("F6", 64), ("F7", 65), ("F8", 66), ("F9", 67), ("F10", 68), ("NumLock", 69), ("ScrollLock", 70), ("Numpad7", 71),
    ("Numpad8", 72), ("Numpad9", 73), ("NumpadSubtract", 74), ("Numpad4", 75), ("Numpad5", 76), ("Numpad6", 77),
    ("NumpadAdd", 78), ("Numpad1", 79), ("Numpad2", 80), ("Numpad3", 81), ("Numpad0", 82), ("NumpadDecimal", 83),
    ("IntlBackslash", 86), ("F11", 87), ("F12", 88), ("IntlRo", 89), ("Convert", 92), ("KanaMode", 93),
    ("NonConvert", 94), ("NumpadEnter", 96), ("ControlRight", 97), ("NumpadDivide", 98), ("PrintScreen", 99),
    ("AltRight", 100), ("Home", 102), ("ArrowUp", 103), ("PageUp", 104), ("ArrowLeft", 105), ("ArrowRight", 106),
    ("End", 107), ("ArrowDown", 108), ("PageDown", 109), ("Insert", 110), ("Delete", 111), ("AudioVolumeMute", 113),
    ("AudioVolumeDown", 114), ("AudioVolumeUp", 115), ("NumpadEqual", 117), ("Pause", 119), ("NumpadComma", 121),
    ("IntlYen", 124), ("MetaLeft", 125), ("MetaRight", 126), ("ContextMenu", 127), ("BrowserStop", 128),
    ("LaunchApp2", 140), ("LaunchMail", 155), ("BrowserFavorites", 156), ("LaunchApp1", 157), ("BrowserBack", 158),
    ("BrowserForward", 159), ("MediaTrackNext", 163), ("MediaPlayPause", 164), ("MediaTrackPrevious", 165),
    ("MediaStop", 166), ("BrowserHome", 172), ("BrowserRefresh", 173), ("F13", 183), ("F14", 184), ("F15", 185),
    ("F16", 186), ("F17", 187), ("F18", 188), ("F19", 189), ("F20", 190), ("F21", 191), ("F22", 192), ("F23", 193),
    ("F24", 194), ("BrowserSearch", 217), ("MediaSelect", 226),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn read(json: &str) -> Option<Input> {
        parse(json.as_bytes()).map(|(input, _)| input)
    }

    #[test]
    fn events_are_brought_into_range() {
        let (input, display) = parse(br#"{"kind":"mouse_move","x":1.5,"y":-3,"display":"eDP-1"}"#).unwrap();
        assert_eq!((input, display.as_str()), (Input::Move { x: 1.0, y: 0.0 }, "eDP-1"));
        assert_eq!(read(r#"{"kind":"wheel","dx":0,"dy":99999999}"#), Some(Input::Wheel { dx: 0, dy: MAX_WHEEL }));
        let left = Held::Button(Button::Left);
        let press = r#"{"kind":"mouse_button","button":"left","down":true}"#;
        assert_eq!(read(press), Some(Input::Hold { what: left, down: true }));
        let key = r#"{"kind":"key","code":"KeyA","down":false}"#;
        assert_eq!(read(key), Some(Input::Hold { what: Held::Key(30), down: false }));
        assert_eq!(read(r#"{"kind":"key","code":"Power","down":true}"#), None);
        assert_eq!(read(r#"{"kind":"dance"}"#), None);
        assert_eq!(read("not json"), None);
    }

    #[test]
    fn text_is_characters_and_a_chord_is_a_shortcut() {
        assert_eq!(read(r#"{"kind":"text","text":"né 🙂"}"#), Some(Input::Text("né 🙂".into())));
        assert_eq!(read(r#"{"kind":"text","text":"a\n"}"#), None);
        assert_eq!(read(r#"{"kind":"text","text":"12345678901234567"}"#), None);
        let chord = |text: &str, modifiers: u8| read(&format!(r#"{{"kind":"chord","text":"{text}","modifiers":{modifiers}}}"#));
        assert_eq!(chord("a", CTRL), Some(Input::Chord { character: 'a', modifiers: CTRL }));
        assert_eq!(chord("a", SHIFT), None);
        assert_eq!(chord("a", 16 | CTRL), None);
        assert_eq!(chord("ab", CTRL), None);
    }

    #[test]
    fn no_key_is_there_twice() {
        for (index, (name, key)) in KEYS.iter().enumerate() {
            assert!(KEYS[..index].iter().all(|(other, number)| other != name && number != key), "{name}");
        }
    }
}
