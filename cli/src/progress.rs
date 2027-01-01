//! The line on how it goes, on stderr, if that's a terminal.

use std::io::IsTerminal;

#[derive(Debug, Default)]
pub struct Progress(Option<String>);

impl Progress {
    /// In place of the one before.
    pub fn show(&mut self, text: Option<String>) {
        if text != self.0 && std::io::stderr().is_terminal() {
            eprint!("\r\x1b[K{}", text.as_deref().unwrap_or_default());
            self.0 = text;
        }
    }
}
