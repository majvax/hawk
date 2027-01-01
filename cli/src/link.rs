//! The connection to the relay, and what it has said so far.

use std::collections::HashMap;
use std::sync::Arc;

use hawk_client::api::Api;
use hawk_client::client::{Client, News, Numbers, Settings};
use hawk_client::crypto::{from_base64, to_base64};
use hawk_client::protocol::Machine;
use hawk_client::view::Update;
use tokio::sync::{Mutex, mpsc};
use tokio::task::JoinSet;

use crate::account::{Account, incompatible};
use crate::kept::{Kept, Store};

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
    pub client: Client,
    pub email: String,
    pub relay: String,
    pub machines: Vec<Machine>,
    /// The machines were told at least once.
    pub listed: bool,
    pub state: State,
    news: mpsc::Receiver<News>,
    store: Arc<Mutex<Store>>,
    storing: JoinSet<Result<(), String>>,
}

impl Link {
    pub fn start(account: Account) -> Self {
        let Account { api, identity, email, kept, store } = account;
        let relay = api.relay().to_string();
        let owners = kept.owners.get(&relay).into_iter().flatten();
        let owners = owners.map(|(email, key)| (email.clone(), from_base64(key).unwrap_or_default())).collect();
        let lists: HashMap<_, _> = kept.lists.get(&relay).cloned().unwrap_or_default().into_iter().collect();
        let (client, news) = Client::start(Arc::clone(&api), identity, Settings { owners, lists, ..Settings::default() });
        Self {
            api,
            client,
            email,
            relay,
            machines: Vec::new(),
            listed: false,
            state: State::Connecting,
            news,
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

    pub async fn next(&mut self) -> Heard {
        loop {
            let news = self.news.recv().await;
            if let Some(heard) = self.take(news) {
                return heard;
            }
        }
    }

    /// Without waiting.
    pub fn try_next(&mut self) -> Option<Heard> {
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
                let relay = self.relay.clone();
                self.keep(move |kept| kept.owner_seen(&relay, &email, to_base64(&key)));
                return None;
            }
            Some(News::ListSeen { fleet, number }) => {
                let relay = self.relay.clone();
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
                eprintln!("The keys seen for the first time weren't kept: {error}");
            }
        }
    }
}
