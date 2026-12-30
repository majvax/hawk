//! Telling a machine's owner that something is up with it, while nobody
//! looks: by email, by text message (sms.rs), or by calling an address of
//! theirs (a webhook, Discord, Slack, ntfy), or in the app on a phone
//! (phone_alerts.rs).
//!
//! What's worth telling is the machine's to decide, from its owner's rules,
//! which never come here: it asks for ways by their ids, each with what
//! happened, or without where its owner wants that kept from this way. That a
//! machine went offline is for the relay to say, being the one who sees it.
//!
//! An address is called from the relay, which may sit in a network the
//! account can't reach. So it's only let out to public addresses, checked
//! where the name is resolved, unless the relay's settings allow it.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::pin::Pin;
use std::sync::{Mutex, PoisonError};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use axum::Json;
use axum::extract::{Path, State};
use axum::http::{Request, StatusCode, header};
use bytes::Bytes;
use http_body_util::{BodyExt, Full, Limited};
use hyper_rustls::{HttpsConnector, HttpsConnectorBuilder};
use hyper_util::client::legacy::Client as HttpClient;
use hyper_util::client::legacy::connect::{HttpConnector, dns::Name};
use hyper_util::rt::TokioExecutor;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use tracing::{error, info, warn};
use url::{Host, Url};

use crate::AppState;
use crate::api;
use crate::audit::{Client, Details, Event, Kind};
use crate::auth::{self, CurrentUser, SteppedUp};
use crate::error::ApiError;
use crate::phone_alerts::{self, Phones, Told};
use crate::settings::{Now, PRIVATE_ALERTS};
use crate::sms::{self, Purpose, Texts};

const MOST_WAYS: usize = 8;
const LONGEST_NAME: usize = 40;
const LONGEST_ADDRESS: usize = 2000;
const LONGEST_TEXT: usize = 200;
/// Everything one account's machines may say in an hour. A machine that
/// can't make up its mind stops there.
const PER_HOUR: usize = 40;
pub const TIMEOUT: Duration = Duration::from_secs(10);
/// An address that didn't answer is called again after these.
const AGAIN: [Duration; 2] = [Duration::from_secs(30), Duration::from_secs(300)];
/// How often machines are looked over for some that went offline.
const LOOK_EVERY: Duration = Duration::from_secs(15);
/// A machine takes seconds to come back from a dropped connection.
const LEAST_OFFLINE: u32 = 60;
const MOST_OFFLINE: u32 = 86_400;
/// A number that's been added is good once the code sent to it is typed in,
/// in this many seconds and tries.
const CODE_TTL: i64 = 600;
const CODE_TRIES: i64 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WayKind {
    /// To the account's own address, and no other: this isn't for writing to
    /// other people.
    Email,
    Webhook,
    Discord,
    Slack,
    Ntfy,
    Sms,
    /// The app on a phone, listening.
    App,
}

impl WayKind {
    const ALL: [Self; 7] =
        [Self::Email, Self::Webhook, Self::Discord, Self::Slack, Self::Ntfy, Self::Sms, Self::App];

    fn name(self) -> &'static str {
        match self {
            Self::Email => "email",
            Self::Webhook => "webhook",
            Self::Discord => "discord",
            Self::Slack => "slack",
            Self::Ntfy => "ntfy",
            Self::Sms => "sms",
            Self::App => "app",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }
}

struct Way {
    id: String,
    user_id: i64,
    kind: WayKind,
    name: String,
    /// The email address, or the sealed address to call or number to text.
    to: Vec<u8>,
}

/// What an address is bound to when sealed. It's often a secret by itself.
fn address_context(id: &str) -> Vec<u8> {
    format!("alert way {id}").into_bytes()
}

fn code_context(id: &str) -> Vec<u8> {
    format!("alert way code {id}").into_bytes()
}

// --- What's said --------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum What {
    Alert,
    Over,
    Test,
}

/// One thing to tell, by one way.
#[derive(Debug, Clone)]
struct Said {
    what: What,
    machine_id: String,
    machine: String,
    text: Option<String>,
    /// Unix seconds.
    at: i64,
}

impl Said {
    fn sentence(&self) -> String {
        let machine = &self.machine;
        match (self.what, &self.text) {
            (What::Test, _) => "This is a test from Hawk: alerts about your machines come this way.".to_owned(),
            (_, Some(text)) => format!("{machine}: {text}"),
            (What::Alert, None) => format!("{machine} needs attention"),
            (What::Over, None) => format!("{machine} is back to normal"),
        }
    }

    fn on_a_phone(&self) -> Told {
        let (title, text) = match (self.what, &self.text) {
            (What::Test, _) => ("Hawk".to_owned(), self.sentence()),
            (_, Some(text)) => (self.machine.clone(), text.clone()),
            (What::Alert, None) => (self.machine.clone(), "Needs attention".to_owned()),
            (What::Over, None) => (self.machine.clone(), "Back to normal".to_owned()),
        };
        Told { machine: self.machine_id.clone(), title, text, at: self.at }
    }

    fn time(&self) -> String {
        OffsetDateTime::from_unix_timestamp(self.at).ok().and_then(|at| at.format(&Rfc3339).ok()).unwrap_or_default()
    }

    /// The body to post, and its type.
    fn body(&self, kind: WayKind) -> (&'static str, String) {
        let sentence = self.sentence();
        let body = match kind {
            WayKind::Ntfy | WayKind::Email | WayKind::Sms | WayKind::App => return ("text/plain; charset=utf-8", sentence),
            // A machine's name could call everyone in the channel.
            WayKind::Discord => json!({ "content": sentence, "allowed_mentions": { "parse": [] } }),
            WayKind::Slack => {
                json!({ "text": sentence.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;") })
            }
            WayKind::Webhook => {
                let event = match self.what {
                    What::Alert => "alert",
                    What::Over => "over",
                    What::Test => "test",
                };
                let machine = (!self.machine_id.is_empty()).then(|| json!({ "id": self.machine_id, "name": self.machine }));
                json!({
                    "event": event, "machine": machine, "message": sentence, "details": self.text, "at": self.time(),
                })
            }
        };
        ("application/json", body.to_string())
    }
}

// --- Calling an address -------------------------------------------------------------------------

/// Whether anyone on the internet could call this address themselves.
fn is_public(address: IpAddr) -> bool {
    match address.to_canonical() {
        IpAddr::V4(v4) => {
            let [a, b, c, _] = v4.octets();
            let special = v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_multicast()
                || v4.is_documentation()
                || a == 0
                || a >= 240
                || (a == 100 && (64..128).contains(&b))
                || (a == 192 && b == 0 && c == 0)
                || (a == 198 && (b == 18 || b == 19));
            !special
        }
        IpAddr::V6(v6) => {
            let parts = v6.segments();
            // Others carry an IPv4 address inside, or are local in some way.
            let within = |high: u16, low: u16| {
                let ([a, b], [c, d]) = (high.to_be_bytes(), low.to_be_bytes());
                is_public(Ipv4Addr::new(a, b, c, d).into())
            };
            match parts[0] {
                0x64 if parts[1] == 0xff9b && parts[2..6] == [0; 4] => within(parts[6], parts[7]),
                0x2002 => within(parts[1], parts[2]),
                0x2001 => parts[1] >= 0x200 && parts[1] != 0xdb8,
                first => first & 0xe000 == 0x2000,
            }
        }
    }
}

/// Resolves names, and keeps the addresses that may be called. Here rather
/// than before the call: a name can change its mind in between.
#[derive(Clone)]
pub struct Resolver {
    private: bool,
}

impl tower_service::Service<Name> for Resolver {
    type Response = std::vec::IntoIter<SocketAddr>;
    type Error = std::io::Error;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, name: Name) -> Self::Future {
        let private = self.private;
        Box::pin(async move {
            let all = tokio::net::lookup_host((name.as_str(), 0)).await?;
            let allowed: Vec<SocketAddr> = all.filter(|address| private || is_public(address.ip())).collect();
            if allowed.is_empty() {
                return Err(std::io::Error::other(PRIVATE_REFUSED));
            }
            Ok(allowed.into_iter())
        })
    }
}

const PRIVATE_REFUSED: &str = "this relay's admin hasn't allowed alerts to private addresses";

pub type Http = HttpClient<HttpsConnector<HttpConnector<Resolver>>, Full<Bytes>>;

/// With `private`, any address may be called, and over plain HTTP too.
pub fn http_client(private: bool) -> Result<Http, String> {
    let mut connector = HttpConnector::new_with_resolver(Resolver { private });
    connector.enforce_http(false);
    connector.set_connect_timeout(Some(TIMEOUT));
    let builder = HttpsConnectorBuilder::new()
        .with_provider_and_platform_verifier(rustls::crypto::ring::default_provider())
        .map_err(|error| format!("setting up HTTPS: {error}"))?;
    // Something at home rarely has a certificate.
    let builder = if private { builder.https_or_http() } else { builder.https_only() };
    Ok(HttpClient::builder(TokioExecutor::new()).build(builder.enable_http1().wrap_connector(connector)))
}

struct Caller {
    http: Http,
    private: bool,
}

impl Caller {
    fn new(private: bool) -> Result<Self, String> {
        Ok(Self { http: http_client(private)?, private })
    }

    /// An address someone gives, if it may be called.
    fn check(&self, address: &str) -> Result<Url, String> {
        let url = Url::parse(address.trim()).map_err(|_| "this isn't a web address".to_owned())?;
        if address.len() > LONGEST_ADDRESS || !matches!(url.scheme(), "https" | "http") {
            return Err("this isn't a web address".into());
        }
        if url.scheme() == "http" && !self.private {
            return Err("the address has to start with https://".into());
        }
        if !url.username().is_empty() || url.password().is_some() {
            return Err("the address can't have a user name or password in it".into());
        }
        // Never resolved, so it's looked at here.
        let literal = match url.host() {
            Some(Host::Ipv4(address)) => Some(IpAddr::V4(address)),
            Some(Host::Ipv6(address)) => Some(IpAddr::V6(address)),
            Some(Host::Domain(_)) => None,
            None => return Err("this isn't a web address".into()),
        };
        if literal.is_some_and(|address| !self.private && !is_public(address)) {
            return Err(PRIVATE_REFUSED.into());
        }
        Ok(url)
    }

    /// Posts it once. A redirect isn't followed: it's an error like others.
    async fn post(&self, kind: WayKind, address: &str, said: &Said) -> Result<(), String> {
        let url = self.check(address)?;
        let (content_type, body) = said.body(kind);
        let mut request = Request::post(url.as_str())
            .header(header::CONTENT_TYPE, content_type)
            .header(header::USER_AGENT, "hawk-relay");
        if kind == WayKind::Ntfy {
            request = request.header("Title", "Hawk");
            if said.what == What::Alert {
                request = request.header("Priority", "high");
            }
        }
        let request = request.body(Full::new(Bytes::from(body))).map_err(|error| error.to_string())?;
        let call = async {
            let response = self.http.request(request).await.map_err(|error| crate::acme::with_causes(&error))?;
            let status = response.status();
            // Read, so that the connection can be used again; never shown.
            let _ = Limited::new(response.into_body(), 64 * 1024).collect().await;
            if status.is_success() { Ok(()) } else { Err(format!("it answered {status}")) }
        };
        tokio::time::timeout(TIMEOUT, call).await.unwrap_or_else(|_| Err("it didn't answer in time".into()))
    }
}

// --- Telling ------------------------------------------------------------------------------------

/// What this part of the relay keeps in memory.
pub struct Teller {
    /// To addresses anyone can reach.
    public: Caller,
    /// To any, once the relay's settings allow it.
    any: Caller,
    /// None when the admin has no service that sends them.
    texts: Option<Texts>,
    pub phones: Phones,
    said: Mutex<HashMap<i64, Vec<Instant>>>,
    started: i64,
}

impl Teller {
    pub fn from_env() -> Result<Self, String> {
        Self::new(Texts::from_env()?)
    }

    pub fn new(texts: Option<Texts>) -> Result<Self, String> {
        Ok(Self { public: Caller::new(false)?, any: Caller::new(true)?, texts, phones: Phones::default(), said: Mutex::default(), started: auth::now() })
    }

    fn caller(&self, settings: &Now) -> &Caller {
        if settings.on(PRIVATE_ALERTS) { &self.any } else { &self.public }
    }

    /// Whether this account's machines may say one more thing, counting it.
    fn may_say(&self, user_id: i64) -> bool {
        const HOUR: Duration = Duration::from_secs(3600);
        let mut said = self.said.lock().unwrap_or_else(PoisonError::into_inner);
        said.retain(|_, times| times.last().is_some_and(|last| last.elapsed() < HOUR));
        let times = said.entry(user_id).or_default();
        times.retain(|at| at.elapsed() < HOUR);
        let may = times.len() < PER_HOUR;
        if may {
            times.push(Instant::now());
        }
        may
    }
}

const NO_TEXTS: &str = "this relay doesn't send text messages";

/// Tells one way, once.
async fn tell(state: &AppState, way: &Way, said: &Said) -> Result<(), String> {
    if way.kind == WayKind::Email {
        let mailer = state.mailer.as_ref().ok_or("this relay doesn't send email")?;
        let to = String::from_utf8_lossy(&way.to);
        return mailer.send_alert(&to, &said.sentence(), &said.time()).await;
    }
    if way.kind == WayKind::App {
        return phone_alerts::tell(state, &way.id, &said.on_a_phone()).await;
    }
    let address = state.secret_key.open(&way.to, &address_context(&way.id));
    let address = address.and_then(|address| String::from_utf8(address).ok()).ok_or("its address can't be read")?;
    if way.kind == WayKind::Sms {
        let texts = state.alerts.texts.as_ref().ok_or(NO_TEXTS)?;
        texts.take(way.user_id, Purpose::Alert)?;
        return texts.send(&address, &said.sentence()).await;
    }
    state.alerts.caller(&state.settings.now()).post(way.kind, &address, said).await
}

/// Tells one way in the background, trying again a few times, and writes down
/// how it went.
fn tell_soon(state: &AppState, way: Way, said: Said) {
    let state = state.clone();
    tokio::spawn(async move {
        let mut result = tell(&state, &way, &said).await;
        for wait in AGAIN {
            if result.is_ok() {
                break;
            }
            tokio::time::sleep(wait).await;
            result = tell(&state, &way, &said).await;
        }
        if let Err(why) = &result {
            warn!(way = %way.id, kind = way.kind.name(), %why, "an alert couldn't be told");
        }
        let (id, failed) = (way.id, result.err());
        if let Err(error) = state.db.call(move |conn| note(conn, &id, failed.as_deref())).await {
            error!(%error, "writing down how an alert went failed");
        }
    });
}

/// One way a machine asks to have something told by.
#[derive(Debug, Clone, Deserialize)]
pub struct Asked {
    id: String,
    #[serde(default)]
    text: Option<String>,
}

/// As one line of plain text, whatever a machine sends.
pub fn tidy(text: &str) -> String {
    text.chars().filter(|char| !char.is_control()).take(LONGEST_TEXT).collect()
}

/// A machine has something to say. Only its owner's own ways are used,
/// whatever it asks for.
pub async fn on_alert(state: &AppState, machine_id: &str, at: i64, over: bool, asked: Vec<Asked>) {
    let what = if over { What::Over } else { What::Alert };
    // What waited for a connection keeps its time, unless the clock is off.
    let now = auth::now();
    let at = if (now - 7 * 86_400..=now).contains(&at) { at } else { now };
    let asked = asked.into_iter().take(MOST_WAYS).map(|way| (way.id, way.text.as_deref().map(tidy))).collect();
    if let Err(error) = tell_owner(state, machine_id, what, at, asked).await {
        error!(%error, "passing on an alert failed");
    }
}

async fn tell_owner(
    state: &AppState,
    machine_id: &str,
    what: What,
    at: i64,
    asked: Vec<(String, Option<String>)>,
) -> rusqlite::Result<()> {
    let id = machine_id.to_owned();
    let found = state.db.call(move |conn| {
        let mut find = conn.prepare_cached("SELECT name, owner_id FROM machines WHERE public_id = ?1")?;
        let found: Option<(String, i64)> = find.query_row([id], |row| Ok((row.get(0)?, row.get(1)?))).optional()?;
        found.map(|(name, owner_id)| Ok((name, owner_id, ways_of(conn, owner_id)?))).transpose()
    });
    let Some((machine, owner_id, ways)) = found.await? else { return Ok(()) };
    for (way, text) in ways.into_iter().filter_map(|way| {
        let (_, text) = asked.iter().find(|(id, _)| *id == way.id)?;
        Some((way, text.clone()))
    }) {
        if !state.alerts.may_say(owner_id) {
            warn!(owner_id, %machine_id, "too many alerts in an hour: some aren't told");
            break;
        }
        let said = Said { what, machine_id: machine_id.to_owned(), machine: tidy(&machine), text, at };
        tell_soon(state, way, said);
    }
    Ok(())
}

/// Tells an account something about one of its machines (its id and name), or
/// about a fleet (without an id): by all of its ways, or by email if it has
/// none.
pub async fn tell_account(state: &AppState, user_id: i64, (id, name): (&str, &str), text: &str) -> rusqlite::Result<()> {
    if !state.alerts.may_say(user_id) {
        warn!(user_id, "too many alerts in an hour: some aren't told");
        return Ok(());
    }
    let (ways, email) = state.db.call(move |conn| Ok((ways_of(conn, user_id)?, email_of(conn, user_id)?))).await?;
    let said = Said {
        what: What::Alert,
        machine_id: id.to_owned(),
        machine: tidy(name),
        text: Some(text.to_owned()),
        at: auth::now(),
    };
    if let (true, Some(mailer), Some(email)) = (ways.is_empty(), &state.mailer, email) {
        mailer.send_notice(&email, &said.sentence());
    }
    for way in ways {
        tell_soon(state, way, said.clone());
    }
    Ok(())
}

// --- Offline ------------------------------------------------------------------------------------

/// When to say that a machine is offline, for its owner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OfflineRule {
    enabled: bool,
    /// For how long.
    seconds: u32,
    tell: Vec<String>,
    /// Whether to say when it's back.
    over: bool,
}

impl Default for OfflineRule {
    fn default() -> Self {
        Self { enabled: false, seconds: 300, tell: Vec::new(), over: true }
    }
}

/// Looks for machines that went offline, or came back, for as long as the
/// relay runs.
pub fn spawn_offline_watch(state: AppState) {
    tokio::spawn(async move {
        let mut every = tokio::time::interval(LOOK_EVERY);
        every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            every.tick().await;
            if let Err(error) = look_for_offline(&state, auth::now()).await {
                error!(%error, "looking for machines that went offline failed");
            }
        }
    });
}

async fn look_for_offline(state: &AppState, now: i64) -> rusqlite::Result<()> {
    let online = state.registry.online();
    for watched in state.db.call(watched_machines).await? {
        let here = online.contains_key(&watched.machine_id);
        // Nobody was online while the relay itself was off.
        let gone = now - watched.last_seen_at.max(state.alerts.started);
        let what = match (here, watched.told) {
            (false, false) if gone >= i64::from(watched.rule.seconds) => What::Alert,
            (true, true) => What::Over,
            _ => continue,
        };
        let (id, told) = (watched.machine_id.clone(), what == What::Alert);
        state.db.call(move |conn| set_told_offline(conn, &id, told)).await?;
        info!(machine_id = %watched.machine_id, offline = told, "telling its owner");
        if what == What::Over && !watched.rule.over {
            continue;
        }
        let text = if told { format!("offline for {}", describe_seconds(gone)) } else { "back online".to_owned() };
        let asked = watched.rule.tell.into_iter().map(|way| (way, Some(text.clone()))).collect();
        tell_owner(state, &watched.machine_id, what, now, asked).await?;
    }
    Ok(())
}

fn describe_seconds(seconds: i64) -> String {
    match seconds {
        ..5400 => format!("{} min", (seconds + 30) / 60),
        5400..172_800 => format!("{} hours", (seconds + 1800) / 3600),
        _ => format!("{} days", (seconds + 43_200) / 86_400),
    }
}

// --- Storage ------------------------------------------------------------------------------------

/// The ones that can be used: not a number that's still to be confirmed.
fn ways_of(conn: &Connection, user_id: i64) -> rusqlite::Result<Vec<Way>> {
    let mut statement = conn.prepare(
        "SELECT w.id, w.kind, w.name, CASE w.kind WHEN 'email' THEN CAST(u.email AS BLOB) ELSE w.address END
           FROM alert_ways w JOIN users u ON u.id = w.user_id
          WHERE w.user_id = ?1 AND w.code IS NULL AND u.disabled = 0 ORDER BY w.created_at, w.id",
    )?;
    let ways = statement.query_map([user_id], |row| {
        let kind = WayKind::from_name(&row.get::<_, String>(1)?).unwrap_or(WayKind::Webhook);
        Ok(Way { id: row.get(0)?, user_id, kind, name: row.get(2)?, to: row.get(3)? })
    })?;
    ways.collect()
}

/// Only one that's known to be theirs.
fn email_of(conn: &Connection, user_id: i64) -> rusqlite::Result<Option<String>> {
    let find = "SELECT email FROM users WHERE id = ?1 AND disabled = 0 AND email_verified_at IS NOT NULL";
    conn.query_row(find, [user_id], |row| row.get(0)).optional()
}

/// How the last one went.
fn note(conn: &Connection, id: &str, failed: Option<&str>) -> rusqlite::Result<()> {
    let failed = failed.map(tidy);
    conn.execute("UPDATE alert_ways SET last_at = ?1, last_error = ?2 WHERE id = ?3", params![auth::now(), failed, id])?;
    Ok(())
}

struct Watched {
    machine_id: String,
    last_seen_at: i64,
    rule: OfflineRule,
    told: bool,
}

fn watched_machines(conn: &Connection) -> rusqlite::Result<Vec<Watched>> {
    let mut statement = conn.prepare(
        "SELECT m.public_id, m.last_seen_at, m.offline_rule, m.offline_told
           FROM machines m JOIN users u ON u.id = m.owner_id
          WHERE m.offline_rule IS NOT NULL AND m.last_seen_at IS NOT NULL AND u.disabled = 0",
    )?;
    let machines = statement.query_map([], |row| {
        let rule = serde_json::from_str(&row.get::<_, String>(2)?).unwrap_or_default();
        Ok(Watched {
            machine_id: row.get(0)?,
            last_seen_at: row.get(1)?,
            rule,
            told: row.get(3)?,
        })
    })?;
    machines.filter(|machine| machine.as_ref().map_or(true, |machine| machine.rule.enabled)).collect()
}

fn set_told_offline(conn: &Connection, machine_id: &str, told: bool) -> rusqlite::Result<()> {
    conn.execute("UPDATE machines SET offline_told = ?1 WHERE public_id = ?2", params![told, machine_id])?;
    Ok(())
}

// --- Routes -------------------------------------------------------------------------------------

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WayView {
    id: String,
    kind: WayKind,
    name: String,
    /// The host it calls, or the end of a number. The rest of the address
    /// stays here: with most of them, whoever has it can write there.
    host: Option<String>,
    /// Not yet for a number whose code hasn't been typed in.
    confirmed: bool,
    last_at: Option<i64>,
    last_error: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WaysView {
    ways: Vec<WayView>,
    /// Whether this relay can send this account email.
    email: bool,
    /// Whether this relay can send text messages.
    sms: bool,
    /// Whether it can tell the app on a phone: an older one doesn't say.
    app: bool,
    /// Whether addresses in the server's own network can be called.
    private: bool,
}

fn can_email(state: &AppState, current: &CurrentUser) -> bool {
    state.mailer.is_some() && api::email_verified(state, current.account)
}

pub async fn list(State(state): State<AppState>, current: CurrentUser) -> Result<Json<WaysView>, ApiError> {
    let user_id = current.user.id;
    let rows = state
        .db
        .call(move |conn| {
            let mut statement = conn.prepare(
                "SELECT id, kind, name, host, last_at, last_error, code IS NULL FROM alert_ways
                  WHERE user_id = ?1 ORDER BY created_at, id",
            )?;
            let ways = statement.query_map([user_id], |row| {
                Ok(WayView {
                    id: row.get(0)?,
                    kind: WayKind::from_name(&row.get::<_, String>(1)?).unwrap_or(WayKind::Webhook),
                    name: row.get(2)?,
                    host: row.get(3)?,
                    last_at: row.get(4)?,
                    last_error: row.get(5)?,
                    confirmed: row.get(6)?,
                })
            })?;
            ways.collect::<rusqlite::Result<Vec<_>>>()
        })
        .await?;
    let email = can_email(&state, &current);
    let sms = state.alerts.texts.is_some();
    Ok(Json(WaysView { ways: rows, email, sms, app: true, private: state.settings.now().on(PRIVATE_ALERTS) }))
}

#[derive(Debug, Deserialize)]
pub struct NewWay {
    kind: WayKind,
    name: String,
    #[serde(default)]
    address: String,
}

/// Adds a way. It's where this account's news will go, so it takes a fresh
/// second factor. A number is sent a code first, for `confirm`; a phone gets
/// the token to listen with, once.
pub async fn add(
    State(state): State<AppState>,
    client: Client,
    SteppedUp(current): SteppedUp,
    Json(body): Json<NewWay>,
) -> Result<Json<Value>, ApiError> {
    let name = tidy(body.name.trim());
    if name.is_empty() || name.chars().count() > LONGEST_NAME {
        return Err(ApiError::bad_request(format!("the name must be 1 to {LONGEST_NAME} characters")));
    }
    let id = uuid::Uuid::new_v4().to_string();
    let mut to_confirm = None;
    let token = (body.kind == WayKind::App).then(auth::random_token);
    let (host, address) = if body.kind == WayKind::Sms {
        if state.alerts.texts.is_none() {
            return Err(ApiError::Conflict(NO_TEXTS.into()));
        }
        let number = sms::number(&body.address)
            .ok_or_else(|| ApiError::bad_request("write the number with its country, like +33 6 12 34 56 78"))?;
        let sealed = state.secret_key.seal(number.as_bytes(), &address_context(&id));
        let host = sms::masked(&number);
        to_confirm = Some((number, new_code()));
        (Some(host), sealed)
    } else if body.kind == WayKind::App {
        (None, Vec::new())
    } else if body.kind == WayKind::Email {
        if !can_email(&state, &current) {
            return Err(ApiError::Conflict(match &state.mailer {
                None => "this relay doesn't send email".into(),
                Some(_) => "confirm your email address first: check your inbox".into(),
            }));
        }
        (None, Vec::new())
    } else {
        let url = state.alerts.caller(&state.settings.now()).check(&body.address).map_err(ApiError::BadRequest)?;
        (url.host_str().map(str::to_owned), state.secret_key.seal(url.as_str().as_bytes(), &address_context(&id)))
    };
    let (user_id, kind, now) = (current.user.id, body.kind.name(), auth::now());
    let (new, named) = (id.clone(), name.clone());
    let token_hash = token.as_deref().map(auth::token_hash);
    let code = to_confirm.as_ref().map(|(_, code)| state.secret_key.seal(code.as_bytes(), &code_context(&id)));
    let added = state
        .db
        .call(move |conn| {
            conn.execute(
                "INSERT INTO alert_ways (id, user_id, kind, name, host, address, created_at, code, code_until, token_hash)
                 SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?9, ?10, ?11
                  WHERE (SELECT count(*) FROM alert_ways WHERE user_id = ?2) < ?8",
                params![
                    new, user_id, kind, named, host, address, now, MOST_WAYS as i64, code, now + CODE_TTL, token_hash,
                ],
            )
        })
        .await?;
    if added == 0 {
        return Err(ApiError::Conflict(format!("an account can have up to {MOST_WAYS} ways to be told")));
    }
    let confirmed = to_confirm.is_none();
    if let Some((number, code)) = to_confirm
        && let Err(why) = send_code(&state, user_id, &number, &code).await
    {
        let id = id.clone();
        state.db.call(move |conn| conn.execute("DELETE FROM alert_ways WHERE id = ?1", [id])).await?;
        return Err(ApiError::Conflict(why));
    }
    let event = Event::new(Kind::AlertWayAdded).by(user_id).client(&client);
    state.audit.record(event.details(Details::name(name)));
    Ok(Json(json!({ "id": id, "confirmed": confirmed, "token": token })))
}

/// Six digits.
fn new_code() -> String {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).expect("OS random number generator unavailable");
    format!("{:06}", u64::from_le_bytes(bytes) % 1_000_000)
}

async fn send_code(state: &AppState, user_id: i64, number: &str, code: &str) -> Result<(), String> {
    let texts = state.alerts.texts.as_ref().ok_or(NO_TEXTS)?;
    texts.take(user_id, Purpose::Code)?;
    let text = format!("{code} is your code to get Hawk's alerts at this number. If you didn't ask for it, ignore this.");
    texts.send(number, &text).await
}

#[derive(Debug, Deserialize)]
pub struct TypedCode {
    code: String,
}

/// Whoever added a number has it: they know the code sent there.
pub async fn confirm(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<String>,
    Json(body): Json<TypedCode>,
) -> Result<StatusCode, ApiError> {
    let (user_id, way) = (current.user.id, id.clone());
    // The try is counted before it's looked at, so that many at once don't
    // get more of them.
    let sealed = state
        .db
        .call(move |conn| {
            conn.query_row(
                "UPDATE alert_ways SET code_tries = code_tries + 1
                  WHERE id = ?1 AND user_id = ?2 AND code IS NOT NULL AND code_tries < ?3 AND code_until > ?4
                  RETURNING code",
                params![way, user_id, CODE_TRIES, auth::now()],
                |row| row.get::<_, Vec<u8>>(0),
            )
            .optional()
        })
        .await?;
    let Some(sealed) = sealed else {
        return Err(ApiError::Conflict("this code doesn't work any more: remove the number and add it again".into()));
    };
    let typed: String = body.code.chars().filter(|char| !char.is_whitespace()).collect();
    if state.secret_key.open(&sealed, &code_context(&id)).as_deref() != Some(typed.as_bytes()) {
        return Err(ApiError::Conflict("that isn't the code".into()));
    }
    state.db.call(move |conn| conn.execute("UPDATE alert_ways SET code = NULL WHERE id = ?1", [id])).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn remove(
    State(state): State<AppState>,
    client: Client,
    SteppedUp(current): SteppedUp,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let user_id = current.user.id;
    let way = id.clone();
    let name = state
        .db
        .call(move |conn| {
            conn.query_row(
                "DELETE FROM alert_ways WHERE id = ?1 AND user_id = ?2 RETURNING name",
                params![id, user_id],
                |row| row.get::<_, String>(0),
            )
            .optional()
        })
        .await?
        .ok_or(ApiError::NotFound)?;
    // A phone that listens is let go.
    state.alerts.phones.ring(&way);
    let event = Event::new(Kind::AlertWayRemoved).by(user_id).client(&client);
    state.audit.record(event.details(Details::name(name)));
    Ok(StatusCode::NO_CONTENT)
}

/// Says something by one way now, and how it went.
pub async fn test(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(id): Path<String>,
) -> Result<StatusCode, ApiError> {
    let user_id = current.user.id;
    let ways = state.db.call(move |conn| ways_of(conn, user_id)).await?;
    let way = ways.into_iter().find(|way| way.id == id).ok_or(ApiError::NotFound)?;
    if !state.alerts.may_say(user_id) {
        return Err(ApiError::TooManyRequests);
    }
    let nothing = String::new();
    let said = Said { what: What::Test, machine_id: nothing.clone(), machine: nothing, text: None, at: auth::now() };
    let result = tell(&state, &way, &said).await;
    let failed = result.clone().err();
    state.db.call(move |conn| note(conn, &id, failed.as_deref())).await?;
    result.map_err(|why| ApiError::Conflict(format!("{}: {why}", way.name)))?;
    Ok(StatusCode::NO_CONTENT)
}

/// Only the owner's.
pub async fn offline_rule(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(machine_id): Path<String>,
) -> Result<Json<OfflineRule>, ApiError> {
    let owner_id = current.user.id;
    let rule = state
        .db
        .call(move |conn| {
            conn.query_row(
                "SELECT offline_rule FROM machines WHERE public_id = ?1 AND owner_id = ?2",
                params![machine_id, owner_id],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()
        })
        .await?
        .ok_or(ApiError::NotFound)?;
    Ok(Json(rule.and_then(|rule| serde_json::from_str(&rule).ok()).unwrap_or_default()))
}

pub async fn set_offline_rule(
    State(state): State<AppState>,
    current: CurrentUser,
    Path(machine_id): Path<String>,
    Json(rule): Json<OfflineRule>,
) -> Result<StatusCode, ApiError> {
    if !(LEAST_OFFLINE..=MOST_OFFLINE).contains(&rule.seconds) {
        return Err(ApiError::bad_request("it can wait from a minute to a day"));
    }
    if rule.tell.len() > MOST_WAYS || rule.tell.iter().any(|way| way.len() > 64) {
        return Err(ApiError::bad_request("too many ways to be told"));
    }
    let owner_id = current.user.id;
    let changed = state
        .db
        .call(move |conn| {
            // Whether it was told goes with the rule: off and on starts over.
            conn.execute(
                "UPDATE machines SET offline_rule = ?1, offline_told = offline_told AND ?2
                  WHERE public_id = ?3 AND owner_id = ?4",
                params![json!(rule).to_string(), rule.enabled, machine_id, owner_id],
            )
        })
        .await?;
    if changed == 0 { Err(ApiError::NotFound) } else { Ok(StatusCode::NO_CONTENT) }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;
    use crate::audit::tests::test_state;

    fn said(what: What, text: Option<&str>) -> Said {
        let (machine_id, machine) = ("m1".to_owned(), "Build <server>".to_owned());
        Said { what, machine_id, machine, text: text.map(str::to_owned), at: 1_800_000_000 }
    }

    #[test]
    fn only_public_addresses_are_called() {
        for address in [
            "127.0.0.1", "10.1.2.3", "172.16.0.1", "192.168.1.1", "169.254.169.254", "100.64.0.1", "0.0.0.0", "224.0.0.1",
            "255.255.255.255", "192.0.0.1", "198.18.0.1", "::1", "::", "fe80::1", "fd00::1", "ff02::1",
            "::ffff:192.168.1.1", "64:ff9b::a00:1", "2002:7f00:1::", "2001:db8::1", "2001::1",
        ] {
            assert!(!is_public(address.parse().unwrap()), "{address}");
        }
        for address in ["1.1.1.1", "100.128.0.1", "172.32.0.1", "2606:4700::1111", "2001:4860::8888", "::ffff:1.1.1.1"] {
            assert!(is_public(address.parse().unwrap()), "{address}");
        }
        let (strict, open) = (Caller::new(false).unwrap(), Caller::new(true).unwrap());
        for address in [
            "https://192.168.1.1/hook", "https://[::1]/", "https://2130706433/", "https://0x7f.1/", "http://example.com/",
            "https://user:secret@example.com/", "ftp://example.com/", "example.com", "",
        ] {
            assert!(strict.check(address).is_err(), "{address}");
        }
        assert!(strict.check("https://discord.com/api/webhooks/1/abc").is_ok());
        assert!(open.check("http://192.168.1.1:8123/api/webhook/x").is_ok());
        assert!(open.check("ftp://192.168.1.1/").is_err());
    }

    /// A public-looking name that leads inside.
    #[tokio::test]
    async fn a_name_does_not_lead_inside() {
        let said = said(What::Test, None);
        let refused = Caller::new(false).unwrap().post(WayKind::Webhook, "https://localhost/", &said).await;
        assert!(refused.unwrap_err().contains(PRIVATE_REFUSED));
    }

    #[test]
    fn each_kind_gets_what_it_understands() {
        let full = said(What::Alert, Some("CPU over 90%"));
        assert_eq!(full.body(WayKind::Ntfy).1, "Build <server>: CPU over 90%");
        assert_eq!(full.body(WayKind::Slack).1, r#"{"text":"Build &lt;server&gt;: CPU over 90%"}"#);
        let discord: Value = serde_json::from_str(&full.body(WayKind::Discord).1).unwrap();
        assert_eq!(discord["allowed_mentions"], json!({ "parse": [] }));
        let hook: Value = serde_json::from_str(&full.body(WayKind::Webhook).1).unwrap();
        assert_eq!(hook, json!({
            "event": "alert", "machine": { "id": "m1", "name": "Build <server>" },
            "message": "Build <server>: CPU over 90%", "details": "CPU over 90%", "at": "2027-01-15T08:00:00Z",
        }));
        assert_eq!(said(What::Alert, None).sentence(), "Build <server> needs attention");
        assert_eq!(said(What::Over, None).sentence(), "Build <server> is back to normal");
    }

    /// Someone's own server: what each request to it was, and what it answers.
    async fn stand_in(status: &'static str) -> (String, tokio::sync::mpsc::UnboundedReceiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = format!("http://{}/hook?key=1", listener.local_addr().unwrap());
        let (heard, requests) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                let mut buffer = [0; 4096];
                // The body comes with its length; these are short.
                while !finished(&request) {
                    let read = socket.read(&mut buffer).await.unwrap();
                    request.extend_from_slice(&buffer[..read]);
                }
                heard.send(String::from_utf8(request).unwrap()).unwrap();
                let answer = format!("HTTP/1.1 {status}\r\nlocation: /elsewhere\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
                socket.write_all(answer.as_bytes()).await.unwrap();
            }
        });
        (address, requests)
    }

    fn finished(request: &[u8]) -> bool {
        let text = String::from_utf8_lossy(request).to_lowercase();
        let Some((head, body)) = text.split_once("\r\n\r\n") else { return false };
        let length = head.lines().find_map(|line| line.strip_prefix("content-length: ")?.parse::<usize>().ok());
        body.len() >= length.unwrap_or(0)
    }

    /// Owner 1 with "m1", and someone else, 2, each with a way to be told.
    async fn setting(address: &str) -> AppState {
        let (mut state, _) = test_state();
        state.settings = Arc::new(crate::settings::Settings::of(&[(PRIVATE_ALERTS, "on")]));
        let sealed = |id: &str| state.secret_key.seal(address.as_bytes(), &address_context(id));
        let (mine, theirs) = (sealed("mine"), sealed("theirs"));
        state
            .db
            .call(move |conn| {
                conn.execute_batch(
                    "INSERT INTO users (id, email, password_hash, created_at)
                     VALUES (1, 'you@example.com', 'x', 0), (2, 'other@example.com', 'x', 0);
                     INSERT INTO machines (public_id, owner_id, name, hostname, key_fingerprint, created_at, last_seen_at)
                     VALUES ('m1', 1, 'Desk', 'desk', x'01', 0, 0);",
                )?;
                for (id, user, address) in [("mine", 1, mine), ("theirs", 2, theirs)] {
                    conn.execute(
                        "INSERT INTO alert_ways (id, user_id, kind, name, address, created_at) VALUES (?1, ?2, 'ntfy', 'Phone', ?3, 0)",
                        params![id, user, address],
                    )?;
                }
                Ok(())
            })
            .await
            .unwrap();
        state
    }

    fn asked(id: &str, text: &str) -> Asked {
        Asked { id: id.into(), text: Some(text.into()) }
    }

    #[tokio::test]
    async fn a_machine_only_reaches_its_owner() {
        let (address, mut heard) = stand_in("200 OK").await;
        let state = setting(&address).await;
        let ways = vec![asked("theirs", "hello"), asked("mine", "CPU over 90%\r\nX: y"), asked("nobody", "hello")];
        on_alert(&state, "m1", auth::now(), false, ways).await;
        let request = heard.recv().await.unwrap();
        assert!(request.starts_with("POST /hook?key=1 HTTP/1.1\r\n"), "{request}");
        assert!(request.ends_with("\r\n\r\nDesk: CPU over 90%X: y"), "{request}");
        assert!(tokio::time::timeout(Duration::from_millis(200), heard.recv()).await.is_err(), "nobody else is told");
        let went = state.db.call(|conn| {
            conn.query_row("SELECT last_at > 0, last_error FROM alert_ways WHERE id = 'mine'", [], |row| {
                Ok((row.get::<_, bool>(0)?, row.get::<_, Option<String>>(1)?))
            })
        });
        assert_eq!(went.await.unwrap(), (true, None));
    }

    #[tokio::test]
    async fn a_redirect_is_not_followed_and_an_hour_has_a_limit() {
        let (address, mut heard) = stand_in("302 Found").await;
        let caller = Caller::new(true).unwrap();
        let refused = caller.post(WayKind::Webhook, &address, &said(What::Alert, None)).await;
        assert_eq!(refused, Err("it answered 302 Found".into()));
        heard.recv().await.unwrap();
        assert!(heard.try_recv().is_err());

        let teller = Teller::new(None).unwrap();
        assert!((0..PER_HOUR).all(|_| teller.may_say(1)));
        assert!(!teller.may_say(1));
        assert!(teller.may_say(2));
    }

    fn signed_in(id: i64) -> CurrentUser {
        CurrentUser {
            user: crate::db::User { id, email: "you@example.com".into(), powers: Default::default() },
            session_id: 1,
            step_up_at: None,
            account: crate::db::AccountFlags { mfa: false, email_verified: true, passkeys: false },
            mfa_required: false,
        }
    }

    /// The stand-in as the service that sends text messages.
    async fn with_texts(status: &'static str) -> (AppState, tokio::sync::mpsc::UnboundedReceiver<String>) {
        let (address, heard) = stand_in(status).await;
        let mut state = setting("http://127.0.0.1:1/").await;
        let service = address.replace("http://", "http://AC1:token@");
        let texts = Texts::new(&service, "+15550001111".into(), 100).unwrap();
        state.alerts = Arc::new(Teller::new(Some(texts)).unwrap());
        (state, heard)
    }

    async fn add_number(state: &AppState) -> Result<String, ApiError> {
        let new = NewWay { kind: WayKind::Sms, name: "Mobile".into(), address: "+33 6 12 34 56 78".into() };
        let Json(added) = add(State(state.clone()), Client::default(), SteppedUp(signed_in(1)), Json(new)).await?;
        assert_eq!(added["confirmed"], false);
        Ok(added["id"].as_str().unwrap().to_owned())
    }

    async fn type_code(state: &AppState, user_id: i64, id: &str, code: &str) -> bool {
        let code = Json(TypedCode { code: code.into() });
        confirm(State(state.clone()), signed_in(user_id), Path(id.to_owned()), code).await.is_ok()
    }

    /// The code in what was sent to the service.
    fn code_in(request: &str) -> String {
        let body = request.split_once("&Body=").unwrap().1;
        body[..6].to_owned()
    }

    fn another(code: &str) -> String {
        format!("{:06}", (code.parse::<u32>().unwrap() + 1) % 1_000_000)
    }

    #[tokio::test]
    async fn a_number_is_told_once_its_code_is_typed_in() {
        let (state, mut heard) = with_texts("201 Created").await;
        let id = add_number(&state).await.unwrap();
        let request = heard.recv().await.unwrap();
        assert!(request.to_lowercase().contains("\r\nauthorization: basic qumxonrva2vu\r\n"), "{request}");
        assert!(request.contains("\r\n\r\nTo=%2B33612345678&From=%2B15550001111&Body="), "{request}");
        let code = code_in(&request);

        // Not before: it may be anyone's.
        on_alert(&state, "m1", auth::now(), false, vec![asked(&id, "CPU over 90%")]).await;
        assert!(test(State(state.clone()), signed_in(1), Path(id.clone())).await.is_err());
        assert!(tokio::time::timeout(Duration::from_millis(200), heard.recv()).await.is_err());

        assert!(!type_code(&state, 1, &id, &another(&code)).await);
        assert!(!type_code(&state, 2, &id, &code).await, "someone else's");
        assert!(type_code(&state, 1, &id, &format!(" {code} ")).await);
        let Json(view) = list(State(state.clone()), signed_in(1)).await.unwrap();
        let way = view.ways.iter().find(|way| way.id == id).unwrap();
        assert!(view.sms && way.confirmed);
        assert_eq!(way.host.as_deref(), Some("…678"));

        on_alert(&state, "m1", auth::now(), false, vec![asked(&id, "CPU over 90%")]).await;
        assert!(heard.recv().await.unwrap().ends_with("&Body=Desk%3A+CPU+over+90%25"));
    }

    #[tokio::test]
    async fn a_code_cannot_be_guessed_or_used_late() {
        let (state, mut heard) = with_texts("201 Created").await;
        let id = add_number(&state).await.unwrap();
        let code = code_in(&heard.recv().await.unwrap());
        for _ in 0..CODE_TRIES {
            assert!(!type_code(&state, 1, &id, &another(&code)).await);
        }
        assert!(!type_code(&state, 1, &id, &code).await);

        let id = add_number(&state).await.unwrap();
        let code = code_in(&heard.recv().await.unwrap());
        state.db.call(|conn| conn.execute("UPDATE alert_ways SET code_until = 1", [])).await.unwrap();
        assert!(!type_code(&state, 1, &id, &code).await);
    }

    #[tokio::test]
    async fn a_number_that_cannot_be_reached_is_not_kept() {
        let (state, _heard) = with_texts("400 Bad Request").await;
        let Err(ApiError::Conflict(why)) = add_number(&state).await else { panic!("it was added") };
        assert!(why.contains("400"), "{why}");
        let Json(view) = list(State(state.clone()), signed_in(1)).await.unwrap();
        assert_eq!(view.ways.len(), 1, "only the one from before");
    }

    #[tokio::test]
    async fn a_machine_that_stays_away_is_told_once() {
        let (address, mut heard) = stand_in("200 OK").await;
        let state = setting(&address).await;
        let started = state.alerts.started;
        let rule = OfflineRule { enabled: true, seconds: 300, tell: vec!["mine".into()], over: true };
        state
            .db
            .call(move |conn| conn.execute("UPDATE machines SET offline_rule = ?1", [json!(rule).to_string()]))
            .await
            .unwrap();
        // It was last seen long ago, but the relay has only just started.
        look_for_offline(&state, started + 299).await.unwrap();
        assert!(heard.try_recv().is_err());
        look_for_offline(&state, started + 300).await.unwrap();
        assert!(heard.recv().await.unwrap().ends_with("Desk: offline for 5 min"));
        look_for_offline(&state, started + 900).await.unwrap();
        assert!(tokio::time::timeout(Duration::from_millis(200), heard.recv()).await.is_err());

        let (outbound, _kept) = tokio::sync::mpsc::unbounded_channel();
        state.registry.add_device("m1", 1, crate::registry::DeviceInfo::default(), outbound);
        look_for_offline(&state, started + 1000).await.unwrap();
        assert!(heard.recv().await.unwrap().ends_with("Desk: back online"));
    }

    #[test]
    fn time_away_reads_well() {
        let words: Vec<_> = [60, 300, 7200, 3 * 86_400].map(describe_seconds).into();
        assert_eq!(words, ["1 min", "5 min", "2 hours", "3 days"]);
    }
}
