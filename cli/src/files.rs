//! `hawk files`, `hawk send` and `hawk get`: a machine's drop folder, and
//! files to and from it. How they're moved is the client's (`hawk_client::files`).

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

use hawk_client::files::{Files, FilesNow, Local, Transfer, TransferState};
use hawk_client::fleet::Permissions;
use hawk_client::may;
use hawk_client::protocol::{Command, Machine, Wants};
use hawk_client::session::{Reply, Request};
use hawk_client::view::Update;
use serde_json::json;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::link::{Heard, Link};
use crate::machines::{ago, clean, find};
use crate::progress::Progress;
use crate::run::confirm;
use crate::shell;

/// A machine that's out of reach for this long isn't waited for.
const PATIENCE: Duration = Duration::from_secs(120);

#[derive(Debug, clap::Args)]
pub struct On {
    /// The machine's name, or the start of it
    machine: String,
    /// Whose folder there: user (whoever is signed in), or an account's name
    #[arg(long = "as", value_name = "ACCOUNT")]
    account: Option<String>,
}

#[derive(Debug, clap::Args)]
pub struct List {
    #[command(flatten)]
    on: On,
    /// For programs to read
    #[arg(long)]
    json: bool,
}

#[derive(Debug, clap::Args)]
pub struct Send {
    #[command(flatten)]
    on: On,
    /// Files, and folders with all that's in them
    #[arg(required = true, value_name = "FILE")]
    files: Vec<PathBuf>,
}

#[derive(Debug, clap::Args)]
pub struct Get {
    #[command(flatten)]
    on: On,
    /// Their names, as `hawk files` lists them
    #[arg(required = true, value_name = "NAME")]
    names: Vec<String>,
    /// The folder to put them in, or for one file, what to call it
    #[arg(long, value_name = "PATH", default_value = ".")]
    to: PathBuf,
    /// Replace files that are here already
    #[arg(short, long)]
    force: bool,
}

/// Why it ended early.
enum Stop {
    /// Ctrl+C.
    Left,
    Failed(String),
}

impl From<String> for Stop {
    fn from(why: String) -> Self {
        Self::Failed(why)
    }
}

/// As a command ends.
fn ended(how: Result<ExitCode, Stop>) -> Result<ExitCode, String> {
    match how {
        Ok(code) => Ok(code),
        Err(Stop::Left) => Ok(ExitCode::from(130)),
        Err(Stop::Failed(why)) => Err(why),
    }
}

pub async fn list(link: &mut Link, wanted: List) -> Result<ExitCode, String> {
    let mut open = Open::start(link, &wanted.on, may::FILES_SEE).await?;
    let listed = open.until(|now| now.dir.is_some() || now.error.is_some()).await;
    let (now, name) = (open.now.clone(), open.name.clone());
    open.close();
    if let Err(stop) = listed {
        return ended(Err(stop));
    }
    if let Some(why) = now.error {
        return Err(format!("{name}: {why}"));
    }
    if wanted.json {
        let one = |file: &hawk_client::files::RemoteFile| {
            json!({ "name": file.name, "size": file.size, "modified": file.modified })
        };
        let all: serde_json::Value = now.remote.iter().map(one).collect();
        crate::print(&format!("{all:#}\n"));
        return Ok(ExitCode::SUCCESS);
    }
    eprintln!("In {} on {name}:", clean(now.dir.as_deref().unwrap_or_default()));
    let names: Vec<String> = now.remote.iter().map(|file| clean(&file.name)).collect();
    let width = names.iter().map(|name| name.chars().count()).max().unwrap_or(0);
    let line = |(name, file): (&String, &hawk_client::files::RemoteFile)| {
        format!("{name:width$}  {:>8}  {}\n", size(file.size), ago(crate::now() - file.modified))
    };
    let all: String = names.iter().zip(&now.remote).map(line).collect();
    if all.is_empty() { eprintln!("nothing yet") } else { crate::print(&all) }
    Ok(ExitCode::SUCCESS)
}

pub async fn send(link: &mut Link, wanted: Send) -> Result<ExitCode, String> {
    // Before anything is sent: one that's mistyped is worth knowing first.
    for path in &wanted.files {
        std::fs::metadata(path).map_err(|error| format!("{}: {error}", path.display()))?;
    }
    let mut open = Open::start(link, &wanted.on, may::FILES_SEND).await?;
    let files = match open.until_there().await {
        Ok(files) => files,
        Err(stop) => return ended(Err(stop)),
    };
    for path in &wanted.files {
        // "." and ".." have a name too.
        let path = if path.file_name().is_some() { path.clone() } else { path.canonicalize().unwrap_or_else(|_| path.clone()) };
        let added = files.upload(String::new(), Local::Path(path.clone()), None);
        added.map_err(|error| format!("{}: {error:#}", path.display()))?;
    }
    let how = open.move_all(wanted.files.len()).await;
    // What's there of one that isn't done stays there, to go on with.
    open.close();
    ended(how)
}

pub async fn get(link: &mut Link, wanted: Get) -> Result<ExitCode, String> {
    let places = places(&wanted.names, &wanted.to, wanted.force)?;
    let mut open = Open::start(link, &wanted.on, may::FILES_GET).await?;
    let files = match open.until_there().await {
        Ok(files) => files,
        Err(stop) => return ended(Err(stop)),
    };
    let mut added = Ok(());
    for (name, place) in wanted.names.iter().zip(places) {
        // The machine says how large it is, or that there's none.
        let shown = place.display().to_string();
        added = files.download(name.clone(), 0, Local::Path(place)).map(drop).map_err(|error| format!("{shown}: {error:#}"));
        if added.is_err() {
            break;
        }
    }
    let how = match added {
        Ok(()) => open.move_all(wanted.names.len()).await,
        Err(why) => Err(Stop::Failed(why)),
    };
    // What's here of one that isn't done is of no use.
    open.let_go().await;
    open.close();
    ended(how)
}

/// Where each goes here.
fn places(names: &[String], to: &Path, force: bool) -> Result<Vec<PathBuf>, String> {
    let mut places: Vec<PathBuf> = Vec::new();
    for name in names {
        if Path::new(name).file_name() != Some(name.as_ref()) {
            return Err(format!("{name} isn't the name of a file in the machine's drop folder: `hawk files` lists them"));
        }
        let place = match names {
            _ if to.is_dir() => to.join(name),
            [_] => to.to_owned(),
            _ => return Err(format!("{} isn't a folder", to.display())),
        };
        if places.contains(&place) {
            return Err(format!("{name} is there twice"));
        }
        if place.is_dir() {
            return Err(format!("{} is a folder", place.display()));
        }
        if !force && place.exists() {
            return Err(format!("{} is here already: --force replaces it, and --to puts it elsewhere", place.display()));
        }
        places.push(place);
    }
    Ok(places)
}

/// Why its files can't be used now, if so.
fn no_files(machine: &Machine) -> Option<String> {
    let name = clean(&machine.name);
    if machine.fleet.is_none() {
        Some(format!("{name} hasn't been added to a fleet yet: add it in the dashboard or the app"))
    } else if !machine.has_files() || !machine.permissions.has_files() {
        Some(format!("you may not use files on {name}"))
    } else if !machine.online {
        Some(format!("{name} is offline"))
    } else {
        None
    }
}

/// Whose folder, if they may do that with it.
fn whose(permissions: &Permissions, wanted: Option<&str>, may: &str) -> Result<String, String> {
    let account = wanted.map_or_else(|| permissions.files_account().to_owned(), shell::account);
    if permissions.has(&format!("{may}@{account}")) {
        return Ok(account);
    }
    Err(match may {
        may::FILES_SEND => "you may not send files there",
        may::FILES_GET => "you may not get files from there",
        _ => "you may not see the files there",
    }
    .into())
}

/// A machine that's open for its files.
struct Open<'a> {
    link: &'a mut Link,
    name: String,
    wanted: Option<String>,
    may: &'static str,
    /// From the first time it lets us in: transfers outlast a dropped link.
    files: Option<Arc<Files>>,
    now: FilesNow,
    told: mpsc::UnboundedReceiver<FilesNow>,
    tell: mpsc::UnboundedSender<FilesNow>,
    accepted: bool,
    elevated: bool,
    away: Option<Instant>,
    asking: Option<JoinHandle<bool>>,
    progress: Progress,
}

impl<'a> Open<'a> {
    async fn start(link: &'a mut Link, on: &On, may: &'static str) -> Result<Self, String> {
        link.ready().await?;
        let machine = find(&link.machines, &on.machine)?;
        if let Some(why) = no_files(machine) {
            return Err(why);
        }
        let name = clean(&machine.name);
        whose(&machine.permissions, on.account.as_deref(), may).map_err(|why| format!("{name}: {why}"))?;
        link.client.open(&machine.id, Wants::Tools);
        let (tell, told) = mpsc::unbounded_channel();
        Ok(Self {
            link,
            name,
            wanted: on.account.clone(),
            may,
            files: None,
            now: FilesNow::default(),
            told,
            tell,
            accepted: false,
            elevated: false,
            away: Some(Instant::now()),
            asking: None,
            progress: Progress::default(),
        })
    }

    fn close(&mut self) {
        self.progress.show(None);
        self.link.client.stop();
    }

    async fn until_there(&mut self) -> Result<Arc<Files>, Stop> {
        // It lists its folder as soon as it can be asked.
        self.until(|now| now.dir.is_some() || now.error.is_some()).await?;
        match (&self.files, &self.now.error) {
            (Some(files), None) => Ok(Arc::clone(files)),
            (_, why) => Err(Stop::Failed(format!("{}: {}", self.name, clean(why.as_deref().unwrap_or("it has no folder"))))),
        }
    }

    /// Until this is so of its files.
    async fn until(&mut self, so: impl Fn(&FilesNow) -> bool) -> Result<(), Stop> {
        let mut interrupted = signal(SignalKind::interrupt()).map_err(|error| error.to_string())?;
        while !so(&self.now) {
            self.step(&mut interrupted).await?;
        }
        Ok(())
    }

    /// Takes whatever comes next.
    async fn step(&mut self, interrupted: &mut tokio::signal::unix::Signal) -> Result<(), Stop> {
        let gone = self.away.map(|since| since + PATIENCE);
        let asking = self.asking.is_some();
        tokio::select! {
            heard = self.link.next() => self.hear(heard)?,
            Some(now) = self.told.recv() => self.now = now,
            given = async { self.asking.as_mut().expect("it's asked").await }, if asking => {
                self.asking = None;
                if !given.unwrap_or(false) {
                    return Err(Stop::Failed("it wasn't confirmed with a code".into()));
                }
                self.away = Some(Instant::now());
                drop(self.link.client.act(|view| Ok(Command::elevate(view.machine_id()))));
            }
            () = async { tokio::time::sleep_until(gone.expect("it's away").into()).await }, if gone.is_some() && !asking => {
                return Err(Stop::Failed(format!("{} is out of reach", self.name)));
            }
            _ = interrupted.recv() => return Err(Stop::Left),
        }
        Ok(())
    }

    fn hear(&mut self, heard: Heard) -> Result<(), Stop> {
        match heard {
            Heard::View(Update::Accepted { permissions, answer }) => {
                if !answer.files {
                    return Err(Stop::Failed(format!("files are turned off on {}", self.name)));
                }
                if self.files.is_none() {
                    let account = whose(&permissions, self.wanted.as_deref(), self.may)?;
                    self.files = Some(Arc::new(self.start_files(account)));
                }
                self.accepted = true;
            }
            Heard::View(Update::Elevated(elevated)) => {
                self.elevated = elevated;
                if !elevated && self.asking.is_none() {
                    self.progress.show(None);
                    self.asking = Some(tokio::spawn(confirm(Arc::clone(&self.link.api))));
                }
            }
            Heard::View(Update::Message(Reply::File, message)) => {
                if let Some(files) = &self.files {
                    files.handle(message);
                }
            }
            Heard::View(Update::Ended) => (self.accepted, self.elevated) = (false, false),
            Heard::Changed if !self.link.is_connected() => (self.accepted, self.elevated) = (false, false),
            Heard::View(Update::Rejected(reason)) | Heard::Refused(reason) | Heard::Over(reason) => {
                return Err(Stop::Failed(reason));
            }
            Heard::Changed | Heard::View(_) | Heard::Machine(..) => return Ok(()),
        }
        let there = self.accepted && self.elevated;
        if let Some(files) = &self.files {
            files.attach(there);
        }
        self.away = if there { None } else { self.away.or_else(|| Some(Instant::now())) };
        Ok(())
    }

    fn start_files(&self, account: String) -> Files {
        let (client, tell) = (self.link.client.clone(), self.tell.clone());
        let send = move |op, header: serde_json::Value, data: Vec<u8>| {
            // It's on its way; this would only wait for the answer.
            drop(client.act(move |view| view.message(Request::File, op, &header, &data)));
        };
        Files::start(Box::new(send), account, move |now| drop(tell.send(now)))
    }

    /// Until these transfers are over, saying how each went.
    async fn move_all(&mut self, count: usize) -> Result<ExitCode, Stop> {
        let mut interrupted = signal(SignalKind::interrupt()).map_err(|error| error.to_string())?;
        let mut told = vec![false; count];
        let mut speed = Speed::start();
        loop {
            for (transfer, told) in self.now.transfers.iter().zip(&mut told) {
                if let Some(line) = outcome(transfer).filter(|_| !*told) {
                    self.progress.show(None);
                    eprintln!("{line}");
                    *told = true;
                }
            }
            if told.iter().all(|told| *told) {
                break;
            }
            if self.asking.is_none() {
                let line = if self.away.is_some() {
                    format!("Waiting for {} to come back", self.name)
                } else {
                    how_far(&self.now.transfers, &mut speed)
                };
                self.progress.show(Some(line));
            }
            self.step(&mut interrupted).await?;
        }
        let well = self.now.transfers.iter().all(|transfer| transfer.state == TransferState::Done);
        Ok(if well { ExitCode::SUCCESS } else { ExitCode::FAILURE })
    }

    /// Removes what's here of downloads that aren't done.
    async fn let_go(&mut self) {
        let Some(files) = self.files.take() else { return };
        for transfer in &self.now.transfers {
            files.cancel(transfer.id.clone());
            files.dismiss(transfer.id.clone());
        }
        let gone = async {
            while !self.now.transfers.is_empty() {
                let Some(now) = self.told.recv().await else { return };
                self.now = now;
            }
        };
        let _ = tokio::time::timeout(Duration::from_secs(2), gone).await;
    }
}

/// How one went, once it's over.
fn outcome(transfer: &Transfer) -> Option<String> {
    let name = clean(&transfer.name);
    let why = transfer.message.as_deref().map(clean);
    Some(match transfer.state {
        TransferState::Done => {
            let done = if transfer.up { "sent" } else { "here" };
            let renamed = transfer.saved_as.as_ref().filter(|saved| **saved != transfer.name);
            let renamed = renamed.map_or_else(String::new, |saved| format!(" as {}", clean(saved)));
            let why = why.map_or_else(String::new, |why| format!(", {why}"));
            format!("{name}: {done}{renamed}, {}{why}", size(transfer.size))
        }
        TransferState::Failed => format!("{name}: {}", why.unwrap_or_else(|| "it failed".into())),
        TransferState::Cancelled => format!("{name}: cancelled"),
        _ => return None,
    })
}

/// How much moved in the last few seconds.
struct Speed {
    since: Instant,
    from: Option<u64>,
    rate: u64,
}

impl Speed {
    const OVER: Duration = Duration::from_secs(2);

    fn start() -> Self {
        Self { since: Instant::now(), from: None, rate: 0 }
    }

    fn at(&mut self, moved: u64) -> u64 {
        let elapsed = self.since.elapsed();
        // One that was resumed starts far on.
        let Some(from) = self.from else {
            self.from = (moved > 0).then_some(moved);
            self.since = Instant::now();
            return 0;
        };
        if elapsed >= Self::OVER {
            let milliseconds = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX).max(1);
            self.rate = moved.saturating_sub(from).saturating_mul(1000) / milliseconds;
            (self.since, self.from) = (Instant::now(), Some(moved));
        }
        self.rate
    }
}

fn how_far(transfers: &[Transfer], speed: &mut Speed) -> String {
    let (moved, all) = transfers.iter().fold((0, 0), |(moved, all), one| (moved + one.moved, all + one.size));
    let rate = speed.at(moved);
    let going: Vec<&Transfer> = transfers.iter().filter(|one| outcome(one).is_none()).collect();
    let what = match going[..] {
        [] => String::new(),
        [only] => clean(&only.name),
        _ => format!("{} files", going.len()),
    };
    if moved == 0 && going.iter().any(|one| one.state == TransferState::Hashing) {
        return format!("{what}: reading it");
    }
    let percent = (moved * 100).checked_div(all).unwrap_or(0);
    let rate = if rate > 0 { format!(", {}/s", size(rate)) } else { String::new() };
    format!("{what}: {percent}% of {}{rate}", size(all))
}

pub fn size(bytes: u64) -> String {
    let mut unit = "B";
    let mut of = 1;
    for (next, name) in [(1_000, "KB"), (1_000_000, "MB"), (1_000_000_000, "GB"), (1_000_000_000_000, "TB")] {
        if bytes >= next {
            (of, unit) = (next, name);
        }
    }
    let tenths = bytes / (of / 10).max(1);
    if of == 1 || tenths >= 100 { format!("{} {unit}", bytes / of) } else { format!("{}.{} {unit}", tenths / 10, tenths % 10) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_short() {
        let all = [(0, "0 B"), (999, "999 B"), (1_000, "1.0 KB"), (1_250_000, "1.2 MB"), (43_900_000, "43 MB"), (7_500_000_000, "7.5 GB")];
        for (bytes, shown) in all {
            assert_eq!(size(bytes), shown);
        }
    }

    #[test]
    fn nothing_here_is_replaced_by_accident() {
        let folder = std::env::temp_dir().join(format!("hawk-places-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("inside")).unwrap();
        std::fs::write(folder.join("here"), "").unwrap();
        let names = |names: &[&str]| names.iter().map(|one| (*one).to_owned()).collect::<Vec<_>>();
        assert_eq!(places(&names(&["a", "b"]), &folder, false).unwrap(), [folder.join("a"), folder.join("b")]);
        assert_eq!(places(&names(&["a"]), &folder.join("other"), false).unwrap(), [folder.join("other")]);
        assert!(places(&names(&["a", "b"]), &folder.join("other"), false).unwrap_err().contains("isn't a folder"));
        assert!(places(&names(&["here"]), &folder, false).unwrap_err().contains("here already"));
        assert_eq!(places(&names(&["here"]), &folder, true).unwrap(), [folder.join("here")]);
        assert!(places(&names(&["inside"]), &folder, true).unwrap_err().contains("is a folder"));
        assert!(places(&names(&["a", "a"]), &folder, false).unwrap_err().contains("twice"));
        for outside in ["../a", "a/b", "..", "", "/etc/passwd"] {
            assert!(places(&names(&[outside]), &folder, true).is_err(), "{outside}");
        }
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn whose_folder_it_is() {
        let may = |text: &str| Permissions::read(text).unwrap();
        assert_eq!(whose(&may("files.get@user"), None, may::FILES_GET), Ok("user".into()));
        assert_eq!(whose(&may("files.get@account:web"), None, may::FILES_GET), Ok("account:web".into()));
        assert_eq!(whose(&may("files.send@account:web"), Some("web"), may::FILES_SEND), Ok("account:web".into()));
        assert!(whose(&may("files.get@user"), None, may::FILES_SEND).unwrap_err().contains("may not send"));
    }
}
