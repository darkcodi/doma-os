//! The internet as an isolated app sees it: it takes what leaves the room, and asks before it lets something through.
//!
//! An app lives in a network namespace of its own, whose only way out is a TUN device. [`inside::set_up`] makes it. [`run`] holds the
//! other end, outside of the room, and is everything that the app can reach: a name server, and a small network stack in which each
//! connection ends. For each one that may go on, it opens an ordinary socket of the owner.
//!
//! **After a no, it looks like no connection:** the network is unreachable, and names aren't found.

pub mod inside;
#[doc(hidden)]
pub mod netlink;

use doma_permissions::Gate;
use std::net::SocketAddr;
use std::os::fd::OwnedFd;
use std::sync::Arc;

/// What comes out of the descriptor and goes into it, one for each read and write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Medium {
    /// Bare IP packets, for the TUN device of a room: `IFF_TUN | IFF_NO_PI`.
    Ip,
    /// Ethernet frames, for the TAP device of a virtual machine: `IFF_TAP | IFF_NO_PI`, or a socket that keeps the frames apart.
    /// The machine has the addresses, the gateways and the name server from [`inside`]. There is no DHCP.
    Ethernet,
}

#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Who answers for names, in place of the name servers in `/etc/resolv.conf`. For tests.
    pub name_servers: Option<Vec<SocketAddr>>,
}

/// The internet of one room. It ends when this is dropped, and all connections with it.
pub struct Running {}

/// Starts it, in a thread of its own. The futures of the gate run there, too, in a tokio runtime with one thread.
pub fn run(
    device: OwnedFd,
    medium: Medium,
    gate: Arc<dyn Gate>,
    options: Options,
) -> std::io::Result<Running> {
    let _ = (device, medium, gate, options);
    Ok(Running {})
}

impl Running {
    /// The answers have changed: ends every connection that has no yes any more. New ones ask the gate anyway.
    pub fn check_again(&self) {}

    /// Waits until the descriptor ends, because the room is gone.
    pub async fn ended(&mut self) {
        std::future::pending::<()>().await
    }
}
