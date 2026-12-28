//! One request over the socket of the print service, and its answer. HTTP, but only what CUPS says and only on this computer.

use crate::Trouble;
use crate::ipp::{Message, Reader};
use std::path::Path;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Take};
use tokio::net::UnixStream;

/// A list of a hundred printers has less than 1 MB.
const LARGEST: u64 = 16 << 20;
/// A line of the head.
const LINE: usize = 8 << 10;

/// Asks, and tells about everything that has arrived so far whenever there is more.
pub async fn ask(
    socket: &Path,
    user: &str,
    path: &str,
    request: &Message,
    document: &[u8],
    mut so_far: impl FnMut(&Message) + Send,
) -> Result<Message, Trouble> {
    let stream = UnixStream::connect(socket).await.map_err(|error| {
        tracing::debug!("the print service can't be reached: {error}");
        Trouble::Gone
    })?;
    let lost = |error: std::io::Error| {
        tracing::warn!("the print service broke off: {error}");
        Trouble::Unreadable
    };
    let body = request.write();
    // The kernel tells CUPS who is at the other end. The name only says that this is what should count.
    let head = format!(
        "POST {path} HTTP/1.1\r\nHost: localhost\r\nUser-Agent: Doma\r\nContent-Type: application/ipp\r\n\
         Content-Length: {}\r\nAuthorization: PeerCred {user}\r\nConnection: close\r\n\r\n",
        body.len() + document.len()
    );
    let (read, mut write) = stream.into_split();
    let send = async {
        write.write_all(head.as_bytes()).await?;
        write.write_all(&body).await?;
        write.write_all(document).await
    };
    let mut from = BufReader::new(read.take(LARGEST));
    let receive = async {
        // "100 Continue" may come first.
        loop {
            let (status, length) = head_of(&mut from).await?;
            match status {
                100..200 => {}
                200 => return body_of(&mut from, length, &mut so_far).await,
                401 | 403 => return Err(Trouble::NotAllowed),
                _ => {
                    tracing::warn!("the print service said {status}");
                    return Err(Trouble::Unreadable);
                }
            }
        }
    };
    // It may answer before it has read everything, when it doesn't want the rest.
    tokio::pin!(receive);
    tokio::select! {
        answer = &mut receive => answer,
        sent = send => {
            if let Err(error) = sent {
                tracing::debug!("not everything was sent: {error}");
            }
            receive.await
        }
    }
    .inspect_err(|trouble| {
        if *trouble == Trouble::Unreadable {
            lost(std::io::ErrorKind::InvalidData.into());
        }
    })
}

type Answer = BufReader<Take<tokio::net::unix::OwnedReadHalf>>;

async fn line(from: &mut Answer) -> Result<String, Trouble> {
    let mut line = Vec::new();
    let mut part = from.take(LINE as u64);
    let read = part.read_until(b'\n', &mut line).await;
    if read.is_err() || line.pop() != Some(b'\n') {
        return Err(Trouble::Unreadable);
    }
    Ok(String::from_utf8_lossy(&line).trim_end().to_owned())
}

/// How long the answer is. `None` if it comes in chunks.
async fn head_of(from: &mut Answer) -> Result<(u16, Option<u64>), Trouble> {
    let first = line(from).await?;
    let mut words = first.split(' ');
    let status = words
        .next()
        .filter(|word| word.starts_with("HTTP/1."))
        .and_then(|_| words.next()?.parse().ok())
        .ok_or(Trouble::Unreadable)?;
    let mut length = Some(0);
    for _ in 0..100 {
        let next = line(from).await?;
        let Some((name, value)) = next.split_once(':') else {
            return match next.is_empty() {
                true => Ok((status, length)),
                false => Err(Trouble::Unreadable),
            };
        };
        let value = value.trim();
        if name.eq_ignore_ascii_case("content-length") {
            length = Some(value.parse().map_err(|_| Trouble::Unreadable)?);
        } else if name.eq_ignore_ascii_case("transfer-encoding") {
            length = None;
        }
    }
    Err(Trouble::Unreadable)
}

async fn body_of(
    from: &mut Answer,
    length: Option<u64>,
    so_far: &mut (impl FnMut(&Message) + Send),
) -> Result<Message, Trouble> {
    let mut reader = Reader::default();
    let mut bytes = vec![0; 32 << 10];
    let mut left = length.unwrap_or(0);
    loop {
        if left == 0 {
            // A chunk begins with how long it is, and the last one is empty.
            left = match length {
                Some(_) => 0,
                None => {
                    let size = line(from).await?;
                    let size = size.split(';').next().unwrap_or_default().trim();
                    u64::from_str_radix(size, 16).map_err(|_| Trouble::Unreadable)?
                }
            };
            if left == 0 {
                return reader.finish().map_err(|_| Trouble::Unreadable);
            }
        }
        let most = bytes.len().min(usize::try_from(left).unwrap_or(usize::MAX));
        let read = from.read(&mut bytes[..most]).await;
        let read = read.ok().filter(|read| *read > 0);
        let read = read.ok_or(Trouble::Unreadable)?;
        left -= read as u64;
        reader
            .read(&bytes[..read])
            .map_err(|_| Trouble::Unreadable)?;
        if let Some(message) = reader.so_far() {
            so_far(message);
        }
        if left == 0 && length.is_none() && !line(from).await?.is_empty() {
            return Err(Trouble::Unreadable);
        }
    }
}
