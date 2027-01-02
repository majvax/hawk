use std::cell::RefCell;
use std::fs::File;
use std::io::{Error, Result as IoResult, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use ratatui::crossterm::terminal::size;
use tokio::sync::{Mutex, mpsc};
use windows_sys::Win32::Foundation::{GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE, LocalFree, WAIT_OBJECT_0};
use windows_sys::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::{CREATE_ALWAYS, CREATE_NEW, CreateFileW, DeleteFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE};
use windows_sys::Win32::System::Console::{
    CONSOLE_MODE, DISABLE_NEWLINE_AUTO_RETURN, ENABLE_ECHO_INPUT, ENABLE_LINE_INPUT, ENABLE_PROCESSED_INPUT,
    ENABLE_PROCESSED_OUTPUT, ENABLE_VIRTUAL_TERMINAL_INPUT, ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetConsoleMode, GetStdHandle,
    INPUT_RECORD, KEY_EVENT, ReadConsoleInputW, ReadConsoleW, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE, SetConsoleMode, WriteConsoleW,
};
use windows_sys::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_MENU;

fn mode(console: HANDLE) -> Option<CONSOLE_MODE> {
    let mut mode = 0;
    // SAFETY: a handle that's wrong, or not a console's, is an error.
    (unsafe { GetConsoleMode(console, &mut mode) } != 0).then_some(mode)
}

fn set_mode(console: HANDLE, mode: CONSOLE_MODE) -> bool {
    // SAFETY: as above.
    unsafe { SetConsoleMode(console, mode) != 0 }
}

/// Has the window take colors and the like from what's printed, until hawk
/// ends: whatever started it gets it back as it was.
pub struct Console(Vec<(u32, CONSOLE_MODE)>);

impl Console {
    pub fn prepare() -> Self {
        let mut before = Vec::new();
        for which in [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
            // SAFETY: no memory is involved.
            let console = unsafe { GetStdHandle(which) };
            if let Some(was) = mode(console) {
                before.push((which, was));
                set_mode(console, was | ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING);
            }
        }
        Self(before)
    }
}

impl Drop for Console {
    fn drop(&mut self) {
        // The last first: both may be the same window.
        for (which, was) in self.0.iter().rev() {
            // SAFETY: as above.
            set_mode(unsafe { GetStdHandle(*which) }, *was);
        }
    }
}

pub type Interrupts = tokio::signal::windows::CtrlC;

/// Ctrl+C, which doesn't end hawk from here on.
pub fn interrupts() -> Result<Interrupts, String> {
    tokio::signal::windows::ctrl_c().map_err(|error| error.to_string())
}

/// Windows only tells of it among the keys, and not of every one.
pub struct Resizes {
    look: tokio::time::Interval,
    was: Option<(u16, u16)>,
}

pub fn resizes() -> Result<Resizes, String> {
    Ok(Resizes { look: tokio::time::interval(Duration::from_millis(200)), was: size().ok() })
}

impl Resizes {
    pub async fn recv(&mut self) -> Option<()> {
        loop {
            self.look.tick().await;
            let now = size().ok();
            if now.is_some() && now != self.was {
                self.was = now;
                return Some(());
            }
        }
    }
}

fn wide(text: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

/// For its owner, and for Windows and its administrators, who can take it
/// anyway: hawk-setup runs as one.
const PRIVATE: &str = "D:P(A;;FA;;;OW)(A;;FA;;;SY)(A;;FA;;;BA)";

/// For writing, and for this user alone. With `new`, never one that's there.
pub fn private_file(path: &Path, new: bool) -> IoResult<File> {
    let (sddl, path) = (wide(PRIVATE), wide(path));
    if !new {
        // One that's there would keep who may read it.
        // SAFETY: the path ends with a zero.
        unsafe { DeleteFileW(path.as_ptr()) };
    }
    let mut descriptor = null_mut();
    // SAFETY: the text ends with a zero, and the descriptor is freed once, below.
    if unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), SDDL_REVISION_1, &mut descriptor, null_mut()) } == 0 {
        return Err(Error::last_os_error());
    }
    let security = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor,
        bInheritHandle: 0,
    };
    // As any other file.
    let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
    let how = if new { CREATE_NEW } else { CREATE_ALWAYS };
    // SAFETY: all it's given outlives the call, and the file it opens is ours alone.
    unsafe {
        let file = CreateFileW(path.as_ptr(), GENERIC_WRITE, share, &security, how, FILE_ATTRIBUTE_NORMAL, null_mut());
        let file = if file == INVALID_HANDLE_VALUE { Err(Error::last_os_error()) } else { Ok(File::from_raw_handle(file)) };
        LocalFree(descriptor);
        file
    }
}

fn console(name: &str) -> IoResult<File> {
    File::options().read(true).write(true).open(name)
}

/// From whoever is at the terminal, wherever stdin comes from. None if nobody
/// is.
pub fn ask(question: &str) -> Option<String> {
    let screen = console("CONOUT$").ok()?;
    let question: Vec<u16> = question.encode_utf16().collect();
    let mut written = 0;
    // SAFETY: it reads as much as there is.
    let asked = unsafe { WriteConsoleW(screen.as_raw_handle(), question.as_ptr(), question.len() as u32, &mut written, null()) };
    if asked == 0 {
        return None;
    }
    line()
}

/// None on Ctrl+C.
fn line() -> Option<String> {
    let input = console("CONIN$").ok()?;
    let mut line = Vec::new();
    loop {
        let mut some = [0u16; 512];
        let mut read = 0;
        // SAFETY: it writes no more than fits.
        let done = unsafe { ReadConsoleW(input.as_raw_handle(), some.as_mut_ptr().cast(), some.len() as u32, &mut read, null()) };
        if done == 0 || read == 0 {
            return None;
        }
        line.extend_from_slice(&some[..read as usize]);
        if line.ends_with(&[u16::from(b'\n')]) {
            return Some(String::from_utf16_lossy(&line).trim().to_owned());
        }
    }
}

/// What's typed, as a terminal on Linux would have it. Windows has no way to
/// wait for it beside other things, so a thread does, while it's raw.
pub struct Keys {
    input: Arc<File>,
    raw: Option<Raw>,
}

struct Raw {
    typed: Mutex<mpsc::UnboundedReceiver<Vec<u8>>>,
    stop: Arc<OwnedHandle>,
    reader: Option<JoinHandle<()>>,
    input: Arc<File>,
    /// The modes from before.
    keys: CONSOLE_MODE,
    screen: Option<CONSOLE_MODE>,
}

impl Keys {
    pub fn open() -> IoResult<Self> {
        let input = console("CONIN$")?;
        mode(input.as_raw_handle()).ok_or_else(Error::last_os_error)?;
        Ok(Self { input: Arc::new(input), raw: None })
    }

    pub fn set_raw(&mut self, raw: bool) {
        // Without the old one's thread, before there's another.
        self.raw = None;
        if raw {
            self.raw = Raw::start(Arc::clone(&self.input)).ok();
        }
    }

    /// None once the terminal is gone.
    pub async fn read(&self) -> Option<Vec<u8>> {
        self.raw.as_ref()?.typed.lock().await.recv().await
    }

    /// While it isn't raw.
    pub async fn line(&self) -> Option<String> {
        tokio::task::spawn_blocking(line).await.ok()?
    }
}

impl Raw {
    fn start(input: Arc<File>) -> IoResult<Self> {
        let keys = mode(input.as_raw_handle()).ok_or_else(Error::last_os_error)?;
        // SAFETY: an event of our own, without a name.
        let stop = unsafe { CreateEventW(null(), 1, 0, null()) };
        if stop.is_null() {
            return Err(Error::last_os_error());
        }
        // SAFETY: it was just made, and nobody else has it.
        let stop = Arc::new(unsafe { OwnedHandle::from_raw_handle(stop) });
        let whole = ENABLE_LINE_INPUT | ENABLE_ECHO_INPUT | ENABLE_PROCESSED_INPUT;
        if !set_mode(input.as_raw_handle(), keys & !whole | ENABLE_VIRTUAL_TERMINAL_INPUT) {
            return Err(Error::last_os_error());
        }
        // SAFETY: no memory is involved.
        let out = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) };
        let screen = mode(out);
        if let Some(screen) = screen {
            // A new line is only that, as machines send it.
            set_mode(out, screen | ENABLE_VIRTUAL_TERMINAL_PROCESSING | DISABLE_NEWLINE_AUTO_RETURN);
        }
        let (tell, typed) = mpsc::unbounded_channel();
        let reader = {
            let (input, stop) = (Arc::clone(&input), Arc::clone(&stop));
            std::thread::spawn(move || follow(&input, &stop, &tell))
        };
        Ok(Self { typed: Mutex::new(typed), stop, reader: Some(reader), input, keys, screen })
    }
}

impl Drop for Raw {
    fn drop(&mut self) {
        // SAFETY: the event is ours, and still there.
        unsafe { SetEvent(self.stop.as_raw_handle()) };
        if let Some(reader) = self.reader.take() {
            // What's typed next is for someone else.
            let _ = reader.join();
        }
        set_mode(self.input.as_raw_handle(), self.keys);
        if let Some(screen) = self.screen {
            // SAFETY: no memory is involved.
            set_mode(unsafe { GetStdHandle(STD_OUTPUT_HANDLE) }, screen);
        }
    }
}

fn follow(input: &File, stop: &OwnedHandle, tell: &mpsc::UnboundedSender<Vec<u8>>) {
    let wait = [stop.as_raw_handle(), input.as_raw_handle()];
    let mut text = Text::default();
    let empty = INPUT_RECORD::default();
    let mut records = vec![empty; 1024];
    loop {
        // SAFETY: both stay open until this returns.
        if unsafe { WaitForMultipleObjects(2, wait.as_ptr(), 0, INFINITE) } != WAIT_OBJECT_0 + 1 {
            return;
        }
        let mut read = 0;
        // There's at least one, so it doesn't wait.
        // SAFETY: it writes no more than fit.
        if unsafe { ReadConsoleInputW(input.as_raw_handle(), records.as_mut_ptr(), records.len() as u32, &mut read) } == 0 {
            return;
        }
        let units = records[..read as usize].iter().flat_map(units);
        let typed = text.take(units);
        if !typed.is_empty() && tell.send(typed).is_err() {
            return;
        }
    }
}

/// What a key types. Windows makes one of each unit of a sequence, so that
/// arrows and the like come as in any terminal.
fn units(record: &INPUT_RECORD) -> impl Iterator<Item = u16> + use<> {
    let mut typed = (0, 0);
    if u32::from(record.EventType) == KEY_EVENT {
        // SAFETY: it's a key's, so that's the part that's filled in; and a
        // character of two bytes is always the wide one here.
        let (key, unit) = unsafe { (record.Event.KeyEvent, record.Event.KeyEvent.uChar.UnicodeChar) };
        // By its number on the keypad: it's there once Alt is let go of.
        let by_number = key.bKeyDown == 0 && key.wVirtualKeyCode == VK_MENU && unit != 0;
        // Ctrl+Space is a zero of no key; Shift and such are a key with a zero.
        let down = key.bKeyDown != 0 && (unit != 0 || key.wVirtualKeyCode == 0);
        if by_number || down {
            typed = (unit, key.wRepeatCount.max(1));
        }
    }
    std::iter::repeat_n(typed.0, typed.1.into())
}

/// Windows' text, in halves that may come apart.
#[derive(Default)]
struct Text(Option<u16>);

impl Text {
    fn take(&mut self, units: impl Iterator<Item = u16>) -> Vec<u8> {
        let mut units: Vec<u16> = self.0.take().into_iter().chain(units).collect();
        self.0 = units.pop_if(|last| (0xd800..0xdc00).contains(last));
        String::from_utf16_lossy(&units).into_bytes()
    }
}

/// What a machine's programs print. Windows' consoles only take whole
/// characters.
#[derive(Default)]
pub struct Shown(RefCell<Vec<u8>>);

impl Shown {
    pub fn write(&self, bytes: &[u8]) {
        let text = whole(&mut self.0.borrow_mut(), bytes);
        let mut out = std::io::stdout().lock();
        let _ = out.write_all(text.as_bytes()).and_then(|()| out.flush());
    }
}

/// `rest` and then `bytes`, but for a character at the end that isn't all
/// there yet.
fn whole(rest: &mut Vec<u8>, bytes: &[u8]) -> String {
    rest.extend_from_slice(bytes);
    let end = match rest.utf8_chunks().last().map(|last| last.invalid()) {
        Some(cut) if !cut.is_empty() && matches!(std::str::from_utf8(cut), Err(error) if error.error_len().is_none()) => rest.len() - cut.len(),
        _ => rest.len(),
    };
    let after = rest.split_off(end);
    let text = String::from_utf8_lossy(rest).into_owned();
    *rest = after;
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn characters_come_whole() {
        let mut rest = Vec::new();
        let euro = "€".as_bytes();
        assert_eq!(whole(&mut rest, &[b"a", &euro[..2]].concat()), "a");
        assert_eq!(whole(&mut rest, &euro[2..]), "€");
        // One that's never finished, or wrong, doesn't hold up the rest.
        assert_eq!(whole(&mut rest, &[&euro[..2], b"b\xffc"].concat()), "\u{fffd}b\u{fffd}c");
        assert!(rest.is_empty());
        let mut text = Text::default();
        let owl: Vec<u16> = "🦉".encode_utf16().collect();
        assert_eq!(text.take([u16::from(b'x'), owl[0]].into_iter()), b"x");
        assert_eq!(text.take([owl[1]].into_iter()), "🦉".as_bytes());
    }

    #[test]
    fn keys_are_what_they_type() {
        let typed = |down, key, unit, times| {
            let mut record = INPUT_RECORD { EventType: KEY_EVENT as u16, ..INPUT_RECORD::default() };
            // SAFETY: plain numbers.
            unsafe {
                let event = &mut record.Event.KeyEvent;
                (event.bKeyDown, event.wVirtualKeyCode, event.wRepeatCount) = (down, key, times);
                event.uChar.UnicodeChar = unit;
            }
            units(&record).collect::<Vec<_>>()
        };
        assert_eq!(typed(1, 0x41, 97, 3), [97; 3]);
        assert!(typed(0, 0x41, 97, 1).is_empty());
        // Shift by itself, Ctrl+Space, and é by its number.
        assert!(typed(1, 0x10, 0, 1).is_empty());
        assert_eq!(typed(1, 0, 0, 1), [0]);
        assert_eq!(typed(0, VK_MENU, 0xe9, 1), [0xe9]);
        assert!(units(&INPUT_RECORD { EventType: 2, ..INPUT_RECORD::default() }).next().is_none());
    }

    #[test]
    fn a_private_file_takes_the_place_of_one_that_isnt() {
        let path = std::env::temp_dir().join(format!("hawk-private-{}", std::process::id()));
        std::fs::write(&path, "for all").unwrap();
        assert!(private_file(&path, true).is_err());
        private_file(&path, false).unwrap().write_all(b"mine").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine");
        let said = std::process::Command::new("icacls").arg(&path).output().unwrap();
        let said = String::from_utf8_lossy(&said.stdout).into_owned();
        // Three of them, none from the folder it's in.
        assert!(said.matches("(F)").count() == 3 && !said.contains("(I)"), "{said}");
        std::fs::remove_file(&path).unwrap();
    }
}
