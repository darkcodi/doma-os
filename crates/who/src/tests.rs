use super::*;
use fake::{CLAUDE, Made, SESSION, SHELL, TERMINAL, claude, proc, terminal};

const SUDO: i32 = 4711;

fn sudo(parent: i32) -> Made<'static> {
    Made {
        pid: SUDO,
        parent,
        file: "/nix/store/s-sudo/bin/sudo",
        words: &["sudo", "true"],
        terminal: TERMINAL,
        foreground: SUDO,
        user: 0,
        ..Made::default()
    }
}

/// The chain of `sudo` in a made-up computer.
fn chain(all: &[Made<'_>]) -> Chain {
    let folder = tempfile::tempdir().unwrap();
    let proc = proc(folder.path(), all);
    Reader::new(proc, Vec::new()).of_pid(SUDO).expect("sudo")
}

fn in_terminal(change: impl FnOnce(&mut Vec<Made<'static>>)) -> Chain {
    let mut all = terminal(SUDO);
    all.push(sudo(SHELL));
    change(&mut all);
    chain(&all)
}

fn at<'a>(all: &'a mut [Made<'static>], pid: i32) -> &'a mut Made<'static> {
    all.iter_mut().find(|made| made.pid == pid).unwrap()
}

/// What runs between the shell in the tab and `sudo`, on the same terminal and in one job.
fn between(file: &'static str, words: &'static [&'static str]) -> Chain {
    in_terminal(|all| {
        at(all, SUDO).parent = 4000;
        at(all, SUDO).group = 4000;
        at(all, SUDO).foreground = 4000;
        at(all, SHELL).foreground = 4000;
        all.push(Made {
            pid: 4000,
            parent: SHELL,
            file,
            words,
            terminal: TERMINAL,
            foreground: 4000,
            ..Made::default()
        });
    })
}

#[test]
fn what_the_owner_types_is_typed() {
    let chain = in_terminal(|_| {});
    assert_eq!(chain.end, End::Desktop);
    assert!(chain.typed(), "{chain:#?}");
    assert_eq!(chain.line(), "bash › sudo");
    assert_eq!(chain.asker().name, "bash");
    // A shell in a shell, as in `nix develop`.
    let nested = in_terminal(|all| {
        at(all, SUDO).parent = 4000;
        all.push(Made {
            pid: 4000,
            parent: SHELL,
            file: "/nix/store/b-bash/bin/bash",
            words: &["bash", "--rcfile", "/tmp/nix-shell.x"],
            terminal: TERMINAL,
            ..Made::default()
        });
    });
    assert!(nested.typed());
}

#[test]
fn a_program_or_a_script_in_between_is_seen() {
    let bash = "/nix/store/b-bash/bin/bash";
    for (file, words, asker, line) in [
        (
            bash,
            &["bash", "./install.sh"][..],
            "install.sh",
            "install.sh › sudo",
        ),
        (bash, &["bash", "-c", "sudo true"], "bash", "bash › sudo"),
        ("/home/sam/shop/run", &["./run"], "run", "run › sudo"),
        ("/nix/store/t/bin/tmux", &["tmux"], "tmux", "tmux › sudo"),
        (
            "/nix/store/u/bin/script",
            &["script"],
            "script",
            "script › sudo",
        ),
        (
            "/nix/store/d/bin/doma-terminal",
            &["doma-terminal"],
            "doma-terminal",
            "doma-terminal › sudo",
        ),
    ] {
        let chain = between(file, words);
        assert!(!chain.typed(), "{words:?}");
        assert_eq!((&*chain.asker().people(), &*chain.line()), (asker, line));
    }
}

#[test]
fn only_a_job_with_the_keyboard_is_typed() {
    let behind = in_terminal(|all| {
        at(all, SUDO).foreground = SHELL;
        at(all, SHELL).foreground = SHELL;
    });
    assert!(!behind.typed(), "`sudo true &`");
    assert!(
        !in_terminal(|all| at(all, SUDO).terminal = 0).typed(),
        "without a terminal"
    );
    let other = in_terminal(|all| at(all, SUDO).terminal = TERMINAL + 1);
    assert!(!other.typed(), "a terminal that isn't the one of the shell");
    // `echo $(sudo true)`: another shell in the job of the first one.
    let inside = |file| {
        in_terminal(|all| {
            let of_the_shell = Made {
                group: SHELL,
                session: SHELL,
                foreground: SHELL,
                ..sudo(4000)
            };
            *at(all, SUDO) = of_the_shell.clone();
            all.push(Made {
                pid: 4000,
                parent: SHELL,
                file,
                words: &["bash"],
                user: 1000,
                ..of_the_shell
            });
        })
    };
    assert!(inside("/nix/store/b-bash/bin/bash").typed());
    assert!(!inside("/home/sam/run").typed());
    // A program that has started `sudo`, and then has turned itself into a shell. Both are in the job of the program.
    let turned = in_terminal(|all| {
        let job = Made {
            group: 4000,
            session: SHELL,
            foreground: 4000,
            ..sudo(4000)
        };
        *at(all, SUDO) = job.clone();
        all.push(Made {
            pid: 4000,
            parent: SHELL,
            file: "/nix/store/b-bash/bin/bash",
            words: &["bash"],
            user: 1000,
            ..job
        });
    });
    assert!(!turned.typed());
}

#[test]
fn a_terminal_counts_only_if_the_desktop_has_started_it() {
    let own = in_terminal(|all| at(all, 2923).file = "/home/sam/bin/doma-terminal");
    assert!(!own.typed(), "a file that anybody can change");
    let kitty = in_terminal(|all| at(all, 2923).file = "/nix/store/k/bin/kitty");
    assert!(kitty.typed());
    // Whoever had started it has ended, and nobody knows who that was.
    let lost = in_terminal(|all| at(all, 2923).parent = 1);
    assert_eq!(lost.end, End::Background);
    assert!(!lost.typed());
    // A desktop in a window, which a program can type in.
    let nested = in_terminal(|all| at(all, SESSION).parent = 2202);
    assert!(!nested.typed());
    let fake = in_terminal(|all| at(all, SESSION).file = "/home/sam/bin/doma-session-manager");
    assert!(!fake.typed());
    // Any program can call itself like the sign-in, but it can't be root.
    let greetd = in_terminal(|all| at(all, 2155).user = 1000);
    assert!(!greetd.typed());
}

/// Without Doma's desktop above it.
fn elsewhere(sign_in: &'static str, connection: &'static [&'static str]) -> Chain {
    in_terminal(|all| {
        all.retain(|made| ![2923, SESSION].contains(&made.pid));
        at(all, 2155).name = sign_in;
        at(all, SHELL).parent = 2155;
        at(all, SHELL).environment = connection;
        at(all, SHELL).words = &["-bash"];
    })
}

#[test]
fn a_terminal_that_a_program_has_opened_doesnt_count() {
    let typed = |limit| {
        let chain = in_terminal(|all| at(all, 2923).limit = limit);
        chain.typed()
    };
    assert!(typed(819_200), "an earlier session manager lowers nothing");
    assert!(typed(MARK));
    assert!(!typed(UNASKED));
}

#[test]
fn a_console_and_another_computer_count_too() {
    let console = elsewhere("login", &[]);
    assert_eq!(console.end, End::Console);
    assert!(console.typed());
    let ssh = elsewhere(
        "sshd-session",
        &["SSH_CONNECTION=100.64.0.7 50122 100.64.0.2 22"],
    );
    assert_eq!(ssh.end, End::Ssh(Some("100.64.0.7".parse().unwrap())));
    assert!(ssh.typed());
    // Any program can do `ssh localhost`.
    for here in [
        "SSH_CONNECTION=127.0.0.1 50122 127.0.0.1 22",
        "SSH_CONNECTION=::1 50122 ::1 22",
        "SSH_CONNECTION=::ffff:127.0.0.1 50122 ::ffff:127.0.0.1 22",
        "SSH_CONNECTION=100.64.0.2 50122 100.64.0.2 22",
        "OTHER=1",
    ] {
        let chain = elsewhere("sshd-session", vec![here].leak());
        assert_eq!(chain.end, End::Ssh(None), "{here}");
        assert!(!chain.typed(), "{here}");
    }
    assert!(!elsewhere("cron", &[]).typed());
}

#[test]
fn an_agent_is_named_with_all_that_it_starts() {
    let chain = chain(&claude(SUDO));
    assert!(!chain.typed());
    assert_eq!(chain.asker().people(), "Claude Code");
    assert_eq!(chain.asker().key(), chain.programs[2].key());
    assert_eq!(chain.line(), "claude › bash › sudo");
    assert_eq!(chain.asker().key(), (CLAUDE, CLAUDE as u64));
    assert!(
        chain.is_below((CLAUDE, CLAUDE as u64)) && chain.is_covered_by((CLAUDE, CLAUDE as u64))
    );
    assert!(
        !chain.is_below((CLAUDE, 1)),
        "another process that had this number"
    );
    assert!(
        !chain.typed_at(1) && chain.typed_at(2),
        "the owner has typed `claude`"
    );
}

#[test]
fn a_build_script_speaks_for_itself() {
    let mut all = claude(SUDO);
    let cargo = Made {
        pid: 3200,
        parent: CLAUDE + 1,
        file: "/nix/store/r-cargo/bin/cargo",
        words: &["cargo", "build"],
        folder: "/home/sam/Projects/shop",
        ..Made::default()
    };
    let script = "/home/sam/targets/debug/build/ring-0123456789abcdef/build-script-build";
    all.push(cargo);
    all.push(Made {
        pid: 3201,
        parent: 3200,
        file: script,
        folder: "/home/sam/.cargo/registry/src/x/ring-0.17",
        ..Made::default()
    });
    at(&mut all, SUDO).parent = 3201;
    let chain = chain(&all);
    assert_eq!(chain.asker().people(), "A build script of shop");
    assert_eq!(
        chain.line(),
        "claude › bash › cargo › build script of ring › sudo"
    );
    assert!(chain.is_below((CLAUDE, CLAUDE as u64)));
    assert!(
        !chain.is_covered_by((CLAUDE, CLAUDE as u64)),
        "nobody meant this one"
    );
    assert!(chain.is_covered_by((3201, 3201)));
}

#[test]
fn a_permission_ends_where_something_is_built_or_installed() {
    let covered = |file: &'static str, words: &'static [&'static str]| {
        let mut all = claude(SUDO);
        all.push(Made {
            pid: 3200,
            parent: CLAUDE + 1,
            file,
            words,
            ..Made::default()
        });
        at(&mut all, SUDO).parent = 3200;
        chain(&all).is_covered_by((CLAUDE, CLAUDE as u64))
    };
    assert!(covered("/nix/store/c/bin/bash", &["bash", "deploy.sh"]));
    // A build script can turn into something else, and then only Cargo is left of it.
    assert!(!covered("/nix/store/r/bin/cargo", &["cargo", "build"]));
    assert!(!covered("/nix/store/m/bin/make", &["make", "install"]));
    const NODE: &str = concat!("/nix/store/n/bin/", "node");
    const BUN: &str = concat!("/nix/store/b/bin/", "bun");
    assert!(!covered(BUN, &["", "install"]));
    assert!(!covered(
        NODE,
        &["", "/nix/store/n/lib/node_modules/npm/bin/npm-cli.js", "ci"]
    ));
}

/// The file of a program that says it is a part of Doma counts, and who has started it.
#[test]
fn only_real_parts_of_doma_speak_for_the_owner() {
    let folder = tempfile::tempdir().unwrap();
    let place = |name: &str| -> &'static str {
        let file = folder.path().join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "").unwrap();
        file.to_str().unwrap().to_owned().leak()
    };
    let (settings, inner) = (
        place("bin/doma-settings"),
        place("bin/.doma-settings-wrapped"),
    );
    let (manager, notifications) = (
        place("bin/doma-session-manager"),
        place("bin/doma-notifications"),
    );
    let (command, room) = (place("bin/doma"), place("bin/doma-room"));
    let other = place("other/bin/doma-settings");
    let part = |change: &dyn Fn(&mut Made<'static>)| {
        let mut all = terminal(SHELL);
        at(&mut all, SESSION).file = manager;
        let mut made = Made {
            pid: SUDO,
            parent: SESSION,
            file: settings,
            unit: "app-doma-settings-4711.scope",
            ..Made::default()
        };
        change(&mut made);
        all.push(made);
        let computer = tempfile::tempdir().unwrap();
        let reader = Reader::new(proc(computer.path(), &all), vec![folder.path().join("bin")]);
        let chain = reader.of_pid(SUDO).unwrap();
        chain.part_of_doma().map(str::to_owned)
    };
    assert_eq!(part(&|_| {}).as_deref(), Some("doma-settings"));
    assert_eq!(
        part(&|made| made.file = inner).as_deref(),
        Some("doma-settings")
    );
    // A link to something else, in the Nix store or not, isn't the file of Doma.
    assert_eq!(part(&|made| made.file = other), None);
    assert_eq!(
        part(&|made| made.file = "/nix/store/x-doma/bin/doma-settings"),
        None
    );
    assert_eq!(part(&|made| made.file = command), None);
    assert_eq!(part(&|made| made.file = room), None);
    assert_eq!(
        part(&|made| made.parent = SHELL),
        None,
        "a program can type in what it has started"
    );
    assert_eq!(
        part(&|made| made.environment = &["LD_PRELOAD=/tmp/x.so"]),
        None
    );
    // An app of the owner's, or a command behind a shortcut: anybody can write those.
    let mut all = terminal(SHELL);
    at(&mut all, SESSION).file = manager;
    all.push(Made {
        parent: SESSION,
        ..sudo(SHELL)
    });
    let computer = tempfile::tempdir().unwrap();
    let reader = Reader::new(proc(computer.path(), &all), vec![folder.path().join("bin")]);
    let opened = reader.of_pid(SUDO).unwrap();
    assert_eq!(opened.part_of_doma_at(1), None);
    assert_eq!(opened.asker().pid, SUDO, "and not the session manager");
    assert!(!opened.typed());

    // It was something else before, which could have left a connection to somebody. Its limit can't go up again.
    assert_eq!(part(&|made| made.limit = MARK), None);
    assert_eq!(part(&|made| made.limit = 0), None);

    const SYSTEMD: i32 = 1200;
    let service = |change: &dyn Fn(&mut Made<'static>, &mut Made<'static>)| {
        let mut systemd = Made {
            pid: SYSTEMD,
            file: "/nix/store/s/lib/systemd/systemd",
            unit: "user-1000.slice/user@1000.service/init.scope",
            ..Made::default()
        };
        let mut made = Made {
            pid: SUDO,
            parent: SYSTEMD,
            file: notifications,
            unit: "session.slice/doma-notifications.service",
            ..Made::default()
        };
        change(&mut systemd, &mut made);
        let computer = tempfile::tempdir().unwrap();
        std::fs::create_dir(computer.path().join("etc")).unwrap();
        let people = "root:x:0:0::/root:/bin/sh\nsam:x:1000:100:Sam:/home/sam:/bin/bash\n";
        std::fs::write(computer.path().join("etc/passwd"), people).unwrap();
        let reader = Reader::new(
            proc(computer.path(), &[systemd, made]),
            vec![folder.path().join("bin")],
        );
        let chain = reader.of_pid(SUDO).unwrap();
        assert_eq!(
            chain.part_of_doma(),
            None,
            "everybody can ask systemd for that"
        );
        chain.service_of_doma().map(str::to_owned)
    };
    assert_eq!(
        service(&|_, _| {}).as_deref(),
        Some("doma-notifications"),
        "it can prove the rest"
    );
    // Its starter has ended, or something else calls itself systemd.
    assert_eq!(service(&|_, made| made.parent = 1), None);
    assert_eq!(
        service(&|systemd, _| systemd.unit = "session-3.scope"),
        None
    );
    assert_eq!(
        service(&|_, made| made.unit = "app-doma-terminal-2923.scope"),
        None
    );
    // systemd starts a program for everybody, under any name, and with any desktop.
    let with = |line: &'static str| {
        service(&move |_, made: &mut Made<'static>| made.environment = vec![line].leak())
    };
    for usual in [
        "XDG_RUNTIME_DIR=/run/user/1000",
        "DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus",
        "DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus,guid=6a",
        "WAYLAND_DISPLAY=wayland-doma-0",
        "WAYLAND_DISPLAY=/run/user/1000/doma/wayland-shell",
        "PATH=/run/current-system/sw/bin",
        "HOME=/home/sam",
    ] {
        assert!(with(usual).is_some(), "{usual}");
    }
    for other in [
        "XDG_RUNTIME_DIR=/tmp/other",
        "DBUS_SESSION_BUS_ADDRESS=unix:path=/tmp/bus",
        "DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus2",
        "DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/1000/bus,guid=6a;unix:path=/tmp/bus",
        "WAYLAND_DISPLAY=/tmp/wayland-0",
        "WAYLAND_DISPLAY=/run/user/1000/doma/../wayland-9",
        "WAYLAND_SOCKET=7",
        "DBUS_SYSTEM_BUS_ADDRESS=unix:path=/tmp/bus",
        "DOMA_SCREEN=x",
        // It would look after the files of another home folder, or after another profile.
        "HOME=/home/sam/x",
        "HOME=/root",
        "HOME=",
        "DOMA_PROFILE=/home/sam/x",
        "DOMA_STATE=/home/sam/x",
    ] {
        assert_eq!(with(other), None, "{other}");
    }
}

#[test]
fn a_number_that_went_to_another_process_is_nobody() {
    let folder = tempfile::tempdir().unwrap();
    let reader = Reader::new(proc(folder.path(), &claude(SUDO)), Vec::new());
    assert!(reader.of(SUDO, SUDO as u64).is_some());
    assert_eq!(reader.of(SUDO, 1), None);
    assert_eq!(reader.of_pid(9), None);
    assert!(reader.is_there((SUDO, SUDO as u64)) && !reader.is_there((SUDO, 1)));
}

#[test]
fn a_parent_that_is_younger_than_its_child_is_none() {
    let chain = in_terminal(|all| at(all, SHELL).start = 9000);
    assert_eq!((chain.programs.len(), chain.end), (1, End::Unknown));
    assert!(!chain.typed());
}

/// With the real kernel: this test, and a shell that it starts.
#[test]
fn it_reads_the_real_thing() {
    use std::io::{BufRead, BufReader, Write};
    use std::os::fd::AsFd;
    use std::process::{Command, Stdio};
    let mut child = Command::new("sh")
        .args(["-c", "tail -f /dev/null & echo $!; wait"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    // `tail` ends as soon as nobody can hear it any more.
    let mut said = BufReader::new(child.stdout.take().unwrap());
    said.read_line(&mut line).unwrap();
    let pid: i32 = line.trim().parse().unwrap();
    let held = hold(pid).unwrap();
    let reader = Reader::default();
    let chain = reader.of_pidfd(held.as_fd()).unwrap();
    assert_eq!(chain.first().pid, pid);
    assert_eq!(chain.programs[1].pid, child.id() as i32);
    assert_eq!(chain.programs[1].kind, Kind::Shell { interactive: false });
    assert_eq!(chain.programs[2].pid, std::process::id() as i32);
    assert!(!chain.typed());
    child.kill().unwrap();
    child.wait().unwrap();
    // The one that was left belongs to somebody else now.
    let chain = reader.of_pidfd(held.as_fd());
    assert!(chain.is_none_or(|chain| !chain.is_below((child.id() as i32, 0))));
    if let Some(pid) = Pid::from_raw(pid) {
        let _ = rustix::process::kill_process(pid, rustix::process::Signal::KILL);
    }
    let _ = std::io::stdout().flush();
}

#[test]
fn a_program_that_the_owner_has_typed_isnt_what_the_owner_says() {
    let folder = tempfile::tempdir().unwrap();
    let real = folder.path().join("doma");
    fs::write(&real, "").unwrap();
    let real: &'static str = real.to_str().unwrap().to_owned().leak();
    let of = |file, environment: &'static [&'static str]| {
        let mut all = terminal(SUDO);
        all.push(Made {
            file,
            environment,
            user: 1000,
            ..sudo(SHELL)
        });
        let computer = tempfile::tempdir().unwrap();
        let reader = Reader::new(proc(computer.path(), &all), vec![folder.path().into()]);
        let chain = reader.of_pid(SUDO).unwrap();
        assert!(chain.typed());
        chain.typed_part_of_doma().map(str::to_owned)
    };
    assert_eq!(of(real, &[]).as_deref(), Some("doma"));
    assert_eq!(of(real, &["LD_PRELOAD=/tmp/x.so"]), None);
    assert_eq!(of("/nix/store/x-doma/bin/doma", &[]), None);
    assert_eq!(of("/nix/store/c/bin/claude", &[]), None);
}

#[test]
fn whoever_is_root_for_itself_can_lie_about_its_file() {
    let folder = tempfile::tempdir().unwrap();
    let mut all = terminal(SUDO);
    all.push(sudo(SHELL));
    let proc = proc(folder.path(), &all);
    fake::namespace(&proc, "self", "user:[1]");
    fake::namespace(&proc, &SUDO.to_string(), "user:[1]");
    let typed = || Reader::new(&proc, Vec::new()).of_pid(SUDO).unwrap().typed();
    assert!(typed(), "the kernel doesn't say it about the others");
    fake::namespace(&proc, &SHELL.to_string(), "user:[2]");
    assert!(!typed());
}

/// The guard lets everything in a room open what the app may, so it has to be the real `doma-room` with the tools of the system.
#[test]
fn only_the_real_room_speaks_for_an_app() {
    let folder = tempfile::tempdir().unwrap();
    let bin = folder.path().join("bin");
    fs::create_dir_all(&bin).unwrap();
    let file: &'static str = bin.join("doma-room").to_str().unwrap().to_owned().leak();
    fs::write(file, "").unwrap();
    let is_room = |file: &'static str, environment: &'static [&'static str]| {
        let mut all = terminal(SHELL);
        // Everybody may start it, with any app.
        all.push(Made {
            pid: SUDO,
            parent: SHELL,
            file,
            environment,
            ..Made::default()
        });
        let computer = tempfile::tempdir().unwrap();
        let reader = Reader::new(proc(computer.path(), &all), vec![bin.clone()]);
        reader.of_pid(SUDO).unwrap().is_room_of_doma()
    };
    assert!(is_room(file, &["PATH=/tmp", "DOMA_LOG=debug"]));
    assert!(!is_room(file, &["DOMA_ROOM_TOOLS=/tmp/tools"]));
    assert!(!is_room(file, &["LD_LIBRARY_PATH=/tmp"]));
    assert!(!is_room("/nix/store/x-doma-room/bin/doma-room", &[]));
}

#[test]
fn only_the_outer_room_can_check_what_its_app_starts() {
    let folder = tempfile::tempdir().unwrap();
    let bin = folder.path().join("bin");
    let file = bin.join("doma-room");
    let other = folder.path().join("doma-room");
    fs::create_dir_all(&bin).unwrap();
    fs::write(&file, "").unwrap();
    fs::write(&other, "").unwrap();
    let proc = folder.path().join("proc");
    fake::namespace(&proc, "self", "user:[1]");
    let reader = Reader::new(&proc, vec![bin]);
    let who = (123, 456);
    let works = |program: &Path, role: &str, namespace: &str, status: &str, env: &[&str]| {
        fake::write(
            &proc,
            &[Made {
                pid: who.0,
                start: who.1,
                file: program.to_str().unwrap(),
                words: &[
                    "doma-room",
                    role,
                    "--app",
                    "firefox",
                    "--",
                    "firefox",
                    "--app",
                    "other",
                ],
                environment: env,
                limit: MARK,
                ..Made::default()
            }],
        );
        fake::namespace(&proc, "123", namespace);
        fs::write(proc.join("123/status"), status).unwrap();
        reader.room_supervisor(who, "firefox")
    };
    let clear = "TracerPid:\t0\nSeccomp:\t0\n";
    assert_eq!(
        works(&file, "run", "user:[1]", clear, &[]),
        Some(file.clone())
    );
    assert_eq!(reader.room_supervisor((123, 455), "firefox"), None);
    assert_eq!(reader.room_supervisor(who, "other"), None);
    fs::remove_file(proc.join("123/environ")).unwrap();
    assert_eq!(reader.room_supervisor(who, "firefox"), None);
    assert_eq!(works(&other, "run", "user:[1]", clear, &[]), None);
    assert_eq!(works(&file, "inside", "user:[1]", clear, &[]), None);
    assert_eq!(works(&file, "run", "user:[2]", clear, &[]), None);
    for status in ["", "TracerPid: 1\nSeccomp: 0", "TracerPid: 0\nSeccomp: 2"] {
        assert_eq!(works(&file, "run", "user:[1]", status, &[]), None);
    }
    for env in ["LD_PRELOAD=/tmp/other", "DOMA_ROOM_TOOLS=/tmp/tools"] {
        assert_eq!(works(&file, "run", "user:[1]", clear, &[env]), None);
    }
}

/// A password that somebody copies or looks at is on the screen, too.
#[test]
fn only_parts_and_the_portal_see_the_screen() {
    let folder = tempfile::tempdir().unwrap();
    let place = |name: &str| -> &'static str {
        let file = folder.path().join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "").unwrap();
        file.to_str().unwrap().to_owned().leak()
    };
    let (portal, notifications) = (place("bin/doma-portal"), place("bin/doma-notifications"));
    let other = place("other/bin/doma-portal");
    const SYSTEMD: i32 = 1200;
    let sight = |all: &[(&'static str, &'static [&'static str], &'static str)]| {
        let mut programs = vec![Made {
            pid: SYSTEMD,
            file: "/nix/store/s/lib/systemd/systemd",
            unit: "user-1000.slice/user@1000.service/init.scope",
            ..Made::default()
        }];
        for (at, (file, words, unit)) in all.iter().enumerate() {
            let pid = SYSTEMD + 1 + at as i32;
            programs.push(Made {
                pid,
                parent: pid - 1,
                file,
                words,
                unit,
                ..Made::default()
            });
        }
        let last = programs.last().unwrap().pid;
        let computer = tempfile::tempdir().unwrap();
        let reader = Reader::new(
            proc(computer.path(), &programs),
            vec![folder.path().join("bin")],
        );
        reader.of_pid(last).unwrap().sight()
    };
    const SERVICE: &[&str] = &["/nix/store/x/bin/doma-portal"];
    const DIALOG: &[&str] = &["doma-portal", "dialog"];
    const CLIPBOARD: &[&str] = &["doma-portal", "clipboard"];
    let (own, preview) = (
        "session.slice/doma-portal.service",
        "session.slice/doma-clipboard.service",
    );
    // Everybody can have systemd start it, so it still has to prove which connection is its own.
    for portal in [
        &[(portal, SERVICE, own)][..],
        // The choice of a window.
        &[(portal, SERVICE, own), (portal, DIALOG, own)],
        &[(portal, CLIPBOARD, preview)],
    ] {
        assert_eq!(sight(portal), Sight::Proven, "{portal:?}");
    }
    for not in [
        &[(portal, SERVICE, "app.slice/evil.service")][..],
        // It takes a picture without a question, and only the session may start it for that.
        &[(portal, &["doma-portal", "picture"], own)],
        &[(portal, &["doma-portal", "picture"], preview)],
        &[(portal, CLIPBOARD, own)],
        &[(portal, DIALOG, own)],
        &[(portal, SERVICE, own), (portal, SERVICE, own)],
        &[
            (portal, &["doma-portal", "picture"], own),
            (portal, DIALOG, own),
        ],
        &[(other, SERVICE, own)],
        &[(portal, SERVICE, own), (other, DIALOG, own)],
        &[("/tmp/evil", SERVICE, own), (portal, DIALOG, own)],
        &[(portal, SERVICE, own), ("/tmp/evil", DIALOG, own)],
        &[(
            notifications,
            SERVICE,
            "session.slice/doma-notifications.service",
        )],
    ] {
        assert_eq!(sight(not), Sight::Nothing, "{not:?}");
    }
}
