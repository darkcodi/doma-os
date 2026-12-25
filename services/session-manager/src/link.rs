//! Lines of JSON from and to another program, without ever waiting for it.

use crate::handover::LONGEST_LINE;
use rustix::fs::{OFlags, fcntl_getfl, fcntl_setfl};
use rustix::net::{AddressFamily, SocketAddrUnix, SocketFlags, SocketType};
use std::io;
use std::os::fd::OwnedFd;
use std::path::Path;
use std::sync::Arc;
use tokio::io::unix::AsyncFd;
use tokio::sync::{Notify, mpsc};
use tokio::task::AbortHandle;

/// The reading end. It only says that there is something to read. The session reads it when it handles the program, so that
/// whatever a program wrote is known before its end is.
#[derive(Debug)]
pub struct Lines {
    fd: Arc<AsyncFd<OwnedFd>>,
    buffer: Vec<u8>,
    /// The line that is arriving is longer than allowed.
    skipping: bool,
    ended: bool,
    more: Arc<Notify>,
    waiter: AbortHandle,
}

impl Lines {
    /// `readable` is called whenever there is something new, and then not again until [`Lines::read`] has taken it.
    pub fn new(fd: OwnedFd, readable: impl Fn() + Send + 'static) -> io::Result<Self> {
        fcntl_setfl(&fd, fcntl_getfl(&fd)? | OFlags::NONBLOCK)?;
        // SAFETY: the descriptor belongs to the `AsyncFd` from here on. An `OwnedFd` always names the same one, and closes it
        // only when it is dropped, which is after the `AsyncFd` has taken it off the reactor.
        let fd = Arc::new(unsafe { AsyncFd::register(fd) }?);
        let more = Arc::new(Notify::new());
        let waiter = tokio::spawn({
            let (fd, more) = (fd.clone(), more.clone());
            async move {
                loop {
                    let Ok(guard) = fd.readable().await else {
                        return;
                    };
                    drop(guard);
                    readable();
                    more.notified().await;
                }
            }
        })
        .abort_handle();
        Ok(Lines {
            fd,
            buffer: Vec::new(),
            skipping: false,
            ended: false,
            more,
            waiter,
        })
    }

    /// Every complete line that has arrived.
    pub fn read(&mut self) -> Vec<String> {
        let mut lines = Vec::new();
        let mut chunk = [0; 16 * 1024];
        while !self.ended {
            let read = self.fd.try_io(tokio::io::Interest::READABLE, |fd| {
                rustix::io::read(fd, &mut chunk).map_err(io::Error::from)
            });
            match read {
                Ok(0) => self.ended = true,
                Ok(n) => self.take(&chunk[..n], &mut lines),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    self.more.notify_one();
                    break;
                }
                Err(_) => self.ended = true,
            }
        }
        lines
    }

    fn take(&mut self, mut new: &[u8], lines: &mut Vec<String>) {
        while let Some(end) = new.iter().position(|byte| *byte == b'\n') {
            self.buffer.extend_from_slice(&new[..end]);
            new = &new[end + 1..];
            let line = std::mem::take(&mut self.buffer);
            if std::mem::take(&mut self.skipping) || line.len() > LONGEST_LINE {
                tracing::warn!("a line was too long and is ignored");
            } else if !line.iter().all(u8::is_ascii_whitespace) {
                lines.push(String::from_utf8_lossy(&line).into_owned());
            }
        }
        self.buffer.extend_from_slice(new);
        if self.buffer.len() > LONGEST_LINE {
            self.buffer.clear();
            self.skipping = true;
        }
    }
}

impl Drop for Lines {
    fn drop(&mut self) {
        self.waiter.abort();
    }
}

/// Both directions of a socket.
#[derive(Debug)]
pub struct Link {
    pub lines: Lines,
    outbox: mpsc::UnboundedSender<String>,
    writer: AbortHandle,
}

impl Link {
    /// Connects to a listening socket. Works before anyone accepts, and never waits.
    pub fn connect(path: &Path, readable: impl Fn() + Send + 'static) -> io::Result<Self> {
        let socket = rustix::net::socket_with(
            AddressFamily::UNIX,
            SocketType::STREAM,
            SocketFlags::CLOEXEC | SocketFlags::NONBLOCK,
            None,
        )?;
        rustix::net::connect(&socket, &SocketAddrUnix::new(path)?)?;
        let lines = Lines::new(socket, readable)?;
        let (outbox, mut waiting) = mpsc::unbounded_channel::<String>();
        let fd = lines.fd.clone();
        // A task of its own keeps lines whole and in order when the other side reads slowly.
        let writer = tokio::spawn(async move {
            while let Some(line) = waiting.recv().await {
                let mut rest = line.as_bytes();
                while !rest.is_empty() {
                    let written = fd
                        .async_io(tokio::io::Interest::WRITABLE, |fd| {
                            rustix::net::send(fd, rest, rustix::net::SendFlags::NOSIGNAL)
                                .map_err(io::Error::from)
                        })
                        .await;
                    match written {
                        Ok(n) => rest = &rest[n..],
                        // It has gone. How it ended is somebody else's question.
                        Err(_) => return,
                    }
                }
            }
        })
        .abort_handle();
        Ok(Link {
            lines,
            outbox,
            writer,
        })
    }

    /// Sends a line. If the other side has gone, nothing happens.
    pub fn send(&self, line: &impl serde::Serialize) {
        match serde_json::to_string(line) {
            Ok(mut text) => {
                text.push('\n');
                let _ = self.outbox.send(text);
            }
            Err(e) => tracing::error!("a line can't be written: {e}"),
        }
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.writer.abort();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixListener;

    /// Reads until `count` lines have arrived.
    async fn read(
        lines: &mut Lines,
        news: &mut mpsc::UnboundedReceiver<()>,
        count: usize,
    ) -> Vec<String> {
        let mut found = Vec::new();
        while found.len() < count {
            tokio::time::timeout(std::time::Duration::from_secs(10), news.recv())
                .await
                .expect("no line in time");
            found.extend(lines.read());
        }
        found
    }

    #[tokio::test]
    async fn lines_arrive_whole_in_order_and_also_after_the_end() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("s");
        let listener = UnixListener::bind(&path).unwrap();
        let (tell, mut news) = mpsc::unbounded_channel();
        let mut link = Link::connect(&path, move || {
            let _ = tell.send(());
        })
        .unwrap();
        // Written before anyone accepted, and more than a socket holds.
        let long = "x".repeat(600_000);
        link.send(&"first");
        link.send(&long);
        link.send(&"last");
        let expected = long.clone();
        let other = tokio::task::spawn_blocking(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap()).lines();
            assert_eq!(reader.next().unwrap().unwrap(), "\"first\"");
            assert_eq!(reader.next().unwrap().unwrap(), format!("\"{expected}\""));
            assert_eq!(reader.next().unwrap().unwrap(), "\"last\"");
            stream.write_all(b"one\n\n  \ntw").unwrap();
            stream.write_all(b"o\nthree\nunfinished").unwrap();
            // And it is gone.
        });
        assert_eq!(
            read(&mut link.lines, &mut news, 3).await,
            ["one", "two", "three"]
        );
        other.await.unwrap();
        link.send(&"nobody there");
        assert!(link.lines.read().is_empty());
    }

    #[tokio::test]
    async fn a_line_without_an_end_doesnt_fill_the_memory() {
        let (read_end, mut write_end) = std::io::pipe().unwrap();
        let (tell, mut news) = mpsc::unbounded_channel();
        let mut lines = Lines::new(read_end.into(), move || {
            let _ = tell.send(());
        })
        .unwrap();
        let writer = tokio::task::spawn_blocking(move || {
            for _ in 0..(3 * LONGEST_LINE / 1000) {
                write_end.write_all(&[b'x'; 1000]).unwrap();
            }
            write_end.write_all(b"\nshort\n").unwrap();
        });
        let mut found = Vec::new();
        while found.is_empty() {
            news.recv().await.unwrap();
            found = lines.read();
            assert!(lines.buffer.capacity() <= 4 * LONGEST_LINE);
        }
        assert_eq!(found, ["short"]);
        writer.await.unwrap();
    }
}
