//! The app gets only the checked app link over its private launch channel,
//! or the actual HTTP request on its reserved descriptor.
use super::{LINK, RETURN, Test, running};
use anyhow::{Result, ensure};
use doma_launch_proof::registered;
use doma_room::workflow::sign_in::Handoff;
use rustix::net::{RecvFlags, SendFlags, recv, send};
use std::{
    io::{self, Read, Write},
    net::{Shutdown, TcpListener},
    os::{
        fd::{AsFd, BorrowedFd, FromRawFd},
        unix::net::UnixStream,
    },
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixDatagram,
};

pub fn handler(link: &str) -> Result<()> {
    ensure!(link.len() < 256);
    let mut stream = UnixStream::connect(RETURN)?;
    stream.write_all(link.as_bytes())?;
    stream.shutdown(Shutdown::Write)?;
    let mut ack = [0; 1];
    stream.read_exact(&mut ack)?;
    ensure!(ack == [1]);
    Ok(())
}

fn write(fd: &impl AsFd, bytes: &[u8]) -> Result<()> {
    ensure!(send(fd, bytes, SendFlags::NOSIGNAL)? == bytes.len());
    Ok(())
}

pub fn caller(slot: i32) -> Result<()> {
    let line = io::stdin();
    write(&line, b"r")?;
    let mut buffer = [0; 256];
    if slot == 0 {
        let (n, _) = recv(&line, &mut buffer, RecvFlags::empty())?;
        ensure!(buffer[..n].starts_with(LINK.as_bytes()));
        write(&line, &buffer[..n])?;
    } else {
        ensure!(slot >= 3);
        // SAFETY: the trusted launcher reserved this descriptor for the
        // listener in this child before exec, as in the paired worker.
        let listener = unsafe { TcpListener::from_raw_fd(slot) };
        let (connection, from) = listener.accept()?;
        ensure!(from.ip().is_loopback());
        for i in 0..buffer.len() {
            ensure!(recv(&connection, &mut buffer[i..=i], RecvFlags::empty())?.0 == 1);
            if buffer[i] == b'\n' {
                write(
                    &connection,
                    b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n",
                )?;
                write(&line, &buffer[..=i])?;
                break;
            }
        }
    }
    recv(&line, &mut buffer, RecvFlags::empty())?;
    anyhow::bail!("Only a kill from the launcher ends the caller")
}

impl Test<'_> {
    pub(super) async fn receive(
        &self,
        handoff: &Handoff<'_>,
        peer: BorrowedFd<'_>,
        line: &UnixDatagram,
        http: bool,
        response: &str,
    ) -> Result<()> {
        let expected = if http {
            format!("GET /callback{response} HTTP/1.1\r\n")
        } else {
            let (mut handler, _) = self.incoming.accept().await?;
            let held = doma_who::other_end(handler.as_fd())?;
            let pid = handler
                .peer_cred()?
                .pid()
                .ok_or_else(|| io::Error::from(io::ErrorKind::PermissionDenied))?;
            let pin = self.caller.for_app(&self.app)?;
            running(pid, held.as_fd(), handoff.browser, pin)?;
            let mut bytes = Vec::new();
            (&mut handler).take(256).read_to_end(&mut bytes).await?;
            let link = format!("{LINK}{response}");
            ensure!(bytes == link.as_bytes());
            running(pid, held.as_fd(), handoff.browser, pin)?;
            ensure!(registered(peer)?.as_ref() == Some(handoff.caller));
            line.send(&bytes).await?;
            handler.write_all(&[1]).await?;
            link
        };
        let mut buffer = [0; 256];
        let n = line.recv(&mut buffer).await?;
        ensure!(&buffer[..n] == expected.as_bytes());
        Ok(())
    }
}
