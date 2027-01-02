//! The internet as an isolated app sees it: it takes what leaves the room, and asks before it lets something through.
//!
//! An app lives in a network namespace of its own, whose only way out is a TUN device. [`inside::set_up`] makes it. [`run`] holds the
//! other end, outside of the room, and is everything that the app can reach: a name server, and a small network stack in which each
//! connection ends. For each one that may go on, it opens an ordinary socket of the owner.
//!
//! **After a no, it looks like no connection:** the network is unreachable, and names aren't found.

mod dns;
pub mod inside;
mod link;
mod names;
#[doc(hidden)]
pub mod netlink;
mod packet;
mod places;
mod right;
#[cfg(feature = "network-proof")]
pub mod shared;
mod ring;
mod tcp;
mod udp;

use crate::link::Link;
use crate::packet::{ICMP, ICMP6, TCP, UDP};
use crate::right::Right;
use crate::tcp::{Numbers, Tcp};
use crate::udp::Udp;
use doma_permissions::Gate;
use std::io::{self, ErrorKind};
use std::net::{IpAddr, SocketAddr};
use std::os::fd::OwnedFd;
use std::rc::Rc;
use std::sync::Arc;
use tokio::sync::{Notify, oneshot, watch};

/// What comes out of the descriptor and goes into it, one for each read and write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Medium {
    /// Bare IP packets, for the TUN device of a room: `IFF_TUN | IFF_NO_PI`.
    Ip,
    /// Ethernet frames, for the TAP device of a virtual machine: `IFF_TAP | IFF_NO_PI`, or a socket that keeps the frames apart.
    /// The machine has the addresses, the gateways and the name server from [`inside`]. There is no DHCP.
    Ethernet,
}

/// Finds the numbers of a name.
pub type Find = Arc<dyn Fn(&str) -> Vec<IpAddr> + Send + Sync>;

/// All of it is for tests. The default is this computer.
#[derive(Clone, Default)]
pub struct Options {
    /// Who answers for names, in place of the name servers in `/etc/resolv.conf`.
    pub name_servers: Option<Vec<SocketAddr>>,
    /// Who knows names like `printer.local`, in place of this computer.
    pub names_of_this_computer: Option<Find>,
}

/// The internet of one room. It ends when this is dropped, and all connections with it.
pub struct Running {
    changed: Arc<Notify>,
    ended: watch::Receiver<()>,
    _stop: oneshot::Sender<()>,
}

/// Starts it, in a thread of its own and in the network namespace of the caller. The futures of the gate run there, too, in a tokio
/// runtime with one thread. [`Gate::look`] is called there for each connection and has to be quick.
pub fn run(
    device: OwnedFd,
    medium: Medium,
    gate: Arc<dyn Gate>,
    options: Options,
) -> io::Result<Running> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let changed = Arc::new(Notify::new());
    let (stop, stopped) = oneshot::channel();
    let (end, ended) = watch::channel(());
    let again = changed.clone();
    let (ready, is_ready) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("room-net".into())
        .spawn(move || {
            let tasks = tokio::task::LocalSet::new();
            tasks.block_on(&runtime, async move {
                let net = match Net::new(device, medium, gate, options) {
                    Ok(net) => Rc::new(net),
                    Err(why) => return drop(ready.send(Err(why))),
                };
                let _ = ready.send(Ok(()));
                tokio::task::spawn_local(Udp::forget(net.clone()));
                tokio::select! {
                    why = net.serve() => tracing::debug!("the room's network has ended: {why}"),
                    () = net.check_again(&again) => {}
                    _ = stopped => {}
                }
            });
            drop(tasks);
            // Name lookups by the system can't be stopped, and nobody waits for them.
            runtime.shutdown_background();
            drop(end);
        })?;
    is_ready
        .recv()
        .map_err(|_| io::Error::from(ErrorKind::BrokenPipe))??;
    Ok(Running {
        changed,
        ended,
        _stop: stop,
    })
}

impl Running {
    /// The answers have changed: ends every connection that has no yes any more. New ones ask the gate anyway.
    pub fn check_again(&self) {
        self.changed.notify_one();
    }

    /// Waits until the descriptor ends. While it is open, the kernel keeps the network of the room, also when all of its programs have
    /// ended. So whoever has started the room has to drop this when they have.
    pub async fn ended(&mut self) {
        while self.ended.changed().await.is_ok() {}
    }
}

/// Everything of one room. Only one thread uses it.
struct Net {
    link: Link,
    right: Right,
    tcp: Tcp,
    udp: Udp,
    numbers: Numbers,
    options: Options,
}

/// So many packets at once. Then everything else has its turn.
const PACKETS: usize = 64;

impl Net {
    fn new(
        device: OwnedFd,
        medium: Medium,
        gate: Arc<dyn Gate>,
        options: Options,
    ) -> io::Result<Net> {
        Ok(Net {
            link: Link::new(device, medium)?,
            right: Right::new(gate)?,
            tcp: Tcp::default(),
            udp: Udp::default(),
            numbers: Numbers::default(),
            options,
        })
    }

    fn number(&self) -> u32 {
        self.numbers.next()
    }

    /// Takes what the room sends, until there is no room any more.
    async fn serve(self: &Rc<Self>) -> io::Error {
        let mut buffer = vec![0; 65536 + 14];
        loop {
            let mut ready = match self.link.device.ready(Link::INTEREST).await {
                Ok(ready) => ready,
                Err(why) => return why,
            };
            for _ in 0..PACKETS {
                match rustix::io::read(ready.get_inner(), &mut buffer) {
                    Ok(0) => return ErrorKind::UnexpectedEof.into(),
                    Ok(length) => self.take(&buffer[..length]),
                    Err(rustix::io::Errno::AGAIN) => {
                        ready.clear_ready();
                        break;
                    }
                    Err(rustix::io::Errno::INTR) => {}
                    Err(why) => return why.into(),
                }
            }
            tokio::task::yield_now().await;
        }
    }

    fn take(self: &Rc<Self>, bytes: &[u8]) {
        let Some(packet) = self.link.open(bytes) else {
            return;
        };
        // Nobody can answer to that.
        if packet.from.is_multicast() || packet.from.is_unspecified() {
            return;
        }
        match packet.protocol {
            TCP if !packet.to.is_multicast() => Tcp::receive(self, &packet),
            UDP => Udp::receive(self, &packet),
            ICMP | ICMP6 => Udp::receive_ping(self, &packet),
            _ => {}
        }
    }

    async fn check_again(&self, again: &Notify) {
        loop {
            again.notified().await;
            Tcp::check_again(self);
            Udp::check_again(self);
        }
    }
}

/// The gateway and what is around it, where nothing but the name server listens.
fn is_us(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => ip.octets()[..3] == inside::GATEWAY4.octets()[..3] && ip.octets()[3] < 8,
        IpAddr::V6(ip) => ip.segments()[..4] == inside::GATEWAY6.segments()[..4],
    }
}
