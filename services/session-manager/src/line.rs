//! The connection to the session bus. It goes on when another session manager takes over in this process: nobody on the bus sees
//! the session go away, and whoever waits for an answer gets it.

use crate::bus;
use crate::surroundings::{PATIENCE, within};
use anyhow::{Context, Result, bail};
use std::io;
use std::net::Shutdown;
use std::os::fd::OwnedFd;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixStream};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream as Stream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use zbus::address::transport::{Transport, UnixSocket};
use zbus::connection::Builder;
use zbus::connection::socket::{ReadHalf, Socket, Split, WriteHalf};
use zbus::export::async_trait::async_trait;
use zbus::{Address, Connection};

/// The connection, and its socket a second time, to hand it on. `None` if the bus isn't at a plain socket.
pub type Line = (Connection, Option<OwnedFd>);

/// Offers `os.doma.Session1` on the session bus, or on the one at `address`.
pub async fn open(address: Option<&str>, service: bus::Session) -> Result<Line> {
    let connect = async {
        let address = match address {
            Some(address) => Address::try_from(address)?,
            None => Address::session()?,
        };
        let stream = socket_at(&address);
        let socket = stream.as_ref().and_then(|stream| stream.try_clone().ok());
        let builder = match stream {
            Some(stream) => Builder::unix_stream(stream),
            None => Builder::address(address),
        };
        let connection = named(builder, service).build().await?;
        zbus::Result::Ok((connection, socket.map(OwnedFd::from)))
    };
    match tokio::time::timeout(PATIENCE, connect).await {
        Ok(Ok(line)) => Ok(line),
        Ok(Err(zbus::Error::NameTaken)) => {
            bail!("Another Doma session is running already on this message bus.")
        }
        Ok(Err(e)) => Err(e).context("The session can't use the message bus."),
        Err(_) => bail!("The message bus doesn't answer."),
    }
}

/// Goes on with the connection of the session manager before. If that doesn't work, there is a new one, and whoever waits for
/// an answer hears that it won't come.
pub async fn go_on(
    socket: Option<OwnedFd>,
    guid: &str,
    address: Option<&str>,
    service: bus::Session,
) -> Result<Line> {
    if let Some(socket) = socket {
        let old = socket.try_clone().map(UnixStream::from);
        match same(socket, guid, service.clone()).await {
            Ok(line) => return Ok(line),
            Err(e) => tracing::warn!("the connection to the message bus is a new one: {e:#}"),
        }
        // It has the name for as long as it is open, and there is another copy of it for the way back.
        if let Ok(old) = old {
            let _ = old.shutdown(Shutdown::Both);
        }
    }
    // The bus may need a moment to notice that the old one is gone.
    let mut tries = 0;
    loop {
        match open(address, service.clone()).await {
            Err(_) if tries < 20 => tries += 1,
            other => return other,
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn same(socket: OwnedFd, guid: &str, service: bus::Session) -> Result<Line> {
    let stream = UnixStream::from(socket);
    let again = stream.try_clone()?;
    stream.set_nonblocking(true)?;
    let builder = Builder::authenticated_socket(Carried(Stream::from_std(stream)?), guid);
    // The bus is asked for the name, and says that it is ours already. So this also shows that it answers.
    let connection = within(PATIENCE, named(builder, service).build()).await?;
    Ok((connection, Some(again.into())))
}

fn named(builder: Builder<'_>, service: bus::Session) -> Builder<'_> {
    let name = doma_bus::SESSION;
    builder
        .serve_at(name.path, service)
        .name(name.bus)
        .allow_name_replacements(false)
        .replace_existing_names(false)
}

fn socket_at(address: &Address) -> Option<UnixStream> {
    let Transport::Unix(unix) = address.transport() else {
        return None;
    };
    match unix.path() {
        UnixSocket::File(path) => UnixStream::connect(path).ok(),
        UnixSocket::Abstract(name) => {
            let name = SocketAddr::from_abstract_name(name.as_encoded_bytes()).ok()?;
            UnixStream::connect_addr(&name).ok()
        }
        _ => None,
    }
}

/// A connection on which both sides know each other already. It passes no descriptors, and the session needs none here.
#[derive(Debug)]
struct Carried(Stream);

impl Socket for Carried {
    type ReadHalf = Reads;
    type WriteHalf = Writes;

    fn split(self) -> Split<Reads, Writes> {
        let (read, write) = self.0.into_split();
        Split::new(Reads(read), Writes(Some(write)))
    }
}

#[derive(Debug)]
struct Reads(OwnedReadHalf);

#[async_trait]
impl ReadHalf for Reads {
    async fn recvmsg(&mut self, buffer: &mut [u8]) -> io::Result<(usize, Vec<OwnedFd>)> {
        Ok((self.0.read(buffer).await?, Vec::new()))
    }
}

#[derive(Debug)]
struct Writes(Option<OwnedWriteHalf>);

impl Drop for Writes {
    /// Without a word to the bus, because the session manager before may still go on here.
    fn drop(&mut self) {
        if let Some(half) = self.0.take() {
            half.forget();
        }
    }
}

#[async_trait]
impl WriteHalf for Writes {
    async fn sendmsg(
        &mut self,
        buffer: &[u8],
        _descriptors: &[std::os::fd::BorrowedFd<'_>],
    ) -> io::Result<usize> {
        match &mut self.0 {
            Some(half) => half.write(buffer).await,
            None => Err(io::ErrorKind::NotConnected.into()),
        }
    }

    async fn close(&mut self) -> io::Result<()> {
        match &mut self.0 {
            Some(half) => half.shutdown().await,
            None => Ok(()),
        }
    }
}
