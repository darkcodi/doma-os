//! `gh` without its token. With `http_unix_socket` in its settings, `gh` sends every request to a socket instead of the internet, as
//! plain HTTP. Doma adds the token, makes the connection to GitHub, and hands back what comes.
//!
//! So whoever reads the memory or the settings of `gh` finds nothing. And Doma sees each request itself: whether it only reads is
//! proven, not said.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;
use zeroize::Zeroizing;

/// What stands in the settings of `gh` instead of a token. A request with anything else brings its own token and needs none of ours.
pub const PLACEHOLDER: &str = "kept-in-doma-keys";
const LONGEST_HEAD: usize = 64 * 1024;
/// A question or change for GraphQL. Files go another way.
const LONGEST_QUERY: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub method: String,
    pub host: String,
    pub path: String,
    /// The change in GraphQL by its name there, such as `createPullRequest`.
    pub change: Option<String>,
}

impl Request {
    /// Whether nothing at GitHub is different afterwards.
    pub fn only_reads(&self) -> bool {
        matches!(self.method.as_str(), "GET" | "HEAD")
            || self.path == "/graphql" && self.change.is_none()
    }

    /// Only these two get the token. Answers of GitHub send `gh` to other computers for files, and those get none.
    fn is_for_the_api(&self) -> bool {
        matches!(self.host.as_str(), "api.github.com" | "uploads.github.com")
    }
}

pub trait Tokens {
    /// Asks the owner if needed.
    fn token(&self, request: &Request) -> Option<Zeroizing<String>>;
}

pub enum Way {
    Internet(Arc<rustls::ClientConfig>),
    /// A made-up GitHub on this computer, without encryption.
    Test(SocketAddr),
}

impl Way {
    pub fn internet() -> io::Result<Way> {
        let mut roots = rustls::RootCertStore::empty();
        roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let config = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions();
        let config = config
            .map_err(io::Error::other)?
            .with_root_certificates(roots)
            .with_no_client_auth();
        Ok(Way::Internet(Arc::new(config)))
    }

    fn connect(&self, host: &str) -> io::Result<Box<dyn Both>> {
        let stream = match self {
            Way::Test(address) => return Ok(Box::new(TcpStream::connect(address)?)),
            Way::Internet(_) => {
                // Doma doesn't open connections into the house for a program.
                let found = (host, 443)
                    .to_socket_addrs()?
                    .filter(|address| is_public(address.ip()));
                let connect =
                    |address| TcpStream::connect_timeout(&address, Duration::from_secs(10)).ok();
                found
                    .into_iter()
                    .find_map(connect)
                    .ok_or(io::ErrorKind::HostUnreachable)?
            }
        };
        let Way::Internet(config) = self else {
            unreachable!()
        };
        let name = host.to_owned().try_into().map_err(io::Error::other)?;
        let session =
            rustls::ClientConnection::new(config.clone(), name).map_err(io::Error::other)?;
        Ok(Box::new(rustls::StreamOwned::new(session, stream)))
    }
}

trait Both: Read + Write {}
impl<T: Read + Write> Both for T {}

fn is_public(address: IpAddr) -> bool {
    match address.to_canonical() {
        IpAddr::V4(v4) => {
            let is_shared = v4.octets()[0] == 100 && v4.octets()[1] & 0xc0 == 64;
            !(v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || is_shared)
        }
        IpAddr::V6(v6) => {
            !(v6.is_loopback()
                || v6.is_unique_local()
                || v6.is_unicast_link_local()
                || v6.is_unspecified())
        }
    }
}

/// One connection of `gh`, which has exactly one request.
pub fn pass_on(client: impl Read + Write, way: &Way, tokens: &dyn Tokens) -> io::Result<()> {
    let mut client = BufReader::new(client);
    let Some(head) = Head::read(&mut client)? else {
        return Ok(());
    };
    let mut request = Request {
        method: head.method.clone(),
        host: head
            .get("host")
            .unwrap_or_default()
            .trim_end_matches(":443")
            .to_lowercase(),
        path: head.path.clone(),
        change: None,
    };
    let mut query = Vec::new();
    if request.is_for_the_api() && request.path == "/graphql" {
        let length = head
            .get("content-length")
            .and_then(|length| length.trim().parse().ok());
        let Some(length) = length.filter(|length| *length <= LONGEST_QUERY) else {
            return say(
                &mut client,
                "411 Length Required",
                "Doma Keys needs to know how long this is",
            );
        };
        query.resize(length, 0);
        client.read_exact(&mut query)?;
        request.change = change(&query);
    }
    let has_placeholder = head
        .get("authorization")
        .is_some_and(|own| own.ends_with(PLACEHOLDER));
    let token = if request.is_for_the_api() && has_placeholder {
        let Some(token) = tokens.token(&request) else {
            return say(&mut client, "403 Forbidden", "Not allowed in Doma Keys");
        };
        Some(token)
    } else {
        None
    };
    let Ok(mut github) = way.connect(&request.host) else {
        return say(
            &mut client,
            "502 Bad Gateway",
            "Doma Keys couldn't reach GitHub",
        );
    };
    github.write_all(
        head.with(token.as_ref().map(|token| token.as_str()))
            .as_bytes(),
    )?;
    if !query.is_empty() {
        github.write_all(&query)?;
    } else if let Some(length) = head.get("content-length") {
        let length = length.trim().parse().map_err(io::Error::other)?;
        io::copy(&mut (&mut client).take(length), &mut github)?;
    } else if head.get("transfer-encoding").is_some() {
        copy_pieces(&mut client, &mut github)?;
    }
    github.flush()?;
    match io::copy(&mut github, client.get_mut()) {
        // Many servers just hang up without the goodbye of TLS.
        Err(end) if end.kind() == io::ErrorKind::UnexpectedEof => Ok(()),
        copied => copied.map(drop),
    }
}

struct Head {
    method: String,
    path: String,
    fields: Vec<(String, String)>,
}

impl Head {
    fn read(client: &mut impl BufRead) -> io::Result<Option<Head>> {
        let mut bytes = Vec::new();
        while !bytes.ends_with(b"\r\n\r\n") {
            let read = client
                .take((LONGEST_HEAD - bytes.len()) as u64)
                .read_until(b'\n', &mut bytes)?;
            if read == 0 {
                return if bytes.is_empty() {
                    Ok(None)
                } else {
                    Err(io::ErrorKind::InvalidData.into())
                };
            }
        }
        let mut fields = [httparse::EMPTY_HEADER; 64];
        let mut parsed = httparse::Request::new(&mut fields);
        parsed.parse(&bytes).map_err(io::Error::other)?;
        let text = |value: &[u8]| String::from_utf8_lossy(value).into_owned();
        Ok(Some(Head {
            method: parsed.method.unwrap_or_default().into(),
            path: parsed.path.unwrap_or_default().into(),
            fields: parsed
                .headers
                .iter()
                .map(|field| (field.name.to_lowercase(), text(field.value)))
                .collect(),
        }))
    }

    /// The first of that name. A second one would be a trick.
    fn get(&self, name: &str) -> Option<&str> {
        let mut found = self.fields.iter().filter(|field| field.0 == name);
        found
            .next()
            .filter(|_| found.next().is_none())
            .map(|field| field.1.as_str())
    }

    fn with(&self, token: Option<&str>) -> Zeroizing<String> {
        let mut text = Zeroizing::new(format!("{} {} HTTP/1.1\r\n", self.method, self.path));
        for (name, value) in &self.fields {
            let is_ours = name == "authorization" && value.ends_with(PLACEHOLDER);
            if !is_ours
                && !matches!(
                    name.as_str(),
                    "connection" | "proxy-authorization" | "cookie"
                )
            {
                text.push_str(&format!("{name}: {value}\r\n"));
            }
        }
        if let Some(token) = token {
            text.push_str("authorization: token ");
            text.push_str(token);
            text.push_str("\r\n");
        }
        text.push_str("connection: close\r\n\r\n");
        text
    }
}

/// A body whose length nobody says before. It ends with a piece of length 0.
fn copy_pieces(from: &mut impl BufRead, to: &mut (impl Write + ?Sized)) -> io::Result<()> {
    loop {
        let mut line = String::new();
        from.take(1024).read_line(&mut line)?;
        let size = line.split(';').next().unwrap_or_default().trim();
        let size = u64::from_str_radix(size, 16).map_err(io::Error::other)?;
        to.write_all(line.as_bytes())?;
        if size == 0 {
            return to.write_all(b"\r\n");
        }
        io::copy(&mut from.take(size + 2), to)?;
    }
}

fn say(client: &mut BufReader<impl Read + Write>, status: &str, message: &str) -> io::Result<()> {
    let body = serde_json::json!({ "message": message }).to_string();
    let head = format!(
        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\n",
        body.len()
    );
    client
        .get_mut()
        .write_all(format!("{head}connection: close\r\n\r\n{body}").as_bytes())
}

/// The name of the first change in a request for GraphQL. Whatever can't be read counts as a change, too.
fn change(body: &[u8]) -> Option<String> {
    let body: serde_json::Value = serde_json::from_slice(body).unwrap_or_default();
    let Some(query) = body["query"].as_str() else {
        return Some("something".into());
    };
    let (mut depth, mut round, mut is_change) = (0, 0, false);
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quoted = false;
    for letter in query.chars().chain([' ']) {
        if letter == '"' {
            quoted = !quoted;
        }
        if letter.is_alphanumeric() || letter == '_' {
            word.push(letter);
            continue;
        }
        if !word.is_empty() && !quoted {
            words.push((depth, round, std::mem::take(&mut word)));
        }
        word.clear();
        match letter {
            '{' if !quoted => depth += 1,
            '}' if !quoted => depth -= 1,
            '(' if !quoted => round += 1,
            ')' if !quoted => round -= 1,
            _ => {}
        }
    }
    for (depth, round, word) in words {
        match (depth, round) {
            (0, 0) if word == "mutation" => is_change = true,
            (1, 0) if is_change => return Some(word),
            _ => {}
        }
    }
    is_change.then(|| "something".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_is_told_from_a_question() {
        let change =
            |query: &str| change(serde_json::json!({ "query": query }).to_string().as_bytes());
        assert_eq!(change("query A($n: Int!) { repository { name } }"), None);
        assert_eq!(change("{ viewer { login } }"), None);
        assert_eq!(
            change(
                "mutation B($input: CreatePullRequestInput!) { createPullRequest(input: $input) { id } }"
            ),
            Some("createPullRequest".into())
        );
        assert_eq!(
            change("query A { a } mutation B { deleteRef(input: {}) { id } }"),
            Some("deleteRef".into())
        );
        assert_eq!(change("query A { a(text: \"mutation { b }\") }"), None);
        assert_eq!(super::change(b"nonsense"), Some("something".into()));
    }
}
