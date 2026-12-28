//! The last of a terminal's output, for whoever comes back to it. What falls
//! off the front is dropped where a terminal can start reading, and the modes
//! it had set (the alternate screen, a hidden cursor) are remembered: a
//! full-screen program would otherwise come back over the wrong screen.
//! agent/windows/service/shell_history.hpp does the same.

use std::collections::BTreeMap;

pub struct History {
    keep: usize,
    output: Vec<u8>,
    modes: BTreeMap<u32, bool>,
    truncated: bool,
}

impl History {
    pub fn new(keep: usize) -> Self {
        Self { keep, output: Vec::new(), modes: BTreeMap::new(), truncated: false }
    }

    pub fn append(&mut self, data: &[u8]) {
        self.output.extend_from_slice(data);
        // Now and then rather than every time: it moves everything kept.
        if self.output.len() > self.keep * 2 {
            self.trim();
        }
    }

    /// What to write to an empty terminal to get back to here, and whether
    /// some of it is gone, so that it may not be the whole picture.
    pub fn replay(&mut self) -> (Vec<u8>, bool) {
        self.trim();
        let mut text = Vec::with_capacity(self.output.len() + self.modes.len() * 8);
        for (mode, on) in &self.modes {
            text.extend_from_slice(format!("\x1b[?{mode}{}", if *on { 'h' } else { 'l' }).as_bytes());
        }
        text.extend_from_slice(&self.output);
        (text, self.truncated)
    }

    fn trim(&mut self) {
        if self.output.len() <= self.keep {
            return;
        }
        // An escape sequence's start, or a new line. Failing both, at least
        // not the middle of a character.
        let least = self.output.len() - self.keep;
        let tail = &self.output[least..];
        let cut = least
            + match tail.iter().position(|byte| matches!(byte, 0x1b | b'\n')) {
                Some(at) if tail[at] == b'\n' => at + 1,
                Some(at) => at,
                None => tail.iter().position(|byte| byte & 0xc0 != 0x80).unwrap_or(tail.len()),
            };
        remember_modes(&self.output[..cut], &mut self.modes);
        self.output.drain(..cut);
        self.truncated = true;
    }
}

/// ESC [ ? 25 ; 1049 h: on, or l: off.
fn remember_modes(text: &[u8], modes: &mut BTreeMap<u32, bool>) {
    const START: &[u8] = b"\x1b[?";
    let mut rest = text;
    while let Some(at) = rest.windows(START.len()).position(|window| window == START) {
        rest = &rest[at + START.len()..];
        let end = rest.iter().position(|byte| !byte.is_ascii_digit() && *byte != b';').unwrap_or(rest.len());
        let on = match rest.get(end) {
            Some(b'h') => true,
            Some(b'l') => false,
            _ => continue,
        };
        let numbers = std::str::from_utf8(&rest[..end]).unwrap_or_default();
        modes.extend(numbers.split(';').filter_map(|mode| mode.parse::<u32>().ok()).map(|mode| (mode, on)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_of_a_short_one_comes_back() {
        let mut history = History::new(100);
        history.append(b"one\n");
        history.append(b"two");
        assert_eq!(history.replay(), (b"one\ntwo".to_vec(), false));
    }

    #[test]
    fn a_long_one_starts_on_a_line_in_the_modes_it_was_in() {
        let mut history = History::new(10);
        history.append(b"\x1b[?1049;25h\x1b[?25l12345678901234567890\nabc\ndef\n");
        assert_eq!(history.replay(), (b"\x1b[?25l\x1b[?1049habc\ndef\n".to_vec(), true));
    }

    #[test]
    fn a_character_is_never_cut_in_two() {
        let mut history = History::new(4);
        history.append("ééééé".as_bytes());
        assert_eq!(history.replay().0, "éé".as_bytes());
        let mut history = History::new(3);
        history.append("ééééé".as_bytes());
        assert_eq!(history.replay().0, "é".as_bytes());
    }
}
