//! Through the proxy of a company, if the profile names one (`network.proxy`). Only a tunnel: the proxy sees the name of the server, and the
//! encryption goes past it.

use std::io::{self, BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;
use zeroize::Zeroizing;

const PATIENCE: Duration = Duration::from_secs(20);

#[derive(Clone)]
pub struct Proxy {
    /// `proxy.example:3128`
    server: String,
    /// `name:password`, as the header has it.
    sign_in: Option<Zeroizing<String>>,
    /// These are reached without it.
    not_for: Vec<String>,
}

impl Proxy {
    /// From `https_proxy` and `no_proxy`, which every program goes by. A word that nobody understands is an error: the network would be
    /// another one than the owner wants.
    pub fn from_environment() -> io::Result<Option<Proxy>> {
        let said = |name: &str| {
            let said = [name.to_owned(), name.to_uppercase()];
            let mut said = said.iter().filter_map(|name| std::env::var(name).ok());
            said.find(|text| !text.is_empty())
        };
        let Some(address) = said("https_proxy").or_else(|| said("all_proxy")) else {
            return Ok(None);
        };
        let not_for = said("no_proxy").unwrap_or_default();
        let proxy = Proxy::parse(&address, &not_for);
        proxy.map(Some).ok_or_else(|| {
            io::Error::new(
                ErrorKind::InvalidInput,
                "Doma Keys only knows proxies that begin with http://.",
            )
        })
    }

    fn parse(address: &str, not_for: &str) -> Option<Proxy> {
        let rest = match address.split_once("://") {
            Some(("http", rest)) => rest,
            Some(_) => return None,
            None => address,
        };
        let rest = rest.split('/').next()?;
        let (sign_in, server) = match rest.rsplit_once('@') {
            Some((sign_in, server)) => (Some(plain(sign_in)?), server),
            None => (None, rest),
        };
        let port = server.rsplit_once(':').map(|(_, port)| port);
        let has_port = port.is_some_and(|port| port.parse::<u16>().is_ok());
        let server = match has_port {
            true => server.to_owned(),
            false => format!("{server}:80"),
        };
        let not_for = not_for.split([',', ' ']).map(|name| {
            let name = name.trim().trim_start_matches("*.");
            name.trim_start_matches('.').to_ascii_lowercase()
        });
        (!server.starts_with(':')).then(|| Proxy {
            server,
            sign_in,
            not_for: not_for.filter(|name| !name.is_empty()).collect(),
        })
    }

    pub fn is_for(&self, host: &str) -> bool {
        !self.not_for.iter().any(|name| {
            let below = host.strip_suffix(name.as_str());
            name == "*" || below.is_some_and(|below| below.is_empty() || below.ends_with('.'))
        })
    }

    /// A connection that ends at port 443 of this server.
    pub fn connect(&self, host: &str) -> io::Result<TcpStream> {
        let mut found = self.server.to_socket_addrs()?;
        let connect = |address| TcpStream::connect_timeout(&address, PATIENCE / 2).ok();
        let stream = found.find_map(connect).ok_or(ErrorKind::HostUnreachable)?;
        stream.set_read_timeout(Some(PATIENCE))?;
        let mut ask = Zeroizing::new(format!(
            "CONNECT {host}:443 HTTP/1.1\r\nhost: {host}:443\r\n"
        ));
        if let Some(sign_in) = &self.sign_in {
            ask.push_str("proxy-authorization: Basic ");
            ask.push_str(&base64(sign_in));
            ask.push_str("\r\n");
        }
        ask.push_str("\r\n");
        (&stream).write_all(ask.as_bytes())?;
        // Byte by byte: what comes after its answer belongs to the encryption.
        let mut answer = Vec::new();
        let mut from = BufReader::with_capacity(1, &stream).take(16 * 1024);
        while !answer.ends_with(b"\r\n\r\n") {
            if from.read_until(b'\n', &mut answer)? == 0 {
                return Err(ErrorKind::UnexpectedEof.into());
            }
        }
        let answer = String::from_utf8_lossy(&answer);
        let is_yes = answer
            .split(' ')
            .nth(1)
            .is_some_and(|code| code.len() == 3 && code.starts_with('2'));
        stream.set_read_timeout(None)?;
        match is_yes {
            true => Ok(stream),
            false => Err(ErrorKind::ConnectionRefused.into()),
        }
    }
}

fn base64(text: &str) -> Zeroizing<String> {
    use base64::Engine;
    Zeroizing::new(base64::prelude::BASE64_STANDARD.encode(text))
}

/// `%40` is an `@` in an address.
fn plain(text: &str) -> Option<Zeroizing<String>> {
    let mut out = Zeroizing::new(Vec::with_capacity(text.len()));
    let mut bytes = text.bytes();
    while let Some(byte) = bytes.next() {
        out.push(match byte {
            b'%' => {
                let mut digit = || char::from(bytes.next()?).to_digit(16);
                (digit()? * 16 + digit()?) as u8
            }
            byte => byte,
        });
    }
    let text = std::str::from_utf8(&out).ok()?;
    Some(Zeroizing::new(text.into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn a_proxy_is_an_address_and_who_does_without_it() {
        let proxy = Proxy::parse(
            "http://sam:a%40b@proxy.example:3128/",
            "localhost, .work.example",
        );
        let proxy = proxy.unwrap();
        assert_eq!(proxy.server, "proxy.example:3128");
        assert_eq!(proxy.sign_in.as_ref().unwrap().as_str(), "sam:a@b");
        assert!(proxy.is_for("api.github.com") && proxy.is_for("network.example"));
        assert!(!proxy.is_for("github.work.example") && !proxy.is_for("work.example"));
        assert_eq!(Proxy::parse("proxy", "").unwrap().server, "proxy:80");
        assert!(!Proxy::parse("proxy", "*").unwrap().is_for("api.github.com"));
        for odd in [
            "socks5://proxy:1080",
            "https://proxy",
            "http://:80",
            "http://a%zz@b",
        ] {
            assert!(Proxy::parse(odd, "").is_none(), "{odd}");
        }
    }

    #[test]
    fn what_comes_after_its_answer_stays_where_it_is() {
        for (answer, works) in [
            (
                "HTTP/1.1 200 Connection established\r\nVia: a\r\n\r\n",
                true,
            ),
            ("HTTP/1.1 407 Proxy Authentication Required\r\n\r\n", false),
            ("nonsense", false),
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let server = listener.local_addr().unwrap().to_string();
            let proxy = Proxy::parse(&format!("http://sam:x@{server}"), "").unwrap();
            std::thread::scope(|scope| {
                let there = scope.spawn(move || {
                    let (stream, _) = listener.accept().unwrap();
                    let mut asked = String::new();
                    let mut lines = BufReader::new(&stream);
                    while !asked.ends_with("\r\n\r\n") {
                        lines.read_line(&mut asked).unwrap();
                    }
                    (&stream)
                        .write_all(format!("{answer}hello").as_bytes())
                        .unwrap();
                    asked
                });
                let stream = proxy.connect("api.github.com");
                let asked = there.join().unwrap();
                assert!(asked.starts_with("CONNECT api.github.com:443 HTTP/1.1\r\n"));
                assert!(asked.contains("proxy-authorization: Basic c2FtOng=\r\n"));
                assert_eq!(stream.is_ok(), works, "{answer}");
                if let Ok(mut stream) = stream {
                    let mut rest = String::new();
                    stream.read_to_string(&mut rest).unwrap();
                    assert_eq!(rest, "hello");
                }
            });
        }
    }
}
