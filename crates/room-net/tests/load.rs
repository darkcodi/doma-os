//! Much at once, and nothing at all.

mod common;

use common::*;
use doma_permissions::Verdict::Yes;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener};
use std::time::{Duration, Instant};

/// Bytes that show at once if some are missing or in the wrong place.
fn pattern(start: usize, buffer: &mut [u8]) {
    for (n, chunk) in buffer.chunks_mut(8).enumerate() {
        let number = ((start / 8 + n) as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        chunk.copy_from_slice(&number.to_le_bytes()[..chunk.len()]);
    }
}

fn check(mut from: impl Read, size: usize, slow: bool) {
    let (mut got, mut want) = (vec![0; 48 * 1024], vec![0; 48 * 1024]);
    let mut at = 0;
    while at < size {
        let length = got.len().min(size - at);
        from.read_exact(&mut got[..length]).unwrap();
        pattern(at, &mut want[..length]);
        assert!(
            got[..length] == want[..length],
            "something is wrong after {at} bytes"
        );
        at += length;
        if slow && at % (480 * 1024) == 0 {
            // Somebody who takes his time, so that every buffer on the way is full.
            std::thread::park_timeout(Duration::from_millis(5));
        }
    }
    assert_eq!(from.read(&mut got).unwrap(), 0, "it doesn't end");
}

fn fill(mut to: impl Write, size: usize) {
    let mut buffer = vec![0; 40 * 1024];
    let mut at = 0;
    while at < size {
        let length = buffer.len().min(size - at);
        pattern(at, &mut buffer[..length]);
        to.write_all(&buffer[..length]).unwrap();
        at += length;
    }
}

const SIZE: usize = 24 * 1024 * 1024 + 13;

#[test]
fn every_byte_arrives() {
    world("every_byte_arrives", |mut w| {
        w.open();
        both_ways(&w);
    });
}

/// Both ways at once, with a slow side here and there.
fn both_ways(w: &World) {
    w.gate.rule("internet", Yes);
    for (port, slow_app, slow_site) in [(80, false, false), (81, true, false), (82, false, true)] {
        let listener = w
            .internet
            .run(move || TcpListener::bind(at(SITE, port)).unwrap());
        let site = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let other = stream.try_clone().unwrap();
            let sends = std::thread::spawn(move || {
                fill(&other, SIZE);
                other.shutdown(Shutdown::Write).unwrap();
            });
            check(&stream, SIZE, slow_site);
            sends.join().unwrap();
        });
        let app = w.connect(at(SITE, port)).join().unwrap().unwrap();
        let other = app.try_clone().unwrap();
        let sends = std::thread::spawn(move || {
            fill(&other, SIZE);
            other.shutdown(Shutdown::Write).unwrap();
        });
        check(&app, SIZE, slow_app);
        sends.join().unwrap();
        site.join().unwrap();
    }
}

#[test]
fn a_virtual_machine_finds_its_gateway() {
    world("a_virtual_machine_finds_its_gateway", |mut w| {
        // A kernel behind an Ethernet card, as in a virtual machine.
        let device = w.room.run(|| {
            use doma_room_net::inside::*;
            use doma_room_net::netlink::*;
            let device = device("eth0", doma_room_net::Medium::Ethernet).unwrap();
            let (kernel, card) = (Netlink::open().unwrap(), index_of("eth0").unwrap());
            for message in [
                turn_on(card, MTU.into()),
                address(card, ADDRESS4.into(), PREFIX4),
                address(card, ADDRESS6.into(), PREFIX6),
                default_route(card, false, Some(GATEWAY4.into())),
                default_route(card, true, Some(GATEWAY6.into())),
            ] {
                kernel.change(message).unwrap();
            }
            device
        });
        w.start(device, doma_room_net::Medium::Ethernet);
        w.gate.rule("internet", Yes);
        w.echo(at(SITE6, 80));
        let mut app = w.connect(at(SITE6, 80)).join().unwrap().unwrap();
        app.write_all(b"hello").unwrap();
        app.read_exact(&mut [0; 5]).unwrap();
        assert_eq!(w.look_up("site.example"), Ok(vec![ip(SITE)]));
        both_ways(&w);
    });
}

#[test]
fn many_connections_at_once() {
    world("many_connections_at_once", |mut w| {
        w.open();
        w.gate.rule("internet", Yes);
        w.echo(at(SITE, 80));
        let apps: Vec<_> = (0..200).map(|_| w.connect(at(SITE, 80))).collect();
        let apps: Vec<_> = apps
            .into_iter()
            .map(|app| app.join().unwrap().unwrap())
            .collect();
        let all: Vec<_> = apps
            .into_iter()
            .map(|app| {
                std::thread::spawn(move || {
                    let other = app.try_clone().unwrap();
                    let sends = std::thread::spawn(move || {
                        fill(&other, 100_000);
                        other.shutdown(Shutdown::Write).unwrap();
                    });
                    check(&app, 100_000, false);
                    sends.join().unwrap();
                })
            })
            .collect();
        all.into_iter().for_each(|app| app.join().unwrap());
    });
}

/// How often the thread of the room's network has gone to sleep. It has the name `room-net`.
fn wakeups() -> u64 {
    let tasks = std::fs::read_dir("/proc/self/task").unwrap();
    for task in tasks.flatten() {
        let status = std::fs::read_to_string(task.path().join("status")).unwrap_or_default();
        if status.starts_with("Name:\troom-net\n") {
            let line = status.lines().find(|l| l.starts_with("voluntary_ctxt"));
            return line
                .unwrap()
                .split_whitespace()
                .nth(1)
                .unwrap()
                .parse()
                .unwrap();
        }
    }
    panic!("there is no such thread");
}

#[test]
fn at_rest_nothing_wakes_up() {
    world("at_rest_nothing_wakes_up", |mut w| {
        w.open();
        w.gate.rule("internet", Yes);
        w.echo(at(SITE, 80));
        let mut apps: Vec<_> = (0..5)
            .map(|_| w.connect(at(SITE, 80)).join().unwrap().unwrap())
            .collect();
        for app in &mut apps {
            app.write_all(b"hello").unwrap();
            app.read_exact(&mut [0; 5]).unwrap();
        }
        // The kernels say their last words: acknowledgements, and who is there on a new network card.
        let window = Duration::from_secs(3);
        let start = Instant::now();
        loop {
            let before = wakeups();
            std::thread::park_timeout(window);
            let after = wakeups();
            if after == before {
                break;
            }
            println!("{} wakeups in {window:?}", after - before);
            assert!(start.elapsed() < Duration::from_secs(40), "it never rests");
        }
    });
}

/// `cargo test --release -p doma-room-net --test load how_fast -- --ignored --nocapture`
#[test]
#[ignore = "measures, and proves nothing"]
fn how_fast() {
    world("how_fast", |mut w| {
        w.open();
        w.gate.rule("internet", Yes);
        const ALL: usize = 4 << 30;
        fn send(mut to: impl Write) {
            let buffer = vec![1; 1 << 20];
            (0..ALL >> 20).for_each(|_| to.write_all(&buffer).unwrap());
        }
        fn take(mut from: impl Read) -> usize {
            let mut buffer = vec![0; 1 << 20];
            let mut all = 0;
            while let Ok(count @ 1..) = from.read(&mut buffer) {
                all += count;
            }
            all
        }
        for (what, down) in [("down", true), ("up", false)] {
            let port = if down { 80 } else { 81 };
            let listener = w
                .internet
                .run(move || TcpListener::bind(at(SITE, port)).unwrap());
            let site = std::thread::spawn(move || {
                for _ in 0..2 {
                    let (stream, _) = listener.accept().unwrap();
                    if down {
                        send(&stream)
                    } else {
                        assert_eq!(take(&stream), ALL)
                    }
                }
            });
            for (with, app) in [
                (
                    "in the room",
                    w.connect(at(SITE, port)).join().unwrap().unwrap(),
                ),
                (
                    "without a room",
                    std::net::TcpStream::connect(at(SITE, port)).unwrap(),
                ),
            ] {
                let start = Instant::now();
                if down {
                    assert_eq!(take(&app), ALL)
                } else {
                    send(&app)
                }
                drop(app);
                let speed = ALL as f64 * 8.0 / start.elapsed().as_secs_f64() / 1e9;
                println!("{what}, {with}: {speed:.1} Gbit/s");
            }
            site.join().unwrap();
        }
        w.echo(at(OTHER_SITE, 80));
        let to = at(OTHER_SITE, 80);
        let measure = move || {
            let mut all: Vec<Duration> = (0..500)
                .map(|_| {
                    let start = Instant::now();
                    std::net::TcpStream::connect(to).unwrap();
                    start.elapsed()
                })
                .collect();
            all.sort();
            (all[250], all[495])
        };
        println!(
            "a connection in the room: {:?} (middle, 99 of 100)",
            w.room.run(measure)
        );
        println!("without a room: {:?}", measure());
    });
}
