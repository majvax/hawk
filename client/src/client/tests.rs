use std::sync::Mutex;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;

use super::*;
use crate::api::RelayAddress;
use crate::crypto::to_base64;
use crate::protocol::PROTOCOL_VERSION;
use crate::statement::{self, Signed};

const HEARTBEAT: Duration = Duration::from_millis(300);

/// Stands in for a relay.
struct Relay {
    /// Those that opened the socket; None for one that was turned away.
    opened: mpsc::UnboundedReceiver<Option<Socket>>,
    says: Arc<Mutex<Says>>,
    me: Arc<Identity>,
}

struct Says {
    protocol: u32,
    signed_in: bool,
    /// The one fleet's.
    changes: Vec<Signed>,
}

type Socket = WebSocketStream<TcpStream>;

async fn soon<T>(future: impl Future<Output = T>) -> T {
    timeout(Duration::from_secs(5), future).await.expect("nothing came within 5 seconds")
}

impl Relay {
    async fn start() -> (Self, Client, mpsc::Receiver<News>, Value) {
        Self::start_with(Settings { heartbeat: HEARTBEAT, view_heartbeat: HEARTBEAT, ..Settings::default() }).await
    }

    async fn start_with(settings: Settings) -> (Self, Client, mpsc::Receiver<News>, Value) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let api = Api::new(RelayAddress::parse(&address).unwrap(), None, Some("token".into())).unwrap();
        let me = Identity::generate();
        let key = to_base64(Identity::generate().public_key());
        let machine = json!({
            "id": "m1", "name": "PC", "hostname": "PC", "ownerEmail": "me@example.com", "online": true,
            "owner": true, "fleet": "home", "permissions": ["*", "*@*"], "publicKey": key,
        });
        let changes = trust::tests::fleet(&me, "me@example.com", &key);
        let says = Arc::new(Mutex::new(Says { protocol: PROTOCOL_VERSION, signed_in: true, changes }));
        let (open, opened) = mpsc::unbounded_channel();
        tokio::spawn(answer(listener, Arc::clone(&says), open));
        let again = Identity::from_pkcs8(me.to_pkcs8(), me.public_key()).unwrap();
        let (client, news) = Client::start(Arc::new(api), me, settings);
        (Self { opened, says, me: Arc::new(again) }, client, news, machine)
    }

    fn says(&self) -> std::sync::MutexGuard<'_, Says> {
        self.says.lock().unwrap()
    }

    /// Adds a machine to the fleet.
    fn list(&self, id: &str, key: &str) {
        let mut says = self.says();
        let fleet = crate::fleet::Fleet::read(&says.changes).0.unwrap();
        let fields = [("id", id), ("key", key), ("into", "home")];
        says.changes.push(self.me.sign(fleet.next(&to_base64(self.me.public_key()), 0, "add-machine", &fields)));
    }

    /// The next that opens; None once it was refused.
    async fn socket(&mut self) -> Option<Socket> {
        soon(self.opened.recv()).await.unwrap()
    }

    async fn socket_with(&mut self, machine: &Value) -> Socket {
        let mut socket = self.socket().await.unwrap();
        say(&mut socket, json!({ "type": "snapshot", "machines": [machine] })).await;
        socket
    }
}

/// Answers requests, one at a time.
async fn answer(listener: TcpListener, says: Arc<Mutex<Says>>, open: mpsc::UnboundedSender<Option<Socket>>) {
    while let Ok((mut stream, _)) = listener.accept().await {
        let mut head = [0; 2048];
        let size = stream.peek(&mut head).await.unwrap();
        let asked = String::from_utf8_lossy(&head[..size]).into_owned();
        let (body, signed_in) = {
            let says = says.lock().unwrap();
            let after = asked.split_once("/api/fleets/home/changes?after=").map(|(_, rest)| rest.split(' ').next());
            let body = match after {
                Some(after) => Some(json!(says.changes[after.unwrap().parse::<usize>().unwrap()..])),
                None => asked.starts_with("GET /api/version").then(|| json!({ "protocol": says.protocol })),
            };
            (body, says.signed_in)
        };
        if body.is_none() && signed_in {
            let _ = open.send(Some(tokio_tungstenite::accept_async(stream).await.unwrap()));
            continue;
        }
        // Closing with some of it unread would reset the connection.
        let _ = stream.read(&mut head).await.unwrap();
        let status = if body.is_some() { "200 OK" } else { "401 Unauthorized" };
        let text = body.as_ref().map(Value::to_string).unwrap_or_default();
        let answer = format!(
            "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
            text.len()
        );
        stream.write_all(answer.as_bytes()).await.unwrap();
        if body.is_none() {
            let _ = open.send(None);
        }
    }
}

async fn say(socket: &mut Socket, event: Value) {
    socket.send(Message::Text(event.to_string().into())).await.unwrap();
}

/// The next command. None if the client says nothing for a while.
async fn hear_all(socket: &mut Socket) -> Option<Value> {
    let command = async {
        loop {
            if let Message::Text(text) = socket.next().await.unwrap().unwrap() {
                return serde_json::from_str(&text).unwrap();
            }
        }
    };
    timeout(HEARTBEAT * 2, command).await.ok()
}

/// Its type.
async fn hear(socket: &mut Socket) -> Option<String> {
    Some(hear_all(socket).await?["type"].as_str().unwrap().to_owned())
}

/// What it does to which machine: "start_view m1", and whether that's only for
/// its numbers.
async fn hear_whom(socket: &mut Socket) -> Option<(String, bool)> {
    let command = hear_all(socket).await?;
    let text = |field| command[field].as_str().unwrap();
    Some((format!("{} {}", text("type"), text("deviceId")), command["numbers"] == true))
}

/// Skips news up to the first this takes.
async fn news<T>(news: &mut mpsc::Receiver<News>, mut wanted: impl FnMut(News) -> Option<T>) -> T {
    soon(async {
        loop {
            if let Some(found) = wanted(news.recv().await.expect("the news ended")) {
                return found;
            }
        }
    })
    .await
}

fn reconnecting(news: News) -> Option<String> {
    if let News::Reconnecting { reason, .. } = news { Some(reason) } else { None }
}

fn changed(machine: &Value, field: &str, value: Value) -> Value {
    let mut machine = machine.clone();
    machine[field] = value;
    json!({ "type": "machine_updated", "machine": machine })
}

#[tokio::test]
async fn a_dropped_link_comes_back_with_its_view() {
    let (mut relay, client, mut told, machine) = Relay::start().await;
    client.watch("m1");
    let mut socket = relay.socket_with(&machine).await;
    assert_eq!(hear(&mut socket).await.as_deref(), Some("start_view"));
    drop(socket);
    news(&mut told, reconnecting).await;
    // Typed meanwhile: said to be lost, and not sent once it's back.
    assert_eq!(client.act(|view| view.paste("late")).await, Err(ActError::NotWatching));
    client.retry_now();
    let mut socket = relay.socket_with(&machine).await;
    assert_eq!(hear(&mut socket).await.as_deref(), Some("start_view"));
    assert_eq!(hear(&mut socket).await, None);
}

#[tokio::test]
async fn a_link_that_died_silently_is_noticed() {
    let (mut relay, _client, mut told, machine) = Relay::start().await;
    let _unread = relay.socket_with(&machine).await;
    assert_eq!(news(&mut told, reconnecting).await, "the relay stopped answering");
}

#[tokio::test]
async fn a_dead_link_is_noticed_sooner_with_a_view_open() {
    let settings =
        Settings { heartbeat: Duration::from_secs(60), view_heartbeat: HEARTBEAT, ..Settings::default() };
    let (mut relay, client, mut told, machine) = Relay::start_with(settings).await;
    let _unread = relay.socket_with(&machine).await;
    assert!(timeout(HEARTBEAT * 4, news(&mut told, reconnecting)).await.is_err());
    client.watch("m1");
    assert_eq!(news(&mut told, reconnecting).await, "the relay stopped answering");
}

#[tokio::test]
async fn a_quiet_link_is_kept() {
    let (mut relay, client, mut told, machine) = Relay::start().await;
    let mut socket = relay.socket_with(&machine).await;
    for _ in 0..3 {
        assert_eq!(hear(&mut socket).await, None);
    }
    // An app that looks away for long doesn't lose it either.
    client.watch("m1");
    assert_eq!(hear(&mut socket).await.as_deref(), Some("start_view"));
    while let Ok(heard) = told.try_recv() {
        assert!(!matches!(heard, News::Reconnecting { .. }));
    }
}

#[tokio::test]
async fn a_refused_view_waits_for_a_change() {
    let (mut relay, client, mut told, machine) = Relay::start().await;
    client.watch("m1");
    let mut socket = relay.socket_with(&machine).await;
    assert_eq!(hear(&mut socket).await.as_deref(), Some("start_view"));
    say(&mut socket, json!({ "type": "view_rejected", "deviceId": "m1", "reason": "not today" })).await;
    let refused = |news| if let News::Refused(reason) = news { Some(reason) } else { None };
    assert_eq!(news(&mut told, refused).await, "not today");
    say(&mut socket, changed(&machine, "viewers", json!([]))).await;
    assert_eq!(hear(&mut socket).await, None);
    say(&mut socket, changed(&machine, "permissions", json!(["*", "*@*", "screen.watch"]))).await;
    assert_eq!(hear(&mut socket).await.as_deref(), Some("start_view"));

    // A key nobody vouched for isn't tried at all.
    say(&mut socket, json!({ "type": "capture_ended", "deviceId": "m1" })).await;
    say(&mut socket, changed(&machine, "fleet", Value::Null)).await;
    assert_eq!(news(&mut told, refused).await, "this machine hasn't been added yet");
    assert_eq!(hear(&mut socket).await, None);
}

#[tokio::test]
async fn whose_key_to_trust_is_in_the_fleets_list() {
    let (mut relay, client, mut told, machine) = Relay::start().await;
    let refused = |news| if let News::Refused(reason) = news { Some(reason) } else { None };
    let seen = |news| if let News::ListSeen { number, .. } = news { Some(number) } else { None };
    let mut another = machine.clone();
    another["id"] = json!("m2");
    client.watch("m2");
    let mut socket = relay.socket_with(&another).await;
    assert_eq!(news(&mut told, seen).await, 2);
    assert_eq!(news(&mut told, refused).await, "the fleet it's said to be in doesn't have this machine");
    client.watch("m1");
    assert_eq!(news(&mut told, |news| matches!(news, News::Removed).then_some(())).await, ());
    // It's added from another device: what's new of the list is read.
    let key = Identity::generate();
    relay.list("m2", &to_base64(key.public_key()));
    client.watch("m2");
    say(&mut socket, changed(&another, "publicKey", json!(to_base64(key.public_key())))).await;
    assert_eq!(news(&mut told, seen).await, 3);
    let command = hear_all(&mut socket).await.unwrap();
    assert_eq!(command["type"], "start_view");
    let join = command["join"]["statement"].as_str().unwrap();
    assert!(join.contains("\nfleet_number=3\n"), "{join}");
}

#[tokio::test]
async fn a_list_that_went_back_is_not_gone_by() {
    let settings = Settings { lists: HashMap::from([("home".to_owned(), 3)]), ..Settings::default() };
    let (mut relay, client, mut told, machine) = Relay::start_with(settings).await;
    client.watch("m1");
    let mut socket = relay.socket_with(&machine).await;
    let refused = |news| if let News::Refused(reason) = news { Some(reason) } else { None };
    let why = "the relay shows an older list of changes than this device has seen";
    assert_eq!(news(&mut told, refused).await, why);
    assert_eq!(hear(&mut socket).await, None);
    relay.list("m2", &to_base64(Identity::generate().public_key()));
    client.watch("m1");
    assert_eq!(hear(&mut socket).await.as_deref(), Some("start_view"));
}

#[tokio::test]
async fn a_view_follows_its_machine() {
    let (mut relay, client, mut told, machine) = Relay::start().await;
    client.watch("m1");
    let mut away = machine.clone();
    away["online"] = json!(false);
    let mut socket = relay.socket_with(&away).await;
    assert_eq!(hear(&mut socket).await, None);
    say(&mut socket, changed(&machine, "online", json!(true))).await;
    assert_eq!(hear(&mut socket).await.as_deref(), Some("start_view"));
    say(&mut socket, json!({ "type": "capture_ended", "deviceId": "m1" })).await;
    say(&mut socket, changed(&machine, "online", json!(false))).await;
    assert_eq!(hear(&mut socket).await, None);
    say(&mut socket, changed(&machine, "online", json!(true))).await;
    assert_eq!(hear(&mut socket).await.as_deref(), Some("start_view"));
    client.stop();
    assert_eq!(hear(&mut socket).await.as_deref(), Some("stop_view"));

    client.watch("m1");
    assert_eq!(hear(&mut socket).await.as_deref(), Some("start_view"));
    say(&mut socket, json!({ "type": "machine_removed", "id": "m1" })).await;
    news(&mut told, |news| matches!(news, News::Removed).then_some(())).await;
}

fn numbers(news: News) -> Option<(String, Numbers)> {
    if let News::Numbers { machine, numbers } = news { Some((machine, numbers)) } else { None }
}

#[tokio::test]
async fn numbers_come_beside_the_open_view() {
    let (mut relay, client, mut told, machine) = Relay::start().await;
    let started = |only| Some(("start_view m1".to_owned(), only));
    client.watch_numbers(true);
    let mut socket = relay.socket().await.unwrap();
    // One that's shared for a single view, and one whose owner keeps them.
    let mut others = [machine.clone(), machine.clone()];
    for (other, id) in others.iter_mut().zip(["m2", "m3"]) {
        other["id"] = json!(id);
    }
    others[0]["singleView"] = json!(true);
    others[1]["permissions"] = json!(["screen.watch"]);
    let machines = json!([machine, others[0], others[1]]);
    say(&mut socket, json!({ "type": "snapshot", "machines": machines, "numbers": true })).await;
    assert_eq!(hear_whom(&mut socket).await, started(true));
    assert_eq!(hear_whom(&mut socket).await, None);

    // The machine itself takes over from its numbers, and they from it.
    client.watch("m1");
    assert_eq!(hear_whom(&mut socket).await, started(false));
    client.stop();
    assert_eq!(hear_whom(&mut socket).await, Some(("stop_view m1".to_owned(), false)));
    assert_eq!(hear_whom(&mut socket).await, started(true));

    // When it drops, it isn't asked again until it's back.
    say(&mut socket, json!({ "type": "capture_ended", "deviceId": "m1" })).await;
    assert_eq!(hear(&mut socket).await, None);
    say(&mut socket, changed(&machine, "online", json!(false))).await;
    say(&mut socket, changed(&machine, "online", json!(true))).await;
    assert_eq!(hear_whom(&mut socket).await, started(true));

    // Nor when it says no, until something about it changes.
    say(&mut socket, json!({ "type": "view_rejected", "deviceId": "m1", "reason": "not today" })).await;
    let refused = ("m1".to_owned(), Numbers::Refused("not today".to_owned()));
    assert_eq!(news(&mut told, numbers).await, refused);
    say(&mut socket, changed(&machine, "viewers", json!([]))).await;
    assert_eq!(hear(&mut socket).await, None);
    say(&mut socket, changed(&machine, "permissions", json!(["*", "*@*", "screen.watch"]))).await;
    assert_eq!(hear_whom(&mut socket).await, started(true));

    client.watch_numbers(false);
    assert_eq!(hear_whom(&mut socket).await, Some(("stop_view m1".to_owned(), false)));
    assert_eq!(hear(&mut socket).await, None);
}

#[tokio::test]
async fn an_older_relay_is_not_asked_for_numbers() {
    let (mut relay, client, mut told, machine) = Relay::start().await;
    client.watch_numbers(true);
    let mut socket = relay.socket_with(&machine).await;
    assert_eq!(news(&mut told, numbers).await, ("m1".to_owned(), Numbers::Unsupported));
    // It would have the machine capture its screen for them.
    assert_eq!(hear(&mut socket).await, None);
}

#[tokio::test]
async fn an_answer_to_the_view_before_is_passed_over() {
    let (mut relay, client, mut told, machine) = Relay::start().await;
    client.watch("m1");
    let mut socket = relay.socket_with(&machine).await;
    assert_eq!(hear(&mut socket).await.as_deref(), Some("start_view"));
    let late = statement::build("hawk-accept-v1", &[("machine", "m1"), ("join", "another")]);
    let answer = json!({
        "type": "view_accepted", "deviceId": "m1", "statement": late, "signature": "bm8=", "wrappedKey": "bm8=",
    });
    say(&mut socket, answer).await;
    // Refusing it would stop the view that's on its way.
    assert_eq!(hear(&mut socket).await, None);
    while let Ok(heard) = told.try_recv() {
        assert!(!matches!(heard, News::Refused(_)));
    }
}

#[tokio::test]
async fn the_end_is_said_once() {
    let (mut relay, client, mut told, machine) = Relay::start().await;
    drop(relay.socket_with(&machine).await);
    news(&mut told, reconnecting).await;
    relay.says().signed_in = false;
    client.retry_now();
    assert!(relay.socket().await.is_none());
    news(&mut told, |news| matches!(news, News::SignedOut).then_some(())).await;
    assert!(soon(told.recv()).await.is_none());
    assert_eq!(client.act(|view| view.paste("x")).await, Err(ActError::NotWatching));

    let (mut relay, _client, mut told, _) = Relay::start().await;
    relay.says().protocol += 1;
    let newer = |news| matches!(news, News::Incompatible(Compatibility::RelayTooNew)).then_some(());
    tokio::select! {
        _ = relay.socket() => panic!("connected anyway"),
        () = news(&mut told, newer) => {}
    }
}

#[tokio::test]
async fn letting_go_closes_it() {
    let (mut relay, client, _told, machine) = Relay::start().await;
    let mut socket = relay.socket_with(&machine).await;
    drop(client);
    soon(async { while !matches!(socket.next().await, None | Some(Ok(Message::Close(_)))) {} }).await;
}

#[tokio::test]
async fn a_try_that_hangs_is_given_up() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = RelayAddress::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
    let api = Api::new(address, None, Some("token".into())).unwrap();
    let (_client, mut told) = Client::start(Arc::new(api), Identity::generate(), Settings::default());
    // Taken, and never answered: as when the link drops right after.
    let _hanging = soon(listener.accept()).await.unwrap();
    let reason = timeout(FIRST_ANSWER + Duration::from_secs(2), async {
        loop {
            if let Some(reason) = reconnecting(told.recv().await.unwrap()) {
                return reason;
            }
        }
    });
    assert_eq!(reason.await.unwrap(), "the relay didn't answer in time");
}

#[test]
fn slow_links_get_more_time() {
    assert_eq!([0, 1, 2, 3, 200].map(answer_within), [1, 1, 2, 4, 4].map(|times| FIRST_ANSWER * times));
}

#[test]
fn waits_grow_to_a_limit() {
    for (attempt, seconds) in [(0, 1.0), (1, 2.0), (4, 16.0), (5, 30.0), (200, 30.0)] {
        let wait = wait_before(attempt).as_secs_f64();
        assert!((seconds * 0.75..=seconds * 1.25 + 0.001).contains(&wait), "{attempt}: {wait}");
    }
}
