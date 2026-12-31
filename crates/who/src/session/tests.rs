use super::*;
use crate::fake::{Made, SESSION, SHELL, proc, terminal};
use crate::{Fellow, MARK, Sight};
use std::fs;
use std::os::unix::fs::symlink;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;

const SYSTEMD: i32 = 1200;
const WINDOW: i32 = 4711;

/// A computer with Doma on it, and a window that somebody has started.
struct Computer {
    folder: tempfile::TempDir,
    all: Vec<Made<'static>>,
}

impl Computer {
    fn new() -> Computer {
        let folder = tempfile::tempdir().unwrap();
        let mut all = terminal(SHELL);
        let computer = |name| Computer::file(folder.path(), name);
        let manager = computer("bin/doma-session-manager");
        all.iter_mut().find(|one| one.pid == SESSION).unwrap().file = manager;
        all.push(Made {
            pid: SYSTEMD,
            file: "/nix/store/s/lib/systemd/systemd",
            unit: "user-1000.slice/user@1000.service/init.scope",
            ..Made::default()
        });
        Computer { folder, all }
    }

    fn file(folder: &Path, name: &str) -> &'static str {
        let file = folder.join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "").unwrap();
        file.to_str().unwrap().to_owned().leak()
    }

    fn with(mut self, pid: i32, parent: i32, name: &str) -> Computer {
        let file = Computer::file(self.folder.path(), name);
        self.all.push(Made {
            pid,
            parent,
            file,
            unit: "session.slice/a.scope",
            ..Made::default()
        });
        self
    }

    fn change(mut self, pid: i32, change: impl FnOnce(&mut Made<'static>)) -> Computer {
        change(self.all.iter_mut().find(|one| one.pid == pid).unwrap());
        self
    }

    fn chain(&self, pid: i32) -> Chain {
        let own = vec![self.folder.path().join("bin")];
        let reader = Reader::new(proc(self.folder.path(), &self.all), own);
        reader.of_pid(pid).unwrap()
    }

    fn stays(&self) -> bool {
        self.chain(WINDOW).stays_in_the_session()
    }
}

/// A window that the session has started, or one of its services, or one of those.
#[test]
fn a_window_of_the_session_opens_nowhere_else() {
    let of_the_session = || Computer::new().with(WINDOW, SESSION, "bin/doma-settings");
    assert!(of_the_session().stays());
    // Somebody can take its limits, but not whoever has started it.
    assert!(of_the_session().change(WINDOW, |it| it.limit = 0).stays());
    // Of a Doma that isn't installed.
    assert!(
        Computer::new()
            .with(WINDOW, SESSION, "other/doma-settings")
            .stays()
    );
    assert!(
        Computer::new()
            .with(WINDOW, SESSION, "bin/doma-terminal")
            .stays()
    );
    let of_systemd = || Computer::new().with(WINDOW, SYSTEMD, "bin/doma-confirm");
    // In any group of the kernel, because a program can move it there and back.
    assert!(of_systemd().stays());
    let away = |it: &mut Made<'static>| it.unit = "session-3.scope";
    assert!(of_systemd().change(SYSTEMD, away).stays());
    // The window for files that Notepad has started.
    let of_notepad = Computer::new()
        .with(4000, SESSION, "bin/doma-notepad")
        .with(WINDOW, 4000, "bin/doma-portal");
    assert!(of_notepad.stays());
}

/// Tests, virtual screens and a window that somebody tries on another desktop go on. Nobody takes a click in one for a click of the owner.
#[test]
fn every_other_window_opens_anywhere() {
    let free = [
        // Typed in Terminal, or started by a program.
        Computer::new().with(WINDOW, SHELL, "bin/doma-settings"),
        // On a virtual screen, whose session manager came with a command, and which stays after that.
        Computer::new()
            .with(4000, SHELL, "bin/doma-session-manager")
            .with(WINDOW, 4000, "bin/doma-settings"),
        Computer::new()
            .with(4000, SYSTEMD, "bin/doma-session-manager")
            .with(WINDOW, 4000, "bin/doma-settings"),
        Computer::new()
            .with(4000, 1, "bin/doma-session-manager")
            .with(WINDOW, 4000, "bin/doma-settings"),
        // The bus of that screen.
        Computer::new().with(4000, SYSTEMD, "bus/dbus-daemon").with(
            WINDOW,
            4000,
            "bin/doma-confirm",
        ),
        // The guard makes sure of the desktop itself.
        Computer::new()
            .with(4000, 1, "bin/doma-guard-service")
            .with(WINDOW, 4000, "bin/doma-question"),
        // Not installed.
        Computer::new().with(WINDOW, SYSTEMD, "target/doma-settings"),
    ];
    for (number, computer) in free.iter().enumerate() {
        let chain = computer.chain(WINDOW);
        assert!(!chain.stays_in_the_session(), "{number}: {}", chain.line());
        assert_eq!(chain.part_of_doma(), None, "{number}");
        assert_eq!(chain.service_of_doma(), None, "{number}");
    }
}

#[test]
fn only_the_session_manager_of_the_sign_in_makes_the_desktop() {
    let computer = Computer::new()
        .with(4000, SHELL, "bin/doma-session-manager")
        .with(4001, SESSION, "bin/doma-session-manager")
        .with(4002, SYSTEMD, "bin/doma-session-manager")
        .with(4003, SESSION, "bin/doma-explorer");
    assert!(computer.chain(SESSION).is_the_session());
    for other in [4000, 4001, 4002, 4003, SHELL, SYSTEMD] {
        assert!(!computer.chain(other).is_the_session(), "{other}");
    }
}

/// Whoever is a part of an installed Doma goes on judging others, whatever they do to it.
#[test]
fn a_part_of_doma_never_believes_everybody() {
    let judges = |computer: Computer| computer.chain(WINDOW).is_installed();
    let part = || Computer::new().with(WINDOW, SESSION, "bin/doma-compositor");
    let service = || Computer::new().with(WINDOW, SYSTEMD, "bin/doma-profile-service");
    assert!(judges(part()) && judges(service()));
    assert!(judges(part().change(WINDOW, |it| it.limit = MARK)));
    assert!(judges(part().change(WINDOW, |it| it.limit = 0)));
    assert!(judges(service().change(WINDOW, |it| it.limit = OUTSIDE)));
    assert!(judges(
        service().change(WINDOW, |it| it.unit = "session.slice/x.scope")
    ));
    assert!(judges(
        service().change(WINDOW, |it| it.environment = &["XDG_RUNTIME_DIR=/tmp/x"])
    ));
    // Of a Doma that isn't installed: there is nothing to compare with.
    assert!(!judges(Computer::new().with(
        WINDOW,
        SESSION,
        "other/doma-compositor"
    )));
    assert!(!judges(
        Computer::new()
            .with(4000, SHELL, "bin/doma-session-manager")
            .with(WINDOW, 4000, "bin/doma-compositor")
    ));
}

#[test]
fn what_cant_be_read_is_noticed() {
    let folder = tempfile::tempdir().unwrap();
    let there = |name: &str| read::text(&folder.path().join(name)).is_ok();
    read::has_missed();
    assert!(
        !there("nothing") && !read::has_missed(),
        "that is an answer"
    );
    // As with too many open files: it may be there, and nobody can tell.
    symlink("loop", folder.path().join("loop")).unwrap();
    assert!(!there("loop") && read::has_missed());
    assert!(!read::has_missed(), "only once");
}

#[test]
fn the_kernel_names_who_has_made_a_socket() {
    let folder = tempfile::tempdir().unwrap();
    let door = folder.path().join("door");
    let _listener = UnixListener::bind(&door).unwrap();
    let connection = UnixStream::connect(&door).unwrap();
    let maker = other_end(connection.as_fd()).unwrap();
    let chain = Reader::default().of_pidfd(maker.as_fd()).unwrap();
    assert_eq!(
        chain.first().pid,
        i32::try_from(std::process::id()).unwrap()
    );
    // This test isn't installed, so it may open windows here, and knows nobody.
    assert!(is_own_desktop([connection.as_fd()]));
    assert_eq!(crate::fellow(1, None), Fellow::Unknown);
}

/// The program that has started it ends, and systemd gets it. It is the same process.
#[test]
fn who_has_started_outside_of_the_session_never_becomes_a_service() {
    const OTHER: i32 = 4000;
    let prompt = |parent, limit| {
        Computer::new()
            .with(OTHER, SYSTEMD, "tmp/other")
            .with(WINDOW, parent, "bin/doma-confirm")
            .change(WINDOW, |it| {
                it.unit = "session.slice/doma-confirm.service";
                it.limit = limit;
            })
    };
    let usual = Made::default().limit;
    assert!(!prompt(OTHER, usual).stays(), "it may open anywhere");
    // Before it did, it has taken this away from itself.
    let after = prompt(SYSTEMD, OUTSIDE).chain(WINDOW);
    assert_eq!(after.service_of_doma(), None);
    assert_eq!(after.is_no_service_any_more(), Some("doma-confirm.service"));
    // One that systemd has started has all of it.
    let real = prompt(SYSTEMD, usual).chain(WINDOW);
    assert_eq!(real.service_of_doma(), Some("doma-confirm"));
    assert_eq!(real.is_no_service_any_more(), None);
}

#[test]
fn a_portal_that_has_started_outside_of_the_session_never_becomes_the_real_one() {
    const PORTAL: i32 = 4000;
    let portal = |limit| {
        let unit = "session.slice/doma-portal.service";
        Computer::new()
            .with(PORTAL, SYSTEMD, "bin/doma-portal")
            .change(PORTAL, |it| {
                (it.unit, it.limit) = (unit, limit);
                it.words = &["doma-portal"];
            })
            .with(WINDOW, PORTAL, "bin/doma-portal")
            .change(WINDOW, |it| {
                it.words = &["doma-portal", "dialog"];
                (it.unit, it.limit) = (unit, limit);
            })
    };
    let real = portal(Made::default().limit);
    assert_eq!(real.chain(PORTAL).service_of_doma(), Some("doma-portal"));
    assert_eq!(real.chain(PORTAL).sight(), Sight::Proven);
    assert_eq!(real.chain(WINDOW).sight(), Sight::Proven);
    let other = portal(OUTSIDE);
    assert_eq!(other.chain(PORTAL).service_of_doma(), None);
    assert_eq!(other.chain(PORTAL).sight(), Sight::Nothing);
    assert_eq!(other.chain(WINDOW).sight(), Sight::Nothing);
}

/// This test is outside of every session, so it does to itself what a real program of Doma does there.
#[test]
fn a_program_outside_of_the_session_marks_itself_for_good() {
    let limit = || getrlimit(Resource::Msgqueue);
    settle();
    let marked = limit();
    assert_eq!(marked.maximum, Some(OUTSIDE));
    assert_eq!(Reader::default().mark(Path::new("/proc/self")), OUTSIDE);
    let back = Rlimit {
        current: Some(crate::UNMARKED),
        maximum: Some(crate::UNMARKED),
    };
    assert!(setrlimit(Resource::Msgqueue, back).is_err());
    assert!(stays_outside() && limit() == marked, "once is enough");
}

/// Whoever starts a service can put something between it and the kernel, and then what it does to itself never happens.
#[test]
fn a_service_with_somebody_in_between_isnt_believed() {
    let service = Computer::new()
        .with(WINDOW, SYSTEMD, "bin/doma-confirm")
        .change(WINDOW, |it| it.unit = "session.slice/doma-confirm.service");
    let proc = service.chain(WINDOW);
    assert_eq!(proc.service_of_doma(), Some("doma-confirm"));
    let own = vec![service.folder.path().join("bin")];
    let reader = Reader::new(service.folder.path().join("proc"), own);
    let status = service.folder.path().join(format!("proc/{WINDOW}/status"));
    let usual = fs::read_to_string(&status).unwrap();
    for (line, believed) in [
        ("Seccomp:\t0\nTracerPid:\t0\n", true),
        ("Seccomp:\t2\n", false),
        ("TracerPid:\t4711\n", false),
    ] {
        fs::write(&status, format!("{usual}{line}")).unwrap();
        let chain = reader.of_pid(WINDOW).unwrap();
        assert_eq!(chain.service_of_doma().is_some(), believed, "{line}");
    }
}

/// `doma-portal dialog` belongs to whoever has started it, and the portal gives it no desktop that isn't the one of its session.
#[test]
fn a_dialog_of_the_portal_is_where_the_portal_is() {
    const PORTAL: i32 = 4000;
    let dialog = |parent, computer: Computer| {
        computer
            .with(PORTAL, parent, "bin/doma-portal")
            .change(PORTAL, |it| it.unit = "session.slice/doma-portal.service")
            .with(WINDOW, PORTAL, "bin/doma-portal")
            .change(WINDOW, |it| {
                it.words = &["doma-portal", "dialog"];
                it.unit = "session.slice/doma-portal.service";
            })
    };
    assert!(dialog(SYSTEMD, Computer::new()).stays());
    // The message bus of a virtual screen has started that one, and Terminal, an agent or nobody any more has started the screen.
    const BUS: i32 = 3900;
    for above in [SHELL, SYSTEMD, 1] {
        let screen = Computer::new().with(BUS, above, "bus/dbus-daemon");
        assert!(!dialog(BUS, screen).stays(), "{above}");
    }
}
