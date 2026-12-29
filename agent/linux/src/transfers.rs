//! Files for viewers, as one of the computer's accounts. As a service the agent
//! is root, and root doesn't write into a user's folder, where they could put a link to
//! anywhere: a helper (helper.rs) running as them has the folder (files.rs),
//! and the agent only passes the messages on.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use hawk_client::may;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;

use crate::access::Admission;
use crate::account::{Account, Accounts, As, shown};
use crate::config::Config;
use crate::files::{Local, QUEUE, Settings, op};
use crate::helper::{self, json, read_frame, write_frame};
use crate::hub::Message;
use crate::shells::Reply;

const JSON: u8 = 0;
const MESSAGE: u8 = 1;
/// Folders there are helpers with at once.
const MAX_HELPERS: usize = 8;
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
    Message { viewer: u64, who: String, account: As, message: Message },
    Gone(u64),
}

pub struct Files {
    accounts: Accounts,
    asks: mpsc::UnboundedSender<Ask>,
}

impl Files {
    pub fn start(accounts: Accounts, config: &Config) -> Self {
        let (asks, asked) = mpsc::unbounded_channel();
        let settings = Settings { folder: config.drop_folder().to_owned(), max_size: config.max_file_size() };
        tokio::spawn(attend(accounts.clone(), settings, asked));
        Self { accounts, asks }
    }

    /// Where the answers to this connection's viewers come from.
    pub fn connect(&self) -> mpsc::Receiver<Reply> {
        let (tell, told) = mpsc::channel(QUEUE);
        let _ = self.asks.send(Ask::Connected(tell));
        told
    }

    /// What to answer them, if that's not left to a helper. `person` is for the
    /// log.
    pub fn handle(&self, viewer: u64, who: &Admission, person: String, mut message: Message) -> Option<Message> {
        let wanted = About::of(&message).account;
        let account = match As::parse(wanted.as_deref()) {
            Ok(As::System) => return Some(error(&message, "files are one of this machine's users', and never root's")),
            Ok(account) => account,
            Err(why) => return Some(error(&message, why)),
        };
        let needed = match message.op {
            op::LIST => may::FILES_SEE,
            op::OFFER | op::CHUNK => may::FILES_SEND,
            _ => may::FILES_GET,
        };
        let may = who.may_as(needed, &account);
        if message.op == op::LIST {
            // Which there are to choose from; the helper only passes it on.
            let theirs = [may::FILES_SEE, may::FILES_GET, may::FILES_SEND];
            let about = json!({ "account": account, "accounts": shown(&self.accounts.offered(who, &theirs, false)) });
            if !may {
                return Some(nothing(about, None));
            }
            message.header = about.to_string().into_bytes();
        } else if !may {
            return Some(error(&message, "you may not do that with this machine's files"));
        }
        let _ = self.asks.send(Ask::Message { viewer, who: person, account, message });
        None
    }

    /// Their transfers stop. What arrived of a file is kept, so offering it
    /// again goes on from there.
    pub fn drop_viewer(&self, viewer: u64) {
        let _ = self.asks.send(Ask::Gone(viewer));
    }
}

/// A listing without one: what else it says is for sending, too.
fn nothing(mut about: Value, problem: Option<&str>) -> Message {
    let rest = json!({ "dir": "", "files": [], "places": false, "folders": true, "problem": problem });
    if let (Value::Object(about), Value::Object(rest)) = (&mut about, rest) {
        about.extend(rest);
    }
    Message { op: op::LISTING, header: about.to_string().into_bytes(), data: Vec::new() }
}

/// The connection there is now, and where its viewers' answers go.
type Now = Arc<Mutex<Option<(u64, mpsc::Sender<Reply>)>>>;

fn answers_to(now: &Now) -> Option<(u64, mpsc::Sender<Reply>)> {
    now.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// One user's.
struct Helper {
    /// Someone asked for it by name, rather than as whoever is signed in.
    named: bool,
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
        let started = Self { named: false, orders, asked: Instant::now(), ended };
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

/// Has a helper with each account that viewers ask for something as.
async fn attend(accounts: Accounts, settings: Settings, mut asked: mpsc::UnboundedReceiver<Ask>) {
    let now = Now::default();
    let mut connections = 0;
    // By the user's number.
    let mut helpers: HashMap<u32, Helper> = HashMap::new();
    let mut look = tokio::time::interval(LOOK);
    loop {
        let ask = tokio::select! {
            ask = asked.recv() => ask,
            _ = look.tick() => {
                if !helpers.is_empty() {
                    // Once they're signed out it lets go of their home.
                    let user = accounts.user().map(|user| user.uid);
                    helpers.retain(|uid, helper| {
                        !helper.is_over() && helper.asked.elapsed() <= IDLE && (helper.named || user == Some(*uid))
                    });
                }
                continue;
            }
        };
        match ask {
            None => return,
            Some(Ask::Connected(tell)) => {
                connections += 1;
                *now.lock().unwrap_or_else(PoisonError::into_inner) = Some((connections, tell));
                for helper in helpers.values() {
                    helper.order(&Order::Connected(connections));
                }
            }
            Some(Ask::Gone(viewer)) => {
                for helper in helpers.values() {
                    helper.order(&Order::Gone(viewer));
                }
            }
            Some(Ask::Message { viewer, who, account, message }) => {
                let begins = matches!(message.op, op::LIST | op::OFFER | op::FETCH);
                let user = match accounts.get(&account) {
                    Ok(user) => user,
                    Err(why) => {
                        if begins {
                            refuse(&now, viewer, &message, why);
                        }
                        continue;
                    }
                };
                if begins && helpers.get(&user.uid).is_none_or(Helper::is_over) {
                    helpers.remove(&user.uid);
                    if helpers.len() >= MAX_HELPERS
                        && let Some(oldest) = helpers.iter().min_by_key(|(_, helper)| helper.asked).map(|(uid, _)| *uid)
                    {
                        helpers.remove(&oldest);
                    }
                    match Helper::start(&user, &settings, &now) {
                        Ok(new) => drop(helpers.insert(user.uid, new)),
                        Err(why) => {
                            tracing::warn!("couldn't reach {}'s files: {why}", user.name);
                            refuse(&now, viewer, &message, "the machine's drop folder isn't available");
                        }
                    }
                }
                if let (Some(helper), Some((connection, _))) = (helpers.get_mut(&user.uid), answers_to(&now)) {
                    helper.asked = Instant::now();
                    helper.named |= account != As::User;
                    let _ = helper.orders.send((MESSAGE, Passed { connection, viewer, who, message }.pack()));
                }
            }
        }
    }
}

/// Without a helper to say it.
fn refuse(now: &Now, viewer: u64, asked: &Message, why: &str) {
    let answer = match (asked.op, serde_json::from_slice(&asked.header)) {
        (op::LIST, Ok(about)) => nothing(about, Some(why)),
        _ => error(asked, why),
    };
    if let Some((_, tell)) = answers_to(now) {
        // Not waiting for room: what else is asked shouldn't.
        tokio::spawn(async move { tell.send((viewer, answer)).await });
    }
}

/// What the agent itself reads of a message.
#[derive(Default, Deserialize)]
#[serde(default)]
struct About {
    id: String,
    account: Option<String>,
}

impl About {
    fn of(message: &Message) -> Self {
        serde_json::from_slice(&message.header).unwrap_or_default()
    }
}

fn error(asked: &Message, why: &str) -> Message {
    let header = json!({ "id": About::of(asked).id, "message": why }).to_string().into_bytes();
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
    use crate::access::tests::admission;
    use crate::account::NOBODY;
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

    /// Messages an admission sends, and what the agent says to them itself.
    #[tokio::test]
    async fn whose_files_they_are_is_theirs_to_choose_as_far_as_they_may() {
        let files = Files::start(Accounts::Service, &Config::default());
        let mut told = files.connect();
        let who = admission("guest", false, "files.see@account:nobody-is-called-this,files.get@user,files.send@any");
        let ask = |op: u8, account: &str| {
            let header = json!({ "id": "a", "name": "x", "account": account }).to_string().into_bytes();
            files.handle(4, &who, "AB12".into(), Message { op, header, data: Vec::new() })
        };
        let header = |message: &Message| serde_json::from_slice::<Value>(&message.header).unwrap();
        for (op, account) in [(op::FETCH, "account:sam"), (op::OFFER, "system"), (op::OFFER, "root"), (op::FETCH, "any")] {
            assert_eq!(ask(op, account).expect("it's refused").op, op::ERROR, "{account}");
        }
        // They may send, so they're told where to.
        let refused = ask(op::LIST, "user").unwrap();
        assert_eq!((refused.op, &header(&refused)["accounts"][0]["id"]), (op::LISTING, &json!("user")));
        assert!(ask(op::LIST, "account:nobody-is-called-this").is_none());
        let (_, listing) = told.recv().await.unwrap();
        assert!(listing.op == op::LISTING && header(&listing)["problem"].as_str().unwrap().contains("no account"));
        if Accounts::Service.user().is_some() {
            return; // Somebody is signed in at this computer.
        }
        assert!(ask(op::FETCH, "user").is_none());
        let (viewer, message) = told.recv().await.unwrap();
        let header = header(&message);
        assert_eq!((viewer, message.op, &header["id"], &header["message"]), (4, op::ERROR, &json!("a"), &json!(NOBODY)));
    }
}
