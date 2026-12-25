//! The program itself: started the way the session manager starts it, and stopped the way it stops it.

mod common;

use std::{
    fs::File,
    io::{BufRead, BufReader, Read},
    os::{
        fd::{AsRawFd, OwnedFd},
        unix::{net::UnixListener, process::ExitStatusExt},
    },
    path::Path,
    process::{Child, Command, Stdio},
    time::Instant,
};

use common::{app::App, *};
use rustix::{
    io::{FdFlags, fcntl_setfd},
    process::{Pid, Signal, kill_process},
};

fn program(folder: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_doma-compositor"));
    command
        .env_clear()
        .env("XDG_RUNTIME_DIR", folder)
        .env("DOMA_LOG", "warn")
        .stdin(Stdio::null())
        .stderr(Stdio::piped());
    command
}

/// Lets the next program inherit it, as the session manager does.
fn pass(descriptor: &OwnedFd) -> String {
    fcntl_setfd(descriptor, FdFlags::empty()).expect("an open descriptor");
    descriptor.as_raw_fd().to_string()
}

fn first_line(reader: OwnedFd) -> String {
    assert!(readable(&reader, Instant::now() + PATIENCE), "no line came");
    let mut line = String::new();
    BufReader::new(File::from(reader))
        .read_line(&mut line)
        .expect("a line");
    line
}

/// Waits for the end and returns the code and what it complained about.
fn end(mut child: Child) -> (Option<i32>, String) {
    let mut words = String::new();
    // Ends when the program does.
    let mut errors = child.stderr.take().expect("its errors");
    errors.read_to_string(&mut words).expect("words");
    let status = child.wait().expect("it ends");
    assert_eq!(status.signal(), None, "it crashed: {words}");
    (status.code(), words)
}

#[test]
fn it_takes_the_sockets_of_the_session_manager_and_leaves_them() {
    let folder = tempfile::tempdir().unwrap();
    let listen = |name: &str| {
        let listener = UnixListener::bind(folder.path().join(name)).unwrap();
        listener.set_nonblocking(true).unwrap();
        OwnedFd::from(listener)
    };
    let (apps, shell) = (listen("wayland-doma-0"), listen("wayland-shell"));
    let (ready, writer) = rustix::pipe::pipe().unwrap();
    // Whoever connects before there is a compositor waits in line.
    let early = std::os::unix::net::UnixStream::connect(folder.path().join("wayland-doma-0"));
    let early = early.unwrap();

    let start = || {
        program(folder.path())
            .args(["--backend", "headless", "--display", "640x480"])
            .args(["--wayland-fd", &pass(&apps), "--shell-fd", &pass(&shell)])
            .args(["--ready-fd", &pass(&writer)])
            .args(["--state", folder.path().to_str().unwrap()])
            .spawn()
            .expect("the program")
    };
    let child = start();
    let pid = child.id();
    let line = first_line(ready);
    let line: serde_json::Value = serde_json::from_str(&line).expect("one JSON object");
    assert_eq!(line["pid"], pid);

    let mut app = App::connect(&folder.path().join("wayland-doma-0"));
    app.window("One", (100, 100), RED);
    kill_process(Pid::from_raw(pid as i32).unwrap(), Signal::TERM).unwrap();
    let (code, words) = end(child);
    assert_eq!(code, Some(0), "{words}");
    assert_eq!(words, "");
    assert!(folder.path().join("wayland-doma-0").exists());
    drop((app, early));

    // The next one goes on with the same sockets.
    drop(writer);
    let (ready, writer) = rustix::pipe::pipe().unwrap();
    let child = program(folder.path())
        .args(["--backend", "headless", "--wayland-fd", &pass(&apps)])
        .args(["--ready-fd", &pass(&writer)])
        .spawn()
        .unwrap();
    first_line(ready);
    let mut app = App::connect(&folder.path().join("wayland-doma-0"));
    app.window("Again", (100, 100), RED);
    kill_process(Pid::from_raw(child.id() as i32).unwrap(), Signal::TERM).unwrap();
    assert_eq!(end(child).0, Some(0));
}

#[test]
fn it_makes_a_socket_of_its_own_and_removes_it() {
    let folder = tempfile::tempdir().unwrap();
    let mut running = Vec::new();
    for number in 0..2 {
        let (ready, writer) = rustix::pipe::pipe().unwrap();
        let child = program(folder.path())
            .args(["--backend", "headless", "--ready-fd", &pass(&writer)])
            .spawn()
            .unwrap();
        drop(writer);
        first_line(ready);
        let socket = folder.path().join(format!("wayland-doma-{number}"));
        App::connect(&socket).window("One", (100, 100), RED);
        running.push(child);
    }
    for child in running {
        kill_process(Pid::from_raw(child.id() as i32).unwrap(), Signal::INT).unwrap();
        assert_eq!(end(child).0, Some(0));
    }
    let left: Vec<_> = std::fs::read_dir(folder.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(left, [""; 0]);
}

#[test]
fn it_says_in_one_sentence_why_it_gives_up() {
    let folder = tempfile::tempdir().unwrap();
    for (arguments, reason) in [
        (
            ["--backend", "headless", "--wayland-fd", "999"].as_slice(),
            "Descriptor 999",
        ),
        (
            &["--backend", "headless", "--wayland", "/proc/no/such"],
            "can't be made",
        ),
    ] {
        let (ready, writer) = rustix::pipe::pipe().unwrap();
        let child = program(folder.path())
            .args(arguments)
            .args(["--ready-fd", &pass(&writer)])
            .spawn()
            .unwrap();
        drop(writer);
        let line: serde_json::Value = serde_json::from_str(&first_line(ready)).unwrap();
        let sentence = line["failed"].as_str().expect("a reason").to_owned();
        assert!(sentence.contains(reason), "{sentence}");
        let (code, words) = end(child);
        assert_eq!(code, Some(1));
        assert!(words.contains(&sentence));
    }
    let child = program(folder.path())
        .args(["--backend", "headless", "--display", "huge"])
        .spawn()
        .unwrap();
    let (code, words) = end(child);
    assert_eq!(code, Some(2));
    assert!(words.contains("doesn't describe a display"), "{words}");
}

#[test]
fn the_greeter_takes_no_apps() {
    let folder = tempfile::tempdir().unwrap();
    let (ready, writer) = rustix::pipe::pipe().unwrap();
    let child = program(folder.path())
        .args(["--backend", "headless", "--greeter"])
        .args(["--ready-fd", &pass(&writer)])
        .spawn()
        .unwrap();
    first_line(ready);
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
    kill_process(Pid::from_raw(child.id() as i32).unwrap(), Signal::HUP).unwrap();
    assert_eq!(end(child).0, Some(0));
}
