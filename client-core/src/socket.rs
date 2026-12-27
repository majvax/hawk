//! The live connection to the relay: events and frames in, commands out.

use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use reqwest::header::{AUTHORIZATION, HeaderValue};
use rustls::ClientConfig;
use tokio::net::TcpStream;
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::{self, Message};
use tokio_tungstenite::{Connector, MaybeTlsStream, WebSocketStream, connect_async_tls_with_config};

use crate::api::Api;
use crate::protocol::{Command, Event};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);

pub(crate) type Stream = WebSocketStream<MaybeTlsStream<TcpStream>>;

#[derive(Debug, thiserror::Error)]
pub enum SocketError {
    #[error("not signed in")]
    SignedOut,
    #[error("the relay didn't answer in time")]
    TimedOut,
    #[error("the connection to the relay failed: {0}")]
    Connection(Box<tungstenite::Error>),
    #[error("the relay closed the connection")]
    Closed,
    #[error("the relay sent something unreadable: {0}")]
    BadEvent(#[from] serde_json::Error),
}

impl From<tungstenite::Error> for SocketError {
    fn from(error: tungstenite::Error) -> Self {
        match error {
            tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed => Self::Closed,
            tungstenite::Error::Http(response) if response.status() == 401 => Self::SignedOut,
            other => Self::Connection(Box::new(other)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Incoming {
    Event(Box<Event>),
    /// For [`crate::view::View::on_frame`].
    Frame(Bytes),
}

pub struct Sender(SplitSink<Stream, Message>);
pub struct Receiver {
    stream: SplitStream<Stream>,
    heard: Instant,
}

/// Opens the socket with the API's session. The first event is a snapshot
/// of the machines.
pub async fn connect(api: &Api) -> Result<(Sender, Receiver), SocketError> {
    let token = api.token().ok_or(SocketError::SignedOut)?;
    let (sink, stream) = open(api.relay().socket(), &token, &api.tls).await?.split();
    Ok((Sender(sink), Receiver { stream, heard: Instant::now() }))
}

pub(crate) async fn open(address: String, token: &str, tls: &ClientConfig) -> Result<Stream, SocketError> {
    let mut request = address.into_client_request()?;
    let mut bearer = HeaderValue::from_str(&format!("Bearer {token}")).map_err(|_| SocketError::SignedOut)?;
    bearer.set_sensitive(true);
    request.headers_mut().insert(AUTHORIZATION, bearer);
    let connector = Connector::Rustls(Arc::new(tls.clone()));
    // No Nagle: input goes out as it happens.
    let connecting = connect_async_tls_with_config(request, None, true, Some(connector));
    let (stream, _) = tokio::time::timeout(CONNECT_TIMEOUT, connecting).await.map_err(|_| SocketError::TimedOut)??;
    Ok(stream)
}

impl Sender {
    pub async fn send(&mut self, command: &Command) -> Result<(), SocketError> {
        let json = serde_json::to_string(command)?;
        Ok(self.0.send(Message::Text(json.into())).await?)
    }

    /// Answered without a word: see [`Receiver::last_heard`].
    pub(crate) async fn ping(&mut self) -> Result<(), SocketError> {
        Ok(self.0.send(Message::Ping(Bytes::new())).await?)
    }

    pub async fn close(&mut self) -> Result<(), SocketError> {
        Ok(self.0.close().await?)
    }
}

impl Receiver {
    /// The next event or frame. After an error the connection is over; ask
    /// [`Api::session`] before opening another. Dropping the future loses
    /// nothing, so it can sit in a `select!`.
    pub async fn next(&mut self) -> Result<Incoming, SocketError> {
        loop {
            let message = self.stream.next().await.ok_or(SocketError::Closed)??;
            self.heard = Instant::now();
            match message {
                Message::Text(text) => return Ok(Incoming::Event(Box::new(serde_json::from_str(&text)?))),
                Message::Binary(frame) => return Ok(Incoming::Frame(frame)),
                Message::Close(_) => return Err(SocketError::Closed),
                // Pings are answered by the library as it reads.
                _ => {}
            }
        }
    }

    /// When anything last came, answers to pings included.
    pub(crate) fn last_heard(&self) -> Instant {
        self.heard
    }
}
