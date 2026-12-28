//! This same program, started as the signed-in user for what is theirs: their
//! screen (desk.rs) and their files (transfers.rs). The agent is root as a
//! service, and never touches either itself. A helper has none of the
//! machine's keys.
//!
//! They talk over its standard input and output. Both ways: a length of 4
//! bytes, a kind of 1, and that much.

use std::os::fd::{AsFd, BorrowedFd};
use std::process::Stdio;
use std::time::Duration;

use serde::Serialize;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::unix::pipe;
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::time::timeout;

use crate::account::Account;

/// A whole picture of the largest size there is stays well under this.
const MAX_FRAME: usize = 32 << 20;

/// `name` is the subcommand that is its side.
pub fn start(account: &Account, name: &str) -> std::io::Result<(Child, ChildStdin, ChildStdout)> {
    // Whatever has become of the file since this started.
    let mut command = Command::new("/proc/self/exe");
    account.enter(&mut command);
    if let Some(journal) = std::env::var_os("JOURNAL_STREAM") {
        command.env("JOURNAL_STREAM", journal);
    }
    command.arg(name).stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut child = command.spawn()?;
    let (to, from) = (child.stdin.take().expect("it's piped"), child.stdout.take().expect("it's piped"));
    let _ = rustix::pipe::fcntl_setpipe_size(from.as_fd(), 1 << 20);
    Ok((child, to, from))
}

/// It ends by itself once nobody talks to it.
pub async fn finish(mut child: Child) {
    if timeout(Duration::from_secs(3), child.wait()).await.is_err() {
        let _ = child.kill().await;
    }
}

/// The helper's own ends.
pub fn pipes() -> Result<(pipe::Receiver, pipe::Sender), String> {
    let failed = |error: std::io::Error| format!("this is for the agent itself to start: {error}");
    let own = |stream: BorrowedFd| Ok(rustix::io::fcntl_dupfd_cloexec(stream, 3)?);
    let from = own(rustix::stdio::stdin()).and_then(pipe::Receiver::from_owned_fd).map_err(failed)?;
    let to = own(rustix::stdio::stdout()).and_then(pipe::Sender::from_owned_fd).map_err(failed)?;
    Ok((from, to))
}

pub async fn write_frame(to: &mut (impl AsyncWrite + Unpin), kind: u8, frame: &[u8]) -> std::io::Result<()> {
    let length = u32::try_from(frame.len()).unwrap_or(u32::MAX).to_le_bytes();
    to.write_all(&[&length[..], &[kind]].concat()).await?;
    to.write_all(frame).await
}

/// None at the end, or once it makes no sense.
pub async fn read_frame(from: &mut (impl AsyncRead + Unpin)) -> Option<(u8, Vec<u8>)> {
    let mut head = [0; 5];
    from.read_exact(&mut head).await.ok()?;
    let [length @ .., kind] = head;
    let length = usize::try_from(u32::from_le_bytes(length)).ok().filter(|length| *length <= MAX_FRAME)?;
    let mut frame = vec![0; length];
    from.read_exact(&mut frame).await.ok()?;
    Some((kind, frame))
}

pub fn json(value: &impl Serialize) -> Vec<u8> {
    serde_json::to_vec(value).expect("it's plain data")
}
