//! Waiting until the domain's own name servers have the record. A provider
//! takes it at once and publishes it seconds or minutes later, and an
//! authority that looks too early counts a failed check.
//!
//! Only what that takes of DNS (RFC 1035) is here: one question over UDP,
//! and TXT and NS answers. A wrong answer costs time, nothing else: the
//! authority does its own looking.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::Path;
use std::time::Duration;

use futures_util::future::join_all;
use tokio::net::UdpSocket;
use tokio::time::Instant;
use tracing::{info, warn};

const TXT: u16 = 16;
const NS: u16 = 2;
const PORT: u16 = 53;
/// After this the authority is asked all the same: it may see what this
/// server can't.
pub const PATIENCE: Duration = Duration::from_secs(10 * 60);
/// When the name servers can't be asked from here.
const BLIND_WAIT: Duration = Duration::from_secs(2 * 60);
/// One address can be many servers, not all as quick.
const SETTLE: Duration = Duration::from_secs(10);
const ANSWER_TIMEOUT: Duration = Duration::from_secs(3);

/// Returns when it's worth asking the authority to look.
pub async fn wait_until_seen(name: &str, value: &str) {
    let servers = match resolvers(Path::new("/etc/resolv.conf")) {
        resolvers if resolvers.is_empty() => Vec::new(),
        resolvers => name_servers(&resolvers, name).await,
    };
    let from = Instant::now();
    loop {
        let answers = join_all(servers.iter().map(|addresses| ask_any(addresses, name))).await;
        let answers: Vec<Vec<String>> = answers.into_iter().flatten().collect();
        if answers.is_empty() {
            info!(name, wait = BLIND_WAIT.as_secs(), "the domain's name servers can't be asked from here, waiting instead");
            return tokio::time::sleep(BLIND_WAIT).await;
        }
        let seen = answers.iter().filter(|texts| texts.iter().any(|text| text == value)).count();
        if seen == answers.len() {
            info!(name, servers = seen, seconds = from.elapsed().as_secs(), "the DNS record is published");
            return tokio::time::sleep(SETTLE).await;
        }
        if from.elapsed() > PATIENCE {
            warn!(name, seen, servers = answers.len(), "the DNS record still isn't on every name server, going on");
            return;
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}

/// The servers this computer looks names up with.
fn resolvers(file: &Path) -> Vec<SocketAddr> {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    text.lines()
        .filter_map(|line| line.trim().strip_prefix("nameserver")?.trim().parse::<IpAddr>().ok())
        .map(|ip| (ip, PORT).into())
        .collect()
}

/// The addresses of each name server of the zone `name` is in.
async fn name_servers(resolvers: &[SocketAddr], name: &str) -> Vec<Vec<SocketAddr>> {
    let mut rest = name;
    while let Some((_, zone)) = rest.split_once('.') {
        rest = zone;
        for resolver in resolvers {
            let Ok(servers) = ask(*resolver, zone, NS).await else { continue };
            if servers.is_empty() {
                break;
            }
            return join_all(servers.iter().map(|server| async move {
                tokio::net::lookup_host((server.as_str(), PORT)).await.map(Iterator::collect).unwrap_or_default()
            }))
            .await;
        }
    }
    Vec::new()
}

/// From the first of a server's addresses that answers. None: none does.
async fn ask_any(addresses: &[SocketAddr], name: &str) -> Option<Vec<String>> {
    for address in addresses {
        // A packet may get lost.
        for _ in 0..2 {
            if let Ok(texts) = ask(*address, name, TXT).await {
                return Some(texts);
            }
        }
    }
    None
}

async fn ask(server: SocketAddr, name: &str, kind: u16) -> Result<Vec<String>, String> {
    let mut id = [0; 2];
    getrandom::fill(&mut id).map_err(|error| error.to_string())?;
    let question = question(id, name, kind).ok_or("not a name")?;
    let any: IpAddr = if server.is_ipv4() { Ipv4Addr::UNSPECIFIED.into() } else { Ipv6Addr::UNSPECIFIED.into() };
    let exchange = async {
        let socket = UdpSocket::bind((any, 0)).await?;
        socket.connect(server).await?;
        socket.send(&question).await?;
        let mut buffer = [0; 4096];
        loop {
            let length = socket.recv(&mut buffer).await?;
            if let Some(answers) = answers(&buffer[..length], id, kind) {
                return Ok::<_, std::io::Error>(answers);
            }
        }
    };
    match tokio::time::timeout(ANSWER_TIMEOUT, exchange).await {
        Ok(answers) => answers.map_err(|error| error.to_string()),
        Err(_) => Err("no answer".into()),
    }
}

fn question(id: [u8; 2], name: &str, kind: u16) -> Option<Vec<u8>> {
    // One question, to be looked up for us, and one extra: EDNS, so that
    // the answer can be longer than 512 bytes.
    let mut out = vec![id[0], id[1], 1, 0, 0, 1, 0, 0, 0, 0, 0, 1];
    for label in name.trim_end_matches('.').split('.') {
        let length = u8::try_from(label.len()).ok().filter(|length| (1..64).contains(length))?;
        out.push(length);
        out.extend(label.as_bytes());
    }
    out.push(0);
    out.extend(kind.to_be_bytes());
    out.extend([0, 1]);
    out.extend([0, 0, 41, 0x10, 0, 0, 0, 0, 0, 0, 0]);
    Some(out)
}

/// The TXT or NS answers of a reply to `id`; none for a name that isn't
/// there. None: it isn't the reply, or doesn't make sense, or the server
/// refused.
fn answers(message: &[u8], id: [u8; 2], kind: u16) -> Option<Vec<String>> {
    let number = |at: usize| Some(u16::from_be_bytes([*message.get(at)?, *message.get(at + 1)?]));
    if message.get(..2)? != id || message.get(2)? & 0x80 == 0 {
        return None;
    }
    // Fine, or no such name.
    if !matches!(message.get(3)? & 0x0f, 0 | 3) {
        return None;
    }
    let mut at = 12;
    for _ in 0..number(4)? {
        at = name_at(message, at)?.1 + 4;
    }
    let mut found = Vec::new();
    for _ in 0..number(6)? {
        at = name_at(message, at)?.1;
        let (this_kind, length) = (number(at)?, usize::from(number(at + 8)?));
        at += 10;
        let data = message.get(at..at + length)?;
        if this_kind == kind {
            found.push(if kind == TXT { text(data)? } else { name_at(message, at)?.0 });
        }
        at += length;
    }
    Some(found)
}

/// A TXT record's pieces, put together.
fn text(mut data: &[u8]) -> Option<String> {
    let mut whole = Vec::new();
    while let Some((length, rest)) = data.split_first() {
        let (piece, rest) = rest.split_at_checked(usize::from(*length))?;
        whole.extend(piece);
        data = rest;
    }
    Some(String::from_utf8_lossy(&whole).into_owned())
}

/// The name at `at`, and where what follows it starts. Its end may be
/// somewhere earlier in the message.
fn name_at(message: &[u8], mut at: usize) -> Option<(String, usize)> {
    let mut labels = Vec::new();
    let mut after = None;
    // More than a name can have: a message mustn't send us in circles.
    for _ in 0..255 {
        let length = *message.get(at)?;
        match length >> 6 {
            0 if length == 0 => return Some((labels.join("."), after.unwrap_or(at + 1))),
            0 => {
                let label = message.get(at + 1..at + 1 + usize::from(length))?;
                labels.push(String::from_utf8_lossy(label).into_owned());
                at += 1 + usize::from(length);
            }
            3 => {
                after.get_or_insert(at + 2);
                at = usize::from(u16::from_be_bytes([length & 0x3f, *message.get(at + 1)?]));
            }
            _ => return None,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: [u8; 2] = [7, 9];

    /// An answer with records of one kind, their names pointing back at the
    /// question's.
    fn reply(name: &str, kind: u16, records: &[Vec<u8>]) -> Vec<u8> {
        let mut message = question(ID, name, kind).unwrap();
        message.truncate(message.len() - 11);
        (message[2], message[3], message[7], message[11]) = (0x81, 0x80, records.len() as u8, 0);
        for record in records {
            message.extend([0xc0, 12]);
            message.extend(kind.to_be_bytes());
            message.extend([0, 1, 0, 0, 0, 60]);
            message.extend((record.len() as u16).to_be_bytes());
            message.extend(record);
        }
        message
    }

    #[test]
    fn reads_answers() {
        let pieces = b"\x03abc\x02de".to_vec();
        assert_eq!(answers(&reply("a.example.com", TXT, &[pieces, vec![1, b'x']]), ID, TXT).unwrap(), ["abcde", "x"]);
        // ns1, and then the question's own name.
        let server = b"\x03ns1\xc0\x0c".to_vec();
        let servers = reply("example.com", NS, &[server]);
        assert_eq!(answers(&servers, ID, NS).unwrap(), ["ns1.example.com"]);
        // An alias on the way isn't a text.
        assert_eq!(answers(&servers, ID, TXT).unwrap(), [""; 0]);
        // No such name is an answer; a refusal or another's reply isn't.
        let with_code = |code: u8| {
            let mut message = reply("example.com", TXT, &[]);
            message[3] = 0x80 | code;
            answers(&message, ID, TXT)
        };
        assert_eq!((with_code(3), with_code(5)), (Some(Vec::new()), None));
        assert_eq!(answers(&servers, [0, 0], NS), None);
        assert_eq!(answers(&question(ID, "example.com", TXT).unwrap(), ID, TXT), None);
    }

    /// Cut short or changed anywhere, a message never makes it panic or
    /// go round for ever.
    #[test]
    fn survives_nonsense() {
        let message = reply("example.com", NS, &[b"\x03ns1\xc0\x0c".to_vec(), b"\xc0\x0c".to_vec()]);
        for end in 0..message.len() {
            answers(&message[..end], ID, NS);
        }
        for at in 0..message.len() {
            for byte in 0..=255 {
                let mut changed = message.clone();
                changed[at] = byte;
                answers(&changed, ID, NS);
                answers(&changed, ID, TXT);
            }
        }
        assert_eq!(question(ID, "a..b", TXT), None);
        assert_eq!(question(ID, &"a".repeat(64), TXT), None);
    }

    #[tokio::test]
    async fn asks_a_server() {
        let server = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let address = server.local_addr().unwrap();
        tokio::spawn(async move {
            let mut buffer = [0; 512];
            let (length, from) = server.recv_from(&mut buffer).await.unwrap();
            assert_eq!(&buffer[2..length], &question(ID, "_acme-challenge.example.com", TXT).unwrap()[2..]);
            let mut message = reply("_acme-challenge.example.com", TXT, &[b"\x05proof".to_vec()]);
            // Someone else's first.
            message[0] = !buffer[0];
            server.send_to(&message, from).await.unwrap();
            message[..2].copy_from_slice(&buffer[..2]);
            server.send_to(&message, from).await.unwrap();
        });
        assert_eq!(ask_any(&[address], "_acme-challenge.example.com").await.unwrap(), ["proof"]);
        // Nobody there.
        let gone = UdpSocket::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap();
        assert_eq!(ask_any(&[gone], "example.com").await, None);
    }

    #[test]
    fn reads_resolv_conf() {
        let file = std::env::temp_dir().join(format!("hawk-resolv-{}", std::process::id()));
        std::fs::write(&file, "# x\nsearch lan\nnameserver 127.0.0.53\nnameserver\t2001:db8::1\noptions edns0\n").unwrap();
        let found = resolvers(&file);
        std::fs::remove_file(&file).unwrap();
        assert_eq!(found, ["127.0.0.53:53".parse().unwrap(), "[2001:db8::1]:53".parse().unwrap()]);
        assert!(resolvers(Path::new("/nowhere")).is_empty());
    }
}
