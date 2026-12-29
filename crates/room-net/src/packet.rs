//! Packets as bytes: reading what the room sends, and what every answer needs. Nothing in here trusts a length.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

pub const ICMP: u8 = 1;
pub const TCP: u8 = 6;
pub const UDP: u8 = 17;
pub const ICMP6: u8 = 58;

pub struct Packet<'a> {
    pub from: IpAddr,
    pub to: IpAddr,
    pub protocol: u8,
    /// What the protocol has sent: its head and the data.
    pub body: &'a [u8],
    /// All of it, for an answer that repeats its beginning.
    pub whole: &'a [u8],
}

/// `None` for everything that isn't a whole packet in good order. Pieces of a packet are nothing, too: with an MTU of 64 KB, only a
/// UDP packet of the largest size comes in pieces.
pub fn read(bytes: &[u8]) -> Option<Packet<'_>> {
    match bytes.first()? >> 4 {
        4 => read4(bytes),
        6 => read6(bytes),
        _ => None,
    }
}

fn read4(bytes: &[u8]) -> Option<Packet<'_>> {
    let head: &[u8; 20] = bytes.first_chunk()?;
    let start = usize::from(head[0] & 15) * 4;
    let end = usize::from(be16(bytes, 2)?);
    let whole = bytes.get(..end)?;
    let body = whole.get(start..).filter(|_| start >= 20)?;
    // Everything but "don't fragment" says that this is a piece.
    let in_pieces = be16(bytes, 6)? & 0x3fff != 0;
    if in_pieces || Sum::default().add(&whole[..start]).finish() != 0 {
        return None;
    }
    let packet = Packet {
        from: Ipv4Addr::new(head[12], head[13], head[14], head[15]).into(),
        to: Ipv4Addr::new(head[16], head[17], head[18], head[19]).into(),
        protocol: head[9],
        body,
        whole,
    };
    whole_and_right(packet)
}

fn read6(bytes: &[u8]) -> Option<Packet<'_>> {
    let head: &[u8; 40] = bytes.first_chunk()?;
    let whole = bytes.get(..40 + usize::from(be16(bytes, 4)?))?;
    let mut protocol = head[6];
    let mut body = &whole[40..];
    // Options that nobody needs may stand in front.
    for _ in 0..4 {
        if !matches!(protocol, 0 | 43 | 60) {
            break;
        }
        protocol = *body.first()?;
        body = body.get(usize::from(*body.get(1)?) * 8 + 8..)?;
    }
    let address = |at: usize| -> Option<IpAddr> {
        let octets: [u8; 16] = head[at..at + 16].try_into().ok()?;
        Some(Ipv6Addr::from(octets).into())
    };
    whole_and_right(Packet {
        from: address(8)?,
        to: address(24)?,
        protocol,
        body,
        whole,
    })
}

fn whole_and_right(packet: Packet<'_>) -> Option<Packet<'_>> {
    let sum = match packet.protocol {
        ICMP => Sum::default(),
        // A UDP packet over IPv4 may say that it has no checksum.
        UDP if packet.to.is_ipv4() && packet.body.get(6..8)? == [0, 0] => return Some(packet),
        TCP | UDP | ICMP6 => Sum::of_addresses(
            packet.from,
            packet.to,
            packet.protocol,
            packet.body.len() as u32,
        ),
        _ => return Some(packet),
    };
    (sum.add(packet.body).finish() == 0).then_some(packet)
}

pub fn be16(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

pub fn be32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

/// The checksum of the internet, piece by piece. Its value has the byte order of this computer, so it is stored as it is.
#[derive(Default, Clone, Copy)]
pub struct Sum {
    sum: u64,
    /// The pieces before had an odd number of bytes.
    odd: bool,
}

impl Sum {
    pub fn of_addresses(from: IpAddr, to: IpAddr, protocol: u8, length: u32) -> Sum {
        let sum = match (from, to) {
            (IpAddr::V4(a), IpAddr::V4(b)) => Sum::default().add(&a.octets()).add(&b.octets()),
            (a, b) => Sum::default().add(&six(a)).add(&six(b)),
        };
        sum.add(&length.to_be_bytes()).add(&[0, protocol])
    }

    pub fn add(self, bytes: &[u8]) -> Sum {
        let mut sum = 0u64;
        let (words, end) = bytes.as_chunks::<4>();
        for word in words {
            sum += u64::from(u32::from_ne_bytes(*word));
        }
        let mut rest = [0; 4];
        rest[..end.len()].copy_from_slice(end);
        let mut sum = u64::from(fold(sum + u64::from(u32::from_ne_bytes(rest))));
        if self.odd {
            sum = u64::from((sum as u16).swap_bytes());
        }
        Sum {
            sum: self.sum + sum,
            odd: self.odd ^ (bytes.len() % 2 == 1),
        }
    }

    pub fn finish(self) -> u16 {
        !fold(self.sum)
    }
}

fn fold(mut sum: u64) -> u16 {
    while sum > 0xffff {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    sum as u16
}

fn six(ip: IpAddr) -> [u8; 16] {
    match ip {
        IpAddr::V4(ip) => ip.to_ipv6_mapped().octets(),
        IpAddr::V6(ip) => ip.octets(),
    }
}

/// The head of an IP packet with so many bytes behind it. `None` if the two addresses don't fit together, or it is too long.
pub fn head(
    from: IpAddr,
    to: IpAddr,
    protocol: u8,
    length: usize,
    out: &mut [u8; 40],
) -> Option<usize> {
    match (from, to) {
        (IpAddr::V4(from), IpAddr::V4(to)) => {
            let all = u16::try_from(length + 20).ok()?;
            out[..20].copy_from_slice(&[0; 20]);
            out[0] = 0x45;
            out[2..4].copy_from_slice(&all.to_be_bytes());
            out[6] = 0x40;
            out[8] = 64;
            out[9] = protocol;
            out[12..16].copy_from_slice(&from.octets());
            out[16..20].copy_from_slice(&to.octets());
            let sum = Sum::default().add(&out[..20]).finish();
            out[10..12].copy_from_slice(&sum.to_ne_bytes());
            Some(20)
        }
        (IpAddr::V6(from), IpAddr::V6(to)) => {
            out[..8].copy_from_slice(&[0x60, 0, 0, 0, 0, 0, protocol, 255]);
            out[4..6].copy_from_slice(&u16::try_from(length).ok()?.to_be_bytes());
            out[8..24].copy_from_slice(&from.octets());
            out[24..40].copy_from_slice(&to.octets());
            Some(40)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_checksum_in_pieces_is_that_of_the_whole() {
        let bytes: Vec<u8> = (0..999u32).map(|n| (n * 37 % 251) as u8).collect();
        let whole = Sum::default().add(&bytes).finish();
        let slow: u32 = bytes
            .chunks(2)
            .map(|c| u32::from(u16::from_be_bytes([c[0], *c.get(1).unwrap_or(&0)])))
            .sum();
        let slow = !(((slow & 0xffff) + (slow >> 16)) as u16);
        assert_eq!(whole.to_ne_bytes(), slow.to_be_bytes());
        for at in [0, 1, 2, 3, 4, 501, 998, 999] {
            let (a, b) = bytes.split_at(at);
            assert_eq!(Sum::default().add(a).add(b).finish(), whole, "cut at {at}");
        }
    }
}
