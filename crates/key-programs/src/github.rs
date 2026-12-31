//! `gh` without its token. With `http_unix_socket` in its settings, `gh` sends every request to a socket instead of the internet, as
//! plain HTTP. Doma adds the token, makes the connection to GitHub, and hands back what comes.
//!
//! So whoever reads the memory or the settings of `gh` finds nothing. And Doma sees each request itself. What it does is read out of its
//! method, its address and its text by [`doma_keys::github::does`], in the service and not here.
//!
//! **What is read has to be what GitHub gets.** A request with our token is written anew: one length, only headers that are known here, and
//! nothing that GitHub could take for another method, another server or another text. Whatever is odd is refused.

use crate::proxy::Proxy;
use doma_keys::door::Peer;
use doma_keys::{Client, Refusal, Reply, Request, Secret};

use rustix::event::{PollFd, PollFlags, poll};
use rustix::io::Errno;
use rustls::pki_types::ServerName;
use serde::Deserialize;
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

use std::sync::Arc;
use std::time::Duration;
use zeroize::Zeroizing;

/// What stands in the settings of `gh` instead of a token. A request with anything else brings its own token and needs none of ours.
pub const PLACEHOLDER: &str = "kept-in-doma-keys";

const LONGEST_HEAD: usize = 64 * 1024;
/// A question or a change for GraphQL, with everything that it brings. Files go another way.
const LONGEST_QUERY: u64 = 8 * 1024 * 1024;
/// The text of it alone. It goes to the service, whose messages are short.
const LONGEST_TEXT: usize = 256 * 1024;
/// Somebody who connects and then says nothing.
const PATIENCE: Duration = Duration::from_secs(60);
/// GitHub gets no byte for so long. For an answer, there is no such limit: `gh` can wait half an hour for something to happen.
const PATIENCE_WITH_GITHUB: Duration = Duration::from_secs(300);
/// When nothing comes, the kernel asks after so many seconds whether the other side is still there.
const STILL_THERE: Duration = Duration::from_secs(60);

/// What GitHub needs to hear beside the token. A header that isn't here is left out: `X-HTTP-Method-Override` makes another request out of
/// one, and the next one like that has a name that nobody here knows.
const KNOWN: [&str; 14] = [
    "accept",
    "accept-encoding",
    "accept-language",
    "cache-control",
    "content-type",
    "graphql-features",
    "if-match",
    "if-modified-since",
    "if-none-match",
    "range",
    "time-zone",
    "user-agent",
    "x-github-api-version",
    "x-github-next-global-id",
];

/// These belong to one connection, and not to what goes over it.
const OF_THE_CONNECTION: [&str; 9] = [
    "connection",
    "content-length",
    "expect",
    "keep-alive",
    "proxy-authorization",
    "proxy-connection",
    "te",
    "transfer-encoding",
    "upgrade",
];

const METHODS: [&str; 6] = ["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE"];

/// What the service has to know about a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    pub method: String,
    /// With everything after the `?`.
    pub path: String,
    /// The text of a request to `/graphql`, without its variables.
    pub query: Option<String>,
}

pub trait Tokens {
    /// Waits for the owner if needed. `Err` is a sentence for whoever reads what `gh` prints.
    fn token(&self, asked: &Asked) -> Result<Secret, String>;
}

/// Asks the service of Doma Keys about the program at the other end of a socket. It hands over its process as an open file, and says nothing
/// itself about who that is.
pub struct Service {
    peer: Peer,
    socket: PathBuf,
}

impl Service {
    /// `socket` is the one where the service answers this user.
    pub fn at(socket: PathBuf, gh: &UnixStream) -> io::Result<Service> {
        let peer = Peer::of(gh)?;
        Ok(Service { peer, socket })
    }
}

impl Tokens for Service {
    fn token(&self, asked: &Asked) -> Result<Secret, String> {
        // Only what it says about itself, for people. Who it really is finds out the guard.
        let words = std::fs::read(format!("/proc/{}/cmdline", self.peer.pid())).unwrap_or_default();
        let words = String::from_utf8_lossy(&words);
        let words = words.split_terminator('\0').take(200);
        let words: Vec<String> = words.map(Into::into).collect();
        let request = Request::GitHubToken {
            command: command(&words),
            method: asked.method.clone(),
            path: asked.path.clone(),
            query: asked.query.clone(),
        };
        let process = self.peer.process();
        let said = Client::at(&self.socket)
            .and_then(|mut keys| keys.ask_with(&request, &[process.as_fd()]));
        match said {
            Ok(Reply::Secret(token)) => Ok(token),
            Ok(_) => Err("Doma Keys gave another kind of answer.".into()),
            Err(Refusal::NoSuchEntry) => Err(
                "Doma Keys has no token for GitHub. “gh auth login --no-expiring” makes one, and “doma keys move gh” puts it there."
                    .into(),
            ),
            Err(Refusal::Locked) => Err(
                "Doma Keys is locked. It opens with the screen, or with “doma keys unlock”.".into(),
            ),
            Err(why) => Err(why.to_string()),
        }
    }
}

/// `gh pr create -R sam/shop`: the words of a program up to its first option, for the question and the log. What comes after that can be
/// secret, such as the value in `gh secret set KEY --body …`.
pub fn command(words: &[String]) -> String {
    let Some((first, rest)) = words.split_first() else {
        return String::new();
    };
    let name = Path::new(first).file_name().unwrap_or_default();
    let name = name.to_string_lossy();
    let name = name.strip_prefix('.').unwrap_or(&name);
    let mut said = vec![name.strip_suffix("-wrapped").unwrap_or(name)];
    said.extend(
        rest.iter()
            .take_while(|word| !word.starts_with('-'))
            .take(8)
            .map(String::as_str),
    );
    let of = rest.iter().enumerate().find_map(|(at, word)| {
        let glued = word
            .strip_prefix("--repo=")
            .or_else(|| word.strip_prefix("-R"));
        match word.as_str() {
            "-R" | "--repo" => rest.get(at + 1).map(String::as_str),
            _ => glued,
        }
    });
    // It names what the command is about, and is an option all the same.
    if let Some(of) = of.filter(|of| of.contains('/')) {
        said.extend(["-R", of]);
    }
    said.join(" ")
}

pub enum Way {
    Internet(Arc<rustls::ClientConfig>, Option<Proxy>),
    /// A made-up GitHub on this computer, without encryption.
    Test(SocketAddr),
}

impl Way {
    pub fn internet() -> io::Result<Way> {
        let mut roots = rustls::RootCertStore::empty();
        roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
        if roots.is_empty() {
            return Err(io::Error::other("This computer trusts no certificate."));
        }
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let config = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions();
        let config = config
            .map_err(io::Error::other)?
            .with_root_certificates(roots)
            .with_no_client_auth();
        Ok(Way::Internet(Arc::new(config), Proxy::from_environment()?))
    }

    fn connect(&self, host: &str) -> io::Result<GitHub> {
        let (config, proxy) = match self {
            Way::Test(address) => {
                let line = TcpStream::connect(address)?;
                let talk = Box::new(line.try_clone()?);
                return Ok(GitHub { talk, line });
            }
            Way::Internet(config, proxy) => (config, proxy),
        };
        let name = ServerName::try_from(host.to_owned()).map_err(io::Error::other)?;
        let stream = match proxy.as_ref().filter(|proxy| proxy.is_for(host)) {
            Some(proxy) => proxy.connect(host)?,
            None => {
                // A server on this computer may believe that only it can come from here.
                let mut found = (host, 443)
                    .to_socket_addrs()?
                    .filter(|address| is_somewhere_else(address.ip()));
                let connect =
                    |address| TcpStream::connect_timeout(&address, Duration::from_secs(10)).ok();
                found.find_map(connect).ok_or(ErrorKind::HostUnreachable)?
            }
        };
        stream.set_write_timeout(Some(PATIENCE_WITH_GITHUB))?;
        rustix::net::sockopt::set_socket_keepalive(&stream, true)?;
        rustix::net::sockopt::set_tcp_keepidle(&stream, STILL_THERE)?;
        let line = stream.try_clone()?;
        let session =
            rustls::ClientConnection::new(config.clone(), name).map_err(io::Error::other)?;
        let talk = Box::new(rustls::StreamOwned::new(session, stream));
        Ok(GitHub { talk, line })
    }
}

struct GitHub {
    talk: Box<dyn Both>,
    /// The connection below the encryption.
    line: TcpStream,
}

/// Hangs up at GitHub when `gh` has gone, or this would wait for an answer that nobody needs. It ends when it is dropped.
struct Watch(#[allow(dead_code)] io::PipeWriter);

impl Watch {
    fn start(client: BorrowedFd<'_>, github: &TcpStream) -> io::Result<Watch> {
        let (done, watch) = io::pipe()?;
        let (client, github) = (client.try_clone_to_owned()?, github.try_clone()?);
        std::thread::Builder::new()
            .name("watch".into())
            .spawn(move || {
                // Without a word for either, the kernel only says that somebody has hung up.
                let mut ends = [
                    PollFd::new(&client, PollFlags::empty()),
                    PollFd::new(&done, PollFlags::empty()),
                ];
                while poll(&mut ends, None).is_err_and(|error| error == Errno::INTR) {}
                if !ends[0].revents().is_empty() {
                    let _ = github.shutdown(std::net::Shutdown::Both);
                }
            })?;
        Ok(Watch(watch))
    }
}

trait Both: Read + Write {}
impl<T: Read + Write> Both for T {}

fn is_somewhere_else(address: IpAddr) -> bool {
    match address.to_canonical() {
        IpAddr::V4(v4) => !(v4.is_loopback() || v4.is_link_local() || v4.is_unspecified()),
        IpAddr::V6(v6) => !(v6.is_loopback() || v6.is_unicast_link_local() || v6.is_unspecified()),
    }
}

/// An answer that comes from here and not from GitHub.
struct Refused(&'static str, String);

impl Refused {
    fn odd(why: &str) -> Refused {
        Refused(
            "400 Bad Request",
            format!("Doma Keys doesn't let this through: {why}."),
        )
    }
}

enum Problem {
    Refused(Refused),
    /// One of the two has hung up.
    Broken(io::Error),
}

impl From<Refused> for Problem {
    fn from(refused: Refused) -> Problem {
        Problem::Refused(refused)
    }
}

impl From<io::Error> for Problem {
    fn from(error: io::Error) -> Problem {
        Problem::Broken(error)
    }
}

/// One connection of `gh`, with one request. The next one needs a connection of its own. While the owner thinks about a question, it is `gh`
/// that waits.
pub fn serve(client: &UnixStream, way: &Way, tokens: &dyn Tokens) -> io::Result<()> {
    client.set_read_timeout(Some(PATIENCE))?;
    client.set_write_timeout(Some(PATIENCE_WITH_GITHUB))?;
    pass_on(client, Some(client.as_fd()), way, tokens)
}

/// `watched` is the socket behind `client`.
fn pass_on(
    client: impl Read + Write,
    watched: Option<BorrowedFd<'_>>,
    way: &Way,
    tokens: &dyn Tokens,
) -> io::Result<()> {
    let mut client = BufReader::new(client);
    match exchange(&mut client, watched, way, tokens) {
        Ok(()) => Ok(()),
        Err(Problem::Broken(error)) => Err(error),
        Err(Problem::Refused(Refused(status, message))) => {
            // Always 403 for a no, because `gh` repeats an upload after an error of the server.
            let body = serde_json::json!({ "message": message }).to_string();
            let head = format!(
                "HTTP/1.1 {status}\r\ncontent-type: application/json; charset=utf-8\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                body.len()
            );
            client.get_mut().write_all((head + &body).as_bytes())
        }
    }
}

fn exchange(
    client: &mut BufReader<impl Read + Write>,
    watched: Option<BorrowedFd<'_>>,
    way: &Way,
    tokens: &dyn Tokens,
) -> Result<(), Problem> {
    let Some(head) = Head::read(client)? else {
        return Ok(());
    };
    let length = head.length()?;
    let host = head.host()?;
    // Only these two get the token. Answers of GitHub send `gh` to other computers for files, and those get none.
    let is_for_the_api = matches!(host.as_str(), "api.github.com" | "uploads.github.com");
    let has_placeholder = head
        .one("authorization")?
        .is_some_and(|own| own.trim_end().ends_with(PLACEHOLDER));
    let is_ours = is_for_the_api && has_placeholder;
    if head.path.is_empty() || !head.path.starts_with('/') {
        return Err(Refused::odd("the address isn't one").into());
    }

    let mut whole = None;
    let mut token = None;
    if is_ours {
        if !METHODS.contains(&head.method.as_str()) {
            return Err(Refused::odd("GitHub has no such method").into());
        }
        let kind = head.one("content-type")?.unwrap_or_default();
        let kind = kind.to_ascii_lowercase();
        // GitHub would look for the method and the text in there, too. A file at the other server may be anything else, such as a document whose
        // kind has *form* in its name.
        let is_form = match host.as_str() {
            "api.github.com" => kind.contains("form") || kind.contains("multipart"),
            _ => kind.contains("form-urlencoded") || kind.contains("multipart/"),
        };
        if is_form {
            return Err(Refused::odd("a form can say something else than its address").into());
        }
        let mut query = None;
        if head.path == "/graphql" {
            if matches!(length, Length::Of(length) if length > LONGEST_QUERY) {
                return Err(Refused::odd("it is too long").into());
            }
            goes_on(client, &head)?;
            let mut body = Vec::new();
            let most = &mut Body::new(client, length).take(LONGEST_QUERY + 1);
            most.read_to_end(&mut body)?;
            if body.len() as u64 > LONGEST_QUERY {
                return Err(Refused::odd("it is too long").into());
            }
            query = Some(text(&body)?);
            whole = Some(body);
        }
        let asked = Asked {
            method: head.method.clone(),
            path: head.path.clone(),
            query,
        };
        let found = tokens.token(&asked);
        token = Some(found.map_err(|why| Refused("403 Forbidden", why))?);
    }

    let GitHub {
        talk: mut github,
        line,
    } = way.connect(&host).map_err(|_| {
        // With 5xx, `gh` would try again.
        Refused(
            "403 Forbidden",
            format!("Doma Keys can't reach {host}. Is there a network?"),
        )
    })?;
    let _watch = watched
        .map(|client| Watch::start(client, &line))
        .transpose()?;
    let body_length = match &whole {
        Some(body) => Length::Of(body.len() as u64),
        None => length,
    };
    github.write_all(
        head.written(&host, body_length, token.as_ref(), is_ours)
            .as_bytes(),
    )?;
    drop(token);
    match whole {
        Some(body) => github.write_all(&body)?,
        None => {
            goes_on(client, &head)?;
            // GitHub can say no before it has everything. Then its answer is what counts.
            send(Body::new(client, length), &mut github)?;
        }
    }
    // The same.
    let _ = github.flush();
    match io::copy(&mut github, client.get_mut()) {
        // Many servers just hang up, without the goodbye of TLS. `gh` compares the length.
        Err(end) if has_hung_up(&end) => Ok(()),
        copied => Ok(copied.map(drop)?),
    }
}

/// `curl` waits for this before it sends something long.
fn goes_on(client: &mut BufReader<impl Read + Write>, head: &Head) -> Result<(), Problem> {
    let waits = head
        .one("expect")?
        .is_some_and(|it| it.eq_ignore_ascii_case("100-continue"));
    if waits {
        client
            .get_mut()
            .write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
    }
    Ok(())
}

/// The text of a request to GraphQL. **Another name, or the same one twice, is refused:** GitHub could read the other one.
fn text(body: &[u8]) -> Result<String, Refused> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Body {
        query: String,
        #[serde(default, rename = "variables")]
        _variables: serde::de::IgnoredAny,
        #[serde(default, rename = "operationName")]
        _operation: serde::de::IgnoredAny,
    }
    // The reader here would also take a list, in the order of these names.
    let is_object = body.trim_ascii_start().starts_with(b"{");
    match serde_json::from_slice::<Body>(body) {
        _ if !is_object => Err(Refused::odd("it isn't one question")),
        Ok(body) if body.query.len() <= LONGEST_TEXT => Ok(body.query),
        Ok(_) => Err(Refused::odd("it is too long")),
        Err(_) => Err(Refused::odd(
            "the text isn't written as the GitHub command writes it",
        )),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Length {
    Nothing,
    Of(u64),
    /// Nobody says before how long it is. It ends with a piece of length 0.
    Pieces,
}

struct Head {
    method: String,
    path: String,
    /// Names in small letters.
    fields: Vec<(String, String)>,
}

impl Head {
    fn read(client: &mut impl BufRead) -> Result<Option<Head>, Problem> {
        let mut bytes = Zeroizing::new(Vec::new());
        while !bytes.ends_with(b"\r\n\r\n") {
            let left = (LONGEST_HEAD - bytes.len()) as u64;
            if client.take(left).read_until(b'\n', &mut bytes)? == 0 {
                return match bytes.is_empty() {
                    true => Ok(None),
                    false => Err(Refused::odd("it isn't a request").into()),
                };
            }
        }
        let mut fields = [httparse::EMPTY_HEADER; 64];
        let mut parsed = httparse::Request::new(&mut fields);
        let read = parsed.parse(&bytes);
        let is_whole =
            matches!(read, Ok(httparse::Status::Complete(length)) if length == bytes.len());
        if !is_whole || parsed.version != Some(1) {
            return Err(Refused::odd("it isn't a request").into());
        }
        let mut head = Head {
            method: parsed.method.unwrap_or_default().into(),
            path: parsed.path.unwrap_or_default().into(),
            fields: Vec::new(),
        };
        for field in parsed.headers.iter() {
            let value = std::str::from_utf8(field.value)
                .map_err(|_| Refused::odd("a line of it isn't text"))?;
            head.fields
                .push((field.name.to_ascii_lowercase(), value.into()));
        }
        Ok(Some(head))
    }

    /// The only one of that name. GitHub could go by the second one.
    fn one(&self, name: &str) -> Result<Option<&str>, Refused> {
        let mut found = self.fields.iter().filter(|field| field.0 == name);
        match (found.next(), found.next()) {
            (_, Some(_)) => Err(Refused::odd(&format!("it says {name} twice"))),
            (one, None) => Ok(one.map(|(_, value)| value.as_str())),
        }
    }

    fn host(&self) -> Result<String, Refused> {
        let host = self.one("host")?.unwrap_or_default().to_ascii_lowercase();
        let host = host.strip_suffix(":443").unwrap_or(&host);
        let is_name = !host.is_empty()
            && host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b));
        match is_name {
            true => Ok(host.into()),
            false => Err(Refused::odd("the server isn't one")),
        }
    }

    fn length(&self) -> Result<Length, Refused> {
        let odd = || Refused::odd("nobody can say how long it is");
        match (self.one("content-length")?, self.one("transfer-encoding")?) {
            (None, None) => Ok(Length::Nothing),
            (Some(length), None) if length.bytes().all(|b| b.is_ascii_digit()) => {
                length.parse().map(Length::Of).map_err(|_| odd())
            }
            (None, Some(way)) if way.eq_ignore_ascii_case("chunked") => Ok(Length::Pieces),
            _ => Err(odd()),
        }
    }

    /// What GitHub gets to read. With `is_ours`, only what is known here goes along.
    fn written(
        &self,
        host: &str,
        length: Length,
        token: Option<&Secret>,
        is_ours: bool,
    ) -> Zeroizing<String> {
        let mut text = Zeroizing::new(String::with_capacity(LONGEST_HEAD));
        text.push_str(&format!(
            "{} {} HTTP/1.1\r\nhost: {host}\r\n",
            self.method, self.path
        ));
        let mut has_kind = false;
        for (name, value) in &self.fields {
            let goes = match is_ours {
                true => KNOWN.contains(&name.as_str()),
                // Somebody else's token stays with its request. The word that stands in for ours is of no use to anybody.
                false => {
                    name != "host"
                        && !OF_THE_CONNECTION.contains(&name.as_str())
                        && !(name == "authorization" && value.trim_end().ends_with(PLACEHOLDER))
                }
            };
            if goes {
                has_kind |= name == "content-type";
                text.push_str(name);
                text.push_str(": ");
                text.push_str(value);
                text.push_str("\r\n");
            }
        }
        if let Some(token) = token {
            text.push_str("authorization: token ");
            text.push_str(token.reveal());
            text.push_str("\r\n");
        }
        match length {
            Length::Nothing if matches!(self.method.as_str(), "POST" | "PUT" | "PATCH") => {
                text.push_str("content-length: 0\r\n");
            }
            Length::Nothing => {}
            Length::Of(length) => text.push_str(&format!("content-length: {length}\r\n")),
            Length::Pieces => text.push_str("transfer-encoding: chunked\r\n"),
        }
        // Without a kind, many servers take it for a form.
        if is_ours && !has_kind && length != Length::Nothing {
            text.push_str("content-type: application/json; charset=utf-8\r\n");
        }
        text.push_str("connection: close\r\n\r\n");
        text
    }
}

/// What comes after the head, without the signs around its pieces.
struct Body<'a, R: BufRead> {
    from: &'a mut R,
    length: Length,
    /// Of the piece that it is in.
    left: u64,
}

impl<'a, R: BufRead> Body<'a, R> {
    fn new(from: &'a mut R, length: Length) -> Body<'a, R> {
        let left = match length {
            Length::Of(length) => length,
            _ => 0,
        };
        Body { from, length, left }
    }

    /// How long the next piece is. The one with length 0 is the end.
    fn next_piece(&mut self) -> io::Result<u64> {
        let mut line = String::new();
        self.from.take(1024).read_line(&mut line)?;
        let size = line.split(';').next().unwrap_or_default().trim();
        let is_number = !size.is_empty() && size.bytes().all(|b| b.is_ascii_hexdigit());
        let size = u64::from_str_radix(size, 16)
            .ok()
            .filter(|_| is_number && line.ends_with('\n'));
        size.ok_or_else(|| ErrorKind::InvalidData.into())
    }

    fn piece_ends(&mut self) -> io::Result<()> {
        let mut end = [0; 2];
        self.from.read_exact(&mut end)?;
        (&end == b"\r\n")
            .then_some(())
            .ok_or_else(|| ErrorKind::InvalidData.into())
    }
}

impl<R: BufRead> Read for Body<'_, R> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        if self.left == 0 && self.length == Length::Pieces {
            self.left = self.next_piece()?;
            if self.left == 0 {
                self.length = Length::Nothing;
                self.piece_ends()?;
            }
        }
        if self.left == 0 || into.is_empty() {
            return Ok(0);
        }
        let most = into
            .len()
            .min(usize::try_from(self.left).unwrap_or(usize::MAX));
        let read = self.from.read(&mut into[..most])?;
        if read == 0 {
            return Err(ErrorKind::UnexpectedEof.into());
        }
        self.left -= read as u64;
        if self.left == 0 && self.length == Length::Pieces {
            self.piece_ends()?;
        }
        Ok(read)
    }
}

/// Sends a body on, in pieces of its own if nobody knows how long it is. `false` if `to` has stopped listening.
fn send(mut body: Body<'_, impl BufRead>, to: &mut (impl Write + ?Sized)) -> io::Result<bool> {
    let in_pieces = body.length == Length::Pieces;
    let mut bytes = vec![0; 64 * 1024];
    loop {
        let read = body.read(&mut bytes)?;
        let sent = match in_pieces {
            true => to
                .write_all(format!("{read:x}\r\n").as_bytes())
                .and_then(|()| to.write_all(&bytes[..read]))
                .and_then(|()| to.write_all(b"\r\n")),
            false => to.write_all(&bytes[..read]),
        };
        match sent {
            Ok(()) if read == 0 => return Ok(true),
            Ok(()) => {}
            Err(error) if has_hung_up(&error) => return Ok(false),
            Err(error) => return Err(error),
        }
    }
}

fn has_hung_up(error: &io::Error) -> bool {
    use ErrorKind::{BrokenPipe, ConnectionAborted, ConnectionReset, UnexpectedEof};
    [
        BrokenPipe,
        ConnectionAborted,
        ConnectionReset,
        UnexpectedEof,
    ]
    .contains(&error.kind())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::Mutex;

    /// `gh` in a test: what it says, and what it hears.
    struct Line(io::Cursor<Vec<u8>>, Vec<u8>);

    impl Read for Line {
        fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
            self.0.read(into)
        }
    }

    impl Write for Line {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.1.extend(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    const TOKEN: &str = "gho_only_doma_knows";

    #[derive(Default)]
    struct Owner {
        asked: Mutex<Vec<Asked>>,
        says_no: bool,
    }

    impl Tokens for Owner {
        fn token(&self, asked: &Asked) -> Result<Secret, String> {
            self.asked.lock().unwrap().push(asked.clone());
            match self.says_no {
                true => Err("You didn't allow it.".into()),
                false => Ok(Secret::new(TOKEN)),
            }
        }
    }

    /// What `gh` heard, what GitHub got, and what the owner was asked.
    fn say(owner: &Owner, said: &str) -> (String, String) {
        let github = TcpListener::bind("127.0.0.1:0").unwrap();
        let way = Way::Test(github.local_addr().unwrap());
        github.set_nonblocking(true).unwrap();
        let mut line = Line(io::Cursor::new(said.into()), Vec::new());
        let got = std::thread::scope(|scope| {
            let (done, is_done) = std::sync::mpsc::channel::<()>();
            let server = scope.spawn(move || {
                let mut got = Vec::new();
                loop {
                    if let Ok((mut stream, _)) = github.accept() {
                        stream.set_nonblocking(false).unwrap();
                        // Everything, because `gh` in this test never hears more than this.
                        let mut bytes = [0; 65536];
                        while !got.ends_with(b"\r\n\r\n") && !got.ends_with(b"END") {
                            match stream.read(&mut bytes).unwrap() {
                                0 => break,
                                read => got.extend(&bytes[..read]),
                            }
                        }
                        let answer = "HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\n{}";
                        stream.write_all(answer.as_bytes()).unwrap();
                    } else if is_done
                        .recv_timeout(Duration::from_millis(5))
                        .is_err_and(|e| e == std::sync::mpsc::RecvTimeoutError::Disconnected)
                    {
                        return String::from_utf8(got).unwrap();
                    }
                }
            });
            let _ = pass_on(&mut line, None, &way, owner);
            drop(done);
            server.join().unwrap()
        });
        (String::from_utf8(line.1).unwrap(), got)
    }

    fn head(first: &str, more: &str) -> String {
        format!(
            "{first} HTTP/1.1\r\nHost: api.github.com\r\nAuthorization: token {PLACEHOLDER}\r\n{more}\r\n"
        )
    }

    #[test]
    fn github_gets_the_token_and_only_what_is_known() {
        let owner = Owner::default();
        let more = "Accept: application/json\r\nX-HTTP-Method-Override: DELETE\r\nX-New-Trick: 1\r\nCookie: a\r\nConnection: keep-alive\r\n";
        let (heard, got) = say(&owner, &head("GET /user?a=b", more));
        assert!(heard.starts_with("HTTP/1.1 200 OK"), "{heard}");
        assert_eq!(
            got,
            format!(
                "GET /user?a=b HTTP/1.1\r\nhost: api.github.com\r\naccept: application/json\r\nauthorization: token {TOKEN}\r\nconnection: close\r\n\r\n"
            )
        );
        assert!(!heard.contains(TOKEN));
        assert_eq!(owner.asked.lock().unwrap()[0].path, "/user?a=b");
    }

    #[test]
    fn a_no_is_an_answer_that_gh_understands() {
        let owner = Owner {
            says_no: true,
            ..Owner::default()
        };
        let (heard, got) = say(&owner, &head("GET /user", ""));
        assert!(heard.starts_with("HTTP/1.1 403 Forbidden"), "{heard}");
        assert!(heard.ends_with(r#"{"message":"You didn't allow it."}"#));
        assert_eq!(got, "", "nobody has asked GitHub");
    }

    #[test]
    fn only_github_itself_gets_the_token() {
        let owner = Owner::default();
        for (host, authorization, comes_through) in [
            ("release-assets.githubusercontent.com", PLACEHOLDER, false),
            ("github.example.com", PLACEHOLDER, false),
            ("api.github.com.evil.example", PLACEHOLDER, false),
            ("api.github.com", "gho_of_a_bot", true),
        ] {
            let said = format!(
                "GET /x HTTP/1.1\r\nHost: {host}\r\nAuthorization: token {authorization}\r\nX-Own: 1\r\n\r\n"
            );
            let (_, got) = say(&owner, &said);
            assert!(got.contains(&format!("host: {host}\r\nx-own: 1\r\n")) || comes_through);
            assert_eq!(
                got.contains("authorization: token gho_of_a_bot"),
                comes_through,
                "{got}"
            );
            assert!(!got.contains(TOKEN) && !got.contains(PLACEHOLDER), "{got}");
        }
        assert!(owner.asked.lock().unwrap().is_empty());
        for (address, is) in [
            ("127.0.0.1", false),
            ("::1", false),
            ("::ffff:127.0.0.1", false),
            ("169.254.169.254", false),
            ("0.0.0.0", false),
            ("140.82.121.6", true),
            // A GitHub of a company.
            ("10.1.2.3", true),
        ] {
            assert_eq!(is_somewhere_else(address.parse().unwrap()), is, "{address}");
        }
    }

    /// Each of these says one thing to whoever reads it here, and could say another one to GitHub.
    #[test]
    fn whatever_can_be_read_in_two_ways_is_refused() {
        let query = |body: &str, more: &str| {
            let length = body.len();
            head(
                "POST /graphql",
                &format!("Content-Length: {length}\r\n{more}"),
            ) + body
        };
        let twice = r#"{"query":"{ a }","query":"mutation { deleteRepository(input: {}) { x } }"}"#;
        let written_otherwise = r#"{"query":"{ a }","query":"mutation { b { x } }"}"#;
        let form = "Content-Type: application/x-www-form-urlencoded\r\n";
        for odd in [
            head("GET /user", "Host: evil.example\r\n"),
            head("GET /user", "Authorization: token x\r\n"),
            head(
                "POST /repos/a/b/issues",
                "Content-Length: 2\r\nContent-Length: 20\r\n",
            ),
            head(
                "POST /repos/a/b/issues",
                "Content-Length: 2\r\nTransfer-Encoding: chunked\r\n",
            ),
            head(
                "POST /repos/a/b/issues",
                "Transfer-Encoding: chunked, identity\r\n",
            ),
            head("POST /repos/a/b/issues", "Content-Length: +2\r\n"),
            head("POST /repos/a/b/issues", form),
            head(
                "POST /repos/a/b/issues",
                "Content-Type: multipart/form-data; boundary=x\r\n",
            ),
            head(
                "POST /repos/a/b/issues",
                "Content-Type: multipart/mixed; boundary=x\r\n",
            ),
            head("POST /repos/a/b/releases/1/assets", form).replace("api.github", "uploads.github"),
            head("TRACE /user", ""),
            head("CONNECT api.github.com:443", ""),
            head("GET https://evil.example/user", ""),
            query(twice, ""),
            query(written_otherwise, ""),
            query(r#"{"query":"{ a }","Query":"x"}"#, ""),
            query(r#"{"query":"{ a }","doc_id":"1"}"#, ""),
            query(r#"{"query":"{ a }"} {"query":"x"}"#, ""),
            query(r#"{"query":["mutation"]}"#, ""),
            query(r#"["{ a }", {}, "x"]"#, ""),
            query("nonsense", ""),
            query(r#"{"query":"{ a }&query=mutation"}"#, form),
            head("POST /graphql", ""),
            head("POST /graphql", "Content-Length: 99999999\r\n"),
            "GET /user HTTP/1.0\r\nHost: api.github.com\r\n\r\n".into(),
            "GET /user HTTP/1.1\r\n\r\n".into(),
            "GET /user HTTP/1.1\r\nHost: a b\r\n\r\n".into(),
            "GET /user HTTP/1.1\nHost: api.github.com\n\n\r\n\r\n".into(),
            "nonsense\r\n\r\n".into(),
        ] {
            let owner = Owner::default();
            let (heard, got) = say(&owner, &odd);
            assert!(heard.starts_with("HTTP/1.1 400"), "{odd}\n{heard}");
            assert_eq!(got, "", "{odd}");
            assert!(owner.asked.lock().unwrap().is_empty(), "{odd}");
        }
    }

    #[test]
    fn a_text_arrives_as_it_was_read() {
        let owner = Owner::default();
        let body = r#"{"query":"mutation { createIssue(input: $i) { id } }","variables":{"i":{"title":"END"}},"operationName":null}  END"#;
        let body = body.trim_end_matches("  END").to_owned() + "        ";
        let (first, last) = body.split_at(20);
        let pieces = format!(
            "{:x};a=b\r\n{first}\r\n{:X}\r\n{last}\r\n0\r\n\r\n",
            first.len(),
            last.len()
        );
        let said = head(
            "POST /graphql",
            "Transfer-Encoding: chunked\r\nContent-Type: application/json\r\n",
        ) + &pieces;
        // The made-up GitHub waits for its end.
        let got = std::thread::scope(|scope| {
            let github = TcpListener::bind("127.0.0.1:0").unwrap();
            let way = Way::Test(github.local_addr().unwrap());
            let server = scope.spawn(move || {
                let (mut stream, _) = github.accept().unwrap();
                let mut got = String::new();
                let mut lines = BufReader::new(stream.try_clone().unwrap());
                while !got.ends_with("\r\n\r\n") {
                    lines.read_line(&mut got).unwrap();
                }
                let length = got.split("content-length: ").nth(1).unwrap();
                let length = length.split('\r').next().unwrap().parse().unwrap();
                let mut body = vec![0; length];
                lines.read_exact(&mut body).unwrap();
                stream.write_all(b"HTTP/1.1 200 OK\r\n\r\n").unwrap();
                got + std::str::from_utf8(&body).unwrap()
            });
            let mut line = Line(io::Cursor::new(said.into()), Vec::new());
            pass_on(&mut line, None, &way, &owner).unwrap();
            server.join().unwrap()
        });
        assert!(got.ends_with(&body), "{got}");
        assert!(!got.contains("transfer-encoding"), "{got}");
        let asked = owner.asked.lock().unwrap();
        assert_eq!(
            asked[0].query.as_deref(),
            Some("mutation { createIssue(input: $i) { id } }")
        );
    }

    #[test]
    fn a_file_goes_through_in_pieces() {
        let owner = Owner::default();
        let said = head(
            "POST /repos/sam/shop/releases/1/assets?name=a",
            "Transfer-Encoding: chunked\r\nExpect: 100-continue\r\n",
        )
        .replace("api.github", "uploads.github")
            + "3\r\nabc\r\n2;x\r\nde\r\n0\r\n\r\n";
        let (heard, got) = say(&owner, &said);
        assert!(
            heard.starts_with("HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200"),
            "{heard}"
        );
        assert!(got.contains("transfer-encoding: chunked\r\n"), "{got}");
        for broken in [
            "zz\r\n",
            "3\r\nabcX\r\n",
            "-3\r\nabc\r\n",
            "3\r\nab",
            "0\r\nMore: 1\r\n\r\n",
        ] {
            let mut from = broken.as_bytes();
            let mut to = Vec::new();
            assert!(
                send(Body::new(&mut from, Length::Pieces), &mut to).is_err(),
                "{broken:?}"
            );
        }
    }

    /// `gh event listen` waits for half an hour, and somebody ends it.
    #[test]
    fn whoever_goes_away_isnt_waited_for() {
        let github = TcpListener::bind("127.0.0.1:0").unwrap();
        let way = Way::Test(github.local_addr().unwrap());
        let (mut gh, ours) = UnixStream::pair().unwrap();
        gh.write_all(head("GET /user", "").as_bytes()).unwrap();
        std::thread::scope(|scope| {
            let serves = scope.spawn(|| serve(&ours, &way, &Owner::default()));
            let (mut stream, _) = github.accept().unwrap();
            let mut got = [0; 4096];
            assert!(stream.read(&mut got).unwrap() > 0);
            drop(gh);
            // GitHub never answers, and hears that nobody is there any more.
            assert_eq!(stream.read(&mut got).unwrap(), 0);
            serves.join().unwrap().unwrap();
        });
    }

    #[test]
    fn a_command_is_named_without_what_can_be_secret() {
        let said = |text: &str| {
            let words: Vec<String> = text.split(' ').map(Into::into).collect();
            command(&words)
        };
        assert_eq!(said("gh pr list"), "gh pr list");
        assert_eq!(
            said("/nix/store/x/bin/.gh-wrapped pr merge 12 --squash -R sam/shop"),
            "gh pr merge 12 -R sam/shop"
        );
        assert_eq!(
            said("gh secret set KEY --body hunter2 --repo=sam/shop"),
            "gh secret set KEY -R sam/shop"
        );
        assert_eq!(said("curl -H Authorization:x"), "curl");
        assert_eq!(command(&[]), "");
    }
}
