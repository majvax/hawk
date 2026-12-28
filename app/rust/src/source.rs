//! What an upload is read from: a file, or a folder packed into one as
//! agent/windows/service/folder.hpp has it. Nothing is copied for that: the pack
//! is read from the folder's own files as it's sent.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

/// What the machine takes, at most.
const MAX_ENTRIES: usize = 100_000;

pub enum Source {
    File { file: File, size: u64 },
    Folder(Folder),
}

pub struct Folder {
    root: PathBuf,
    /// Folders in it yet to be looked into, relative to it.
    todo: Vec<PathBuf>,
    index: Vec<Value>,
    /// Until all of it has been looked into, without where they start.
    files: Vec<Packed>,
    /// The index, as it's sent. Empty until then.
    head: Vec<u8>,
    size: u64,
    left_out: usize,
    /// The one read last: small pieces of it are read in a row.
    open: Option<(usize, File)>,
}

struct Packed {
    path: PathBuf,
    start: u64,
    size: u64,
}

impl Source {
    pub fn file(file: File) -> Result<Self> {
        let about = file.metadata()?;
        ensure!(about.is_file(), "only a file stored on this device can be sent");
        Ok(Self::File { file, size: about.len() })
    }

    pub fn folder(root: PathBuf) -> Self {
        let (index, files, head) = Default::default();
        Self::Folder(Folder { root, todo: vec![PathBuf::new()], index, files, head, size: 0, left_out: 0, open: None })
    }

    pub fn is_folder(&self) -> bool {
        matches!(self, Self::Folder(_))
    }

    /// A folder's isn't known until it has been looked into.
    pub fn size(&self) -> u64 {
        match self {
            Self::File { size, .. } => *size,
            Self::Folder(folder) => folder.size,
        }
    }

    /// Looks into one more folder. True once there's none left, and it can be read.
    pub fn look(&mut self) -> Result<bool> {
        match self {
            Self::File { .. } => Ok(true),
            Self::Folder(folder) => folder.look(),
        }
    }

    /// What to say wasn't sent of it.
    pub fn left_out(&self) -> Option<String> {
        match self {
            Self::Folder(Folder { left_out: 1, .. }) => Some("without a link in it".into()),
            Self::Folder(Folder { left_out: links @ 2.., .. }) => Some(format!("without {links} links in it")),
            _ => None,
        }
    }

    pub fn read_at(&mut self, offset: u64, length: usize) -> Result<Vec<u8>> {
        let mut data = vec![0; length];
        match self {
            Self::File { file, .. } => read(file, offset, &mut data)?,
            Self::Folder(folder) => folder.read_at(offset, &mut data)?,
        }
        Ok(data)
    }
}

fn read(file: &mut File, offset: u64, into: &mut [u8]) -> std::io::Result<()> {
    file.seek(SeekFrom::Start(offset))?;
    file.read_exact(into)
}

impl Folder {
    fn look(&mut self) -> Result<bool> {
        let Some(inside) = self.todo.pop() else { return Ok(true) };
        let path = self.root.join(&inside);
        let mut empty = true;
        for entry in std::fs::read_dir(&path).with_context(|| path.display().to_string())? {
            let entry = entry?;
            let (path, inside) = (entry.path(), inside.join(entry.file_name()));
            let failed = || path.display().to_string();
            empty = false;
            let link = entry.file_type()?.is_symlink();
            let about = match std::fs::metadata(&path) {
                Err(_) if link => None,
                about => Some(about.with_context(failed)?),
            };
            // A link to a file is sent as the file. One to a folder could lead anywhere, even back here.
            let Some(about) = about.filter(|about| about.is_file() || about.is_dir() && !link) else {
                self.left_out += 1;
                continue;
            };
            if about.is_dir() {
                self.todo.push(inside);
            } else {
                self.index.push(json!({ "path": sent_as(&inside), "size": about.len() }));
                self.files.push(Packed { path, start: 0, size: about.len() });
            }
            ensure!(self.index.len() + self.todo.len() <= MAX_ENTRIES, "it holds over {MAX_ENTRIES} files");
        }
        if empty && inside != Path::new("") {
            self.index.push(json!({ "path": sent_as(&inside) }));
        }
        if self.todo.is_empty() {
            self.pack()?;
        }
        Ok(self.todo.is_empty())
    }

    fn pack(&mut self) -> Result<()> {
        let index = serde_json::to_vec(&std::mem::take(&mut self.index))?;
        self.head = [&(index.len() as u64).to_le_bytes(), index.as_slice()].concat();
        self.size = self.head.len() as u64;
        for file in &mut self.files {
            file.start = self.size;
            self.size += file.size;
        }
        Ok(())
    }

    fn read_at(&mut self, mut offset: u64, mut into: &mut [u8]) -> Result<()> {
        let head = usize::try_from(offset).ok().and_then(|offset| self.head.get(offset..)).unwrap_or_default();
        let length = head.len().min(into.len());
        into[..length].copy_from_slice(&head[..length]);
        (offset, into) = (offset + length as u64, &mut into[length..]);

        let mut at = self.files.partition_point(|file| file.start + file.size <= offset);
        while !into.is_empty() {
            let file = self.files.get(at).context("that's past its end")?;
            let left = usize::try_from(file.start + file.size - offset).unwrap_or(usize::MAX);
            let length = left.min(into.len());
            if length > 0 {
                let failed = || file.path.display().to_string();
                if self.open.as_ref().is_none_or(|(open, _)| *open != at) {
                    self.open = Some((at, File::open(&file.path).with_context(failed)?));
                }
                let (_, open) = self.open.as_mut().context("it was just opened")?;
                read(open, offset - file.start, &mut into[..length]).with_context(failed)?;
            }
            (offset, into) = (offset + length as u64, &mut into[length..]);
            at += 1;
        }
        Ok(())
    }
}

fn sent_as(path: &Path) -> String {
    let names: Vec<_> = path.iter().map(|name| name.to_string_lossy()).collect();
    names.join("/")
}
