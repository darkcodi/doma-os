//! Only the portal that was looked at gets a connection that sees the screen, and not whoever holds the other end of what it once was.

use doma_desktop::fake::Fake;
use doma_desktop::sight::{self, SightError};
use doma_desktop::*;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::net::{SendAncillaryBuffer, SendAncillaryMessage, SendFlags, sendmsg};
use std::io::{BufRead, BufReader, IoSlice, Read, Write};
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::process::{Command, Stdio};

/// A compositor that believes in this process, and writes to whoever proves something. Says what it has let in.
fn compositor(stream: UnixStream) -> bool {
    let mut server = Server::new().unwrap();
    let id = server.add(stream).unwrap();
    let limit = Timespec {
        tv_sec: 20,
        tv_nsec: 0,
    };
    loop {
        let news = poll(&mut [PollFd::new(&server, PollFlags::IN)], Some(&limit));
        assert!(news.unwrap() > 0, "nobody said anything");
        for event in server.dispatch() {
            match event {
                ServerEvent::Line(_, ToCompositor::Look { request }) => {
                    let number = server.expect_proof(id).unwrap();
                    server.answer(id, request, Ok(Proof { number }));
                }
                ServerEvent::Line(_, ToCompositor::Proven { request, .. }) => {
                    let Some(mut own) = server.proven(id) else {
                        let refusal = Refusal::new(code::DENIED, "Somebody else has sent it.");
                        server.answer(id, request, Err::<(), _>(refusal));
                        return false;
                    };
                    own.write_all(b"the screen").unwrap();
                    server.answer(id, request, Ok(()));
                    return true;
                }
                ServerEvent::Line(..) => {}
                ServerEvent::Gone(_) => return false,
            }
        }
    }
}

/// What the compositor thinks of somebody who does this at the socket in this folder.
fn after<T>(does: impl FnOnce(&Path) -> T) -> (bool, T) {
    let folder = tempfile::tempdir().unwrap();
    let listener = UnixListener::bind(folder.path().join("desktop.sock")).unwrap();
    std::thread::scope(|scope| {
        let believes = scope.spawn(move || compositor(listener.accept().unwrap().0));
        let done = does(folder.path());
        (believes.join().unwrap(), done)
    })
}

fn send(stream: &UnixStream, number: &str, beside: Option<OwnedFd>) {
    let text = format!("{{\"type\":\"proven\",\"request\":2,\"number\":\"{number}\"}}\n");
    let files: Vec<_> = beside.iter().map(AsFd::as_fd).collect();
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
    let mut around = SendAncillaryBuffer::new(&mut space);
    if !files.is_empty() {
        around.push(SendAncillaryMessage::ScmRights(&files));
    }
    let text = [IoSlice::new(text.as_bytes())];
    sendmsg(stream, &text, &mut around, SendFlags::NOSIGNAL).unwrap();
}

/// Says hello and asks. Returns the connection, before the number was read.
fn asks(folder: &Path) -> UnixStream {
    let mut stream = UnixStream::connect(folder.join("desktop.sock")).unwrap();
    let hello = r#"{"type":"hello","version":1,"app":"portal","build":""}"#;
    write!(stream, "{hello}\n{{\"type\":\"look\",\"request\":1}}\n").unwrap();
    stream
}

fn number(stream: &UnixStream) -> String {
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line).unwrap();
    let line: serde_json::Value = serde_json::from_str(&line).unwrap();
    line["result"]["number"].as_str().unwrap().to_owned()
}

#[test]
fn the_portal_gets_a_connection_of_its_own() {
    let (believes, seen) = after(|folder| {
        let mut own = sight::open(&folder.join("wayland-shell"), "test").unwrap();
        let mut seen = String::new();
        own.read_to_string(&mut seen).unwrap();
        seen
    });
    assert!(believes);
    assert_eq!(seen, "the screen");
}

/// It opens the connection, lets another process have it, and turns into the real portal. From then on, only the other one can answer.
#[test]
fn a_program_that_turns_into_the_portal_gets_nothing() {
    const OTHER: &str = "DOMA_TEST_OTHER_PROCESS";
    if std::env::var_os(OTHER).is_some() {
        let stream = std::io::stdin().as_fd().try_clone_to_owned().unwrap();
        let stream = UnixStream::from(stream);
        let number = number(&stream);
        send(&stream, &number, Some(UnixStream::pair().unwrap().1.into()));
        return;
    }
    let (believes, ()) = after(|folder| {
        let stream = asks(folder);
        let mut other = Command::new(std::env::current_exe().unwrap());
        other.args([
            "--exact",
            "a_program_that_turns_into_the_portal_gets_nothing",
        ]);
        other.env(OTHER, "1").stdout(Stdio::null());
        other.stdin(OwnedFd::from(stream.try_clone().unwrap()));
        assert!(other.status().unwrap().success());
    });
    assert!(!believes);
}

#[test]
fn the_number_counts_only_with_a_connection_and_only_the_right_one() {
    let (_mine, other) = UnixStream::pair().unwrap();
    let other = || Some(other.try_clone().unwrap().into());
    let (believes, ()) = after(|folder| {
        let stream = asks(folder);
        send(&stream, &number(&stream), None);
        let _ = BufReader::new(&stream).read_line(&mut String::new());
    });
    assert!(!believes, "nothing came with it");
    let (believes, ()) = after(|folder| {
        let stream = asks(folder);
        let wrong: String = number(&stream).chars().rev().collect();
        send(&stream, &wrong, other());
        let _ = BufReader::new(&stream).read_line(&mut String::new());
    });
    assert!(!believes, "it is another number");
    let (believes, ()) = after(|folder| {
        let stream = asks(folder);
        let number = number(&stream);
        send(&stream, &number, other());
        let _ = BufReader::new(&stream).read_line(&mut String::new());
    });
    assert!(believes);
}

/// While the desktop is replaced, the portal can be newer than the compositor.
#[test]
fn a_compositor_from_before_shows_the_screen_without_a_proof() {
    let folder = tempfile::tempdir().unwrap();
    let before = Fake::start(folder.path()).unwrap();
    let door = before.path().with_file_name("wayland-shell");
    let shell = UnixListener::bind(&door).unwrap();
    let mut own = sight::open(&door, "test").unwrap();
    assert!(before.has_heard("portal", |line| matches!(line, ToCompositor::Look { .. })));
    shell.accept().unwrap().0.write_all(b"as before").unwrap();
    let mut seen = String::new();
    own.read_to_string(&mut seen).unwrap();
    assert_eq!(seen, "as before");
    // Nobody at all.
    let nowhere = sight::open(&folder.path().join("other/wayland-shell"), "test");
    assert!(matches!(nowhere, Err(SightError::Broken(_))));
}
