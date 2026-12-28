//! A folder a viewer sent, packed into one file, so that it arrives, resumes
//! and is checked as one. The format is agent/windows/service/folder.hpp's:
//!
//!   8 bytes   the index's length, little-endian
//!   index     JSON: [{"path": "sub/a.txt", "size": 5}, {"path": "empty"}]
//!   the files' contents, one after the other, in that order

use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use serde::Deserialize;

use crate::files::{UNPACKING_END, because, give_name, names, safe_name};

const MAX_INDEX: u64 = 32 * 1024 * 1024;
const MAX_ENTRIES: usize = 100_000;
const MAX_DEPTH: usize = 100;
const PIECE: u64 = 1024 * 1024;

const MALFORMED: &str = "the folder didn't arrive as it should; send it again";

/// Unpacks one into a hidden folder beside it, on a thread of its own, and
/// names that once it's all there. Nothing in the pack can name a place
/// outside it. Dropping this gives up, and leaves nothing unpacked.
pub struct Unpack {
    pub packed: PathBuf,
    stop: Arc<AtomicBool>,
    result: Receiver<Result<String, String>>,
}

impl Unpack {
    pub fn start(folder: PathBuf, packed: PathBuf, name: String) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let (tell, result) = channel();
        let (stopped, from) = (stop.clone(), packed.clone());
        std::thread::spawn(move || {
            let _ = tell.send(unpack(&stopped, &folder, &from, &name));
        });
        Self { packed, stop, result }
    }

    /// Nothing until it's over, then the name it got or why it has none.
    pub fn result(&self) -> Option<Result<String, String>> {
        match self.result.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("couldn't unpack the folder".to_owned())),
        }
    }
}

impl Drop for Unpack {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

#[derive(Deserialize)]
struct Entry {
    path: String,
    /// None for a folder, only listed when it's empty.
    size: Option<u64>,
}

struct Item {
    /// Each safe in its folder.
    names: Vec<String>,
    size: Option<u64>,
}

/// The folder being filled, removed unless it got its name.
struct Unfinished(Option<PathBuf>);

impl Drop for Unfinished {
    fn drop(&mut self) {
        if let Some(path) = &self.0 {
            let _ = fs::remove_dir_all(path);
        }
    }
}

/// What's in the pack, up to the first file's contents. None unless every
/// path is good and the sizes add up.
fn read_index(file: &mut impl Read, whole: u64) -> Option<Vec<Item>> {
    let mut length = [0; 8];
    file.read_exact(&mut length).ok()?;
    let length = u64::from_le_bytes(length);
    let mut left = whole.checked_sub(8)?.checked_sub(length).filter(|_| length <= MAX_INDEX)?;
    let mut index = vec![0; usize::try_from(length).ok()?];
    file.read_exact(&mut index).ok()?;
    let entries: Vec<Entry> = serde_json::from_slice(&index).ok()?;
    if entries.len() > MAX_ENTRIES {
        return None;
    }
    let items = entries.into_iter().map(|entry| {
        left = left.checked_sub(entry.size.unwrap_or(0))?;
        let parts: Vec<&str> = entry.path.split('/').collect();
        if parts.len() > MAX_DEPTH || parts.iter().any(|part| matches!(*part, "" | "." | "..")) {
            return None;
        }
        Some(Item { names: parts.into_iter().map(safe_name).collect(), size: entry.size })
    });
    let items = items.collect::<Option<_>>()?;
    (left == 0).then_some(items)
}

fn unpack(stop: &AtomicBool, folder: &Path, packed: &Path, name: &str) -> Result<String, String> {
    let unread = because("read what arrived");
    let file = File::open(packed).map_err(&unread)?;
    let whole = file.metadata().map_err(&unread)?.len();
    let mut file = BufReader::new(file);
    let Some(items) = read_index(&mut file, whole) else {
        let _ = fs::remove_file(packed);
        return Err(MALFORMED.to_owned());
    };

    let hidden = packed.with_extension(UNPACKING_END.trim_start_matches('.'));
    // From an agent that stopped halfway.
    let _ = fs::remove_dir_all(&hidden);
    fs::create_dir(&hidden).map_err(because("make the folder"))?;
    let mut unfinished = Unfinished(Some(hidden.clone()));
    let mut made = HashSet::new();
    for item in &items {
        let mut parent = hidden.clone();
        let folders = item.names.len() - usize::from(item.size.is_some());
        for name in &item.names[..folders] {
            parent.push(name);
            if !made.contains(&parent) {
                make(&parent).map_err(because("make a folder in it"))?;
                made.insert(parent.clone());
            }
        }
        if stop.load(Relaxed) {
            return Err("cancelled".to_owned());
        }
        let (Some(size), Some(name)) = (item.size, item.names.last()) else { continue };
        let unsaved = because("save a file in it");
        let mut into = create(&parent, name).map_err(&unsaved)?;
        let mut left = size;
        while left > 0 {
            let piece = left.min(PIECE);
            if io::copy(&mut (&mut file).take(piece), &mut into).map_err(&unsaved)? != piece {
                return Err(MALFORMED.to_owned());
            }
            left -= piece;
            if stop.load(Relaxed) {
                return Err("cancelled".to_owned());
            }
        }
    }
    let name = give_name(&hidden, folder, name, true).map_err(because("give the folder its name"))?;
    unfinished.0 = None;
    let _ = fs::remove_file(packed);
    Ok(name)
}

/// Two whose names became the same become one.
fn make(path: &Path) -> io::Result<()> {
    match fs::create_dir(path) {
        Err(error) if error.kind() == ErrorKind::AlreadyExists && path.symlink_metadata()?.is_dir() => Ok(()),
        made => made,
    }
}

fn create(folder: &Path, name: &str) -> io::Result<File> {
    for name in names(name, false) {
        match OpenOptions::new().write(true).create_new(true).open(folder.join(name)) {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            created => return created,
        }
    }
    Err(io::Error::other("too many have the same name"))
}
