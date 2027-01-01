//! The connection to the relay, and what it has said so far.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use hawk_client::account::Identity;
use hawk_client::api::Api;
use hawk_client::client::{Client, News, Numbers, Settings};
use hawk_client::crypto::{from_base64, to_base64};
use hawk_client::protocol::{Command, Machine, Wants};
use hawk_client::view::Update;
use tokio::sync::{Mutex, mpsc};
use tokio::task::JoinSet;

use crate::account::{Account, incompatible};
use crate::kept::{Code, Kept, Store};
use crate::machines::clean;
use crate::sharing::print_of;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Connecting,
    Connected,
    /// Trying again soon. Why it was lost.
    Lost(String),
}

/// What's new, besides [`Link::machines`] and [`Link::state`].
#[derive(Debug)]
pub enum Heard {
    Changed,
    View(Update),
    /// One of several that were asked for scripts.
    Machine(String, Numbers),
    /// The open machine doesn't let us in, and why.
    Refused(String),
    /// Nothing follows.
    Over(String),
}

pub struct Link {
    pub api: Arc<Api>,
    pub identity: Identity,
    pub client: Client,
    pub email: String,
    pub relay: String,
    pub machines: Vec<Machine>,
    /// The machines were told at least once.
    pub listed: bool,
    pub state: State,
    /// The newest change known of each fleet's list.
    pub seen: HashMap<String, u64>,
    /// The keys first seen, in base64, by their account's address.
    pub owners: BTreeMap<String, String>,
    /// Those made here for new machines, by what the relay knows them by.
    pub codes: BTreeMap<String, Code>,
    news: mpsc::Receiver<News>,
    /// Why it's over, if that came while nobody listened.
    over: Option<String>,
    store: Arc<Mutex<Store>>,
    storing: JoinSet<Result<(), String>>,
}

impl Link {
    pub fn start(account: Account) -> Self {
        let Account { api, identity, email, kept, store } = account;
        let relay = api.relay().to_string();
        let met = kept.owners.get(&relay).cloned().unwrap_or_default();
        let owners = met.iter().map(|(email, key)| (email.clone(), from_base64(key).unwrap_or_default())).collect();
        let lists: HashMap<_, _> = kept.lists.get(&relay).cloned().unwrap_or_default().into_iter().collect();
        let codes = kept.codes(&relay, crate::now());
        let seen = lists.clone();
        let (client, news) = Client::start(Arc::clone(&api), identity.clone(), Settings { owners, lists, ..Settings::default() });
        Self {
            api,
            identity,
            client,
            email,
            relay,
            machines: Vec::new(),
            listed: false,
            state: State::Connecting,
            seen,
            owners: met,
            codes,
            news,
            over: None,
            store: Arc::new(Mutex::new(store)),
            storing: JoinSet::new(),
        }
    }

    pub fn is_connected(&self) -> bool {
        self.state == State::Connected
    }

    pub fn machine(&self, id: &str) -> Option<&Machine> {
        self.machines.iter().find(|machine| machine.id == id)
    }

    /// Opens this machine, after which nothing of the one before is heard:
    /// "you're in" would be taken for this one's.
    pub async fn open(&mut self, machine: &str, wants: Wants) {
        self.client.stop();
        // Answered once it has stopped, and all it had to say is here.
        let stopped = self.client.act(|view| Ok(Command::elevate(view.machine_id())));
        tokio::pin!(stopped);
        loop {
            let news = tokio::select! {
                _ = &mut stopped => break,
                news = self.news.recv() => news,
            };
            if let Some(Heard::Over(reason)) = self.take(news) {
                self.over = Some(reason);
                return;
            }
        }
        while let Ok(news) = self.news.try_recv() {
            if let Some(Heard::Over(reason)) = self.take(Some(news)) {
                self.over = Some(reason);
            }
        }
        self.client.open(machine, wants);
    }

    pub async fn next(&mut self) -> Heard {
        if let Some(reason) = self.over.take() {
            return Heard::Over(reason);
        }
        loop {
            let news = self.news.recv().await;
            if let Some(heard) = self.take(news) {
                return heard;
            }
        }
    }

    /// Without waiting.
    pub fn try_next(&mut self) -> Option<Heard> {
        if let Some(reason) = self.over.take() {
            return Some(Heard::Over(reason));
        }
        loop {
            let news = match self.news.try_recv() {
                Ok(news) => Some(news),
                Err(mpsc::error::TryRecvError::Empty) => return None,
                Err(mpsc::error::TryRecvError::Disconnected) => None,
            };
            if let Some(heard) = self.take(news) {
                return Some(heard);
            }
        }
    }

    fn take(&mut self, news: Option<News>) -> Option<Heard> {
        match news {
            None => return Some(Heard::Over("the connection has ended".into())),
            Some(News::SignedOut) => {
                self.keep(|kept| kept.session = None);
                return Some(Heard::Over("the session is over: sign in again with `hawk login`".into()));
            }
            Some(News::Incompatible(how)) => return Some(Heard::Over(incompatible(how).unwrap_or_default().into())),
            Some(News::Connecting) if matches!(self.state, State::Lost(_)) => return None, // keep saying why
            Some(News::Connecting) => self.state = State::Connecting,
            Some(News::Connected) => self.state = State::Connected,
            Some(News::Reconnecting { reason, .. }) => self.state = State::Lost(reason),
            Some(News::Machines(machines)) => {
                self.listed = true;
                self.machines = machines;
            }
            Some(News::OwnerSeen { email, key }) => {
                let (relay, key) = (self.relay.clone(), to_base64(&key));
                self.owners.entry(email.clone()).or_insert_with(|| key.clone());
                self.keep(move |kept| kept.owner_seen(&relay, &email, key));
                return None;
            }
            Some(News::ListSeen { fleet, number }) => {
                let relay = self.relay.clone();
                let newest = self.seen.entry(fleet.clone()).or_default();
                *newest = number.max(*newest);
                self.keep(move |kept| kept.list_seen(&relay, &fleet, number));
                return None;
            }
            Some(News::View(update)) => return Some(Heard::View(update)),
            Some(News::Refused(reason)) => return Some(Heard::Refused(reason)),
            Some(News::Removed) => {
                return Some(Heard::Refused("you can't use it any more: it was removed, or your access ended".into()));
            }
            Some(News::Numbers { machine, numbers }) => return Some(Heard::Machine(machine, numbers)),
            Some(News::Frame(_)) => return None,
        }
        Some(Heard::Changed)
    }

    /// For a command, which says whose key it is.
    pub fn learn_person(&mut self, met: Option<(String, String)>) {
        let Some((email, key)) = met else { return };
        eprintln!("The key of {} is {}.", clean(&email), print_of(&key));
        if !self.owners.contains_key(&email) {
            eprintln!("It was never seen here before: compare it with the one under Settings in their dashboard.");
        }
        self.met(&email, key);
    }

    /// Someone's key (base64), seen for the first time or confirmed by them.
    pub fn met(&mut self, email: &str, key: String) {
        self.client.trust(email, from_base64(&key).unwrap_or_default());
        let confirmed = self.owners.insert(email.to_owned(), key.clone()).is_some();
        let (relay, email) = (self.relay.clone(), email.to_owned());
        self.keep(move |kept| if confirmed { kept.owner_confirmed(&relay, &email, key) } else { kept.owner_seen(&relay, &email, key) });
    }

    pub fn code_made(&mut self, hash: &str, code: Code) {
        self.codes.insert(hash.to_owned(), code.clone());
        let (relay, hash) = (self.relay.clone(), hash.to_owned());
        self.keep(move |kept| kept.code_made(&relay, hash, code));
    }

    pub fn code_done(&mut self, hash: &str) {
        self.codes.remove(hash);
        let (relay, hash) = (self.relay.clone(), hash.to_owned());
        self.keep(move |kept| kept.code_done(&relay, &hash));
    }

    /// The one that this machine used, if it was made here.
    pub fn code_of(&self, machine: &Machine) -> Option<&Code> {
        self.codes.get(machine.enroll_code_hash.as_ref()?)
    }

    fn keep(&mut self, change: impl FnOnce(&mut Kept) + Send + 'static) {
        let store = Arc::clone(&self.store);
        self.storing.spawn(async move { store.lock().await.change(change).await });
    }

    /// Until the machines are there, or why they can't be.
    pub async fn ready(&mut self) -> Result<(), String> {
        while !self.listed {
            if let Heard::Over(reason) = self.next().await {
                return Err(reason);
            }
            if let State::Lost(reason) = &self.state {
                return Err(reason.clone());
            }
        }
        Ok(())
    }

    /// Before the program ends: what's being kept is kept.
    pub async fn close(mut self) {
        while let Some(stored) = self.storing.join_next().await {
            if let Ok(Err(error)) = stored {
                eprintln!("What's new wasn't kept: {error}");
            }
        }
    }
}
