//! The terminal hawk runs in: what's typed, as it's typed, and how it's left.

use std::io::IsTerminal;

use crate::machines::clean;
use crate::system::{Keys, Shown};

/// F12, which leaves a terminal running on the machine, where it starts in
/// `typed`. Programs that ask for whole keys get it with the lock keys, and
/// those on Windows that ask for its own keys get one of those.
pub fn leave_key(typed: &[u8]) -> Option<usize> {
    (0..typed.len()).find(|&at| {
        let Some(rest) = typed[at..].strip_prefix(b"\x1b[") else { return false };
        let Some(end) = rest.iter().position(|byte| !matches!(byte, b'0'..=b'9' | b';' | b':')) else { return false };
        let Ok(parameters) = std::str::from_utf8(&rest[..end]) else { return false };
        match rest[end] {
            b'~' => is_f12(parameters),
            b'_' => is_windows_f12(parameters),
            _ => false,
        }
    })
}

fn is_f12(parameters: &str) -> bool {
    let (key, rest) = parameters.split_once(';').unwrap_or((parameters, "1"));
    let (modifiers, kind) = rest.split_once(':').unwrap_or((rest, "1"));
    // One more than Caps Lock (64) and Num Lock (128), pressed or held.
    key == "24" && matches!(modifiers, "1" | "65" | "129" | "193") && matches!(kind, "1" | "2")
}

/// Key, scan code, character, whether it's down, modifiers, how often.
fn is_windows_f12(parameters: &str) -> bool {
    const F12: u32 = 123;
    // Alt, Ctrl and Shift, of the left and the right. The others are locks.
    const MODIFIERS: u32 = 0x1f;
    let parts: Vec<u32> = parameters.split(';').map(|part| part.parse().unwrap_or(0)).collect();
    let part = |at: usize| parts.get(at).copied().unwrap_or(0);
    part(0) == F12 && part(3) == 1 && part(4) & MODIFIERS == 0
}

/// What programs on the machine turned on in this terminal, to turn it off
/// again when it's left without them.
#[derive(Debug, Default)]
pub struct Modes {
    on: Vec<u16>,
    cursor_hidden: bool,
    keypad: bool,
    whole_keys: bool,
    other_keys: bool,
    /// An escape sequence that isn't over yet.
    sequence: Vec<u8>,
}

/// The mouse, pasting, focus, the other screen and the like. Each is off
/// until a program wants it.
const MODES: [u16; 15] = [1, 9, 47, 1000, 1001, 1002, 1003, 1004, 1005, 1006, 1015, 1047, 1049, 2004, 9001];

impl Modes {
    pub fn follow(&mut self, output: &[u8]) {
        for &byte in output {
            if byte == 0x1b {
                self.sequence = vec![byte];
                continue;
            }
            if self.sequence.is_empty() {
                continue;
            }
            self.sequence.push(byte);
            match (self.sequence.as_slice(), byte) {
                ([_, b'['], _) => {}
                ([_, b'='], _) => (self.keypad, self.sequence) = (true, Vec::new()),
                ([_, b'>'], _) => (self.keypad, self.sequence) = (false, Vec::new()),
                ([_, b'c'], _) => *self = Self::default(),
                ([_, b'[', .., _], 0x40..=0x7e) => self.ended(),
                ([_, b'[', ..], 0x20..=0x3f) if self.sequence.len() < 64 => {}
                _ => self.sequence.clear(),
            }
        }
    }

    fn ended(&mut self) {
        let sequence = std::mem::take(&mut self.sequence);
        let (Some(&kind), Some(&last)) = (sequence.get(2), sequence.last()) else { return };
        let inside = sequence.get(3..sequence.len() - 1).and_then(|inside| std::str::from_utf8(inside).ok()).unwrap_or_default();
        match (kind, last) {
            (b'?', b'h' | b'l') => {
                let on = last == b'h';
                for mode in inside.split(';').filter_map(|mode| mode.parse().ok()) {
                    if mode == 25 {
                        self.cursor_hidden = !on;
                    } else if MODES.contains(&mode) {
                        self.on.retain(|known| *known != mode);
                        if on {
                            self.on.push(mode);
                        }
                    }
                }
            }
            (b'>' | b'=', b'u') => self.whole_keys = true,
            (b'>', b'm') => self.other_keys = true,
            _ => {}
        }
    }

    /// What turns it all off.
    pub fn reset(&mut self) -> Vec<u8> {
        let mut out = b"\x1b[0m".to_vec();
        if self.whole_keys {
            out.extend(b"\x1b[<9u\x1b[=0u");
        }
        if self.other_keys {
            out.extend(b"\x1b[>4m");
        }
        if self.keypad {
            out.extend(b"\x1b>");
        }
        for mode in self.on.iter().rev() {
            out.extend(format!("\x1b[?{mode}l").bytes());
        }
        if self.cursor_hidden {
            out.extend(b"\x1b[?25h");
        }
        *self = Self::default();
        out
    }
}

pub struct Tty {
    keys: Keys,
    shown: Shown,
    raw: bool,
    pub modes: Modes,
}

impl Tty {
    pub fn open() -> Result<Self, String> {
        if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
            return Err("this needs a terminal to run in".into());
        }
        let keys = Keys::open().map_err(|error| format!("the terminal: {error}"))?;
        Ok(Self { keys, shown: Shown::default(), raw: false, modes: Modes::default() })
    }

    /// Whether each key comes at once and unseen, Ctrl+C too.
    pub fn set_raw(&mut self, raw: bool) {
        if raw != self.raw {
            self.keys.set_raw(raw);
            self.raw = raw;
        }
    }

    pub fn is_raw(&self) -> bool {
        self.raw
    }

    /// None once the terminal is gone.
    pub async fn read(&self) -> Option<Vec<u8>> {
        self.keys.read().await
    }

    /// A line, seen as it's typed. None on Ctrl+C.
    pub async fn ask(&mut self, question: &str) -> Option<String> {
        self.set_raw(false);
        self.write(format!("{question}: ").as_bytes());
        tokio::select! {
            line = self.keys.line() => line,
            _ = tokio::signal::ctrl_c() => {
                self.write(b"\n");
                None
            }
        }
    }

    /// A line of hawk's own. The relay's and the machine's words in it can't
    /// move the cursor.
    pub fn say(&self, text: &str) {
        self.write(clean(text).as_bytes());
        self.write(if self.raw { b"\r\n" } else { b"\n" });
    }

    pub fn write(&self, bytes: &[u8]) {
        self.shown.write(bytes);
    }
}

impl Drop for Tty {
    fn drop(&mut self) {
        let reset = self.modes.reset();
        self.write(&reset);
        self.set_raw(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f12_leaves_and_nothing_near_it_does() {
        assert_eq!(leave_key(b"\x1b[24~"), Some(0));
        assert_eq!(leave_key(b"ls\x1b[24~x"), Some(2));
        for locked in [&b"\x1b[24;129~"[..], b"\x1b[24;65:1~", b"\x1b[24;1:2~"] {
            assert_eq!(leave_key(locked), Some(0));
        }
        // In Windows' own way, with Num Lock; then let go of, with Shift, and F11.
        assert_eq!(leave_key(b"a\x1b[123;88;0;1;32;1_"), Some(1));
        for other in [&b"\x1b[123;88;0;0;0;1_"[..], b"\x1b[123;88;0;1;16;1_", b"\x1b[122;87;0;1;0;1_"] {
            assert_eq!(leave_key(other), None, "{other:?}");
        }
        // Let go of, with Shift, F11, F4, a paste that ends early.
        for other in [&b"\x1b[24;1:3~"[..], b"\x1b[24;2~", b"\x1b[23~", b"\x1bOS", b"\x1b[24", b"24~", b""] {
            assert_eq!(leave_key(other), None, "{other:?}");
        }
    }

    #[test]
    fn what_programs_turned_on_is_turned_off() {
        let mut modes = Modes::default();
        assert_eq!(modes.reset(), b"\x1b[0m");
        // In pieces, and with what isn't ours in between.
        for piece in [&b"hi\x1b[?104"[..], b"9h\x1b[?1000;1006h\x1b[31m\x1b[?25l\x1b", b"=\x1b]0;title\x07\x1b[>1u"] {
            modes.follow(piece);
        }
        modes.follow(b"\x1b[?1000l\x1b[?2026h");
        let reset = String::from_utf8(modes.reset()).unwrap();
        assert_eq!(reset, "\x1b[0m\x1b[<9u\x1b[=0u\x1b>\x1b[?1006l\x1b[?1049l\x1b[?25h");
        assert_eq!(modes.reset(), b"\x1b[0m");
    }
}
