//! Files to and from the machine, between `hawk_client::files` and what Dart
//! knows of them.

use std::fs::File;

use anyhow::{Result, ensure};
use hawk_client::files::{self as client, Local};

use crate::api::{FilesNow, LocalFile, OfferedAccount, Placed, RemoteFile, Transfer, TransferState};

/// For Dart, which has no other whole numbers.
fn signed(bytes: u64) -> i64 {
    i64::try_from(bytes).unwrap_or(i64::MAX)
}

/// One that Android opened for us, and is ours to close.
#[cfg(unix)]
fn from_descriptor(descriptor: i32) -> Result<File> {
    use std::os::fd::FromRawFd;
    ensure!(descriptor >= 0, "the file isn't open");
    // SAFETY: detached by Documents.kt, which gave it to nobody else.
    Ok(unsafe { File::from_raw_fd(descriptor) })
}

#[cfg(not(unix))]
fn from_descriptor(_descriptor: i32) -> Result<File> {
    anyhow::bail!("this system has no file descriptors")
}

pub fn local(file: LocalFile) -> Result<Local> {
    Ok(match file {
        LocalFile::Path(path) => Local::Path(path.into()),
        LocalFile::Descriptor(descriptor) => Local::File(from_descriptor(descriptor)?),
    })
}

pub fn for_dart(now: client::FilesNow) -> FilesNow {
    let client::FilesNow { account, accounts, dir, remote, error, transfers, places } = now;
    FilesNow {
        account,
        accounts: accounts.into_iter().map(|client::OfferedAccount { id, name }| OfferedAccount { id, name }).collect(),
        dir,
        remote: remote
            .into_iter()
            .map(|client::RemoteFile { name, size, modified }| RemoteFile { name, size: signed(size), modified })
            .collect(),
        error,
        transfers: transfers.into_iter().map(transfer).collect(),
        places,
    }
}

fn transfer(from: client::Transfer) -> Transfer {
    let client::Transfer { id, up, name, account, size, moved, state, message, retryable, saved_as, placed } = from;
    Transfer {
        id,
        up,
        name,
        account,
        size: signed(size),
        moved: signed(moved),
        state: match state {
            client::TransferState::Queued => TransferState::Queued,
            client::TransferState::Hashing => TransferState::Hashing,
            client::TransferState::Waiting => TransferState::Waiting,
            client::TransferState::Moving => TransferState::Moving,
            client::TransferState::Interrupted => TransferState::Interrupted,
            client::TransferState::Done => TransferState::Done,
            client::TransferState::Failed => TransferState::Failed,
            client::TransferState::Cancelled => TransferState::Cancelled,
        },
        message,
        retryable,
        saved_as,
        placed: placed.map(|placed| match placed {
            client::Placed::Waiting => Placed::Waiting,
            client::Placed::There => Placed::There,
            client::Placed::Not(why) => Placed::Not(why),
        }),
    }
}
