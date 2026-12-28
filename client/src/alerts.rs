//! Hearing about alerts while the app is closed: a connection of its own,
//! with a token that's only good for this (relay/src/phone_alerts.rs). It
//! comes back by itself, and an alert is let go only once it's been shown.

use std::sync::Arc;
use std::time::Duration;

use futures_util::{FutureExt, SinkExt, StreamExt};
use rustls::ClientConfig;
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;
use tokio_tungstenite::tungstenite::Message;
use zeroize::Zeroizing;

use crate::api::RelayAddress;
use crate::socket::{SocketError, Stream, open};
use crate::tls::{self, Pin};

/// Longer than two of the relay's pings.
const QUIET: Duration = Duration::from_secs(150);
const LEAVING: Duration = Duration::from_secs(10);
const FIRST_WAIT: Duration = Duration::from_secs(5);
/// Asking more often would wear the battery while the relay is away.
const LONGEST_WAIT: Duration = Duration::from_secs(600);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Alert {
    /// The machine's id, empty for a test.
    pub machine: String,
    pub title: String,
    pub text: String,
    /// Unix seconds.
    pub at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Heard {
    /// Whether the relay is there; said when it changes.
    Connected(bool),
    Alert(Alert),
    /// The account doesn't want this phone told any more. It's over.
    Removed,
}

#[derive(Deserialize)]
struct Sent {
    id: i64,
    alert: Alert,
}

pub struct Alerts {
    relay: RelayAddress,
    tls: ClientConfig,
    token: Zeroizing<String>,
    socket: Option<Stream>,
    /// The one handed out last: shown once the next is asked for.
    shown: Option<i64>,
    wait: Option<Duration>,
    connected: Option<bool>,
    again: Arc<Notify>,
}

impl Alerts {
    pub fn new(relay: RelayAddress, pin: Option<Pin>, token: String) -> Self {
        let (tls, token) = (tls::config(pin), Zeroizing::new(token));
        Self { relay, tls, token, socket: None, shown: None, wait: None, connected: None, again: Arc::default() }
    }

    /// Ring it when the network changed: the connection may be dead without
    /// a word, and there's no need to wait any longer.
    pub fn again(&self) -> Arc<Notify> {
        self.again.clone()
    }

    /// What's next. Asking says that the last alert has been shown.
    pub async fn next(&mut self) -> Heard {
        loop {
            let Some(socket) = &mut self.socket else {
                if self.connected == Some(true) {
                    self.connected = Some(false);
                    return Heard::Connected(false);
                }
                if let Some(heard) = self.connect().await {
                    return heard;
                }
                continue;
            };
            if let Some(id) = self.shown.take() {
                let got = serde_json::json!({ "got": id }).to_string();
                if socket.send(Message::Text(got.into())).await.is_err() {
                    self.socket = None;
                    continue;
                }
            }
            let message = tokio::select! {
                message = tokio::time::timeout(QUIET, socket.next()) => message,
                () = self.again.notified() => {
                    self.socket = None;
                    self.wait = None;
                    continue;
                }
            };
            match message {
                Ok(Some(Ok(Message::Text(text)))) => {
                    self.wait = None;
                    // One it can't read is asked for again with every
                    // connection, until the app is updated or it's too old.
                    let Ok(sent) = serde_json::from_str::<Sent>(&text) else { continue };
                    self.shown = Some(sent.id);
                    return Heard::Alert(sent.alert);
                }
                // The library answers pings as it reads.
                Ok(Some(Ok(message))) if !message.is_close() => self.wait = None,
                _ => self.socket = None,
            }
        }
    }

    /// Has the relay forget this phone, if it can be reached now.
    pub async fn leave(&mut self) {
        let told = async {
            if self.socket.is_none() {
                self.socket = open(self.relay.alerts_socket(), &self.token, &self.tls).await.ok();
            }
            if let Some(socket) = &mut self.socket {
                let leave = serde_json::json!({ "leave": true }).to_string();
                let _ = socket.send(Message::Text(leave.into())).await;
                // It hangs up once it has.
                while let Some(Ok(_)) = socket.next().await {}
            }
        };
        let _ = tokio::time::timeout(LEAVING, told).await;
        self.socket = None;
    }

    /// Waits first, unless it's the first time or the last connection was
    /// good for something.
    async fn connect(&mut self) -> Option<Heard> {
        if let Some(wait) = self.wait {
            tokio::select! {
                () = tokio::time::sleep(wait) => {}
                () = self.again.notified() => self.wait = None,
            }
        }
        // What changed before now is what this connects over.
        let _ = self.again.notified().now_or_never();
        self.wait = Some(self.wait.map_or(FIRST_WAIT, |wait| (wait * 2).min(LONGEST_WAIT)));
        match open(self.relay.alerts_socket(), &self.token, &self.tls).await {
            Ok(socket) => {
                self.socket = Some(socket);
                self.shown = None;
                (self.connected.replace(true) != Some(true)).then_some(Heard::Connected(true))
            }
            Err(SocketError::SignedOut) => Some(Heard::Removed),
            Err(_) => (self.connected.replace(false) != Some(false)).then_some(Heard::Connected(false)),
        }
    }
}
