//! The few things that the kernel is asked over netlink: an address, a route, and where a number leads.

use rustix::fd::{AsFd, OwnedFd};
use rustix::io::{self, Errno};
use rustix::net::netlink::SocketAddrNetlink;
use rustix::net::{
    AddressFamily, RecvFlags, SendFlags, SocketFlags, SocketType, recv, sendto, socket_with,
};
use std::net::IpAddr;

pub const NEW_LINK: u16 = 16;
pub const NEW_ADDRESS: u16 = 20;
pub const NEW_ROUTE: u16 = 24;
const GET_ROUTE: u16 = 26;
const ERROR: u16 = 2;

const REQUEST: u16 = 1;
const ACKNOWLEDGE: u16 = 4;
const CREATE: u16 = 0x400;

/// The answer names the network that the route is for, and not only the number.
const FIB_MATCH: u32 = 0x2000;

const IPV4: u8 = 2;
const IPV6: u8 = 10;

/// What the kernel's routes say about a number (`rtm_type`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leads {
    /// Somewhere else, over a router or a tunnel.
    Away,
    /// To a device in a network that this computer is in, too.
    NextTo,
    /// To this computer.
    Here,
    /// To all of a network, or to a group.
    Many,
    /// The kernel knows no way.
    Nowhere,
}

/// One message, put together piece by piece.
pub struct Message(Vec<u8>);

impl Message {
    pub fn new(kind: u16) -> Message {
        let mut bytes = Vec::with_capacity(128);
        bytes.extend(0u32.to_ne_bytes());
        bytes.extend(kind.to_ne_bytes());
        bytes.extend([0; 10]);
        Message(bytes)
    }

    /// The part with a fixed form that comes first.
    pub fn head(mut self, bytes: &[&[u8]]) -> Message {
        bytes.iter().for_each(|b| self.0.extend_from_slice(b));
        self
    }

    pub fn with(mut self, kind: u16, value: &[u8]) -> Message {
        self.0.extend((value.len() as u16 + 4).to_ne_bytes());
        self.0.extend(kind.to_ne_bytes());
        self.0.extend_from_slice(value);
        self.0.resize(self.0.len().next_multiple_of(4), 0);
        self
    }

    /// An attribute that has others in it.
    pub fn nest(mut self, kind: u16, fill: impl FnOnce(Message) -> Message) -> Message {
        let start = self.0.len();
        self.0.extend([0; 2]);
        self.0.extend(kind.to_ne_bytes());
        self = fill(self);
        let length = (self.0.len() - start) as u16;
        self.0[start..start + 2].copy_from_slice(&length.to_ne_bytes());
        self
    }

    pub(crate) fn finish(mut self, flags: u16) -> Vec<u8> {
        let length = self.0.len() as u32;
        self.0[..4].copy_from_slice(&length.to_ne_bytes());
        self.0[6..8].copy_from_slice(&flags.to_ne_bytes());
        self.0
    }
}

pub struct Netlink(OwnedFd);

impl Netlink {
    /// In the network namespace of the thread that calls this.
    pub fn open() -> io::Result<Netlink> {
        socket_with(
            AddressFamily::NETLINK,
            SocketType::RAW,
            SocketFlags::CLOEXEC,
            None,
        )
        .map(Netlink)
    }

    /// Asks for a change, and waits until it is made.
    pub fn change(&self, message: Message) -> io::Result<()> {
        let mut buffer = [0; 1024];
        let answer = self.exchange(message.finish(REQUEST | ACKNOWLEDGE | CREATE), &mut buffer)?;
        match error_in(answer) {
            Some(0) => Ok(()),
            Some(number) => Err(Errno::from_raw_os_error(number)),
            None => Err(Errno::BADMSG),
        }
    }

    pub fn leads(&self, to: IpAddr) -> io::Result<Leads> {
        let (family, bits) = match to {
            IpAddr::V4(_) => (IPV4, 32),
            IpAddr::V6(_) => (IPV6, 128),
        };
        let message = Message::new(GET_ROUTE)
            .head(&[&[family, bits, 0, 0, 0, 0, 0, 0], &FIB_MATCH.to_ne_bytes()])
            .with(1, &octets(to));
        let mut buffer = [0; 2048];
        let answer = self.exchange(message.finish(REQUEST), &mut buffer)?;
        if let Some(number) = error_in(answer) {
            return match Errno::from_raw_os_error(number) {
                Errno::NETUNREACH | Errno::HOSTUNREACH | Errno::ACCESS => Ok(Leads::Nowhere),
                other => Err(other),
            };
        }
        // `rtm_type` is the eighth byte behind the head of the message.
        match (kind_of(answer), answer.get(16 + 7)) {
            (Some(NEW_ROUTE), Some(1)) => Ok(way(family, answer)),
            (Some(NEW_ROUTE), Some(2)) => Ok(Leads::Here),
            (Some(NEW_ROUTE), Some(3..=5)) => Ok(Leads::Many),
            (Some(NEW_ROUTE), Some(_)) => Ok(Leads::Nowhere),
            _ => Err(Errno::BADMSG),
        }
    }

    fn exchange<'a>(&self, message: Vec<u8>, buffer: &'a mut [u8]) -> io::Result<&'a [u8]> {
        let kernel = SocketAddrNetlink::new(0, 0);
        sendto(self.0.as_fd(), &message, SendFlags::empty(), &kernel)?;
        let (length, _) = recv(self.0.as_fd(), &mut *buffer, RecvFlags::empty())?;
        Ok(&buffer[..length])
    }
}

/// Whether a route goes straight to a network of this computer. A very large one is a tunnel for everything, and no home.
fn way(family: u8, answer: &[u8]) -> Leads {
    let bits = answer.get(16 + 1).copied().unwrap_or(0);
    let smallest = if family == IPV4 { 8 } else { 48 };
    let mut rest = answer.get(16 + 12..).unwrap_or(&[]);
    let mut over_router = false;
    while let Some(&[a, b, c, d]) = rest.first_chunk() {
        let length = usize::from(u16::from_ne_bytes([a, b]));
        // `RTA_GATEWAY`, `RTA_MULTIPATH`, `RTA_VIA`
        over_router |= matches!(u16::from_ne_bytes([c, d]) & 0x3fff, 5 | 9 | 18);
        rest = rest.get(length.next_multiple_of(4).max(4)..).unwrap_or(&[]);
    }
    if over_router || bits < smallest {
        Leads::Away
    } else {
        Leads::NextTo
    }
}

fn kind_of(answer: &[u8]) -> Option<u16> {
    Some(u16::from_ne_bytes(answer.get(4..6)?.try_into().ok()?))
}

/// The number of the error, or 0 for "done". `None`: it is an answer.
pub(crate) fn error_in(answer: &[u8]) -> Option<i32> {
    if kind_of(answer)? != ERROR {
        return None;
    }
    let number = answer.get(16..20)?.try_into().ok()?;
    Some(i32::from_ne_bytes(number).wrapping_neg())
}

pub fn octets(ip: IpAddr) -> Vec<u8> {
    match ip {
        IpAddr::V4(ip) => ip.octets().to_vec(),
        IpAddr::V6(ip) => ip.octets().to_vec(),
    }
}

/// Gives the network card an address.
pub fn address(index: u32, ip: IpAddr, prefix: u8) -> Message {
    let family = if ip.is_ipv4() { IPV4 } else { IPV6 };
    let message = Message::new(NEW_ADDRESS)
        .head(&[&[family, prefix, 0, 0], &index.to_ne_bytes()])
        .with(1, &octets(ip))
        .with(2, &octets(ip));
    // Nobody else can have the address, so the kernel need not look for them (`IFA_F_NODAD`).
    if ip.is_ipv6() {
        message.with(8, &2u32.to_ne_bytes())
    } else {
        message
    }
}

/// Everything that nothing else counts for leaves through this network card, straight away or over a gateway.
pub fn default_route(index: u32, ipv6: bool, gateway: Option<IpAddr>) -> Message {
    let family = if ipv6 { IPV6 } else { IPV4 };
    let scope = if gateway.is_some() { 0 } else { 253 };
    let message = Message::new(NEW_ROUTE)
        .head(&[&[family, 0, 0, 0, 254, 4, scope, 1], &[0; 4]])
        .with(4, &index.to_ne_bytes());
    match gateway {
        Some(ip) => message.with(5, &octets(ip)),
        None => message,
    }
}

/// Turns the network card on. An MTU of 0 leaves it as it is.
pub fn turn_on(index: u32, mtu: u32) -> Message {
    let up = 1u32.to_ne_bytes();
    let message = Message::new(NEW_LINK).head(&[&[0, 0, 0, 0], &index.to_ne_bytes(), &up, &up]);
    if mtu == 0 {
        message
    } else {
        message.with(4, &mtu.to_ne_bytes())
    }
}
