//! The network in the machine: only the machine itself, or one cable to `doma-vm`.

use std::io;
use std::net::IpAddr;

use doma_room_net::inside::{NSSWITCH_HOSTS, RESOLV_CONF, index_of};
use doma_room_net::netlink::{Netlink, address, default_route, turn_on};
use doma_vm::Network;

use crate::system::write;

/// The kernel calls the first card like this.
const CARD: &str = "eth0";

pub fn start(network: Option<&Network>) -> io::Result<()> {
    let kernel = Netlink::open()?;
    kernel.change(turn_on(index_of("lo")?, 0))?;
    let hosts = if network.is_some() {
        NSSWITCH_HOSTS
    } else {
        "hosts: files\n"
    };
    write(
        "/etc/nsswitch.conf",
        &format!("passwd: files\ngroup: files\n{hosts}"),
    )?;
    let Some(network) = network else {
        return Ok(());
    };
    let card = index_of(CARD)?;
    plain_frames();
    kernel.change(turn_on(card, network.mtu.into()))?;
    for (ip, prefix, gateway) in &network.addresses {
        let done = kernel
            .change(address(card, *ip, *prefix))
            .and_then(|()| kernel.change(default_route(card, ip.is_ipv6(), Some(*gateway))));
        match (ip, done) {
            // Without IPv6, everything else still works.
            (IpAddr::V6(_), Err(e)) => crate::say(&format!("no IPv6: {e}")),
            (_, done) => done?,
        }
    }
    write("/etc/resolv.conf", RESOLV_CONF)
}

/// A real card works out the checksums of what it sends. Nobody does that here, so the kernel has to.
fn plain_frames() {
    /// `struct ethtool_value` and what it asks: no checksums from the card, which also means whole packets.
    #[repr(C)]
    struct Value(u32, u32);
    const TURN_OFF_CHECKSUMS: Value = Value(0x17, 0);
    let mut value = TURN_OFF_CHECKSUMS;
    // SAFETY: all zeros is a request without a name, and `value` stays until the call is over.
    let done = unsafe {
        let mut request: libc::ifreq = std::mem::zeroed();
        for (to, from) in request.ifr_name.iter_mut().zip(CARD.bytes()) {
            *to = from as libc::c_char;
        }
        request.ifr_ifru.ifru_data = (&raw mut value).cast();
        let socket = libc::socket(libc::AF_INET, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0);
        libc::ioctl(socket, libc::SIOCETHTOOL as libc::Ioctl, &mut request)
    };
    if done != 0 {
        crate::say(&format!("checksums: {}", io::Error::last_os_error()));
    }
}
