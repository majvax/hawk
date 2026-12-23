//! Which address a request really came from, when the relay is behind a
//! reverse proxy.
//!
//! The TCP peer is the only address nobody can make up, and it's what counts
//! unless it's a proxy named in `HAWK_TRUSTED_PROXIES`. Then the proxy's word
//! is taken for who it was talking to: `X-Forwarded-For`, which each proxy
//! appends its own peer to, is read from the right, one entry per proxy, up
//! to `HAWK_PROXY_HOPS` of them. Further left is whatever the client sent.
//!
//! [`resolve`] runs before every handler and puts the answer in
//! `ConnectInfo`, so sign-in limits, sessions and the audit log all get the
//! same address, and none of them can forget to ask for it.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use axum::extract::{ConnectInfo, Request, State};
use axum::http::HeaderMap;
use axum::middleware::Next;
use axum::response::Response;
use tracing::warn;

const FORWARDED_FOR: &str = "x-forwarded-for";
const MAX_HOPS: usize = 16;

/// A network in CIDR notation, or a single address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Network {
    base: IpAddr,
    prefix: u8,
}

impl Network {
    /// Strict: a typo here changes who is believed, so anything odd is an
    /// error rather than a guess.
    pub fn parse(text: &str) -> Result<Self, String> {
        let (address, prefix) = match text.split_once('/') {
            Some((address, prefix)) => (address, Some(prefix)),
            None => (text, None),
        };
        let base: IpAddr = address.parse().map_err(|_| format!("{text:?} isn't an IP address or a CIDR network"))?;
        if base.to_canonical() != base {
            return Err(format!("{text:?}: write IPv4 networks as IPv4"));
        }
        let bits = if base.is_ipv4() { 32 } else { 128 };
        let prefix = match prefix {
            None => bits,
            Some(prefix) => prefix
                .parse()
                .ok()
                .filter(|prefix| *prefix <= bits)
                .ok_or_else(|| format!("{text:?}: the prefix has to be 0 to {bits}"))?,
        };
        let first = mask(base, prefix);
        if first != base {
            return Err(format!("{text:?} has bits set past its prefix: did you mean {first}/{prefix}?"));
        }
        Ok(Self { base, prefix })
    }

    /// The network an address is likely to move within: its /24, or for
    /// IPv6 its /48.
    pub fn around(address: IpAddr) -> Self {
        let address = address.to_canonical();
        let prefix = if address.is_ipv4() { 24 } else { 48 };
        Self { base: mask(address, prefix), prefix }
    }

    /// Comma separated, as the settings have them; empty when unset.
    pub fn parse_list(text: Option<&str>) -> Result<Vec<Self>, String> {
        text.unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
            .map(Self::parse)
            .collect()
    }

    /// `address` has to be canonical (IPv4, not IPv4-mapped IPv6).
    pub fn contains(&self, address: IpAddr) -> bool {
        address.is_ipv4() == self.base.is_ipv4() && mask(address, self.prefix) == self.base
    }
}

/// As [`Network::parse`] reads it: a single address without its prefix.
impl std::fmt::Display for Network {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let whole = if self.base.is_ipv4() { 32 } else { 128 };
        if self.prefix == whole { write!(f, "{}", self.base) } else { write!(f, "{}/{}", self.base, self.prefix) }
    }
}

/// The address with every bit past the prefix cleared.
fn mask(address: IpAddr, prefix: u8) -> IpAddr {
    let prefix = u32::from(prefix);
    match address {
        IpAddr::V4(v4) => IpAddr::V4((v4.to_bits() & u32::MAX.checked_shl(32 - prefix).unwrap_or(0)).into()),
        IpAddr::V6(v6) => IpAddr::V6((v6.to_bits() & u128::MAX.checked_shl(128 - prefix).unwrap_or(0)).into()),
    }
}

/// `HAWK_TRUSTED_PROXIES` and `HAWK_PROXY_HOPS`. With no proxies, the
/// forwarded header is never read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrustedProxies {
    networks: Vec<Network>,
    hops: usize,
}

impl TrustedProxies {
    pub fn parse(proxies: Option<&str>, hops: Option<&str>) -> Result<Self, String> {
        let networks = Network::parse_list(proxies).map_err(|error| format!("HAWK_TRUSTED_PROXIES: {error}"))?;
        if networks.iter().any(|network| network.prefix == 0) {
            return Err("HAWK_TRUSTED_PROXIES: a /0 network would let anyone choose their own address: name the proxy's".into());
        }
        let hops = match hops.map(str::trim).filter(|hops| !hops.is_empty()) {
            None => 1,
            Some(_) if networks.is_empty() => {
                return Err("HAWK_PROXY_HOPS needs HAWK_TRUSTED_PROXIES: without it no proxy is believed".into());
            }
            Some(hops) => hops
                .parse()
                .ok()
                .filter(|hops| (1..=MAX_HOPS).contains(hops))
                .ok_or_else(|| format!("HAWK_PROXY_HOPS has to be 1 to {MAX_HOPS}, not {hops:?}"))?,
        };
        Ok(Self { networks, hops })
    }

    pub fn is_empty(&self) -> bool {
        self.networks.is_empty()
    }

    pub fn len(&self) -> usize {
        self.networks.len()
    }

    pub fn hops(&self) -> usize {
        self.hops
    }

    fn trusts(&self, address: IpAddr) -> bool {
        self.networks.iter().any(|network| network.contains(address))
    }

    /// Follows the header back from the peer for as long as the address
    /// reached is a trusted proxy, at most `hops` times. Stopping at the
    /// first that isn't matters with several proxies: someone who gets to an
    /// inner one directly would otherwise have an entry they wrote believed.
    ///
    /// When the header runs out or makes no sense, the answer is the last
    /// address reached: a proxy's, so never one the client picked. The second
    /// half is false then: it isn't who's really asking.
    fn client(&self, peer: IpAddr, headers: &HeaderMap) -> (IpAddr, bool) {
        let mut address = peer.to_canonical();
        if !self.trusts(address) {
            return (address, true);
        }
        // Several header lines mean the same as one, joined in order.
        let mut entries = headers
            .get_all(FORWARDED_FOR)
            .iter()
            .rev()
            .flat_map(|line| line.to_str().unwrap_or("not text").rsplit(','));
        for _ in 0..self.hops {
            if !self.trusts(address) {
                break;
            }
            let Some(next) = entries.next().and_then(parse_entry) else { return (address, false) };
            address = next;
        }
        (address, true)
    }
}

/// One entry of the header: an address, which some proxies add a port to.
fn parse_entry(entry: &str) -> Option<IpAddr> {
    let entry = entry.trim();
    let address = entry
        .parse::<IpAddr>()
        .or_else(|_| entry.parse::<SocketAddr>().map(|address| address.ip()))
        .ok()
        .or_else(|| entry.strip_prefix('[')?.strip_suffix(']')?.parse().ok())?;
    Some(address.to_canonical())
}

/// Whether the missing header has been reported: once is enough.
static WARNED: AtomicBool = AtomicBool::new(false);

/// On a request whose client a trusted proxy didn't name: the address in
/// `ConnectInfo` is a proxy's (see crate::access, which won't judge by it).
#[derive(Debug, Clone, Copy)]
pub struct Unresolved;

/// Middleware: replaces the connection's address with the client's. The port
/// is kept only when they're the same; a forwarded address has none, so 0.
pub async fn resolve(State(proxies): State<Arc<TrustedProxies>>, mut request: Request, next: Next) -> Response {
    if let Some(ConnectInfo(peer)) = request.extensions().get::<ConnectInfo<SocketAddr>>().copied() {
        let peer_ip = peer.ip().to_canonical();
        let (client, known) = proxies.client(peer_ip, request.headers());
        if !known {
            request.extensions_mut().insert(Unresolved);
        }
        // Health checks come from the proxy itself, on nobody's behalf.
        let health = matches!(request.uri().path(), "/healthz" | "/readyz");
        if !health
            && proxies.trusts(peer_ip)
            && !request.headers().contains_key(FORWARDED_FOR)
            && !WARNED.swap(true, Ordering::Relaxed)
        {
            warn!(proxy = %peer_ip, "a trusted proxy sent no X-Forwarded-For: its clients all count as one address");
        }
        let port = if client == peer_ip { peer.port() } else { 0 };
        request.extensions_mut().insert(ConnectInfo(SocketAddr::new(client, port)));
    }
    next.run(request).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    /// The client's address, for a peer and the header lines it sent.
    fn client(proxies: &str, hops: &str, peer: &str, lines: &[&str]) -> String {
        let mut headers = HeaderMap::new();
        for line in lines {
            headers.append(FORWARDED_FOR, HeaderValue::from_bytes(line.as_bytes()).unwrap());
        }
        TrustedProxies::parse(Some(proxies), Some(hops)).unwrap().client(ip(peer), &headers).0.to_string()
    }

    #[test]
    fn networks_parse_and_match() {
        let home = Network::parse("192.168.0.0/16").unwrap();
        assert!(home.contains(ip("192.168.255.1")));
        assert!(!home.contains(ip("192.169.0.1")));
        assert!(!home.contains(ip("::1")));
        let one = Network::parse("10.0.0.1").unwrap();
        assert!(one.contains(ip("10.0.0.1")));
        assert!(!one.contains(ip("10.0.0.2")));
        let odd = Network::parse("10.0.0.128/25").unwrap();
        assert!(odd.contains(ip("10.0.0.200")));
        assert!(!odd.contains(ip("10.0.0.127")));
        let six = Network::parse("2001:db8::/32").unwrap();
        assert!(six.contains(ip("2001:db8:ffff::1")));
        assert!(!six.contains(ip("2001:db9::1")));
        assert!(Network::parse("0.0.0.0/0").unwrap().contains(ip("203.0.113.9")));
        assert!(Network::parse("::/0").unwrap().contains(ip("2001:db8::1")));

        for text in ["10.0.0.0/8", "10.0.0.1", "2001:db8::/32", "::1", "0.0.0.0/0"] {
            assert_eq!(Network::parse(text).unwrap().to_string(), text);
        }

        for bad in ["", "proxy", "10.0.0.0/33", "::/129", "10.0.0.0/", "10.0.0.0/-1", "10.0.0/8", "::ffff:10.0.0.0/104"] {
            assert!(Network::parse(bad).is_err(), "{bad}");
        }
        assert!(Network::parse("10.0.0.5/8").unwrap_err().contains("did you mean 10.0.0.0/8"));
    }

    #[test]
    fn the_settings_parse() {
        let none = TrustedProxies::parse(None, None).unwrap();
        assert!(none.is_empty());
        assert!(TrustedProxies::parse(Some(" "), Some("")).unwrap().is_empty());
        let two = TrustedProxies::parse(Some("127.0.0.1, 10.0.0.0/8,"), None).unwrap();
        assert_eq!((two.len(), two.hops()), (2, 1));
        for (proxies, hops) in [
            (None, Some("1")),
            (Some("127.0.0.1"), Some("0")),
            (Some("127.0.0.1"), Some("17")),
            (Some("127.0.0.1"), Some("two")),
            (Some("nginx"), None),
            (Some("0.0.0.0/0"), None),
            (Some("::/0"), None),
        ] {
            assert!(TrustedProxies::parse(proxies, hops).is_err(), "{proxies:?} {hops:?}");
        }
    }

    #[test]
    fn the_header_is_ignored_unless_a_trusted_proxy_sent_it() {
        assert_eq!(client("10.0.0.1", "1", "203.0.113.9", &["198.51.100.1"]), "203.0.113.9");
        let mut headers = HeaderMap::new();
        headers.insert(FORWARDED_FOR, HeaderValue::from_static("198.51.100.1"));
        let nobody = TrustedProxies::parse(None, None).unwrap();
        assert_eq!(nobody.client(ip("127.0.0.1"), &headers), (ip("127.0.0.1"), true));
    }

    #[test]
    fn one_proxy() {
        assert_eq!(client("10.0.0.1", "1", "10.0.0.1", &["203.0.113.9"]), "203.0.113.9");
        // What the client sent stays to the left, and isn't believed: not
        // even when it names the proxy, or comes on a line of its own.
        assert_eq!(client("10.0.0.1", "1", "10.0.0.1", &["1.2.3.4, 203.0.113.9"]), "203.0.113.9");
        assert_eq!(client("10.0.0.1", "1", "10.0.0.1", &["1.2.3.4", "203.0.113.9"]), "203.0.113.9");
        assert_eq!(client("10.0.0.0/8", "1", "10.0.0.1", &["1.2.3.4, 10.0.0.7"]), "10.0.0.7");
        // A listener on [::] sees IPv4 peers as IPv4-mapped.
        assert_eq!(client("10.0.0.1", "1", "::ffff:10.0.0.1", &["::ffff:203.0.113.9"]), "203.0.113.9");
    }

    #[test]
    fn two_proxies() {
        let trusted = "10.0.0.1, 192.0.2.0/24";
        assert_eq!(client(trusted, "2", "10.0.0.1", &["1.2.3.4, 203.0.113.9, 192.0.2.5"]), "203.0.113.9");
        assert_eq!(client(trusted, "2", "10.0.0.1", &["1.2.3.4, 203.0.113.9", "192.0.2.5"]), "203.0.113.9");
        // Straight to the inner proxy, past the outer one, with a made-up
        // entry: the address the inner proxy saw is the one that counts.
        assert_eq!(client(trusted, "2", "10.0.0.1", &["1.2.3.4, 203.0.113.9"]), "203.0.113.9");
    }

    #[test]
    fn a_header_that_makes_no_sense_leaves_the_proxys_address() {
        for lines in [&[][..], &[""], &["unknown"], &["203.0.113.9, _hidden"], &["203.0.113.9,"], &["203.0.113.9, \u{e9}"]] {
            assert_eq!(client("10.0.0.1", "1", "10.0.0.1", lines), "10.0.0.1", "{lines:?}");
        }
        // Fewer entries than hops: as far as it goes.
        assert_eq!(client("10.0.0.0/8", "2", "10.0.0.1", &["10.0.0.2"]), "10.0.0.2");

        let known = |hops: &str, line: &'static str| {
            let mut headers = HeaderMap::new();
            headers.insert(FORWARDED_FOR, HeaderValue::from_static(line));
            TrustedProxies::parse(Some("10.0.0.0/8"), Some(hops)).unwrap().client(ip("10.0.0.1"), &headers).1
        };
        assert!(known("1", "10.0.0.2"));
        assert!(known("2", "203.0.113.9"));
        assert!(!known("2", "10.0.0.2"));
        assert!(!known("1", "unknown"));
    }

    #[test]
    fn entries_with_ports() {
        assert_eq!(parse_entry(" 203.0.113.9:4711 "), Some(ip("203.0.113.9")));
        assert_eq!(parse_entry("[2001:db8::1]:4711"), Some(ip("2001:db8::1")));
        assert_eq!(parse_entry("[2001:db8::1]"), Some(ip("2001:db8::1")));
        assert_eq!(parse_entry("2001:db8::1"), Some(ip("2001:db8::1")));
        assert_eq!(parse_entry("203.0.113.9:port"), None);
    }

    /// Over a real server, the way main serves the router: handlers see the
    /// client, through ConnectInfo and the audit log's extractor alike.
    #[tokio::test]
    async fn handlers_get_the_clients_address() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        async fn whoami(ConnectInfo(peer): ConnectInfo<SocketAddr>, client: crate::audit::Client) -> String {
            format!("{}|{}", peer.ip(), client.ip.unwrap_or_default())
        }
        for (trusted, seen) in [(Some("127.0.0.1"), "203.0.113.9"), (None, "127.0.0.1")] {
            let proxies = Arc::new(TrustedProxies::parse(trusted, None).unwrap());
            let app = axum::Router::new()
                .route("/whoami", axum::routing::get(whoami))
                .layer(axum::middleware::from_fn_with_state(proxies, resolve))
                .into_make_service_with_connect_info::<SocketAddr>();
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

            let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
            stream
                .write_all(
                    b"GET /whoami HTTP/1.1\r\nHost: x\r\nX-Forwarded-For: 1.2.3.4, 203.0.113.9\r\n\
                      Connection: close\r\n\r\n",
                )
                .await
                .unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).await.unwrap();
            assert!(response.ends_with(&format!("\r\n\r\n{seen}|{seen}")), "{response}");
        }
    }
}
