//! Files for viewers, as whoever is signed in. As a service the agent is root,
//! and root doesn't write into a user's folder, where they could put a link to
//! anywhere: a helper (helper.rs) running as them has the folder (files.rs),
//! and the agent only passes the messages on.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use hawk_client::may;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

use crate::access::Admission;
use crate::account::{Account, Accounts};
use crate::config::Config;
use crate::files::{Local, QUEUE, Settings, op};
use crate::helper::{self, json, read_frame, write_frame};
use crate::hub::Message;
use crate::shells::{NOBODY, Reply};

const JSON: u8 = 0;
const MESSAGE: u8 = 1;
/// Between looks at whether the user is still who it was started for.
const LOOK: Duration = Duration::from_secs(5);
/// A helper nobody has asked anything for this long ends. Unpacking a large
/// folder is the longest it's busy without a word.
const IDLE: Duration = Duration::from_secs(30 * 60);

#[derive(Debug, Serialize, Deserialize)]
enum Order {
    /// The first.
    Start(Settings),
    /// A new connection to the relay, with viewers of its own.
    Connected(u64),
    Gone(u64),
}

/// A message, and what it's about.
#[derive(Debug, PartialEq, Eq)]
struct Passed {
    connection: u64,
    viewer: u64,
    /// For the log; not on the way back.
    who: String,
    message: Message,
}

impl Passed {
    fn pack(&self) -> Vec<u8> {
        let length = |bytes: &[u8]| u32::try_from(bytes.len()).unwrap_or(u32::MAX).to_le_bytes();
        let Self { connection, viewer, who, message: Message { op, header, data } } = self;
        let head = [connection.to_le_bytes(), viewer.to_le_bytes()].concat();
        [&head, &length(who.as_bytes())[..], who.as_bytes(), &[*op], &length(header), header, data].concat()
    }

    fn unpack(frame: &[u8]) -> Option<Self> {
        fn sized(from: &[u8]) -> Option<(&[u8], &[u8])> {
            let (length, rest) = from.split_first_chunk::<4>()?;
            rest.split_at_checked(usize::try_from(u32::from_le_bytes(*length)).ok()?)
        }
        let (connection, rest) = frame.split_first_chunk::<8>()?;
        let (viewer, rest) = rest.split_first_chunk::<8>()?;
        let (who, rest) = sized(rest)?;
        let (op, rest) = rest.split_first()?;
        let (header, data) = sized(rest)?;
        Some(Self {
            connection: u64::from_le_bytes(*connection),
            viewer: u64::from_le_bytes(*viewer),
            who: String::from_utf8(who.to_vec()).ok()?,
            message: Message { op: *op, header: header.to_vec(), data: data.to_vec() },
        })
    }
}

// --- The agent's side ---

enum Ask {
    Connected(mpsc::Sender<Reply>),
    Message { viewer: u64, who: String, message: Message },
    Gone(u64),
}

pub struct Files {
    asks: mpsc::UnboundedSender<Ask>,
}

impl Files {
    pub fn start(accounts: Accounts, config: &Config) -> Self {
        let (asks, asked) = mpsc::unbounded_channel();
        let settings = Settings { folder: config.drop_folder().to_owned(), max_size: config.max_file_size() };
        tokio::spawn(attend(accounts, settings, asked));
        Self { asks }
    }

    /// Where the answers to this connection's viewers come from.
    pub fn connect(&self) -> mpsc::Receiver<Reply> {
        let (tell, told) = mpsc::channel(QUEUE);
        let _ = self.asks.send(Ask::Connected(tell));
        told
    }

    /// `who` is for the log.
    pub fn handle(&self, viewer: u64, who: String, message: Message) {
        let _ = self.asks.send(Ask::Message { viewer, who, message });
    }

    /// Their transfers stop. What arrived of a file is kept, so offering it
    /// again goes on from there.
    pub fn drop_viewer(&self, viewer: u64) {
        let _ = self.asks.send(Ask::Gone(viewer));
    }
}

/// What to answer instead, when that's not theirs to ask.
pub fn refusal(who: &Admission, asked: &Message) -> Option<Message> {
    let needed = match asked.op {
        op::LIST if !who.may(may::FILES_SEE) => {
            // What else it says is for sending, too.
            let nothing = json!({ "dir": "", "files": [], "places": false, "folders": true });
            return Some(Message { op: op::LISTING, header: nothing.to_string().into_bytes(), data: Vec::new() });
        }
        op::OFFER | op::CHUNK => may::FILES_SEND,
        op::FETCH | op::ACK => may::FILES_GET,
        _ => return None,
    };
    (!who.may(needed)).then(|| error(asked, "you may not do that with this machine's files"))
}

/// The connection there is now, and where its viewers' answers go.
type Now = Arc<Mutex<Option<(u64, mpsc::Sender<Reply>)>>>;

fn answers_to(now: &Now) -> Option<(u64, mpsc::Sender<Reply>)> {
    now.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// One user's.
struct Helper {
    uid: u32,
    orders: mpsc::UnboundedSender<(u8, Vec<u8>)>,
    asked: Instant,
    /// Closed once it has ended.
    ended: watch::Receiver<()>,
}

impl Helper {
    fn start(account: &Account, settings: &Settings, now: &Now) -> std::io::Result<Self> {
        let (child, mut to, mut from) = helper::start(account, "files")?;
        let (orders, mut ordered) = mpsc::unbounded_channel::<(u8, Vec<u8>)>();
        let (alive, ended) = watch::channel(());
        tokio::spawn(async move {
            while let Some((kind, frame)) = ordered.recv().await {
                if write_frame(&mut to, kind, &frame).await.is_err() {
                    break;
                }
            }
            // Which it takes for the end, once this is dropped.
        });
        let answers = Arc::clone(now);
        tokio::spawn(async move {
            while let Some((_, frame)) = read_frame(&mut from).await {
                let Some(passed) = Passed::unpack(&frame) else { continue };
                // A viewer of another connection may have the same number.
                if let Some((connection, tell)) = answers_to(&answers)
                    && connection == passed.connection
                {
                    let _ = tell.send((passed.viewer, passed.message)).await;
                }
            }
            helper::finish(child).await;
            drop(alive);
        });
        let started = Self { uid: account.uid, orders, asked: Instant::now(), ended };
        started.order(&Order::Start(settings.clone()));
        if let Some((connection, _)) = answers_to(now) {
            started.order(&Order::Connected(connection));
        }
        Ok(started)
    }

    fn order(&self, order: &Order) {
        let _ = self.orders.send((JSON, json(order)));
    }

    fn is_over(&self) -> bool {
        self.ended.has_changed().is_err()
    }
}

/// Has a helper with whoever is signed in, once a viewer asks for something.
async fn attend(accounts: Accounts, settings: Settings, mut asked: mpsc::UnboundedReceiver<Ask>) {
    let now = Now::default();
    let mut connections = 0;
    let mut helper: Option<Helper> = None;
    let mut look = tokio::time::interval(LOOK);
    loop {
        let ask = tokio::select! {
            ask = asked.recv() => ask,
            _ = look.tick() => {
                // Someone else's by now, or nobody's: it lets go of their home.
                if let Some(there) = &helper
                    && (there.asked.elapsed() > IDLE || accounts.user().is_none_or(|user| user.uid != there.uid))
                {
                    helper = None;
                }
                continue;
            }
        };
        match ask {
            None => return,
            Some(Ask::Connected(tell)) => {
                connections += 1;
                *now.lock().unwrap_or_else(PoisonError::into_inner) = Some((connections, tell));
                if let Some(helper) = &helper {
                    helper.order(&Order::Connected(connections));
                }
            }
            Some(Ask::Gone(viewer)) => {
                if let Some(helper) = &helper {
                    helper.order(&Order::Gone(viewer));
                }
            }
            Some(Ask::Message { viewer, who, message }) => {
                let begins = matches!(message.op, op::LIST | op::OFFER | op::FETCH);
                if begins {
                    let user = accounts.user();
                    let same = |there: &Helper| user.as_ref().is_some_and(|user| user.uid == there.uid) && !there.is_over();
                    if !helper.as_ref().is_some_and(same) {
                        // The last one's transfers end first.
                        helper = None;
                        let started = user.ok_or_else(|| NOBODY.to_owned()).and_then(|user| {
                            Helper::start(&user, &settings, &now).map_err(|why| {
                                tracing::warn!("couldn't reach {}'s files: {why}", user.name);
                                "the machine's drop folder isn't available".to_owned()
                            })
                        });
                        match started {
                            Ok(new) => helper = Some(new),
                            Err(why) => refuse(&now, viewer, &message, &why),
                        }
                    }
                }
                if let (Some(helper), Some((connection, _))) = (&mut helper, answers_to(&now)) {
                    helper.asked = Instant::now();
                    let _ = helper.orders.send((MESSAGE, Passed { connection, viewer, who, message }.pack()));
                }
            }
        }
    }
}

/// Without a helper to say it.
fn refuse(now: &Now, viewer: u64, asked: &Message, why: &str) {
    let error = error(asked, why);
    if let Some((_, tell)) = answers_to(now) {
        // Not waiting for room: what else is asked shouldn't.
        tokio::spawn(async move { tell.send((viewer, error)).await });
    }
}

fn error(asked: &Message, why: &str) -> Message {
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct About {
        id: String,
    }
    let About { id } = serde_json::from_slice(&asked.header).unwrap_or_default();
    let header = json!({ "id": id, "message": why }).to_string().into_bytes();
    Message { op: op::ERROR, header, data: Vec::new() }
}

// --- The helper's side ---

/// What it does, until the agent is done with it.
pub async fn help() -> Result<(), String> {
    let (from, to) = helper::pipes()?;
    talk(from, to).await;
    Ok(())
}

async fn talk(mut from: impl AsyncRead + Unpin, mut to: impl AsyncWrite + Unpin + Send + 'static) {
    let (say, mut said) = mpsc::channel::<Passed>(1);
    tokio::spawn(async move {
        while let Some(passed) = said.recv().await {
            if write_frame(&mut to, MESSAGE, &passed.pack()).await.is_err() {
                return;
            }
        }
    });
    let mut files: Option<Local> = None;
    let mut now = 0;
    while let Some((kind, frame)) = read_frame(&mut from).await {
        if kind == MESSAGE {
            if let (Some(files), Some(asked)) = (&files, Passed::unpack(&frame))
                && asked.connection == now
            {
                files.handle(asked.viewer, asked.who, asked.message);
            }
            continue;
        }
        match (serde_json::from_slice(&frame), &files) {
            (Ok(Order::Start(settings)), None) => files = Some(Local::start(settings)),
            (Ok(Order::Connected(connection)), Some(files)) => {
                now = connection;
                let (mut told, say) = (files.connect(), say.clone());
                tokio::spawn(async move {
                    while let Some((viewer, message)) = told.recv().await {
                        let passed = Passed { connection, viewer, who: String::new(), message };
                        if say.send(passed).await.is_err() {
                            return;
                        }
                    }
                });
            }
            (Ok(Order::Gone(viewer)), Some(files)) => files.drop_viewer(viewer),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::tests::Scratch;

    #[test]
    fn a_message_is_the_same_on_the_other_side() {
        let message = Message { op: 3, header: b"{\"id\":\"a\"}".to_vec(), data: vec![0, 1, 255] };
        let passed = Passed { connection: 7, viewer: u64::MAX, who: "AB12 CD34".into(), message };
        let packed = passed.pack();
        assert_eq!(Passed::unpack(&packed), Some(passed));
        for cut in 0..packed.len() - 3 {
            assert_eq!(Passed::unpack(&packed[..cut]), None);
        }
    }

    #[tokio::test]
    async fn a_helper_answers_the_connection_that_asked() {
        let scratch = Scratch::new("transfers");
        let folder = scratch.0.join("drop").to_string_lossy().into_owned();
        let (ours, theirs) = tokio::io::duplex(1 << 16);
        let (from, to) = tokio::io::split(theirs);
        tokio::spawn(talk(from, to));
        let (mut from, mut to) = tokio::io::split(ours);
        let ask = |connection, viewer| {
            let message = Message { op: op::LIST, header: b"{}".to_vec(), data: Vec::new() };
            Passed { connection, viewer, who: "AB12".into(), message }.pack()
        };
        // Asked before there's a folder to speak of: not an answer, nor the end.
        write_frame(&mut to, MESSAGE, &ask(0, 1)).await.unwrap();
        for order in [Order::Start(Settings { folder, max_size: 10 }), Order::Connected(1), Order::Connected(2)] {
            write_frame(&mut to, JSON, &json(&order)).await.unwrap();
        }
        for (connection, viewer) in [(1, 5), (2, 6)] {
            write_frame(&mut to, MESSAGE, &ask(connection, viewer)).await.unwrap();
        }
        let (_, frame) = read_frame(&mut from).await.unwrap();
        let answer = Passed::unpack(&frame).unwrap();
        assert_eq!((answer.connection, answer.viewer, answer.message.op), (2, 6, op::LISTING));
        assert!(scratch.0.join("drop").is_dir());
    }

    #[tokio::test]
    async fn with_nobody_signed_in_it_says_so() {
        let config = Config::default();
        // Nobody by that name.
        let files = Files::start(Accounts::Service { otherwise: Some("nobody-is-called-this".into()) }, &config);
        let mut told = files.connect();
        if (Accounts::Service { otherwise: None }).user().is_some() {
            return; // Somebody is, at this computer.
        }
        let header = b"{\"id\":\"a\",\"name\":\"x\"}".to_vec();
        files.handle(4, "AB12".into(), Message { op: op::FETCH, header, data: Vec::new() });
        let (viewer, message) = told.recv().await.unwrap();
        let header: serde_json::Value = serde_json::from_slice(&message.header).unwrap();
        assert_eq!((viewer, message.op, &header["id"], &header["message"]), (4, op::ERROR, &json!("a"), &json!(NOBODY)));
    }
}
