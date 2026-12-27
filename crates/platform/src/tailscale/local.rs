//! Requests to tailscaled on its socket.
//!
//! It speaks HTTP. Asked with version 1.0, it sends its answers in one piece and hangs up at the end, so this needs no
//! library for it. That goes for the stream of changes, too, which only ends with tailscaled.

use super::not_running;
use crate::Error;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::net::unix::OwnedReadHalf;
use tokio::sync::watch;

/// Longer heads and explanations are broken.
const MOST: u64 = 64 << 10;

#[derive(Debug, Clone)]
pub(super) struct Local {
    pub socket: PathBuf,
    pub patience: Duration,
}

/// Why a request failed, before anybody put it into words.
#[derive(Debug)]
pub(super) enum Fault {
    /// Nobody is there, or the connection broke off.
    Gone(std::io::Error),
    Late,
    /// It said no, with the number that HTTP has for that.
    No(u16, String),
}

impl From<std::io::Error> for Fault {
    fn from(error: std::io::Error) -> Fault {
        Fault::Gone(error)
    }
}

impl Fault {
    /// Whether this account may not do it.
    pub fn denied(&self) -> bool {
        matches!(self, Fault::No(403, _))
    }

    /// `doing` completes "Doma can't …".
    pub fn explain(self, doing: &str) -> Error {
        match self {
            Fault::Gone(_) => not_running(),
            Fault::Late => Error::Timeout(format!(
                "Tailscale gave no answer when asked to {doing}. Look whether it worked, and try again if not."
            )),
            Fault::No(403, _) => Error::Denied(format!("Your account isn't allowed to {doing}.")),
            Fault::No(code, text) => {
                let text = match text.trim().trim_end_matches('.') {
                    "" => format!("error {code}"),
                    text => text.to_owned(),
                };
                Error::Failed(format!("Doma can't {doing}. Tailscale says: {text}."))
            }
        }
    }
}

/// The beginning of an answer. The rest is still to be read.
pub(super) struct Answer {
    pub rest: BufReader<OwnedReadHalf>,
    /// How long it is, if tailscaled knows.
    pub length: Option<u64>,
    /// Closing this side would end the request.
    _open: tokio::net::unix::OwnedWriteHalf,
}

type Outcome<T> = std::result::Result<T, Fault>;

impl Local {
    /// Asks and waits for the whole answer, up to the deadline.
    pub async fn ask(&self, method: &str, path: &str, body: &[u8]) -> Outcome<Vec<u8>> {
        self.in_time(async { whole(self.open(method, path, body).await?).await })
            .await
    }

    pub async fn in_time<T>(&self, work: impl Future<Output = Outcome<T>>) -> Outcome<T> {
        let work = tokio::time::timeout(self.patience, work).await;
        work.unwrap_or(Err(Fault::Late))
    }

    /// Asks, and waits for the beginning of the answer as long as it takes.
    pub async fn open(&self, method: &str, path: &str, body: &[u8]) -> Outcome<Answer> {
        let (rest, mut open) = self.connect(method, path, body.len() as u64).await?;
        // It may have said no already, without reading this. Its answer is there then.
        let _ = open.write_all(body).await;
        begun(rest, open).await
    }

    /// Sends something long, and says how much of it is on its way.
    pub async fn put(
        &self,
        path: &str,
        mut from: impl AsyncRead + Unpin,
        size: u64,
        sent: &watch::Sender<u64>,
    ) -> Outcome<()> {
        let (rest, mut open) = self.connect("PUT", path, size).await?;
        let mut buffer = vec![0; 128 << 10];
        let mut done = 0;
        while done < size {
            let most = buffer
                .len()
                .min((size - done).try_into().unwrap_or(usize::MAX));
            let read = from.read(&mut buffer[..most]).await?;
            if read == 0 {
                let why = "the file became shorter while it was being sent";
                return Err(Fault::No(0, why.into()));
            }
            // If it doesn't want the rest, its answer says why.
            if open.write_all(&buffer[..read]).await.is_err() {
                break;
            }
            done += read as u64;
            sent.send_replace(done);
        }
        whole(begun(rest, open).await?).await?;
        Ok(())
    }

    async fn connect(
        &self,
        method: &str,
        path: &str,
        length: u64,
    ) -> std::io::Result<(OwnedReadHalf, tokio::net::unix::OwnedWriteHalf)> {
        let (rest, mut open) = UnixStream::connect(&self.socket).await?.into_split();
        let head = format!(
            "{method} /localapi/v0/{path} HTTP/1.0\r\nHost: local-tailscaled.sock\r\nContent-Length: {length}\r\n\r\n"
        );
        open.write_all(head.as_bytes()).await?;
        Ok((rest, open))
    }
}

async fn begun(rest: OwnedReadHalf, open: tokio::net::unix::OwnedWriteHalf) -> Outcome<Answer> {
    let mut rest = BufReader::new(rest);
    let mut head = (&mut rest).take(MOST);
    let mut line = String::new();
    head.read_line(&mut line).await?;
    // `HTTP/1.0 200 OK`
    let code = line.split(' ').nth(1).and_then(|code| code.parse().ok());
    let code: u16 = code.ok_or_else(|| std::io::Error::from(std::io::ErrorKind::InvalidData))?;
    let mut length = None;
    loop {
        line.clear();
        if head.read_line(&mut line).await? == 0 {
            return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into());
        }
        match line.trim_end().split_once(':') {
            None => break,
            Some((name, value)) if name.eq_ignore_ascii_case("content-length") => {
                length = value.trim().parse().ok();
            }
            Some(_) => {}
        }
    }
    let mut answer = Answer {
        rest,
        length,
        _open: open,
    };
    if (200..300).contains(&code) {
        return Ok(answer);
    }
    let mut text = Vec::new();
    // What there is of it is better than nothing.
    let _ = (&mut answer.rest).take(MOST).read_to_end(&mut text).await;
    let text = crate::text::shown(text.trim_ascii());
    // Some come as `{"Error":"…"}`.
    let said = serde_json::from_str::<serde_json::Value>(&text).ok();
    let said = said.and_then(|said| Some(said.get("Error")?.as_str()?.to_owned()));
    Err(Fault::No(code, said.unwrap_or(text)))
}

pub(super) async fn whole(mut answer: Answer) -> Outcome<Vec<u8>> {
    let mut all = Vec::new();
    answer.rest.read_to_end(&mut all).await?;
    match answer.length {
        Some(length) if length != all.len() as u64 => {
            Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into())
        }
        _ => Ok(all),
    }
}

/// Puts the rest of an answer into a new file, and only returns once the drive has it.
pub(super) async fn save(mut answer: Answer, to: &Path) -> std::io::Result<()> {
    let mut file = tokio::fs::File::create_new(to).await?;
    let size = tokio::io::copy_buf(&mut answer.rest, &mut file).await?;
    if answer.length.is_some_and(|length| length != size) {
        let why = "the connection to Tailscale broke off";
        return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, why));
    }
    file.sync_all().await
}

/// A name as a part of an address, such as `Caf%C3%A9.txt`.
pub(super) fn escaped(name: &str) -> String {
    name.bytes()
        .map(|byte| match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'~' => {
                (byte as char).to_string()
            }
            // Also dots, or `..` would be a way out.
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::UnixListener;

    /// As tailscaled does it for whoever isn't its operator.
    #[tokio::test]
    async fn hears_a_refusal_that_comes_before_everything_is_sent() {
        let folder = tempfile::tempdir().unwrap();
        let local = Local {
            socket: folder.path().join("socket"),
            patience: Duration::from_secs(20),
        };
        let listener = UnixListener::bind(&local.socket).unwrap();
        let server = async {
            for _ in 0..2 {
                let (mut client, _) = listener.accept().await.unwrap();
                let mut head = [0; 32];
                client.read_exact(&mut head).await.unwrap();
                let answer = b"HTTP/1.0 403 Forbidden\r\n\r\naccess denied\n";
                client.write_all(answer).await.unwrap();
            }
        };
        // More than fits into a socket.
        let long = vec![b' '; 4 << 20];
        let client = async {
            let answer = local.ask("POST", "start", &long).await;
            assert!(answer.as_ref().is_err_and(Fault::denied), "{answer:?}");
            let (sent, _) = watch::channel(0);
            let answer = local.put("file-put/x/y", &long[..], 4 << 20, &sent).await;
            assert!(answer.as_ref().is_err_and(Fault::denied), "{answer:?}");
        };
        tokio::join!(server, client);
    }
}
