//! The connection, kept up: it reconnects when the link drops and picks the
//! open view up again, so an app only has to show what it's told.

use std::collections::{HashMap, HashSet};
use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{mpsc, oneshot};
use tokio::time::{Instant, sleep, sleep_until, timeout};

use crate::account::Identity;
use crate::api::{Api, Compatibility};
use crate::crypto::random;
use crate::fleet::Permissions;
use crate::fleets::{self, FleetError, List};
use crate::protocol::{Command, Event, Machine, Wants};
use crate::session::{Frame, Message, Request, SessionError};
use crate::socket::{self, Incoming, Receiver, Sender, SocketError};
use crate::trust::{self, TrustError, TrustedMachine};
use crate::view::{Update, View};
use fleet::{Fleet, Purpose};

/// Reconnecting waits 1 s, then 2, 4 and so on up to this, give or take a
/// quarter so that a restarted relay doesn't get everyone at once.
const LONGEST_WAIT: Duration = Duration::from_secs(30);

/// How long the relay gets to answer when connecting. A try made while the
/// link was down can hang even once it's back, so the next shouldn't wait for
/// long; but later ones get twice this, then more, for a link that's slow.
const FIRST_ANSWER: Duration = Duration::from_secs(8);

/// News the app hasn't taken yet. With this much waiting the socket isn't
/// read either, and the relay slows the stream down.
const NEWS_WAITING: usize = 64;

pub struct Settings {
    /// The key first seen for each owner, by email ([`News::OwnerSeen`]).
    pub owners: HashMap<String, Vec<u8>>,
    /// The newest change seen in each fleet's list, by its id
    /// ([`News::ListSeen`]).
    pub lists: HashMap<String, u64>,
    /// How often to check that a quiet link still works. One that died
    /// without a word is noticed within twice this.
    pub heartbeat: Duration,
    /// The same while a view is open: until it's noticed, the last picture
    /// looks like a live one.
    pub view_heartbeat: Duration,
}

impl Default for Settings {
    fn default() -> Self {
        Self { owners: HashMap::new(), lists: HashMap::new(), heartbeat: Duration::from_secs(15), view_heartbeat: Duration::from_secs(5) }
    }
}

/// What an app is told, in order.
#[derive(Debug)]
pub enum News {
    Connecting,
    /// The machines follow.
    Connected,
    /// The link dropped or couldn't be made. An open view comes back with
    /// it: until then its last picture is old, and what's asked of it lost.
    Reconnecting { wait: Duration, reason: String },
    /// All of this user's machines, by name, each time one changes.
    Machines(Vec<Machine>),
    /// Store this key under the owner's email, for [`Settings::owners`].
    OwnerSeen { email: String, key: Vec<u8> },
    /// Store this number under the fleet's id, for [`Settings::lists`].
    ListSeen { fleet: String, number: u64 },
    /// Something about the open view. After [`Update::Ended`] it starts again
    /// once the machine is back.
    View(Update),
    Frame(Frame),
    /// The open view was turned down, by the machine or for a key that can't
    /// be trusted. It's tried again when the machine's sharing or keys
    /// change, or on [`Client::watch`].
    Refused(String),
    /// The machine being viewed isn't this user's any more.
    Removed,
    /// How one of the machines is doing, after [`Client::watch_numbers`]; or
    /// what its shells say, after [`Client::watch_shells`].
    Numbers { machine: String, numbers: Numbers },
    /// The session is over: sign in again. Nothing follows.
    SignedOut,
    /// The relay speaks another version, perhaps since it was updated.
    /// Nothing follows.
    Incompatible(Compatibility),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Numbers {
    /// It takes [`Client::ask_numbers`], or [`Client::tell_shells`], from now
    /// on, and knows of none before.
    Ready,
    /// Whether what's for its shells gets through; if not, prove the second
    /// factor again and call [`Client::elevate`].
    Elevated(bool),
    Message(Message),
    /// The machine is gone, and what it was asked with it. It's
    /// [`Numbers::Ready`] again once it's back. Only told of shells.
    Ended,
    /// It has none for us, and why. It's asked again when its sharing or keys
    /// change.
    Refused(String),
    /// The relay is too old to pass on more than the open view's.
    Unsupported,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ActError {
    /// Input isn't kept for later: by then it would land on something else.
    #[error("not connected to a machine right now")]
    NotWatching,
    #[error(transparent)]
    Session(#[from] SessionError),
}

type Act = Box<dyn FnOnce(&mut View) -> Result<Command, SessionError> + Send>;

enum Ask {
    Watch(Option<(String, Wants)>),
    Act(Act, oneshot::Sender<Result<(), ActError>>),
    InstallUpdate(String),
    RetryNow,
    Trust(String, Vec<u8>),
    Learn(Box<List>),
    /// The views beside the open one, and something asked of one of them.
    Beside(Purpose),
    ActBeside(String, Act),
}

/// Dropping every clone closes the connection.
#[derive(Clone)]
pub struct Client(mpsc::UnboundedSender<Ask>);

impl Client {
    /// Connects in the background, from within a Tokio runtime. Keep taking
    /// the news: the connection waits for it.
    pub fn start(api: Arc<Api>, identity: Identity, settings: Settings) -> (Self, mpsc::Receiver<News>) {
        let (asks, asked) = mpsc::unbounded_channel();
        let (news, told) = mpsc::channel(NEWS_WAITING);
        let connection = Connection {
            api,
            identity,
            settings,
            asked,
            news,
            machines: Vec::new(),
            wanted: None,
            view: None,
            refused: None,
            fleet: Fleet::default(),
            lists: Lists::default(),
            attempt: 0,
        };
        tokio::spawn(connection.run());
        (Self(asks), told)
    }

    /// Views this machine instead of any other, now or once it's online.
    /// Again on the same one, it's another try after [`News::Refused`].
    pub fn watch(&self, machine: &str) {
        self.open(machine, Wants::Screen);
    }

    /// For the machine that's open already, this turns its screen on or off
    /// and the rest of the view goes on; one for its numbers starts over.
    pub fn open(&self, machine: &str, wants: Wants) {
        self.ask(Ask::Watch(Some((machine.to_owned(), wants))));
    }

    pub fn stop(&self) {
        self.ask(Ask::Watch(None));
    }

    /// Asks something of the open view, as in
    /// `client.act(|view| view.paste("hello"))`. It's sent whether or not the
    /// answer is waited for: whether it could be, not whether it arrived.
    pub fn act(
        &self,
        act: impl FnOnce(&mut View) -> Result<Command, SessionError> + Send + 'static,
    ) -> impl Future<Output = Result<(), ActError>> + Send + 'static {
        let (done, answer) = oneshot::channel();
        self.ask(Ask::Act(Box::new(act), done));
        async { answer.await.unwrap_or(Err(ActError::NotWatching)) }
    }

    /// Whether to have the numbers of every machine that's online and shares
    /// them, beside the open view: that one's come with it as before. Told with
    /// [`News::Numbers`].
    pub fn watch_numbers(&self, on: bool) {
        self.ask(Ask::Beside(if on { Purpose::Numbers } else { Purpose::Nothing }));
    }

    /// Asks one of those how it's doing, as [`Request::Metrics`]. Lost if it
    /// isn't [`Numbers::Ready`].
    pub fn ask_numbers(&self, machine: &str, op: u8, header: serde_json::Value) {
        let act = move |view: &mut View| view.message(Request::Metrics, op, &header, &[]);
        self.ask(Ask::ActBeside(machine.to_owned(), Box::new(act)));
    }

    /// Reaches the shells of these machines, whenever they're online, without
    /// their screens: for scripts. Instead of [`Client::watch_numbers`], so on
    /// a connection of its own, beside whose open view it would also come.
    /// Told with [`News::Numbers`].
    pub fn watch_shells(&self, machines: HashSet<String>) {
        self.ask(Ask::Beside(Purpose::Shells(machines)));
    }

    /// To the shells of one of those, as [`Request::Shell`]. Lost if it isn't
    /// [`Numbers::Ready`].
    pub fn tell_shells(&self, machine: &str, op: u8, header: serde_json::Value, data: Vec<u8>) {
        let act = move |view: &mut View| view.message(Request::Shell, op, &header, &data);
        self.ask(Ask::ActBeside(machine.to_owned(), Box::new(act)));
    }

    /// Has what's for its shells get through, after the second factor was
    /// proved again. Answered with [`Numbers::Elevated`].
    pub fn elevate(&self, machine: &str) {
        self.ask(Ask::ActBeside(machine.to_owned(), Box::new(|view| Ok(Command::elevate(view.machine_id())))));
    }

    /// Has one of this user's own machines install [`Machine::update_available`].
    /// It needs no view. Without a connection it's lost.
    pub fn install_update(&self, machine: &str) {
        self.ask(Ask::InstallUpdate(machine.to_owned()));
    }

    /// Goes by this key for that owner from now on, as with
    /// [`Settings::owners`]. A view refused for the key before is tried again.
    pub fn trust(&self, email: &str, key: Vec<u8>) {
        self.ask(Ask::Trust(email.to_owned(), key));
    }

    /// A fleet's list as it was just read or changed, so that views go by it
    /// too. An older one than is known changes nothing.
    pub fn learn(&self, list: List) {
        self.ask(Ask::Learn(Box::new(list)));
    }

    /// Skips the rest of the wait, say because the network is back.
    pub fn retry_now(&self) {
        self.ask(Ask::RetryNow);
    }

    fn ask(&self, ask: Ask) {
        // After the end there's nobody to ask, and the news said why.
        let _ = self.0.send(ask);
    }
}

/// `attempt` counts from 1 after a connection that worked.
fn answer_within(attempt: u32) -> Duration {
    FIRST_ANSWER * (1 << attempt.saturating_sub(1).min(2))
}

/// Why the connection is over for good.
enum End {
    /// The app let go of it.
    Gone,
    SignedOut,
    Incompatible(Compatibility),
}

struct Connection {
    api: Arc<Api>,
    identity: Identity,
    settings: Settings,
    asked: mpsc::UnboundedReceiver<Ask>,
    news: mpsc::Sender<News>,
    machines: Vec<Machine>,
    /// The machine to view, whether or not that's possible right now.
    wanted: Option<(String, Wants)>,
    view: Option<View>,
    /// What the wanted machine looked like when its view was turned down.
    refused: Option<Admission>,
    fleet: Fleet,
    lists: Lists,
    attempt: u32,
}

type Read = (String, Result<List, FleetError>);

/// The lists of the fleets its machines are in, which say whose keys to
/// trust. They're read when one is needed, beside everything else.
struct Lists {
    known: HashMap<String, List>,
    /// Those that may have more by now.
    behind: HashSet<String>,
    /// Those being read.
    asked: HashSet<String>,
    /// Why one can't be, until something changes.
    failed: HashMap<String, String>,
    done: mpsc::UnboundedSender<Read>,
    read: mpsc::UnboundedReceiver<Read>,
}

impl Default for Lists {
    fn default() -> Self {
        let (done, read) = mpsc::unbounded_channel();
        Self {
            known: HashMap::new(),
            behind: HashSet::new(),
            asked: HashSet::new(),
            failed: HashMap::new(),
            done,
            read,
        }
    }
}

impl Lists {
    fn mark(&mut self, fleet: Option<&String>) {
        if let Some(id) = fleet {
            self.failed.remove(id);
            self.behind.insert(id.clone());
        }
    }

    /// After news of a machine: whether its list says as much already.
    fn follow(&mut self, before: Option<&Machine>, now: &Machine) {
        let listed = now.fleet.as_ref().and_then(|id| self.known.get(id)?.fleet.machines.get(&now.id));
        let as_listed = listed.is_some_and(|listed| Some(&listed.key) == now.public_key.as_ref());
        let same = before.is_some_and(|before| (&before.fleet, &before.permissions) == (&now.fleet, &now.permissions));
        if !as_listed || !same {
            self.mark(now.fleet.as_ref());
        }
    }
}

/// What a machine's answer depends on. A refusal updates the machine too, so
/// trying again on any change would go round in circles.
type Admission = (Option<String>, Option<String>, Permissions, Option<i64>);

fn admission(machine: &Machine) -> Admission {
    (
        machine.public_key.clone(),
        machine.fleet.clone(),
        machine.permissions.clone(),
        machine.access_expires_at,
    )
}

fn wait_before(attempt: u32) -> Duration {
    let wait = Duration::from_secs(1 << attempt.min(5)).min(LONGEST_WAIT);
    wait.mul_f64(0.75 + f64::from(random::<1>()[0]) / 255.0 / 2.0)
}

impl Connection {
    async fn run(mut self) {
        let last = match self.keep_up().await {
            End::Gone => return,
            End::SignedOut => News::SignedOut,
            End::Incompatible(how) => News::Incompatible(how),
        };
        let _ = self.tell(last).await;
    }

    async fn keep_up(&mut self) -> End {
        loop {
            let reason = match self.once().await {
                Ok(reason) => reason,
                Err(end) => return end,
            };
            self.view = None;
            self.fleet.disconnected();
            let wait = wait_before(self.attempt);
            self.attempt += 1;
            if let Err(end) = self.tell(News::Reconnecting { wait, reason }).await {
                return end;
            }
            if let Err(end) = self.meanwhile(sleep(wait), true).await {
                return end;
            }
        }
    }

    /// One connection, from start to finish; gives back why it was lost.
    async fn once(&mut self) -> Result<String, End> {
        self.tell(News::Connecting).await?;
        let api = Arc::clone(&self.api);
        let patience = answer_within(self.attempt);
        let connecting = async move {
            // The relay may have been updated since the last time.
            match timeout(patience, api.compatibility()).await {
                Ok(Ok(Compatibility::Same)) => {}
                Ok(Ok(other)) => return Ok(Err(End::Incompatible(other))),
                Ok(Err(error)) => return Err(error.to_string()),
                Err(_) => return Err(SocketError::TimedOut.to_string()),
            }
            match socket::connect(&api).await {
                Ok(socket) => Ok(Ok(socket)),
                Err(SocketError::SignedOut) => Ok(Err(End::SignedOut)),
                Err(error) => Err(error.to_string()),
            }
        };
        match self.meanwhile(connecting, false).await? {
            Some(Ok(socket)) => {
                let (sender, receiver) = socket?;
                self.tell(News::Connected).await?;
                self.serve(sender, receiver).await
            }
            Some(Err(reason)) => Ok(reason),
            None => unreachable!("only a wait is cut short"),
        }
    }

    /// Runs `future` without a connection to use. None if it was cut short.
    async fn meanwhile<T>(&mut self, future: impl Future<Output = T>, can_skip: bool) -> Result<Option<T>, End> {
        let mut future = pin!(future);
        loop {
            tokio::select! {
                done = &mut future => return Ok(Some(done)),
                ask = self.asked.recv() => match ask.ok_or(End::Gone)? {
                    Ask::Watch(machine) => {
                        self.wanted = machine;
                        self.refused = None;
                    }
                    Ask::Act(_, done) => drop(done.send(Err(ActError::NotWatching))),
                    Ask::RetryNow if can_skip => return Ok(None),
                    Ask::RetryNow | Ask::InstallUpdate(_) => {}
                    Ask::Trust(email, key) => {
                        self.settings.owners.insert(email, key);
                        self.refused = None;
                        self.fleet.forgive();
                    }
                    Ask::Learn(list) => self.learn(*list).await?,
                    Ask::Beside(purpose) => self.fleet.switch(purpose),
                    Ask::ActBeside(..) => {}
                },
            }
        }
    }

    async fn serve(&mut self, mut sender: Sender, mut receiver: Receiver) -> Result<String, End> {
        let heartbeat = self.settings.heartbeat;
        let mut checked = Instant::now();
        let mut pinged = None;
        loop {
            let every = if self.view.is_some() { self.settings.view_heartbeat } else { heartbeat };
            let (mut commands, mut ping) = (Vec::new(), false);
            tokio::select! {
                // The heartbeat last: an answer that's already here counts,
                // however long the app kept this waiting.
                biased;
                ask = self.asked.recv() => match ask {
                    Some(ask) => commands = self.on_ask(ask).await?,
                    None => {
                        let _ = timeout(heartbeat, sender.close()).await;
                        return Err(End::Gone);
                    }
                },
                incoming = receiver.next() => match incoming {
                    Ok(Incoming::Frame(frame)) => {
                        if let Some(view) = &mut self.view {
                            view.on_frame(frame);
                        }
                        self.tell_frames().await?;
                    }
                    Ok(Incoming::Event(event)) => commands = self.on_event(*event).await?,
                    Err(error) => return Ok(error.to_string()),
                },
                Some((fleet, read)) = self.lists.read.recv() => commands = self.on_list(fleet, read).await?,
                () = sleep_until(checked + every) => {
                    checked = Instant::now();
                    if pinged.is_some_and(|at| receiver.last_heard() < at) {
                        return Ok("the relay stopped answering".to_owned());
                    }
                    pinged = Some(checked);
                    ping = true;
                }
            }
            commands.extend(self.settle_fleet().await?);
            let sending = async {
                if ping {
                    sender.ping().await?;
                }
                for command in &commands {
                    sender.send(command).await?;
                }
                Ok::<_, SocketError>(())
            };
            // On a dead link this would wait forever once its buffer is full.
            match timeout(heartbeat, sending).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => return Ok(error.to_string()),
                Err(_) => return Ok(SocketError::TimedOut.to_string()),
            }
        }
    }

    async fn on_ask(&mut self, ask: Ask) -> Result<Vec<Command>, End> {
        match ask {
            Ask::Watch(machine) => {
                if let (Some(_), Some((open, had)), Some((id, wants))) = (&self.view, &self.wanted, &machine)
                    && open == id
                    && (had == wants || ![*had, *wants].contains(&Wants::Numbers))
                {
                    let command = (had != wants).then(|| Command::show_screen(id, *wants == Wants::Screen));
                    self.wanted = machine;
                    return Ok(command.into_iter().collect());
                }
                let mut commands: Vec<Command> = self.view.take().map(View::stop).into_iter().collect();
                self.wanted = machine;
                self.refused = None;
                for failed in std::mem::take(&mut self.lists.failed).into_keys() {
                    self.lists.behind.insert(failed);
                }
                self.fleet.unsettled = true;
                commands.extend(self.resume().await?);
                Ok(commands)
            }
            Ask::Act(act, done) => {
                let made = match &mut self.view {
                    Some(view) => act(view).map_err(ActError::from),
                    None => Err(ActError::NotWatching),
                };
                let (command, answer) = match made {
                    Ok(command) => (Some(command), Ok(())),
                    Err(error) => (None, Err(error)),
                };
                let _ = done.send(answer);
                Ok(command.into_iter().collect())
            }
            Ask::InstallUpdate(machine) => Ok(vec![Command::install_update(&machine)]),
            Ask::RetryNow => Ok(Vec::new()),
            Ask::Trust(email, key) => {
                self.settings.owners.insert(email, key);
                self.refused = None;
                self.fleet.forgive();
                Ok(self.resume().await?.into_iter().collect())
            }
            Ask::Learn(list) => {
                self.learn(*list).await?;
                Ok(Vec::new())
            }
            Ask::Beside(purpose) => {
                self.fleet.switch(purpose);
                // Before the relay said which machines there are, there are none.
                if self.fleet.purpose != Purpose::Nothing && !self.fleet.able {
                    self.tell_unsupported().await?;
                }
                Ok(Vec::new())
            }
            Ask::ActBeside(machine, act) => Ok(self.fleet.ask(&machine, act).into_iter().collect()),
        }
    }

    async fn on_event(&mut self, event: Event) -> Result<Vec<Command>, End> {
        match event {
            Event::Snapshot { machines, numbers } => {
                self.attempt = 0; // the relay let us in
                for machine in &machines {
                    self.lists.mark(machine.fleet.as_ref());
                }
                self.machines = machines;
                self.fleet.able = numbers;
                if self.fleet.purpose != Purpose::Nothing && !numbers {
                    self.tell_unsupported().await?;
                }
            }
            Event::MachineUpdated { machine } => {
                self.lists.follow(self.machines.iter().find(|known| known.id == machine.id), &machine);
                self.machines.retain(|known| known.id != machine.id);
                self.machines.push(*machine);
            }
            Event::MachineRemoved { id } => self.machines.retain(|known| known.id != id),
            event => {
                if let Some((machine, numbers)) = self.fleet.on_event(&event, &self.machines) {
                    if let Some(numbers) = numbers {
                        self.tell(News::Numbers { machine, numbers }).await?;
                    }
                    return Ok(std::mem::take(&mut self.fleet.stopped));
                }
                return self.on_view_event(&event).await;
            }
        }
        self.fleet.unsettled = true;
        self.machines.sort_by_cached_key(|machine| (machine.name.to_lowercase(), machine.id.clone()));
        self.tell(News::Machines(self.machines.clone())).await?;
        Ok(self.resume().await?.into_iter().collect())
    }

    async fn on_view_event(&mut self, event: &Event) -> Result<Vec<Command>, End> {
        let Some(view) = &mut self.view else { return Ok(Vec::new()) };
        match view.on_event(event) {
            Ok(None) => {}
            Ok(Some(Update::Rejected(reason))) => {
                self.view = None;
                self.refuse(reason).await?;
            }
            Ok(Some(update)) => {
                let accepted = matches!(update, Update::Accepted { .. });
                if update == Update::Ended {
                    self.view = None;
                }
                self.tell(News::View(update)).await?;
                if accepted {
                    self.tell_frames().await?; // those that came before the answer
                }
            }
            // Its answer doesn't hold up.
            Err(error) => {
                let stop = self.view.take().map(View::stop);
                self.refuse(error.to_string()).await?;
                return Ok(stop.into_iter().collect());
            }
        }
        Ok(Vec::new())
    }

    /// Starts the wanted view if it isn't up and could be.
    async fn resume(&mut self) -> Result<Option<Command>, End> {
        let Some((wanted, wants)) = &self.wanted else { return Ok(None) };
        let wants = *wants;
        let Some(machine) = self.machines.iter().find(|machine| machine.id == *wanted) else {
            self.wanted = None;
            self.view = None;
            self.refused = None;
            self.tell(News::Removed).await?;
            return Ok(None);
        };
        if self.view.is_some() || !machine.online || self.refused.as_ref() == Some(&admission(machine)) {
            return Ok(None);
        }
        let machine = machine.clone();
        let trusted = match self.trusted(&machine).await? {
            None => return Ok(None),
            Some(Ok(trusted)) => trusted,
            Some(Err(why)) => {
                self.refuse(why).await?;
                return Ok(None);
            }
        };
        self.refused = None;
        // The relay turns a view of its numbers into this one.
        self.fleet.views.remove(&trusted.id);
        let (view, join) = View::start(&self.identity, trusted, wants);
        self.view = Some(view);
        Ok(Some(join))
    }

    /// Whether that machine's key holds up, by its fleet's list; None while
    /// that's on its way.
    async fn trusted(&mut self, machine: &Machine) -> Result<Option<Result<TrustedMachine, String>>, End> {
        let Some(id) = &machine.fleet else { return Ok(Some(Err(TrustError::NotAdded.to_string()))) };
        if let Some(why) = self.lists.failed.get(id) {
            return Ok(Some(Err(why.clone())));
        }
        let list = self.lists.known.get(id).filter(|_| !self.lists.behind.contains(id));
        let Some(list) = list else {
            if self.lists.asked.insert(id.clone()) {
                self.lists.behind.remove(id);
                let (api, id, done) = (Arc::clone(&self.api), id.clone(), self.lists.done.clone());
                let (known, seen) = (self.lists.known.get(&id).cloned(), self.settings.lists.get(&id).copied());
                tokio::spawn(async move {
                    let read = fleets::read(&api, &id, known, seen.unwrap_or(0)).await;
                    let _ = done.send((id, read));
                });
            }
            return Ok(None);
        };
        let email = &machine.owner_email;
        let pinned = self.settings.owners.get(email).map(Vec::as_slice);
        let mut trusted = match trust::check(&self.identity, machine, &list.fleet, pinned) {
            Ok(trusted) => trusted,
            Err(error) => return Ok(Some(Err(error.to_string()))),
        };
        if let Some(key) = trusted.first_seen_owner.take() {
            self.settings.owners.insert(email.clone(), key.clone());
            self.tell(News::OwnerSeen { email: email.clone(), key }).await?;
        }
        Ok(Some(Ok(trusted)))
    }

    async fn learn(&mut self, list: List) -> Result<(), End> {
        let (id, number) = (list.fleet.id.clone(), list.fleet.number);
        if self.settings.lists.get(&id).is_none_or(|seen| *seen < number) {
            self.lists.known.insert(id.clone(), list);
            self.settings.lists.insert(id.clone(), number);
            self.tell(News::ListSeen { fleet: id, number }).await?;
        }
        Ok(())
    }

    /// A list is there: what waited for it goes on.
    async fn on_list(&mut self, fleet: String, read: Result<List, FleetError>) -> Result<Vec<Command>, End> {
        self.lists.asked.remove(&fleet);
        match read {
            Ok(list) => {
                let number = list.fleet.number;
                self.lists.known.insert(fleet.clone(), list);
                if self.settings.lists.insert(fleet.clone(), number) != Some(number) {
                    self.tell(News::ListSeen { fleet, number }).await?;
                }
            }
            Err(error) => {
                self.lists.failed.insert(fleet, error.to_string());
            }
        }
        self.fleet.unsettled = true;
        Ok(self.resume().await?.into_iter().collect())
    }

    /// Opens the views for numbers that are missing, and stops those nobody
    /// needs.
    async fn settle_fleet(&mut self) -> Result<Vec<Command>, End> {
        let mut commands = Vec::new();
        if !std::mem::take(&mut self.fleet.unsettled) {
            return Ok(commands);
        }
        let wanted = |machine: &Machine| self.fleet.wants(machine) && self.wanted.as_ref().is_none_or(|(id, _)| *id != machine.id);
        let missing: Vec<Machine> = self
            .machines
            .iter()
            .filter(|machine| wanted(machine) && !self.fleet.views.contains_key(&machine.id))
            .cloned()
            .collect();
        let unneeded: Vec<String> = self
            .fleet
            .views
            .keys()
            .filter(|id| !self.machines.iter().any(|machine| machine.id == **id && wanted(machine)))
            .cloned()
            .collect();
        for id in unneeded {
            // Gone with the machine, if that's why.
            let there = self.machines.iter().any(|machine| machine.id == id && machine.online);
            commands.extend(self.fleet.views.remove(&id).filter(|_| there).map(View::stop));
        }
        for machine in missing {
            match self.trusted(&machine).await? {
                None => {}
                Some(Ok(trusted)) => {
                    let (view, join) = View::start(&self.identity, trusted, Wants::Numbers);
                    self.fleet.views.insert(machine.id, view);
                    commands.push(join);
                }
                Some(Err(why)) => {
                    self.fleet.refused.insert(machine.id.clone(), admission(&machine));
                    let numbers = Numbers::Refused(why);
                    self.tell(News::Numbers { machine: machine.id, numbers }).await?;
                }
            }
        }
        Ok(commands)
    }

    async fn tell_unsupported(&self) -> Result<(), End> {
        for machine in &self.machines {
            self.tell(News::Numbers { machine: machine.id.clone(), numbers: Numbers::Unsupported }).await?;
        }
        Ok(())
    }

    async fn refuse(&mut self, reason: String) -> Result<(), End> {
        self.refused = self.machines.iter().find(|machine| self.wanted.as_ref().is_some_and(|(id, _)| *id == machine.id)).map(admission);
        self.tell(News::Refused(reason)).await
    }

    async fn tell_frames(&mut self) -> Result<(), End> {
        while let Some(frame) = self.view.as_mut().and_then(View::next_frame) {
            self.tell(News::Frame(frame)).await?;
        }
        Ok(())
    }

    async fn tell(&self, news: News) -> Result<(), End> {
        self.news.send(news).await.map_err(|_| End::Gone)
    }
}

mod fleet;
#[cfg(test)]
mod tests;
