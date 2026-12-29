//! UDP and `ping`: each port of the app has one socket of the owner, and hears only from those that the app may talk to.

use crate::Net;
use crate::link::{Quote, Unreachable};
use crate::packet::{ICMP, ICMP6, Packet, UDP, be16};
use crate::right::May;
use doma_permissions::{Request, Verdict};
use socket2::{Domain, Protocol, SockRef, Socket, Type};
use std::cell::RefCell;
use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::UdpSocket;
use tokio::sync::{Notify, Semaphore};
use tokio::task::AbortHandle;
use tokio::time::{Instant, sleep_until};

/// A conversation is forgotten when nobody has said anything for this long. The next packet asks the gate again.
const SILENCE: Duration = Duration::from_secs(180);
const PORTS: usize = 512;
const CONVERSATIONS: usize = 4096;
/// What waits for the owner in each conversation, in bytes. The rest is lost, and whoever uses UDP is ready for that.
const WAITING: usize = 16 * 1024;
/// After this, a no is looked at again.
const NO_COUNTS_FOR: Duration = Duration::from_secs(10);
/// No question for a name is longer.
pub const LONGEST_QUESTION: usize = 1024;
/// Names that are looked up at the same time.
const NAMES: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Port {
    app: SocketAddr,
    /// `ping`. Its number is in place of the port.
    is_ping: bool,
}

struct Talk {
    right: Right,
    last: Instant,
}

enum Right {
    /// The question is open.
    Waits(Vec<Vec<u8>>, Quote),
    Yes(Vec<Request>),
    No,
}

struct Open {
    socket: Rc<UdpSocket>,
    listener: AbortHandle,
}

pub struct Udp {
    /// By the port of the app and whom it talks to.
    talks: RefCell<HashMap<(Port, SocketAddr), Talk>>,
    ports: RefCell<HashMap<Port, Open>>,
    began: Notify,
    names: Arc<Semaphore>,
    buffer: RefCell<Vec<u8>>,
}

impl Default for Udp {
    fn default() -> Self {
        Udp {
            talks: RefCell::default(),
            ports: RefCell::default(),
            began: Notify::new(),
            names: Arc::new(Semaphore::new(NAMES)),
            buffer: RefCell::new(vec![0; 65536]),
        }
    }
}

impl Udp {
    pub fn receive(net: &Rc<Net>, packet: &Packet) {
        let bytes = packet.body;
        let Some((from, to, length)) = be16(bytes, 0)
            .zip(be16(bytes, 2))
            .zip(be16(bytes, 4))
            .map(|((from, to), length)| (from, to, usize::from(length)))
        else {
            return;
        };
        let Some(data) = bytes.get(8..length) else {
            return;
        };
        let (app, to) = (
            SocketAddr::new(packet.from, from),
            SocketAddr::new(packet.to, to),
        );
        if to.port() == 53 {
            return Udp::look_up(net, app, to, data);
        }
        if crate::dns::is_for_everybody(net, to) {
            return Udp::look_up(net, app, to, data);
        }
        let port = Port {
            app,
            is_ping: false,
        };
        Udp::send(net, port, to, packet, data);
    }

    /// `ping`: whether somebody is there.
    pub fn receive_ping(net: &Rc<Net>, packet: &Packet) {
        let asks = if packet.to.is_ipv4() { 8 } else { 128 };
        let Some(number) = be16(packet.body, 4).filter(|_| packet.body[..2] == [asks, 0]) else {
            return;
        };
        if crate::is_us(packet.to) {
            let mut head = packet.body.to_vec();
            head[0] = if packet.to.is_ipv4() { 0 } else { 129 };
            return net.link.send(
                packet.to,
                packet.from,
                packet.protocol,
                &mut head,
                [&[], &[]],
            );
        }
        let port = Port {
            app: SocketAddr::new(packet.from, number),
            is_ping: true,
        };
        Udp::send(
            net,
            port,
            SocketAddr::new(packet.to, 0),
            packet,
            packet.body,
        );
    }

    fn look_up(net: &Rc<Net>, app: SocketAddr, to: SocketAddr, data: &[u8]) {
        if data.len() > LONGEST_QUESTION {
            return;
        }
        let Ok(place) = net.udp.names.clone().try_acquire_owned() else {
            return;
        };
        let (net, query) = (net.clone(), data.to_vec());
        tokio::task::spawn_local(async move {
            let _place = place;
            let Some(answer) = crate::dns::answer(&net, &query, true).await else {
                return;
            };
            if !to.ip().is_multicast() {
                return answer_from(&net, to, app, &answer);
            }
            // Nobody at home answers for a name that isn't there.
            if crate::dns::found_something(&answer) {
                let us = crate::inside::gateway(app.is_ipv4());
                // Whoever has the port of mDNS listens to the group, and others to themselves.
                let app = if app.port() == 5353 { to } else { app };
                answer_from(&net, SocketAddr::new(us, 5353), app, &answer);
            }
        });
    }

    fn send(net: &Rc<Net>, port: Port, to: SocketAddr, packet: &Packet, data: &[u8]) {
        let key = (port, to);
        let mut talks = net.udp.talks.borrow_mut();
        let old = |t: &Talk| matches!(t.right, Right::No) && t.last.elapsed() > NO_COUNTS_FOR;
        if talks.get(&key).is_some_and(old) {
            talks.remove(&key);
        }
        if let Some(talk) = talks.get_mut(&key) {
            if !matches!(talk.right, Right::No) {
                talk.last = Instant::now();
            }
            match &mut talk.right {
                Right::Yes(_) => {
                    drop(talks);
                    pass_on(net, port, to, &Quote::of(packet), data);
                }
                Right::Waits(waiting, _) => {
                    let bytes: usize = waiting.iter().map(|w| w.len() + 64).sum();
                    if bytes + data.len() <= WAITING {
                        waiting.push(data.to_vec());
                    }
                }
                Right::No => net
                    .link
                    .unreachable(&Quote::of(packet), Unreachable::Network),
            }
            return;
        }
        if crate::is_us(to.ip()) {
            return net
                .link
                .unreachable(&Quote::of(packet), Unreachable::Network);
        }
        if talks.len() >= CONVERSATIONS && !forget_oldest(&mut talks) {
            return;
        }
        let mut waiting = Vec::new();
        if data.len() <= WAITING {
            waiting.push(data.to_vec());
        }
        let right = Right::Waits(waiting, Quote::of(packet));
        let last = Instant::now();
        talks.insert(key, Talk { right, last });
        net.udp.began.notify_one();
        let net = net.clone();
        tokio::task::spawn_local(async move {
            let real_port = (!port.is_ping).then_some(to.port());
            let may = net.right.reach(to.ip(), real_port).await;
            Udp::decided(&net, port, to, may);
        });
    }

    fn decided(net: &Rc<Net>, port: Port, to: SocketAddr, may: May) {
        let mut talks = net.udp.talks.borrow_mut();
        let Some(talk) = talks.get_mut(&(port, to)) else {
            return;
        };
        talk.last = Instant::now();
        let right = match &may {
            May::Yes(requests) => Right::Yes(requests.clone()),
            May::No => Right::No,
            May::Silent => {
                talks.remove(&(port, to));
                return;
            }
        };
        let Right::Waits(waiting, quote) = std::mem::replace(&mut talk.right, right) else {
            return;
        };
        drop(talks);
        if may == May::No {
            return net.link.unreachable(&quote, Unreachable::Network);
        }
        for data in waiting {
            pass_on(net, port, to, &quote, &data);
        }
    }

    /// Ends the conversations that have no yes any more, and asks anew about those with a no.
    pub fn check_again(net: &Net) {
        net.udp
            .talks
            .borrow_mut()
            .retain(|_, talk| match &talk.right {
                Right::Waits(..) => true,
                Right::Yes(requests) => net.right.look(requests) == Verdict::Yes,
                Right::No => false,
            });
        net.udp.close_unused();
    }

    fn close_unused(&self) {
        let talks = self.talks.borrow();
        let used: std::collections::HashSet<Port> = talks.keys().map(|(port, _)| *port).collect();
        self.ports.borrow_mut().retain(|port, open| {
            let keep = used.contains(port);
            if !keep {
                open.listener.abort();
            }
            keep
        });
    }

    /// Forgets conversations when their time has come. While there are none, nothing wakes up.
    pub async fn forget(net: Rc<Net>) {
        loop {
            let oldest = net.udp.talks.borrow().values().map(|t| t.last).min();
            let Some(oldest) = oldest else {
                net.udp.began.notified().await;
                continue;
            };
            sleep_until(oldest + SILENCE).await;
            // A question can be open for longer, and its packets wait with it.
            let now = Instant::now();
            net.udp.talks.borrow_mut().retain(|_, talk| {
                if matches!(talk.right, Right::Waits(..)) {
                    talk.last = now;
                }
                now < talk.last + SILENCE
            });
            net.udp.close_unused();
        }
    }
}

/// Makes space for a new conversation. `false`: all of them wait for the owner.
fn forget_oldest(talks: &mut HashMap<(Port, SocketAddr), Talk>) -> bool {
    let oldest = talks
        .iter()
        .filter(|(_, talk)| !matches!(talk.right, Right::Waits(..)))
        .min_by_key(|(_, talk)| talk.last)
        .map(|(key, _)| *key);
    oldest.is_some_and(|key| talks.remove(&key).is_some())
}

fn answer_from(net: &Net, from: SocketAddr, to: SocketAddr, data: &[u8]) {
    let Ok(length) = u16::try_from(data.len() + 8) else {
        return;
    };
    let mut head = [0; 8];
    head[..2].copy_from_slice(&from.port().to_be_bytes());
    head[2..4].copy_from_slice(&to.port().to_be_bytes());
    head[4..6].copy_from_slice(&length.to_be_bytes());
    net.link
        .send(from.ip(), to.ip(), UDP, &mut head, [data, &[]]);
}

/// Sends a packet that may go out.
fn pass_on(net: &Rc<Net>, port: Port, to: SocketAddr, quote: &Quote, data: &[u8]) {
    let socket = match socket_for(net, port) {
        Ok(Some(socket)) => socket,
        Ok(None) => return,
        Err(why) => return tracing::debug!("no socket for the room: {why}"),
    };
    // Without tokio, which knows only later that a new socket takes something.
    let Err(why) = SockRef::from(&*socket).send_to(data, &to.into()) else {
        return;
    };
    match why.kind() {
        // It was lost on the way, as happens with UDP, or the error is about an earlier one.
        io::ErrorKind::WouldBlock | io::ErrorKind::ConnectionRefused => {}
        io::ErrorKind::HostUnreachable => net.link.unreachable(quote, Unreachable::Host),
        _ => net.link.unreachable(quote, Unreachable::Network),
    }
}

fn socket_for(net: &Rc<Net>, port: Port) -> io::Result<Option<Rc<UdpSocket>>> {
    let mut ports = net.udp.ports.borrow_mut();
    if let Some(open) = ports.get(&port) {
        return Ok(Some(open.socket.clone()));
    }
    if ports.len() >= PORTS {
        return Ok(None);
    }
    let four = port.app.is_ipv4();
    let domain = if four { Domain::IPV4 } else { Domain::IPV6 };
    let protocol = match (port.is_ping, four) {
        (false, _) => Protocol::UDP,
        // The kernel lets everybody use these two for `ping`.
        (true, true) => Protocol::ICMPV4,
        (true, false) => Protocol::ICMPV6,
    };
    let socket = Socket::new(domain, Type::DGRAM, Some(protocol))?;
    let any: IpAddr = match four {
        true => Ipv4Addr::UNSPECIFIED.into(),
        false => Ipv6Addr::UNSPECIFIED.into(),
    };
    socket.bind(&SocketAddr::new(any, 0).into())?;
    socket.set_nonblocking(true)?;
    // A fast video comes in bursts. The kernel gives as much as it allows.
    let _ = socket.set_recv_buffer_size(1 << 20);
    let socket = Rc::new(UdpSocket::from_std(socket.into())?);
    let task = tokio::task::spawn_local(listen(net.clone(), port, socket.clone()));
    let open = Open {
        socket: socket.clone(),
        listener: task.abort_handle(),
    };
    ports.insert(port, open);
    Ok(Some(socket))
}

/// Everything that comes back for one port of the app.
async fn listen(net: Rc<Net>, port: Port, socket: Rc<UdpSocket>) {
    loop {
        if let Err(why) = socket.readable().await {
            return tracing::debug!("a socket of the room has ended: {why}");
        }
        for _ in 0..64 {
            let mut buffer = net.udp.buffer.borrow_mut();
            let (length, from) = match socket.try_recv_from(&mut buffer) {
                Ok(got) => got,
                Err(why) if why.kind() == io::ErrorKind::WouldBlock => break,
                // The internet has said that a packet didn't arrive.
                Err(_) => continue,
            };
            // Only those hear and speak here that the app has written to, and may write to.
            let from = SocketAddr::new(from.ip(), if port.is_ping { 0 } else { from.port() });
            let mut talks = net.udp.talks.borrow_mut();
            let Some(talk) = talks.get_mut(&(port, from)) else {
                continue;
            };
            if !matches!(talk.right, Right::Yes(_)) {
                continue;
            }
            talk.last = Instant::now();
            drop(talks);
            if port.is_ping {
                came_back(&net, port, from.ip(), &mut buffer[..length]);
            } else {
                answer_from(&net, from, port.app, &buffer[..length]);
            }
        }
        tokio::task::yield_now().await;
    }
}

/// An answer to `ping`, with the number that the app has given it.
fn came_back(net: &Net, port: Port, from: IpAddr, message: &mut [u8]) {
    let (answers, protocol) = if from.is_ipv4() {
        (0, ICMP)
    } else {
        (129, ICMP6)
    };
    if message.len() < 8 || message[0] != answers {
        return;
    }
    message[4..6].copy_from_slice(&port.app.port().to_be_bytes());
    net.link
        .send(from, port.app.ip(), protocol, message, [&[], &[]]);
}
