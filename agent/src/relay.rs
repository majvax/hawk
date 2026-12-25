//! The connection to the relay: enrolling, proving which machine this is,
//! and carrying the viewers' messages.

use std::sync::Arc;
use std::time::Duration;

use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use hawk_client::account::Identity;
use hawk_client::api::RelayAddress;
use hawk_client::crypto::{from_base64, hkdf, hmac, hmac_matches, is_public_key, sha256, to_base64};
use hawk_client::tls::{self, Pin};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::time::{Instant, MissedTickBehavior, interval, sleep, timeout};
use tokio_tungstenite::tungstenite::{Message as Frame, protocol::frame::coding::CloseCode};
use tokio_tungstenite::{Connector, MaybeTlsStream, WebSocketStream, connect_async_tls_with_config};

use crate::access::{Access, unix_seconds};
use crate::hub::{Command, Hub};
use crate::shells::{Reply, Shells};
use crate::state::{Folder, Machine};

/// What protocol 2 had: shells, and none of what 3 to 12 added for Windows
/// machines, so a relay of any age asks for nothing that isn't here.
const PROTOCOL: u32 = 2;

const ANSWER_TIMEOUT: Duration = Duration::from_secs(20);
const PING_EVERY: Duration = Duration::from_secs(20);
/// After this long without a word, not even an answer to a ping, the
/// connection is dead whatever TCP says.
const SILENCE: Duration = Duration::from_secs(60);
const RETRY: Duration = Duration::from_secs(5);
/// After being turned away, which rarely changes by itself.
const RETRY_REFUSED: Duration = Duration::from_secs(60);

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

#[derive(Debug, PartialEq, Eq)]
pub enum Ended {
    /// The relay doesn't take this machine (or its code).
    Refused,
    Lost(String),
}

struct Link {
    sink: SplitSink<Socket, Frame>,
    stream: SplitStream<Socket>,
    heard: Instant,
}

impl Link {
    async fn open(relay: &RelayAddress, pin: Option<Pin>) -> Result<Self, Ended> {
        let connector = Connector::Rustls(Arc::new(tls::config(pin)));
        // No Nagle: a keystroke's echo goes out as it comes.
        let connecting = connect_async_tls_with_config(relay.machine_socket(), None, true, Some(connector));
        let (socket, _) = timeout(ANSWER_TIMEOUT, connecting)
            .await
            .map_err(|_| Ended::Lost(format!("{relay} didn't answer")))?
            .map_err(|error| Ended::Lost(format!("couldn't connect to {relay}: {error}")))?;
        let (sink, stream) = socket.split();
        Ok(Self { sink, stream, heard: Instant::now() })
    }

    async fn send(&mut self, frame: Frame) -> Result<(), Ended> {
        match timeout(ANSWER_TIMEOUT, self.sink.send(frame)).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(error)) => Err(Ended::Lost(error.to_string())),
            Err(_) => Err(Ended::Lost("the relay stopped taking messages".to_owned())),
        }
    }

    async fn say(&mut self, message: &Value) -> Result<(), Ended> {
        self.send(Frame::text(message.to_string())).await
    }

    /// Dropping the future loses nothing.
    async fn hear(&mut self) -> Result<Command, Ended> {
        loop {
            let frame = self.stream.next().await.ok_or_else(|| Ended::Lost("the connection closed".to_owned()))?;
            self.heard = Instant::now();
            match frame.map_err(|error| Ended::Lost(error.to_string()))? {
                Frame::Text(text) => match serde_json::from_str(&text) {
                    Ok(command) => return Ok(command),
                    Err(error) => tracing::warn!("the relay said something unreadable: {error}"),
                },
                Frame::Close(Some(close)) if close.code == CloseCode::Policy => return Err(Ended::Refused),
                Frame::Close(_) => return Err(Ended::Lost("the relay closed the connection".to_owned())),
                _ => {}
            }
        }
    }

    /// Says hello and proves this machine holds `key`.
    async fn introduce(&mut self, key: &Identity, hello: Value) -> Result<(), Ended> {
        let mut message = json!({
            "type": "hello", "machine_id": hostname(), "version": env!("CARGO_PKG_VERSION"),
            "protocol": PROTOCOL, "features": ["shell"],
        });
        message.as_object_mut().expect("an object").extend(hello.as_object().expect("an object").clone());
        self.say(&message).await?;
        let Command::Challenge { nonce } = self.answer().await? else {
            return Err(Ended::Lost("the relay didn't ask for proof".to_owned()));
        };
        let nonce = from_base64(&nonce)
            .ok()
            .filter(|nonce| nonce.len() == 32)
            .ok_or_else(|| Ended::Lost("the relay's challenge is malformed".to_owned()))?;
        // The context keeps it from ever being a signature of anything else.
        let signature = key.sign_bytes(&[b"hawk-machine-auth-v1\0".as_slice(), &nonce].concat());
        self.say(&json!({ "type": "proof", "signature": signature })).await
    }

    async fn answer(&mut self) -> Result<Command, Ended> {
        timeout(ANSWER_TIMEOUT, self.hear()).await.map_err(|_| Ended::Lost("the relay didn't answer".to_owned()))?
    }
}

fn hostname() -> String {
    rustix::system::uname().nodename().to_string_lossy().into_owned()
}

/// As it's hashed and keyed with: however it was typed.
fn canonical(code: &str) -> String {
    let letter = |typed: char| match typed.to_ascii_uppercase() {
        'O' => '0',
        'I' | 'L' => '1',
        other => other,
    };
    code.chars().filter(char::is_ascii_alphanumeric).map(letter).collect()
}

/// The HMAC input and key by which the code's holder vouches for a key.
fn binding(code: &str, context: &str, public_key: &[u8]) -> ([u8; 32], Vec<u8>) {
    let key = *hkdf::<32>(code.as_bytes(), &[], "hawk-enroll-v1");
    (key, [context.as_bytes(), b"\0", public_key].concat())
}

/// Makes this a machine of the account that made `code`. The relay is never
/// told the code, only its hash, so it can't put its own key in the owner's
/// place.
pub async fn enroll(relay: RelayAddress, pin: Option<Pin>, code: &str) -> Result<Machine, String> {
    let code = canonical(code);
    let key = Identity::generate();
    let (mac, message) = binding(&code, "hawk-enroll-machine-v1", key.public_key());
    let hello = json!({
        "enroll_code_hash": to_base64(&sha256(code.as_bytes())), "public_key": to_base64(key.public_key()),
        "key_storage": "software", "binding": to_base64(&hmac(&mac, &message)),
    });
    let enrolling = async {
        let mut link = Link::open(&relay, pin).await?;
        link.introduce(&key, hello).await?;
        loop {
            if let Command::Enrolled { machine_id, owner_key, owner_binding } = link.answer().await? {
                return Ok((machine_id, owner_key, owner_binding));
            }
        }
    };
    let (id, owner_key, owner_binding) = enrolling.await.map_err(|ended| match ended {
        Ended::Refused => "the relay refused the code: it's wrong, expired or already used".to_owned(),
        Ended::Lost(why) => why,
    })?;
    let genuine = from_base64(&owner_key).ok().filter(|key| is_public_key(key)).is_some_and(|owner| {
        let (mac, message) = binding(&code, "hawk-enroll-owner-v1", &owner);
        from_base64(&owner_binding).is_ok_and(|tag| hmac_matches(&mac, &message, &tag))
    });
    if !genuine {
        return Err("the owner's key the relay sent doesn't match the code, so it isn't trusted. Remove the machine \
                    in the dashboard and enroll it again with a new code"
            .to_owned());
    }
    Ok(Machine { relay, pin, id, key, owner_key })
}

pub struct Agent {
    folder: Folder,
    machine: Machine,
    access: Access,
    shells: Shells,
}

impl Agent {
    pub fn new(folder: Folder, machine: Machine, shells: Shells) -> Result<Self, String> {
        let access = folder.access()?;
        Ok(Self { folder, machine, access, shells })
    }

    /// Stays connected until `stop`, then ends every shell.
    pub async fn run(mut self, stop: impl Future<Output = ()>) {
        let connected = async {
            loop {
                let ended = self.connection().await;
                self.shells.drop_viewers();
                let wait = match ended {
                    Ended::Refused => {
                        tracing::error!(
                            "the relay refused this machine: it was removed, or its owner's account is disabled"
                        );
                        RETRY_REFUSED
                    }
                    Ended::Lost(why) => {
                        tracing::warn!("{why}; trying again in {} s", RETRY.as_secs());
                        RETRY
                    }
                };
                self.meanwhile(sleep(wait)).await;
            }
        };
        tokio::select! {
            () = connected => {}
            () = stop => {}
        }
        self.shells.close().await;
    }

    /// Waits for `future` while the shells go on without a connection.
    async fn meanwhile<T>(&mut self, future: impl Future<Output = T>) -> T {
        tokio::pin!(future);
        let mut tick = interval(Duration::from_secs(1));
        loop {
            tokio::select! {
                output = &mut future => return output,
                event = self.shells.next_event() => {
                    self.shells.on_event(event);
                }
                _ = tick.tick() => self.shells.reap(&self.access, unix_seconds()),
            }
        }
    }

    async fn connection(&mut self) -> Ended {
        match self.connect_and_serve().await {
            Err(ended) => ended,
            Ok(never) => match never {},
        }
    }

    async fn connect_and_serve(&mut self) -> Result<std::convert::Infallible, Ended> {
        let (relay, pin) = (self.machine.relay.clone(), self.machine.pin);
        let mut link = self.meanwhile(async move { Link::open(&relay, pin).await }).await?;
        link.introduce(&self.machine.key, json!({ "machine": self.machine.id })).await?;
        tracing::info!("connected to {}", self.machine.relay);

        let mut hub = Hub::default();
        let mut pinged = Instant::now();
        let mut tick = interval(Duration::from_secs(1));
        tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                command = link.hear() => self.on_command(command?, &mut hub, &mut link).await?,
                event = self.shells.next_event() => {
                    let reply = self.shells.on_event(event);
                    send(&mut link, &mut hub, reply).await?;
                }
                _ = tick.tick() => {
                    self.turn_away(&mut hub, &mut link).await?;
                    if link.heard.elapsed() > SILENCE {
                        return Err(Ended::Lost("the relay went silent".to_owned()));
                    }
                    if pinged.elapsed() > PING_EVERY {
                        pinged = Instant::now();
                        link.send(Frame::Ping(Vec::new().into())).await?;
                    }
                }
            }
        }
    }

    async fn on_command(&mut self, command: Command, hub: &mut Hub, link: &mut Link) -> Result<(), Ended> {
        match command {
            Command::ViewerJoin { viewer, statement, signature, grant } => {
                let request = hawk_client::statement::Signed { statement, signature };
                let Machine { id, key, owner_key, .. } = &self.machine;
                let (answer, news) =
                    hub.join((id, key, owner_key), &mut self.access, viewer, &request, grant.as_ref(), unix_seconds());
                // Before the answer: a grant that isn't remembered could be
                // brought back after a newer one.
                if news {
                    self.save();
                }
                if hub.admission(viewer).is_none() {
                    self.shells.drop_viewer(viewer);
                }
                link.say(&answer).await?;
                // A newer grant ends the ones before it.
                self.turn_away(hub, link).await
            }
            Command::ViewerLeft { viewer } => {
                if let Some(admission) = hub.leave(viewer)
                    && self.access.left(&admission, unix_seconds())
                {
                    self.save();
                }
                self.shells.drop_viewer(viewer);
                Ok(())
            }
            Command::Revocations { revocations } => {
                if self.access.revoke(&self.machine.id, &self.machine.owner_key, &revocations) {
                    self.save();
                }
                self.turn_away(hub, link).await
            }
            Command::Shell { viewer, sealed } => {
                let Some(message) = hub.open(viewer, &sealed) else { return Ok(()) };
                let now = unix_seconds();
                let Some(who) = hub.admission(viewer).filter(|who| self.access.ended(who, now).is_none()) else {
                    return Ok(());
                };
                let replies = self.shells.handle(viewer, who, message);
                send(link, hub, replies).await
            }
            Command::Challenge { .. } | Command::Enrolled { .. } | Command::Other(_) => Ok(()),
        }
    }

    /// Ends what the owner's signatures no longer allow: viewers and shells.
    async fn turn_away(&mut self, hub: &mut Hub, link: &mut Link) -> Result<(), Ended> {
        let now = unix_seconds();
        for (viewer, rejection) in hub.turn_away(&self.access, now) {
            self.shells.drop_viewer(viewer);
            link.say(&rejection).await?;
        }
        self.shells.reap(&self.access, now);
        Ok(())
    }

    fn save(&self) {
        if let Err(error) = self.folder.save_access(&self.access) {
            tracing::error!("couldn't save who has access: {error}");
        }
    }
}

async fn send(link: &mut Link, hub: &mut Hub, replies: impl IntoIterator<Item = Reply>) -> Result<(), Ended> {
    for (viewer, message) in replies {
        if let Some(sealed) = hub.seal(viewer, &message) {
            link.say(&sealed).await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_is_the_same_however_it_is_typed() {
        assert_eq!(canonical(" 7k3qd-wx2mp-4hz8r-oIl "), "7K3QDWX2MP4HZ8R011");
    }
}
