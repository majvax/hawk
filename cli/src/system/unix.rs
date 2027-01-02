use std::fs::File;
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use ratatui::crossterm::terminal::{disable_raw_mode, enable_raw_mode};
use tokio::io::unix::AsyncFd;
use tokio::signal::unix::{Signal, SignalKind, signal};

/// A terminal does what's needed by itself.
pub struct Console;

impl Console {
    pub fn prepare() -> Self {
        Self
    }
}

pub type Interrupts = Signal;

/// Ctrl+C, which doesn't end hawk from here on.
pub fn interrupts() -> Result<Interrupts, String> {
    signal(SignalKind::interrupt()).map_err(|error| error.to_string())
}

pub type Resizes = Signal;

pub fn resizes() -> Result<Resizes, String> {
    signal(SignalKind::window_change()).map_err(|_| "the terminal's size can't be followed".into())
}

/// For writing, and for this user alone. With `new`, never one that's there.
pub fn private_file(path: &Path, new: bool) -> std::io::Result<File> {
    File::options().write(true).create(true).truncate(!new).create_new(new).mode(0o600).open(path)
}

/// From whoever is at the terminal, wherever stdin comes from. None if nobody
/// is.
pub fn ask(question: &str) -> Option<String> {
    let mut terminal = File::options().read(true).write(true).open("/dev/tty").ok()?;
    write!(terminal, "{question}").ok()?;
    let mut line = String::new();
    BufReader::new(terminal).read_line(&mut line).ok().filter(|read| *read > 0)?;
    Some(line.trim().to_owned())
}

/// What's typed in the terminal. It's opened once more, so that reading can
/// wait for other things too, while stdin and stdout stay as they are.
pub struct Keys(AsyncFd<File>);

impl Keys {
    pub fn open() -> std::io::Result<Self> {
        let file = File::options().read(true).custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY).open("/dev/tty")?;
        // SAFETY: the file stays open, and the same one, for as long as it's registered.
        Ok(Self(unsafe { AsyncFd::register(file) }?))
    }

    pub fn set_raw(&mut self, raw: bool) {
        // It fails when the terminal is gone, which reading tells too.
        let _ = if raw { enable_raw_mode() } else { disable_raw_mode() };
    }

    /// None once the terminal is gone.
    pub async fn read(&self) -> Option<Vec<u8>> {
        let mut buffer = vec![0; 16 * 1024];
        loop {
            let mut ready = self.0.readable().await.ok()?;
            match ready.try_io(|input| input.get_ref().read(&mut buffer)) {
                Ok(Ok(0)) => return None,
                Ok(Ok(read)) => {
                    buffer.truncate(read);
                    return Some(buffer);
                }
                Ok(Err(error)) if error.kind() == ErrorKind::Interrupted => {}
                Ok(Err(_)) => return None,
                Err(_would_block) => {}
            }
        }
    }

    /// While it isn't raw.
    pub async fn line(&self) -> Option<String> {
        self.read().await.map(|line| String::from_utf8_lossy(&line).trim().to_owned())
    }
}

/// What a machine's programs print, as it is.
#[derive(Default)]
pub struct Shown(());

impl Shown {
    pub fn write(&self, bytes: &[u8]) {
        let mut out = std::io::stdout().lock();
        // As with reading.
        let _ = out.write_all(bytes).and_then(|()| out.flush());
    }
}
