//! Linux NFQUEUE in a disposable network namespace. No fail-open flag,
//! established-flow shortcut or nftables queue bypass. Even a malformed IP
//! packet gets a DROP verdict. Losing the queue closes the path instead.

use super::{Network, Routes};
use crate::netlink::{Message, error_in};
use crate::packet::{TCP, UDP, be16, be32};
use rustix::fd::OwnedFd;
use rustix::net::netlink::{NETFILTER, SocketAddrNetlink};
use rustix::net::sockopt::{Timeout, set_socket_timeout};
use rustix::net::{
    AddressFamily, Protocol, RecvFlags, SendFlags, SocketFlags, SocketType, recvfrom, sendto,
    socket_with,
};
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::rc::Rc;
use std::time::Duration;
use tokio::io::unix::AsyncFd;
use tokio::net::UdpSocket;

const PACKET: u16 = 0x300;
const VERDICT: u16 = 0x301;
const CONFIG: u16 = 0x302;

pub(super) fn socket(protocol: Protocol) -> io::Result<OwnedFd> {
    let fd = socket_with(
        AddressFamily::NETLINK,
        SocketType::RAW,
        SocketFlags::CLOEXEC,
        Some(protocol),
    )?;
    set_socket_timeout(&fd, Timeout::Recv, Some(Duration::from_secs(2)))?;
    Ok(fd)
}

pub(super) fn send(fd: &OwnedFd, packet: Vec<u8>) -> io::Result<()> {
    sendto(
        fd,
        &packet,
        SendFlags::empty(),
        &SocketAddrNetlink::new(0, 0),
    )?;
    Ok(())
}

pub(super) fn receive<'a>(fd: &OwnedFd, buffer: &'a mut [u8]) -> io::Result<&'a [u8]> {
    let (size, full, from) = recvfrom(fd, &mut *buffer, RecvFlags::TRUNC)?;
    let sender = from.and_then(|addr| SocketAddrNetlink::try_from(addr).ok());
    if sender != Some(SocketAddrNetlink::new(0, 0)) || size < 16 || size != full {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(&buffer[..size])
}

pub(super) fn attributes(mut rest: &[u8]) -> impl Iterator<Item = (u16, &[u8])> {
    std::iter::from_fn(move || {
        let length = usize::from(u16::from_ne_bytes(rest.get(..2)?.try_into().ok()?));
        let kind = u16::from_ne_bytes(rest.get(2..4)?.try_into().ok()?);
        let value = rest.get(4..length)?;
        rest = rest.get(length.next_multiple_of(4)..).unwrap_or_default();
        Some((kind, value))
    })
}

fn header(kind: u16, queue: u16) -> Message {
    Message::new(kind).head(&[&[0, 0], &queue.to_be_bytes()])
}

pub struct Queue {
    fd: AsyncFd<OwnedFd>,
    number: u16,
    dns: UdpSocket,
}

impl Queue {
    /// Bind before the launcher admits the first app. The DNS broker is the
    /// only listener on 127.0.0.1:53 in this private test network.
    pub async fn bind(number: u16) -> io::Result<Self> {
        let fd = socket(NETFILTER)?;
        for (kind, value) in [(1, &[1, 0, 0, 0][..]), (2, &[0, 0, 0xff, 0xff, 2][..])] {
            // NFQNL_CFG_CMD_BIND, then NFQNL_COPY_PACKET, with an ACK for each.
            send(&fd, header(CONFIG, number).with(kind, value).finish(5))?;
            match error_in(receive(&fd, &mut [0; 1024])?) {
                Some(0) => (),
                Some(code) => return Err(io::Error::from_raw_os_error(code)),
                None => return Err(io::ErrorKind::InvalidData.into()),
            }
        }
        let flags = rustix::fs::fcntl_getfl(&fd)?;
        rustix::fs::fcntl_setfl(&fd, flags | rustix::fs::OFlags::NONBLOCK)?;
        Ok(Self {
            // SAFETY: OwnedFd keeps this descriptor open and stable until deregistration.
            fd: unsafe { AsyncFd::register(fd)? },
            number,
            dns: UdpSocket::bind("127.0.0.1:53").await?,
        })
    }

    /// The mark-to-launch mapping is installed by the same trusted broker as
    /// the cgroup BPF programs. The worker never supplies a cgroup or mark.
    /// Each open question runs independently, up to the kernel's queue limit.
    pub async fn serve<F, R>(
        self: Rc<Self>,
        apps: &[(u32, Rc<Network>)],
        resolve: F,
    ) -> io::Result<()>
    where
        F: Fn(String) -> R + Clone + 'static,
        R: Future<Output = io::Result<Vec<IpAddr>>> + 'static,
    {
        let routes = Routes::new();
        let _registrations = apps
            .iter()
            .map(|(mark, app)| routes.register(*mark, app.clone()))
            .collect::<io::Result<Vec<_>>>()?;
        self.dispatch(&routes, resolve).await
    }

    /// Bind once for the session. Launches may arrive, overlap and finish
    /// within `work`. A queue error cancels their supervision before return.
    pub async fn during<F, R, T, E>(
        self,
        resolve: F,
        work: impl AsyncFnOnce(&Routes) -> Result<T, E>,
    ) -> Result<T, E>
    where
        F: Fn(String) -> R + Clone + 'static,
        R: Future<Output = io::Result<Vec<IpAddr>>> + 'static,
        E: From<io::Error>,
    {
        let routes = Routes::new();
        tokio::select! {
            result = Rc::new(self).dispatch(&routes, resolve) => {
                result?;
                Err(io::Error::from(io::ErrorKind::BrokenPipe).into())
            }
            result = work(&routes) => result,
        }
    }

    async fn dispatch<F, R>(self: Rc<Self>, routes: &Routes, resolve: F) -> io::Result<()>
    where
        F: Fn(String) -> R + Clone + 'static,
        R: Future<Output = io::Result<Vec<IpAddr>>> + 'static,
    {
        let mut buffer = vec![0; 1 << 17];
        let mut pending = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                done = pending.join_next(), if !pending.is_empty() => {
                    done.unwrap()??;
                }
                ready = self.fd.readable() => {
                    let mut ready = ready?;
                    let Ok(length) = ready.try_io(|fd| receive(fd.get_ref(), &mut buffer).map(|data| data.len())) else { continue };
                    let packet = &buffer[..length?];
                    let (id, mark, data) = parse(self.number, packet).ok_or(io::ErrorKind::InvalidData)?;
                    let apps = routes.snapshot();
                    if let Some(index) = apps.iter().position(|(m, _)| *m == mark && mark != 0) {
                        let (queue, data, resolve) = (self.clone(), data.to_vec(), resolve.clone());
                        pending.spawn_local(async move {
                            match Flow::read(&data) {
                                Some(flow) => queue.handle(id, &apps[index].1, &apps, flow, resolve).await,
                                None => queue.verdict(id, false),
                            }
                        });
                    } else {
                        self.verdict(id, false)?;
                    }
                }
            }
        }
    }

    async fn handle<R: Future<Output = io::Result<Vec<IpAddr>>>>(
        &self,
        id: u32,
        network: &Network,
        apps: &[(u32, Rc<Network>)],
        flow: Flow<'_>,
        resolve: impl FnOnce(String) -> R,
    ) -> io::Result<()> {
        let allowed = if network.revoked.get() {
            false
        } else if flow.to.port() == 53 || flow.to.port() == 853 {
            if flow.to == self.dns.local_addr()?
                && flow.protocol == UDP
                && flow.from.ip().is_loopback()
                && let Some(reply) = crate::dns::shared_answer(network, flow.body, resolve).await
            {
                // No await between the final registration check and send.
                // In particular a late answer cannot reach a replacement.
                self.dns.writable().await?;
                if !network.revoked.get() {
                    match self.dns.try_send_to(&reply, flow.from) {
                        Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                        result => {
                            result?;
                        }
                    }
                }
            }
            false // Drop the original. No direct DNS or DNS over TLS.
        } else if flow.to.ip().is_loopback() {
            flow.protocol == TCP && network.loopback(apps, flow.from, flow.to, flow.syn)
        } else if flow.protocol == TCP {
            network.tcp(flow.from, flow.to, flow.syn, flow.end).await
        } else {
            network.remote(flow.to.ip(), flow.to.port()).await
        };
        self.verdict(id, allowed && !network.revoked.get())
    }

    fn verdict(&self, id: u32, yes: bool) -> io::Result<()> {
        let mut verdict = u32::from(yes).to_be_bytes().to_vec();
        verdict.extend(id.to_be_bytes());
        send(
            self.fd.get_ref(),
            header(VERDICT, self.number).with(2, &verdict).finish(1),
        )
    }
}

fn parse(number: u16, packet: &[u8]) -> Option<(u32, u32, &[u8])> {
    if u32::from_ne_bytes(packet.get(..4)?.try_into().ok()?) as usize != packet.len()
        || packet.get(4..6)? != PACKET.to_ne_bytes()
        || be16(packet, 18)? != number
    {
        return None;
    }
    let (mut id, mut mark, mut data) = (None, 0, &[][..]);
    for (kind, value) in attributes(packet.get(20..)?) {
        match kind {
            1 if value.get(6) == Some(&3) => id = be32(value, 0), // NF_INET_LOCAL_OUT
            3 => mark = be32(value, 0)?,
            10 => data = value,
            _ => (),
        }
    }
    Some((id?, mark, data))
}

struct Flow<'a> {
    from: SocketAddr,
    to: SocketAddr,
    protocol: u8,
    syn: bool,
    end: bool,
    body: &'a [u8],
}

impl<'a> Flow<'a> {
    /// Locally generated packets can still lack checksums at this hook.
    /// Refuse fragments, options, routing headers and incomplete copies.
    fn read(data: &'a [u8]) -> Option<Self> {
        let v4 = |start| {
            Some(IpAddr::from(
                <[u8; 4]>::try_from(data.get(start..start + 4)?).ok()?,
            ))
        };
        let v6 = |start| {
            Some(IpAddr::from(
                <[u8; 16]>::try_from(data.get(start..start + 16)?).ok()?,
            ))
        };
        let (from, to, protocol, bytes) = match *data.first()? {
            0x45 if be16(data, 6)? & 0x3fff == 0 && usize::from(be16(data, 2)?) == data.len() => {
                (v4(12)?, v4(16)?, data[9], data.get(20..)?)
            }
            0x60..=0x6f if usize::from(be16(data, 4)?) + 40 == data.len() => {
                (v6(8)?, v6(24)?, data[6], data.get(40..)?)
            }
            _ => return None,
        };
        let (syn, body) = match protocol {
            TCP if bytes.len() >= 20 && bytes[12] >> 4 >= 5 => (
                bytes[13] & 0x12 == 2,
                bytes.get(usize::from(bytes[12] >> 4) * 4..)?,
            ),
            UDP if usize::from(be16(bytes, 4)?) == bytes.len() => (false, bytes.get(8..)?),
            _ => return None,
        };
        Some(Self {
            from: SocketAddr::new(from, be16(bytes, 0)?),
            to: SocketAddr::new(to, be16(bytes, 2)?),
            protocol,
            syn,
            end: protocol == TCP && bytes[13] & 5 != 0,
            body,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_preserves_kernel_identity_and_rejects_truncation() {
        for (from, to) in [("192.0.2.3", "203.0.113.7"), ("2001:db8::1", "2001:db8::2")] {
            for protocol in [TCP, UDP] {
                let (from, to) = (from.parse().unwrap(), to.parse().unwrap());
                let size = if protocol == TCP { 20 } else { 8 };
                let mut bytes = [0; 40];
                let length = crate::packet::head(from, to, protocol, size, &mut bytes).unwrap();
                let mut packet = bytes[..length].to_vec();
                packet.extend([0x12, 0x34, 1, 187, 0, 8, 0, 0]);
                if protocol == TCP {
                    packet.extend([0, 0, 0, 0, 0x50, 2, 0, 0, 0, 0, 0, 0]);
                }
                let msg = header(PACKET, 17)
                    .with(1, &[0, 0, 0, 12, 8, 0, 3])
                    .with(3, &1234u32.to_be_bytes())
                    .with(10, &packet)
                    .finish(0);
                let (id, mark, data) = parse(17, &msg).unwrap();
                let flow = Flow::read(data).unwrap();
                assert_eq!((id, mark, flow.protocol), (12, 1234, protocol));
                assert_eq!(flow.to, SocketAddr::new(to, 443));
                assert_eq!(flow.from, SocketAddr::new(from, 0x1234));
                assert!(parse(16, &msg).is_none());
                for n in 0..data.len() {
                    assert!(Flow::read(&data[..n]).is_none());
                }
                for n in 0..msg.len() {
                    assert!(parse(17, &msg[..n]).is_none());
                }
            }
        }
    }
}
