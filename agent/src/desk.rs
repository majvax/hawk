//! The screen of whoever is signed in. As a service the agent is root, and the
//! desktop is the user's: a helper, this same program started as them, watches
//! and controls it, and is told what to do over its standard input. It has
//! none of the machine's keys.
//!
//! Both ways: a length of 4 bytes, a kind of 1, and that much. Pictures are as
//! they are; all else is JSON.

use std::os::fd::AsFd;
use std::process::Stdio;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::unix::pipe;
use tokio::process::{Child, Command};
use tokio::sync::{mpsc, watch};
use tokio::time::{Instant, timeout};

use crate::account::{Account, Accounts};
use crate::screen::input::Input;
use crate::screen::{self, Display, Event, Local, Rate};

const JSON: u8 = 0;
const PICTURE: u8 = 1;
/// A whole picture of the largest size there is stays well under this.
const MAX_FRAME: usize = 32 << 20;
/// Between looks at who is signed in.
const LOOK: Duration = Duration::from_secs(2);
/// Before starting a helper that ended by itself again.
const RETRY: Duration = Duration::from_secs(5);
const LOOK_FOR_SCREEN: Duration = Duration::from_secs(15);
/// The first look tries the encoders out.
const FIRST_LOOK: Duration = Duration::from_secs(10);

#[derive(Debug, Serialize, Deserialize)]
enum Order {
    /// Which run it is comes back with all that's told of it.
    Start { run: u64, display: Option<String>, only_primary: bool, rate: Rate },
    Stop,
    Show(String),
    OnlyPrimary(bool),
    Rate(Rate),
    Keyframe,
    Act(Input, String),
}

#[derive(Debug, Serialize, Deserialize)]
enum Told {
    /// Whether there's a screen to watch.
    There(bool),
    Displays(u64, Vec<Display>, String),
    Rate(u64, Rate),
    Failed(u64, String),
}

type Events = mpsc::Sender<Event>;
type Wanted = Arc<Mutex<Option<(u64, Events)>>>;

enum Asked {
    Start(Order, u64, Events),
    Order(Order),
}

pub struct Desk {
    /// None until it's known.
    there: watch::Receiver<Option<bool>>,
    asked: mpsc::UnboundedSender<Asked>,
    runs: u64,
}

/// The screen while someone watches. Dropping it ends that, and lets go of
/// whatever is held down.
pub struct Screen {
    asked: mpsc::UnboundedSender<Asked>,
    events: mpsc::Receiver<Event>,
}

async fn write_frame(to: &mut (impl AsyncWrite + Unpin), kind: u8, frame: &[u8]) -> std::io::Result<()> {
    let length = u32::try_from(frame.len()).unwrap_or(u32::MAX).to_le_bytes();
    to.write_all(&[&length[..], &[kind]].concat()).await?;
    to.write_all(frame).await
}

/// None at the end, or once it makes no sense.
async fn read_frame(from: &mut (impl AsyncRead + Unpin)) -> Option<(u8, Vec<u8>)> {
    let mut head = [0; 5];
    from.read_exact(&mut head).await.ok()?;
    let [length @ .., kind] = head;
    let length = usize::try_from(u32::from_le_bytes(length)).ok().filter(|length| *length <= MAX_FRAME)?;
    let mut frame = vec![0; length];
    from.read_exact(&mut frame).await.ok()?;
    Some((kind, frame))
}

fn json(value: &impl Serialize) -> Vec<u8> {
    serde_json::to_vec(value).expect("it's plain data")
}

// --- The agent's side ---

/// One user's.
struct Helper {
    uid: u32,
    orders: mpsc::UnboundedSender<Order>,
    /// The run whose events are wanted, and where.
    wanted: Wanted,
    /// Closed once it has ended.
    ended: watch::Receiver<()>,
}

impl Helper {
    fn start(account: &Account, there: &watch::Sender<Option<bool>>) -> std::io::Result<Self> {
        // Whatever has become of the file since this started.
        let mut command = Command::new("/proc/self/exe");
        account.enter(&mut command);
        if let Some(journal) = std::env::var_os("JOURNAL_STREAM") {
            command.env("JOURNAL_STREAM", journal);
        }
        command.arg("desktop").stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut child = command.spawn()?;
        let (mut to, mut from) = (child.stdin.take().expect("it's piped"), child.stdout.take().expect("it's piped"));
        let _ = rustix::pipe::fcntl_setpipe_size(from.as_fd(), 1 << 20);
        let (orders, mut ordered) = mpsc::unbounded_channel::<Order>();
        let wanted = Wanted::default();
        let (alive, ended) = watch::channel(());
        tokio::spawn(async move {
            while let Some(order) = ordered.recv().await {
                if write_frame(&mut to, JSON, &json(&order)).await.is_err() {
                    break;
                }
            }
            // Which it takes for the end, once this is dropped.
        });
        let (reading, there) = (Arc::clone(&wanted), there.clone());
        tokio::spawn(async move {
            while let Some((kind, frame)) = read_frame(&mut from).await {
                let Some((run, event)) = heard(kind, frame, &there) else { continue };
                let events = lock(&reading).as_ref().filter(|(wanted, _)| *wanted == run).map(|(_, events)| events.clone());
                if let Some(events) = events {
                    let _ = events.send(event).await;
                }
            }
            *lock(&reading) = None;
            finish(child).await;
            drop(alive);
        });
        Ok(Self { uid: account.uid, orders, wanted, ended })
    }

    fn is_over(&self) -> bool {
        self.ended.has_changed().is_err()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// It ends by itself once nobody talks to it.
async fn finish(mut child: Child) {
    if timeout(Duration::from_secs(3), child.wait()).await.is_err() {
        let _ = child.kill().await;
    }
}

/// What a helper said, and of which run.
fn heard(kind: u8, frame: Vec<u8>, there: &watch::Sender<Option<bool>>) -> Option<(u64, Event)> {
    if kind == PICTURE {
        let (head, data) = frame.split_first_chunk::<17>()?;
        let number = |at: usize| u64::from_le_bytes(head[at..at + 8].try_into().expect("8 bytes"));
        let event = Event::Picture { keyframe: head[16] != 0, time: number(8).cast_signed(), data: data.to_vec() };
        return Some((number(0), event));
    }
    match serde_json::from_slice(&frame).ok()? {
        Told::There(is) => {
            there.send_if_modified(|there| there.replace(is) != Some(is));
            None
        }
        Told::Displays(run, displays, shown) => Some((run, Event::Displays(displays, shown))),
        Told::Rate(run, rate) => Some((run, Event::Rate(rate))),
        Told::Failed(run, why) => Some((run, Event::Failed(why))),
    }
}

/// Has a helper with whoever is signed in, as they come and go.
async fn attend(accounts: Accounts, there: watch::Sender<Option<bool>>, mut asked: mpsc::UnboundedReceiver<Asked>) {
    let mut helper: Option<Helper> = None;
    let mut started: Option<Instant> = None;
    let mut look = tokio::time::interval(LOOK);
    loop {
        tokio::select! {
            asked = asked.recv() => match (asked, &helper) {
                (None, _) => return,
                (Some(Asked::Order(order)), Some(helper)) => drop(helper.orders.send(order)),
                (Some(Asked::Start(order, run, events)), Some(helper)) => {
                    *lock(&helper.wanted) = Some((run, events));
                    let _ = helper.orders.send(order);
                }
                // Dropping where events would go says that there are none.
                (Some(_), None) => {}
            },
            _ = look.tick() => {
                let who = accounts.at_the_screen();
                let same = |helper: &Helper| who == Some(helper.uid) && !helper.is_over();
                if helper.as_ref().is_some_and(same) {
                    continue;
                }
                if helper.take().is_some() || who.is_none() {
                    there.send_if_modified(|there| there.replace(false) != Some(false));
                }
                let Some(uid) = who.filter(|_| started.is_none_or(|started| started.elapsed() > RETRY)) else { continue };
                started = Some(Instant::now());
                let Some(who) = accounts.user().filter(|user| user.uid == uid) else { continue };
                match Helper::start(&who, &there) {
                    Ok(new) => helper = Some(new),
                    Err(why) => {
                        tracing::warn!("couldn't look at {}'s desktop: {why}", who.name);
                        there.send_replace(Some(false));
                    }
                }
            }
        }
    }
}

impl Desk {
    /// `allowed` is whether the screen may ever be shown.
    pub fn start(accounts: Accounts, allowed: bool) -> Self {
        let (tell, there) = watch::channel((!allowed).then_some(false));
        let (asked, asks) = mpsc::unbounded_channel();
        if allowed {
            tokio::spawn(attend(accounts, tell, asks));
        }
        Self { there, asked, runs: 0 }
    }

    /// Waits for the first look, so as not to say one thing and then another.
    pub async fn settle(&mut self) {
        let _ = timeout(FIRST_LOOK, self.there.wait_for(Option::is_some)).await;
    }

    /// Whether there's a screen to watch, as of a moment ago.
    pub fn is_there(&self) -> bool {
        self.there.borrow().unwrap_or(false)
    }

    pub fn watch(&mut self, display: Option<String>, only_primary: bool, rate: Rate) -> Screen {
        self.runs += 1;
        // One waits here, some in the pipe: more would only make what's
        // shown older.
        let (sender, events) = mpsc::channel(1);
        let order = Order::Start { run: self.runs, display, only_primary, rate };
        let _ = self.asked.send(Asked::Start(order, self.runs, sender));
        Screen { asked: self.asked.clone(), events }
    }
}

impl Screen {
    /// Dropping the future loses nothing.
    pub async fn next_event(&mut self) -> Event {
        self.events.recv().await.unwrap_or_else(|| Event::Failed("it stopped".to_owned()))
    }

    fn order(&self, order: Order) {
        let _ = self.asked.send(Asked::Order(order));
    }

    /// `display` is the one its viewer was looking at: on another, the same
    /// spot is something else.
    pub fn act(&self, input: Input, display: &str) {
        self.order(Order::Act(input, display.to_owned()));
    }

    pub fn show(&self, display: String) {
        self.order(Order::Show(display));
    }

    /// Whether to keep to the primary one, whichever was chosen.
    pub fn only_primary(&self, only: bool) {
        self.order(Order::OnlyPrimary(only));
    }

    pub fn set_rate(&self, rate: Rate) {
        self.order(Order::Rate(rate));
    }

    /// For someone new.
    pub fn keyframe(&self) {
        self.order(Order::Keyframe);
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        self.order(Order::Stop);
    }
}

// --- The helper's side ---

/// Whether there's a screen to show. It may start before the desktop has, and
/// go on after it ended.
fn look_for_screen() -> watch::Receiver<Option<bool>> {
    let (sender, there) = watch::channel(None);
    std::thread::spawn(move || {
        let mut said = None;
        loop {
            let found = screen::is_there();
            let news = found.as_ref().err().cloned();
            if said.as_ref() != Some(&news) {
                match &news {
                    None => tracing::info!("the screen can be watched"),
                    Some(why) => tracing::info!("no screen to watch: {why}"),
                }
                said = Some(news);
            }
            if sender.send(Some(found.is_ok())).is_err() {
                return;
            }
            std::thread::sleep(LOOK_FOR_SCREEN);
        }
    });
    there
}

fn told(run: u64, event: Event) -> (u8, Vec<u8>) {
    let told = match event {
        Event::Picture { keyframe, time, data } => {
            let head = [run.to_le_bytes(), time.to_le_bytes()].concat();
            return (PICTURE, [head.as_slice(), &[u8::from(keyframe)], &data].concat());
        }
        Event::Displays(displays, shown) => Told::Displays(run, displays, shown),
        Event::Rate(rate) => Told::Rate(run, rate),
        Event::Failed(why) => Told::Failed(run, why),
    };
    (JSON, json(&told))
}

/// What it does, until the agent is done with it.
pub async fn help() -> Result<(), String> {
    let failed = |error: std::io::Error| format!("this is for the agent itself to start: {error}");
    let own = |stream: std::os::fd::BorrowedFd| Ok(rustix::io::fcntl_dupfd_cloexec(stream, 3)?);
    let from = own(rustix::stdio::stdin()).and_then(pipe::Receiver::from_owned_fd).map_err(failed)?;
    let to = own(rustix::stdio::stdout()).and_then(pipe::Sender::from_owned_fd).map_err(failed)?;
    talk(from, to, look_for_screen()).await;
    Ok(())
}

async fn talk(
    mut from: impl AsyncRead + Unpin + Send + 'static,
    mut to: impl AsyncWrite + Unpin + Send + 'static,
    mut there: watch::Receiver<Option<bool>>,
) {
    let (order, mut orders) = mpsc::unbounded_channel::<Order>();
    tokio::spawn(async move {
        while let Some((_, frame)) = read_frame(&mut from).await {
            if let Ok(known) = serde_json::from_slice(&frame)
                && order.send(known).is_err()
            {
                return;
            }
        }
    });
    // Apart, so that a slow reader never holds up a key.
    let (say, mut said) = mpsc::channel::<(u8, Vec<u8>)>(1);
    tokio::spawn(async move {
        while let Some((kind, frame)) = said.recv().await {
            if write_frame(&mut to, kind, &frame).await.is_err() {
                return;
            }
        }
    });

    let mut screen: Option<(u64, Local)> = None;
    loop {
        // Nothing is taken from the screen until there's room for it.
        let next = async {
            let Ok(room) = say.reserve().await else { return std::future::pending().await };
            let run = screen.as_ref().map(|(run, _)| *run);
            let event = tokio::select! {
                event = next_event(&mut screen) => Some(event),
                Ok(()) = there.changed() => None,
            };
            (room, run, event)
        };
        tokio::select! {
            order = orders.recv() => match (order, &screen) {
                (None, _) => return,
                (Some(Order::Start { run, display, only_primary, rate }), _) => {
                    screen = Some((run, Local::start(display, only_primary, rate)));
                }
                (Some(Order::Stop), _) => screen = None,
                (Some(order), Some((_, screen))) => match order {
                    Order::Show(display) => screen.show(display),
                    Order::OnlyPrimary(only) => screen.only_primary(only),
                    Order::Rate(rate) => screen.set_rate(rate),
                    Order::Keyframe => screen.keyframe(),
                    Order::Act(input, display) => screen.act(input, &display),
                    Order::Start { .. } | Order::Stop => {}
                },
                (Some(_), None) => {}
            },
            (room, run, event) = next => match (run, event) {
                (Some(run), Some(event)) => {
                    let failed = matches!(event, Event::Failed(_));
                    room.send(told(run, event));
                    if failed {
                        screen = None;
                    }
                }
                _ => {
                    let is = there.borrow_and_update().unwrap_or(false);
                    room.send((JSON, json(&Told::There(is))));
                }
            },
        }
    }
}

async fn next_event(screen: &mut Option<(u64, Local)>) -> Event {
    match screen {
        Some((_, screen)) => screen.next_event().await,
        None => std::future::pending().await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen::input::Held;

    #[tokio::test]
    async fn what_is_said_arrives_as_it_was() {
        let (mut near, mut far) = tokio::io::duplex(64);
        let rate = Rate { bitrate: 4_000_000, fps: 60 };
        let display =
            Display { id: "DP-1".into(), x: -1920, y: 0, width: 1920, height: 1080, primary: true };
        let events = vec![
            Event::Picture { keyframe: true, time: -5, data: vec![7; 300] },
            Event::Picture { keyframe: false, time: 1 << 40, data: Vec::new() },
            Event::Displays(vec![display.clone()], "DP-1".into()),
            Event::Rate(rate),
            Event::Failed("why".into()),
        ];
        let sent = tokio::spawn(async move {
            write_frame(&mut near, JSON, &json(&Told::There(true))).await.unwrap();
            for event in events {
                let (kind, frame) = told(9, event);
                write_frame(&mut near, kind, &frame).await.unwrap();
            }
        });
        let (tell, there) = watch::channel(None);
        let mut seen = Vec::new();
        while let Some((kind, frame)) = read_frame(&mut far).await {
            seen.extend(heard(kind, frame, &tell));
        }
        sent.await.unwrap();
        assert_eq!(*there.borrow(), Some(true));
        assert!(seen.iter().all(|(run, _)| *run == 9));
        let seen: Vec<_> = seen.into_iter().map(|(_, event)| event).collect();
        assert!(matches!(&seen[0], Event::Picture { keyframe: true, time: -5, data } if *data == [7; 300]));
        assert!(matches!(&seen[1], Event::Picture { keyframe: false, time: 0x100_0000_0000, data } if data.is_empty()));
        assert!(matches!(&seen[2], Event::Displays(all, shown) if *all == [display] && shown == "DP-1"));
        assert!(matches!(&seen[3], Event::Rate(same) if *same == rate));
        assert!(matches!(&seen[4], Event::Failed(why) if why == "why"));

        let act = Order::Act(Input::Hold { what: Held::Key(30), down: true }, "DP-1".into());
        let back: Order = serde_json::from_slice(&json(&act)).unwrap();
        assert!(matches!(back, Order::Act(Input::Hold { what: Held::Key(30), down: true }, at) if at == "DP-1"));
    }

    #[tokio::test]
    async fn nonsense_from_a_helper_is_not_waited_for() {
        assert!(read_frame(&mut [255, 255, 255, 255, 1, 0].as_slice()).await.is_none());
        assert!(read_frame(&mut [4, 0, 0, 0, 1, 0].as_slice()).await.is_none());
        let (tell, _there) = watch::channel(None);
        assert!(heard(PICTURE, vec![0; 16], &tell).is_none());
        assert!(heard(JSON, b"{\"Failed\":3}".to_vec(), &tell).is_none());
    }

    /// The helper says whether there's a screen, and ends with the agent.
    #[tokio::test]
    async fn it_says_so_and_ends_when_it_is_told_nothing_more() {
        let (agents, helpers) = tokio::io::duplex(1024);
        let (from, to) = tokio::io::split(helpers);
        let (tell, there) = watch::channel(None);
        let talking = tokio::spawn(talk(from, to, there));
        tell.send_replace(Some(false));
        let (mut from, to) = tokio::io::split(agents);
        let (kind, frame) = timeout(RETRY, read_frame(&mut from)).await.unwrap().unwrap();
        assert!(kind == JSON && matches!(serde_json::from_slice(&frame), Ok(Told::There(false))));
        drop((from, to));
        timeout(RETRY, talking).await.unwrap().unwrap();
    }

    /// Where nobody could be signed in, what's asked for fails at once.
    #[tokio::test]
    async fn without_a_screen_watching_fails() {
        let mut desk = Desk::start(Accounts::Service { otherwise: None }, false);
        desk.settle().await;
        assert!(!desk.is_there());
        let mut screen = desk.watch(None, false, Rate { bitrate: 1, fps: 1 });
        assert!(matches!(timeout(RETRY, screen.next_event()).await, Ok(Event::Failed(_))));
    }
}
