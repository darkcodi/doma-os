//! The name server of a room. It asks before a name goes out, because the name itself can carry something out.
//!
//! What the app has sent never goes on as it is. Only the name and the kind of the question are read, and a new question is made of
//! them. Names of anything but letters, digits, `-` and `_` don't exist.

use crate::Net;
use crate::packet::{be16, be32};
use crate::places::{Place, name_at_home, place, reversed};
use crate::right::May;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV6};
use std::rc::Rc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket, UnixStream};
use tokio::time::timeout;

const A: u16 = 1;
const CNAME: u16 = 5;
const AAAA: u16 = 28;
const SRV: u16 = 33;
const OPT: u16 = 41;
const SVCB: u16 = 64;
const HTTPS: u16 = 65;

const MALFORMED: u8 = 1;
const FAILED: u8 = 2;
const NO_SUCH_NAME: u8 = 3;
const NOT_DONE_HERE: u8 = 4;

/// How long a name server has for one try. Each gets two.
const PATIENCE: Duration = Duration::from_secs(4);

/// What Firefox looks for before it uses encrypted DNS. If it doesn't exist, Firefox uses the name server of the system.
const FIREFOX: &str = "use-application-dns.net";

struct Question<'a> {
    /// As the app has written it, for the answer.
    bytes: &'a [u8],
    /// In lower case, without a dot at the end. `None`: it is one that nobody can have.
    name: Option<Rc<str>>,
    class: u16,
    kind: u16,
    /// The largest answer over UDP that the app takes, if it says so.
    largest: Option<u16>,
}

/// Answers one question. `None`: it isn't even a question.
pub async fn answer(net: &Net, query: &[u8], over_udp: bool) -> Option<Vec<u8>> {
    // An answer isn't a question.
    if query.len() < 12 || query[2] & 0x80 != 0 {
        return None;
    }
    let question = match read(query) {
        Ok(question) => question,
        Err(code) => return Some(reply(query, &[], code, &[])),
    };
    let mut answer = match find(net, query, &question, over_udp).await {
        Ok(answer) => answer,
        Err(code) => reply(query, question.bytes, code, &[]),
    };
    answer[..2].copy_from_slice(&query[..2]);
    let largest = usize::from(question.largest.unwrap_or(512).max(512));
    if over_udp && answer.len() > largest {
        // It is too long. The app asks again over TCP.
        let mut short = reply(query, question.bytes, 0, &[]);
        short[2] |= 2;
        return Some(short);
    }
    Some(answer)
}

fn read(query: &[u8]) -> Result<Question<'_>, u8> {
    // Only ordinary questions, and one at a time.
    if query[2] & 0x78 != 0 {
        return Err(NOT_DONE_HERE);
    }
    if be16(query, 4) != Some(1) {
        return Err(MALFORMED);
    }
    let (name, after) = plain_name(query, 12).ok_or(MALFORMED)?;
    let kind = be16(query, after).ok_or(MALFORMED)?;
    let class = be16(query, after + 2).ok_or(MALFORMED)?;
    let end = after + 4;
    // A record without a name, of the kind `OPT`.
    let is_opt = query.get(end) == Some(&0) && be16(query, end + 1) == Some(OPT);
    Ok(Question {
        bytes: &query[12..end],
        name: name.map(Rc::from),
        class,
        kind,
        largest: be16(query, end + 3).filter(|_| is_opt),
    })
}

/// A name without references to other places. The inner `None`: it is one that nobody can have.
fn plain_name(bytes: &[u8], mut at: usize) -> Option<(Option<String>, usize)> {
    let start = at;
    let mut name = Some(String::new());
    loop {
        let length = usize::from(*bytes.get(at)?);
        at += 1;
        if length == 0 {
            break;
        }
        if length > 63 || at + length - start > 254 {
            return None;
        }
        let label = bytes.get(at..at + length)?;
        at += length;
        let is_plain = |b: &u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_');
        name = name.filter(|_| label.iter().all(is_plain));
        if let Some(name) = &mut name {
            if !name.is_empty() {
                name.push('.');
            }
            name.extend(label.iter().map(|b| char::from(b.to_ascii_lowercase())));
        }
    }
    Some((name.filter(|n| !n.is_empty()), at))
}

/// An answer of our own.
fn reply(query: &[u8], question: &[u8], code: u8, addresses: &[IpAddr]) -> Vec<u8> {
    let count = [0, u8::from(!question.is_empty())];
    let mut out = vec![query[0], query[1], 0x80 | (query[2] & 1), 0x80 | code];
    out.extend(count);
    out.extend((addresses.len() as u16).to_be_bytes());
    out.extend([0; 4]);
    out.extend(question);
    for ip in addresses {
        // The name of the question, the internet, and 10 seconds.
        let (kind, octets) = match ip {
            IpAddr::V4(ip) => (A, ip.octets().to_vec()),
            IpAddr::V6(ip) => (AAAA, ip.octets().to_vec()),
        };
        out.extend([0xc0, 12]);
        out.extend(kind.to_be_bytes());
        out.extend([0, 1, 0, 0, 0, 10]);
        out.extend((octets.len() as u16).to_be_bytes());
        out.extend(octets);
    }
    out
}

async fn find(
    net: &Net,
    query: &[u8],
    question: &Question<'_>,
    over_udp: bool,
) -> Result<Vec<u8>, u8> {
    // Whole zones, and other networks than the internet. With mDNS, the highest bit asks for an answer to the app alone.
    if question.class & 0x7fff != 1 || matches!(question.kind, 0 | 251 | 252) {
        return Err(NOT_DONE_HERE);
    }
    let name = question.name.as_ref().ok_or(NO_SUCH_NAME)?;
    let ours = |numbers: Vec<IpAddr>| {
        let fits = |ip: &IpAddr| {
            (question.kind == A && ip.is_ipv4()) || (question.kind == AAAA && ip.is_ipv6())
        };
        let numbers: Vec<IpAddr> = numbers.into_iter().filter(fits).take(20).collect();
        Ok(reply(query, question.bytes, 0, &numbers))
    };
    // The room itself, and never this computer.
    if **name == *"localhost" || name.ends_with(".localhost") {
        return ours(vec![Ipv4Addr::LOCALHOST.into(), Ipv6Addr::LOCALHOST.into()]);
    }
    // Both ask for a way to encrypted DNS.
    if **name == *FIREFOX || name.ends_with("resolver.arpa") {
        return Err(NO_SUCH_NAME);
    }
    let settings = Settings::read(net);
    if name.ends_with(".arpa") && !name.ends_with(".home.arpa") {
        // Who has this number? That is as good as asking for the number.
        let ip = reversed(name).ok_or(NO_SUCH_NAME)?;
        return match net.right.reach(ip, None).await {
            May::Yes(_) => settings.ask(question, over_udp).await,
            _ => Err(NO_SUCH_NAME),
        };
    }
    let at_home = name_at_home(name, &settings.endings);
    match net.right.look_up(name, at_home).await {
        Some(true) => {}
        Some(false) => return Err(NO_SUCH_NAME),
        None => return Err(FAILED),
    }
    // Names that no name server knows for sure. The computer itself finds them in more ways than one.
    if at_home && (!name.contains('.') || name.ends_with(".local")) {
        if !matches!(question.kind, A | AAAA) {
            return ours(Vec::new());
        }
        let numbers = by_computer(net, name).await;
        if numbers.is_empty() {
            return Err(NO_SUCH_NAME);
        }
        let mut names = net.right.names.borrow_mut();
        numbers.iter().for_each(|ip| names.number(name, *ip));
        return ours(numbers);
    }
    let answer = settings.ask(question, over_udp).await?;
    remember(net, name, &answer).ok_or(FAILED)?;
    Ok(answer)
}

/// Asks this computer as any program does: it knows `/etc/hosts`, `.local` and the names in its own network.
async fn by_computer(net: &Net, name: &str) -> Vec<IpAddr> {
    if let Some(find) = &net.options.names_of_this_computer {
        return find(name);
    }
    let found = tokio::net::lookup_host((name, 0)).await;
    found.map_or_else(|_| Vec::new(), |all| all.map(|a| a.ip()).collect())
}

/// Notes which numbers and other names an answer gives for a name. `None`: it can't be read, and so the app doesn't get it.
fn remember(net: &Net, name: &Rc<str>, answer: &[u8]) -> Option<()> {
    let mut names = net.right.names.borrow_mut();
    // Those of an alias belong to the name that led to it, too.
    let mut all = names.before(name).to_vec();
    all.push(name.clone());
    let mut number = |ip: IpAddr| all.iter().for_each(|name| names.number(name, ip));
    let mut others = Vec::new();
    let mut at = skip_name(answer, 12)? + 4;
    let count = be16(answer, 6)?;
    // What stands behind the answers is for the same name: the numbers of a server that an `SRV` names.
    let more = be16(answer, 8)?.saturating_add(be16(answer, 10)?);
    for _ in 0..u32::from(count) + u32::from(more) {
        let start = skip_name(answer, at)?;
        let kind = be16(answer, start)?;
        let data = start + 10;
        at = data + usize::from(be16(answer, start + 8)?);
        let bytes = answer.get(data..at)?;
        match kind {
            A => number(IpAddr::from(*bytes.first_chunk::<4>()?)),
            AAAA => number(IpAddr::from(*bytes.first_chunk::<16>()?)),
            CNAME => others.extend(any_name(answer, data)),
            SRV => others.extend(any_name(answer, data + 6)),
            SVCB | HTTPS => {
                others.extend(any_name(answer, data + 2));
                let mut hints = answer.get(skip_name(answer, data + 2)?..at)?;
                while let Some(&[a, b, c, d]) = hints.first_chunk() {
                    let length = usize::from(u16::from_be_bytes([c, d]));
                    let value = hints.get(4..4 + length)?;
                    match u16::from_be_bytes([a, b]) {
                        4 => (value.as_chunks::<4>().0.iter()).for_each(|ip| number((*ip).into())),
                        6 => (value.as_chunks::<16>().0.iter()).for_each(|ip| number((*ip).into())),
                        _ => {}
                    }
                    hints = &hints[4 + length..];
                }
            }
            _ => {}
        }
    }
    for other in others.into_iter().take(16) {
        names.leads_to(name, &other);
    }
    Some(())
}

/// The place behind a name, which may end with a reference.
fn skip_name(bytes: &[u8], mut at: usize) -> Option<usize> {
    loop {
        match *bytes.get(at)? {
            0 => return Some(at + 1),
            length @ 1..=63 => at += usize::from(length) + 1,
            192.. => return Some(at + 2),
            _ => return None,
        }
    }
}

/// A name with references. `None` also for the empty one, which means "the same".
fn any_name(bytes: &[u8], mut at: usize) -> Option<String> {
    let mut whole = Vec::new();
    // Each reference has to lead further to the front, so this ends.
    let mut limit = at;
    loop {
        match usize::from(*bytes.get(at)?) {
            0 => break,
            length @ 1..=63 => {
                whole.extend(bytes.get(at..=at + length)?);
                at += length + 1;
            }
            192.. => {
                at = usize::from(be16(bytes, at)? & 0x3fff);
                if at >= limit {
                    return None;
                }
                limit = at;
            }
            _ => return None,
        }
        if whole.len() > 254 {
            return None;
        }
    }
    whole.push(0);
    plain_name(&whole, 0)?.0
}

/// What this computer uses for names at this moment.
struct Settings {
    servers: Vec<SocketAddr>,
    endings: Vec<String>,
}

impl Settings {
    fn read(net: &Net) -> Settings {
        // It is short, and changes with each network that this computer moves to.
        let text = match net.options.name_servers {
            Some(_) => String::new(),
            None => std::fs::read_to_string("/etc/resolv.conf").unwrap_or_default(),
        };
        let mut settings = Settings::of(&text);
        if let Some(servers) = &net.options.name_servers {
            settings.servers = servers.clone();
        } else if settings.servers.is_empty() {
            settings.servers = vec![SocketAddr::from((Ipv4Addr::LOCALHOST, 53))];
        }
        settings
    }

    fn of(text: &str) -> Settings {
        let (mut servers, mut endings) = (Vec::new(), Vec::new());
        for line in text.lines() {
            let mut words = line.split_whitespace();
            match words.next() {
                Some("nameserver") => servers.extend(words.next().and_then(server)),
                Some("search" | "domain") => {
                    let ending = |w: &str| w.trim_end_matches('.').to_ascii_lowercase();
                    endings = words.map(ending).collect();
                }
                _ => {}
            }
        }
        servers.truncate(3);
        Settings { servers, endings }
    }

    /// Asks one name server after the other, with a question of our own.
    async fn ask(&self, question: &Question<'_>, over_udp: bool) -> Result<Vec<u8>, u8> {
        let mut failed = None;
        for server in self.servers.iter().chain(&self.servers) {
            let query = question.anew();
            let answer = if over_udp {
                timeout(PATIENCE, once_over_udp(*server, &query)).await
            } else {
                timeout(PATIENCE, once_over_tcp(*server, &query)).await
            };
            let mut answer = match answer {
                Ok(Ok(answer)) => answer,
                Ok(Err(why)) => {
                    tracing::debug!("the name server {server} can't be reached: {why}");
                    continue;
                }
                Err(_) => continue,
            };
            // The app gets its question back in its own words, with upper and lower case.
            answer[12..12 + question.bytes.len()].copy_from_slice(question.bytes);
            match answer[3] & 15 {
                0 | NO_SUCH_NAME => return Ok(answer),
                // Another one may know it.
                _ => failed = Some(answer),
            }
        }
        failed.ok_or(FAILED)
    }
}

/// `9.9.9.9`, or `fe80::1%wlp3s0`.
fn server(text: &str) -> Option<SocketAddr> {
    let Some((ip, card)) = text.split_once('%') else {
        return Some(SocketAddr::new(text.parse().ok()?, 53));
    };
    let index = crate::inside::index_of(card).ok()?;
    Some(SocketAddrV6::new(ip.parse().ok()?, 53, 0, index).into())
}

impl Question<'_> {
    /// A new question for the same name and kind, with nothing else of what the app has sent. Its number is filled in later.
    fn anew(&self) -> Vec<u8> {
        let mut query = vec![
            0,
            0,
            1,
            0,
            0,
            1,
            0,
            0,
            0,
            0,
            0,
            u8::from(self.largest.is_some()),
        ];
        let kind = self.bytes.len() - 4;
        query.extend(self.bytes[..kind].to_ascii_lowercase());
        query.extend(&self.bytes[kind..]);
        if self.largest.is_some() {
            // `OPT`: answers of up to 1232 bytes, which come through everywhere in one piece.
            query.extend([0, 0, 41, 4, 208, 0, 0, 0, 0, 0, 0]);
        }
        query
    }
}

/// Whether this is the answer to that question.
fn answers(answer: &[u8], query: &[u8]) -> bool {
    let end = skip_name(query, 12).map_or(usize::MAX, |end| end + 4);
    let same = |a: Option<&[u8]>, b: Option<&[u8]>| {
        a.zip(b).is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
    };
    answer.get(2).is_some_and(|flags| flags & 0x80 != 0)
        && answer.get(..2) == query.get(..2)
        && be32(answer, 4).map(|counts| counts >> 16) == Some(1)
        && same(answer.get(12..end), query.get(12..end))
}

fn number(query: &[u8]) -> [u8; 2] {
    use std::hash::{BuildHasher, RandomState};
    let hash = RandomState::new().hash_one(query).to_ne_bytes();
    [hash[0], hash[1]]
}

async fn once_over_udp(server: SocketAddr, query: &[u8]) -> std::io::Result<Vec<u8>> {
    let mut query = query.to_vec();
    let id = number(&query);
    query[..2].copy_from_slice(&id);
    let any: SocketAddr = match server {
        SocketAddr::V4(_) => (Ipv4Addr::UNSPECIFIED, 0).into(),
        SocketAddr::V6(_) => (Ipv6Addr::UNSPECIFIED, 0).into(),
    };
    let socket = UdpSocket::bind(any).await?;
    socket.connect(server).await?;
    socket.send(&query).await?;
    let mut answer = vec![0; 4096];
    loop {
        let length = socket.recv(&mut answer).await?;
        if answers(&answer[..length], &query) {
            answer.truncate(length);
            return Ok(answer);
        }
    }
}

async fn once_over_tcp(server: SocketAddr, query: &[u8]) -> std::io::Result<Vec<u8>> {
    let mut query = query.to_vec();
    let id = number(&query);
    query[..2].copy_from_slice(&id);
    let mut stream = TcpStream::connect(server).await?;
    let mut message = (query.len() as u16).to_be_bytes().to_vec();
    message.extend(&query);
    stream.write_all(&message).await?;
    let mut answer = vec![0; usize::from(stream.read_u16().await?)];
    stream.read_exact(&mut answer).await?;
    if answers(&answer, &query) {
        Ok(answer)
    } else {
        Err(std::io::ErrorKind::InvalidData.into())
    }
}

/// The name server for a connection of the app: questions and answers with their lengths in front.
pub async fn over_tcp(net: Rc<Net>, mut stream: UnixStream) {
    while let Ok(length) = stream.read_u16().await {
        let mut query = vec![0; length.into()];
        if query.len() > crate::udp::LONGEST_QUESTION {
            return;
        }
        if stream.read_exact(&mut query).await.is_err() {
            return;
        }
        let Some(answer) = answer(&net, &query, false).await else {
            return;
        };
        let mut message = (answer.len() as u16).to_be_bytes().to_vec();
        message.extend(answer);
        if stream.write_all(&message).await.is_err() {
            return;
        }
    }
}

/// A question to everybody at home (mDNS). Only the number of a name like `printer.local` is answered.
pub fn is_for_everybody(net: &Net, to: SocketAddr) -> bool {
    let groups = [
        IpAddr::V4(Ipv4Addr::new(224, 0, 0, 251)),
        IpAddr::V6(Ipv6Addr::new(0xff02, 0, 0, 0, 0, 0, 0, 0xfb)),
    ];
    to.port() == 5353
        && groups.contains(&to.ip())
        && place(net.right.kernel(), to.ip()) == Place::Everybody
}

/// Nobody answers there for a name that doesn't exist.
pub fn found_something(answer: &[u8]) -> bool {
    be16(answer, 6).is_some_and(|count| count > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_that_nobody_can_have() {
        let name = |bytes: &[u8]| plain_name(bytes, 0).map(|(name, _)| name);
        assert_eq!(
            name(b"\x03WwW\x07example\0"),
            Some(Some("www.example".into()))
        );
        assert_eq!(name(b"\x03a.b\0"), Some(None));
        assert_eq!(name(b"\x01*\0"), Some(None));
        assert_eq!(name(b"\0"), Some(None));
        assert_eq!(name(b"\x05abc"), None);
        assert_eq!(name(b"\xc0\x0c"), None);
        assert_eq!(name(&[&[1, b'a'].repeat(200)[..], &[0]].concat()), None);
    }

    #[test]
    fn a_reference_in_a_circle_ends() {
        assert_eq!(any_name(b"\x01a\xc0\x00", 0), None);
        assert_eq!(any_name(b"\xc0\x00", 0), None);
        assert_eq!(any_name(b"\x01b\0\x01a\xc0\x00", 3), Some("a.b".into()));
    }

    #[test]
    fn reads_the_settings_of_this_computer() {
        let text = "# x\nsearch Tail1.ts.net. lan\nnameserver 100.100.100.100\nnameserver fd7a::53\noptions edns0\n";
        let settings = Settings::of(text);
        assert_eq!(settings.endings, ["tail1.ts.net", "lan"]);
        let servers: Vec<String> = settings.servers.iter().map(|s| s.to_string()).collect();
        assert_eq!(servers, ["100.100.100.100:53", "[fd7a::53]:53"]);
    }
}

/// The shared-network proof accepts just A and AAAA questions on its local
/// socket. Never relay a query's other records, flags or original spelling.
#[cfg(feature = "network-proof")]
pub(crate) async fn shared_answer<F: Future<Output = std::io::Result<Vec<IpAddr>>>>(
    network: &crate::shared::Network,
    query: &[u8],
    resolve: impl FnOnce(String) -> F,
) -> Option<Vec<u8>> {
    if query.len() < 12 || query[2] & 0x80 != 0 {
        return None;
    }
    let question = read(query).ok()?;
    let name = question.name?;
    if !matches!(question.kind, A | AAAA) || question.class != 1 || &*name == FIREFOX {
        return Some(reply(query, question.bytes, NO_SUCH_NAME, &[]));
    }
    let Ok(numbers) = network.resolve(&name, resolve).await else {
        return Some(reply(query, question.bytes, NO_SUCH_NAME, &[]));
    };
    let matching: Vec<_> = numbers
        .into_iter()
        .filter(|ip| ip.is_ipv4() == (question.kind == A))
        .take(12)
        .collect();
    Some(reply(query, question.bytes, 0, &matching))
}
