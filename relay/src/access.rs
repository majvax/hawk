//! Which networks may use this relay at all: `HAWK_DENY_NETWORKS` and
//! `HAWK_DASHBOARD_ALLOW_NETWORKS`.
//!
//! The deny list is for everyone, machines included, and wins. The allow
//! list, when there is one, shuts out everyone it doesn't name, except
//! machines: they prove who they are with a key, and a laptop that travels
//! would cut itself off. Health checks are always answered: they come from a
//! load balancer or the container itself, and say nothing.
//!
//! The address is the one [`crate::client_ip`] resolved. When a trusted proxy
//! didn't say who it was asking for, there's no address to judge, and with
//! any list set the answer is no.

use std::collections::HashMap;
use std::convert::Infallible;
use std::hash::Hash;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::Json;
use axum::extract::{ConnectInfo, FromRequestParts, Request, State};
use axum::http::request::Parts;
use axum::http::{Extensions, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde_json::json;
use tracing::warn;

use crate::api::session_origin;
use crate::audit::{AuditLog, Client, Details, Event, Kind};
use crate::client_ip::{Network, Unresolved};
use crate::metrics::METRICS;

/// An address that keeps trying is written down once in this long.
const REPORT_EVERY: Duration = Duration::from_secs(60 * 60);
/// Addresses remembered as written down. With this many inside
/// `REPORT_EVERY`, further ones are only counted: refusing someone mustn't
/// let them fill the audit log.
const MAX_REPORTED: usize = 1024;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AccessLists {
    deny: Vec<Network>,
    dashboard_allow: Vec<Network>,
}

/// Why a request is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Denied,
    NotAllowed,
    Unknown,
}

impl Refusal {
    pub fn reason(self) -> &'static str {
        match self {
            Self::Denied => "on the deny list",
            Self::NotAllowed => "not on the allow list",
            Self::Unknown => "the proxy didn't say whose request it was",
        }
    }
}

/// Whether `address` gets past these lists: None when it couldn't be told,
/// which never does. An empty `allow` allows everywhere.
pub fn judge(deny: &[Network], allow: &[Network], address: Option<IpAddr>) -> Result<(), Refusal> {
    let address = address.ok_or(Refusal::Unknown)?.to_canonical();
    let listed = |networks: &[Network]| networks.iter().any(|network| network.contains(address));
    if listed(deny) {
        return Err(Refusal::Denied);
    }
    if !allow.is_empty() && !listed(allow) {
        return Err(Refusal::NotAllowed);
    }
    Ok(())
}

/// A request's client address, for judging by: None when a trusted proxy
/// didn't say whose request it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Address(pub Option<IpAddr>);

impl Address {
    pub fn of(extensions: &Extensions) -> Self {
        let peer = extensions.get::<ConnectInfo<SocketAddr>>().map(|ConnectInfo(peer)| peer.ip().to_canonical());
        Self(peer.filter(|_| extensions.get::<Unresolved>().is_none()))
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Address {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        Ok(Self::of(&parts.extensions))
    }
}

impl AccessLists {
    pub fn parse(deny: Option<&str>, dashboard_allow: Option<&str>) -> Result<Self, String> {
        Ok(Self {
            deny: Network::parse_list(deny).map_err(|error| format!("HAWK_DENY_NETWORKS: {error}"))?,
            dashboard_allow: Network::parse_list(dashboard_allow)
                .map_err(|error| format!("HAWK_DASHBOARD_ALLOW_NETWORKS: {error}"))?,
        })
    }

    pub fn is_empty(&self) -> bool {
        self.deny.is_empty() && self.dashboard_allow.is_empty()
    }

    pub fn denied(&self) -> usize {
        self.deny.len()
    }

    pub fn allowed(&self) -> usize {
        self.dashboard_allow.len()
    }

    /// `address` is None when it couldn't be told.
    fn check(&self, address: Option<IpAddr>, path: &str) -> Result<(), Refusal> {
        if self.is_empty() || matches!(path, "/healthz" | "/readyz") {
            return Ok(());
        }
        // Metrics have a token of their own, and are no dashboard.
        let dashboard = !matches!(path, "/v1/ws" | "/metrics");
        judge(&self.deny, if dashboard { &self.dashboard_allow } else { &[] }, address)
    }
}

/// Who has been refused lately, so each is written down only now and then.
pub struct Refused<K>(Mutex<HashMap<K, Instant>>);

impl<K> Default for Refused<K> {
    fn default() -> Self {
        Self(Mutex::default())
    }
}

impl<K: Eq + Hash> Refused<K> {
    /// Whether this refusal is to be written down.
    pub fn first(&self, who: K) -> bool {
        self.first_at(who, Instant::now())
    }

    fn first_at(&self, who: K, now: Instant) -> bool {
        let mut reported = self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let recent = |at: &Instant| now.duration_since(*at) < REPORT_EVERY;
        if reported.get(&who).is_some_and(recent) {
            return false;
        }
        if reported.len() >= MAX_REPORTED {
            reported.retain(|_, at| recent(at));
            if reported.len() >= MAX_REPORTED {
                return false;
            }
        }
        reported.insert(who, now);
        true
    }
}

/// The lists, and what enforcing them needs.
pub struct Gate {
    lists: AccessLists,
    audit: Arc<AuditLog>,
    reported: Refused<IpAddr>,
}

impl Gate {
    pub fn new(lists: AccessLists, audit: Arc<AuditLog>) -> Self {
        Self { lists, audit, reported: Refused::default() }
    }
}

/// Middleware: refuses whoever the lists keep out, before any handler runs.
pub async fn enforce(State(gate): State<Arc<Gate>>, request: Request, next: Next) -> Response {
    let peer = request.extensions().get::<ConnectInfo<SocketAddr>>().map(|ConnectInfo(peer)| *peer);
    let Address(address) = Address::of(request.extensions());
    let Err(refusal) = gate.lists.check(address, request.uri().path()) else {
        return next.run(request).await;
    };
    METRICS.address_refused();
    if let Some(peer) = peer
        && gate.reported.first(peer.ip())
    {
        warn!(address = %peer.ip(), reason = refusal.reason(), "refused by the address lists");
        let client = Client::from(&session_origin(peer, request.headers()));
        gate.audit.record(Event::new(Kind::AddressRefused).client(&client).details(Details::reason(refusal.reason())));
    }
    // Their own address is no secret to them, and it's what whoever runs the
    // relay needs to let them in.
    let message = match address {
        Some(address) => format!("your address, {address}, isn't allowed to use this server"),
        None => "this server couldn't tell your address, so it can't let you in".to_owned(),
    };
    if request.uri().path().starts_with("/api/") {
        (StatusCode::FORBIDDEN, Json(json!({ "error": message }))).into_response()
    } else {
        (StatusCode::FORBIDDEN, message).into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::routing::get;
    use axum::{Router, middleware};

    use crate::client_ip::{self, TrustedProxies};

    fn lists(deny: &str, allow: &str) -> AccessLists {
        AccessLists::parse(Some(deny), Some(allow)).unwrap()
    }

    fn check(lists: &AccessLists, address: &str, path: &str) -> Result<(), Refusal> {
        lists.check(Some(address.parse().unwrap()), path)
    }

    #[test]
    fn no_lists_let_everyone_in() {
        let none = AccessLists::parse(None, Some(" ")).unwrap();
        assert!(none.is_empty());
        assert_eq!(none.check(None, "/"), Ok(()));
        assert_eq!(check(&none, "203.0.113.9", "/api/login"), Ok(()));
    }

    #[test]
    fn the_deny_list_is_for_everyone_and_wins() {
        let both = lists("203.0.113.0/24, 2001:db8::/32", "203.0.113.9, 192.0.2.1");
        for path in ["/", "/api/login", "/v1/dashboard", "/v1/ws", "/metrics"] {
            assert_eq!(check(&both, "203.0.113.9", path), Err(Refusal::Denied), "{path}");
            assert_eq!(check(&both, "2001:db8::7", path), Err(Refusal::Denied), "{path}");
            assert_eq!(check(&both, "192.0.2.1", path), Ok(()), "{path}");
        }
        assert_eq!(check(&both, "::ffff:203.0.113.9", "/v1/ws"), Err(Refusal::Denied));
        let deny = lists("203.0.113.0/24", "");
        assert_eq!(check(&deny, "198.51.100.1", "/"), Ok(()));
    }

    #[test]
    fn the_allow_list_shuts_out_everyone_else_but_machines() {
        let allow = lists("", "192.0.2.0/24");
        // What isn't exactly the machines' path is the dashboard's.
        for path in ["/", "/api/login", "/v1/dashboard", "/v1/ws/", "/v1/ws/x", "//v1/ws"] {
            assert_eq!(check(&allow, "203.0.113.9", path), Err(Refusal::NotAllowed), "{path}");
            assert_eq!(check(&allow, "192.0.2.200", path), Ok(()), "{path}");
        }
        assert_eq!(check(&allow, "203.0.113.9", "/v1/ws"), Ok(()));
        // An IPv4-only list says nothing for IPv6.
        assert_eq!(check(&allow, "2001:db8::7", "/"), Err(Refusal::NotAllowed));
    }

    #[test]
    fn an_unknown_address_is_refused_but_not_to_health_checks() {
        for lists in [lists("203.0.113.0/24", ""), lists("", "0.0.0.0/0, ::/0")] {
            assert_eq!(lists.check(None, "/v1/ws"), Err(Refusal::Unknown));
            assert_eq!(lists.check(None, "/healthz"), Ok(()));
            assert_eq!(lists.check(None, "/readyz"), Ok(()));
        }
    }

    #[test]
    fn a_bad_list_names_its_setting() {
        assert!(AccessLists::parse(Some("home"), None).unwrap_err().starts_with("HAWK_DENY_NETWORKS: "));
        assert!(AccessLists::parse(None, Some("10.0.0.1/8")).unwrap_err().starts_with("HAWK_DASHBOARD_ALLOW_NETWORKS: "));
    }

    #[test]
    fn refusals_are_written_down_once_an_hour_and_never_too_many() {
        let refused = Refused::default();
        let start = Instant::now();
        let address = |n: usize| IpAddr::from((n as u32).to_be_bytes());
        assert!(refused.first_at(address(0), start));
        assert!(!refused.first_at(address(0), start + REPORT_EVERY / 2));
        assert!(refused.first_at(address(0), start + REPORT_EVERY));
        for n in 1..MAX_REPORTED {
            assert!(refused.first_at(address(n), start + REPORT_EVERY), "{n}");
        }
        assert!(!refused.first_at(address(MAX_REPORTED), start + REPORT_EVERY));
        assert!(refused.first_at(address(MAX_REPORTED), start + REPORT_EVERY * 2));
    }

    /// Both middlewares, in main's order: the address judged is the client's.
    #[tokio::test]
    async fn requests_are_judged_by_the_clients_address() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let (audit, mut events) = AuditLog::new(16);
        let gate = Arc::new(Gate::new(lists("", "203.0.113.9, 127.0.0.1"), Arc::new(audit)));
        let proxies = Arc::new(TrustedProxies::parse(Some("127.0.0.1"), None).unwrap());
        let app = Router::new()
            .route("/api/version", get(|| async { Body::from("in") }))
            .layer(middleware::from_fn_with_state(gate, enforce))
            .layer(middleware::from_fn_with_state(proxies, client_ip::resolve))
            .into_make_service_with_connect_info::<SocketAddr>();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        for (header, status, body) in [
            ("X-Forwarded-For: 203.0.113.9\r\n", "200", "in"),
            ("X-Forwarded-For: 203.0.113.9, 198.51.100.1\r\n", "403", "198.51.100.1, isn't allowed"),
            ("X-Forwarded-For: 198.51.100.1\r\n", "403", "198.51.100.1, isn't allowed"),
            // The proxy is on the list itself, but it's asking for someone.
            ("", "403", "couldn't tell your address"),
        ] {
            let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
            let request = format!("GET /api/version HTTP/1.1\r\nHost: x\r\n{header}Connection: close\r\n\r\n");
            stream.write_all(request.as_bytes()).await.unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).await.unwrap();
            assert!(response.starts_with(&format!("HTTP/1.1 {status}")), "{header:?}: {response}");
            assert!(response.contains(body), "{header:?}: {response}");
        }
        // One event for the address refused twice, one for the unknown.
        let refused = events.try_recv().unwrap();
        assert_eq!((refused.kind, refused.client.ip.as_deref()), (Kind::AddressRefused, Some("198.51.100.1")));
        assert_eq!(refused.details.reason.as_deref(), Some("not on the allow list"));
        assert_eq!(events.try_recv().unwrap().client.ip.as_deref(), Some("127.0.0.1"));
        assert!(events.try_recv().is_err());
    }
}
