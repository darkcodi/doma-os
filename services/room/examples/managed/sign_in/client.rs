//! Fixed offline app and browser responses. The same private, sequenced
//! launch channel carries the fixture's requests and status for each child.
use super::{APP, LINK, START, WEB, profile};
use anyhow::{Result, ensure};
use rustix::{
    io::Errno,
    net::{
        AddressFamily, RecvFlags, SendFlags, SocketFlags, SocketType, connect, recv, send,
        socket_with,
    },
};
use std::{
    net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream},
    os::fd::{AsFd, AsRawFd, FromRawFd},
};

const REQUEST: &[u8] = b"GET /return?code=fixture&state=two HTTP/1.0\r\n\r\n";
const REPLY: &[u8] = b"HTTP/1.0 200 OK\r\nContent-Length: 2\r\n\r\nOK";

fn receive(socket: &impl AsFd, expected: &[u8]) -> Result<()> {
    let mut bytes = [0; 128];
    let (n, _) = recv(socket, &mut bytes[..expected.len()], RecvFlags::WAITALL)?;
    ensure!(&bytes[..n] == expected);
    Ok(())
}

fn write(socket: &impl AsFd, data: &[u8]) -> Result<()> {
    ensure!(send(socket, data, SendFlags::NOSIGNAL)? == data.len());
    Ok(())
}

pub fn worker(role: &str, app: &str) -> Result<()> {
    let line = std::io::stdin();
    let result = (|| -> Result<()> {
        let (own, other) = if role == "browser" {
            (WEB, app)
        } else {
            (app, WEB)
        };
        let home = std::env::current_dir()?;
        ensure!(std::env::var_os("HOME").as_deref() == Some(home.as_os_str()));
        profile::worker(&home, own)?;
        ensure!(std::fs::read_to_string(profile::session(&home, own))? == own);
        let denied = profile::session(&home, other);
        ensure!(std::fs::read(&denied).unwrap_err().kind() == std::io::ErrorKind::PermissionDenied);
        ensure!(
            std::fs::OpenOptions::new()
                .write(true)
                .open(&denied)
                .unwrap_err()
                .kind()
                == std::io::ErrorKind::PermissionDenied
        );
        ensure!(std::env::var_os("WAYLAND_SOCKET").is_some());
        let display = wayland_client::Connection::connect_to_env()?;
        display.roundtrip()?;
        match role {
            "browser" => browser(&line),
            number => caller(&line, number.parse()?),
        }
    })();
    if let Err(error) = &result {
        let _ = write(&line, format!("fixture: {error:#}").as_bytes());
    }
    result
}

fn caller(line: &impl AsFd, slot: i32) -> Result<()> {
    ensure!(slot >= 3);
    // SAFETY: trusted launch setup passed ownership of this one descriptor
    // through exec, separately from the status socket and standard output.
    let listener = unsafe { TcpListener::from_raw_fd(slot) };
    ensure!(listener.local_addr()?.ip() == Ipv4Addr::LOCALHOST);
    ensure!(rustix::net::listen(&listener, 1) == Err(Errno::PERM));
    write(line, b"r")?;
    receive(line, LINK)?;
    write(line, b"l")?;
    let (stream, _) = listener.accept()?;
    receive(&stream, REQUEST)?;
    write(&stream, REPLY)?;
    write(line, b"y")?;
    // Leave the connection open during revocation.
    receive(line, b"unexpected")?;
    anyhow::bail!("Only a kill on revocation counts")
}

fn browser(line: &impl AsFd) -> Result<()> {
    write(line, b"r")?;
    receive(line, format!("{START}{APP}").as_bytes())?;
    write(line, b"a")?;
    write(line, LINK)?;
    let mut active = None;
    let mut bytes = [0; 256];
    loop {
        let (n, _) = recv(line, &mut bytes, RecvFlags::empty())?;
        if n == 2 {
            blocked(u16::from_be_bytes([bytes[0], bytes[1]]))?;
            write(line, b"n")?;
            continue;
        }
        let url = std::str::from_utf8(&bytes[..n])?;
        let Some(port) = url
            .strip_prefix(START)
            .and_then(|url| url.strip_prefix("http://127.0.0.1:"))
            .and_then(|url| url.strip_suffix("/return"))
        else {
            anyhow::bail!("unexpected return address")
        };
        ensure!(active.is_none());
        write(line, b"a")?;
        let stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port.parse()?))?;
        write(&stream, REQUEST)?;
        receive(&stream, REPLY)?;
        active = Some(stream);
        write(line, b"y")?;
    }
}

// A failed syscall is not evidence of a blocked packet. Demand a real
// nonblocking connect, then wait for the kernel's completion event.
fn blocked(port: u16) -> Result<()> {
    let socket = socket_with(
        AddressFamily::INET,
        SocketType::STREAM,
        SocketFlags::NONBLOCK | SocketFlags::CLOEXEC,
        None,
    )?;
    let address = SocketAddrV4::new(Ipv4Addr::LOCALHOST, port);
    ensure!(connect(&socket, &address) == Err(Errno::INPROGRESS));
    let mut event = libc::pollfd {
        fd: socket.as_raw_fd(),
        events: libc::POLLOUT,
        revents: 0,
    };
    // SAFETY: the array has one writable entry and the socket stays open.
    ensure!(unsafe { libc::poll(&mut event, 1, 150) } == 0);
    Ok(())
}
