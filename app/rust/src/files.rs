//! Files to and from the machine's drop folder, by the protocol in
//! machine/service/files.hpp, as dashboard/src/transfer/fileTransfers.ts does:
//! change them together.
//!
//! An upload is hashed, offered, then sent in a window of chunks the machine
//! acknowledges. A download is written as it arrives, and acknowledged once
//! written. When the view drops, they wait, and pick up where they stopped.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use hawk_client::crypto::{Sha256, random, to_base64};
use hawk_client::session::Message;
use serde_json::{Value, json};

use crate::api::{FilesNow, LocalFile, RemoteFile, Transfer, TransferState};

const LIST: u8 = 1;
const OFFER: u8 = 2;
const CHUNK: u8 = 3;
const FETCH: u8 = 4;
const ACK: u8 = 5;
const CANCEL: u8 = 6;
const LISTING: u8 = 17;
const ACCEPTED: u8 = 18;
const PROGRESS: u8 = 19;
const DONE: u8 = 20;
const META: u8 = 21;
const DATA: u8 = 22;
const ERROR: u8 = 23;

const CHUNK_SIZE: u64 = 64 * 1024;
/// Not acknowledged yet, at most.
const WINDOW: u64 = 8 * CHUNK_SIZE;
/// What the machine allows each way; more wait their turn here.
const MAX_ACTIVE: usize = 2;
/// Hashed before looking at what else there is to do.
const HASH_SLICE: usize = 1024 * 1024;
/// The app is told how it's going this often, at most.
const REPORT_EVERY: Duration = Duration::from_millis(100);

/// Sends a message to the machine: an op, its header and data.
type Send = Box<dyn Fn(u8, Value, Vec<u8>) + std::marker::Send>;

enum Act {
    Attach(bool),
    Message(Message),
    List,
    Add(Box<Active>),
    Cancel(String),
    Retry(String),
    Dismiss(String),
}

/// One machine's transfers, on a thread of their own that ends when this is
/// dropped. What wasn't finished then is given up.
pub struct Files(Sender<Act>);

impl Files {
    pub fn start(send: Send, report: impl Fn(FilesNow) + std::marker::Send + 'static) -> Self {
        let (acts, todo) = channel();
        std::thread::Builder::new()
            .name("files".into())
            .spawn(move || run(&todo, Manager::new(send), report))
            .expect("the system can start a thread");
        Self(acts)
    }

    fn act(&self, act: Act) {
        // The thread lasts as long as this does.
        let _ = self.0.send(act);
    }

    /// Whether the machine can be asked now.
    pub fn attach(&self, attached: bool) {
        self.act(Act::Attach(attached));
    }

    pub fn handle(&self, message: Message) {
        self.act(Act::Message(message));
    }

    pub fn list(&self) {
        self.act(Act::List);
    }

    pub fn upload(&self, name: String, from: LocalFile) -> Result<()> {
        let file = match from {
            LocalFile::Path(path) => {
                // Before opening it, which fails for a folder on Windows and waits for a pipe on Linux.
                let about = std::fs::metadata(&path)?;
                ensure!(!about.is_dir(), "a folder can't be sent: make an archive of it first");
                ensure!(about.is_file(), "it isn't a file");
                File::open(path)?
            }
            LocalFile::Descriptor(descriptor) => from_descriptor(descriptor)?,
        };
        let about = file.metadata()?;
        ensure!(about.is_file(), "only a file stored on this device can be sent");
        let way = Way::Up { file, hash: Some(Sha256::new()), hashed: 0, sha256: String::new(), next: 0 };
        self.act(Act::Add(Box::new(Active::new(name, about.len(), way))));
        Ok(())
    }

    /// Gives back the transfer's id.
    pub fn download(&self, name: String, size: i64, to: LocalFile) -> Result<String> {
        let id = new_id();
        let place = Place::create(&id, to)?;
        let way = Way::Down { place: Some(place), hash: Some(Sha256::new()), sha256: None };
        let size = u64::try_from(size)?;
        self.act(Act::Add(Box::new(Active { id: id.clone(), ..Active::new(name, size, way) })));
        Ok(id)
    }

    pub fn cancel(&self, id: String) {
        self.act(Act::Cancel(id));
    }

    pub fn retry(&self, id: String) {
        self.act(Act::Retry(id));
    }

    pub fn dismiss(&self, id: String) {
        self.act(Act::Dismiss(id));
    }
}

/// For Dart, which has no other whole numbers.
fn signed(bytes: u64) -> i64 {
    i64::try_from(bytes).unwrap_or(i64::MAX)
}

fn new_id() -> String {
    random::<16>().iter().map(|byte| format!("{byte:02x}")).collect()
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

/// Where a download is written.
struct Place {
    file: File,
    /// Beside the file it becomes once it's complete. Not on Android, whose
    /// files have no path: there Dart removes what wasn't finished.
    part: Option<(PathBuf, PathBuf)>,
}

impl Place {
    fn create(id: &str, to: LocalFile) -> Result<Self> {
        match to {
            LocalFile::Path(path) => {
                let path = PathBuf::from(path);
                let part = path.parent().unwrap_or(Path::new("")).join(format!(".hawk-{id}.part"));
                let file = File::create_new(&part).context("can't write there")?;
                Ok(Self { file, part: Some((part, path)) })
            }
            LocalFile::Descriptor(descriptor) => Ok(Self { file: from_descriptor(descriptor)?, part: None }),
        }
    }

    fn finish(mut self) -> std::io::Result<()> {
        self.file.flush()?;
        if let Some((part, path)) = &self.part {
            std::fs::rename(part, path)?;
            self.part = None;
        }
        Ok(())
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        if let Some((part, _)) = &self.part {
            let _ = std::fs::remove_file(part);
        }
    }
}

enum Way {
    Up {
        file: File,
        /// While it's being hashed, up to `hashed`.
        hash: Option<Sha256>,
        hashed: u64,
        sha256: String,
        /// The next offset to send.
        next: u64,
    },
    /// Both are gone once it's over.
    Down { place: Option<Place>, hash: Option<Sha256>, sha256: Option<String> },
}

struct Active {
    id: String,
    name: String,
    size: u64,
    /// Acknowledged, or written here.
    moved: u64,
    state: TransferState,
    message: Option<String>,
    retryable: bool,
    saved_as: Option<String>,
    way: Way,
}

impl Active {
    fn new(name: String, size: u64, way: Way) -> Self {
        Self {
            id: new_id(),
            name,
            size,
            moved: 0,
            state: TransferState::Queued,
            message: None,
            retryable: true,
            saved_as: None,
            way,
        }
    }

    fn is_up(&self) -> bool {
        matches!(self.way, Way::Up { .. })
    }

    fn fail(&mut self, message: impl Into<String>, retryable: bool) {
        self.state = TransferState::Failed;
        self.message = Some(message.into());
        self.retryable = retryable;
        if !retryable {
            self.let_go();
        }
    }

    /// Of what was downloaded so far.
    fn let_go(&mut self) {
        if let Way::Down { place, hash, .. } = &mut self.way {
            (*place, *hash) = (None, None);
        }
    }
}

struct Manager {
    send: Send,
    attached: bool,
    dir: Option<String>,
    remote: Vec<RemoteFile>,
    error: Option<String>,
    transfers: Vec<Active>,
    changed: bool,
}

fn run(todo: &Receiver<Act>, mut manager: Manager, report: impl Fn(FilesNow)) {
    let mut reported = None::<Instant>;
    loop {
        let busy = manager.work();
        let mut wait = if busy { Duration::ZERO } else { Duration::from_secs(3600) };
        if manager.changed {
            let left = reported.map_or(Duration::ZERO, |at| REPORT_EVERY.saturating_sub(at.elapsed()));
            if left.is_zero() {
                report(manager.now());
                (manager.changed, reported) = (false, Some(Instant::now()));
            } else {
                wait = wait.min(left);
            }
        }
        match todo.recv_timeout(wait) {
            Ok(act) => manager.act(act),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

impl Manager {
    fn new(send: Send) -> Self {
        Self { send, attached: false, dir: None, remote: Vec::new(), error: None, transfers: Vec::new(), changed: false }
    }

    fn now(&self) -> FilesNow {
        let transfer = |transfer: &Active| Transfer {
            id: transfer.id.clone(),
            up: transfer.is_up(),
            name: transfer.name.clone(),
            size: signed(transfer.size),
            moved: signed(transfer.moved),
            state: transfer.state,
            message: transfer.message.clone(),
            retryable: transfer.retryable,
            saved_as: transfer.saved_as.clone(),
        };
        FilesNow {
            dir: self.dir.clone(),
            remote: self.remote.clone(),
            error: self.error.clone(),
            transfers: self.transfers.iter().map(transfer).collect(),
        }
    }

    fn act(&mut self, act: Act) {
        use TransferState::{Cancelled, Done, Failed, Interrupted, Moving, Queued, Waiting};
        self.changed = true;
        match act {
            Act::Attach(attached) => {
                if attached == self.attached {
                    return;
                }
                self.attached = attached;
                for transfer in &mut self.transfers {
                    transfer.state = match transfer.state {
                        Waiting | Moving if !attached => Interrupted,
                        Interrupted if attached => Queued,
                        state => state,
                    };
                }
                if attached {
                    self.list();
                }
            }
            Act::Message(message) => self.handle(message),
            Act::List => self.list(),
            Act::Add(transfer) => self.transfers.push(*transfer),
            Act::Cancel(id) => {
                let Some(at) = self.find(&id) else { return };
                let transfer = &mut self.transfers[at];
                if matches!(transfer.state, Done | Cancelled) {
                    return;
                }
                let told = matches!(transfer.state, Waiting | Moving);
                transfer.state = Cancelled;
                transfer.let_go();
                if told {
                    (self.send)(CANCEL, json!({ "id": id }), Vec::new());
                }
            }
            Act::Retry(id) => {
                let Some(at) = self.find(&id) else { return };
                let transfer = &mut self.transfers[at];
                if transfer.state == Failed && transfer.retryable {
                    (transfer.state, transfer.message) = (Queued, None);
                }
            }
            Act::Dismiss(id) => {
                self.transfers.retain(|transfer| transfer.id != id || !matches!(transfer.state, Done | Failed | Cancelled));
            }
        }
        self.schedule();
    }

    fn find(&self, id: &str) -> Option<usize> {
        self.transfers.iter().position(|transfer| transfer.id == id)
    }

    fn list(&mut self) {
        if self.attached {
            self.error = None;
            (self.send)(LIST, json!({}), Vec::new());
        }
    }

    /// Starts those whose turn it is.
    fn schedule(&mut self) {
        use TransferState::{Hashing, Moving, Queued, Waiting};
        if !self.attached {
            return;
        }
        for up in [true, false] {
            let busy = |transfer: &&Active| {
                transfer.is_up() == up && matches!(transfer.state, Hashing | Waiting | Moving)
            };
            let free = MAX_ACTIVE.saturating_sub(self.transfers.iter().filter(busy).count());
            let waiting = self.transfers.iter_mut().filter(|transfer| transfer.is_up() == up && transfer.state == Queued);
            for transfer in waiting.take(free) {
                match &transfer.way {
                    Way::Up { hash: Some(_), .. } => transfer.state = Hashing,
                    Way::Up { .. } => offer(&self.send, transfer),
                    Way::Down { .. } => {
                        transfer.state = Waiting;
                        let header = json!({ "id": transfer.id, "name": transfer.name, "offset": transfer.moved });
                        (self.send)(FETCH, header, Vec::new());
                    }
                }
            }
        }
    }

    /// Hashes some more, if there's any to. True while there is.
    fn work(&mut self) -> bool {
        let mut over = false;
        for transfer in self.transfers.iter_mut().filter(|transfer| transfer.state == TransferState::Hashing) {
            match hash_some(transfer) {
                Ok(false) => {}
                Ok(true) if self.attached => offer(&self.send, transfer),
                Ok(true) => transfer.state = TransferState::Interrupted,
                Err(error) => {
                    transfer.fail(format!("couldn't read the file: {error}"), false);
                    over = true;
                }
            }
            self.changed = true;
        }
        if over {
            self.schedule();
        }
        self.transfers.iter().any(|transfer| transfer.state == TransferState::Hashing)
    }

    fn handle(&mut self, message: Message) {
        let Message { op, header, data } = message;
        if op == LISTING {
            self.dir = header["dir"].as_str().map(str::to_owned);
            self.remote = header["files"].as_array().into_iter().flatten().filter_map(remote).collect();
            return;
        }
        let id = header["id"].as_str().unwrap_or_default();
        let why = || header["message"].as_str().map(str::to_owned);
        if op == ERROR && id.is_empty() {
            self.error = Some(why().unwrap_or_else(|| "the machine couldn't list its files".into()));
            return;
        }
        let Some(at) = self.find(id) else { return };
        let transfer = &mut self.transfers[at];
        // One that's over, or a leftover from before the view dropped.
        if !matches!(transfer.state, TransferState::Waiting | TransferState::Moving) {
            return;
        }
        match (op, transfer.is_up()) {
            (ERROR, _) => transfer.fail(why().unwrap_or_else(|| "the machine refused".into()), true),
            (ACCEPTED | PROGRESS, true) => {
                let known = header[if op == ACCEPTED { "offset" } else { "received" }].as_u64().unwrap_or_default();
                let known = known.min(transfer.size);
                if let (ACCEPTED, Way::Up { next, .. }) = (op, &mut transfer.way) {
                    (*next, transfer.moved, transfer.state) = (known, known, TransferState::Moving);
                }
                transfer.moved = transfer.moved.max(known);
                if transfer.state == TransferState::Moving
                    && let Err(error) = send_some(&self.send, transfer)
                {
                    transfer.fail(format!("couldn't read the file: {error}"), true);
                    (self.send)(CANCEL, json!({ "id": id }), Vec::new());
                }
            }
            (DONE, true) => {
                transfer.saved_as = header["name"].as_str().map(str::to_owned);
                (transfer.state, transfer.moved) = (TransferState::Done, transfer.size);
                self.list();
            }
            (META, false) => start_writing(transfer, &header),
            (DATA, false) => write(&self.send, transfer, &header, &data),
            _ => {}
        }
    }
}

fn remote(file: &Value) -> Option<RemoteFile> {
    Some(RemoteFile {
        name: file["name"].as_str()?.to_owned(),
        size: file["size"].as_i64()?,
        modified: file["modified"].as_i64().unwrap_or_default(),
    })
}

/// True once it's all hashed.
fn hash_some(transfer: &mut Active) -> std::io::Result<bool> {
    let Way::Up { file, hash: slot, hashed, sha256, .. } = &mut transfer.way else { return Ok(true) };
    let Some(hash) = slot else { return Ok(true) };
    let left = usize::try_from(transfer.size - *hashed).unwrap_or(usize::MAX);
    let slice = read_at(file, *hashed, left.min(HASH_SLICE))?;
    hash.update(&slice);
    *hashed += slice.len() as u64;
    if *hashed < transfer.size {
        return Ok(false);
    }
    *sha256 = slot.take().map(|hash| to_base64(&hash.finish())).unwrap_or_default();
    Ok(true)
}

fn read_at(file: &mut File, offset: u64, length: usize) -> std::io::Result<Vec<u8>> {
    let mut data = vec![0; length];
    file.seek(SeekFrom::Start(offset))?;
    file.read_exact(&mut data)?;
    Ok(data)
}

fn offer(send: &Send, transfer: &mut Active) {
    let Way::Up { sha256, .. } = &transfer.way else { return };
    let header = json!({ "id": transfer.id, "name": transfer.name, "size": transfer.size, "sha256": sha256 });
    transfer.state = TransferState::Waiting;
    send(OFFER, header, Vec::new());
}

/// Chunks, while the window has room.
fn send_some(send: &Send, transfer: &mut Active) -> std::io::Result<()> {
    let Way::Up { file, next, .. } = &mut transfer.way else { return Ok(()) };
    while *next < transfer.size && *next < transfer.moved + WINDOW {
        let length = CHUNK_SIZE.min(transfer.size - *next);
        let data = read_at(file, *next, usize::try_from(length).unwrap_or_default())?;
        send(CHUNK, json!({ "id": transfer.id, "offset": *next }), data);
        *next += length;
    }
    Ok(())
}

fn start_writing(transfer: &mut Active, header: &Value) {
    let Way::Down { sha256, .. } = &mut transfer.way else { return };
    let promised = header["sha256"].as_str().map(str::to_owned);
    if sha256.is_some() && *sha256 != promised {
        return transfer.fail("the file changed on the machine: download it again", false);
    }
    *sha256 = promised;
    transfer.size = header["size"].as_u64().unwrap_or(transfer.size);
    transfer.state = TransferState::Moving;
    if transfer.moved == transfer.size {
        finish(transfer);
    }
}

fn write(send: &Send, transfer: &mut Active, header: &Value, data: &[u8]) {
    let length = data.len() as u64;
    let Way::Down { place: Some(place), hash: Some(hash), .. } = &mut transfer.way else { return };
    // Anything but the next chunk is a leftover from before a retry.
    if transfer.state != TransferState::Moving || header["offset"].as_u64() != Some(transfer.moved) {
        return;
    }
    let wrong = if length > transfer.size - transfer.moved {
        Some("the machine sent more than the file holds".to_owned())
    } else {
        place.file.write_all(data).err().map(|error| format!("couldn't write the file here: {error}"))
    };
    if let Some(wrong) = wrong {
        transfer.fail(wrong, false);
        return send(CANCEL, json!({ "id": transfer.id }), Vec::new());
    }
    hash.update(data);
    transfer.moved += length;
    send(ACK, json!({ "id": transfer.id, "received": transfer.moved }), Vec::new());
    if transfer.moved == transfer.size {
        finish(transfer);
    }
}

fn finish(transfer: &mut Active) {
    let Way::Down { place, hash, sha256 } = &mut transfer.way else { return };
    let (Some(place), Some(hash)) = (place.take(), hash.take()) else { return };
    if sha256.as_deref() != Some(&to_base64(&hash.finish())) {
        return transfer.fail("the file didn't arrive intact: download it again", false);
    }
    match place.finish() {
        Ok(()) => transfer.state = TransferState::Done,
        Err(error) => transfer.fail(format!("couldn't save the file: {error}"), false),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::mpsc;

    use hawk_client::crypto::{from_base64, sha256};

    use super::*;

    /// A folder of the test's own.
    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("hawk-files-{}", new_id()));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn path(&self, name: &str) -> LocalFile {
            LocalFile::Path(self.0.join(name).to_str().unwrap().into())
        }

        fn names(&self) -> Vec<String> {
            std::fs::read_dir(&self.0).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect()
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// The machine's side (machine/service/files.cpp), in memory.
    struct Machine {
        files: Files,
        asked: mpsc::Receiver<(u8, Value, Vec<u8>)>,
        news: mpsc::Receiver<FilesNow>,
        folder: HashMap<String, Vec<u8>>,
        /// By their hash, as a real one keeps them.
        partial: HashMap<String, Vec<u8>>,
        uploads: HashMap<String, (String, u64, String)>,
        now: FilesNow,
    }

    impl Machine {
        fn new() -> Self {
            let ((send, asked), (tell, news)) = (mpsc::channel(), mpsc::channel());
            let send = move |op, header, data| drop(send.send((op, header, data)));
            let files = Files::start(Box::new(send), move |now| drop(tell.send(now)));
            files.attach(true);
            let (folder, partial, uploads) = Default::default();
            Self { files, asked, news, folder, partial, uploads, now: FilesNow::default() }
        }

        fn say(&self, op: u8, header: Value, data: &[u8]) {
            self.files.handle(Message { op, header, data: data.to_vec() });
        }

        fn ask(&self) -> Option<(u8, Value, Vec<u8>)> {
            self.asked.recv_timeout(Duration::from_millis(20)).ok()
        }

        /// Answers one message, if there is one.
        fn answer(&mut self) {
            let Some((op, header, data)) = self.ask() else { return };
            let id = header["id"].as_str().unwrap_or_default().to_owned();
            match op {
                LIST => {
                    let files: Vec<_> = self
                        .folder
                        .iter()
                        .map(|(name, data)| json!({ "name": name, "size": data.len(), "modified": 7 }))
                        .collect();
                    self.say(LISTING, json!({ "dir": "C:\\Drop", "files": files }), &[]);
                }
                OFFER => {
                    let hash = header["sha256"].as_str().unwrap().to_owned();
                    let had = self.partial.entry(hash.clone()).or_default().len();
                    let name = header["name"].as_str().unwrap().to_owned();
                    self.uploads.insert(id.clone(), (name, header["size"].as_u64().unwrap(), hash));
                    self.say(ACCEPTED, json!({ "id": id, "offset": had }), &[]);
                    self.complete(&id);
                }
                CHUNK => {
                    let partial = self.partial.get_mut(&self.uploads[&id].2).unwrap();
                    assert_eq!(header["offset"], partial.len());
                    partial.extend(data);
                    let received = partial.len();
                    self.say(PROGRESS, json!({ "id": id, "received": received }), &[]);
                    self.complete(&id);
                }
                FETCH => {
                    let data = &self.folder[header["name"].as_str().unwrap()];
                    let from = usize::try_from(header["offset"].as_u64().unwrap()).unwrap();
                    self.say(META, json!({ "id": id, "size": data.len(), "sha256": to_base64(&sha256(data)) }), &[]);
                    for (at, chunk) in data[from..].chunks(64 * 1024).enumerate() {
                        self.say(DATA, json!({ "id": id, "offset": from + at * 64 * 1024 }), chunk);
                    }
                }
                _ => {}
            }
        }

        fn complete(&mut self, id: &str) {
            let (name, size, hash) = &self.uploads[id];
            let partial = &self.partial[hash];
            if partial.len() as u64 == *size {
                assert_eq!(from_base64(hash).unwrap(), sha256(partial));
                self.folder.insert(name.clone(), partial.clone());
                self.say(DONE, json!({ "id": id, "name": name }), &[]);
            }
        }

        fn look(&mut self) -> &FilesNow {
            self.now = self.news.try_iter().last().unwrap_or(std::mem::take(&mut self.now));
            &self.now
        }

        /// Answers until this is so.
        fn until(&mut self, so: impl Fn(&FilesNow) -> bool) {
            let start = Instant::now();
            while !so(self.look()) {
                assert!(start.elapsed() < Duration::from_secs(10), "{:?}", self.now);
                self.answer();
            }
        }
    }

    fn is(state: TransferState) -> impl Fn(&FilesNow) -> bool {
        move |now| !now.transfers.is_empty() && now.transfers.iter().all(|transfer| transfer.state == state)
    }

    fn some_data(length: usize) -> Vec<u8> {
        (0..length).map(|at| (at * 31 % 251) as u8).collect()
    }

    #[test]
    fn files_arrive_whole_both_ways() {
        let (here, mut machine) = (Folder::new(), Machine::new());
        // More than a hash's slice and a window; one chunk exactly; nothing.
        let sizes = [("big", 2_500_000), ("chunk", 64 * 1024), ("empty", 0)];
        for (name, size) in sizes {
            std::fs::write(here.0.join(name), some_data(size)).unwrap();
            machine.files.upload(name.into(), here.path(name)).unwrap();
        }
        machine.until(is(TransferState::Done));
        for (name, size) in sizes {
            assert_eq!(machine.folder[name], some_data(size));
            machine.files.download(name.into(), size as i64, here.path(&format!("{name}-back"))).unwrap();
        }
        // The folder is listed again after an upload.
        machine.until(|now| now.remote.len() == 3 && now.transfers.len() == 6 && is(TransferState::Done)(now));
        assert_eq!(machine.now.dir.as_deref(), Some("C:\\Drop"));
        for (name, size) in sizes {
            assert_eq!(std::fs::read(here.0.join(format!("{name}-back"))).unwrap(), some_data(size));
        }
        assert_eq!(here.names().len(), 6);
    }

    #[test]
    fn what_a_dropped_view_interrupted_goes_on() {
        let (here, mut machine) = (Folder::new(), Machine::new());
        std::fs::write(here.0.join("up"), some_data(2_000_000)).unwrap();
        machine.folder.insert("down".into(), some_data(3_000_000));
        machine.files.upload("up".into(), here.path("up")).unwrap();
        while machine.partial.values().next().is_none_or(|had| had.len() < 500_000) {
            machine.answer();
        }
        machine.files.attach(false);
        machine.until(is(TransferState::Interrupted));
        while machine.ask().is_some() {}
        let had = machine.partial.values().next().unwrap().len();
        assert!((500_000..2_000_000).contains(&had));
        machine.files.attach(true);
        machine.until(is(TransferState::Done));
        assert_eq!(machine.folder["up"], some_data(2_000_000));

        // Half a download, then the rest from where it was.
        machine.files.download("down".into(), 3_000_000, here.path("down")).unwrap();
        let (op, header, _) = loop {
            if let Some(asked) = machine.ask().filter(|(op, ..)| *op == FETCH) {
                break asked;
            }
        };
        assert_eq!((op, &header["offset"]), (FETCH, &json!(0)));
        let (id, data) = (header["id"].clone(), some_data(3_000_000));
        machine.say(META, json!({ "id": id, "size": data.len(), "sha256": to_base64(&sha256(&data)) }), &[]);
        machine.say(DATA, json!({ "id": id, "offset": 0 }), &data[..64 * 1024]);
        machine.files.attach(false);
        // Late, and not to be written twice.
        machine.say(DATA, json!({ "id": id, "offset": 64 * 1024 }), &data[64 * 1024..128 * 1024]);
        machine.files.attach(true);
        machine.until(|now| now.transfers.len() == 2 && is(TransferState::Done)(now));
        assert_eq!(std::fs::read(here.0.join("down")).unwrap(), data);
    }

    #[test]
    fn a_download_that_is_not_what_was_promised_leaves_nothing() {
        let (here, mut machine) = (Folder::new(), Machine::new());
        let promised = json!({ "size": 4, "sha256": to_base64(&sha256(b"good")) });
        for (sent, why) in [(b"evil".as_slice(), "intact"), (b"goodies", "more than")] {
            let id = machine.files.download("file".into(), 4, here.path("file")).unwrap();
            assert_eq!(here.names().len(), 1);
            let with = |more: Value| {
                let mut header = more;
                header["id"] = json!(id);
                header
            };
            // Until it was asked for, an answer would be a leftover.
            while machine.ask().is_none_or(|(op, ..)| op != FETCH) {}
            machine.say(META, with(promised.clone()), &[]);
            machine.say(DATA, with(json!({ "offset": 0 })), sent);
            machine.until(is(TransferState::Failed));
            let failed = &machine.now.transfers[0];
            assert!(failed.message.as_ref().unwrap().contains(why) && !failed.retryable);
            assert!(here.names().is_empty());
            machine.files.dismiss(id);
            machine.until(|now| now.transfers.is_empty());
        }
    }

    #[test]
    fn two_at_a_time_and_cancelling_makes_room() {
        let (here, machine) = (Folder::new(), Machine::new());
        let ids: Vec<_> = (0..3)
            .map(|at| machine.files.download(format!("{at}"), 10, here.path(&format!("{at}"))).unwrap())
            .collect();
        let mut asked = Vec::new();
        while let Some((op, header, _)) = machine.ask() {
            asked.extend((op == FETCH).then(|| header["name"].clone()));
        }
        assert_eq!(asked, ["0", "1"]);
        machine.files.cancel(ids[0].clone());
        let (first, second) = (machine.ask().unwrap(), machine.ask().unwrap());
        assert_eq!((first.0, &first.1["id"]), (CANCEL, &json!(ids[0])));
        assert_eq!((second.0, &second.1["name"]), (FETCH, &json!("2")));
        // What's still going when the view is left goes too.
        assert_eq!(here.names().len(), 2);
        drop(machine);
        let start = Instant::now();
        while !here.names().is_empty() {
            assert!(start.elapsed() < Duration::from_secs(5));
        }
    }

    #[test]
    fn refused_then_tried_again() {
        let (here, mut machine) = (Folder::new(), Machine::new());
        std::fs::write(here.0.join("file"), b"data").unwrap();
        machine.files.upload("file".into(), here.path("file")).unwrap();
        let id = loop {
            if let Some((OFFER, header, _)) = machine.ask() {
                break header["id"].as_str().unwrap().to_owned();
            }
        };
        machine.say(ERROR, json!({ "id": id, "message": "the disk is full" }), &[]);
        machine.until(is(TransferState::Failed));
        assert_eq!(machine.now.transfers[0].message.as_deref(), Some("the disk is full"));
        machine.files.retry(id);
        machine.until(is(TransferState::Done));
        assert_eq!(machine.folder["file"], b"data");
        assert!(machine.files.upload("folder".into(), LocalFile::Path(here.0.to_str().unwrap().into())).is_err());
    }
}
