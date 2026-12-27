//! The life of a named screen: made from a fixture, kept apart from the owner's session, and gone without a trace.
//! With real processes, a real message bus and a real sandbox. Only the compositor is a stand-in.

mod common;

use common::{Place, compositor, fixture, write_program};
use doma_screens::protocol::{Action, Target, Until};
use doma_screens::{Create, Error, SandboxMode, parse_size};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

fn wait(id: &str, value: &str) -> Action {
    Action::Wait {
        target: Target {
            id: Some(id.into()),
            ..Target::default()
        },
        until: Until {
            value: Some(value.into()),
            ..Until::default()
        },
        timeout_ms: 10_000,
    }
}

fn run(command: &[&str], wait_ready: bool) -> Action {
    Action::Run {
        command: command.iter().map(|w| (*w).to_owned()).collect(),
        wait_ready,
    }
}

/// Runs a shell command on the screen and returns what it wrote to a file in the home folder.
fn ask(screen: &doma_screens::LiveScreen, command: &str) -> String {
    let home = &screen.info.home;
    let answer = home.join("answer");
    let _ = fs::remove_file(&answer);
    let command = format!("({command}) > $HOME/.answer 2>&1; mv $HOME/.answer $HOME/answer");
    let mut client = screen.client().unwrap();
    client.step(run(&["sh", "-c", &command], false)).unwrap();
    common::wait_for_file(&answer)
}

#[test]
fn a_screen_from_its_fixture_to_its_end() {
    let place = Place::new();
    let mut create = place.create("files-test", "temporary-home");
    create.build = Some("3f2a".into());
    let screen = place.screens.create(&create).unwrap();
    let info = &screen.info;
    assert!(info.running);
    assert_eq!((info.size, info.scale), ((1440, 900), 1.0));
    assert!(info.home.join("Sample/Projects").is_dir());
    assert_eq!(place.screens.list().unwrap(), std::slice::from_ref(info));
    assert_eq!(place.screens.open("files-test").unwrap(), screen);
    // Nobody else on this computer can look in.
    for folder in [info.home.parent().unwrap(), info.socket.parent().unwrap()] {
        assert_eq!(
            fs::metadata(folder).unwrap().permissions().mode() & 0o077,
            0
        );
    }

    let mut client = screen.client().unwrap();
    client.step(run(&["explorer"], true)).unwrap();
    let keep = |button| Action::Click {
        target: match button {
            doma_screens::protocol::Button::Right => Target {
                role: Some("folder".into()),
                name: Some("Sample".into()),
                ..Target::default()
            },
            _ => Target {
                id: Some("explorer.keep-after-restart".into()),
                ..Target::default()
            },
        },
        button,
        count: None,
        held: vec![],
    };
    use doma_screens::protocol::Button::{Left, Right};
    let reply = client
        .run(vec![
            keep(Right),
            keep(Left),
            wait("explorer.persistence", "persistent"),
        ])
        .unwrap();
    assert!(reply.ok, "{:?}", reply.failure);

    // `doma screen diff files-test --profile`: exactly one rule.
    let changes = screen.profile_changes().unwrap();
    assert_eq!(changes.differences.len(), 1);
    assert_eq!(changes.differences[0].key, "keep.folders");
    assert!(
        changes.diff.contains("+  \"~/Sample\","),
        "{}",
        changes.diff
    );

    // `doma screen capture … --out result.png` writes where the caller wants it.
    let out = place.folder.path().join("result.png");
    let outcome = client
        .step(Action::Capture {
            window: Some("explorer".into()),
            region: None,
            out: Some(out.to_str().unwrap().into()),
        })
        .unwrap();
    assert_eq!(outcome.picture.as_deref(), out.to_str());
    assert!(doma_screens::Picture::load(&out).is_ok());

    let pid = info.pid;
    place.screens.destroy("files-test").unwrap();
    assert!(!screen.is_running());
    assert!(!Path::new(&format!("/proc/{pid}")).exists());
    place.is_empty();
    let error = place.screens.destroy("files-test").unwrap_err().to_string();
    assert!(error.contains("There is no screen files-test."), "{error}");
}

#[test]
fn nothing_of_the_owners_session_is_in_reach() {
    let place = Place::new();
    let secret = place.folder.path().join("secret");
    fs::write(&secret, "the owner's").unwrap();
    let screen = place
        .screens
        .create(&place.create("apart", "temporary-home"))
        .unwrap();
    let home = screen.info.home.to_str().unwrap().to_owned();
    assert!(screen.info.sandbox, "{:?}", screen.info.no_sandbox_because);

    let environment = ask(&screen, "env");
    let value = |name: &str| {
        environment
            .lines()
            .find_map(|line| line.strip_prefix(&format!("{name}=")))
            .map(str::to_owned)
    };
    assert_eq!(value("HOME").as_deref(), Some(home.as_str()));
    assert_eq!(value("DOMA_SCREEN").as_deref(), Some("apart"));
    assert_eq!(
        value("DOMA_CLOCK").as_deref(),
        Some("2026-12-24T14:05:00+01:00")
    );
    assert_eq!(value("TZ").as_deref(), Some("UTC"));
    for ours in [
        "XDG_RUNTIME_DIR",
        "XDG_CONFIG_HOME",
        "XDG_STATE_HOME",
        "XDG_DATA_HOME",
        "XDG_CACHE_HOME",
        "TMPDIR",
    ] {
        let folder = value(ours).unwrap();
        assert!(
            Path::new(&folder).starts_with(place.folder.path()),
            "{ours}={folder}"
        );
        assert_ne!(Some(folder), std::env::var(ours).ok());
    }
    for theirs in [
        "DISPLAY",
        "SSH_AUTH_SOCK",
        "SSH_AGENT_PID",
        "XAUTHORITY",
        "CARGO_TARGET_DIR",
        "OLO_SESSION",
    ] {
        assert_eq!(value(theirs), None, "{theirs}");
    }
    assert_eq!(value("WAYLAND_DISPLAY").as_deref(), Some("wayland-doma-0"));

    // A bus of its own: this process sees it, and only the bus itself is on it.
    let bus = value("DBUS_SESSION_BUS_ADDRESS").unwrap();
    assert!(bus.contains(&screen.info.bus), "{bus}");
    assert_ne!(Some(bus), std::env::var("DBUS_SESSION_BUS_ADDRESS").ok());
    let names = ask(
        &screen,
        "dbus-send --session --print-reply --dest=org.freedesktop.DBus / org.freedesktop.DBus.ListActivatableNames",
    );
    assert_eq!(names.matches("string \"").count(), 1, "{names}");
    assert!(names.contains("org.freedesktop.DBus"), "{names}");

    // Files, processes and the network of this computer.
    let real_home = std::env::var("HOME").unwrap();
    for unreachable in [
        format!("cat {}", secret.display()),
        // The build can be in the home folder, and then the way to it is there. Nothing else is.
        format!("find {real_home} ! -type d 2> /dev/null | grep -v /target/"),
        format!(
            "cat {}/screen.json",
            screen.info.socket.ancestors().nth(3).unwrap().display()
        ),
        "ls /run/user".into(),
        "ls /dev/input".into(),
        "ls /dev/dri".into(),
        format!("ls /proc/{}", std::process::id()),
        "touch /usr/x".into(),
        "cat /etc/shadow /etc/machine-id.real".into(),
    ] {
        let answer = ask(&screen, &format!("{unreachable} && echo REACHED"));
        assert!(!answer.contains("REACHED"), "{unreachable}: {answer}");
    }
    assert_eq!(ask(&screen, "id -un"), "doma\n");
    assert_eq!(ask(&screen, "uname -n"), "desktop\n");
    let interfaces = ask(&screen, "grep -c : /proc/net/dev");
    assert_eq!(interfaces.trim(), "1", "only the loopback interface");
    place.screens.destroy("apart").unwrap();
    place.is_empty();
}

#[test]
fn everything_a_screen_started_ends_with_it() {
    for sandbox in [SandboxMode::Required, SandboxMode::Off] {
        let place = Place::new();
        let mut create = place.create("busy", "temporary-home");
        create.sandbox = sandbox;
        let screen = place.screens.create(&create).unwrap();
        assert_eq!(screen.info.sandbox, sandbox == SandboxMode::Required);
        assert_eq!(
            screen.info.no_sandbox_because.is_some(),
            sandbox == SandboxMode::Off
        );
        // One that leaves its group and its parent, and one that holds on to a folder nobody may write to.
        ask(
            &screen,
            "setsid sh -c 'sleep 7654321 &' ; mkdir -p $HOME/ro/deep; chmod 500 $HOME/ro; echo ok",
        );
        let mark = format!("DOMA_SCREEN_MARK={}", screen.info.mark);
        assert!(common::processes_with(&mark) > 0);
        place.screens.destroy("busy").unwrap();
        assert_eq!(common::processes_with(&mark), 0);
        place.is_empty();
    }
}

#[test]
fn two_screens_know_nothing_of_each_other() {
    let place = Place::new();
    let one = place
        .screens
        .create(&place.create("one", "temporary-home"))
        .unwrap();
    let two = place
        .screens
        .create(&place.create("two", "kept-parent"))
        .unwrap();
    for screen in [&one, &two] {
        screen
            .client()
            .unwrap()
            .step(run(&["explorer"], true))
            .unwrap();
    }
    // Input on one of them reaches only that one.
    let folder = Target {
        role: Some("folder".into()),
        name: Some("Sample".into()),
        ..Target::default()
    };
    let click = Action::Click {
        target: folder.clone(),
        button: Default::default(),
        count: None,
        held: vec![],
    };
    one.client().unwrap().step(click).unwrap();
    let mut other = two.client().unwrap();
    let node = other
        .step(Action::Check {
            target: folder,
            until: Until::default(),
        })
        .unwrap()
        .node
        .unwrap();
    assert!(!node.selected);
    other
        .step(wait("explorer.persistence", "temporary"))
        .unwrap();
    let answer = ask(
        &one,
        &format!("ls {} && echo REACHED", two.info.home.display()),
    );
    assert!(!answer.contains("REACHED"), "{answer}");
    place.screens.destroy("one").unwrap();
    assert!(two.is_running());
    assert_eq!(place.screens.list().unwrap().len(), 1);
    let taken = place
        .screens
        .create(&place.create("two", "temporary-home"))
        .unwrap_err();
    assert!(
        taken.to_string().contains("There is a screen two already"),
        "{taken}"
    );
    assert!(
        two.is_running(),
        "a name that is taken must not harm the screen that has it"
    );
    place.screens.destroy("two").unwrap();
    place.is_empty();
}

#[test]
fn a_screen_that_doesnt_start_says_why_and_leaves_nothing() {
    let place = Place::new();
    for sandbox in [SandboxMode::Required, SandboxMode::Off] {
        let mut create = place.create("broken", "temporary-home");
        create.sandbox = sandbox;
        create.environment.insert(
            "DOMA_FAKE_REFUSES".into(),
            "The renderer is on strike.".into(),
        );
        let error = place.screens.create(&create).unwrap_err().to_string();
        assert_eq!(
            error,
            "The screen didn't start. It said last: The renderer is on strike."
        );
        place.is_empty();
        let mut create = place.create("broken", "temporary-home");
        create.sandbox = sandbox;
        create.compositor.command = vec!["/no/such/doma-compositor".into()];
        create.programs.clear();
        assert!(place.screens.create(&create).is_err());
        place.is_empty();
    }
}

#[test]
fn a_screen_that_ended_by_itself_can_still_be_looked_at() {
    let place = Place::new();
    let screen = place
        .screens
        .create(&place.create("short", "temporary-home"))
        .unwrap();
    screen.client().unwrap().step(Action::Quit).unwrap();
    common::wait_for_end(&screen.info);
    let info = place.screens.list().unwrap().remove(0);
    assert!(!info.running);
    let error = screen.client().map(drop).unwrap_err().to_string();
    assert!(error.contains("No screen answers"), "{error}");
    let taken = place
        .screens
        .create(&place.create("short", "temporary-home"))
        .unwrap_err();
    assert!(taken.to_string().contains("has ended"), "{taken}");
    place.screens.destroy("short").unwrap();
    place.is_empty();
}

#[test]
fn the_owner_takes_over_a_real_screen() {
    let place = Place::new();
    let screen = place
        .screens
        .create(&place.create("shared", "temporary-home"))
        .unwrap();
    let press = || Action::Press {
        keys: "Escape".into(),
    };
    let mut agent = screen.client().unwrap();
    agent.step(press()).unwrap();
    screen.owner().unwrap().step(Action::TakeOver).unwrap();
    for step in [press(), Action::HandBack] {
        let Err(Error::Step(failure)) = agent.step(step) else {
            panic!("an agent must not get past the owner")
        };
        assert_eq!(failure.code, "refused");
    }
    // The agent's side of the sandbox doesn't hold the owner's socket.
    let owner = screen.info.owner_socket.clone().unwrap();
    let answer = ask_owner(&screen, &owner);
    assert!(!answer.contains("REACHED"), "{answer}");
    screen.owner().unwrap().step(Action::HandBack).unwrap();
    agent.step(press()).unwrap();
    place.screens.destroy("shared").unwrap();
}

fn ask_owner(screen: &doma_screens::LiveScreen, owner: &Path) -> String {
    let home = screen.info.home.clone();
    let command = format!(
        "(ls {} && echo REACHED) > $HOME/.a 2>&1; mv $HOME/.a $HOME/a",
        owner.display()
    );
    screen
        .owner()
        .unwrap()
        .step(run(&["sh", "-c", &command], false))
        .unwrap();
    common::wait_for_file(&home.join("a"))
}

#[test]
fn what_comes_out_of_a_sandbox_is_not_trusted() {
    let place = Place::new();
    let secret = place.folder.path().join("secret");
    fs::write(&secret, "the owner's").unwrap();
    let screen = place
        .screens
        .create(&place.create("hostile", "temporary-home"))
        .unwrap();
    // Everything we read later is replaced by links that lead out.
    ask(
        &screen,
        &format!(
            "rm -rf $HOME/.config/doma; ln -s {outside} $HOME/.config/doma; ln -s {secret} $HOME/Sample/link; echo ok",
            outside = place.folder.path().display(),
            secret = secret.display()
        ),
    );
    assert!(screen.profile_now().is_err());
    assert!(screen.open_in_home(Path::new("Sample/link")).is_err());
    place.screens.destroy("hostile").unwrap();
    assert_eq!(fs::read_to_string(&secret).unwrap(), "the owner's");
    place.is_empty();
}

#[test]
fn the_environment_of_a_screen_reaches_only_its_programs() {
    let place = Place::new();
    let mut create = place.create("preload", "temporary-home");
    // As a replay bundle could ask for. bubblewrap runs outside of the sandbox and must never see it.
    create
        .environment
        .insert("LD_AUDIT".into(), "/evil.so".into());
    create.environment.insert("DOMA_EXTRA".into(), "yes".into());
    let screen = place.screens.create(&create).unwrap();
    let outside = fs::read(format!("/proc/{}/environ", screen.info.pid)).unwrap();
    assert_eq!(String::from_utf8_lossy(&outside), "");
    assert_eq!(
        ask(&screen, "echo $DOMA_EXTRA $LD_AUDIT").lines().last(),
        Some("yes /evil.so")
    );
    // Nor does a program get hold of the sockets the screen listens on.
    let open = ask(&screen, "ls -l /proc/self/fd");
    assert!(!open.contains("socket:"), "{open}");
    place.screens.destroy("preload").unwrap();
}

#[test]
fn the_bus_starts_the_services_of_the_screen() {
    let place = Place::new();
    common::write_program(
        &place.programs.join("doma-profile-service"),
        "echo started > $HOME/.p; mv $HOME/.p $HOME/profile",
    );
    let mut create = place.create("bus", "temporary-home");
    let other = place.programs.join("other thing");
    common::write_program(&other, "echo \"$1\" > $HOME/.o; mv $HOME/.o $HOME/other");
    create.services.insert(
        "os.doma.Test".into(),
        vec![other.to_str().unwrap().into(), "it's two words".into()],
    );
    let screen = place.screens.create(&create).unwrap();
    // The answer is that they never take their name. That they ran is what counts.
    for name in ["os.doma.Profile", "os.doma.Test"] {
        let command = format!("dbus-send --session --dest={name} / os.doma.Test.Hello");
        screen
            .client()
            .unwrap()
            .step(run(&["sh", "-c", &command], false))
            .unwrap();
    }
    assert_eq!(
        common::wait_for_file(&screen.info.home.join("profile")),
        "started\n"
    );
    assert_eq!(
        common::wait_for_file(&screen.info.home.join("other")),
        "it's two words\n"
    );
    place.screens.destroy("bus").unwrap();
    create
        .services
        .insert("not a name".into(), vec!["x".into()]);
    assert!(place.screens.create(&create).is_err());
    place.is_empty();
}

#[test]
fn wishes_that_cant_be_met() {
    let place = Place::new();
    let refused = |change: &dyn Fn(&mut Create), says: &str| {
        let mut create = place.create("wish", "temporary-home");
        change(&mut create);
        let error = place.screens.create(&create).unwrap_err().to_string();
        assert!(error.contains(says), "{error}");
        place.is_empty();
    };
    refused(&|c| c.name = "../x".into(), "can't be the name of a screen");
    refused(&|c| c.fixture.settings.scale = 99.0, "scale of 99");
    refused(
        &|c| c.fixture.settings.helpers = doma_screens::Helpers::Real,
        "Use it in a VM",
    );
    refused(&|c| c.programs.push("relative".into()), "Use a full path");
    assert!(parse_size("1440x900").is_ok());
    // A compositor from this build, and a fixture that is really there.
    assert!(Path::new(&compositor().command[0]).is_file());
    assert_eq!(fixture("temporary-home").name, "temporary-home");
}

#[test]
fn a_whole_session_has_its_folder_and_its_bus_to_itself() {
    let place = Place::new();
    let mut create = place.create("session", "temporary-home");
    create.compositor.session = true;
    // As in a real build, there is something beside the folder with the programs.
    let build = place.folder.path().join("build");
    fs::create_dir_all(build.join("bin")).unwrap();
    fs::create_dir_all(build.join("share")).unwrap();
    fs::write(build.join("share/session.toml"), "parts\n").unwrap();
    let program = build.join("bin/doma-session-manager");
    fs::copy(&create.compositor.command[0], &program).unwrap();
    create.compositor.command = vec![program.to_string_lossy().into_owned()];
    // The home folder is filled by the time this one is asked for the first apps, and the session finds them.
    write_program(
        &place.programs.join("doma-fake"),
        r#"test "$1" = computer && test -d "$HOME/Sample" || exit 1
mkdir "$DOMA_APPS" && echo Krita > "$DOMA_APPS/profile""#,
    );
    let screen = place.screens.create(&create).unwrap();
    assert_eq!(ask(&screen, "cat $DOMA_APPS/profile"), "Krita\n");
    let info = &screen.info;
    let state = info.home.parent().unwrap();
    // Its bus and its sockets are in the folder it was given. The way in for agents isn't.
    assert_eq!(info.bus, format!("unix:path={}/bus.sock", state.display()));
    assert_eq!(info.wayland_display, state.join("run/wayland-doma-0"));
    assert!(!info.socket.starts_with(state));
    let mut client = screen.client().unwrap();
    client.step(run(&["explorer"], true)).unwrap();
    client.step(wait("explorer.persistence", "temporary")).ok();

    let runtime = ask(&screen, "echo $XDG_RUNTIME_DIR");
    assert_eq!(runtime.trim(), state.join("run").to_str().unwrap());
    let beside = build.join("share/session.toml");
    assert_eq!(
        ask(&screen, &format!("cat {}", beside.display())),
        "parts\n"
    );
    // The bus can be made there, and what the profile was before can't be changed.
    let bus = state.join("bus.sock");
    ask(&screen, &format!("echo x > {}", bus.display()));
    assert!(bus.exists());
    let before = state.join("profile-before/doma.toml");
    ask(&screen, &format!("echo x > {}", before.display()));
    assert_ne!(fs::read_to_string(&before).unwrap(), "x\n");
    place.screens.destroy("session").unwrap();
    place.is_empty();
}

#[test]
fn a_session_that_ends_before_it_is_ready_says_why() {
    let place = Place::new();
    let mut create = place.create("session", "temporary-home");
    create.compositor.session = true;
    let words = "The compositor can't be started.";
    create
        .environment
        .insert("DOMA_FAKE_REFUSES".into(), words.into());
    let error = place.screens.create(&create).unwrap_err().to_string();
    assert!(error.contains(words), "{error}");
    place.is_empty();
}

#[test]
fn a_session_without_its_first_apps_doesnt_start() {
    let place = Place::new();
    let mut create = place.create("session", "temporary-home");
    create.compositor.session = true;
    let fails = "echo 'The first system is missing.' >&2; exit 1";
    write_program(&place.programs.join("doma-fake"), fails);
    let error = place.screens.create(&create).unwrap_err().to_string();
    assert!(error.contains("The first system is missing."), "{error}");
    place.is_empty();
}

#[test]
fn a_session_without_room_for_its_sockets_is_refused() {
    let place = Place::new();
    // Too long wherever the folder for temporary files is.
    let deep = place.folder.path().join("x".repeat(100));
    let screens = doma_screens::Screens::at(place.folder.path().join("r"), deep);
    let mut create = place.create("session", "temporary-home");
    create.compositor.session = true;
    let error = screens.create(&create).unwrap_err().to_string();
    assert!(error.contains("a socket can have 107"), "{error}");
    place.is_empty();
}
