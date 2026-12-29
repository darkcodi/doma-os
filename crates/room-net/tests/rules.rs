//! What an app gets, and when the owner is asked. A real client in a real room, and an internet that is made up.

mod common;

use common::*;
use doma_permissions::Verdict::{No, Yes};
use std::io::{ErrorKind, Read, Write};
use std::sync::atomic::Ordering::SeqCst;
use std::time::{Duration, Instant};

const UNREACHABLE: i32 = 101;
const REFUSED: i32 = 111;
const NO_SUCH_NAME: Found = Err(3);

#[test]
fn a_connection_waits_for_the_answer() {
    world("a_connection_waits_for_the_answer", |mut w| {
        w.open();
        for site in [SITE, SITE6] {
            let came = w.echo(at(site, 80));
            let (one, two) = (w.connect(at(site, 80)), w.connect(at(site, 80)));
            assert_eq!(w.gate.question(), internet(None, Some(site), Some(80)));
            assert_eq!(came.load(SeqCst), 0, "somebody was there before the answer");
            assert!(!one.is_finished(), "the app has its connection already");
            w.gate.answer(Yes);
            for app in [one, two] {
                let mut app = app.join().unwrap().unwrap();
                app.write_all(b"hello").unwrap();
                app.shutdown(std::net::Shutdown::Write).unwrap();
                let mut back = String::new();
                app.read_to_string(&mut back).unwrap();
                assert_eq!(back, "hello");
            }
        }
        assert_eq!(w.gate.asked(), 2, "one question for each number");
    });
}

#[test]
fn no_looks_like_no_connection() {
    world("no_looks_like_no_connection", |mut w| {
        w.open();
        let came = w.echo(at(SITE, 80));
        w.gate.rule("internet", No);
        w.gate.rule("home", No);
        let start = Instant::now();
        for _ in 0..50 {
            assert_eq!(w.error(at(SITE, 80)), UNREACHABLE);
            assert_eq!(w.error(at(SITE6, 80)), UNREACHABLE);
        }
        assert_eq!(w.error(at(PRINTER, 631)), UNREACHABLE);
        assert!(
            start.elapsed() < Duration::from_secs(1),
            "{:?}",
            start.elapsed()
        );
        let app = w.udp(at(SITE, 443));
        app.send(b"hello").unwrap();
        let error = app.recv(&mut [0; 9]).unwrap_err();
        assert_eq!(error.raw_os_error(), Some(UNREACHABLE));
        assert_eq!(w.look_up("site.example"), NO_SUCH_NAME);
        assert_eq!(w.look_up("printer.local"), NO_SUCH_NAME);
        assert_eq!(w.gate.asked(), 0);
        assert_eq!(came.load(SeqCst), 0);
        assert!(w.names.asked.lock().unwrap().is_empty(), "a name went out");
        // The owner has changed his mind.
        w.gate.rule("internet", Yes);
        assert!(w.connect(at(SITE, 80)).join().unwrap().is_ok());
    });
}

#[test]
fn a_no_to_the_question() {
    world("a_no_to_the_question", |mut w| {
        w.open();
        let app = w.connect(at(SITE, 80));
        w.gate.answer(No);
        let error = app.join().unwrap().unwrap_err();
        assert_eq!(error.raw_os_error(), Some(UNREACHABLE));
        let app = w.udp(at(OTHER_SITE, 443));
        app.send(b"hello").unwrap();
        w.gate.answer(No);
        assert!(app.recv(&mut [0; 9]).is_err());
    });
}

#[test]
fn the_app_hears_what_really_happened() {
    world("the_app_hears_what_really_happened", |mut w| {
        w.open();
        w.gate.rule("internet", Yes);
        assert_eq!(w.error(at(SITE, 81)), REFUSED);
        assert_eq!(w.error(at(SITE6, 81)), REFUSED);
        // The router at home knows no way there.
        assert_eq!(w.error(at("198.51.100.1", 80)), UNREACHABLE);
        assert_eq!(w.error(at("192.0.0.1", 80)), REFUSED);
    });
}

#[test]
fn a_name_is_asked_before_it_goes_out() {
    world("a_name_is_asked_before_it_goes_out", |mut w| {
        w.open();
        w.echo(at(SITE, 443));
        let socket = w.udp(at("192.0.0.1", 53));
        let query = question("Site.EXAMPLE", 1);
        socket.send(&query).unwrap();
        assert_eq!(
            w.gate.question(),
            internet(Some("site.example"), None, None)
        );
        assert!(
            w.names.asked.lock().unwrap().is_empty(),
            "the name went out"
        );
        w.gate.answer(Yes);
        let mut answer = [0; 512];
        let length = socket.recv(&mut answer).unwrap();
        assert_eq!(found(&query, &answer[..length]), Ok(vec![ip(SITE)]));
        // The connection counts under the name, and needs no question.
        w.connect(at(SITE, 443)).join().unwrap().unwrap();
        assert_eq!(w.gate.asked(), 1);
        // A yes for one of the names is enough.
        w.gate.rule("internet shared.example", Yes);
        assert!(w.look_up("shared.example").is_ok());
        w.gate.rule("internet shared.example", No);
        w.connect(at(SITE, 443)).join().unwrap().unwrap();
        // With no yes, the latest name is the question.
        w.gate.rule("internet other.example", Yes);
        assert_eq!(w.look_up("other.example"), Ok(vec![ip(OTHER_SITE)]));
        w.gate
            .rule("internet other.example", doma_permissions::Verdict::Ask);
        let app = w.connect(at(OTHER_SITE, 443));
        let question = internet(Some("other.example"), Some(OTHER_SITE), Some(443));
        assert_eq!(w.gate.answer(No), question);
        assert!(app.join().unwrap().is_err());
    });
}

#[test]
fn every_name_server_is_ours() {
    world("every_name_server_is_ours", |mut w| {
        w.open();
        w.gate.rule("internet", Yes);
        assert_eq!(
            w.query(at("9.9.9.9", 53), "site.example", 1),
            Ok(vec![ip(SITE)])
        );
        assert_eq!(
            w.query(at(SITE6, 53), "site.example", 28),
            Ok(vec![ip(SITE6)])
        );
        assert_eq!(w.look_up("nobody.example"), NO_SUCH_NAME);
        assert_eq!(w.look_up("localhost"), Ok(vec![ip("127.0.0.1")]));
        // Firefox asks for this one before it uses encrypted DNS.
        assert_eq!(w.look_up("use-application-dns.net"), NO_SUCH_NAME);
        // What carries something else than a name.
        assert_eq!(w.look_up("a*b.example"), NO_SUCH_NAME);
        assert_eq!(w.look_up("a b.example"), NO_SUCH_NAME);
        let asked = w.names.asked.lock().unwrap().clone();
        assert_eq!(asked, ["site.example", "site.example", "nobody.example"]);
        // Over TCP, twice in one connection.
        let mut app = w.connect(at("9.9.9.9", 53)).join().unwrap().unwrap();
        for _ in 0..2 {
            let query = question("other.example", 1);
            app.write_all(&(query.len() as u16).to_be_bytes()).unwrap();
            app.write_all(&query).unwrap();
            let mut length = [0; 2];
            app.read_exact(&mut length).unwrap();
            let mut answer = vec![0; u16::from_be_bytes(length).into()];
            app.read_exact(&mut answer).unwrap();
            assert_eq!(found(&query, &answer), Ok(vec![ip(OTHER_SITE)]));
        }
    });
}

#[test]
fn an_alias_belongs_to_the_name_that_led_to_it() {
    world("an_alias_belongs_to_the_name_that_led_to_it", |mut w| {
        w.open();
        w.echo(at(OTHER_SITE, 443));
        w.gate.rule("internet", No);
        w.gate.rule("internet service.example", Yes);
        assert_eq!(w.look_up("cdn.example"), NO_SUCH_NAME);
        assert_eq!(
            w.query(at("192.0.0.1", 53), "service.example", 65),
            Ok(vec![])
        );
        // The number that came with it, and then the name.
        w.connect(at(OTHER_SITE, 443)).join().unwrap().unwrap();
        assert_eq!(w.look_up("cdn.example"), Ok(vec![ip(OTHER_SITE)]));
        w.connect(at(OTHER_SITE, 443)).join().unwrap().unwrap();
        assert_eq!(w.look_up("site.example"), NO_SUCH_NAME);
    });
}

#[test]
fn devices_at_home_are_a_right_of_their_own() {
    world("devices_at_home_are_a_right_of_their_own", |mut w| {
        w.open();
        for printer in [PRINTER, PRINTER6] {
            w.echo(at(printer, 631));
        }
        w.gate.rule("internet", Yes);
        // A name that everybody knows doesn't open the way home. Neither does a number of the internet that a device at home has.
        assert_eq!(w.look_up("rebind.example"), Ok(vec![ip(PRINTER)]));
        let app = w.connect(at(PRINTER, 631));
        let question = home(Some("rebind.example"), Some(PRINTER), Some(631));
        assert_eq!(w.gate.answer(No), question);
        assert!(app.join().unwrap().is_err());
        let app = w.connect(at(PRINTER6, 631));
        let question = home(None, Some(PRINTER6), Some(631));
        assert_eq!(w.gate.answer(No), question);
        assert!(app.join().unwrap().is_err());
        // Its own name.
        let socket = w.udp(at("192.0.0.1", 53));
        let query = common::question("printer.local", 1);
        socket.send(&query).unwrap();
        assert_eq!(w.gate.answer(Yes), home(Some("printer.local"), None, None));
        let mut answer = [0; 512];
        let length = socket.recv(&mut answer).unwrap();
        assert_eq!(found(&query, &answer[..length]), Ok(vec![ip(PRINTER)]));
        w.connect(at(PRINTER, 631)).join().unwrap().unwrap();
        // The same question, to everybody at home.
        let socket = w
            .room
            .run(|| std::net::UdpSocket::bind("0.0.0.0:0").unwrap());
        socket.set_read_timeout(Some(DEADLINE)).unwrap();
        socket.send_to(&query, "224.0.0.251:5353").unwrap();
        let length = socket.recv(&mut answer).unwrap();
        assert_eq!(found(&query, &answer[..length]), Ok(vec![ip(PRINTER)]));
        let asked = w.names.asked.lock().unwrap().clone();
        assert_eq!(
            asked,
            ["rebind.example"],
            "a name of a device at home went out"
        );
    });
}

#[test]
fn nobody_reaches_this_computer() {
    world("nobody_reaches_this_computer", |mut w| {
        w.open();
        w.gate.rule("internet", Yes);
        w.gate.rule("home", Yes);
        let services = std::net::TcpListener::bind("[::]:80").unwrap();
        services.set_nonblocking(true).unwrap();
        assert!(w.look_up("me.example").is_ok());
        for own in [
            OWN,
            OWN6,
            "100.100.100.100",
            "::ffff:127.0.0.1",
            "0.0.0.0",
            "64:ff9b::7f00:1",
        ] {
            // The kernel of the room keeps some of them for itself.
            if own.starts_with("::ffff") || own == "0.0.0.0" {
                assert!(w.connect(at(own, 80)).join().unwrap().is_err());
            } else {
                assert_eq!(w.error(at(own, 80)), UNREACHABLE, "{own}");
            }
        }
        // It has got a new address a moment ago.
        let kernel = doma_room_net::netlink::Netlink::open().unwrap();
        let lo = doma_room_net::inside::index_of("lo").unwrap();
        let new = ip("198.51.100.77");
        kernel
            .change(doma_room_net::netlink::address(lo, new, 32))
            .unwrap();
        assert_eq!(w.error(at("198.51.100.77", 80)), UNREACHABLE);
        assert_eq!(services.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
        assert_eq!(w.gate.asked(), 0);
    });
}

#[test]
fn what_has_no_right_any_more_ends() {
    world("what_has_no_right_any_more_ends", |mut w| {
        w.open();
        w.echo(at(SITE, 80));
        w.echo(at(OTHER_SITE, 80));
        w.echo_udp(at(SITE, 443));
        w.gate.rule("internet", Yes);
        let mut goes = w.connect(at(SITE, 80)).join().unwrap().unwrap();
        let mut stays = w.connect(at(OTHER_SITE, 80)).join().unwrap().unwrap();
        let udp = w.udp(at(SITE, 443));
        udp.send(b"hello").unwrap();
        udp.recv(&mut [0; 9]).unwrap();
        w.gate.rule(&format!("internet {SITE}"), No);
        w.net.as_ref().unwrap().check_again();
        assert_eq!(
            goes.read(&mut [0; 9]).unwrap_err().kind(),
            ErrorKind::ConnectionReset
        );
        stays.write_all(b"hello").unwrap();
        stays.read_exact(&mut [0; 5]).unwrap();
        udp.send(b"hello").unwrap();
        assert_eq!(
            udp.recv(&mut [0; 9]).unwrap_err().raw_os_error(),
            Some(UNREACHABLE)
        );
    });
}

#[test]
fn a_conversation_over_udp() {
    world("a_conversation_over_udp", |mut w| {
        w.open();
        for site in [SITE, SITE6] {
            let came = w.echo_udp(at(site, 443));
            let app = w.udp(at(site, 443));
            for n in 0..5u8 {
                app.send(&[n; 1200]).unwrap();
            }
            assert_eq!(w.gate.question(), internet(None, Some(site), Some(443)));
            assert_eq!(came.load(SeqCst), 0);
            w.gate.answer(Yes);
            let mut buffer = vec![0; 65536];
            for n in 0..5u8 {
                assert_eq!(app.recv(&mut buffer).unwrap(), 1200);
                assert_eq!(buffer[0], n);
            }
            let looked = w.gate.looked();
            for _ in 0..100 {
                app.send(&[1; 9000]).unwrap();
                assert_eq!(app.recv(&mut buffer).unwrap(), 9000);
            }
            assert_eq!(w.gate.looked(), looked, "the gate is asked for each packet");
        }
        assert_eq!(w.gate.asked(), 2);
        // Somebody whom the app has never written to doesn't get in.
        let stranger = w
            .internet
            .run(|| std::net::UdpSocket::bind(at(SITE, 0)).unwrap());
        let site = w
            .internet
            .run(|| std::net::UdpSocket::bind(at(SITE, 444)).unwrap());
        let app = w.udp(at(SITE, 444));
        app.send(b"hello").unwrap();
        let (_, outside) = site.recv_from(&mut [0; 9]).unwrap();
        stranger.send_to(b"from a stranger", outside).unwrap();
        site.send_to(b"answer", outside).unwrap();
        let mut buffer = [0; 99];
        let length = app.recv(&mut buffer).unwrap();
        assert_eq!(&buffer[..length], b"answer");
    });
}

#[test]
fn ping() {
    world("ping", |mut w| {
        w.open();
        w.gate.rule("internet", Yes);
        for (site, protocol, kinds) in [
            (SITE, socket2::Protocol::ICMPV4, (8, 0)),
            (SITE6, socket2::Protocol::ICMPV6, (128, 129)),
        ] {
            let to = at(site, 0);
            let socket = w.room.run(move || {
                socket2::Socket::new(
                    socket2::Domain::for_address(to),
                    socket2::Type::DGRAM,
                    Some(protocol),
                )
            });
            let mut socket = socket.unwrap();
            socket.set_read_timeout(Some(DEADLINE)).unwrap();
            socket.connect(&to.into()).unwrap();
            // This computer may not let anybody do it. Then nobody can try.
            let range = "/proc/sys/net/ipv4/ping_group_range";
            std::fs::write(range, "0 0").unwrap();
            socket
                .write_all(&[kinds.0, 0, 0, 0, 0, 0, 0, 1, b'h', b'i'])
                .unwrap();
            let mut answer = [0; 99];
            assert_eq!(socket.read(&mut answer).unwrap(), 10);
            assert_eq!(
                (answer[0], &answer[6..10]),
                (kinds.1, &[0, 1, b'h', b'i'][..])
            );
        }
    });
}

#[test]
fn it_ends_with_the_room() {
    world("it_ends_with_the_room", |mut w| {
        w.open();
        w.gate.rule("internet", Yes);
        w.echo(at(SITE, 80));
        let mut app = w.connect(at(SITE, 80)).join().unwrap().unwrap();
        drop(w.net.take());
        // The app hears nothing any more, or that its network is gone.
        until("the device ends", || {
            let _ = app.write_all(b"hello");
            let cards = "/proc/thread-self/net/dev";
            let cards = w.room.run(move || std::fs::read_to_string(cards).unwrap());
            !cards.contains("room0")
        });
    });
}

#[test]
fn it_says_when_the_room_is_gone() {
    world("it_says_when_the_room_is_gone", |mut w| {
        w.open();
        w.room.run(|| {
            use doma_room_net::netlink::{Message, Netlink};
            let index = doma_room_net::inside::index_of("room0").unwrap();
            // `RTM_DELLINK`
            let message = Message::new(17).head(&[&[0; 4], &index.to_ne_bytes(), &[0; 8]]);
            Netlink::open().unwrap().change(message).unwrap();
        });
        let mut net = w.net.take().unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        let ended = async { tokio::time::timeout(DEADLINE, net.ended()).await };
        runtime
            .block_on(ended)
            .expect("nobody says that the room is gone");
    });
}
