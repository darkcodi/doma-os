//! A computer, an internet and a room, in network namespaces that end with the test. Nothing in here touches the network of the
//! computer that runs the tests.
//!
//! ```text
//! room --- TUN --- doma-room-net --- computer --- veth --- router at home, and behind it the internet
//! ```
#![allow(dead_code)]

use doma_permissions::{Asking, Gate, Request, Verdict};
use doma_room_net::netlink::{self, Message, Netlink};
use doma_room_net::{Medium, Options, Running, inside};
use rustix::fd::{AsFd, OwnedFd};
use rustix::process::Signal;
use rustix::thread::{UnshareFlags, move_into_link_name_space, unshare_unsafe};
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::os::unix::process::CommandExt;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Nothing in these tests takes so long, unless it is broken.
pub const DEADLINE: Duration = Duration::from_secs(20);

/// This computer.
pub const OWN: &str = "192.168.7.2";
pub const OWN6: &str = "2001:db8:7::2";
/// At home. The second has a number of the internet, as every device has it with IPv6.
pub const PRINTER: &str = "192.168.7.20";
pub const PRINTER6: &str = "2001:db8:7::20";
/// On the internet.
pub const SITE: &str = "203.0.113.10";
pub const OTHER_SITE: &str = "203.0.113.11";
pub const SITE6: &str = "2001:db8:1::10";
pub const NAMES: &str = "203.0.113.53";

const INSIDE: &str = "DOMA_ROOM_NET_WORLD";

/// Runs the test in a process and namespaces of its own. Says so if this computer has none of them.
pub fn world(name: &str, test: impl FnOnce(World)) {
    if std::env::var_os(INSIDE).is_some() {
        match World::new() {
            Ok(world) => test(world),
            Err(why) => {
                println!("{name} was skipped, because there are no such network cards here: {why}")
            }
        }
        return;
    }
    let works = std::path::Path::new("/dev/net/tun").exists()
        && unshare_command()
            .arg("true")
            .output()
            .is_ok_and(|o| o.status.success());
    if !works {
        println!("{name} was skipped, because there are no namespaces or no /dev/net/tun here");
        return;
    }
    let status = unshare_command()
        .arg(std::env::current_exe().unwrap())
        .args([
            "--exact",
            name,
            "--nocapture",
            "--test-threads=1",
            "--include-ignored",
        ])
        .env(INSIDE, "1")
        .status();
    assert!(status.unwrap().success(), "see above");
}

fn unshare_command() -> Command {
    let mut command = Command::new("unshare");
    command.args(["--user", "--map-root-user", "--net"]);
    // It ends with the test, also if that is killed.
    let end = || {
        Ok(rustix::process::set_parent_process_death_signal(Some(
            Signal::KILL,
        ))?)
    };
    // SAFETY: one system call, which needs no memory and no lock.
    unsafe { command.pre_exec(end) };
    command
}

/// A network namespace.
#[derive(Clone)]
pub struct Net(Arc<OwnedFd>);

impl Net {
    fn new() -> Net {
        let made = std::thread::spawn(|| {
            // SAFETY: a network namespace takes away nothing that this thread has open.
            unsafe { unshare_unsafe(UnshareFlags::NEWNET).unwrap() };
            File::open("/proc/thread-self/ns/net").unwrap()
        });
        Net(Arc::new(made.join().unwrap().into()))
    }

    /// Runs something in there, in a thread of its own.
    pub fn go<T: Send + 'static>(
        &self,
        what: impl FnOnce() -> T + Send + 'static,
    ) -> std::thread::JoinHandle<T> {
        let net = self.0.clone();
        std::thread::spawn(move || {
            move_into_link_name_space(net.as_fd(), None).unwrap();
            what()
        })
    }

    pub fn run<T: Send + 'static>(&self, what: impl FnOnce() -> T + Send + 'static) -> T {
        self.go(what).join().unwrap()
    }
}

pub struct World {
    pub internet: Net,
    pub room: Net,
    pub gate: Arc<Owner>,
    pub net: Option<Running>,
    pub names: Arc<NameServer>,
}

pub fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

pub fn at(ip: &str, port: u16) -> SocketAddr {
    SocketAddr::new(ip.parse().unwrap(), port)
}

impl World {
    /// Fails if the kernel has no pair of network cards for us. Everything after that has to work.
    pub fn new() -> rustix::io::Result<World> {
        let (internet, room) = (Net::new(), Net::new());
        let kernel = Netlink::open()?;
        let there = internet.0.as_fd();
        use std::os::fd::AsRawFd;
        let there = there.as_raw_fd().to_ne_bytes();
        let up = 1u32.to_ne_bytes();
        let empty: [&[u8]; 1] = [&[0; 16]];
        kernel.change(
            Message::new(netlink::NEW_LINK)
                .head(&[&[0; 8], &up, &up])
                .with(3, b"home0\0")
                .nest(18, |info| {
                    info.with(1, b"veth").nest(2, |data| {
                        data.nest(1, |peer| {
                            peer.head(&empty).with(3, b"home1\0").with(28, &there)
                        })
                    })
                }),
        )?;
        internet
            .run(|| {
                let kernel = Netlink::open()?;
                let (lo, home) = (inside::index_of("lo")?, inside::index_of("home1")?);
                kernel.change(netlink::turn_on(lo, 0))?;
                kernel.change(netlink::turn_on(home, 0))?;
                for (address, bits) in [("192.168.7.1", 24), (PRINTER, 24)] {
                    kernel.change(netlink::address(home, ip(address), bits))?;
                }
                for address in ["2001:db8:7::1", PRINTER6] {
                    kernel.change(netlink::address(home, ip(address), 64))?;
                }
                for address in [SITE, OTHER_SITE, NAMES] {
                    kernel.change(netlink::address(lo, ip(address), 32))?;
                }
                kernel.change(netlink::address(lo, ip(SITE6), 128))
            })
            .expect("the internet");
        let ours = || {
            let (lo, home) = (inside::index_of("lo")?, inside::index_of("home0")?);
            kernel.change(netlink::turn_on(lo, 0))?;
            kernel.change(netlink::address(home, ip(OWN), 24))?;
            kernel.change(netlink::address(home, ip(OWN6), 64))?;
            let [four, six] = ["192.168.7.1", "2001:db8:7::1"].map(ip);
            kernel.change(netlink::default_route(home, false, Some(four)))?;
            kernel.change(netlink::default_route(home, true, Some(six)))
        };
        ours().expect("this computer");
        let names = NameServer::start(&internet);
        Ok(World {
            internet,
            room,
            gate: Arc::default(),
            net: None,
            names,
        })
    }

    /// Everybody has a room now.
    pub fn open(&mut self) {
        let device = self.room.run(|| inside::set_up("room0").unwrap());
        self.start(device, Medium::Ip);
    }

    pub fn start(&mut self, device: OwnedFd, medium: Medium) {
        let options = Options {
            name_servers: Some(vec![at(NAMES, 53)]),
            names_of_this_computer: Some(Arc::new(|name| match name {
                "printer.local" => vec![ip(PRINTER)],
                _ => Vec::new(),
            })),
        };
        let net = doma_room_net::run(device, medium, self.gate.clone(), options).unwrap();
        self.net = Some(net);
    }

    /// A server on the internet that says back what it hears. It counts who comes.
    pub fn echo(&self, address: SocketAddr) -> Arc<AtomicUsize> {
        let count = Arc::new(AtomicUsize::new(0));
        let listener = self
            .internet
            .run(move || TcpListener::bind(address).unwrap());
        let counted = count.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                counted.fetch_add(1, SeqCst);
                std::thread::spawn(move || {
                    let mut stream = stream.unwrap();
                    let mut other = stream.try_clone().unwrap();
                    let _ = std::io::copy(&mut stream, &mut other);
                    let _ = stream.shutdown(std::net::Shutdown::Write);
                });
            }
        });
        count
    }

    /// The same for UDP. It puts the address that it sees in front.
    pub fn echo_udp(&self, address: SocketAddr) -> Arc<AtomicUsize> {
        let count = Arc::new(AtomicUsize::new(0));
        let socket = self.internet.run(move || UdpSocket::bind(address).unwrap());
        let counted = count.clone();
        std::thread::spawn(move || {
            let mut buffer = vec![0; 65536];
            while let Ok((length, from)) = socket.recv_from(&mut buffer) {
                counted.fetch_add(1, SeqCst);
                socket.send_to(&buffer[..length], from).unwrap();
            }
        });
        count
    }

    /// The app connects, in a thread, so that the test can look meanwhile.
    pub fn connect(&self, to: SocketAddr) -> std::thread::JoinHandle<std::io::Result<TcpStream>> {
        self.room.go(move || {
            let stream = TcpStream::connect_timeout(&to, DEADLINE)?;
            stream.set_read_timeout(Some(DEADLINE)).unwrap();
            stream.set_write_timeout(Some(DEADLINE)).unwrap();
            Ok(stream)
        })
    }

    /// The error that the app gets.
    pub fn error(&self, to: SocketAddr) -> i32 {
        let result = self.connect(to).join().unwrap();
        result
            .expect_err("it could connect")
            .raw_os_error()
            .unwrap()
    }

    pub fn udp(&self, to: SocketAddr) -> UdpSocket {
        self.room.run(move || {
            let any = if to.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" };
            let socket = UdpSocket::bind(any).unwrap();
            socket.connect(to).unwrap();
            socket.set_read_timeout(Some(DEADLINE)).unwrap();
            socket
        })
    }

    /// The app looks for a name, as a program does that knows only `/etc/resolv.conf`.
    pub fn look_up(&self, name: &str) -> Found {
        self.query(at("192.0.0.1", 53), name, 1)
    }

    pub fn query(&self, server: SocketAddr, name: &str, kind: u16) -> Found {
        let socket = self.udp(server);
        let query = question(name, kind);
        socket.send(&query).unwrap();
        let mut answer = vec![0; 4096];
        let length = socket
            .recv(&mut answer)
            .expect("the name server says nothing");
        found(&query, &answer[..length])
    }
}

/// `Err`: the code of the error. 3 is "no such name".
pub type Found = Result<Vec<IpAddr>, u8>;

pub fn question(name: &str, kind: u16) -> Vec<u8> {
    let mut query = vec![7, 7, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    query.extend(written(name));
    query.extend(kind.to_be_bytes());
    query.extend([0, 1]);
    query
}

fn written(name: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for label in name.split('.').filter(|l| !l.is_empty()) {
        out.push(label.len() as u8);
        out.extend(label.bytes());
    }
    out.push(0);
    out
}

pub fn found(query: &[u8], answer: &[u8]) -> Found {
    assert_eq!(
        answer[..2],
        query[..2],
        "it is the answer to another question"
    );
    assert_eq!(
        answer[12..query.len()],
        query[12..],
        "the question isn't the same"
    );
    if answer[3] & 15 != 0 {
        return Err(answer[3] & 15);
    }
    let mut rest = &answer[query.len()..];
    let mut numbers = Vec::new();
    for _ in 0..answer[7] {
        // Every name in the answers of these tests is a reference.
        let length = usize::from(u16::from_be_bytes([rest[10], rest[11]]));
        let data = &rest[12..12 + length];
        match rest[3] {
            1 => numbers.push(IpAddr::from(<[u8; 4]>::try_from(data).unwrap())),
            28 => numbers.push(IpAddr::from(<[u8; 16]>::try_from(data).unwrap())),
            _ => {}
        }
        rest = &rest[12 + length..];
    }
    Ok(numbers)
}

/// A name server on the internet. It writes down what it is asked.
#[derive(Default)]
pub struct NameServer {
    pub asked: Mutex<Vec<String>>,
}

impl NameServer {
    fn start(internet: &Net) -> Arc<NameServer> {
        let server = Arc::new(NameServer::default());
        let (socket, listener) = internet.run(|| {
            let address = at(NAMES, 53);
            (
                UdpSocket::bind(address).unwrap(),
                TcpListener::bind(address).unwrap(),
            )
        });
        let udp = server.clone();
        std::thread::spawn(move || {
            let mut query = [0; 1500];
            while let Ok((length, from)) = socket.recv_from(&mut query) {
                let answer = udp.answer(&query[..length]);
                socket.send_to(&answer, from).unwrap();
            }
        });
        let tcp = server.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut length = [0; 2];
                stream.read_exact(&mut length).unwrap();
                let mut query = vec![0; u16::from_be_bytes(length).into()];
                stream.read_exact(&mut query).unwrap();
                let answer = tcp.answer(&query);
                stream
                    .write_all(&(answer.len() as u16).to_be_bytes())
                    .unwrap();
                stream.write_all(&answer).unwrap();
            }
        });
        server
    }

    fn answer(&self, query: &[u8]) -> Vec<u8> {
        let mut at = 12;
        let mut labels = Vec::new();
        while query[at] != 0 {
            let end = at + 1 + usize::from(query[at]);
            labels.push(String::from_utf8(query[at + 1..end].to_vec()).unwrap());
            at = end;
        }
        let name = labels.join(".");
        let kind = query[at + 2];
        self.asked.lock().unwrap().push(name.clone());
        let mut records: Vec<(u8, Vec<u8>)> = Vec::new();
        let mut number = |text: &str| match ip(text) {
            IpAddr::V4(ip) if kind == 1 => records.push((1, ip.octets().to_vec())),
            IpAddr::V6(ip) if kind == 28 => records.push((28, ip.octets().to_vec())),
            _ => {}
        };
        match name.as_str() {
            "site.example" | "shared.example" => {
                number(SITE);
                number(SITE6);
            }
            "other.example" | "cdn.example" => number(OTHER_SITE),
            // A public name that leads home.
            "rebind.example" => {
                number(PRINTER);
                number(PRINTER6);
            }
            "me.example" => number(OWN),
            "service.example" if kind == 65 => {
                // `HTTPS`: another name, and a number for it.
                let mut data = vec![0, 1];
                data.extend(written("cdn.example"));
                data.extend([0, 4, 0, 4]);
                data.extend([203, 0, 113, 11]);
                records.push((65, data));
            }
            _ => {}
        }
        let known = name.ends_with(".example") && name != "nobody.example";
        let mut out = query[..at + 5].to_vec();
        out[2] |= 0x80;
        out[3] = if known { 0x80 } else { 0x83 };
        out[7] = records.len() as u8;
        out[11] = 0;
        for (kind, data) in records {
            out.extend([0xc0, 12, 0, kind, 0, 1, 0, 0, 0, 60]);
            out.extend((data.len() as u16).to_be_bytes());
            out.extend(data);
        }
        out
    }
}

/// The owner and his answers.
#[derive(Default)]
pub struct Owner {
    state: Mutex<Answers>,
    changed: Condvar,
}

#[derive(Default)]
struct Answers {
    /// `internet`, `home`, or one of the two with a name or number: `internet site.example`.
    rules: HashMap<String, Verdict>,
    /// Questions that nobody has answered.
    open: Vec<(Request, tokio::sync::oneshot::Sender<Verdict>)>,
    looked: usize,
    asked: usize,
}

fn about(request: &Request) -> (&'static str, String, String) {
    let (kind, name, ip) = match request {
        Request::Internet { name, ip, .. } => ("internet", name, ip),
        Request::Home { name, ip, .. } => ("home", name, ip),
        other => panic!("nobody asks here for {other:?}"),
    };
    let ip = ip.map(|ip| ip.to_string()).unwrap_or_default();
    let what = name.clone().unwrap_or(ip.clone());
    (kind, what, ip)
}

impl Gate for Owner {
    fn look(&self, request: &Request) -> Verdict {
        let mut state = self.state.lock().unwrap();
        state.looked += 1;
        let (kind, what, _) = about(request);
        let rules = &state.rules;
        *rules
            .get(&format!("{kind} {what}"))
            .or_else(|| rules.get(kind))
            .unwrap_or(&Verdict::Ask)
    }

    fn ask(&self, request: Request) -> Asking {
        let (tell, answer) = tokio::sync::oneshot::channel();
        let mut state = self.state.lock().unwrap();
        state.asked += 1;
        state.open.push((request, tell));
        self.changed.notify_all();
        Box::pin(async move { answer.await.unwrap_or(Verdict::No) })
    }
}

impl Owner {
    /// `internet` or `home`, or one name or number: `internet site.example`.
    pub fn rule(&self, what: &str, verdict: Verdict) {
        self.state
            .lock()
            .unwrap()
            .rules
            .insert(what.into(), verdict);
    }

    /// Waits for the next question.
    pub fn question(&self) -> Request {
        let state = self.state.lock().unwrap();
        let (state, late) = self
            .changed
            .wait_timeout_while(state, DEADLINE, |s| s.open.is_empty())
            .unwrap();
        assert!(!late.timed_out(), "nobody asks");
        state.open[0].0.clone()
    }

    /// Answers the question that is open, for good.
    pub fn answer(&self, verdict: Verdict) -> Request {
        let request = self.question();
        let (kind, what, _) = about(&request);
        self.rule(&format!("{kind} {what}"), verdict);
        let (_, tell) = self.state.lock().unwrap().open.remove(0);
        tell.send(verdict).unwrap();
        request
    }

    pub fn asked(&self) -> usize {
        self.state.lock().unwrap().asked
    }

    pub fn looked(&self) -> usize {
        self.state.lock().unwrap().looked
    }
}

pub fn internet(name: Option<&str>, number: Option<&str>, port: Option<u16>) -> Request {
    Request::Internet {
        name: name.map(String::from),
        ip: number.map(ip),
        port,
    }
}

pub fn home(name: Option<&str>, number: Option<&str>, port: Option<u16>) -> Request {
    Request::Home {
        name: name.map(String::from),
        ip: number.map(ip),
        port,
    }
}

/// Waits until something is so.
pub fn until(what: &str, mut is_so: impl FnMut() -> bool) {
    let start = Instant::now();
    while !is_so() {
        assert!(start.elapsed() < DEADLINE, "it never happens: {what}");
        std::thread::yield_now();
    }
}
