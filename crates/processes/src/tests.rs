use super::*;
use crate::fake::Made;
use std::process::{Child, Command, Stdio};

fn laptop() -> (tempfile::TempDir, Reader) {
    let proc = tempfile::tempdir().unwrap();
    fake::laptop(proc.path()).unwrap();
    let reader = Reader::new(proc.path());
    (proc, reader)
}

#[test]
fn a_look_has_every_process_and_the_whole_computer() {
    let (proc, mut reader) = laptop();
    // The kernel's own threads aren't among them.
    for (pid, parent) in [(2, 0), (31, 2)] {
        let made = Made {
            pid,
            parent,
            name: "kworker/0:1",
            kernel: true,
            ..Made::default()
        };
        fake::process(proc.path(), &made).unwrap();
    }
    let look = reader.look();
    assert_eq!(look.processes.len(), fake::usual().len());
    let session = look.get(2390).unwrap();
    assert_eq!(
        (&*session.name, session.parent),
        ("doma-session-manager", 1)
    );
    assert_eq!(session.memory, 9 << 20);
    let computer = &look.computer;
    assert_eq!((computer.memory, computer.free), (7700 << 20, 4800 << 20));
    assert_eq!(
        (computer.files_at_hand, computer.open_files),
        (2100 << 20, 8411)
    );
    assert_eq!(computer.cores.len(), 4);
    assert_eq!(reader.look().processes.len(), look.processes.len());
}

#[test]
fn two_looks_say_who_uses_the_processors() {
    let (proc, mut reader) = laptop();
    let before = reader.look();
    let page = fake::usual()
        .into_iter()
        .find(|made| made.pid == 4311)
        .unwrap();
    fake::process(
        proc.path(),
        &Made {
            used: page.used + 100,
            ..page
        },
    )
    .unwrap();
    fake::computer(
        proc.path(),
        [40_100, 40_000, 40_050, 40_000],
        1_000_100,
        4_800,
        12.5,
    )
    .unwrap();
    let mut now = reader.look();
    now.at = before.at + std::time::Duration::from_secs(1);
    let shares = shares(&before, &now);
    // One of four processors for the whole second.
    assert!((shares[&4311] - 0.25).abs() < 1e-6, "{shares:?}");
    assert_eq!(shares[&4123], 0.0);
    assert_eq!(cpu_usage(&before, &now)[&4311], 1.0);
    assert!(cpu_usage(&now, &now).is_empty());
    let cores: Vec<f32> = now
        .computer
        .cores
        .iter()
        .zip(&before.computer.cores)
        .map(|(now, before)| now.since(before).0)
        .collect();
    assert_eq!(cores, [1.0, 0.0, 0.5, 0.0]);
    assert_eq!(now.computer.waits.processor, 12.5);
}

#[test]
fn what_a_process_has_started_comes_before_it() {
    let (_proc, mut reader) = laptop();
    let look = reader.look();
    let pids: Vec<i32> = look.below(5540).iter().map(|process| process.pid).collect();
    assert_eq!(pids, [6460, 6402, 5540]);
    assert!(look.below(99).is_empty());
}

#[test]
fn a_name_can_have_brackets_in_it() {
    let stat =
        Stat::parse("7 (a) R 1 (x)) S 3 7 7 0 -1 0 0 0 0 0 5 6 0 0 20 0 2 0 99 0 12 0").unwrap();
    assert_eq!(
        (stat.name.as_str(), stat.state, stat.parent),
        ("a) R 1 (x)", 'S', 3)
    );
    assert_eq!(
        (stat.used, stat.threads, stat.start, stat.pages),
        (11, 2, 99, 12)
    );
    assert!(Stat::parse("7 (a").is_none() && Stat::parse("").is_none());
}

#[test]
fn details_of_one_process() {
    let (proc, _) = laptop();
    let sound = Made {
        pid: 77,
        name: "player",
        on_time: true,
        waits: 5,
        ..Made::default()
    };
    fake::process(proc.path(), &sound).unwrap();
    assert!(plays_sound(proc.path(), 77) && !plays_sound(proc.path(), 4311));
    let thread = &threads(proc.path(), 77)[0];
    assert_eq!((thread.waits, thread.used), (5, 100_000_000));
    assert_eq!(
        files(proc.path(), 77).unwrap(),
        ["/home/ada/Documents/garden.ods"]
    );
    assert_eq!(files(proc.path(), 78), None);
    assert!(
        group(proc.path(), 4311)
            .unwrap()
            .ends_with("app-doma-firefox-4123.scope")
    );
}

/// A process of this test. It ends when the test does, because its input closes.
fn waiting(script: &str) -> (Child, i32, u64) {
    let mut command = Command::new("/bin/sh");
    let mut child = command
        .args(["-c", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    // It says when it is ready.
    let mut line = String::new();
    let out = child.stdout.as_mut().unwrap();
    std::io::BufRead::read_line(&mut std::io::BufReader::new(out), &mut line).unwrap();
    let pid = child.id() as i32;
    let start = Reader::default().process(pid).unwrap().start;
    (child, pid, start)
}

#[test]
fn a_program_ends_when_it_is_asked_to_and_is_ended_otherwise() {
    let (mut child, pid, start) = waiting("echo ready; read line");
    // The number has been given to another process since.
    assert_eq!(end(pid, start + 1, Asked::No).unwrap(), Ended::Before);
    assert!(child.try_wait().unwrap().is_none());
    assert_eq!(end(pid, start, Asked::First).unwrap(), Ended::ByItself);
    child.wait().unwrap();
    assert_eq!(end(pid, start, Asked::First).unwrap(), Ended::Before);

    let (mut child, pid, start) = waiting("trap '' TERM; echo ready; read line");
    assert_eq!(end(pid, start, Asked::No).unwrap(), Ended::Killed);
    child.wait().unwrap();
    assert!(end(1, 0, Asked::No).is_err(), "never the first process");
}

#[test]
fn a_held_program_goes_on() {
    let (mut child, pid, start) = waiting("echo ready; read line");
    let held = Held::new(pid, start).unwrap().unwrap();
    assert!(held.hold(true).unwrap());
    let mut reader = Reader::default();
    while !reader.process(pid).unwrap().is_held() {
        std::thread::yield_now();
    }
    assert_eq!(held.end(Asked::First).unwrap(), Ended::ByItself);
    child.wait().unwrap();
}

#[test]
fn groups_say_what_somebody_has_opened_and_no_names() {
    const MANAGER: &str = "/user.slice/user-1000.slice/user@1000.service";
    let (proc, mut reader) = laptop();
    let app = |unit: &str| format!("{MANAGER}/app.slice/{unit}").leak() as &'static str;
    let manager = |unit: &str| format!("{MANAGER}/{unit}").leak() as &'static str;
    let others = "/user.slice/user-1001.slice/user@1001.service/app.slice/app-doma-gimp-7.scope";
    let made = [
        // Parts of the desktop, one that nobody knows yet, and a reader of pictures that an app has started.
        ("doma-search", fake::SESSION, 0, false),
        ("doma-watcher", fake::SESSION, 0, false),
        ("doma-explorer", fake::SESSION, 0, false),
        ("doma-brand-new", fake::SESSION, 0, false),
        ("Xwayland", fake::SESSION, 0, false),
        ("doma-picture-reader", fake::SESSION, 1000, false),
        // What systemd starts.
        ("systemd", manager("init.scope"), 100, false),
        (
            "dbus-broker",
            manager("session.slice/dbus-broker.service"),
            200,
            false,
        ),
        (
            "doma-portal",
            manager("session.slice/doma-portal.service"),
            200,
            false,
        ),
        (
            "syncthing",
            app("app-graphical.slice/syncthing.service"),
            200,
            false,
        ),
        ("another-new-one", app("new.service/new.scope"), 200, false),
        ("somebody-else", others, 300, false),
        ("no-group", "", 300, false),
        // Doma's own apps, others, and what runs in Terminal.
        ("doma-notepad", fake::SESSION, 200, true),
        ("doma-tasks", fake::SESSION, 200, true),
        ("just-started", fake::SESSION, 300, true),
        ("unknown-app", app("app-doma-unknown-77.scope"), 300, true),
        (
            "gimp",
            app("app-flatpak-org.gimp.GIMP-9.scope/inner.service"),
            300,
            true,
        ),
        ("dbus-daemon", app("doma-tab-12.scope"), 400, true),
    ];
    for (at, (name, group, rank, _)) in made.into_iter().enumerate() {
        let one = Made {
            pid: 8000 + at as i32,
            // It is cut there, and the file has the whole name.
            name: &name[..name.len().min(15)],
            program: format!("/nix/store/x/bin/{name}").leak(),
            group,
            rank,
            ..Made::default()
        };
        fake::process(proc.path(), &one).unwrap();
    }
    let look = reader.look();
    let desktop = look.desktop();
    for (at, (name, .., is_opened)) in made.into_iter().enumerate() {
        let process = look.get(8000 + at as i32).unwrap();
        assert_eq!(&*process.name, name);
        assert_eq!(desktop.has_opened(process), is_opened, "{name}");
    }
}
