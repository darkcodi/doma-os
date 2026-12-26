//! What a screen promises to whoever drives it (docs/TESTING.md, "Virtual screens"), over a real socket, with made-up
//! time and without a compositor.

use doma_screens::fake::{Event, FakeApp, FakeFiles, FakeScreen, control, folder};
use doma_screens::protocol::{
    Action, Button, Display, Node, Reply, Request, Target, Until, VERSION,
};
use doma_screens::{ANSWER, FIRST_WINDOW, Folders, Input, Picture, Refusal, Screen, Server, Who};
use rustix::event::{PollFd, PollFlags, poll};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use std::rc::Rc;
use std::time::{Duration, Instant};
use tempfile::TempDir;

struct Line {
    stream: UnixStream,
    received: Vec<u8>,
}

impl Line {
    fn send(&mut self, request: &Value) {
        writeln!(self.stream, "{request}").unwrap();
    }

    fn reply(&mut self) -> Option<Reply> {
        let mut chunk = [0; 65536];
        loop {
            match self.stream.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => self.received.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) => panic!("{e}"),
            }
        }
        let end = self.received.iter().position(|b| *b == b'\n')?;
        let line: Vec<u8> = self.received.drain(..=end).collect();
        Some(serde_json::from_slice(&line).unwrap())
    }

    fn is_closed(&mut self) -> bool {
        matches!(self.stream.read(&mut [0; 1]), Ok(0))
    }
}

struct Bench {
    folder: TempDir,
    server: Server,
    screen: FakeScreen,
    now: Instant,
    agent: Line,
}

impl Bench {
    fn new(screen: FakeScreen) -> Bench {
        Bench::with_owner(screen, false)
    }

    fn with_owner(screen: FakeScreen, owner: bool) -> Bench {
        let folder = tempfile::tempdir().unwrap();
        for name in ["pictures", "logs"] {
            fs::create_dir(folder.path().join(name)).unwrap();
        }
        let mut server = Server::new(Folders {
            pictures: Some(folder.path().join("pictures")),
            logs: Some(folder.path().join("logs")),
        })
        .unwrap();
        server.listen(&folder.path().join("a"), Who::Agent).unwrap();
        if owner {
            server.listen(&folder.path().join("o"), Who::Owner).unwrap();
        }
        let agent = connect(&folder, "a");
        Bench {
            folder,
            server,
            screen,
            now: Instant::now(),
            agent,
        }
    }

    fn dispatch(&mut self) {
        self.server.dispatch_at(&mut self.screen, self.now);
    }

    fn send(&mut self, steps: Value) {
        self.agent
            .send(&json!({"version": 1, "id": 7, "steps": steps}));
        self.dispatch();
    }

    fn later(&mut self, by: Duration) {
        self.now += by;
        self.dispatch();
    }

    /// The answer, once pictures have been written.
    fn reply(&mut self) -> Reply {
        for _ in 0..100 {
            if let Some(reply) = self.agent.reply() {
                return reply;
            }
            let limit = rustix::time::Timespec {
                tv_sec: 20,
                tv_nsec: 0,
            };
            let ready = poll(
                &mut [PollFd::from_borrowed_fd(self.server.as_fd(), PollFlags::IN)],
                Some(&limit),
            )
            .unwrap();
            assert_eq!(ready, 1, "no answer, and nothing that could bring one");
            self.dispatch();
        }
        panic!("no answer");
    }

    fn run(&mut self, steps: Value) -> Reply {
        self.send(steps);
        self.reply()
    }

    fn ok(&mut self, steps: Value) -> Reply {
        let reply = self.run(steps);
        assert!(reply.ok, "{:?}", reply.failure);
        reply
    }

    fn fails(&mut self, steps: Value, code: &str) -> doma_screens::protocol::Failure {
        let failure = self.run(steps).failure.expect("it should have failed");
        assert_eq!(failure.code, code, "{}", failure.message);
        failure
    }
}

fn connect(folder: &TempDir, name: &str) -> Line {
    let stream = UnixStream::connect(folder.path().join(name)).unwrap();
    stream.set_nonblocking(true).unwrap();
    Line {
        stream,
        received: Vec::new(),
    }
}

/// The home folder of docs/TESTING.md, with the small copy of Explorer.
fn files() -> (TempDir, FakeScreen) {
    let home = tempfile::tempdir().unwrap();
    fs::create_dir_all(home.path().join("Sample/Projects")).unwrap();
    fs::create_dir_all(home.path().join(".config/doma")).unwrap();
    fs::write(home.path().join(".config/doma/doma.toml"), "schema = 1\n").unwrap();
    let mut screen = FakeScreen::default();
    let mut app = FakeFiles::new(home.path().into(), home.path().join(".config/doma"), None);
    app.open(&mut screen, "~", None);
    screen.set_app(app);
    (home, screen)
}

fn button(id: &str, name: &str, x: f64) -> Node {
    Node {
        actions: vec!["click".into()],
        ..control(id, "button", name, x, 0.0, 100.0, 30.0)
    }
}

/// Notes every event, and does with it what a test wants.
type Heard = Rc<RefCell<Vec<Event>>>;

struct Notes<F> {
    heard: Heard,
    act: F,
}

impl<F: FnMut(&mut FakeScreen, u64, &Event)> FakeApp for Notes<F> {
    fn event(&mut self, screen: &mut FakeScreen, window: u64, event: &Event) {
        self.heard.borrow_mut().push(event.clone());
        (self.act)(screen, window, event);
    }
}

fn app(screen: &mut FakeScreen, act: impl FnMut(&mut FakeScreen, u64, &Event) + 'static) -> Heard {
    let heard = Heard::default();
    screen.set_app(Notes {
        heard: Rc::clone(&heard),
        act,
    });
    heard
}

#[test]
fn the_example_from_the_docs() {
    let (home, screen) = files();
    let mut bench = Bench::new(screen);
    let reply = bench.ok(json!([
        {"do": "click", "target": {"role": "folder", "name": "Sample"}, "button": "right"},
        {"do": "click", "target": {"id": "explorer.keep-after-restart"}},
        {"do": "wait", "target": {"id": "explorer.persistence"}, "until": {"value": "persistent"}, "timeout-ms": 10000},
        {"do": "open", "target": {"role": "folder", "name": "Sample"}},
        {"do": "click", "target": {"role": "folder", "name": "Projects"}},
        {"do": "wait", "target": {"id": "explorer.persistence"}, "until": {"value": "inherited"}, "timeout-ms": 10000},
        {"do": "capture", "window": "explorer", "out": "result.png"},
        {"do": "tree"}
    ]));
    assert_eq!(reply.results.len(), 8);
    // An action returns what it changed: the menu that opened, and the status that is different.
    let changed = &reply.results[0].changed;
    assert!(changed.iter().any(|n| n.id == "explorer.keep-after-restart"));
    let changed = &reply.results[1].changed;
    let status = changed
        .iter()
        .find(|n| n.id == "explorer.persistence")
        .unwrap();
    assert_eq!(status.value.as_deref(), Some("persistent"));
    assert!(reply.results.windows(2).all(|r| r[0].frame <= r[1].frame));
    let picture = reply.results[6].picture.clone().unwrap();
    assert!(Picture::load(picture.as_ref()).is_ok());
    let tree = reply.results[7].tree.clone().unwrap();
    assert_eq!((tree.role.as_str(), tree.children.len()), ("screen", 2));
    let profile = fs::read_to_string(home.path().join(".config/doma/doma.toml")).unwrap();
    assert_eq!(profile.matches("~/Sample").count(), 1);
}

#[test]
fn the_first_failure_ends_the_request_and_the_screen_stays_open() {
    let (_home, screen) = files();
    let mut bench = Bench::new(screen);
    let reply = bench.run(json!([
        {"do": "click", "target": {"role": "folder", "name": "Sample"}},
        {"do": "click", "target": {"role": "folder", "name": "Sampel"}},
        {"do": "click", "target": {"role": "folder", "name": "Sample"}}
    ]));
    assert_eq!((reply.id, reply.ok, reply.results.len()), (7, false, 1));
    let failure = reply.failure.unwrap();
    assert_eq!((failure.step, failure.code.as_str()), (1, "not-found"));
    assert_eq!(failure.near[0].name, "Sample");
    let picture = Picture::load(failure.picture.unwrap().as_ref()).unwrap();
    // Cut out around the window that was asked for, and not the whole screen.
    assert!(picture.width < 1440 && picture.height < 900, "{picture:?}");
    bench.ok(json!([{"do": "check", "target": {"window": "explorer"}, "until": {}}]));
}

#[test]
fn a_wait_ends_with_the_event_and_not_with_a_timer() {
    let mut screen = FakeScreen::default();
    let window = screen.open("explorer", "Home", (0.0, 50.0, 400.0, 300.0), Some(vec![]));
    let mut bench = Bench::new(screen);
    bench.send(json!([{"do": "wait", "target": {"id": "explorer.done"}, "timeout-ms": 10000}]));
    assert_eq!(bench.agent.reply(), None);
    // The only timer is the deadline itself. Nothing looks again before that.
    assert_eq!(
        bench.server.deadline(),
        Some(bench.now + Duration::from_secs(10))
    );
    bench.later(Duration::from_secs(3));
    assert_eq!(bench.agent.reply(), None);
    bench.screen.edit(window, |root| {
        root.children.push(button("explorer.done", "Done", 0.0))
    });
    bench.dispatch();
    let reply = bench.agent.reply().unwrap();
    assert_eq!(reply.results[0].node.as_ref().unwrap().id, "explorer.done");
    assert_eq!(bench.server.deadline(), None);
}

#[test]
fn a_wait_that_runs_out_says_what_was_there_instead() {
    let (_home, screen) = files();
    let mut bench = Bench::new(screen);
    bench.send(json!([{"do": "wait", "target": {"id": "explorer.persistence"}, "until": {"value": "persistent"}, "timeout-ms": 10000}]));
    bench.later(Duration::from_millis(9999));
    assert_eq!(bench.agent.reply(), None);
    bench.later(Duration::from_millis(1));
    let failure = bench.reply().failure.unwrap();
    assert_eq!(failure.code, "timeout");
    assert_eq!(failure.expected.as_deref(), Some("value \"persistent\""));
    assert_eq!(failure.actual.as_deref(), Some("value \"temporary\""));
    assert_eq!(
        failure.near[0].source.as_deref(),
        Some("apps/explorer/src/view.rs:1")
    );
    assert!(
        failure.message.contains("Waited 10 s."),
        "{}",
        failure.message
    );
}

#[test]
fn waiting_until_something_is_gone() {
    let (_home, screen) = files();
    let mut bench = Bench::new(screen);
    bench.ok(json!([
        {"do": "click", "target": {"role": "folder", "name": "Sample"}, "button": "right"},
        {"do": "check", "target": {"role": "menu"}, "until": {}}
    ]));
    bench.send(json!([{"do": "wait", "target": {"role": "menu"}, "until": {"gone": true}, "timeout-ms": 5000}]));
    assert_eq!(bench.agent.reply(), None);
    let window = bench.screen.windows()[0].id;
    bench
        .screen
        .edit(window, |root| root.children.retain(|n| n.role != "menu"));
    bench.dispatch();
    assert!(bench.agent.reply().unwrap().ok);
}

#[test]
fn a_check_fails_at_once() {
    let (_home, screen) = files();
    let mut bench = Bench::new(screen);
    let failure = bench.fails(
        json!([{"do": "check", "target": {"id": "explorer.persistence"}, "until": {"value": "persistent"}}]),
        "not-true",
    );
    assert_eq!(failure.actual.as_deref(), Some("value \"temporary\""));
    bench.fails(
        json!([{"do": "check", "target": {"id": "explorer.nothing"}, "until": {}}]),
        "not-found",
    );
}

#[test]
fn an_ambiguous_target_is_refused_with_everything_it_could_mean() {
    let mut screen = FakeScreen::default();
    screen.open(
        "explorer",
        "Home",
        (0.0, 50.0, 400.0, 300.0),
        Some(vec![folder("Sample", 0), folder("Sample", 1)]),
    );
    let heard = app(&mut screen, |_, _, _| {});
    let mut bench = Bench::new(screen);
    for step in [
        json!({"do": "click", "target": {"role": "folder", "name": "Sample"}}),
        json!({"do": "wait", "target": {"role": "folder", "name": "Sample"}, "timeout-ms": 5000}),
        json!({"do": "check", "target": {"role": "folder", "name": "Sample"}, "until": {}}),
    ] {
        let failure = bench.fails(json!([step]), "ambiguous");
        assert_eq!(failure.near.len(), 2);
    }
    assert!(heard.borrow().is_empty());
    assert!(
        bench.screen.sent.is_empty(),
        "the pointer must not move for a guess"
    );
}

#[test]
fn a_control_under_another_window_is_not_clicked() {
    let mut screen = FakeScreen::default();
    let files = screen.open(
        "explorer",
        "Home",
        (100.0, 100.0, 300.0, 300.0),
        Some(vec![folder("Sample", 0)]),
    );
    screen.open("blender", "Blender", (50.0, 60.0, 600.0, 500.0), None);
    let heard = app(&mut screen, |_, _, _| {});
    let mut bench = Bench::new(screen);
    let target = json!({"window": "explorer", "role": "folder", "name": "Sample"});
    let failure = bench.fails(json!([{"do": "click", "target": target}]), "covered");
    assert!(
        failure
            .message
            .contains("is covered by blender #2 \"Blender\""),
        "{}",
        failure.message
    );
    // Part of it sticks out: a person would click there, and so do we.
    bench.screen.change_window(files, |w| {
        w.bounds.x = 500.0;
        w.title_bar.x = 500.0;
    });
    bench.ok(json!([{"do": "click", "target": target}]));
    assert!(matches!(&heard.borrow()[..], [.., Event::Click { name, .. }] if name == "Sample"));
    let Some(Input::Move { x, .. }) = bench.screen.sent.first() else {
        panic!()
    };
    assert!(*x >= 650.0, "{x}");
}

#[test]
fn a_control_under_a_menu_is_not_clicked() {
    let (_home, screen) = files();
    let mut bench = Bench::new(screen);
    let window = bench.screen.windows()[0].id;
    bench.screen.edit(window, |root| {
        let mut menu = control("explorer.menu", "menu", "", 0.0, 0.0, 320.0, 200.0);
        menu.children = vec![button("explorer.first", "First", 0.0)];
        root.children.push(menu);
    });
    let failure = bench.fails(
        json!([{"do": "click", "target": {"role": "folder", "name": "Sample"}}]),
        "covered",
    );
    assert!(
        failure.message.contains("covered by"),
        "{}",
        failure.message
    );
}

#[test]
fn a_window_on_another_workspace_cant_be_clicked() {
    let mut screen = FakeScreen::default();
    let id = screen.open(
        "explorer",
        "Home",
        (0.0, 50.0, 300.0, 300.0),
        Some(vec![folder("Sample", 0)]),
    );
    screen.change_window(id, |w| w.visible = false);
    let mut bench = Bench::new(screen);
    let target = json!({"window": "explorer", "role": "folder", "name": "Sample"});
    bench.fails(json!([{"do": "click", "target": target}]), "covered");
    let failure = bench.fails(
        json!([{"do": "check", "target": target, "until": {}}]),
        "not-true",
    );
    assert_eq!(failure.actual.as_deref(), Some("out of sight"));
}

#[test]
fn what_is_scrolled_away_is_brought_into_view_first() {
    let mut list = control("explorer.list", "scroll-view", "", 0.0, 0.0, 300.0, 100.0);
    list.children = vec![Node {
        actions: vec!["click".into(), "scroll-into-view".into()],
        ..control("explorer.last", "folder", "Last", 0.0, 500.0, 300.0, 24.0)
    }];
    let mut screen = FakeScreen::default();
    screen.open(
        "explorer",
        "Home",
        (0.0, 50.0, 300.0, 300.0),
        Some(vec![list]),
    );
    let heard = app(&mut screen, |screen, window, event| {
        if matches!(event, Event::Invoke { action, .. } if action == "scroll-into-view") {
            screen.edit(window, |root| root.children[0].children[0].bounds.y = 40.0);
        }
    });
    let mut bench = Bench::new(screen);
    bench.ok(json!([{"do": "click", "target": {"id": "explorer.last"}}]));
    assert!(
        matches!(heard.borrow().last(), Some(Event::Click { id, .. }) if id == "explorer.last")
    );
    // An app that can't do that is told apart from one that did nothing.
    let window = bench.screen.windows()[0].id;
    bench.screen.edit(window, |root| {
        root.children[0].children[0].bounds.y = 500.0;
        root.children[0].children[0].actions.clear();
    });
    let failure = bench.fails(
        json!([{"do": "click", "target": {"id": "explorer.last"}}]),
        "covered",
    );
    assert!(
        failure.message.contains("out of sight"),
        "{}",
        failure.message
    );
}

#[test]
fn a_tree_that_is_out_of_date_is_refused() {
    let (_home, mut screen) = files();
    screen.prompt = false;
    screen.hangs = true;
    let mut bench = Bench::new(screen);
    bench.send(json!([{"do": "click", "target": {"role": "folder", "name": "Sample"}}]));
    assert_eq!(bench.agent.reply(), None);
    // The app has the pointer over it, and says nothing for as long as it may take.
    bench.later(ANSWER);
    let failure = bench.reply().failure.unwrap();
    assert_eq!(failure.code, "stale");
    for (step, code) in [
        (
            json!({"do": "click", "target": {"role": "folder", "name": "Sample"}}),
            "stale",
        ),
        (
            json!({"do": "check", "target": {"id": "explorer.persistence"}, "until": {}}),
            "stale",
        ),
        (json!({"do": "tree", "window": "explorer"}), "stale"),
        (
            json!({"do": "wait", "target": {"id": "explorer.persistence"}, "timeout-ms": 100}),
            "timeout",
        ),
    ] {
        bench.send(json!([step]));
        bench.later(ANSWER);
        assert_eq!(bench.reply().failure.unwrap().code, code, "{step}");
    }
    // The rest of the screen can still be read.
    bench.send(json!([{"do": "tree"}]));
    bench.later(ANSWER);
    let tree = bench.reply().results.remove(0).tree.unwrap();
    assert_eq!(tree.children[0].value.as_deref(), Some("out of date"));
}

#[test]
fn a_slow_answer_is_waited_for() {
    let (_home, mut screen) = files();
    screen.prompt = false;
    let mut bench = Bench::new(screen);
    bench.send(json!([
        {"do": "click", "target": {"role": "folder", "name": "Sample"}, "button": "right"},
        {"do": "click", "target": {"id": "explorer.keep-after-restart"}},
        {"do": "check", "target": {"id": "explorer.persistence"}, "until": {"value": "persistent"}}
    ]));
    let mut turns = 0;
    let reply = loop {
        if let Some(reply) = bench.agent.reply() {
            break reply;
        }
        turns += 1;
        assert!(turns < 50, "it never ends");
        bench.now += Duration::from_millis(700);
        bench.screen.react();
        bench.dispatch();
    };
    assert!(reply.ok, "{:?}", reply.failure);
    assert!(
        turns >= 3,
        "each step waits for the app, so it takes some turns: {turns}"
    );
}

#[test]
fn an_app_that_takes_input_and_never_answers() {
    let mut screen = FakeScreen::default();
    screen.open(
        "explorer",
        "Home",
        (0.0, 50.0, 300.0, 300.0),
        Some(vec![button("explorer.go", "Go", 0.0)]),
    );
    screen.prompt = false;
    let mut bench = Bench::new(screen);
    bench.send(json!([{"do": "press", "keys": "Return"}]));
    bench.later(ANSWER);
    let failure = bench.reply().failure.unwrap();
    assert_eq!(failure.code, "timeout");
    assert!(
        failure.message.contains("explorer #1 got the input"),
        "{}",
        failure.message
    );
}

#[test]
fn a_control_that_runs_away_from_the_pointer() {
    let mut screen = FakeScreen::default();
    screen.open(
        "explorer",
        "Home",
        (0.0, 50.0, 600.0, 300.0),
        Some(vec![button("explorer.go", "Go", 0.0)]),
    );
    let heard = app(&mut screen, |screen, window, event| {
        if matches!(event, Event::Enter { id, .. } if id == "explorer.go") {
            screen.edit(window, |root| {
                let x = root.children[0].bounds.x;
                root.children[0].bounds.x = if x > 0.0 { 0.0 } else { 300.0 };
            });
        }
    });
    let mut bench = Bench::new(screen);
    let failure = bench.fails(
        json!([{"do": "click", "target": {"id": "explorer.go"}}]),
        "stale",
    );
    assert!(
        failure.message.contains("keeps moving away"),
        "{}",
        failure.message
    );
    assert!(
        !heard
            .borrow()
            .iter()
            .any(|e| matches!(e, Event::Click { .. }))
    );
}

#[test]
fn a_control_that_moves_once_is_followed() {
    let mut screen = FakeScreen::default();
    screen.open(
        "explorer",
        "Home",
        (0.0, 50.0, 600.0, 300.0),
        Some(vec![button("explorer.go", "Go", 0.0)]),
    );
    let heard = app(&mut screen, |screen, window, event| {
        if matches!(event, Event::Enter { id, .. } if id == "explorer.go") {
            screen.edit(window, |root| root.children[0].bounds.x = 300.0);
        }
    });
    let mut bench = Bench::new(screen);
    bench.ok(json!([{"do": "click", "target": {"id": "explorer.go"}}]));
    assert!(matches!(heard.borrow().last(), Some(Event::Click { id, .. }) if id == "explorer.go"));
}

#[test]
fn a_control_that_disappears_on_the_way() {
    let mut screen = FakeScreen::default();
    screen.open(
        "explorer",
        "Home",
        (0.0, 50.0, 600.0, 300.0),
        Some(vec![button("explorer.go", "Go", 0.0)]),
    );
    app(&mut screen, |screen, window, event| {
        if matches!(event, Event::Enter { .. }) {
            screen.edit(window, |root| root.children.clear());
        }
    });
    let mut bench = Bench::new(screen);
    let failure = bench.fails(
        json!([{"do": "click", "target": {"id": "explorer.go"}}]),
        "stale",
    );
    assert!(failure.message.contains("was gone"), "{}", failure.message);
}

#[test]
fn what_is_switched_off_isnt_used() {
    let mut screen = FakeScreen::default();
    let off = Node {
        disabled: true,
        ..button("explorer.go", "Go", 0.0)
    };
    screen.open(
        "explorer",
        "Home",
        (0.0, 50.0, 600.0, 300.0),
        Some(vec![off]),
    );
    let mut bench = Bench::new(screen);
    bench.fails(
        json!([{"do": "click", "target": {"id": "explorer.go"}}]),
        "disabled",
    );
    bench.fails(
        json!([{"do": "invoke", "target": {"id": "explorer.go"}, "action": "click"}]),
        "disabled",
    );
}

#[test]
fn an_action_of_the_control_itself() {
    let mut screen = FakeScreen::default();
    screen.open(
        "explorer",
        "Home",
        (0.0, 50.0, 600.0, 300.0),
        Some(vec![button("explorer.go", "Go", 0.0)]),
    );
    let heard = app(&mut screen, |screen, _, event| {
        if matches!(event, Event::Invoke { value: Some(v), .. } if v == "no") {
            screen.refuse(Refusal::refused("Explorer doesn't want to."));
        }
    });
    let mut bench = Bench::new(screen);
    bench.ok(json!([{"do": "invoke", "target": {"id": "explorer.go"}, "action": "click"}]));
    assert!(bench.screen.sent.is_empty(), "no pointer is involved");
    assert_eq!(heard.borrow().len(), 1);
    let failure = bench.fails(
        json!([{"do": "invoke", "target": {"id": "explorer.go"}, "action": "expand"}]),
        "unsupported",
    );
    assert!(
        failure.message.contains("It has click."),
        "{}",
        failure.message
    );
    let failure = bench.fails(
        json!([{"do": "invoke", "target": {"id": "explorer.go"}, "action": "click", "value": "no"}]),
        "refused",
    );
    assert_eq!(failure.message, "Explorer doesn't want to.");
}

#[test]
fn clicks_with_keys_held_and_counted() {
    let mut screen = FakeScreen::default();
    screen.open(
        "explorer",
        "Home",
        (0.0, 50.0, 600.0, 300.0),
        Some(vec![button("explorer.go", "Go", 0.0)]),
    );
    let heard = app(&mut screen, |_, _, _| {});
    let mut bench = Bench::new(screen);
    bench.ok(json!([{"do": "click", "target": {"id": "explorer.go"}, "count": 2, "held": ["Shift", "Ctrl"]}]));
    let clicks: Vec<u32> = heard
        .borrow()
        .iter()
        .filter_map(|e| match e {
            Event::Click { count, held, .. } => {
                assert_eq!(held.len(), 2);
                Some(*count)
            }
            _ => None,
        })
        .collect();
    assert_eq!(clicks, [1, 2]);
    assert_eq!(bench.screen.sent.last(), Some(&Input::LetGo));
}

#[test]
fn dragging_one_thing_onto_another() {
    let mut screen = FakeScreen::default();
    screen.open(
        "explorer",
        "Home",
        (0.0, 50.0, 300.0, 300.0),
        Some(vec![folder("Sample", 0), folder("Archive", 5)]),
    );
    let heard = app(&mut screen, |_, _, _| {});
    let mut bench = Bench::new(screen);
    bench.ok(json!([{"do": "drag", "from": {"role": "folder", "name": "Sample"}, "to": {"role": "folder", "name": "Archive"}}]));
    let dropped = Event::Drop {
        from: "Sample".into(),
        to: "Archive".into(),
    };
    assert_eq!(heard.borrow().last(), Some(&dropped));
    // The button goes down, the pointer moves a little, then all the way, and only then the button comes up.
    let kinds: Vec<&str> = bench
        .screen
        .sent
        .iter()
        .map(|input| match input {
            Input::Move { .. } => "move",
            Input::Press { .. } => "press",
            Input::Release { .. } => "release",
            _ => "other",
        })
        .collect();
    assert_eq!(kinds, ["move", "press", "move", "move", "release"]);
}

#[test]
fn an_app_that_takes_a_moment_gets_one_press_for_a_drag() {
    let mut screen = FakeScreen::default();
    screen.open(
        "explorer",
        "Home",
        (0.0, 50.0, 300.0, 300.0),
        Some(vec![folder("Sample", 0), folder("Archive", 5)]),
    );
    let heard = app(&mut screen, |_, _, _| {});
    screen.prompt = false;
    let mut bench = Bench::new(screen);
    bench.send(json!([{"do": "drag", "from": {"role": "folder", "name": "Sample"}, "to": {"role": "folder", "name": "Archive"}}]));
    for _ in 0..50 {
        bench.screen.react();
        bench.dispatch();
    }
    let presses = bench
        .screen
        .sent
        .iter()
        .filter(|input| matches!(input, Input::Press { .. }));
    assert_eq!(presses.count(), 1);
    assert!(matches!(heard.borrow().last(), Some(Event::Drop { .. })));
    assert!(bench.reply().ok);
}

#[test]
fn a_drag_into_an_app_that_says_nothing_rests_there_before_the_drop() {
    let mut screen = FakeScreen::default();
    screen.open(
        "explorer",
        "Home",
        (0.0, 50.0, 300.0, 300.0),
        Some(vec![folder("Sample", 0)]),
    );
    screen.open("firefox", "Page", (400.0, 50.0, 300.0, 300.0), None);
    let mut bench = Bench::new(screen);
    bench.send(json!([{"do": "drag", "from": {"window": "explorer", "role": "folder", "name": "Sample"}, "to": {"at": [500, 200]}}]));
    for _ in 0..6 {
        bench.later(Duration::from_millis(100));
    }
    assert!(bench.reply().ok);
    let sent = &bench.screen.sent;
    let released = sent
        .iter()
        .position(|input| matches!(input, Input::Release { .. }))
        .unwrap();
    assert!(
        matches!(
            sent[released - 2..released],
            [Input::Move { x: 501.0, .. }, Input::Move { x: 500.0, .. }]
        ),
        "{sent:?}"
    );
}

#[test]
fn a_mistake_in_the_look_file_is_reported() {
    let mut bench = Bench::new(FakeScreen::default());
    bench
        .screen
        .refuse(Refusal::refused("look.toml:3: that isn't a color."));
    let failure = bench.fails(json!([{"do": "reload-look"}]), "refused");
    assert!(
        failure.message.contains("look.toml:3"),
        "{}",
        failure.message
    );
}

#[test]
fn a_window_behind_others_in_its_stack_shows_its_tab() {
    let mut screen = FakeScreen::default();
    let back = screen.open(
        "explorer",
        "Home",
        (0.0, 50.0, 300.0, 300.0),
        Some(vec![folder("Sample", 0)]),
    );
    screen.open(
        "settings",
        "Settings",
        (400.0, 50.0, 300.0, 300.0),
        Some(vec![]),
    );
    screen.change_window(back, |w| w.visible = false);
    let mut bench = Bench::new(screen);
    // What is in it can't be clicked.
    bench.fails(json!([{"do": "click", "target": {"window": format!("#{back}"), "role": "folder", "name": "Sample"}}]), "covered");
    let reply = {
        bench.send(json!([{"do": "click", "target": {"window": format!("#{back}"), "id": "window.explorer.title"}}]));
        bench.reply()
    };
    let hidden = reply
        .failure
        .is_some_and(|failure| failure.message.contains("hidden"));
    assert!(!hidden);
}

#[test]
fn a_drag_whose_goal_disappears_drops_nothing() {
    let mut screen = FakeScreen::default();
    screen.open(
        "explorer",
        "Home",
        (0.0, 50.0, 300.0, 300.0),
        Some(vec![folder("Sample", 0), folder("Archive", 5)]),
    );
    let heard = app(&mut screen, |screen, window, event| {
        if matches!(event, Event::Enter { name, .. } if name == "Archive") {
            screen.edit(window, |root| drop(root.children.pop()));
        }
    });
    let mut bench = Bench::new(screen);
    bench.fails(
        json!([{"do": "drag", "from": {"role": "folder", "name": "Sample"}, "to": {"role": "folder", "name": "Archive"}}]),
        "not-found",
    );
    assert_eq!(bench.screen.sent.last(), Some(&Input::LetGo));
    assert!(
        !heard
            .borrow()
            .iter()
            .any(|e| matches!(e, Event::Drop { .. }))
    );
}

#[test]
fn typing_goes_to_the_control_that_was_named() {
    let mut screen = FakeScreen::default();
    let field = Node {
        actions: vec!["click".into(), "focus".into()],
        ..control("explorer.name", "text-input", "Name", 0.0, 0.0, 200.0, 24.0)
    };
    screen.open(
        "explorer",
        "Home",
        (0.0, 50.0, 300.0, 300.0),
        Some(vec![field, button("explorer.go", "Go", 0.0)]),
    );
    let window = screen.windows()[0].id;
    screen.edit(window, |root| root.children[1].bounds.y = 100.0);
    let heard = app(&mut screen, |screen, window, event| match event {
        Event::Click { id, .. } if id == "explorer.name" => {
            screen.edit(window, |root| root.children[0].focused = true);
        }
        Event::Text(text) => {
            let text = text.clone();
            screen.edit(window, |root| root.children[0].value = Some(text));
        }
        _ => {}
    });
    let mut bench = Bench::new(screen);
    let reply = bench.ok(json!([
        {"do": "type", "text": "Sketches", "target": {"id": "explorer.name"}},
        {"do": "check", "target": {"id": "explorer.name"}, "until": {"value": "Sketches", "focused": true}},
        {"do": "type", "text": "More"}
    ]));
    assert_eq!(
        reply.results[0].changed[0].value.as_deref(),
        Some("Sketches")
    );
    let clicks = |heard: &Heard| {
        heard
            .borrow()
            .iter()
            .filter(|e| matches!(e, Event::Click { .. }))
            .count()
    };
    assert_eq!(clicks(&heard), 1);
    // It has the keyboard already, so it isn't clicked again.
    bench.ok(json!([{"do": "type", "text": "Again", "target": {"id": "explorer.name"}}]));
    assert_eq!(clicks(&heard), 1);
    let failure = bench.fails(
        json!([{"do": "type", "text": "x", "target": {"id": "explorer.go"}}]),
        "refused",
    );
    assert!(
        failure.message.contains("doesn't take text"),
        "{}",
        failure.message
    );
    bench.fails(json!([{"do": "type", "text": "\u{0}"}]), "unsupported");
}

#[test]
fn typing_without_a_window_goes_nowhere() {
    let mut bench = Bench::new(FakeScreen::default());
    bench.fails(json!([{"do": "type", "text": "x"}]), "refused");
    // A key can still mean something to the desktop itself.
    bench.ok(json!([{"do": "press", "keys": "Super"}]));
    assert!(matches!(&bench.screen.sent[0], Input::Keys { chord } if chord.to_string() == "Super"));
}

#[test]
fn apps_without_a_tree_are_used_by_points() {
    let mut screen = FakeScreen::default();
    let id = screen.open("blender", "Untitled", (100.0, 100.0, 400.0, 300.0), None);
    let heard = app(&mut screen, |_, _, _| {});
    let mut bench = Bench::new(screen);
    let reply = bench.ok(json!([
        {"do": "wait", "target": {"window": "blender"}, "timeout-ms": 1000},
        {"do": "click", "target": {"at": [150, 150]}},
        {"do": "click", "target": {"window": "blender"}},
        {"do": "click", "target": {"at": [1400, 890]}}
    ]));
    assert_eq!(reply.results[1].node.as_ref().unwrap().role, "window");
    assert_eq!(
        heard
            .borrow()
            .iter()
            .filter(|e| matches!(e, Event::Click { .. }))
            .count(),
        2
    );
    bench.fails(json!([{"do": "tree", "window": "blender"}]), "unsupported");
    bench.fails(
        json!([{"do": "click", "target": {"at": [5000, 5]}}]),
        "not-found",
    );
    // What was seen in a picture counts only as long as the window still looks like that.
    let seen = reply.results[3].frame;
    let step = json!([{"do": "click", "target": {"at": [150, 150], "seen": seen}}]);
    bench.ok(step.clone());
    bench.screen.draw(id);
    bench.fails(step, "stale");
}

#[test]
fn a_quiet_screen() {
    let mut screen = FakeScreen::default();
    let id = screen.open("clock", "Clock", (0.0, 50.0, 100.0, 100.0), None);
    let mut bench = Bench::new(screen);
    bench.dispatch();
    bench.send(json!([{"do": "settle", "quiet-ms": 500, "timeout-ms": 2000}]));
    for _ in 0..3 {
        bench.later(Duration::from_millis(300));
        bench.screen.draw(id);
        bench.dispatch();
    }
    assert_eq!(bench.agent.reply(), None);
    bench.later(Duration::from_millis(500));
    assert!(bench.agent.reply().unwrap().ok);
    // It has been quiet for long enough already.
    bench.later(Duration::from_secs(1));
    bench.ok(json!([{"do": "settle", "quiet-ms": 500, "timeout-ms": 2000}]));
    // And one that never is.
    bench.screen.draw(id);
    bench.send(json!([{"do": "settle", "quiet-ms": 500, "timeout-ms": 2000}]));
    for _ in 0..5 {
        bench.later(Duration::from_millis(400));
        bench.screen.draw(id);
        bench.dispatch();
    }
    let failure = bench.reply().failure.unwrap();
    assert_eq!(failure.code, "timeout");
    assert!(failure.actual.unwrap().ends_with("frames in 2 s"));
}

#[test]
fn taking_over_stops_input_at_once_and_drops_what_was_queued() {
    let (_home, screen) = files();
    let mut bench = Bench::with_owner(screen, true);
    let mut owner = connect(&bench.folder, "o");
    // The agent waits, and has two more requests in line.
    bench.send(json!([
        {"do": "wait", "target": {"id": "explorer.never"}, "timeout-ms": 60000},
        {"do": "press", "keys": "Return"}
    ]));
    bench.send(json!([{"do": "press", "keys": "Return"}]));
    bench.send(json!([{"do": "windows"}]));
    owner.send(&json!({"version": 1, "id": 1, "steps": [{"do": "take-over"}]}));
    bench.dispatch();
    assert!(owner.reply().unwrap().ok);
    assert!(bench.screen.taken);
    // New input is refused, reading isn't.
    let mut second = connect(&bench.folder, "a");
    second.send(
        &json!({"version": 1, "id": 2, "steps": [{"do": "windows"}, {"do": "press", "keys": "A"}]}),
    );
    // The agent can't give itself the screen back.
    let mut third = connect(&bench.folder, "a");
    third.send(&json!({"version": 1, "id": 3, "steps": [{"do": "hand-back"}]}));
    // The owner has the screen, so their input works.
    owner.send(&json!({"version": 1, "id": 4, "steps": [{"do": "press", "keys": "Escape"}]}));
    bench.dispatch();
    let until_answered = |bench: &mut Bench, line: &mut Line| {
        for _ in 0..100 {
            if let Some(reply) = line.reply() {
                return reply;
            }
            let _ = poll(
                &mut [PollFd::from_borrowed_fd(
                    bench.server.as_fd(),
                    PollFlags::IN,
                )],
                None,
            );
            bench.dispatch();
        }
        panic!("no answer")
    };
    let reply = until_answered(&mut bench, &mut second);
    assert_eq!(
        (reply.results.len(), reply.failure.unwrap().code.as_str()),
        (1, "refused")
    );
    let reply = until_answered(&mut bench, &mut third);
    assert!(
        reply
            .failure
            .unwrap()
            .message
            .contains("Only they can hand it back")
    );
    assert!(until_answered(&mut bench, &mut owner).ok);
    owner.send(&json!({"version": 1, "id": 5, "steps": [{"do": "hand-back"}]}));
    bench.dispatch();
    assert!(until_answered(&mut bench, &mut owner).ok);
    assert!(!bench.screen.taken);
    // What was in line before stays dropped, even now that the screen is back.
    let window = bench.screen.windows()[0].id;
    bench.screen.edit(window, |root| {
        root.children.push(button("explorer.never", "x", 0.0))
    });
    bench.dispatch();
    assert_eq!(bench.reply().failure.unwrap().code, "refused");
    assert_eq!(bench.reply().failure.unwrap().code, "refused");
    assert!(bench.reply().ok);
    let keys: Vec<String> = bench
        .screen
        .sent
        .iter()
        .filter_map(|i| match i {
            Input::Keys { chord } => Some(chord.to_string()),
            _ => None,
        })
        .collect();
    assert_eq!(keys, ["Escape"]);
    // New input is fine again.
    bench.ok(json!([{"do": "press", "keys": "Return"}]));
}

#[test]
fn taking_over_in_the_middle_of_a_drag_lets_go() {
    let mut screen = FakeScreen::default();
    screen.open(
        "explorer",
        "Home",
        (0.0, 50.0, 300.0, 300.0),
        Some(vec![folder("Sample", 0), folder("Archive", 5)]),
    );
    screen.prompt = false;
    let heard = app(&mut screen, |_, _, _| {});
    let mut bench = Bench::with_owner(screen, true);
    bench.send(json!([{"do": "drag", "from": {"role": "folder", "name": "Sample"}, "to": {"role": "folder", "name": "Archive"}}]));
    bench.screen.react();
    bench.dispatch();
    assert!(
        bench
            .screen
            .sent
            .iter()
            .any(|i| matches!(i, Input::Press { .. }))
    );
    let mut owner = connect(&bench.folder, "o");
    owner.send(&json!({"version": 1, "id": 1, "steps": [{"do": "take-over"}]}));
    bench.dispatch();
    assert_eq!(bench.reply().failure.unwrap().code, "refused");
    assert_eq!(bench.screen.sent.last(), Some(&Input::LetGo));
    bench.screen.react();
    assert!(
        !heard
            .borrow()
            .iter()
            .any(|e| matches!(e, Event::Drop { .. }))
    );
}

#[test]
fn a_paused_screen_can_be_read_and_not_used() {
    let (_home, screen) = files();
    let mut bench = Bench::new(screen);
    bench.ok(json!([{"do": "pause"}, {"do": "tree"}, {"do": "capture"}]));
    assert!(bench.screen.paused);
    let failure = bench.fails(json!([{"do": "press", "keys": "Return"}]), "refused");
    assert!(failure.message.contains("paused"), "{}", failure.message);
    bench.ok(json!([{"do": "resume"}, {"do": "press", "keys": "Return"}]));
    assert!(!bench.screen.paused);
}

#[test]
fn only_one_connection_at_a_time_uses_the_pointer() {
    let mut screen = FakeScreen::default();
    screen.open(
        "explorer",
        "Home",
        (0.0, 50.0, 300.0, 300.0),
        Some(vec![
            button("explorer.a", "A", 0.0),
            button("explorer.b", "B", 150.0),
        ]),
    );
    screen.prompt = false;
    let heard = app(&mut screen, |_, _, _| {});
    let mut bench = Bench::new(screen);
    let mut other = connect(&bench.folder, "a");
    bench.agent.send(
        &json!({"version": 1, "id": 1, "steps": [{"do": "click", "target": {"id": "explorer.a"}}]}),
    );
    other.send(
        &json!({"version": 1, "id": 2, "steps": [{"do": "click", "target": {"id": "explorer.b"}}]}),
    );
    // Reading goes on beside it.
    let mut reader = connect(&bench.folder, "a");
    reader.send(&json!({"version": 1, "id": 3, "steps": [{"do": "windows"}]}));
    bench.dispatch();
    assert!(reader.reply().unwrap().ok);
    let (mut a, mut b) = (None, None);
    for _ in 0..20 {
        bench.screen.react();
        bench.dispatch();
        a = a.or_else(|| bench.agent.reply());
        b = b.or_else(|| other.reply());
    }
    assert!(a.unwrap().ok && b.unwrap().ok);
    let clicked: Vec<String> = heard
        .borrow()
        .iter()
        .filter_map(|e| match e {
            Event::Click { id, .. } => Some(id.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(clicked, ["explorer.a", "explorer.b"]);
}

#[test]
fn whoever_leaves_in_the_middle_leaves_nothing_pressed() {
    let mut screen = FakeScreen::default();
    screen.open(
        "explorer",
        "Home",
        (0.0, 50.0, 300.0, 300.0),
        Some(vec![folder("Sample", 0), folder("Archive", 5)]),
    );
    screen.prompt = false;
    app(&mut screen, |_, _, _| {});
    let mut bench = Bench::new(screen);
    let mut other = connect(&bench.folder, "a");
    other.send(&json!({"version": 1, "id": 1, "steps": [{"do": "drag", "from": {"role": "folder", "name": "Sample"}, "to": {"role": "folder", "name": "Archive"}}]}));
    bench.dispatch();
    bench.screen.react();
    bench.dispatch();
    assert!(
        bench
            .screen
            .sent
            .iter()
            .any(|i| matches!(i, Input::Press { .. }))
    );
    drop(other);
    bench.dispatch();
    assert_eq!(bench.screen.sent.last(), Some(&Input::LetGo));
    // The pointer is free for others.
    bench.screen.react();
    bench.send(json!([{"do": "press", "keys": "A"}]));
    bench.screen.react();
    bench.dispatch();
    assert!(bench.agent.reply().unwrap().ok);
}

#[test]
fn nonsense_gets_an_answer_and_harms_nobody() {
    let (_home, screen) = files();
    let mut bench = Bench::new(screen);
    for (request, code, says) in [
        (
            json!({"version": 2, "id": 3, "steps": []}),
            "unsupported",
            "speaks version 1",
        ),
        (
            json!({"id": 3, "steps": []}),
            "unsupported",
            "doesn't say which one",
        ),
        (
            json!({"version": 1, "id": 3}),
            "refused",
            "a list of \"steps\"",
        ),
        (
            json!({"version": 1, "id": 3, "steps": [], "stepz": []}),
            "refused",
            "Unknown key \"stepz\"",
        ),
        (
            json!({"version": 1, "id": 3, "steps": [{"do": "windows"}, {"do": "clik"}]}),
            "refused",
            "Did you mean \"click\"?",
        ),
    ] {
        bench.agent.send(&request);
        bench.dispatch();
        let reply = bench.agent.reply().unwrap();
        let failure = reply.failure.unwrap();
        assert_eq!((reply.id, failure.code.as_str()), (3, code), "{request}");
        assert!(failure.message.contains(says), "{}", failure.message);
        assert!(
            reply.results.is_empty(),
            "nothing runs if something in the request is wrong"
        );
    }
    // Whoever doesn't speak JSON has the wrong number.
    let mut other = connect(&bench.folder, "a");
    other
        .stream
        .write_all(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")
        .unwrap();
    bench.dispatch();
    assert!(!other.reply().unwrap().ok);
    assert!(other.is_closed());
    // A line without an end must not fill the memory.
    let mut endless = connect(&bench.folder, "a");
    let chunk = vec![b' '; 256 * 1024];
    let mut sent = 0;
    while sent < 64 * 1024 * 1024 {
        match endless.stream.write(&chunk) {
            Ok(n) => sent += n,
            Err(e) if e.kind() == ErrorKind::WouldBlock => bench.dispatch(),
            Err(_) => break,
        }
    }
    assert!(sent < 8 * 1024 * 1024, "took {sent} bytes");
    bench.ok(json!([{"do": "windows"}]));
}

#[test]
fn an_answer_is_sent_even_if_the_question_ends_the_line() {
    let (_home, screen) = files();
    let mut bench = Bench::new(screen);
    // As `echo … | nc -U` does: no newline, and nothing more to say.
    let mut other = connect(&bench.folder, "a");
    other
        .stream
        .write_all(br#"{"version":1,"id":9,"steps":[{"do":"windows"}]}"#)
        .unwrap();
    other.stream.shutdown(std::net::Shutdown::Write).unwrap();
    bench.dispatch();
    assert_eq!(other.reply().unwrap().id, 9);
    assert!(other.is_closed());
}

#[test]
fn many_requests_at_once_are_answered_in_order() {
    let (_home, screen) = files();
    let mut bench = Bench::new(screen);
    let mut lines = String::new();
    for id in 0..5000 {
        lines.push_str(&format!(
            "{}\n",
            json!({"version": 1, "id": id, "steps": [{"do": "windows"}]})
        ));
    }
    let mut rest = lines.as_bytes();
    let mut ids = Vec::new();
    while !rest.is_empty() || ids.len() < 5000 {
        match bench.agent.stream.write(rest) {
            Ok(n) => rest = &rest[n..],
            Err(e) => assert_eq!(e.kind(), ErrorKind::WouldBlock),
        }
        bench.dispatch();
        let before = ids.len();
        while let Some(reply) = bench.agent.reply() {
            ids.push(reply.id);
        }
        assert!(ids.len() > before, "it got stuck after {before} answers");
    }
    assert!(ids.is_sorted() && ids.len() == 5000);
}

#[test]
fn pictures_go_into_their_folder_and_nowhere_else() {
    let (_home, screen) = files();
    let mut bench = Bench::new(screen);
    let outside = bench.folder.path().join("outside.png");
    for out in [outside.to_str().unwrap(), "../outside.png", "a/b.png", ".."] {
        bench.fails(json!([{"do": "capture", "out": out}]), "refused");
    }
    assert!(!outside.exists());
    let reply = bench.ok(json!([
        {"do": "capture"},
        {"do": "capture", "window": "explorer"},
        {"do": "capture", "region": {"x": 0, "y": 0, "width": 50, "height": 40}},
        {"do": "capture", "window": "explorer", "region": {"x": 0, "y": 0, "width": 30, "height": 20}}
    ]));
    let sizes: Vec<(u32, u32)> = reply
        .results
        .iter()
        .map(|r| Picture::load(r.picture.as_ref().unwrap().as_ref()).unwrap())
        .map(|p| (p.width, p.height))
        .collect();
    assert_eq!(sizes, [(1440, 900), (320, 320), (50, 40), (30, 20)]);
    bench.fails(
        json!([{"do": "capture", "region": {"x": 9000, "y": 0, "width": 5, "height": 5}}]),
        "refused",
    );
}

#[test]
fn someone_who_never_stops_asking_doesnt_stop_the_screen() {
    let (_home, screen) = files();
    let mut bench = Bench::new(screen);
    let line = json!({"version": 1, "id": 1, "steps": [{"do": "windows"}]}).to_string() + "\n";
    let lines = line.repeat(400);
    let mut rest = lines.as_bytes();
    // As much as fits, all at once.
    while let Ok(n) = bench.agent.stream.write(rest) {
        rest = &rest[n..];
        if rest.is_empty() {
            break;
        }
    }
    bench.dispatch();
    let mut answered = 0;
    while bench.agent.reply().is_some() {
        answered += 1;
    }
    assert!((1..400).contains(&answered), "{answered}");
    // It comes back to the rest by itself, without anything new.
    while answered < 400 - rest.len().div_ceil(line.len()) {
        let limit = rustix::time::Timespec {
            tv_sec: 20,
            tv_nsec: 0,
        };
        let fd = PollFd::from_borrowed_fd(bench.server.as_fd(), PollFlags::IN);
        assert_eq!(
            poll(&mut [fd], Some(&limit)).unwrap(),
            1,
            "stuck after {answered}"
        );
        bench.dispatch();
        while bench.agent.reply().is_some() {
            answered += 1;
        }
    }
}

#[test]
fn displays_can_change_while_it_runs() {
    let mut bench = Bench::new(FakeScreen::default());
    bench.ok(json!([
        {"do": "set-displays", "displays": [{"name": "A", "width": 5120, "height": 2160, "scale": 2.0}, {"name": "B", "x": 2560}]},
        {"do": "reload-look"}
    ]));
    assert_eq!(bench.screen.displays().len(), 2);
    assert_eq!(bench.screen.look_loaded, 1);
    bench.fails(json!([{"do": "set-displays", "displays": []}]), "refused");
}

#[test]
fn a_program_is_started_and_its_window_waited_for() {
    fn open(screen: &mut FakeScreen, app: &str, pid: u32) {
        let id = screen.open(app, app, (0.0, 50.0, 100.0, 100.0), None);
        screen.change_window(id, |w| w.pid = Some(pid));
    }
    let mut screen = FakeScreen::default();
    screen.opens = Some(open);
    let mut bench = Bench::new(screen);
    let reply = bench.ok(json!([{"do": "run", "command": ["sleep", "1000"], "wait-ready": true}]));
    let outcome = &reply.results[0];
    assert_eq!(outcome.windows.as_ref().unwrap()[0].pid, outcome.pid);
    assert_eq!(outcome.changed[0].name, "sleep");
    let pid = rustix::process::Pid::from_raw(outcome.pid.unwrap().cast_signed()).unwrap();
    // It crashes while something is expected of it.
    bench.send(json!([{"do": "wait", "target": {"window": "sleep", "id": "sleep.done"}, "timeout-ms": 60000}]));
    rustix::process::kill_process(pid, rustix::process::Signal::SEGV).unwrap();
    let failure = bench.reply().failure.unwrap();
    assert_eq!(failure.code, "crashed");
    assert!(failure.message.contains("signal 11"), "{}", failure.message);
    // Something that went with the crash isn't gone the way it should be.
    bench.fails(
        json!([{"do": "wait", "target": {"window": "sleep"}, "until": {"gone": true}, "timeout-ms": 60000}]),
        "crashed",
    );
    // And before it has a window at all.
    bench.screen.opens = None;
    let failure = bench.fails(
        json!([{"do": "run", "command": ["sh", "-c", "echo no display >&2; exit 1"], "wait-ready": true}]),
        "crashed",
    );
    assert!(
        failure.message.contains("no display"),
        "{}",
        failure.message
    );
    let failure = bench.fails(
        json!([{"do": "run", "command": ["no-such-program"]}]),
        "not-found",
    );
    assert!(
        failure.message.contains("There is no program"),
        "{}",
        failure.message
    );
    // One that stays and never opens a window.
    bench.send(json!([{"do": "run", "command": ["sleep", "1000"], "wait-ready": true}]));
    bench.later(FIRST_WINDOW);
    assert_eq!(bench.reply().failure.unwrap().code, "timeout");
}

#[test]
fn what_programs_cost() {
    let mut screen = FakeScreen::default();
    let id = screen.open("clock", "Clock", (0.0, 50.0, 10.0, 10.0), None);
    screen.change_window(id, |w| w.pid = Some(1));
    let mut bench = Bench::new(screen);
    bench.send(json!([{"do": "stats", "for-ms": 10000}]));
    assert_eq!(
        bench.server.deadline(),
        Some(bench.now + Duration::from_secs(10))
    );
    for _ in 0..3 {
        bench.screen.draw(id);
        bench.dispatch();
    }
    bench.later(Duration::from_secs(10));
    let stats = bench.reply().results.remove(0).stats.unwrap();
    assert_eq!(
        (stats.seconds, stats.frames, stats.damaged_pixels),
        (10.0, 3, 300)
    );
    // The process of someone else can't be measured, so it is left out and not made up.
    assert_eq!(stats.programs.len(), 1);
    assert_eq!(stats.programs[0].pid, std::process::id());
}

#[test]
fn every_input_is_written_down() {
    let (_home, screen) = files();
    let mut bench = Bench::new(screen);
    bench.ok(json!([{"do": "click", "target": {"role": "folder", "name": "Sample"}}]));
    let journal = fs::read_to_string(bench.folder.path().join("logs/input.jsonl")).unwrap();
    let kinds: Vec<String> = journal
        .lines()
        .map(|line| {
            serde_json::from_str::<Value>(line).unwrap()["input"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    assert_eq!(kinds, ["move", "press", "release"]);
}

#[test]
fn quitting_is_answered_first() {
    let mut bench = Bench::new(FakeScreen::default());
    bench.fails(json!([{"do": "quit"}, {"do": "windows"}]), "refused");
    assert!(!bench.server.wants_to_quit());
    bench.send(json!([{"do": "quit"}]));
    assert!(bench.server.wants_to_quit());
    assert!(bench.agent.reply().unwrap().ok);
}

#[test]
fn the_types_of_the_protocol_are_what_is_sent() {
    let request = Request {
        version: VERSION,
        id: 7,
        steps: vec![
            Action::Click {
                target: Target {
                    role: Some("folder".into()),
                    name: Some("Sample".into()),
                    ..Target::default()
                },
                button: Button::Right,
                count: None,
                held: vec![],
            },
            Action::Wait {
                target: Target {
                    id: Some("explorer.keep-after-restart".into()),
                    ..Target::default()
                },
                until: Until::default(),
                timeout_ms: 1000,
            },
            Action::SetDisplays {
                displays: vec![Display::default()],
            },
        ],
    };
    let (_home, screen) = files();
    let mut bench = Bench::new(screen);
    bench.agent.send(&serde_json::to_value(&request).unwrap());
    bench.dispatch();
    let reply = bench.reply();
    assert!(reply.ok, "{:?}", reply.failure);
}
