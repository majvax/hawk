//! The connection to the desktop. Only for compositors that let programs
//! capture and type without asking each time, over wlroots' protocols:
//! Hyprland, Sway and others like them, but not GNOME or KDE.

use std::fs::File;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use wayland_client::globals::{GlobalList, GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_buffer, wl_keyboard, wl_output, wl_registry, wl_seat, wl_shm, wl_shm_pool};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::xdg::xdg_output::zv1::client::{zxdg_output_manager_v1, zxdg_output_v1};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{zwp_virtual_keyboard_manager_v1, zwp_virtual_keyboard_v1};
use wayland_protocols_wlr::screencopy::v1::client::{zwlr_screencopy_frame_v1, zwlr_screencopy_manager_v1};
use wayland_protocols_wlr::virtual_pointer::v1::client::{zwlr_virtual_pointer_manager_v1, zwlr_virtual_pointer_v1};

use super::clipboard::Seen;
use super::ffmpeg::Turn;

/// One of the desktop's screens.
#[derive(Debug, Clone)]
pub struct Output {
    global: u32,
    pub proxy: wl_output::WlOutput,
    pub name: String,
    /// Where it is on the desktop, and its size there.
    pub position: (i32, i32),
    pub size: (i32, i32),
    pub turn: Turn,
}

/// The picture being taken.
#[derive(Debug, Default)]
pub struct Taking {
    /// In shared memory: format, width, height, stride.
    pub buffer: Option<(wl_shm::Format, u32, u32, u32)>,
    /// Every kind of buffer was named.
    pub offered: bool,
    pub upside_down: bool,
    /// Whether it's done, and well.
    pub done: Option<bool>,
}

/// What the desktop said so far.
#[derive(Default)]
pub struct State {
    pub outputs: Vec<Output>,
    outputs_manager: Option<zxdg_output_manager_v1::ZxdgOutputManagerV1>,
    pub taking: Taking,
    /// Its keyboard layout, the first it said: later ones may be ours.
    pub layout: Option<String>,
    pub clipboard: Seen,
    has_keyboard: bool,
}

pub struct Desktop {
    pub connection: Connection,
    pub queue: EventQueue<State>,
    pub globals: GlobalList,
    pub state: State,
}

fn lost(error: impl std::fmt::Display) -> String {
    format!("the desktop: {error}")
}

/// Where a desktop may be listening. The agent may have started before it,
/// and then isn't told.
fn sockets() -> Vec<PathBuf> {
    let Some(folder) = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from) else { return Vec::new() };
    if let Some(named) = std::env::var_os("WAYLAND_DISPLAY") {
        return vec![folder.join(named)];
    }
    let mut found: Vec<_> = std::fs::read_dir(&folder)
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| name.strip_prefix("wayland-").is_some_and(|number| number.parse::<u32>().is_ok()))
        .collect();
    found.sort();
    found.into_iter().map(|name| folder.join(name)).collect()
}

impl Desktop {
    /// The first desktop here whose screen can be captured and controlled.
    pub fn open() -> Result<Self, String> {
        let mut why = "there's no Wayland desktop".to_owned();
        for socket in sockets() {
            match UnixStream::connect(&socket).map_err(lost).and_then(Self::on) {
                Ok(desktop) => return Ok(desktop),
                Err(error) => why = error,
            }
        }
        Err(why)
    }

    fn on(socket: UnixStream) -> Result<Self, String> {
        let connection = Connection::from_socket(socket).map_err(lost)?;
        let (globals, queue) = registry_queue_init::<State>(&connection).map_err(lost)?;
        let has = |interface: &str| globals.contents().with_list(|list| list.iter().any(|one| one.interface == interface));
        for needed in [
            zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1::interface().name,
            zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1::interface().name,
            zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1::interface().name,
        ] {
            if !has(needed) {
                return Err(format!("this desktop can't be captured and controlled: it has no {needed}"));
            }
        }
        let mut desktop = Self { connection, queue, globals, state: State::default() };
        let handle = desktop.queue.handle();
        desktop.state.outputs_manager = desktop.globals.bind(&handle, 1..=3, ()).ok();
        let outputs: Vec<_> = desktop.globals.contents().with_list(|list| {
            list.iter().filter(|one| one.interface == "wl_output").map(|one| (one.name, one.version)).collect()
        });
        for (name, version) in outputs {
            desktop.state.add_output(desktop.globals.registry(), &handle, name, version);
        }
        // They say what they are, and then where.
        desktop.settle()?;
        Ok(desktop)
    }

    /// Everything asked so far is answered.
    pub fn settle(&mut self) -> Result<(), String> {
        self.queue.roundtrip(&mut self.state).map(drop).map_err(lost)
    }

    /// Hears what it says until `deadline`, or something it said.
    pub fn listen(&mut self, deadline: Instant) -> Result<(), String> {
        self.listen_too(deadline, None)
    }

    /// Or until there's something in `other`.
    pub fn listen_too(&mut self, deadline: Instant, other: Option<BorrowedFd>) -> Result<(), String> {
        if self.queue.dispatch_pending(&mut self.state).map_err(lost)? > 0 {
            return Ok(());
        }
        self.queue.flush().map_err(lost)?;
        let Some(reading) = self.queue.prepare_read() else { return Ok(()) };
        let wait = deadline.saturating_duration_since(Instant::now());
        let wait = Timespec { tv_sec: i64::try_from(wait.as_secs()).unwrap_or(1), tv_nsec: wait.subsec_nanos().into() };
        let socket = reading.connection_fd();
        let mut all: Vec<_> = [Some(socket), other].into_iter().flatten().map(|one| PollFd::from_borrowed_fd(one, PollFlags::IN)).collect();
        match poll(&mut all, Some(&wait)) {
            Ok(_) | Err(rustix::io::Errno::INTR) => {}
            Err(error) => return Err(lost(error)),
        }
        if !all[0].revents().is_empty() {
            reading.read().map_err(lost)?;
            self.queue.dispatch_pending(&mut self.state).map_err(lost)?;
        }
        Ok(())
    }

    pub fn bind<T>(&self) -> Result<T, String>
    where
        T: Proxy + 'static,
        State: Dispatch<T, ()>,
    {
        self.globals.bind(&self.queue.handle(), 1..=T::interface().version, ()).map_err(lost)
    }
}

impl State {
    fn add_output(&mut self, registry: &wl_registry::WlRegistry, handle: &QueueHandle<Self>, global: u32, version: u32) {
        let proxy: wl_output::WlOutput = registry.bind(global, version.min(4), handle, ());
        if let Some(manager) = &self.outputs_manager {
            manager.get_xdg_output(&proxy, handle, proxy.clone());
        }
        let (position, size) = ((0, 0), (0, 0));
        self.outputs.push(Output { global, proxy, name: format!("SCREEN{global}"), position, size, turn: Turn::default() });
    }

    fn output(&mut self, proxy: &wl_output::WlOutput) -> Option<&mut Output> {
        self.outputs.iter_mut().find(|output| output.proxy == *proxy)
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        handle: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global { name, interface, version } if interface == "wl_output" => {
                state.add_output(registry, handle, name, version);
            }
            wl_registry::Event::GlobalRemove { name } => state.outputs.retain(|output| output.global != name),
            _ => {}
        }
    }
}

/// What undoes a screen's `transform`.
fn upright(transform: wl_output::Transform) -> Turn {
    let (mirrored, quarters) = match transform {
        wl_output::Transform::_90 => (false, 1),
        wl_output::Transform::_180 => (false, 2),
        wl_output::Transform::_270 => (false, 3),
        wl_output::Transform::Flipped => (true, 0),
        wl_output::Transform::Flipped90 => (true, 1),
        wl_output::Transform::Flipped180 => (true, 2),
        wl_output::Transform::Flipped270 => (true, 3),
        _ => (false, 0),
    };
    Turn { mirrored, quarters }
}

impl Dispatch<wl_output::WlOutput, ()> for State {
    fn event(
        state: &mut Self,
        proxy: &wl_output::WlOutput,
        event: wl_output::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let placed = state.outputs_manager.is_some();
        let Some(output) = state.output(proxy) else { return };
        match event {
            wl_output::Event::Geometry { x, y, transform: WEnum::Value(transform), .. } => {
                output.turn = upright(transform);
                if !placed {
                    output.position = (x, y);
                }
            }
            wl_output::Event::Mode { flags: WEnum::Value(flags), width, height, .. }
                if !placed && flags.contains(wl_output::Mode::Current) =>
            {
                output.size = (width, height);
            }
            wl_output::Event::Name { name } => output.name = name,
            _ => {}
        }
    }
}

impl Dispatch<zxdg_output_v1::ZxdgOutputV1, wl_output::WlOutput> for State {
    fn event(
        state: &mut Self,
        _: &zxdg_output_v1::ZxdgOutputV1,
        event: zxdg_output_v1::Event,
        of: &wl_output::WlOutput,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(output) = state.output(of) else { return };
        match event {
            zxdg_output_v1::Event::LogicalPosition { x, y } => output.position = (x, y),
            zxdg_output_v1::Event::LogicalSize { width, height } => output.size = (width, height),
            _ => {}
        }
    }
}

impl Dispatch<zwlr_screencopy_frame_v1::ZwlrScreencopyFrameV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &zwlr_screencopy_frame_v1::ZwlrScreencopyFrameV1,
        event: zwlr_screencopy_frame_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwlr_screencopy_frame_v1::Event;
        let taking = &mut state.taking;
        match event {
            Event::Buffer { format: WEnum::Value(format), width, height, stride } => {
                taking.buffer = Some((format, width, height, stride));
            }
            Event::BufferDone => taking.offered = true,
            Event::Flags { flags: WEnum::Value(flags) } => {
                taking.upside_down = flags.contains(zwlr_screencopy_frame_v1::Flags::YInvert);
            }
            Event::Ready { .. } => taking.done = Some(true),
            Event::Failed => taking.done = Some(false),
            _ => {}
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn event(
        state: &mut Self,
        seat: &wl_seat::WlSeat,
        event: wl_seat::Event,
        (): &(),
        _: &Connection,
        handle: &QueueHandle<Self>,
    ) {
        // Only to be told the layout. It's an error to ask when there's no
        // keyboard.
        if let wl_seat::Event::Capabilities { capabilities: WEnum::Value(has) } = event
            && has.contains(wl_seat::Capability::Keyboard)
            && !std::mem::replace(&mut state.has_keyboard, true)
        {
            seat.get_keyboard(handle, ());
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for State {
    fn event(
        state: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let wl_keyboard::Event::Keymap { format: WEnum::Value(wl_keyboard::KeymapFormat::XkbV1), fd, size } = event else {
            return;
        };
        if state.layout.is_some() {
            return;
        }
        let mut text = vec![0; size as usize];
        // At an offset: the file may be shared with other programs.
        if std::os::unix::fs::FileExt::read_exact_at(&File::from(fd), &mut text, 0).is_ok() {
            let end = text.iter().position(|byte| *byte == 0).unwrap_or(text.len());
            state.layout = String::from_utf8(text[..end].to_vec()).ok();
        }
    }
}

delegate_noop!(State: ignore wl_buffer::WlBuffer);
delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: wl_shm_pool::WlShmPool);
delegate_noop!(State: zxdg_output_manager_v1::ZxdgOutputManagerV1);
delegate_noop!(State: zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1);
delegate_noop!(State: zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1);
delegate_noop!(State: zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1);
delegate_noop!(State: zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1);
delegate_noop!(State: zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1);

/// Memory to share with the desktop.
pub fn memory(name: &std::ffi::CStr, length: u64) -> Result<File, String> {
    let file = rustix::fs::memfd_create(name, rustix::fs::MemfdFlags::CLOEXEC).map_err(lost)?;
    rustix::fs::ftruncate(file.as_fd(), length).map_err(lost)?;
    Ok(File::from(file))
}

/// Soon enough to notice that it should stop.
pub const PATIENCE: Duration = Duration::from_millis(100);
