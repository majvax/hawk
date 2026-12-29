//! Files, the machine's side of dashboard/src/transfer/fileTransfers.ts. The
//! messages, and what they mean, are in agent/windows/service/files.hpp:
//! change them together. This runs as the user whose files they are
//! (transfers.rs).
//!
//! Viewers send files into one folder, and fetch them from it. Nothing
//! outside it is ever named, listed, read or written. There's no dropping
//! them where they're let go on the screen, as there is on Windows.

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use hawk_client::crypto::{Sha256, from_base64, sha256, to_base64};
use rustix::fs::{CWD, OFlags, RenameFlags, renameat_with};
use rustix::io::Errno;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::access::unix_seconds;
use crate::hub::Message;
use crate::shells::Reply;
use crate::unpack::Unpack;

pub mod op {
    pub const LIST: u8 = 1;
    pub const OFFER: u8 = 2;
    pub const CHUNK: u8 = 3;
    pub const FETCH: u8 = 4;
    pub const ACK: u8 = 5;
    pub const CANCEL: u8 = 6;
    pub const AIM: u8 = 7;
    pub const DROP: u8 = 8;
    pub const LISTING: u8 = 17;
    pub const ACCEPTED: u8 = 18;
    pub const PROGRESS: u8 = 19;
    pub const DONE: u8 = 20;
    pub const META: u8 = 21;
    pub const DATA: u8 = 22;
    pub const ERROR: u8 = 23;
}

const CHUNK: usize = 64 * 1024;
/// Sent and not yet acknowledged, for each download.
const WINDOW: u64 = 8 * CHUNK as u64;
/// Transfers one viewer may have going each way, and everyone together.
const MAX_PER_VIEWER: usize = 2;
const MAX_TRANSFERS: usize = 6;
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(20);
/// What arrived of it stays, for when it's offered again.
const UPLOAD_TIMEOUT: Duration = Duration::from_secs(2 * 60);
/// What nobody came back for goes when the folder is next listed.
const STALE: i64 = 7 * 24 * 60 * 60;
/// The listing has to fit one message's header.
const MAX_LISTING: usize = 60 * 1024;
const MAX_LISTED: usize = 1000;
/// Messages waiting for the connection: a slow one slows the reading down.
pub const QUEUE: usize = 4;

/// What's still arriving: never listed, sent, or named by a viewer.
const PARTIAL: &str = ".hawk-";
const PARTIAL_END: &str = ".part";
pub const UNPACKING_END: &str = ".dir";
/// Of the 255 bytes a name may have, with room for " (999)".
const MAX_NAME: usize = 200;

/// Where they go, and how large they may be.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    /// As the config has it: `~/` is the user's home, and nothing is
    /// [`default_folder`].
    pub folder: String,
    pub max_size: u64,
}

/// What `said` is for the user this runs as.
fn folder(said: &str) -> PathBuf {
    let home = std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from);
    match said.strip_prefix("~/") {
        _ if said.is_empty() => default_folder(&home),
        Some(rest) => home.join(rest),
        None => PathBuf::from(said),
    }
}

/// `Hawk` in the user's downloads, which `user-dirs.dirs` says where are.
fn default_folder(home: &Path) -> PathBuf {
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|path| path.is_absolute());
    let config = config.unwrap_or_else(|| home.join(".config")).join("user-dirs.dirs");
    let said = fs::read_to_string(config).unwrap_or_default();
    downloads(&said, home).unwrap_or_else(|| home.join("Downloads")).join("Hawk")
}

fn downloads(said: &str, home: &Path) -> Option<PathBuf> {
    let value = said.lines().find_map(|line| line.trim().strip_prefix("XDG_DOWNLOAD_DIR="))?;
    let value = value.trim().strip_prefix('"')?.strip_suffix('"')?;
    match value.strip_prefix("$HOME") {
        Some(rest) => Some(home.join(rest.trim_start_matches('/'))),
        None => Some(PathBuf::from(value)).filter(|path| path.is_absolute()),
    }
}

enum Ask {
    /// A new connection, whose viewers have nothing to do with the last one's.
    Connected(mpsc::Sender<Reply>),
    Message { viewer: u64, who: String, message: Message },
    Gone(u64),
}

/// Does its work on a thread of its own: hashing a large file takes a while.
pub struct Local {
    asks: Sender<Ask>,
}

impl Local {
    pub fn start(settings: Settings) -> Self {
        let (asks, asked) = channel();
        std::thread::spawn(move || Worker::new(settings).run(&asked));
        Self { asks }
    }

    /// Where the answers to this connection's viewers come from.
    pub fn connect(&self) -> mpsc::Receiver<Reply> {
        let (tell, told) = mpsc::channel(QUEUE);
        let _ = self.asks.send(Ask::Connected(tell));
        told
    }

    /// `who` is for the log.
    pub fn handle(&self, viewer: u64, who: String, message: Message) {
        let _ = self.asks.send(Ask::Message { viewer, who, message });
    }

    /// Their transfers stop. What arrived of a file is kept, so offering it
    /// again goes on from there.
    pub fn drop_viewer(&self, viewer: u64) {
        let _ = self.asks.send(Ask::Gone(viewer));
    }
}

/// A viewer, and the id they gave the transfer.
type Key = (u64, String);

struct Upload {
    who: String,
    partial: PathBuf,
    name: String,
    /// Packed (unpack.rs).
    folder: bool,
    size: u64,
    received: u64,
    hash: Vec<u8>,
    file: File,
    heard: Instant,
}

struct Download {
    file: File,
    size: u64,
    sent: u64,
    acked: u64,
    heard: Instant,
}

/// Goes on without its viewer, who may be gone when it's over.
struct Unpacking {
    tell: mpsc::Sender<Reply>,
    unpack: Unpack,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Header {
    id: String,
    name: String,
    size: u64,
    sha256: String,
    folder: bool,
    offset: u64,
    received: u64,
    /// Whose files they are and whose they could be, for the listing to say:
    /// the agent's words, not the viewer's.
    account: Value,
    accounts: Value,
}

struct Worker {
    folder: PathBuf,
    max_size: u64,
    tell: Option<mpsc::Sender<Reply>>,
    uploads: HashMap<Key, Upload>,
    downloads: HashMap<Key, Download>,
    unpacking: HashMap<Key, Unpacking>,
}

impl Worker {
    fn new(settings: Settings) -> Self {
        Self {
            folder: folder(&settings.folder),
            max_size: settings.max_size,
            tell: None,
            uploads: HashMap::new(),
            downloads: HashMap::new(),
            unpacking: HashMap::new(),
        }
    }

    fn run(mut self, asked: &Receiver<Ask>) {
        loop {
            let first = if !self.unpacking.is_empty() {
                asked.recv_timeout(Duration::from_millis(50))
            } else if !self.uploads.is_empty() || !self.downloads.is_empty() {
                asked.recv_timeout(Duration::from_millis(500))
            } else {
                asked.recv().map_err(|_| RecvTimeoutError::Disconnected)
            };
            match first {
                Ok(ask) => {
                    self.on_ask(ask);
                    while let Ok(ask) = asked.try_recv() {
                        self.on_ask(ask);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            self.pump();
            self.name_folders();
            self.expire();
        }
    }

    fn on_ask(&mut self, ask: Ask) {
        match ask {
            Ask::Connected(tell) => {
                self.uploads.clear();
                self.downloads.clear();
                self.tell = Some(tell);
            }
            Ask::Gone(viewer) => {
                self.uploads.retain(|key, _| key.0 != viewer);
                self.downloads.retain(|key, _| key.0 != viewer);
            }
            Ask::Message { viewer, who, message } => self.serve(viewer, who, &message),
        }
    }

    /// Whether the connection is still there to take it.
    fn reply(&self, viewer: u64, op: u8, header: &Value, data: Vec<u8>) -> bool {
        let message = Message { op, header: header.to_string().into_bytes(), data };
        self.tell.as_ref().is_some_and(|tell| tell.blocking_send((viewer, message)).is_ok())
    }

    fn serve(&mut self, viewer: u64, who: String, message: &Message) {
        let Ok(header) = serde_json::from_slice::<Header>(&message.header) else { return };
        let id = &header.id;
        let named = !id.is_empty() && id.len() <= 40 && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-');
        if message.op != op::LIST && !named {
            return;
        }
        let key = (viewer, header.id.clone());
        let done = match message.op {
            op::LIST => self.list(viewer, &header),
            op::OFFER => self.offer(&key, who, &header),
            op::CHUNK => self.chunk(&key, &header, &message.data),
            op::FETCH => self.fetch(&key, &who, &header),
            op::ACK => {
                self.ack(&key, header.received);
                Ok(())
            }
            op::CANCEL => {
                self.cancel(&key);
                Ok(())
            }
            // The listing says it can't; this one didn't listen.
            op::AIM => Err("this machine can't have files dropped on its screen".to_owned()),
            op::DROP => Ok(()),
            _ => return,
        };
        if let Err(why) = done {
            self.fail(&key, &why);
        }
    }

    fn fail(&self, (viewer, id): &Key, why: &str) {
        tracing::info!("files: viewer {viewer}: {why}");
        self.reply(*viewer, op::ERROR, &json!({ "id": id, "message": why }), Vec::new());
    }

    /// The folder, made if it isn't there.
    fn folder(&self) -> Result<&Path, String> {
        let folder = &self.folder;
        match fs::create_dir_all(folder) {
            Ok(()) => Ok(folder),
            Err(error) => {
                tracing::warn!("files: {}: {error}", folder.display());
                Err("the machine's drop folder isn't available".to_owned())
            }
        }
    }

    fn list(&self, viewer: u64, header: &Header) -> Result<(), String> {
        let folder = self.folder()?;
        let mut files = Vec::new();
        let now = unix_seconds();
        for entry in fs::read_dir(folder).map_err(because("read the drop folder"))?.flatten() {
            // Not what a link leads to.
            let (Ok(about), Ok(name)) = (entry.metadata(), entry.file_name().into_string()) else { continue };
            if name.starts_with(PARTIAL) {
                if now - about.mtime() > STALE {
                    if about.is_dir() && name.ends_with(UNPACKING_END) {
                        let _ = fs::remove_dir_all(entry.path());
                    } else if about.is_file() && name.ends_with(PARTIAL_END) {
                        let _ = fs::remove_file(entry.path());
                    }
                }
            } else if about.is_file() {
                files.push((about.mtime().max(0), name, about.len()));
            }
        }
        files.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        files.truncate(MAX_LISTED);
        let mut listing = json!({ "dir": folder.to_string_lossy(), "places": false, "folders": true });
        listing["account"] = header.account.clone();
        listing["accounts"] = header.accounts.clone();
        loop {
            let shown = files.iter().map(|(modified, name, size)| json!({ "name": name, "size": size, "modified": modified }));
            listing["files"] = shown.collect();
            if files.is_empty() || listing.to_string().len() <= MAX_LISTING {
                break;
            }
            files.truncate(files.len() * 3 / 4);
        }
        self.reply(viewer, op::LISTING, &listing, Vec::new());
        Ok(())
    }

    /// Why another transfer can't start.
    fn full(&self, viewer: u64, upwards: bool) -> Result<(), String> {
        let theirs = |key: &&Key| key.0 == viewer;
        let theirs = if upwards {
            self.uploads.keys().chain(self.unpacking.keys()).filter(theirs).count()
        } else {
            self.downloads.keys().filter(theirs).count()
        };
        let all = self.uploads.len() + self.downloads.len() + self.unpacking.len();
        if theirs >= MAX_PER_VIEWER || all >= MAX_TRANSFERS {
            return Err("too many transfers at once; wait for one to finish".to_owned());
        }
        Ok(())
    }

    fn offer(&mut self, key: &Key, who: String, header: &Header) -> Result<(), String> {
        // Offered again: it starts over, from what already arrived.
        self.uploads.remove(key);
        self.unpacking.remove(key);
        let most = self.max_size;
        if header.size > most {
            return Err(format!("that's more than the {most} bytes this machine takes"));
        }
        let hash = from_base64(&header.sha256).ok().filter(|hash| hash.len() == 32).ok_or("malformed offer")?;
        self.full(key.0, true)?;
        let folder = self.folder()?;

        // Named by what's in it, so the same file offered again (after a
        // dropped connection, from another tab) finds what already arrived.
        let tag = sha256(&[hash.as_slice(), &header.size.to_be_bytes()].concat());
        let tag: String = tag[..16].iter().map(|byte| format!("{byte:02x}")).collect();
        let partial = folder.join(format!("{PARTIAL}{tag}{PARTIAL_END}"));
        if self.uploads.values().any(|upload| upload.partial == partial)
            || self.unpacking.values().any(|unpacking| unpacking.unpack.packed == partial)
        {
            return Err("this file is already being sent".to_owned());
        }
        let prepare = || {
            let mut file = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .custom_flags(flags(OFlags::NOFOLLOW | OFlags::NONBLOCK))
                .open(&partial)?;
            let about = file.metadata()?;
            if !about.is_file() {
                return Err(ErrorKind::AlreadyExists.into());
            }
            let offset = if about.len() > header.size { 0 } else { about.len() };
            file.set_len(offset)?;
            file.seek(SeekFrom::Start(offset))?;
            Ok((file, offset))
        };
        let (file, received) = prepare().map_err(because("create the file"))?;
        let name = safe_name(&header.name);
        if received > 0 {
            tracing::info!("files: viewer {} ({who}) resumes {name:?} at {received} of {} bytes", key.0, header.size);
        }
        let upload = Upload {
            who,
            partial,
            name,
            folder: header.folder,
            size: header.size,
            received,
            hash,
            file,
            heard: Instant::now(),
        };
        self.uploads.insert(key.clone(), upload);
        self.reply(key.0, op::ACCEPTED, &json!({ "id": key.1, "offset": received }), Vec::new());
        if received == header.size { self.finish(key) } else { Ok(()) }
    }

    fn chunk(&mut self, key: &Key, header: &Header, data: &[u8]) -> Result<(), String> {
        // Cancelled, or timed out: the viewer offers it again.
        let Some(upload) = self.uploads.get_mut(key) else { return Ok(()) };
        let length = data.len() as u64;
        let written = if header.offset != upload.received || data.len() > CHUNK || length > upload.size - upload.received {
            Err("a piece arrived out of place; send the file again to resume".to_owned())
        } else {
            upload.file.write_all(data).map_err(because("save the file"))
        };
        if let Err(why) = written {
            self.uploads.remove(key);
            return Err(why);
        }
        upload.received += length;
        upload.heard = Instant::now();
        let (received, size) = (upload.received, upload.size);
        self.reply(key.0, op::PROGRESS, &json!({ "id": key.1, "received": received }), Vec::new());
        if received == size { self.finish(key) } else { Ok(()) }
    }

    /// Everything arrived: checks it's what was offered, and names it.
    fn finish(&mut self, key: &Key) -> Result<(), String> {
        let Some(mut upload) = self.uploads.remove(key) else { return Ok(()) };
        let hash = hash(&mut upload.file).map_err(because("read what arrived"))?;
        if hash.as_slice() != upload.hash {
            let _ = fs::remove_file(&upload.partial);
            return Err("the file didn't arrive intact; send it again".to_owned());
        }
        let what = if upload.folder { "the folder " } else { "" };
        tracing::info!("files: viewer {} ({}) sent {what}{:?} ({} bytes)", key.0, upload.who, upload.name, upload.size);
        if upload.folder {
            if let Some(tell) = self.tell.clone() {
                let unpack = Unpack::start(self.folder.clone(), upload.partial, upload.name);
                self.unpacking.insert(key.clone(), Unpacking { tell, unpack });
            }
            return Ok(());
        }
        let name = give_name(&upload.partial, &self.folder, &upload.name, false).map_err(because("save the file"))?;
        self.reply(key.0, op::DONE, &json!({ "id": key.1, "name": name }), Vec::new());
        Ok(())
    }

    fn fetch(&mut self, key: &Key, who: &str, header: &Header) -> Result<(), String> {
        const NONE: &str = "no such file";
        // Asked again: from where they say.
        self.downloads.remove(key);
        // A name in this folder, and none of the partial files.
        let name = header.name.as_str();
        if name.is_empty() || name.contains(['/', '\0']) || matches!(name, "." | "..") || name.starts_with(PARTIAL) {
            return Err(NONE.to_owned());
        }
        self.full(key.0, false)?;
        // Not through a link, nor waiting for whoever writes to a pipe.
        let mut file = OpenOptions::new()
            .read(true)
            .custom_flags(flags(OFlags::NOFOLLOW | OFlags::NONBLOCK))
            .open(self.folder()?.join(name))
            .map_err(|error| if error.kind() == ErrorKind::PermissionDenied { "the machine's user can't read that file" } else { NONE })?;
        let about = file.metadata().map_err(|_| NONE)?;
        if !about.is_file() {
            return Err(NONE.to_owned());
        }
        let (size, most) = (about.len(), self.max_size);
        if size > most {
            return Err(format!("that's more than the {most} bytes this machine sends"));
        }
        if header.offset > size {
            return Err("the file changed since; download it again".to_owned());
        }
        let hash = hash(&mut file).and_then(|hash| file.seek(SeekFrom::Start(header.offset)).map(|_| hash));
        let hash = hash.map_err(because("read the file"))?;
        if header.offset == 0 {
            tracing::info!("files: viewer {} ({who}) fetches {name:?} ({size} bytes)", key.0);
        }
        self.reply(key.0, op::META, &json!({ "id": key.1, "size": size, "sha256": to_base64(&hash) }), Vec::new());
        if header.offset < size {
            let (sent, acked) = (header.offset, header.offset);
            self.downloads.insert(key.clone(), Download { file, size, sent, acked, heard: Instant::now() });
        }
        Ok(())
    }

    fn ack(&mut self, key: &Key, received: u64) {
        let Some(download) = self.downloads.get_mut(key) else { return };
        download.acked = received.clamp(download.acked, download.sent);
        download.heard = Instant::now();
        if download.acked == download.size {
            self.downloads.remove(key);
        }
    }

    fn cancel(&mut self, key: &Key) {
        if let Some(upload) = self.uploads.remove(key) {
            let _ = fs::remove_file(&upload.partial);
            tracing::info!("files: viewer {} cancelled sending {:?}", key.0, upload.name);
        }
        if let Some(unpacking) = self.unpacking.remove(key) {
            let _ = fs::remove_file(&unpacking.unpack.packed);
        }
        self.downloads.remove(key);
    }

    /// Keeps every download's window full.
    fn pump(&mut self) {
        let mut downloads = std::mem::take(&mut self.downloads);
        downloads.retain(|key, download| {
            while download.sent < download.size && download.sent - download.acked < WINDOW {
                let length = (download.size - download.sent).min(CHUNK as u64);
                let mut data = vec![0; usize::try_from(length).unwrap_or(CHUNK)];
                if download.file.read_exact(&mut data).is_err() {
                    self.fail(key, "the file changed while it was being sent");
                    return false;
                }
                if !self.reply(key.0, op::DATA, &json!({ "id": key.1, "offset": download.sent }), data) {
                    return false;
                }
                download.sent += length;
            }
            true
        });
        self.downloads = downloads;
    }

    /// Tells viewers what the folders that are unpacked are called.
    fn name_folders(&mut self) {
        self.unpacking.retain(|(viewer, id), Unpacking { tell, unpack }| {
            let Some(result) = unpack.result() else { return true };
            let (op, header) = match result {
                Ok(name) => (op::DONE, json!({ "id": id, "name": name })),
                Err(why) => {
                    tracing::info!("files: viewer {viewer}: {why}");
                    (op::ERROR, json!({ "id": id, "message": why }))
                }
            };
            let _ = tell.blocking_send((*viewer, Message { op, header: header.to_string().into_bytes(), data: Vec::new() }));
            false
        });
    }

    fn expire(&mut self) {
        self.uploads.retain(|_, upload| upload.heard.elapsed() < UPLOAD_TIMEOUT);
        let stalled = |download: &Download| download.sent > download.acked && download.heard.elapsed() > DOWNLOAD_TIMEOUT;
        let stalled: Vec<Key> =
            self.downloads.iter().filter(|(_, download)| stalled(download)).map(|(key, _)| key.clone()).collect();
        for key in stalled {
            self.downloads.remove(&key);
            self.fail(&key, "the download stalled; retry to resume it");
        }
    }
}

fn flags(flags: OFlags) -> i32 {
    flags.bits().cast_signed()
}

/// What to tell a viewer when `what` failed.
pub fn because(what: &str) -> impl Fn(io::Error) -> String {
    move |error| match error.kind() {
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => "the machine's disk is full".to_owned(),
        _ => format!("couldn't {what}: {error}"),
    }
}

/// Of the whole file, wherever it was read to.
fn hash(file: &mut File) -> io::Result<[u8; 32]> {
    file.seek(SeekFrom::Start(0))?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 1024 * 1024];
    loop {
        match file.read(&mut buffer)? {
            0 => return Ok(hash.finish()),
            read => hash.update(&buffer[..read]),
        }
    }
}

/// A name that can only ever mean something in the folder itself: the last
/// part of a path, without control characters, and never a partial file's.
pub fn safe_name(name: &str) -> String {
    let name = name.rsplit('/').next().unwrap_or_default();
    let name: String = name.chars().map(|c| if c.is_control() { '_' } else { c }).collect();
    let name = match name.trim() {
        "" | "." | ".." => "file",
        name => name,
    };
    let name = if name.starts_with(PARTIAL) { format!("_{name}") } else { name.to_owned() };
    if name.len() <= MAX_NAME {
        return name;
    }
    let (stem, extension) = split(&name);
    let (stem, extension) = if extension.len() <= 16 { (stem, extension) } else { (name.as_str(), "") };
    let stem = &stem[..stem.floor_char_boundary(MAX_NAME - extension.len())];
    format!("{}{extension}", stem.trim_end())
}

/// "name" and ".ext".
fn split(name: &str) -> (&str, &str) {
    name.rfind('.').filter(|dot| *dot > 0).map_or((name, ""), |dot| name.split_at(dot))
}

/// "name.ext", "name (1).ext", "name (2).ext"...
pub fn names(name: &str, folder: bool) -> impl Iterator<Item = String> {
    // A folder's name has no extension, dots or not.
    let (stem, extension) = if folder { (name, "") } else { split(name) };
    std::iter::once(name.to_owned()).chain((1..1000).map(move |n| format!("{stem} ({n}){extension}")))
}

/// Moves it to the first of its names that's free, and says which.
pub fn give_name(from: &Path, folder: &Path, name: &str, is_folder: bool) -> io::Result<String> {
    for name in names(name, is_folder) {
        let to = folder.join(&name);
        let moved = match renameat_with(CWD, from, CWD, &to, RenameFlags::NOREPLACE) {
            // Not every file system can, such as some of those on a network.
            Err(Errno::INVAL | Errno::NOSYS | Errno::OPNOTSUPP) => match to.symlink_metadata() {
                Ok(_) => Err(ErrorKind::AlreadyExists.into()),
                Err(_) => fs::rename(from, &to),
            },
            moved => moved.map_err(io::Error::from),
        };
        match moved {
            Ok(()) => return Ok(name),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::other("too many have that name"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::tests::Scratch;
    use std::os::unix::fs::symlink;

    /// The worker, a folder of its own, and a viewer's side of it.
    struct Setting {
        scratch: Scratch,
        files: Local,
        told: mpsc::Receiver<Reply>,
    }

    impl Setting {
        fn new(name: &str) -> Self {
            let scratch = Scratch::new(name);
            let files = Local::start(Settings { folder: scratch.0.join("drop").to_string_lossy().into_owned(), max_size: 10_000_000 });
            let told = files.connect();
            Self { scratch, files, told }
        }

        fn path(&self, name: &str) -> PathBuf {
            self.scratch.0.join("drop").join(name)
        }

        fn ask(&self, viewer: u64, op: u8, header: &Value, data: &[u8]) {
            let message = Message { op, header: header.to_string().into_bytes(), data: data.to_vec() };
            self.files.handle(viewer, "AB12".into(), message);
        }

        fn next(&mut self) -> (u8, Value, Vec<u8>) {
            let (_, message) = self.told.blocking_recv().unwrap();
            (message.op, serde_json::from_slice(&message.header).unwrap(), message.data)
        }

        /// What it's refused with.
        fn error(&mut self) -> String {
            let (op, header, _) = self.next();
            assert_eq!(op, op::ERROR, "{header}");
            header["message"].as_str().unwrap().to_owned()
        }

        fn offer(&self, id: &str, name: &str, contents: &[u8], folder: bool) {
            let hash = to_base64(&sha256(contents));
            let offer = json!({ "id": id, "name": name, "size": contents.len(), "sha256": hash, "folder": folder });
            self.ask(1, op::OFFER, &offer, b"");
        }

        /// Sends it from where the machine says, and gives back the answer.
        fn send(&mut self, id: &str, name: &str, contents: &[u8], folder: bool) -> (u8, Value) {
            self.offer(id, name, contents, folder);
            let (op, accepted, _) = self.next();
            assert_eq!(op, op::ACCEPTED, "{accepted}");
            let mut offset = usize::try_from(accepted["offset"].as_u64().unwrap()).unwrap();
            for piece in contents[offset..].chunks(CHUNK) {
                self.ask(1, op::CHUNK, &json!({ "id": id, "offset": offset }), piece);
                offset += piece.len();
                assert_eq!(self.next(), (op::PROGRESS, json!({ "id": id, "received": offset }), vec![]));
            }
            let (op, header, _) = self.next();
            (op, header)
        }

        fn listed(&mut self) -> Vec<String> {
            self.ask(1, op::LIST, &json!({}), b"");
            let (op, listing, _) = self.next();
            assert_eq!((op, &listing["places"], &listing["folders"]), (op::LISTING, &json!(false), &json!(true)));
            listing["files"].as_array().unwrap().iter().map(|file| file["name"].as_str().unwrap().to_owned()).collect()
        }

        fn inside(&self) -> Vec<String> {
            let names = fs::read_dir(self.path("")).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap());
            let mut names: Vec<_> = names.collect();
            names.sort();
            names
        }
    }

    #[test]
    fn the_config_can_name_a_folder_in_whoevers_home() {
        let home = std::env::var("HOME").unwrap();
        assert_eq!(folder("~/In here"), Path::new(&home).join("In here"));
        assert_eq!(folder("/srv/drop"), Path::new("/srv/drop"));
        assert!(folder("").starts_with("/") && folder("").ends_with("Hawk"));
    }

    fn pack(index: &Value, contents: &[u8]) -> Vec<u8> {
        let index = index.to_string();
        [&(index.len() as u64).to_le_bytes(), index.as_bytes(), contents].concat()
    }

    fn noise(length: usize) -> Vec<u8> {
        (0..length).map(|at| u8::try_from(at * 31 % 251).unwrap()).collect()
    }

    #[test]
    fn a_file_arrives_under_a_name_that_is_free() {
        let mut setting = Setting::new("files-send");
        let contents = noise(3 * CHUNK + 17);
        for (id, saved) in [("a", "a photo.png"), ("b", "a photo (1).png"), ("c", "a photo (2).png")] {
            assert_eq!(setting.send(id, "a photo.png", &contents, false), (op::DONE, json!({ "id": id, "name": saved })));
            assert_eq!(fs::read(setting.path(saved)).unwrap(), contents);
        }
        assert_eq!(setting.send("d", "empty", b"", false).0, op::DONE);
        assert_eq!(setting.inside(), ["a photo (1).png", "a photo (2).png", "a photo.png", "empty"]);
    }

    #[test]
    fn a_file_goes_on_from_what_arrived_before() {
        let mut setting = Setting::new("files-resume");
        let contents = noise(2 * CHUNK);
        setting.offer("a", "film", &contents, false);
        assert_eq!(setting.next().1["offset"], 0);
        setting.ask(1, op::CHUNK, &json!({ "id": "a", "offset": 0 }), &contents[..CHUNK]);
        setting.next();
        setting.offer("b", "film", &contents, false);
        assert_eq!(setting.error(), "this file is already being sent");
        assert!(setting.listed().is_empty(), "what's still arriving isn't shown");
        // The connection drops, and comes back.
        setting.told = setting.files.connect();
        setting.offer("b", "film", &contents, false);
        assert_eq!(setting.next().1, json!({ "id": "b", "offset": CHUNK }));
        setting.ask(1, op::CHUNK, &json!({ "id": "b", "offset": 0 }), &contents[..CHUNK]);
        assert!(setting.error().contains("out of place"));
        assert_eq!(setting.send("c", "film", &contents, false).0, op::DONE);
        assert_eq!(fs::read(setting.path("film")).unwrap(), contents);
        // Cancelled, nothing is left of it.
        setting.offer("d", "other", &contents[1..], false);
        setting.next();
        setting.ask(1, op::CANCEL, &json!({ "id": "d" }), b"");
        setting.listed();
        assert_eq!(setting.inside(), ["film"]);
    }

    #[test]
    fn what_is_not_what_was_offered_is_thrown_away() {
        let mut setting = Setting::new("files-hash");
        let offer = json!({ "id": "a", "name": "x", "size": 3, "sha256": to_base64(&sha256(b"abc")) });
        setting.ask(1, op::OFFER, &offer, b"");
        setting.next();
        setting.ask(1, op::CHUNK, &json!({ "id": "a", "offset": 0 }), b"abd");
        assert_eq!(setting.next().0, op::PROGRESS);
        assert!(setting.error().contains("didn't arrive intact"));
        assert!(setting.inside().is_empty());

        let mut large = offer.clone();
        large["size"] = json!(10_000_001);
        setting.ask(1, op::OFFER, &large, b"");
        assert!(setting.error().contains("more than the 10000000 bytes"));
        let mut malformed = offer.clone();
        malformed["sha256"] = json!("AAAA");
        setting.ask(1, op::OFFER, &malformed, b"");
        assert_eq!(setting.error(), "malformed offer");
        // An id that isn't one has no answer: the next is the listing's.
        setting.ask(1, op::OFFER, &json!({ "id": "../a" }), b"");
        assert!(setting.listed().is_empty());
    }

    #[test]
    fn only_a_few_go_at_once() {
        let mut setting = Setting::new("files-limits");
        for id in ["a", "b"] {
            setting.offer(id, id, id.as_bytes(), false);
            assert_eq!(setting.next().0, op::ACCEPTED);
        }
        setting.offer("c", "c", b"c", false);
        assert!(setting.error().contains("too many transfers"));
        // Whoever left takes none of the room.
        setting.files.drop_viewer(1);
        assert_eq!(setting.send("c", "c", b"c", false).0, op::DONE);
    }

    #[test]
    fn a_file_is_fetched_in_a_window() {
        let mut setting = Setting::new("files-fetch");
        setting.listed();
        let contents = noise(10 * CHUNK + 5);
        fs::write(setting.path("out: \"put\"?.bin"), &contents).unwrap();
        assert_eq!(setting.listed(), ["out: \"put\"?.bin"]);
        setting.ask(1, op::FETCH, &json!({ "id": "a", "name": "out: \"put\"?.bin", "offset": 5 }), b"");
        let meta = json!({ "id": "a", "size": contents.len(), "sha256": to_base64(&sha256(&contents)) });
        assert_eq!(setting.next(), (op::META, meta, vec![]));
        let mut got = contents[..5].to_vec();
        for _ in 0..8 {
            let (op, header, data) = setting.next();
            assert_eq!((op, header["offset"].as_u64()), (op::DATA, Some(got.len() as u64)));
            got.extend(data);
        }
        // No more until it's told those came: the listing is next.
        assert_eq!(setting.listed().len(), 1);
        while got.len() < contents.len() {
            setting.ask(1, op::ACK, &json!({ "id": "a", "received": got.len() }), b"");
            let room = (contents.len() - got.len()).min(8 * CHUNK).div_ceil(CHUNK);
            for _ in 0..room {
                got.extend(setting.next().2);
            }
        }
        assert!(got == contents);
    }

    #[test]
    fn nothing_outside_the_folder_can_be_fetched() {
        let mut setting = Setting::new("files-outside");
        setting.listed();
        let secret = setting.scratch.0.join("secret");
        fs::write(&secret, "secret").unwrap();
        symlink(&secret, setting.path("link")).unwrap();
        fs::create_dir(setting.path("folder")).unwrap();
        fs::write(setting.path(".hawk-0.part"), "half").unwrap();
        rustix::fs::mknodat(CWD, setting.path("pipe"), rustix::fs::FileType::Fifo, rustix::fs::Mode::RUSR, 0).unwrap();
        assert!(setting.listed().is_empty());
        let absolute = secret.to_str().unwrap();
        for name in ["../secret", absolute, "link", "folder", "pipe", ".hawk-0.part", "..", ".", "", "gone", "a\0b"] {
            setting.ask(1, op::FETCH, &json!({ "id": "a", "name": name }), b"");
            assert_eq!(setting.error(), "no such file", "{name:?}");
        }
        // Nor written: not where a path leads, nor through a link.
        for (name, saved) in [("../../up", "up"), ("/tmp/up", "up (1)")] {
            assert_eq!(setting.send("b", name, name.as_bytes(), false).1["name"], saved);
        }
        assert_eq!(setting.send("c", "link", b"new", false).1["name"], "link (1)");
        assert_eq!(fs::read(&secret).unwrap(), b"secret");
    }

    #[test]
    fn a_folder_arrives_whole() {
        let mut setting = Setting::new("files-folder");
        let index = json!([{ "path": "a.txt", "size": 5 }, { "path": "sub/deep/b", "size": 3 }, { "path": "empty" },
                           { "path": "sub/a\u{7}", "size": 0 }, { "path": "sub/a_", "size": 1 }]);
        let packed = pack(&index, b"hellobyex");
        for saved in ["My folder v1.2", "My folder v1.2 (1)"] {
            assert_eq!(setting.send("a", "My folder v1.2", &packed, true), (op::DONE, json!({ "id": "a", "name": saved })));
            let read = |path: &str| fs::read_to_string(setting.path(saved).join(path)).unwrap();
            assert_eq!([read("a.txt"), read("sub/deep/b"), read("sub/a_"), read("sub/a_ (1)")], ["hello", "bye", "", "x"]);
            assert!(setting.path(saved).join("empty").is_dir());
        }
        assert_eq!(setting.inside(), ["My folder v1.2", "My folder v1.2 (1)"]);
        assert!(setting.listed().is_empty(), "folders can't be fetched");
    }

    #[test]
    fn a_folder_that_points_outside_is_refused_whole() {
        let mut setting = Setting::new("files-malformed");
        let good = json!({ "path": "good", "size": 1 });
        let deep = vec!["d"; 101].join("/");
        for bad in ["../up", "a/../../up", "/tmp/up", "a//b", "a/", "", ".", &deep] {
            let packed = pack(&json!([good, { "path": bad, "size": 1 }]), b"xy");
            let (op, header) = setting.send("a", "folder", &packed, true);
            assert_eq!((op, header["message"].as_str()), (op::ERROR, Some("the folder didn't arrive as it should; send it again")), "{bad}");
        }
        // Sizes that don't add up, one that overflows, and no index at all.
        let sizes = [json!([{ "path": "a", "size": 3 }]), json!([{ "path": "a", "size": 1 }]),
                     json!([{ "path": "a", "size": u64::MAX }, { "path": "b", "size": 3 }]), json!({})];
        let mut packs: Vec<_> = sizes.iter().map(|index| pack(index, b"xy")).collect();
        packs.extend([b"short".to_vec(), u64::MAX.to_le_bytes().to_vec()]);
        for packed in packs {
            assert_eq!(setting.send("a", "folder", &packed, true).0, op::ERROR);
        }
        assert!(setting.inside().is_empty() && !setting.scratch.0.join("up").exists());
    }

    #[test]
    fn what_nobody_came_back_for_goes() {
        let mut setting = Setting::new("files-stale");
        setting.listed();
        let old = std::time::SystemTime::now() - Duration::from_secs(8 * 24 * 60 * 60);
        for name in [".hawk-1.part", ".hawk-2.part", ".hawk-notes", "old"] {
            fs::write(setting.path(name), "").unwrap();
        }
        fs::create_dir(setting.path(".hawk-3.dir")).unwrap();
        for name in [".hawk-1.part", ".hawk-notes", "old", ".hawk-3.dir"] {
            File::open(setting.path(name)).unwrap().set_modified(old).unwrap();
        }
        assert_eq!(setting.listed(), ["old"]);
        assert_eq!(setting.inside(), [".hawk-2.part", ".hawk-notes", "old"]);
    }

    #[test]
    fn a_long_listing_still_fits() {
        let mut setting = Setting::new("files-many");
        setting.listed();
        for n in 0..600 {
            fs::write(setting.path(&format!("{n}{}", "é".repeat(100))), "").unwrap();
        }
        let shown = setting.listed();
        assert!((100..600).contains(&shown.len()), "{}", shown.len());
    }

    #[test]
    fn names_are_made_safe() {
        let long = format!("{}.tar", "é".repeat(150));
        for (name, safe) in [
            ("a.txt", "a.txt"), ("../../etc/passwd", "passwd"), ("..", "file"), ("a/", "file"), ("  ", "file"),
            (".bashrc", ".bashrc"), (".hawk-1.part", "_.hawk-1.part"), ("a\nb\0", "a_b_"), ("CON", "CON"),
            (long.as_str(), &format!("{}.tar", "é".repeat(98))),
        ] {
            assert_eq!(safe_name(name), safe);
        }
        assert_eq!(names(".env", false).nth(1).unwrap(), ".env (1)");
    }

    #[test]
    fn downloads_are_where_the_desktop_says() {
        let home = Path::new("/home/me");
        let said = |line: &str| downloads(&format!("# made by xdg-user-dirs\nXDG_DESKTOP_DIR=\"$HOME/D\"\n{line}\n"), home);
        assert_eq!(said("XDG_DOWNLOAD_DIR=\"$HOME/Téléchargements\""), Some("/home/me/Téléchargements".into()));
        assert_eq!(said("XDG_DOWNLOAD_DIR=\"/data/in\""), Some("/data/in".into()));
        assert_eq!(said("XDG_DOWNLOAD_DIR=\"$HOME/\""), Some(home.join("")));
        assert_eq!(said("XDG_DOWNLOAD_DIR=\"in\""), None);
        assert_eq!(said(""), None);
    }
}
