//! Each TCP connection of the app ends here, and goes on as a connection of the owner.
//!
//! The other end is always this computer's or a virtual machine's kernel, a few microseconds away, over a way that loses nothing
//! and keeps the order. So this is a small TCP: no congestion control, and what comes out of order has to come again. The connection
//! outside is the kernel's, with everything that the internet needs.

use crate::Net;
use crate::link::{Quote, Unreachable};
use crate::packet::{Packet, TCP, be16, be32};
use crate::right::May;
use crate::ring::{Budget, Ring, slices};
use doma_permissions::{Request, Verdict};
use socket2::{SockRef, TcpKeepalive};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::io::{self, ErrorKind};
use std::net::{Shutdown, SocketAddr};
use std::rc::Rc;
use std::time::Duration;
use tokio::net::{TcpSocket, TcpStream, UnixStream};
use tokio::sync::Notify;
use tokio::time::{Instant, sleep, sleep_until};

/// Connections of one room, with those that wait for an answer. What comes on top gets none, and the app's kernel tries again.
const CONNECTIONS: usize = 2048;
/// What the app may send before the internet has taken it. It is kept here only if the internet is slower.
const UP: usize = 192 * 1024;
/// How far to shift the number that says so, because it has only 16 bits.
const SCALE: u8 = 2;

const FIN: u8 = 1;
const SYN: u8 = 2;
const RST: u8 = 4;
const PSH: u8 = 8;
const ACK: u8 = 16;

/// The app's side first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Flow {
    app: SocketAddr,
    to: SocketAddr,
}

#[derive(Default)]
pub struct Tcp {
    flows: RefCell<HashMap<Flow, Rc<Connection>>>,
    budget: Budget,
}

/// What the app has sent, without its addresses.
struct Segment<'a> {
    sequence: u32,
    acknowledged: u32,
    flags: u8,
    window: u16,
    options: &'a [u8],
    data: &'a [u8],
}

struct Connection {
    flow: Flow,
    /// Something is different that the task of this connection has to know.
    changed: Notify,
    state: RefCell<State>,
    /// What the answers of the owner were about.
    requests: RefCell<Vec<Request>>,
}

struct State {
    /// `None`: it waits for the owner or for the internet.
    outside: Option<Rc<Outside>>,
    quote: Quote,
    /// When the app has knocked last.
    knocked: Instant,
    end: Option<End>,

    /// The next byte that the app has to send.
    next_in: u32,
    /// What the last packet to the app has said about that, and the first byte that the app may not send yet.
    said: u32,
    edge: u32,
    up: VecDeque<u8>,
    app_ended: bool,
    asks_for_life: bool,

    /// The first byte that the app hasn't acknowledged, the next one to send, and the first one that was never sent.
    first: u32,
    next: u32,
    never: u32,
    down: Ring,
    outside_ended: bool,
    end_arrived: bool,

    /// The app has acknowledged the very first answer.
    is_open: bool,
    window: usize,
    /// How far to shift what the app says about its window. `None`: it doesn't know about that, and gets no such number either.
    scale: Option<u8>,
    largest: usize,
    repeats: u8,

    timer: Option<(For, Instant)>,
    tries: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    /// Both sides have said everything.
    Done,
    /// The app has cut it, or is gone.
    ByApp,
    /// The other end has, or the app doesn't answer any more, or the owner has changed the answer.
    Cut,
}

/// What a timer waits for. There is none while nothing is on its way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum For {
    /// What was sent has to be acknowledged.
    Arrival,
    /// The app takes nothing at the moment. It says so when it does, and in case that was lost, it is asked, less and less often.
    Space,
    /// The app has said that it sends nothing more. Does it still listen, or has it closed? Asked less and less often.
    Listener,
}

impl For {
    fn wait(self, tries: u32) -> Duration {
        let (first, longest) = match self {
            For::Arrival => (Duration::from_millis(200), Duration::from_secs(20)),
            For::Space => (Duration::from_millis(500), Duration::MAX),
            For::Listener => (Duration::from_secs(60), Duration::MAX),
        };
        first.saturating_mul(1 << tries.min(20)).min(longest)
    }
}

/// So often the same bytes go to an app that doesn't acknowledge them, for more than two minutes.
const TRIES: u32 = 12;

/// The kernel of the app knocks again at the latest after 64 seconds, as long as the app waits.
const GIVEN_UP: Duration = Duration::from_secs(70);

/// Where a connection goes on.
pub enum Outside {
    Net(TcpStream),
    /// Our own name server.
    Us(UnixStream),
}

macro_rules! either {
    ($outside:expr, $stream:ident => $do:expr) => {
        match $outside {
            Outside::Net($stream) => $do,
            Outside::Us($stream) => $do,
        }
    };
}

impl Outside {
    async fn readable(&self) -> io::Result<()> {
        either!(self, s => s.readable().await)
    }

    async fn writable(&self) -> io::Result<()> {
        either!(self, s => s.writable().await)
    }

    fn write(&self, piece: [&[u8]; 2]) -> io::Result<usize> {
        either!(self, s => s.try_write_vectored(&slices(piece)))
    }

    fn say_end(&self) {
        let _ = either!(self, s => SockRef::from(s).shutdown(Shutdown::Write));
    }

    /// The app wants to know whether the other end is still there. Its own packets for that end here, so the kernel sends some.
    fn keep_asking(&self) {
        if let Outside::Net(stream) = self {
            let often = TcpKeepalive::new().with_time(Duration::from_secs(60));
            let _ = SockRef::from(stream).set_tcp_keepalive(&often);
        }
    }

    /// Lets the other end know that this was no ordinary end.
    fn cut(&self) {
        if let Outside::Net(stream) = self {
            let _ = SockRef::from(stream).set_linger(Some(Duration::ZERO));
        }
    }
}

impl Tcp {
    pub fn receive(net: &Rc<Net>, packet: &Packet) {
        let Some((flow, segment)) = read(packet) else {
            return;
        };
        let known = net.tcp.flows.borrow().get(&flow).cloned();
        match known {
            Some(connection) => connection.receive(net, packet, &segment),
            None if segment.flags & (SYN | ACK | RST) == SYN => {
                Tcp::begin(net, flow, packet, &segment);
            }
            None if segment.flags & RST == 0 => refuse(net, flow, &segment),
            None => {}
        }
    }

    fn begin(net: &Rc<Net>, flow: Flow, packet: &Packet, segment: &Segment) {
        let mut flows = net.tcp.flows.borrow_mut();
        if flows.len() >= CONNECTIONS {
            return;
        }
        let connection = Rc::new(Connection {
            flow,
            changed: Notify::new(),
            state: RefCell::new(State::new(packet, segment)),
            requests: RefCell::default(),
        });
        flows.insert(flow, connection.clone());
        let net = net.clone();
        tokio::task::spawn_local(async move {
            connection.live(&net).await;
            let mut state = connection.state.borrow_mut();
            state.down.release(&net.tcp.budget);
            let mut flows = net.tcp.flows.borrow_mut();
            if flows.get(&flow).is_some_and(|c| Rc::ptr_eq(c, &connection)) {
                flows.remove(&flow);
            }
        });
    }

    /// Ends every connection that has no yes any more.
    pub fn check_again(net: &Net) {
        for connection in net.tcp.flows.borrow().values() {
            let requests = connection.requests.borrow();
            if !requests.is_empty() && net.right.look(&requests) != Verdict::Yes {
                connection.end(End::Cut);
            }
        }
    }
}

fn read<'a>(packet: &Packet<'a>) -> Option<(Flow, Segment<'a>)> {
    let bytes = packet.body;
    let head: &[u8; 20] = bytes.first_chunk()?;
    let start = usize::from(head[12] >> 4) * 4;
    let flow = Flow {
        app: SocketAddr::new(packet.from, be16(bytes, 0)?),
        to: SocketAddr::new(packet.to, be16(bytes, 2)?),
    };
    let segment = Segment {
        sequence: be32(bytes, 4)?,
        acknowledged: be32(bytes, 8)?,
        flags: head[13],
        window: be16(bytes, 14)?,
        options: bytes.get(20..start)?,
        data: &bytes[start..],
    };
    (flow.app.port() != 0 && flow.to.port() != 0).then_some((flow, segment))
}

/// The largest piece and the scale of the window, from the first packet.
fn options(mut bytes: &[u8]) -> (usize, Option<u8>) {
    // What counts for somebody who says nothing.
    let (mut largest, mut scale) = (536, None);
    while let Some(&kind) = bytes.first() {
        let length = match kind {
            0 => break,
            1 => 1,
            _ => usize::from(bytes.get(1).copied().unwrap_or(0)).max(2),
        };
        match (kind, bytes.get(2..length)) {
            (2, Some(&[a, b])) => largest = usize::from(u16::from_be_bytes([a, b])),
            (3, Some(&[shift])) => scale = Some(shift.min(14)),
            _ => {}
        }
        bytes = bytes.get(length..).unwrap_or(&[]);
    }
    (largest.max(536), scale)
}

/// Says that nobody listens there.
fn refuse(net: &Net, flow: Flow, segment: &Segment) {
    let (sequence, flags) = match segment.flags & ACK {
        0 => (0, RST | ACK),
        _ => (segment.acknowledged, RST),
    };
    let mut after = segment.sequence.wrapping_add(segment.data.len() as u32);
    after = after.wrapping_add(u32::from(segment.flags & SYN != 0));
    after = after.wrapping_add(u32::from(segment.flags & FIN != 0));
    send(net, flow, [sequence, after], flags, 0, &[0; 8], [&[], &[]]);
}

fn send(
    net: &Net,
    flow: Flow,
    [sequence, acknowledged]: [u32; 2],
    flags: u8,
    window: u16,
    options: &[u8; 8],
    data: [&[u8]; 2],
) {
    let mut head = [0; 28];
    let length = if flags & SYN != 0 { 28 } else { 20 };
    head[..2].copy_from_slice(&flow.to.port().to_be_bytes());
    head[2..4].copy_from_slice(&flow.app.port().to_be_bytes());
    head[4..8].copy_from_slice(&sequence.to_be_bytes());
    head[8..12].copy_from_slice(&acknowledged.to_be_bytes());
    head[12] = (length as u8 / 4) << 4;
    head[13] = flags;
    head[14..16].copy_from_slice(&window.to_be_bytes());
    head[20..].copy_from_slice(options);
    let (from, to) = (flow.to.ip(), flow.app.ip());
    net.link.send(from, to, TCP, &mut head[..length], data);
}

impl State {
    fn new(packet: &Packet, segment: &Segment) -> State {
        let (largest, scale) = options(segment.options);
        let next_in = segment.sequence.wrapping_add(1);
        State {
            outside: None,
            quote: Quote::of(packet),
            knocked: Instant::now(),
            end: None,
            next_in,
            said: next_in,
            edge: next_in,
            up: VecDeque::new(),
            app_ended: false,
            asks_for_life: false,
            first: 0,
            next: 0,
            never: 0,
            down: Ring::default(),
            outside_ended: false,
            end_arrived: false,
            is_open: false,
            // This one is never scaled.
            window: segment.window.into(),
            scale,
            largest: largest.min(largest_piece(packet.to.is_ipv4())),
            repeats: 0,
            timer: None,
            tries: 0,
        }
    }

    /// On its way to the app, with the end of the connection as one byte.
    fn on_its_way(&self) -> usize {
        self.next.wrapping_sub(self.first) as usize
    }

    fn wants_more(&self, budget: &Budget) -> bool {
        self.outside.is_some() && !self.outside_ended && !self.down.is_full(budget)
    }

    /// What the task of the connection waits for.
    fn waits(&self, budget: &Budget) -> (bool, bool, bool, bool) {
        (
            self.end.is_some(),
            self.wants_more(budget),
            !self.up.is_empty(),
            self.timer.is_some(),
        )
    }

    /// Sets the timer for what is on its way now. `anew`: something has moved.
    fn set_timer(&mut self, anew: bool) {
        let what = if self.on_its_way() > 0 {
            For::Arrival
        } else if self.down.len() > 0 {
            For::Space
        } else if self.app_ended && !self.outside_ended {
            For::Listener
        } else {
            self.timer = None;
            self.tries = 0;
            return;
        };
        match self.timer {
            Some((before, _)) if before == what && !anew => {}
            _ => {
                self.tries = 0;
                self.timer = Some((what, Instant::now() + what.wait(0)));
            }
        }
    }

    fn is_done(&self) -> bool {
        self.app_ended && self.up.is_empty() && self.end_arrived
    }
}

/// How much data fits into one packet to the app, or from it.
fn largest_piece(four: bool) -> usize {
    usize::from(crate::inside::MTU) - if four { 40 } else { 60 }
}

enum Refused {
    /// Nobody listens there.
    Closed,
    Unreachable(Unreachable),
    /// Nothing has come back.
    Silent,
}

impl Refused {
    fn from(why: &io::Error) -> Refused {
        match why.kind() {
            ErrorKind::ConnectionRefused | ErrorKind::ConnectionReset => Refused::Closed,
            ErrorKind::TimedOut => Refused::Silent,
            ErrorKind::HostUnreachable => Refused::Unreachable(Unreachable::Host),
            _ if matches!(why.raw_os_error(), Some(23 | 24 | 105 | 12)) => {
                tracing::warn!("no more connections for this room: {why}");
                Refused::Silent
            }
            _ => Refused::Unreachable(Unreachable::Network),
        }
    }
}

impl Connection {
    /// From the first packet to the last.
    async fn live(&self, net: &Rc<Net>) {
        let opened = tokio::select! {
            opened = self.open(net) => opened,
            () = self.given_up() => return,
        };
        let why = match opened {
            Ok(outside) => {
                let outside = Rc::new(outside);
                self.answer(net, outside.clone());
                return self.carry(net, &outside).await;
            }
            Err(why) => why,
        };
        let (quote, next_in) = {
            let state = self.state.borrow();
            (state.quote.clone(), state.next_in)
        };
        match why {
            Refused::Closed => {
                let flags = RST | ACK;
                send(net, self.flow, [0, next_in], flags, 0, &[0; 8], [&[], &[]]);
            }
            Refused::Unreachable(why) => {
                net.link.unreachable(&quote, why);
                // The kernel of the room forgets about this if the app is still in the middle of its call.
                sleep(Duration::from_millis(3)).await;
                net.link.unreachable(&quote, why);
            }
            Refused::Silent => {}
        }
    }

    async fn given_up(&self) {
        while self.state.borrow().end.is_none() {
            self.changed.notified().await;
        }
    }

    async fn open(&self, net: &Rc<Net>) -> Result<Outside, Refused> {
        let to = self.flow.to;
        if to.port() == 53 {
            let (ours, theirs) = UnixStream::pair().map_err(|_| Refused::Silent)?;
            tokio::task::spawn_local(crate::dns::over_tcp(net.clone(), ours));
            return Ok(Outside::Us(theirs));
        }
        if crate::is_us(to.ip()) {
            return Err(Refused::Closed);
        }
        match net.right.reach(to.ip(), Some(to.port())).await {
            May::Yes(requests) => *self.requests.borrow_mut() = requests,
            May::No => return Err(Refused::Unreachable(Unreachable::Network)),
            May::Silent => return Err(Refused::Silent),
        }
        // The answer took so long that nobody waits any more. Another try of the app has a connection of its own.
        if self.state.borrow().knocked.elapsed() > GIVEN_UP {
            return Err(Refused::Silent);
        }
        let socket = match to {
            SocketAddr::V4(_) => TcpSocket::new_v4(),
            SocketAddr::V6(_) => TcpSocket::new_v6(),
        };
        let connected = async { socket?.connect(to).await }.await;
        let stream = connected.map_err(|why| Refused::from(&why))?;
        // It is the app that decides when something small goes out.
        let _ = stream.set_nodelay(true);
        // This computer got the number a moment ago.
        if stream.local_addr().is_ok_and(|own| own.ip() == to.ip()) {
            return Err(Refused::Unreachable(Unreachable::Network));
        }
        Ok(Outside::Net(stream))
    }

    /// The internet has said yes, so the app hears it, too.
    fn answer(&self, net: &Net, outside: Rc<Outside>) {
        let mut state = self.state.borrow_mut();
        state.outside = Some(outside);
        state.first = net.number();
        state.next = state.first.wrapping_add(1);
        state.never = state.next;
        self.say_hello(net, &mut state);
        state.set_timer(true);
    }

    fn say_hello(&self, net: &Net, state: &mut State) {
        let largest = largest_piece(self.flow.to.is_ipv4()) as u16;
        let [a, b] = largest.to_be_bytes();
        let mut options = [2, 4, a, b, 1, 3, 3, SCALE];
        if state.scale.is_none() {
            options[4..].copy_from_slice(&[1, 1, 1, 1]);
        }
        state.said = state.next_in;
        state.edge = state.next_in.wrapping_add(0xffff);
        let numbers = [state.first, state.next_in];
        let flags = SYN | ACK;
        send(net, self.flow, numbers, flags, 0xffff, &options, [&[], &[]]);
    }

    async fn carry(&self, net: &Net, outside: &Outside) {
        loop {
            let (more, rest, timer) = {
                let state = self.state.borrow();
                if state.end.is_some() {
                    break;
                }
                let more = state.wants_more(&net.tcp.budget);
                (more, !state.up.is_empty(), state.timer)
            };
            let when = timer.map_or_else(Instant::now, |(_, when)| when);
            tokio::select! {
                _ = outside.readable(), if more => {
                    let mut state = self.state.borrow_mut();
                    self.fetch(net, &mut state, false);
                }
                _ = outside.writable(), if rest => self.pass_on(net),
                () = self.changed.notified() => {}
                () = sleep_until(when), if timer.is_some() => self.overdue(net),
            }
        }
        let state = self.state.borrow();
        if state.end != Some(End::Done) {
            outside.cut();
        }
        if state.end == Some(End::Cut) {
            let numbers = [state.next, state.next_in];
            send(net, self.flow, numbers, RST | ACK, 0, &[0; 8], [&[], &[]]);
        }
    }

    fn end(&self, end: End) {
        self.state.borrow_mut().end.get_or_insert(end);
        self.changed.notify_one();
    }

    /// A packet from the app.
    fn receive(&self, net: &Net, packet: &Packet, segment: &Segment) {
        let mut state = self.state.borrow_mut();
        let state = &mut *state;
        let before = state.waits(&net.tcp.budget);
        if state.outside.is_none() {
            // The same first packet once more, or one of a new try with the same port.
            if segment.flags & RST != 0 {
                state.end.get_or_insert(End::ByApp);
            } else if segment.flags & (SYN | ACK) == SYN {
                let (end, new) = (state.end, State::new(packet, segment));
                *state = State { end, ..new };
            }
        } else if state.end.is_none() {
            self.take(net, state, segment);
            if state.is_done() {
                state.end.get_or_insert(End::Done);
            }
        }
        if state.waits(&net.tcp.budget) != before {
            self.changed.notify_one();
        }
    }

    fn take(&self, net: &Net, state: &mut State, segment: &Segment) {
        // How much of this the app has sent before. Negative: something is missing in front of it.
        let again = state.next_in.wrapping_sub(segment.sequence) as i32;
        if segment.flags & RST != 0 {
            if (-(UP as i32)..=0).contains(&again) {
                state.end.get_or_insert(End::ByApp);
            }
            return;
        }
        if segment.flags & SYN != 0 {
            if again == 1 && !state.is_open {
                self.say_hello(net, state);
            } else {
                self.acknowledge(net, state);
            }
            return;
        }
        if segment.flags & ACK == 0 {
            return;
        }
        let ever_sent = state.never.wrapping_sub(state.first) as i32;
        let arrived = segment.acknowledged.wrapping_sub(state.first) as i32;
        if arrived > ever_sent {
            return self.acknowledge(net, state);
        }
        let mut moved = false;
        if arrived >= 0 {
            let window = usize::from(segment.window) << state.scale.unwrap_or(0);
            let nothing_new = arrived == 0 && segment.data.is_empty() && window == state.window;
            moved = arrived > 0 || window > state.window;
            state.window = window;
            if arrived > 0 {
                self.arrived(state, arrived as usize);
            } else if nothing_new && segment.flags & FIN == 0 && state.on_its_way() > 0 {
                // The app has told three times that something is missing.
                state.repeats = state.repeats.saturating_add(1);
                if state.repeats == 3 {
                    state.next = state.first;
                }
            }
        }
        let before = state.next_in;
        if again == 1 && segment.data.len() < 2 && state.is_open && !state.asks_for_life {
            state.asks_for_life = !state.app_ended;
            if let Some(outside) = state.outside.as_ref().filter(|_| state.asks_for_life) {
                outside.keep_asking();
            }
        }
        let must_answer = self.take_data(state, segment, again);
        // It may ask in this way whether there is space again.
        let nothing_taken = before == state.next_in && !segment.data.is_empty();
        if state.end.is_some() {
            return;
        }
        self.fetch(net, state, moved);
        if (must_answer && state.said != state.next_in) || nothing_taken || again != 0 {
            self.acknowledge(net, state);
        }
    }

    /// The app has so many bytes more.
    fn arrived(&self, state: &mut State, mut count: usize) {
        state.first = state.first.wrapping_add(count as u32);
        if (state.next.wrapping_sub(state.first) as i32) < 0 {
            state.next = state.first;
        }
        if !state.is_open {
            state.is_open = true;
            count -= 1;
        }
        state.end_arrived |= count > state.down.len();
        state.down.drop_front(count);
        state.repeats = 0;
    }

    /// Passes the data of a packet on. `true`: the app has to hear how far it came.
    fn take_data(&self, state: &mut State, segment: &Segment, again: i32) -> bool {
        let Ok(again) = usize::try_from(again) else {
            return true;
        };
        let Some(data) = segment.data.get(again..) else {
            return true;
        };
        let Some(outside) = state.outside.clone().filter(|_| !state.app_ended) else {
            return true;
        };
        let space = state.edge.wrapping_sub(state.next_in) as usize;
        let taken = &data[..data.len().min(space)];
        let mut rest = taken;
        if state.up.is_empty() && !rest.is_empty() {
            match outside.write([rest, &[]]) {
                Ok(count) => rest = &rest[count..],
                Err(why) if why.kind() == ErrorKind::WouldBlock => {}
                Err(_) => {
                    state.end.get_or_insert(End::Cut);
                    return false;
                }
            }
        }
        state.up.extend(rest);
        state.next_in = state.next_in.wrapping_add(taken.len() as u32);
        if segment.flags & FIN != 0 && taken.len() == data.len() {
            state.next_in = state.next_in.wrapping_add(1);
            state.app_ended = true;
            if state.up.is_empty() {
                outside.say_end();
            }
            return true;
        }
        !segment.data.is_empty()
    }

    /// The internet takes something again.
    fn pass_on(&self, net: &Net) {
        let mut state = self.state.borrow_mut();
        let state = &mut *state;
        let Some(outside) = state.outside.clone() else {
            return;
        };
        while !state.up.is_empty() {
            let (front, back) = state.up.as_slices();
            match outside.write([front, back]) {
                Ok(count) => drop(state.up.drain(..count)),
                Err(why) if why.kind() == ErrorKind::WouldBlock => break,
                Err(_) => {
                    state.end.get_or_insert(End::Cut);
                    return;
                }
            }
        }
        if state.up.is_empty() {
            state.up = VecDeque::new();
            if state.app_ended {
                outside.say_end();
            }
            if state.is_done() {
                state.end.get_or_insert(End::Done);
            }
        }
        // The app has stopped, and only we can tell it that there is space again.
        let left = state.edge.wrapping_sub(state.next_in) as usize;
        if left < UP / 2 && UP - state.up.len() >= UP / 2 && !state.app_ended {
            self.acknowledge(net, state);
        }
    }

    /// Gets what the internet has, and sends it to the app as far as the app takes it.
    fn fetch(&self, net: &Net, state: &mut State, mut moved: bool) {
        let Some(outside) = state.outside.clone() else {
            return;
        };
        while state.wants_more(&net.tcp.budget) {
            let mut space = state.down.space(&net.tcp.budget);
            let got = either!(&*outside, s => s.try_read_vectored(&mut space));
            match got {
                Ok(0) => state.outside_ended = true,
                Ok(count) => state.down.added(count),
                Err(why) if why.kind() == ErrorKind::WouldBlock => break,
                Err(_) => {
                    state.end.get_or_insert(End::Cut);
                    return;
                }
            }
            moved |= self.send_down(net, state);
        }
        moved |= self.send_down(net, state);
        state.set_timer(moved);
        if state.down.len() == 0 {
            state.down.release(&net.tcp.budget);
        }
    }

    /// Sends what is there and fits into the window of the app. `true` if that was something.
    fn send_down(&self, net: &Net, state: &mut State) -> bool {
        let mut sent = false;
        while state.is_open && state.end.is_none() {
            let on_its_way = state.on_its_way();
            let waiting = state.down.len().saturating_sub(on_its_way);
            let space = state.window.saturating_sub(on_its_way);
            let count = waiting.min(space).min(state.largest);
            // Not a small piece just because the window ends there, while others are on their way.
            if count < waiting && count < state.largest && on_its_way > 0 {
                break;
            }
            let is_last = state.outside_ended && count == waiting;
            let end_is_sent = on_its_way > state.down.len();
            if count == 0 && (!is_last || end_is_sent) {
                break;
            }
            let mut flags = ACK;
            flags |= if count == waiting { PSH } else { 0 };
            flags |= if is_last { FIN } else { 0 };
            let window = self.window(state);
            let numbers = [state.next, state.next_in];
            let piece = state.down.piece(on_its_way, count);
            send(net, self.flow, numbers, flags, window, &[0; 8], piece);
            state.next = state.next.wrapping_add(count as u32 + u32::from(is_last));
            if (state.next.wrapping_sub(state.never) as i32) > 0 {
                state.never = state.next;
            }
            sent = true;
        }
        sent
    }

    fn acknowledge(&self, net: &Net, state: &mut State) {
        let window = self.window(state);
        let numbers = [state.next, state.next_in];
        send(net, self.flow, numbers, ACK, window, &[0; 8], [&[], &[]]);
    }

    /// What the app may send now. Whoever calls this sends it.
    fn window(&self, state: &mut State) -> u16 {
        let shift = if state.scale.is_some() { SCALE } else { 0 };
        let space = (UP - state.up.len().min(UP)) >> shift;
        let window = u16::try_from(space).unwrap_or(u16::MAX);
        let edge = state.next_in.wrapping_add(u32::from(window) << shift);
        // What was promised stays.
        if (edge.wrapping_sub(state.edge) as i32) > 0 {
            state.edge = edge;
        }
        state.said = state.next_in;
        window
    }

    fn overdue(&self, net: &Net) {
        let mut state = self.state.borrow_mut();
        let state = &mut *state;
        let Some((what, when)) = state.timer else {
            return;
        };
        if when > Instant::now() {
            return;
        }
        state.tries += 1;
        state.timer = Some((what, Instant::now() + what.wait(state.tries)));
        match what {
            For::Arrival if state.tries > TRIES => {
                state.end.get_or_insert(End::Cut);
            }
            For::Arrival if !state.is_open => self.say_hello(net, state),
            For::Arrival => {
                state.next = state.first;
                self.send_down(net, state);
            }
            // A byte that the app has already: its kernel answers with what it takes, or that it doesn't know the connection.
            For::Space | For::Listener => {
                let window = self.window(state);
                let numbers = [state.first.wrapping_sub(1), state.next_in];
                send(net, self.flow, numbers, ACK, window, &[0; 8], [&[], &[]]);
            }
        }
    }
}

/// Numbers that nobody can guess for the first byte of a connection.
#[derive(Default)]
pub struct Numbers(Cell<u64>);

impl Numbers {
    pub fn next(&self) -> u32 {
        use std::hash::{BuildHasher, RandomState};
        self.0.set(self.0.get() + 1);
        RandomState::new().hash_one(self.0.get()) as u32
    }
}
