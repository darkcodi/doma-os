//! What the room has to have inside: a network card that leads to us, addresses, routes and the name server.

use crate::Medium;
use crate::netlink::{Netlink, address, default_route, turn_on};
use rustix::fd::OwnedFd;
use rustix::fs::{Mode, OFlags, open};
use rustix::io;
use rustix::ioctl::{Updater, ioctl, opcode};
use rustix::net::netdevice::name_to_index;
use rustix::net::{AddressFamily, SocketFlags, SocketType, socket_with};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// The room's own address. This range is reserved for the way between a computer and itself (RFC 7335), so no network at home and
/// nobody on the internet has it.
pub const ADDRESS4: Ipv4Addr = Ipv4Addr::new(192, 0, 0, 2);
pub const PREFIX4: u8 = 29;
/// Only a virtual machine needs a gateway. A room sends everything into its network card.
pub const GATEWAY4: Ipv4Addr = Ipv4Addr::new(192, 0, 0, 1);
/// The name server. It is the only one that a room needs, because it answers for both kinds of addresses.
pub const DNS4: Ipv4Addr = GATEWAY4;

pub const ADDRESS6: Ipv6Addr = Ipv6Addr::new(0xfd64, 0x6f6d, 0x6100, 0, 0, 0, 0, 2);
pub const PREFIX6: u8 = 64;
pub const GATEWAY6: Ipv6Addr = Ipv6Addr::new(0xfd64, 0x6f6d, 0x6100, 0, 0, 0, 0, 1);
pub const DNS6: Ipv6Addr = GATEWAY6;

/// The largest packet. The larger, the less work for each byte.
pub const MTU: u16 = 65520;

/// The hardware address that a virtual machine finds behind both gateways. It is asked for with ARP and neighbor discovery.
pub const GATEWAY_MAC: [u8; 6] = [0x02, 0x64, 0x6f, 0x6d, 0x61, 0x01];

/// `/etc/resolv.conf` of a room. An app that looks for a name waits while the question for the owner is open, up to 150 seconds.
/// Nothing is looked for a second time with the ending of the network at home, because that would be one more question.
pub const RESOLV_CONF: &str = "nameserver 192.0.0.1\noptions timeout:30 attempts:5\n";

/// `/etc/nsswitch.conf` of a room needs this line. **No socket of `nscd` or systemd-resolved may be in the room,** because a name
/// that is asked there goes out without a question.
pub const NSSWITCH_HOSTS: &str = "hosts: files dns\n";

const TUN: i16 = 1;
const TAP: i16 = 2;
const NO_PACKET_INFORMATION: i16 = 0x1000;

/// `struct ifreq`, as `TUNSETIFF` reads it.
#[repr(C)]
struct Request {
    name: [u8; 16],
    flags: i16,
    rest: [u8; 22],
}

/// Makes the network card in the network namespace of the thread that calls this, gives it its addresses and routes, and turns on
/// `lo`. The caller needs `CAP_NET_ADMIN` in there. The descriptor is for [`crate::run`], outside.
pub fn set_up(name: &str) -> io::Result<OwnedFd> {
    let device = device(name, Medium::Ip)?;
    let kernel = Netlink::open()?;
    let index = index_of(name)?;
    kernel.change(turn_on(index_of("lo")?, 0))?;
    kernel.change(turn_on(index, MTU.into()))?;
    kernel.change(address(index, IpAddr::V4(ADDRESS4), PREFIX4))?;
    kernel.change(default_route(index, false, None))?;
    // Somebody may have turned IPv6 off on this computer.
    let six = kernel
        .change(address(index, IpAddr::V6(ADDRESS6), PREFIX6))
        .and_then(|()| kernel.change(default_route(index, true, None)));
    if let Err(why) = six {
        tracing::info!("a room has no IPv6: {why}");
    }
    // So that `ping` works. Without it, everything else still does.
    let group = rustix::process::getegid().as_raw();
    let range = "/proc/sys/net/ipv4/ping_group_range";
    if let Err(why) = std::fs::write(range, format!("{group} {group}")) {
        tracing::info!("no ping in this room: {why}");
    }
    Ok(device)
}

/// Only the network card, turned off and without an address.
pub fn device(name: &str, medium: Medium) -> io::Result<OwnedFd> {
    let flags = OFlags::RDWR | OFlags::CLOEXEC | OFlags::NONBLOCK;
    let device = open("/dev/net/tun", flags, Mode::empty())?;
    let kind = match medium {
        Medium::Ip => TUN,
        Medium::Ethernet => TAP,
    };
    let mut request = Request {
        name: [0; 16],
        flags: kind | NO_PACKET_INFORMATION,
        rest: [0; 22],
    };
    if name.is_empty() || name.len() > 15 {
        return Err(io::Errno::INVAL);
    }
    request.name[..name.len()].copy_from_slice(name.as_bytes());
    const SET: rustix::ioctl::Opcode = opcode::write::<i32>(b'T', 202);
    // SAFETY: `TUNSETIFF` reads a `struct ifreq`, whatever size its number says, and writes the name back, which nobody needs.
    unsafe { ioctl(&device, Updater::<SET, Request>::new(&mut request))? };
    Ok(device)
}

pub fn index_of(name: &str) -> io::Result<u32> {
    let socket = socket_with(
        AddressFamily::INET,
        SocketType::DGRAM,
        SocketFlags::CLOEXEC,
        None,
    )?;
    name_to_index(&socket, name)
}

pub(crate) fn gateway(four: bool) -> IpAddr {
    if four {
        GATEWAY4.into()
    } else {
        GATEWAY6.into()
    }
}
