//! Whatever comes out of the room, nothing breaks. These need no network card, only a pair of sockets in its place.

mod common;

use common::{Owner, at};
use doma_permissions::Verdict::No;
use doma_room_net::{Medium, Options};
use rustix::net::{
    AddressFamily, RecvFlags, SendFlags, SocketFlags, SocketType, recv, send, socketpair,
};
use std::sync::Arc;

/// Numbers that are the same in each run.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % sides as u64) as usize
    }
}

fn sum(parts: &[&[u8]]) -> [u8; 2] {
    let all = parts.concat();
    let mut sum: u32 = all
        .chunks(2)
        .map(|c| u32::from(u16::from_be_bytes([c[0], *c.get(1).unwrap_or(&0)])))
        .sum();
    while sum > 0xffff {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    (!(sum as u16)).to_be_bytes()
}

/// An IPv4 packet with sums that are right, so that the rest of it is looked at.
fn packet(protocol: u8, to: [u8; 4], body: &[u8]) -> Vec<u8> {
    let from = [192, 0, 0, 2];
    let mut head = vec![0x45, 0, 0, 0, 0, 0, 0x40, 0, 64, protocol, 0, 0];
    head.extend(from);
    head.extend(to);
    let length = (head.len() + body.len()) as u16;
    head[2..4].copy_from_slice(&length.to_be_bytes());
    let check = sum(&[&head]);
    head[10..12].copy_from_slice(&check);
    let mut body = body.to_vec();
    let at = match protocol {
        6 => 16,
        17 => 6,
        _ => 2,
    };
    if body.len() >= at + 2 {
        body[at..at + 2].copy_from_slice(&[0, 0]);
        let length = (body.len() as u16).to_be_bytes();
        let addresses = [&from[..], &to, &[0, protocol], &length].concat();
        let addresses = if protocol == 1 { &[][..] } else { &addresses };
        let check = sum(&[addresses, &body]);
        body[at..at + 2].copy_from_slice(&check);
    }
    head.extend(body);
    head
}

fn throw(medium: Medium) {
    let kind = SocketType::SEQPACKET;
    let (room, ours) = socketpair(AddressFamily::UNIX, kind, SocketFlags::CLOEXEC, None).unwrap();
    let gate = Arc::new(Owner::default());
    // Nothing of this may get to a real network, whatever it is.
    gate.rule("internet", No);
    gate.rule("home", No);
    let options = Options {
        name_servers: Some(vec![at("127.0.0.1", 1)]),
        names_of_this_computer: Some(Arc::new(|_| Vec::new())),
    };
    let net = doma_room_net::run(ours, medium, gate.clone(), options).unwrap();
    let mut dice = Dice(0x2545_f491_4f6c_dd1d);
    let mut buffer = vec![0; 70000];
    for round in 0..60_000usize {
        let body: Vec<u8> = (0..dice.roll(120)).map(|_| dice.roll(256) as u8).collect();
        let to = [
            [203, 0, 113, 10],
            [192, 0, 0, 1],
            [127, 0, 0, 1],
            [224, 0, 0, 251],
        ][dice.roll(4)];
        let mut bytes = match round % 6 {
            0 => body,
            1 => {
                // A name server gets nonsense in a packet that is in order.
                let mut udp = vec![9, 9, 0, 53, 0, 0, 0, 0];
                let length = (body.len() + 8) as u16;
                udp[4..6].copy_from_slice(&length.to_be_bytes());
                udp.extend(&body);
                if dice.roll(2) == 0 && udp.len() > 20 {
                    udp[10..20].copy_from_slice(&[1, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
                }
                packet(17, to, &udp)
            }
            2 => {
                let mut tcp = vec![9, dice.roll(4) as u8, 0, 53];
                tcp.extend(&body);
                if tcp.len() > 13 {
                    tcp[12] = (5 + dice.roll(3) as u8) << 4;
                    tcp[13] = [2, 16, 17, 24, 4, 18][dice.roll(6)];
                }
                packet(6, to, &tcp)
            }
            3 => packet(1, to, &[&[8, 0][..], &body].concat()),
            4 => packet(dice.roll(256) as u8, to, &body),
            _ => {
                let mut six = vec![0x60, 0, 0, 0, 0, body.len() as u8];
                six.push([0, 6, 17, 43, 44, 58, 60][dice.roll(7)]);
                six.push(64);
                six.extend((0..32).map(|_| dice.roll(256) as u8));
                six.extend(&body);
                six
            }
        };
        if dice.roll(4) == 0 && !bytes.is_empty() {
            let at = dice.roll(bytes.len());
            bytes[at] = dice.roll(256) as u8;
        }
        if dice.roll(8) == 0 {
            bytes.truncate(dice.roll(bytes.len() + 1));
        }
        if medium == Medium::Ethernet {
            let kind = [[8, 0], [0x86, 0xdd], [8, 6]][dice.roll(3)];
            let frame = [&[2, 0x64, 0x6f, 0x6d, 0x61, 1, 2, 2, 2, 2, 2, 2][..], &kind];
            bytes.splice(0..0, frame.concat());
        }
        // An empty message would be the end.
        if bytes.is_empty() {
            continue;
        }
        send(&room, &bytes, SendFlags::empty()).expect("it has ended");
        while recv(&room, &mut buffer[..], RecvFlags::DONTWAIT).is_ok_and(|(_, length)| length > 0)
        {
        }
    }
    // It still answers: a question for a name.
    let query = common::question("site.example", 1);
    let mut udp = vec![77, 77, 0, 53, 0, (query.len() + 8) as u8, 0, 0];
    udp.extend(&query);
    let mut bytes = packet(17, [192, 0, 0, 1], &udp);
    let front = if medium == Medium::Ethernet { 14 } else { 0 };
    if front > 0 {
        bytes.splice(0..0, [2, 0x64, 0x6f, 0x6d, 0x61, 1, 2, 2, 2, 2, 2, 2, 8, 0]);
    }
    send(&room, &bytes, SendFlags::empty()).unwrap();
    loop {
        let (_, length) = recv(&room, &mut buffer[..], RecvFlags::empty()).unwrap();
        assert!(length > 0, "it has ended");
        let answer = &buffer[front..length];
        if answer.get(22..24) == Some(&[77, 77]) && answer.len() > 28 {
            assert_eq!(common::found(&query, &answer[28..]), Err(3));
            break;
        }
    }
    drop(net);
}

#[test]
fn nonsense_in_packets() {
    throw(Medium::Ip);
}

#[test]
fn nonsense_in_frames() {
    throw(Medium::Ethernet);
}
