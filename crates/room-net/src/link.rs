//! The descriptor that leads into the room, and what every packet to the room has in front.

use crate::Medium;
use crate::inside::{GATEWAY_MAC, GATEWAY4, GATEWAY6};
use crate::packet::{self, ICMP, ICMP6, Packet, Sum, TCP, UDP};
use std::cell::Cell;
use std::io::{self, IoSlice};
use std::net::{IpAddr, Ipv6Addr};
use std::os::fd::OwnedFd;
use tokio::io::Interest;
use tokio::io::unix::AsyncFd;

pub struct Link {
    pub device: AsyncFd<OwnedFd>,
    medium: Medium,
    /// Whom the frames go to: the machine that has sent one last.
    machine: Cell<[u8; 6]>,
}

const IPV4: [u8; 2] = [0x08, 0x00];
const IPV6: [u8; 2] = [0x86, 0xdd];
const ARP: [u8; 2] = [0x08, 0x06];

impl Link {
    /// When the room is gone, that is an error and nothing to read.
    pub const INTEREST: Interest = Interest::READABLE.add(Interest::ERROR);

    pub fn new(device: OwnedFd, medium: Medium) -> io::Result<Link> {
        rustix::io::ioctl_fionbio(&device, true)?;
        // SAFETY: an `OwnedFd` keeps its descriptor open, and it is always the same one.
        let device = unsafe { AsyncFd::register_with_interest(device, Link::INTEREST)? };
        Ok(Link {
            device,
            medium,
            machine: Cell::new([0xff; 6]),
        })
    }

    /// The packet in what was read. A virtual machine that looks for the gateway gets its answer right here.
    pub fn open<'a>(&self, bytes: &'a [u8]) -> Option<Packet<'a>> {
        if self.medium == Medium::Ip {
            return packet::read(bytes);
        }
        let (head, rest) = bytes.split_first_chunk::<14>()?;
        let from: [u8; 6] = head[6..12].try_into().ok()?;
        // The lowest bit is set in the addresses of groups.
        if from[0] & 1 == 0 {
            self.machine.set(from);
        }
        if head[12..14] == ARP {
            self.answer_arp(rest);
            return None;
        }
        let packet = packet::read(rest)?;
        if packet.protocol == ICMP6 && packet.body.first() == Some(&135) {
            self.answer_neighbor(&packet);
            return None;
        }
        Some(packet)
    }

    fn answer_arp(&self, bytes: &[u8]) {
        let Some(ask) = bytes.first_chunk::<28>() else {
            return;
        };
        if ask[..8] != [0, 1, 8, 0, 6, 4, 0, 1] || ask[24..28] != GATEWAY4.octets() {
            return;
        }
        let mut answer = [0; 28];
        answer[..8].copy_from_slice(&[0, 1, 8, 0, 6, 4, 0, 2]);
        answer[8..14].copy_from_slice(&GATEWAY_MAC);
        answer[14..18].copy_from_slice(&GATEWAY4.octets());
        answer[18..28].copy_from_slice(&ask[8..18]);
        self.write(&[&self.frame(ARP), &answer]);
    }

    fn answer_neighbor(&self, packet: &Packet) {
        let gateway = GATEWAY6.octets();
        if packet.body.get(8..24) != Some(&gateway[..]) {
            return;
        }
        // Whoever has no address yet asks for everybody.
        let to = match packet.from {
            IpAddr::V6(ip) if !ip.is_unspecified() => ip,
            _ => Ipv6Addr::new(0xff02, 0, 0, 0, 0, 0, 0, 1),
        };
        let mut answer = [0; 32];
        // It is a router, it was asked, and what was known before doesn't count.
        (answer[0], answer[4]) = (136, 0xe0);
        answer[8..24].copy_from_slice(&gateway);
        answer[24..26].copy_from_slice(&[2, 1]);
        answer[26..].copy_from_slice(&GATEWAY_MAC);
        self.send(GATEWAY6.into(), to.into(), ICMP6, &mut answer, [&[], &[]]);
    }

    fn frame(&self, kind: [u8; 2]) -> [u8; 14] {
        let mut frame = [0; 14];
        frame[..6].copy_from_slice(&self.machine.get());
        frame[6..12].copy_from_slice(&GATEWAY_MAC);
        frame[12..].copy_from_slice(&kind);
        frame
    }

    /// Sends a packet into the room: the head of its protocol, in which only the checksum is missing, and the data in two pieces.
    pub fn send(&self, from: IpAddr, to: IpAddr, protocol: u8, head: &mut [u8], data: [&[u8]; 2]) {
        let length = head.len() + data[0].len() + data[1].len();
        let mut ip = [0; 40];
        let Some(ip_length) = packet::head(from, to, protocol, length, &mut ip) else {
            return;
        };
        let (at, sum) = match protocol {
            TCP => (16, Sum::of_addresses(from, to, protocol, length as u32)),
            UDP => (6, Sum::of_addresses(from, to, protocol, length as u32)),
            ICMP6 => (2, Sum::of_addresses(from, to, protocol, length as u32)),
            _ => (2, Sum::default()),
        };
        head[at..at + 2].copy_from_slice(&[0, 0]);
        let mut sum = sum.add(head).add(data[0]).add(data[1]).finish();
        // 0 means that a UDP packet has no checksum.
        if protocol == UDP && sum == 0 {
            sum = 0xffff;
        }
        head[at..at + 2].copy_from_slice(&sum.to_ne_bytes());
        let kind = if from.is_ipv4() { IPV4 } else { IPV6 };
        match self.medium {
            Medium::Ip => self.write(&[&ip[..ip_length], head, data[0], data[1]]),
            Medium::Ethernet => {
                self.write(&[&self.frame(kind), &ip[..ip_length], head, data[0], data[1]])
            }
        }
    }

    /// What can't be written is lost, as on any network. TCP sends it again.
    fn write(&self, pieces: &[&[u8]]) {
        let mut slices = [IoSlice::new(&[]); 5];
        for (slice, piece) in slices.iter_mut().zip(pieces) {
            *slice = IoSlice::new(piece);
        }
        if let Err(why) = rustix::io::writev(self.device.get_ref(), &slices[..pieces.len()]) {
            tracing::debug!("a packet to the room is lost: {why}");
        }
    }

    /// Says that a packet can't get where it wants to go.
    pub fn unreachable(&self, packet: &Quote, why: Unreachable) {
        let four = packet.to.is_ipv4();
        let (kind, code) = match (four, why) {
            // "Network unknown". For "unreachable", an app that uses UDP wouldn't be told.
            (true, Unreachable::Network) => (3, 6),
            (true, Unreachable::Host) => (3, 1),
            (false, Unreachable::Network) => (1, 0),
            (false, Unreachable::Host) => (1, 3),
        };
        let gateway = if four {
            GATEWAY4.into()
        } else {
            GATEWAY6.into()
        };
        let protocol = if four { ICMP } else { ICMP6 };
        let mut head = [kind, code, 0, 0, 0, 0, 0, 0];
        self.send(
            gateway,
            packet.from,
            protocol,
            &mut head,
            [&packet.start, &[]],
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unreachable {
    Network,
    Host,
}

/// The beginning of a packet, to say later what became of it.
#[derive(Clone)]
pub struct Quote {
    from: IpAddr,
    to: IpAddr,
    start: Vec<u8>,
}

impl Quote {
    pub fn of(packet: &Packet) -> Quote {
        Quote {
            from: packet.from,
            to: packet.to,
            start: packet.whole[..packet.whole.len().min(128)].to_vec(),
        }
    }
}
