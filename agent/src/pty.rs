//! A program on a pseudoterminal of its own, as this user.

use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use rustix::fs::{Mode, OFlags};
use rustix::process::{Pid, Signal, kill_process_group};
use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
use rustix::termios::{InputModes, OptionalActions, Winsize, tcgetattr, tcsetattr, tcsetwinsize};
use tokio::io::unix::AsyncFd;
use tokio::process::{Child, Command};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinSet;

/// The most output in one message.
pub const CHUNK: usize = 16 * 1024;
/// Input a program hasn't read yet; past this, more is dropped.
const MAX_UNREAD_INPUT: usize = 4 * 1024 * 1024;
/// How long a program has to end after its terminal is gone.
const GRACE: Duration = Duration::from_secs(2);
/// What only concerns the agent, or would tell a program it's the service.
const NOT_PASSED_ON: [&str; 9] = [
    "INVOCATION_ID", "JOURNAL_STREAM", "LISTEN_FDNAMES", "LISTEN_FDS", "LISTEN_PID", "MANAGERPID", "NOTIFY_SOCKET",
    "STATE_DIRECTORY", "SYSTEMD_EXEC_PID",
];

#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    Output(Vec<u8>),
    /// Its exit code, or 128 and the signal that ended it, as shells say it.
    /// Nothing comes after it.
    Exited(i32),
}

/// What to run, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    /// A shell.
    pub path: PathBuf,
    /// What it runs, rather than waiting to be told.
    pub command: Option<String>,
    pub home: PathBuf,
}

/// Dropping it hangs up: the program is told its terminal is gone, as when a
/// terminal's window closes, and killed if it doesn't take the hint.
pub struct Pty {
    terminal: Arc<Terminal>,
    input: mpsc::UnboundedSender<Vec<u8>>,
    unread: Arc<AtomicUsize>,
    /// Whether to read on. While not, a program that prints waits.
    flowing: watch::Sender<bool>,
    _open: oneshot::Sender<()>,
}

struct Terminal {
    master: AsyncFd<OwnedFd>,
    size: Mutex<(u16, u16)>,
}

impl Pty {
    /// Starts it on a terminal of `size` (columns, rows). `tell` is awaited
    /// with everything that comes of it.
    pub fn start<F>(
        program: &Program,
        size: (u16, u16),
        tasks: &mut JoinSet<()>,
        tell: impl Fn(Event) -> F + Send + Sync + 'static,
    ) -> io::Result<Self>
    where
        F: Future<Output = ()> + Send,
    {
        let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC)?;
        grantpt(&master)?;
        unlockpt(&master)?;
        let name = ptsname(&master, Vec::new())?;
        let slave = rustix::fs::open(name, OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC, Mode::empty())?;
        let mut modes = tcgetattr(&slave)?;
        modes.input_modes |= InputModes::IUTF8; // backspace takes a whole character
        tcsetattr(&slave, OptionalActions::Now, &modes)?;
        tcsetwinsize(&master, winsize(size))?;
        rustix::io::ioctl_fionbio(&master, true)?;

        let mut command = Command::new(&program.path);
        // A login shell, which reads the user's profile: a service's own
        // environment has next to nothing in it.
        let name = program.path.file_name().unwrap_or_default().to_string_lossy();
        command.arg0(format!("-{name}")).current_dir(&program.home);
        if let Some(line) = &program.command {
            command.arg("-c").arg(line);
        }
        plain_environment(&mut command, &program.home);
        command.env("TERM", "xterm-256color").env("COLORTERM", "truecolor").env("SHELL", &program.path);
        command.stdin(slave.try_clone()?).stdout(slave.try_clone()?).stderr(slave);
        // SAFETY: it runs between fork and exec, where only system calls are
        // allowed, and it's two of them.
        unsafe {
            command.pre_exec(|| {
                rustix::process::setsid()?;
                rustix::process::ioctl_tiocsctty(rustix::stdio::stdin())?;
                Ok(())
            });
        }
        let child = command.spawn()?;
        drop(command); // its copies of the program's side, or the end of it never shows

        // SAFETY: it's owned, so it stays open, and the same one, until dropped.
        let master = unsafe { AsyncFd::register(master) }?;
        let terminal = Arc::new(Terminal { master, size: Mutex::new(size) });
        let (input, typed) = mpsc::unbounded_channel();
        let (flowing, may_read) = watch::channel(true);
        let (open, closed) = oneshot::channel();
        let unread = Arc::new(AtomicUsize::new(0));
        let writer = tokio::spawn(write(Arc::clone(&terminal), typed, Arc::clone(&unread)));
        let reading = Arc::clone(&terminal);
        tasks.spawn(async move {
            run(child, &reading, may_read, closed, tell).await;
            writer.abort();
        });
        Ok(Self { terminal, input, unread, flowing, _open: open })
    }

    pub fn input(&self, data: Vec<u8>) {
        if self.unread.load(Ordering::Relaxed) + data.len() <= MAX_UNREAD_INPUT {
            self.unread.fetch_add(data.len(), Ordering::Relaxed);
            let _ = self.input.send(data); // it's exiting, which is said elsewhere
        }
    }

    pub fn size(&self) -> (u16, u16) {
        self.terminal.size()
    }

    pub fn resize(&self, size: (u16, u16)) {
        *self.terminal.size.lock().unwrap_or_else(PoisonError::into_inner) = size;
        let _ = tcsetwinsize(self.terminal.master.get_ref(), winsize(size));
    }

    pub fn flow(&self, on: bool) {
        self.flowing.send_if_modified(|flowing| std::mem::replace(flowing, on) != on);
    }

    /// Has a full-screen program draw everything again, by changing its
    /// window's size for a moment.
    pub fn redraw(&self) {
        let terminal = Arc::clone(&self.terminal);
        let (columns, rows) = terminal.size();
        let _ = tcsetwinsize(terminal.master.get_ref(), winsize((columns, rows.saturating_sub(1).max(1))));
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let _ = tcsetwinsize(terminal.master.get_ref(), winsize(terminal.size()));
        });
    }
}

impl Terminal {
    fn size(&self) -> (u16, u16) {
        *self.size.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 0 once no program has the terminal any more.
    async fn read(&self, buffer: &mut [u8]) -> usize {
        loop {
            let Ok(mut ready) = self.master.readable().await else { return 0 };
            match ready.try_io(|master| Ok(rustix::io::read(master, &mut *buffer)?)) {
                Ok(Ok(length)) => return length,
                Ok(Err(error)) if error.kind() == io::ErrorKind::Interrupted => {}
                Ok(Err(_)) => return 0, // EIO, how Linux says it
                Err(_would_block) => {}
            }
        }
    }
}

fn winsize((columns, rows): (u16, u16)) -> Winsize {
    Winsize { ws_col: columns, ws_row: rows, ws_xpixel: 0, ws_ypixel: 0 }
}

async fn write(terminal: Arc<Terminal>, mut typed: mpsc::UnboundedReceiver<Vec<u8>>, unread: Arc<AtomicUsize>) {
    while let Some(data) = typed.recv().await {
        let mut rest = data.as_slice();
        while !rest.is_empty() {
            let Ok(mut ready) = terminal.master.writable().await else { return };
            match ready.try_io(|master| Ok(rustix::io::write(master, rest)?)) {
                Ok(Ok(written)) => rest = &rest[written..],
                Ok(Err(error)) if error.kind() == io::ErrorKind::Interrupted => {}
                Ok(Err(_)) => return,
                Err(_would_block) => {}
            }
        }
        unread.fetch_sub(data.len(), Ordering::Relaxed);
    }
}

async fn run<F: Future<Output = ()> + Send>(
    mut child: Child,
    terminal: &Terminal,
    mut may_read: watch::Receiver<bool>,
    mut closed: oneshot::Receiver<()>,
    tell: impl Fn(Event) -> F,
) {
    let group = child.id().and_then(|id| i32::try_from(id).ok()).and_then(Pid::from_raw);
    let mut buffer = vec![0; CHUNK];
    let mut readable = true;
    let status = loop {
        let read = async {
            // An error is the sender gone, and `closed` says that too.
            let _ = may_read.wait_for(|flowing| *flowing).await;
            terminal.read(&mut buffer).await
        };
        tokio::select! {
            biased;
            _ = &mut closed => {
                hang_up(&mut child, group).await;
                return;
            }
            status = child.wait() => break status,
            length = read, if readable => {
                if length == 0 {
                    readable = false; // it closed its terminal, and runs on
                    continue;
                }
                let output = tell(Event::Output(buffer[..length].to_vec()));
                tokio::select! {
                    () = output => {}
                    _ = &mut closed => {
                        hang_up(&mut child, group).await;
                        return;
                    }
                }
            }
        }
    };
    // What it printed last. Something it left in the background can hold the
    // terminal open, and print without end: that's not waited for.
    let rest = async {
        for _ in 0..64 {
            let read = tokio::time::timeout(Duration::from_millis(100), terminal.read(&mut buffer));
            match read.await {
                Ok(length) if length > 0 => tell(Event::Output(buffer[..length].to_vec())).await,
                _ => break,
            }
        }
        tell(Event::Exited(status.map_or(1, exit_code))).await;
    };
    tokio::select! {
        () = rest => {}
        _ = &mut closed => {}
    }
}

/// The agent's own, without what makes it a service.
pub fn plain_environment(command: &mut Command, home: &Path) {
    for variable in NOT_PASSED_ON {
        command.env_remove(variable);
    }
    command.env("HOME", home);
}

/// As shells say it: 128 and the signal, for a program one ended.
pub fn exit_code(status: ExitStatus) -> i32 {
    status.code().or_else(|| status.signal().map(|signal| 128 + signal)).unwrap_or(1)
}

/// The program is still there, so its group is too: nothing else can have
/// taken the number.
async fn hang_up(child: &mut Child, group: Option<Pid>) {
    let send = |signal| group.map(|group| kill_process_group(group, signal));
    send(Signal::HUP);
    send(Signal::CONT); // one that's stopped wouldn't hear it
    if tokio::time::timeout(GRACE, child.wait()).await.is_err() {
        send(Signal::KILL);
        let _ = child.wait().await;
    }
}
