//! Programs and the desktop talk to each other over a real socket.

use doma_desktop::fake::{Fake, PATIENCE};
use doma_desktop::*;
use doma_screens::protocol::Node;
use rustix::event::{PollFd, PollFlags, poll};
use serde_json::json;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::time::Duration;

/// Whether the one descriptor asks for `dispatch`, at once or within `wait`.
fn is_readable(end: &impl AsFd, wait: Duration) -> bool {
    let wait = wait.try_into().unwrap();
    poll(&mut [PollFd::new(end, PollFlags::IN)], Some(&wait)).unwrap() > 0
}

/// Waits for the descriptor and dispatches, like a program's event loop.
fn next(client: &mut Client) -> Vec<ClientEvent> {
    assert!(is_readable(client, PATIENCE), "the compositor said nothing");
    client.dispatch()
}

/// Reads until this line comes and returns everything up to it.
fn until(client: &mut Client, last: impl Fn(&ToProgram) -> bool) -> Vec<ToProgram> {
    let mut lines = Vec::new();
    loop {
        for event in next(client) {
            match event {
                ClientEvent::Line(line) => lines.push(line),
                ClientEvent::Gone => panic!("the compositor has gone after {lines:?}"),
            }
        }
        if lines.iter().any(&last) {
            return lines;
        }
    }
}

fn is_answer(number: u64) -> impl Fn(&ToProgram) -> bool {
    move |line| matches!(line, ToProgram::Done(done) if done.request == number)
}

/// The two ends of one connection.
fn both() -> (Client, Server, ProgramId) {
    let (here, there) = UnixStream::pair().unwrap();
    let mut server = Server::new().unwrap();
    let id = server.add(there).unwrap();
    let client = Client::new(here, "explorer", "3f2a").unwrap();
    assert!(is_readable(&server, PATIENCE));
    let hello = ToCompositor::Hello {
        version: VERSION,
        app: "explorer".into(),
        build: "3f2a".into(),
    };
    assert_eq!(server.dispatch(), [ServerEvent::Line(id, hello)]);
    (client, server, id)
}

#[test]
fn a_program_answers_the_desktop() {
    let folder = tempfile::tempdir().unwrap();
    let desktop = Fake::start(folder.path()).unwrap();
    let mut client = Client::connect_to(desktop.path(), "explorer", "3f2a").unwrap();

    let program = std::thread::spawn(move || {
        let mut described = false;
        loop {
            for event in next(&mut client) {
                match event {
                    ClientEvent::Line(ToProgram::Welcome { screen, .. }) => {
                        assert_eq!(screen.as_deref(), Some("fake"));
                    }
                    ClientEvent::Line(ToProgram::Describe { on }) => {
                        described = on;
                        let root = Node {
                            id: "window.explorer".into(),
                            role: "window".into(),
                            name: "Home".into(),
                            ..Node::default()
                        };
                        client.send(&ToCompositor::Tree {
                            window: "~".into(),
                            root,
                        });
                    }
                    ClientEvent::Line(ToProgram::Counts { request }) => {
                        let counts = Counts {
                            frames: 2,
                            ..Counts::default()
                        };
                        client.answer(request, Ok(counts));
                    }
                    ClientEvent::Line(ToProgram::Invoke { request, id, .. }) => {
                        let message = format!("There is no {id} here.");
                        let refusal = Refusal::new(code::NOT_FOUND, message);
                        client.answer(request, Err::<(), _>(refusal));
                    }
                    ClientEvent::Line(line) => panic!("unexpected: {line:?}"),
                    ClientEvent::Gone => {
                        assert!(!client.is_connected());
                        // It can go on as if nothing had happened, and never wakes up again.
                        client.send(&ToCompositor::ShowWorkspace { workspace: 2 });
                        assert!(client.dispatch().is_empty());
                        assert!(!is_readable(&client, Duration::ZERO));
                        return described;
                    }
                }
            }
        }
    });

    let tree = desktop.wait_for("explorer", "its tree", |files| {
        files.trees.get("~").cloned()
    });
    assert_eq!(tree.name, "Home");
    let pid = desktop.wait_for("explorer", "hello", |files| Some(files.pid));
    assert_eq!(pid, std::process::id());
    let counts = desktop.ask("explorer", |request| ToProgram::Counts { request });
    let counts: Counts = serde_json::from_value(counts.unwrap()).unwrap();
    assert_eq!(counts.frames, 2);
    let refused = desktop.ask("explorer", |request| ToProgram::Invoke {
        request,
        window: "~".into(),
        id: "explorer.nothing".into(),
        action: "click".into(),
        value: None,
    });
    assert_eq!(refused.unwrap_err().code, code::NOT_FOUND);

    desktop.hang_up("explorer");
    assert!(program.join().unwrap(), "nobody asked for trees");
    // Nobody can answer any more, and nobody waits for it either.
    let late = desktop.ask("explorer", |request| ToProgram::Save { request });
    assert_eq!(late.unwrap_err().code, code::UNAVAILABLE);
    drop(desktop);
    assert!(!folder.path().join("doma/desktop.sock").exists());
}

#[test]
fn a_watcher_sees_the_present_and_then_every_change() {
    let folder = tempfile::tempdir().unwrap();
    let desktop = Fake::start(folder.path()).unwrap();
    let mut bar = Client::connect_to(desktop.path(), "taskbar", "3f2a").unwrap();
    bar.send(&ToCompositor::Watch {
        what: vec![Topic::Windows, Topic::Workspaces, Topic::Super],
    });
    let lines = until(&mut bar, |line| {
        matches!(line, ToProgram::Workspaces { .. })
    });
    let windows = lines.iter().find_map(|line| match line {
        ToProgram::Windows { list } => Some(list.clone()),
        _ => None,
    });
    assert_eq!(windows.unwrap().len(), 3);

    // Blender is on the second workspace.
    bar.send(&ToCompositor::Window {
        id: 3,
        action: WindowAction::Activate,
    });
    let lines = until(
        &mut bar,
        |line| matches!(line, ToProgram::WindowChanged { window } if window.id == 3 && window.active),
    );
    assert!(lines.contains(&ToProgram::Workspaces {
        current: 2,
        count: 4
    }));
    bar.send(&ToCompositor::Window {
        id: 1,
        action: WindowAction::Close,
    });
    until(&mut bar, |line| *line == ToProgram::WindowClosed { id: 1 });
    desktop.tap_super();
    let lines = until(&mut bar, |line| *line == ToProgram::Super);
    // It didn't ask for these.
    desktop.set_lock(LockState::Covered);
    desktop.tap_super();
    let more = until(&mut bar, |line| *line == ToProgram::Super);
    assert!(
        !lines
            .iter()
            .chain(&more)
            .any(|line| matches!(line, ToProgram::Lock { .. }))
    );
}

#[test]
fn a_layout_is_on_trial_until_somebody_decides() {
    let folder = tempfile::tempdir().unwrap();
    let desktop = Fake::start(folder.path()).unwrap();
    let mut settings = Client::connect_to(desktop.path(), "settings", "3f2a").unwrap();
    let (before, _) = desktop.displays();
    let mut wide = before.clone();
    wide[0].scale = 1.5;

    let attempt = |settings: &mut Client| {
        let displays = wide.clone();
        let number = settings.ask(|request| ToCompositor::TryDisplays {
            request,
            displays,
            seconds: 15,
        });
        until(settings, is_answer(number));
        assert_eq!(desktop.displays(), (wide.clone(), Some(15)));
    };
    attempt(&mut settings);
    desktop.end_trial();
    assert_eq!(desktop.displays(), (before.clone(), None));

    attempt(&mut settings);
    let number = settings.ask(|request| ToCompositor::KeepDisplays { request });
    until(&mut settings, is_answer(number));
    assert_eq!(desktop.displays(), (wide, None));

    let number = settings.ask(|request| ToCompositor::DropDisplays { request });
    let lines = until(&mut settings, is_answer(number));
    let Some(ToProgram::Done(done)) = lines.into_iter().find(is_answer(number)) else {
        unreachable!();
    };
    assert_eq!(done.into_result().unwrap_err().code, code::REFUSED);
}

#[test]
fn only_the_session_manager_locks() {
    let folder = tempfile::tempdir().unwrap();
    let desktop = Fake::start(folder.path()).unwrap();
    let mut files = Client::connect_to(desktop.path(), "explorer", "3f2a").unwrap();
    let number = files.ask(|request| ToCompositor::Lock { request });
    let lines = until(&mut files, is_answer(number));
    let Some(ToProgram::Done(done)) = lines.into_iter().find(is_answer(number)) else {
        unreachable!();
    };
    assert_eq!(done.into_result().unwrap_err().code, code::DENIED);

    let mut session = Client::connect_to(desktop.path(), "session", "3f2a").unwrap();
    session.ask(|request| ToCompositor::Lock { request });
    let covered = ToProgram::Lock {
        state: LockState::Covered,
    };
    until(&mut session, |line| *line == covered);
    let number = session.ask(|request| ToCompositor::Token {
        request,
        app: "blender".into(),
    });
    let lines = until(&mut session, is_answer(number));
    assert!(lines.contains(&ToProgram::Done(Done::new(
        number,
        Ok(json!({"token": "fake-1"}))
    ))));
}

#[test]
fn nothing_wakes_a_program_at_rest() {
    let (mut client, mut server, id) = both();
    assert!(!is_readable(&client, Duration::ZERO));
    assert!(!is_readable(&server, Duration::ZERO));
    assert!(client.dispatch().is_empty());
    assert!(server.dispatch().is_empty());
    server.send(id, &ToProgram::Super);
    assert_eq!(next(&mut client), [ClientEvent::Line(ToProgram::Super)]);
    assert!(!is_readable(&client, Duration::ZERO));
}

/// Tokio's `AsyncFd` only hears of changes. `dispatch` leaves nothing behind that it would have to hear of twice.
#[test]
fn a_loop_that_only_hears_of_changes_misses_nothing() {
    use rustix::event::epoll::{self, CreateFlags, EventData, EventFlags};
    let (mut client, mut server, id) = both();
    let outer = epoll::create(CreateFlags::CLOEXEC).unwrap();
    let changes = EventFlags::IN | EventFlags::ET;
    epoll::add(&outer, &client, EventData::new_u64(1), changes).unwrap();
    for workspace in 1..=20 {
        let line = ToProgram::Workspaces {
            current: workspace,
            count: 20,
        };
        server.send(id, &line);
        assert!(is_readable(&outer, PATIENCE), "line {workspace} was missed");
        let mut events = Vec::with_capacity(1);
        let buffer = rustix::buffer::spare_capacity(&mut events);
        epoll::wait(&outer, buffer, Some(&PATIENCE.try_into().unwrap())).unwrap();
        assert_eq!(client.dispatch(), [ClientEvent::Line(line)]);
    }
}

/// Neither side waits for the other, and the one descriptor is enough to get everything across.
#[test]
fn more_than_a_socket_holds_arrives_whole_and_in_order() {
    let (mut client, mut server, id) = both();
    let tree = |number: usize| ToCompositor::Tree {
        window: number.to_string(),
        root: Node {
            name: "x".repeat(300_000),
            ..Node::default()
        },
    };
    for number in 0..20 {
        client.send(&tree(number));
    }
    let mut arrived = Vec::new();
    while arrived.len() < 20 {
        assert!(is_readable(&server, PATIENCE));
        arrived.extend(server.dispatch());
        // Only if it asks for it.
        if is_readable(&client, Duration::ZERO) {
            assert!(client.dispatch().is_empty());
        }
    }
    for (number, event) in arrived.into_iter().enumerate() {
        assert!(
            event == ServerEvent::Line(id, tree(number)),
            "line {number}"
        );
    }
    assert!(!is_readable(&client, Duration::ZERO));
}

#[test]
fn what_a_program_left_behind_is_read_before_its_end() {
    let (mut client, mut server, id) = both();
    for workspace in 1..=3 {
        client.send(&ToCompositor::ShowWorkspace { workspace });
    }
    drop(client);
    let mut events = Vec::new();
    while !events.contains(&ServerEvent::Gone(id)) {
        assert!(is_readable(&server, PATIENCE));
        events.extend(server.dispatch());
    }
    assert_eq!(events.len(), 4);
    assert_eq!(events.last(), Some(&ServerEvent::Gone(id)));
    assert_eq!((server.pid(id), server.programs().count()), (None, 0));
    // An answer that comes too late goes nowhere.
    server.answer(id, 1, Ok(()));
    assert!(!is_readable(&server, Duration::ZERO));
}

/// Whoever writes nonsense gets it ignored, and whoever asks for something new gets an answer.
#[test]
fn strange_lines_do_no_harm() {
    let mut server = Server::new().unwrap();
    let (mut raw, there) = UnixStream::pair().unwrap();
    let id = server.add(there).unwrap();
    raw.write_all(b"\n  \nnonsense\n{\"type\":\"dance\"}\n[1,2]\n\xff\xfe\n")
        .unwrap();
    raw.write_all(b"{\"type\":\"done\",\"request\":1}\n")
        .unwrap();
    raw.write_all(b"{\"type\":\"dance\",\"request\":9}\n{\"type\":\"token\",\"request\":10}\n")
        .unwrap();
    raw.write_all(b"{\"type\":\"show-workspace\",\"workspace\":2}\nunfinished")
        .unwrap();
    let mut events = Vec::new();
    while events.is_empty() {
        assert!(is_readable(&server, PATIENCE));
        events = server.dispatch();
    }
    let known = ToCompositor::ShowWorkspace { workspace: 2 };
    assert_eq!(events, [ServerEvent::Line(id, known)]);

    raw.set_read_timeout(Some(PATIENCE)).unwrap();
    let mut answers = BufReader::new(raw).lines();
    for number in [9, 10] {
        let answer: ToProgram = serde_json::from_str(&answers.next().unwrap().unwrap()).unwrap();
        let ToProgram::Done(done) = answer else {
            panic!("not an answer: {answer:?}");
        };
        assert_eq!(done.request, number);
        assert_eq!(done.into_result().unwrap_err().code, code::UNSUPPORTED);
    }
}

#[test]
fn a_line_without_an_end_is_skipped() {
    let mut server = Server::new().unwrap();
    let (mut raw, there) = UnixStream::pair().unwrap();
    let id = server.add(there).unwrap();
    let writer = std::thread::spawn(move || {
        let part = vec![b'x'; 1024 * 1024];
        for _ in 0..=LONGEST_LINE / part.len() {
            raw.write_all(&part).unwrap();
        }
        raw.write_all(b"\n{\"type\":\"show-workspace\",\"workspace\":2}\n")
            .unwrap();
        raw
    });
    let mut events = Vec::new();
    while events.is_empty() {
        assert!(is_readable(&server, PATIENCE));
        events = server.dispatch();
    }
    let known = ToCompositor::ShowWorkspace { workspace: 2 };
    assert_eq!(events, [ServerEvent::Line(id, known)]);
    drop(writer.join().unwrap());
}

/// A program that hangs must not fill the memory of the compositor.
#[test]
fn whoever_never_reads_is_let_go() {
    let mut server = Server::new().unwrap();
    let (mut raw, there) = UnixStream::pair().unwrap();
    let id = server.add(there).unwrap();
    let line = ToProgram::Leave {
        how: "x".repeat(8 * 1024 * 1024),
    };
    for _ in 0..10 {
        server.send(id, &line);
    }
    assert!(is_readable(&server, PATIENCE));
    assert_eq!(server.dispatch(), [ServerEvent::Gone(id)]);
    // The other side notices as well.
    raw.set_read_timeout(Some(PATIENCE)).unwrap();
    let mut rest = Vec::new();
    raw.read_to_end(&mut rest).unwrap();
    assert!(rest.len() < line_length(&line));
}

fn line_length(line: &ToProgram) -> usize {
    serde_json::to_string(line).unwrap().len()
}

#[test]
fn a_missing_desktop_is_explained() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("doma/desktop.sock");
    let Err(error) = Client::connect_to(&path, "explorer", "3f2a") else {
        panic!("connected to nothing");
    };
    assert_eq!(error.code(), code::UNAVAILABLE);
    let text = error.to_string();
    assert!(
        text.contains(path.to_str().unwrap()) && text.contains("DOMA_FOREIGN=1"),
        "{text}"
    );
}

/// The compositor may not be ready yet, or be the next one after a crash. The socket belongs to the session manager.
#[test]
fn a_connection_waits_in_line() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("desktop.sock");
    let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
    let mut client = Client::connect_to(&path, "explorer", "3f2a").unwrap();
    let number = client.ask(|request| ToCompositor::KeepDisplays { request });

    let mut server = Server::new().unwrap();
    let id = server.add(listener.accept().unwrap().0).unwrap();
    let events = server.dispatch();
    let question = ToCompositor::KeepDisplays { request: number };
    assert_eq!(events.last(), Some(&ServerEvent::Line(id, question)));
    server.answer(id, number, Ok(()));
    let answer = ToProgram::Done(Done::new(number, Ok(())));
    assert_eq!(next(&mut client), [ClientEvent::Line(answer)]);
}
