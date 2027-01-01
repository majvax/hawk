//! Files to and from the machine's drop folder, by the protocol in
//! agent/windows/service/files.hpp, as dashboard/src/transfer/fileTransfers.ts does:
//! change them together.
//!
//! An upload is hashed, offered, then sent in a window of chunks the machine
//! acknowledges. A download is written as it arrives, and acknowledged once
//! written. When the view drops, they wait, and pick up where they stopped.
//! Behind the feature `files`.

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

use crate::crypto::{Sha256, random, to_base64};
use crate::session::Message;

mod source;

use source::Source;

const LIST: u8 = 1;
const OFFER: u8 = 2;
const CHUNK: u8 = 3;
const FETCH: u8 = 4;
const ACK: u8 = 5;
const CANCEL: u8 = 6;
pub const AIM: u8 = 7;
const DROP: u8 = 8;
const LISTING: u8 = 17;
const ACCEPTED: u8 = 18;
const PROGRESS: u8 = 19;
const DONE: u8 = 20;
const META: u8 = 21;
const DATA: u8 = 22;
const ERROR: u8 = 23;
const DROPPED: u8 = 24;

const CHUNK_SIZE: u64 = 64 * 1024;
/// Not acknowledged yet, at most.
const WINDOW: u64 = 8 * CHUNK_SIZE;
/// What the machine allows each way; more wait their turn here.
const MAX_ACTIVE: usize = 2;
/// Hashed before looking at what else there is to do.
const HASH_SLICE: usize = 1024 * 1024;
/// Whoever uses this is told how it's going this often, at most.
const REPORT_EVERY: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FilesNow {
    /// Whose drop folder it's about: `user`, or `account:NAME`.
    pub account: String,
    /// Those whose files they may do something with, once it was listed.
    pub accounts: Vec<OfferedAccount>,
    /// The drop folder's path there, once it was listed.
    pub dir: Option<String>,
    pub remote: Vec<RemoteFile>,
    /// Why the folder can't be listed.
    pub error: Option<String>,
    pub transfers: Vec<Transfer>,
    /// Whether files can go where they're let go on the screen.
    pub places: bool,
}

/// One of the machine's accounts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfferedAccount {
    pub id: String,
    /// None while nobody is signed in there.
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteFile {
    pub name: String,
    pub size: u64,
    /// Unix seconds.
    pub modified: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transfer {
    pub id: String,
    /// To the machine, rather than from it.
    pub up: bool,
    pub name: String,
    /// Whose folder it goes to or comes from.
    pub account: String,
    pub size: u64,
    pub moved: u64,
    pub state: TransferState,
    /// Why it failed.
    pub message: Option<String>,
    /// Whether one that failed can go on from where it stopped.
    pub retryable: bool,
    /// The name the machine gave it.
    pub saved_as: Option<String>,
    /// For one let go on the screen.
    pub placed: Option<Placed>,
}

/// Whether a file got where it was let go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Placed {
    Waiting,
    There,
    /// Why not: it's in the drop folder.
    Not(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferState {
    /// Until others are done.
    Queued,
    /// Read through before it's offered.
    Hashing,
    /// For the machine's answer.
    Waiting,
    Moving,
    /// Until the view is back.
    Interrupted,
    Done,
    Failed,
    Cancelled,
}

/// Where an upload comes from, or a download goes.
#[derive(Debug)]
pub enum Local {
    Path(PathBuf),
    /// One that's open, from a system that gives files no path.
    File(File),
}

/// Sends a message to the machine: an op, its header and data.
type Send = Box<dyn Fn(u8, Value, Vec<u8>) + std::marker::Send>;

enum Act {
    Attach(bool),
    Message(Message),
    List,
    Choose(String),
    Add(Box<Active>),
    Cancel(String),
    Retry(String),
    Dismiss(String),
    Place { ids: Vec<String>, x: f64, y: f64 },
}

/// One machine's transfers, on a thread of their own that ends when this is
/// dropped. What wasn't finished then is given up.
pub struct Files(Sender<Act>);

impl Files {
    /// With this account's folder to begin with.
    pub fn start(send: Send, account: String, report: impl Fn(FilesNow) + std::marker::Send + 'static) -> Self {
        let (acts, todo) = channel();
        std::thread::Builder::new()
            .name("files".into())
            .spawn(move || run(&todo, Manager::new(send, account), report))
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

    pub fn choose(&self, account: String) {
        self.act(Act::Choose(account));
    }

    /// To the account that's chosen, or else this one. Without a name, it's
    /// called as it is here. Gives back the transfer's id.
    pub fn upload(&self, mut name: String, from: Local, account: Option<String>) -> Result<String> {
        let from = match from {
            Local::Path(path) => {
                if name.is_empty() {
                    name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                }
                // Before opening it, which fails for a folder on Windows and waits for a pipe on Linux.
                let about = std::fs::metadata(&path)?;
                ensure!(about.is_file() || about.is_dir(), "it isn't a file or a folder");
                if about.is_dir() { Source::folder(path) } else { Source::file(File::open(path)?)? }
            }
            Local::File(file) => Source::file(file)?,
        };
        let size = from.size();
        let way = Way::Up { from, hash: Some(Sha256::new()), hashed: 0, sha256: String::new(), next: 0 };
        let transfer = Active { account, ..Active::new(name, size, way) };
        let id = transfer.id.clone();
        self.act(Act::Add(Box::new(transfer)));
        Ok(id)
    }

    /// Gives back the transfer's id.
    pub fn download(&self, name: String, size: u64, to: Local) -> Result<String> {
        let id = new_id();
        let place = Place::create(&id, to)?;
        let way = Way::Down { place: Some(place), hash: Some(Sha256::new()), sha256: None };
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

    /// Has these uploads go where they were let go on the machine's screen,
    /// once they're there: to be called at that moment.
    pub fn place(&self, ids: Vec<String>, x: f64, y: f64) {
        self.act(Act::Place { ids, x, y });
    }
}

fn new_id() -> String {
    random::<16>().iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Over one that's there.
pub fn write_whole(to: Local, data: &[u8]) -> Result<()> {
    let mut place = Place::create(&new_id(), to)?;
    place.file.write_all(data)?;
    Ok(place.finish()?)
}

/// Where a download is written.
struct Place {
    file: File,
    /// Beside the file it becomes once it's complete. Not for
    /// [`Local::File`]: there it's the caller's to remove if it isn't finished.
    part: Option<(PathBuf, PathBuf)>,
}

impl Place {
    fn create(id: &str, to: Local) -> Result<Self> {
        match to {
            Local::Path(path) => {
                let part = path.parent().unwrap_or(Path::new("")).join(format!(".hawk-{id}.part"));
                let file = File::create_new(&part).context("can't write there")?;
                Ok(Self { file, part: Some((part, path)) })
            }
            Local::File(file) => Ok(Self { file, part: None }),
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
        from: Source,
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
    /// The one that's chosen when it's added, if it isn't said.
    account: Option<String>,
    size: u64,
    /// Acknowledged, or written here.
    moved: u64,
    state: TransferState,
    message: Option<String>,
    retryable: bool,
    saved_as: Option<String>,
    placed: Option<Placed>,
    way: Way,
}

/// Uploads let go at a place of the screen.
struct Group {
    id: String,
    uploads: Vec<String>,
    /// They're there, and the machine is dropping them.
    dropping: bool,
}

impl Active {
    fn new(name: String, size: u64, way: Way) -> Self {
        Self {
            id: new_id(),
            name,
            account: None,
            size,
            moved: 0,
            state: TransferState::Queued,
            message: None,
            retryable: true,
            saved_as: None,
            placed: None,
            way,
        }
    }

    fn is_up(&self) -> bool {
        matches!(self.way, Way::Up { .. })
    }

    fn is_folder(&self) -> bool {
        matches!(&self.way, Way::Up { from, .. } if from.is_folder())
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
    account: String,
    accounts: Vec<OfferedAccount>,
    dir: Option<String>,
    remote: Vec<RemoteFile>,
    error: Option<String>,
    transfers: Vec<Active>,
    /// Whether the machine drops files on its screen for this viewer.
    places: bool,
    groups: Vec<Group>,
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
    fn new(send: Send, account: String) -> Self {
        Self {
            send,
            attached: false,
            account,
            accounts: Vec::new(),
            dir: None,
            remote: Vec::new(),
            error: None,
            transfers: Vec::new(),
            places: false,
            groups: Vec::new(),
            changed: false,
        }
    }

    fn now(&self) -> FilesNow {
        let transfer = |transfer: &Active| Transfer {
            id: transfer.id.clone(),
            up: transfer.is_up(),
            name: transfer.name.clone(),
            account: transfer.account.clone().unwrap_or_default(),
            size: transfer.size,
            moved: transfer.moved,
            state: transfer.state,
            message: transfer.message.clone(),
            retryable: transfer.retryable,
            saved_as: transfer.saved_as.clone(),
            placed: transfer.placed.clone(),
        };
        FilesNow {
            account: self.account.clone(),
            accounts: self.accounts.clone(),
            dir: self.dir.clone(),
            remote: self.remote.clone(),
            error: self.error.clone(),
            transfers: self.transfers.iter().map(transfer).collect(),
            places: self.places,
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
                } else {
                    // The machine forgets where they were let go.
                    for group in std::mem::take(&mut self.groups) {
                        self.placed(&group, &Placed::Not("the connection dropped meanwhile".into()));
                    }
                }
            }
            Act::Message(message) => self.handle(message),
            Act::List => self.list(),
            Act::Choose(account) => {
                if account != self.account {
                    (self.account, self.dir) = (account, None);
                    self.remote.clear();
                }
                self.list();
            }
            Act::Add(mut transfer) => {
                transfer.account.get_or_insert_with(|| self.account.clone());
                self.transfers.push(*transfer);
            }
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
            Act::Place { ids, x, y } => self.place(ids, x, y),
        }
        self.schedule();
        self.drop_arrived();
    }

    fn place(&mut self, uploads: Vec<String>, x: f64, y: f64) {
        if !self.attached || !self.places || uploads.is_empty() {
            return;
        }
        let id = new_id();
        for transfer in self.transfers.iter_mut().filter(|transfer| uploads.contains(&transfer.id)) {
            transfer.placed = Some(Placed::Waiting);
        }
        (self.send)(AIM, json!({ "id": id, "x": x, "y": y }), Vec::new());
        self.groups.push(Group { id, uploads, dropping: false });
    }

    fn placed(&mut self, group: &Group, how: &Placed) {
        use TransferState::{Cancelled, Failed};
        for transfer in self.transfers.iter_mut().filter(|transfer| group.uploads.contains(&transfer.id)) {
            let sent = !matches!(transfer.state, Cancelled | Failed);
            transfer.placed = sent.then(|| how.clone());
        }
    }

    /// Has the machine drop those that are all there, together.
    fn drop_arrived(&mut self) {
        use TransferState::{Cancelled, Done, Failed};
        for group in self.groups.iter_mut().filter(|group| !group.dropping) {
            let uploads = || self.transfers.iter().filter(|transfer| group.uploads.contains(&transfer.id));
            if uploads().any(|transfer| !matches!(transfer.state, Done | Failed | Cancelled)) {
                continue;
            }
            let there = uploads().filter(|transfer| transfer.state == Done);
            let names: Vec<_> = there.filter_map(|transfer| transfer.saved_as.as_deref()).collect();
            (self.send)(DROP, json!({ "id": group.id, "names": names }), Vec::new());
            group.dropping = true;
        }
        // One without any left is over: the machine doesn't answer.
        let done = |id: &String| self.transfers.iter().any(|transfer| transfer.id == *id && transfer.state == Done);
        self.groups.retain(|group| !group.dropping || group.uploads.iter().any(done));
    }

    fn find(&self, id: &str) -> Option<usize> {
        self.transfers.iter().position(|transfer| transfer.id == id)
    }

    fn list(&mut self) {
        if self.attached {
            self.error = None;
            (self.send)(LIST, json!({ "account": self.account }), Vec::new());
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
                        let header = json!({ "id": transfer.id, "name": transfer.name, "account": transfer.account, "offset": transfer.moved });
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
                Ok(true) if self.attached => {
                    offer(&self.send, transfer);
                    over |= transfer.state == TransferState::Failed;
                }
                Ok(true) => transfer.state = TransferState::Interrupted,
                Err(error) => {
                    transfer.fail(format!("couldn't read it: {error:#}"), false);
                    over = true;
                }
            }
            self.changed = true;
        }
        if over {
            self.schedule();
            self.drop_arrived();
        }
        self.transfers.iter().any(|transfer| transfer.state == TransferState::Hashing)
    }

    fn handle(&mut self, message: Message) {
        let Message { op, header, data } = message;
        if op == LISTING {
            // One that was asked for before another account was chosen.
            if header["account"].as_str() != Some(&self.account) {
                return;
            }
            let account = |one: &Value| {
                let (id, name) = (one["id"].as_str()?.to_owned(), one["name"].as_str().map(str::to_owned));
                Some(OfferedAccount { id, name })
            };
            self.accounts = header["accounts"].as_array().into_iter().flatten().filter_map(account).collect();
            // Why there's no folder: nobody is signed in, say.
            self.error = header["problem"].as_str().map(str::to_owned);
            self.dir = header["dir"].as_str().filter(|dir| !dir.is_empty()).map(str::to_owned);
            self.remote = header["files"].as_array().into_iter().flatten().filter_map(remote).collect();
            self.places = header["places"].as_bool().unwrap_or_default();
            return;
        }
        let id = header["id"].as_str().unwrap_or_default();
        let why = || header["message"].as_str().map(str::to_owned);
        if op == ERROR && id.is_empty() {
            self.error = Some(why().unwrap_or_else(|| "the machine couldn't list its files".into()));
            return;
        }
        if let Some(at) = self.groups.iter().position(|group| group.id == id) {
            let group = self.groups.remove(at);
            let how = match op {
                DROPPED => Placed::There,
                _ => Placed::Not(why().unwrap_or_else(|| "the machine refused".into())),
            };
            self.placed(&group, &how);
            // They may have left the folder.
            return self.list();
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
                    transfer.fail(format!("couldn't read it: {error:#}"), true);
                    (self.send)(CANCEL, json!({ "id": id }), Vec::new());
                }
            }
            (DONE, true) => {
                transfer.saved_as = header["name"].as_str().map(str::to_owned);
                if let Way::Up { from, .. } = &transfer.way {
                    transfer.message = from.left_out();
                }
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
        size: file["size"].as_u64()?,
        modified: file["modified"].as_i64().unwrap_or_default(),
    })
}

/// True once it's all hashed.
fn hash_some(transfer: &mut Active) -> Result<bool> {
    let Way::Up { from, hash: slot, hashed, sha256, .. } = &mut transfer.way else { return Ok(true) };
    let Some(hash) = slot else { return Ok(true) };
    // What's in a folder has to be known first.
    if !from.look()? {
        return Ok(false);
    }
    transfer.size = from.size();
    let left = usize::try_from(transfer.size - *hashed).unwrap_or(usize::MAX);
    let slice = from.read_at(*hashed, left.min(HASH_SLICE))?;
    hash.update(&slice);
    *hashed += slice.len() as u64;
    if *hashed < transfer.size {
        return Ok(false);
    }
    *sha256 = slot.take().map(|hash| to_base64(&hash.finish())).unwrap_or_default();
    Ok(true)
}

fn offer(send: &Send, transfer: &mut Active) {
    let Way::Up { sha256, .. } = &transfer.way else { return };
    let mut header = json!({
        "id": transfer.id, "name": transfer.name, "account": transfer.account, "size": transfer.size, "sha256": sha256,
    });
    if transfer.is_folder() {
        header["folder"] = json!(true);
    }
    transfer.state = TransferState::Waiting;
    send(OFFER, header, Vec::new());
}

/// Chunks, while the window has room.
fn send_some(send: &Send, transfer: &mut Active) -> Result<()> {
    let Way::Up { from, next, .. } = &mut transfer.way else { return Ok(()) };
    while *next < transfer.size && *next < transfer.moved + WINDOW {
        let length = CHUNK_SIZE.min(transfer.size - *next);
        let data = from.read_at(*next, usize::try_from(length).unwrap_or_default())?;
        send(CHUNK, json!({ "id": transfer.id, "account": transfer.account, "offset": *next }), data);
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
    send(ACK, json!({ "id": transfer.id, "account": transfer.account, "received": transfer.moved }), Vec::new());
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

    use crate::crypto::{from_base64, sha256};

    use super::*;

    /// A folder of the test's own.
    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("hawk-files-{}", new_id()));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn path(&self, name: &str) -> Local {
            Local::Path(self.0.join(name))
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

    /// The machine's side (agent/windows/service/files.cpp), in memory.
    struct Machine {
        files: Files,
        asked: mpsc::Receiver<(u8, Value, Vec<u8>)>,
        news: mpsc::Receiver<FilesNow>,
        folder: HashMap<String, Vec<u8>>,
        /// By their hash, as a real one keeps them.
        partial: HashMap<String, Vec<u8>>,
        uploads: HashMap<String, (String, u64, String)>,
        /// Whether what's on the screen takes files, and those it got.
        takes: bool,
        aimed: Vec<(f64, f64)>,
        dropped: Vec<Value>,
        now: FilesNow,
    }

    impl Machine {
        fn new() -> Self {
            let ((send, asked), (tell, news)) = (mpsc::channel(), mpsc::channel());
            let send = move |op, header, data| drop(send.send((op, header, data)));
            let files = Files::start(Box::new(send), "user".into(), move |now| drop(tell.send(now)));
            files.attach(true);
            let (folder, partial, uploads, aimed, dropped) = Default::default();
            Self { files, asked, news, folder, partial, uploads, takes: true, aimed, dropped, now: FilesNow::default() }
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
                    self.say(LISTING, json!({
                        "account": header["account"], "accounts": [{ "id": "user", "name": "ana" }, { "id": "system" }],
                        "dir": "C:\\Drop", "files": files, "places": true,
                    }), &[]);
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
                AIM => self.aimed.push((header["x"].as_f64().unwrap(), header["y"].as_f64().unwrap())),
                DROP => {
                    self.dropped.push(header["names"].clone());
                    if self.takes {
                        self.say(DROPPED, json!({ "id": id }), &[]);
                    } else {
                        self.say(ERROR, json!({ "id": id, "message": "something else is there now" }), &[]);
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
            machine.files.upload(name.into(), here.path(name), None).unwrap();
        }
        machine.until(is(TransferState::Done));
        for (name, size) in sizes {
            assert_eq!(machine.folder[name], some_data(size));
            machine.files.download(name.into(), size as u64, here.path(&format!("{name}-back"))).unwrap();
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
        machine.files.upload("up".into(), here.path("up"), None).unwrap();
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
    fn dropped_where_they_were_let_go() {
        let (here, mut machine) = (Folder::new(), Machine::new());
        machine.until(|now| now.places);
        for (name, size) in [("a", 700_000), ("b", 10), ("c", 200_000), ("d", 300_000)] {
            std::fs::write(here.0.join(name), some_data(size)).unwrap();
        }
        let send = |machine: &Machine, name: &str| machine.files.upload(name.into(), here.path(name), None).unwrap();
        // Together, once all are there, and without one cancelled meanwhile.
        let ids: Vec<_> = ["a", "b", "c"].map(|name| send(&machine, name)).into();
        machine.files.place(ids.clone(), 0.25, 0.5);
        machine.files.cancel(ids[2].clone());
        let there = |now: &FilesNow| now.transfers.iter().filter(|each| each.placed == Some(Placed::There)).count();
        machine.until(|now| there(now) == 2);
        assert_eq!((&machine.aimed[..], &machine.dropped[..]), (&[(0.25, 0.5)][..], &[json!(["a", "b"])][..]));

        // It can't, or the view drops: they stay in the folder.
        machine.takes = false;
        machine.files.place(vec![send(&machine, "b")], 0.0, 1.0);
        let why = |now: &FilesNow| now.transfers.last().and_then(|each| each.placed.clone());
        machine.until(|now| why(now) == Some(Placed::Not("something else is there now".into())));
        machine.files.place(vec![send(&machine, "d")], 0.0, 1.0);
        machine.files.attach(false);
        machine.until(|now| matches!(why(now), Some(Placed::Not(why)) if why.contains("connection")));
        machine.files.attach(true);
        machine.until(|now| now.transfers.last().unwrap().state == TransferState::Done);
        assert_eq!(machine.dropped.len(), 2);

        // Nothing left of it: the machine is told, and nothing waits.
        let id = send(&machine, "c");
        machine.files.place(vec![id.clone()], 0.0, 1.0);
        machine.files.cancel(id);
        machine.until(|now| now.transfers.last().unwrap().state == TransferState::Cancelled);
        while machine.dropped.len() < 3 {
            machine.answer();
        }
        assert_eq!(machine.dropped[2], json!([]));
    }

    #[test]
    fn everything_says_whose_folder_it_is() {
        let (here, machine) = (Folder::new(), Machine::new());
        std::fs::write(here.0.join("file"), b"data").unwrap();
        let web = Some("account:web");
        machine.files.choose("account:web".into());
        machine.files.upload("file".into(), here.path("file"), None).unwrap();
        machine.files.upload("other".into(), here.path("file"), Some("user".into())).unwrap();
        machine.files.download("back".into(), 4, here.path("back")).unwrap();
        machine.files.choose("user".into());
        let asked: Vec<_> = std::iter::from_fn(|| machine.ask()).collect();
        let whose = |name: &str| {
            let mut all = asked.iter().filter(|(_, header, _)| header["name"] == name);
            all.next().and_then(|(_, header, _)| header["account"].as_str())
        };
        assert_eq!((whose("file"), whose("other"), whose("back")), (web, Some("user"), web));
        let listed: Vec<_> = asked.iter().filter(|(op, ..)| *op == LIST).map(|(_, header, _)| header["account"].as_str()).collect();
        assert_eq!(listed, [Some("user"), web, Some("user")]);
        // Late, and another's.
        machine.say(LISTING, json!({ "account": "account:web", "dir": "/home/web", "files": [] }), &[]);
        let problem = "nobody is signed in on this computer";
        machine.say(LISTING, json!({ "account": "user", "accounts": [{ "id": "user" }], "dir": "", "files": [], "problem": problem }), &[]);
        let end = Instant::now() + Duration::from_secs(5);
        let last = loop {
            let now = machine.news.recv_timeout(Duration::from_secs(5)).unwrap();
            if now.error.is_some() || Instant::now() > end {
                break now;
            }
        };
        assert_eq!((last.dir, last.error.as_deref(), last.account.as_str()), (None, Some(problem), "user"));
        assert_eq!(last.accounts, [OfferedAccount { id: "user".into(), name: None }]);
    }

    #[test]
    fn refused_then_tried_again() {
        let (here, mut machine) = (Folder::new(), Machine::new());
        std::fs::write(here.0.join("file"), b"data").unwrap();
        machine.files.upload("file".into(), here.path("file"), None).unwrap();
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
    }

    /// As agent/windows/service/folder.cpp unpacks it.
    fn unpack(pack: &[u8]) -> HashMap<String, Option<Vec<u8>>> {
        let (length, rest) = pack.split_at(8);
        let length = u64::from_le_bytes(length.try_into().unwrap());
        let (index, mut rest) = rest.split_at(usize::try_from(length).unwrap());
        let index: Vec<Value> = serde_json::from_slice(index).unwrap();
        let mut files = HashMap::new();
        for entry in index {
            let data = entry.get("size").map(|size| {
                let (data, left) = rest.split_at(usize::try_from(size.as_u64().unwrap()).unwrap());
                rest = left;
                data.to_vec()
            });
            files.insert(entry["path"].as_str().unwrap().to_owned(), data);
        }
        assert!(rest.is_empty());
        files
    }

    #[test]
    fn whole_folders() {
        let folder = Folder::new();
        let root = folder.0.join("Photos");
        std::fs::create_dir_all(root.join("été/deep")).unwrap();
        std::fs::create_dir_all(root.join("empty")).unwrap();
        // Larger than a chunk, and smaller than one, and nothing.
        let big: Vec<u8> = (0..300_000_u32).map(|n| u8::try_from(n % 251).unwrap()).collect();
        std::fs::write(root.join("big.bin"), &big).unwrap();
        std::fs::write(root.join("nothing"), "").unwrap();
        for n in 0..500 {
            std::fs::write(root.join(format!("été/deep/{n}.txt")), format!("this is {n}")).unwrap();
        }

        let mut machine = Machine::new();
        machine.until(|now| now.places);
        let id = machine.files.upload("Photos".into(), folder.path("Photos"), None).unwrap();
        machine.files.place(vec![id], 0.5, 0.5);
        machine.until(|now| matches!(now.transfers.as_slice(), [one] if one.placed == Some(Placed::There)));
        assert_eq!(machine.dropped, [json!(["Photos"])]);
        assert_eq!(machine.now.transfers[0].message, None);

        let got = unpack(&machine.folder["Photos"]);
        assert_eq!(got.len(), 503);
        assert_eq!(got["big.bin"].as_ref(), Some(&big));
        assert_eq!(got["nothing"], Some(Vec::new()));
        assert_eq!(got["empty"], None);
        assert_eq!(got["été/deep/42.txt"].as_deref(), Some(b"this is 42".as_slice()));
    }

    #[test]
    fn an_empty_folder_and_a_missing_one() {
        let folder = Folder::new();
        std::fs::create_dir(folder.0.join("empty")).unwrap();
        let mut machine = Machine::new();
        machine.files.upload("empty".into(), folder.path("empty"), None).unwrap();
        machine.until(|now| matches!(now.transfers.as_slice(), [one] if one.state == TransferState::Done));
        assert!(unpack(&machine.folder["empty"]).is_empty());
        assert!(machine.files.upload("gone".into(), folder.path("gone"), None).is_err());
    }

    #[test]
    fn a_text_takes_the_place_of_the_one_there() {
        let folder = Folder::new();
        for text in ["the first, longer", "the second"] {
            write_whole(folder.path("setup.json"), text.as_bytes()).unwrap();
            assert_eq!(std::fs::read_to_string(folder.0.join("setup.json")).unwrap(), text);
        }
        assert_eq!(folder.names(), ["setup.json"]);
        assert!(write_whole(folder.path("missing/setup.json"), b"").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn links_in_a_folder() {
        use std::os::unix::fs::symlink;
        let folder = Folder::new();
        let root = folder.0.join("links");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(folder.0.join("outside.txt"), "outside").unwrap();
        symlink(folder.0.join("outside.txt"), root.join("file")).unwrap();
        symlink(&root, root.join("itself")).unwrap();
        symlink("nowhere", root.join("dead")).unwrap();
        let mut machine = Machine::new();
        machine.files.upload("links".into(), folder.path("links"), None).unwrap();
        machine.until(|now| matches!(now.transfers.as_slice(), [one] if one.state == TransferState::Done));
        assert_eq!(machine.now.transfers[0].message.as_deref(), Some("without 2 links in it"));
        let got = unpack(&machine.folder["links"]);
        assert_eq!(got, HashMap::from([("file".into(), Some(b"outside".to_vec()))]));
    }

}
