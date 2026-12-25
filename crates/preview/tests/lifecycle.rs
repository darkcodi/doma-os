//! A preview from start to end, with stand-ins for QEMU and its helpers. They speak the same protocols, so everything
//! that Doma does is real. `guest.rs` does the same with a real machine.

use doma_preview::*;
use doma_profile::FileRule;
use rustix::net::{RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, recvmsg};
use serde_json::{Value, json};
use std::fs::File;
use std::io::{BufRead, BufReader, IoSliceMut, Read, Write};
use std::mem::MaybeUninit;
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

const SOON: Duration = Duration::from_secs(20);

/// A computer with an owner, and programs that behave as told.
struct Computer {
    place: PathBuf,
    _folder: Option<tempfile::TempDir>,
}

impl Computer {
    /// `behavior` is what the stand-in for QEMU does differently.
    fn new(behavior: &str) -> Computer {
        let folder = tempfile::Builder::new().prefix("p").tempdir().unwrap();
        let computer = Computer {
            place: folder.path().to_owned(),
            _folder: Some(folder),
        };
        for path in [
            "home/film",
            "store/aaa-system",
            "store/bbb-glibc",
            "store/ccc-project",
            "log",
        ] {
            std::fs::create_dir_all(computer.path(path)).unwrap();
        }
        std::fs::write(computer.path("home/film/script.txt"), "first draft").unwrap();
        std::fs::write(computer.path("home/film/contract.pdf"), "private").unwrap();
        for part in ["kernel", "initrd", "init"] {
            std::fs::write(computer.path("store/aaa-system").join(part), "").unwrap();
        }
        std::fs::write(computer.path("store/aaa-system/kernel-params"), "quiet").unwrap();
        for role in ["qemu", "virtiofsd", "bwrap", "passt"] {
            computer.stand_in(role, behavior);
        }
        computer
    }

    fn path(&self, name: &str) -> PathBuf {
        self.place.join(name)
    }

    /// This test program itself plays all the roles.
    fn stand_in(&self, role: &str, behavior: &str) {
        let me = std::env::current_exe().unwrap();
        let script = format!(
            "#!/bin/sh\nROLE={role} BEHAVIOR='{behavior}' LOG='{}' exec '{}' --exact --ignored --nocapture stand_in -- \"$@\"\n",
            self.path("log").display(),
            me.display()
        );
        let path = self.path(role);
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        rustix::fs::mknodat(
            rustix::fs::CWD,
            self.path("log").join(format!("{role}.do")),
            rustix::fs::FileType::Fifo,
            rustix::fs::Mode::from_raw_mode(0o600),
            0,
        )
        .unwrap();
    }

    fn places(&self) -> Places {
        Places::new(&self.path("state"), &self.path("run"))
    }

    fn programs(&self) -> Programs {
        Programs {
            qemu: self.path("qemu"),
            virtiofsd: self.path("virtiofsd"),
            bwrap: self.path("bwrap"),
            passt: self.path("passt"),
            nix: self.path("nix"),
        }
    }

    fn yours(&self) -> Yours {
        let rule = |include| FileRule {
            include,
            encrypted: false,
        };
        let rules = [
            ("~/film".to_owned(), rule(true)),
            ("~/film/contract.pdf".to_owned(), rule(false)),
        ];
        Yours::look(&self.path("home"), &rules.into(), &[]).unwrap()
    }

    fn start_with(&self, options: Options) -> Result<(Preview, Receiver<News>)> {
        let home = self.path("home");
        let system = self.path("store/aaa-system");
        let paths = [system.clone(), self.path("store/bbb-glibc")];
        let request = Request {
            snapshot: "sha256-1".into(),
            title: "Mira's desktop, at home".into(),
            system: System::new(&system, paths).unwrap(),
            home: &home,
            yours: self.yours(),
            seen: Vec::new(),
            author: None,
            options,
        };
        let (news, inbox) = channel();
        let preview = Preview::start(&self.places(), &self.programs(), request, move |event| {
            _ = news.send(event);
        })?;
        Ok((preview, inbox))
    }

    fn start(&self) -> (Preview, Receiver<News>) {
        self.start_with(options()).unwrap()
    }

    /// Makes something happen in one of the programs.
    fn tell(&self, role: &str, what: &str) {
        let mut pipe = File::options()
            .write(true)
            .open(self.path("log").join(format!("{role}.do")))
            .unwrap();
        writeln!(pipe, "{what}").unwrap();
    }

    fn log(&self, role: &str) -> String {
        std::fs::read_to_string(self.path("log").join(role)).unwrap_or_default()
    }

    fn previews(&self) -> usize {
        std::fs::read_dir(self.path("state/previews")).map_or(0, |found| found.count())
    }
}

fn options() -> Options {
    Options {
        sound: false,
        patience: SOON,
        ..Options::default()
    }
}

fn end(inbox: &Receiver<News>) -> Ended {
    match inbox.recv_timeout(SOON).unwrap() {
        News::Ended(ended) => ended,
        other => panic!("{other:?}"),
    }
}

#[test]
fn from_start_to_end() {
    let computer = Computer::new("");
    let (preview, inbox) = computer.start();
    let kept = preview.kept().clone();
    let copy = kept.home().join("Your files/film");
    assert_eq!(
        std::fs::read(copy.join("script.txt")).unwrap(),
        b"first draft"
    );
    assert!(!copy.join("contract.pdf").exists());

    // Somebody works in it.
    std::fs::write(copy.join("script.txt"), "second draft").unwrap();
    std::fs::write(kept.home().join("notes.txt"), "a note").unwrap();
    let made = preview.kept().made_or_changed().unwrap();
    let paths: Vec<&str> = made.iter().map(|made| made.path.as_str()).collect();
    assert_eq!(paths, ["~/Your files/film/script.txt", "~/notes.txt"]);
    let error = kept.clone().discard().unwrap_err();
    assert!(matches!(error, Error::Running), "{error}");

    let ended = preview.close();
    assert_eq!(ended.how, End::Closed);
    assert_eq!(end(&inbox), ended);
    assert!(computer.log("qemu.commands").contains("system_powerdown"));
    assert_eq!(
        std::fs::read_dir(computer.path("run/doma"))
            .unwrap()
            .count(),
        0
    );

    // The machine is gone, and the files are still there.
    let taken = kept.take(&computer.path("home"), &paths).unwrap();
    assert_eq!(taken[0].is_now, "~/film/script (from preview).txt");
    assert_eq!(taken[1].is_now, "~/notes.txt");
    let script = std::fs::read(computer.path("home/film/script.txt")).unwrap();
    assert_eq!(script, b"first draft");
    kept.discard().unwrap();
    assert_eq!(computer.previews(), 0);
}

#[test]
fn the_machine_gets_what_it_needs_and_no_way_to_anything_else() {
    let computer = Computer::new("");
    let (preview, _) = computer.start();
    let inside = preview.kept().home();
    preview.stop();
    let logs = ["qemu", "bwrap", "virtiofsd", "passt"].map(|role| computer.log(role));
    let [qemu, bwrap, virtiofsd, passt] = &logs;

    let home = computer.path("home").display().to_string();
    let project = computer.path("store/ccc-project").display().to_string();
    for log in &logs {
        assert!(!log.is_empty());
        assert!(!log.contains(&project), "{log}");
        assert!(!log.lines().any(|word| word.starts_with(&home)), "{log}");
    }
    // The store: only these paths, read-only, and they belong to root.
    let binds: Vec<&str> = bwrap
        .split("--ro-bind\n")
        .skip(1)
        .map(|rest| rest.lines().next().unwrap())
        .collect();
    let path = |name: &str| {
        computer
            .path(name)
            .canonicalize()
            .unwrap()
            .display()
            .to_string()
    };
    let expected = [
        "/".to_owned(),
        path("store/aaa-system"),
        path("store/bbb-glibc"),
    ];
    assert_eq!(binds, expected);
    let [store, home] = [
        "--shared-dir\n/tmp/store\n".to_owned(),
        format!("--shared-dir\n{}\n", inside.display()),
    ]
    .map(|folder| {
        let mut starts = virtiofsd.split("== start\n");
        starts.find(|log| log.contains(&folder)).unwrap()
    });
    assert!(store.contains("--readonly\n"));
    assert!(store.contains("squash-host:0:0:4294967295"));
    assert!(!home.contains("--readonly"));
    assert!(home.contains("squash-host:0:1000:4294967295"));

    for part in [
        "guest=Mira's desktop,, at home,process=doma-preview",
        "vhost-user-fs-pci,chardev=store,tag=doma-store",
        "vhost-user-fs-pci,chardev=home,tag=doma-home",
        "virtio-gpu-pci,xres=1440,yres=900",
        "dbus,p2p=yes,gl=off",
        "virtio-sound-pci,audiodev=sound",
        "virtio-net-pci,netdev=network",
        "qemu-vdagent,id=clipboard,name=vdagent,clipboard=on,mouse=off",
        "qemu-xhci,id=usb",
        "console=ttyS0 console=tty0 quiet init=/nix/store/aaa-system/init",
    ] {
        assert!(qemu.lines().any(|word| word == part), "{part} in\n{qemu}");
    }
    assert!(!qemu.contains("-drive") && !qemu.contains("-virtfs"));
    assert!(passt.contains("--no-map-gw"));
}

#[test]
fn nix_says_what_a_system_needs() {
    let computer = Computer::new("");
    let system = computer.path("store/aaa-system").canonicalize().unwrap();
    let store = system.parent().unwrap().display().to_string();
    let nix = |text: &str| {
        let path = computer.path("nix");
        std::fs::write(&path, format!("#!/bin/sh\n{text}\n")).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        System::of(&computer.programs(), &system)
    };
    let asks = "[ \"$3 $4 $5\" = \"path-info --recursive --\" ] || exit 9";
    let paths = format!("echo {store}/bbb-glibc; echo $6");
    assert_eq!(nix(&format!("{asks}; {paths}")).unwrap().path(), system);
    let error = nix("echo \"error: path is not valid\" >&2; exit 1").unwrap_err();
    assert!(error.to_string().contains("is not valid"), "{error}");
    // An answer that would show the whole store.
    assert!(nix(&format!("echo $6; echo {store}")).is_err());
}

#[test]
fn turned_off_from_inside() {
    let computer = Computer::new("");
    let (_preview, inbox) = computer.start();
    computer.tell("qemu", "turn-off");
    assert_eq!(end(&inbox).how, End::TurnedOff);
}

#[test]
fn a_crash_keeps_the_files() {
    let computer = Computer::new("");
    let (preview, inbox) = computer.start();
    let id = preview.kept().id().to_owned();
    std::fs::write(preview.kept().home().join("notes.txt"), "a note").unwrap();
    computer.tell("qemu", "crash");
    let ended = end(&inbox);
    let sentence = "The virtual machine has stopped working.";
    assert_eq!(ended.how, End::Crashed(sentence.into()));
    assert!(ended.said.contains("out of luck"), "{}", ended.said);
    drop(preview);

    // Also for somebody who comes later and knows nothing.
    let found = leftovers(&computer.places()).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].id(), id);
    assert_eq!(found[0].made_or_changed().unwrap()[0].path, "~/notes.txt");
}

#[test]
fn a_system_that_gives_up_says_why() {
    let computer = Computer::new("");
    let (_preview, inbox) = computer.start();
    computer.tell("qemu", "panic");
    let ended = end(&inbox);
    let sentence = "The system in the preview has stopped working.";
    assert_eq!(ended.how, End::Crashed(sentence.into()));
    assert!(ended.said.contains("Kernel panic"), "{}", ended.said);
    assert!(ended.said.len() < 100_000);
}

#[test]
fn a_system_that_ignores_the_power_button() {
    // And that never stops talking.
    let computer = Computer::new("deaf chatty");
    let (preview, _) = computer
        .start_with(Options {
            patience: Duration::from_millis(50),
            ..options()
        })
        .unwrap();
    assert_eq!(preview.close().how, End::Closed);
    let commands = computer.log("qemu.commands");
    assert!(
        commands.ends_with("system_powerdown {}\nquit {}\n"),
        "{commands}"
    );
}

#[test]
fn a_button_that_was_pressed_too_early_is_pressed_again() {
    let computer = Computer::new("asleep");
    let (preview, _) = computer.start();
    assert_eq!(preview.close().how, End::Closed);
    let commands = computer.log("qemu.commands");
    assert_eq!(commands.matches("system_powerdown").count(), 2);
    assert!(!commands.contains("quit"), "{commands}");
}

#[test]
fn a_machine_that_ignores_everything() {
    let computer = Computer::new("deaf frozen");
    let (preview, _) = computer.start();
    assert_eq!(preview.stop().how, End::Closed);
    assert_eq!(leftovers(&computer.places()).unwrap().len(), 0);
}

#[test]
fn without_network_it_goes_on_and_without_files_it_cannot() {
    let computer = Computer::new("");
    let (_preview, inbox) = computer.start();
    computer.tell("passt", "crash");
    assert_eq!(inbox.recv_timeout(SOON).unwrap(), News::NetworkLost);
    computer.tell("virtiofsd", "crash");
    let End::Crashed(why) = end(&inbox).how else {
        panic!();
    };
    assert!(why.contains("hands files"), "{why}");
}

#[test]
fn a_graphics_card_that_does_not_work_is_left_out() {
    let computer = Computer::new("no-card");
    let (preview, _) = computer
        .start_with(Options {
            graphics: Graphics::Card("/dev/dri/renderD7".into()),
            ..options()
        })
        .unwrap();
    assert_eq!(preview.facts().card, None);
    let log = computer.log("qemu");
    let card = log.find("virtio-gpu-gl-pci").unwrap();
    assert!(log.contains("dbus,p2p=yes,gl=on,rendernode=/dev/dri/renderD7"));
    assert!(log.rfind("virtio-gpu-pci").unwrap() > card);
}

#[test]
fn what_does_not_start_leaves_nothing_behind() {
    let computer = Computer::new("broken");
    let error = computer.start_with(options()).unwrap_err();
    assert!(error.to_string().contains("out of luck"), "{error}");
    assert_eq!(computer.previews(), 0);
    assert_eq!(
        std::fs::read_dir(computer.path("run/doma"))
            .unwrap()
            .count(),
        0
    );

    for missing in ["qemu", "passt", "bwrap"] {
        let computer = Computer::new("");
        std::fs::remove_file(computer.path(missing)).unwrap();
        let error = computer.start_with(options()).unwrap_err();
        assert_eq!(error.code(), "unavailable", "{error}");
        assert_eq!(computer.previews(), 0);
    }
}

#[test]
fn nothing_starts_while_a_private_file_is_lost() {
    let computer = Computer::new("");
    let film = computer.path("home/film");
    std::fs::rename(film.join("contract.pdf"), film.join("deal.pdf")).unwrap();
    let error = computer.start_with(options()).unwrap_err();
    assert!(error.to_string().contains("~/film/contract.pdf"), "{error}");
    assert_eq!(computer.previews(), 0);
    assert_eq!(computer.log("qemu"), "");
}

#[test]
fn a_window_reaches_the_machine() {
    let computer = Computer::new("");
    let (preview, _) = computer.start();
    let place = preview.display().unwrap().to_owned();
    // It can go away and come back.
    for _ in 0..2 {
        let window = UnixStream::connect(&place).unwrap();
        window.set_read_timeout(Some(SOON)).unwrap();
        let mut hello = [0; 16];
        let length = (&window).read(&mut hello).unwrap();
        assert_eq!(&hello[..length], b"this is QEMU");
    }
    let mode = std::fs::metadata(place.parent().unwrap())
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o700);
    preview.stop();
    assert!(!place.exists());
}

#[test]
fn nothing_outlives_the_program_that_started_it() {
    let computer = Computer::new("");
    let mut owner = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "--ignored", "--nocapture", "owner"])
        .env("OWNER", &computer.place)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(owner.stdout.take().unwrap()).lines();
    let id = lines
        .find_map(|line| {
            let line = line.unwrap();
            Some(line.split_once("the preview is ")?.1.to_owned())
        })
        .unwrap();
    owner.kill().unwrap();
    owner.wait().unwrap();

    // Whoever comes next finds the files, and by then the machine and its helpers are gone.
    let found = leftovers(&computer.places()).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].id(), id);
    found[0].clone().discard().unwrap();
    assert_eq!(
        std::fs::read_dir(computer.path("run/doma"))
            .unwrap()
            .count(),
        0
    );
}

/// The owner in the test above, in a process that can be killed.
#[test]
#[ignore = "started by another test"]
fn owner() {
    let Some(place) = std::env::var_os("OWNER") else {
        return;
    };
    let computer = Computer {
        place: place.into(),
        _folder: None,
    };
    let (preview, inbox) = computer.start();
    std::fs::write(preview.kept().home().join("notes.txt"), "a note").unwrap();
    println!("the preview is {}", preview.kept().id());
    end(&inbox);
}

// The stand-ins

#[test]
#[ignore = "started by the other tests"]
fn stand_in() {
    let Ok(role) = std::env::var("ROLE") else {
        return;
    };
    let log = PathBuf::from(std::env::var_os("LOG").unwrap());
    let arguments: Vec<String> = std::env::args()
        .skip_while(|word| word != "--")
        .skip(1)
        .collect();
    // At once, because two of them can start at the same time.
    note(&log, &role, &format!("== start\n{}", arguments.join("\n")));
    let behavior = std::env::var("BEHAVIOR").unwrap();
    match role.as_str() {
        "qemu" => qemu(&log, &arguments, &behavior),
        "bwrap" => bwrap(&log, &arguments),
        _ => helper(&log, &role, &arguments),
    }
}

fn note(log: &Path, name: &str, line: &str) {
    let mut file = File::options()
        .create(true)
        .append(true)
        .open(log.join(name))
        .unwrap();
    file.write_all(format!("{line}\n").as_bytes()).unwrap();
}

fn after<'a>(arguments: &'a [String], name: &str) -> &'a str {
    let place = arguments.iter().position(|word| word == name).unwrap();
    &arguments[place + 1]
}

/// A descriptor that Doma left open for this program.
fn inherited(number: &str) -> OwnedFd {
    // SAFETY: nothing else in this process knows about it.
    unsafe { OwnedFd::from_raw_fd(number.parse().unwrap()) }
}

/// Waits for what the test wants to happen.
fn orders(log: &Path, role: &str) -> String {
    std::fs::read_to_string(log.join(format!("{role}.do"))).unwrap()
}

fn bwrap(log: &Path, arguments: &[String]) {
    let mut text = String::new();
    File::from(inherited(after(arguments, "--args")))
        .read_to_string(&mut text)
        .unwrap();
    for word in text.split_terminator('\0') {
        note(log, "bwrap", word);
    }
    let place = arguments.iter().position(|word| word == "--").unwrap();
    let command = &arguments[place + 1..];
    panic!("{}", Command::new(&command[0]).args(&command[1..]).exec());
}

/// virtiofsd or passt: serves whoever is on the other side until they go away.
fn helper(log: &Path, role: &str, arguments: &[String]) {
    let socket = inherited(after(arguments, "--fd"));
    let mut other = match role {
        "virtiofsd" => UnixListener::from(socket).accept().unwrap().0,
        _ => UnixStream::from(socket),
    };
    let (log, name) = (log.to_owned(), role.to_owned());
    std::thread::spawn(move || {
        orders(&log, &name);
        std::process::exit(1);
    });
    _ = other.read_to_end(&mut Vec::new());
    std::process::exit(0);
}

fn qemu(log: &Path, arguments: &[String], behavior: &str) {
    let is = |what: &str| behavior.split(' ').any(|word| word == what);
    let card = arguments
        .iter()
        .any(|word| word.starts_with("virtio-gpu-gl-pci"));
    if is("broken") || is("no-card") && card {
        eprintln!("qemu: out of luck");
        std::process::exit(1);
    }
    let socket = |name: &str| {
        let start = format!("socket,id={name},fd=");
        let found = arguments.iter().find_map(|word| word.strip_prefix(&start));
        UnixStream::from(inherited(found.unwrap()))
    };
    let (control, console) = (socket("control"), socket("console"));
    let say = |line: Value| {
        _ = (&control).write_all(format!("{line}\r\n").as_bytes());
    };
    let off = |reason: &str| {
        let guest = reason.starts_with("guest");
        say(json!({"event": "SHUTDOWN", "data": {"guest": guest, "reason": reason}}));
        std::process::exit(0);
    };
    say(json!({"QMP": {"version": {}, "capabilities": ["oob"]}}));
    std::thread::scope(|scope| {
        scope.spawn(|| {
            match orders(log, "qemu").trim() {
                "turn-off" => off("guest-shutdown"),
                "crash" => {
                    eprintln!("qemu: out of luck");
                    std::process::abort();
                }
                "panic" => {
                    _ = (&console).write_all(&vec![b'.'; 300_000]);
                    _ = (&console).write_all(b"\x1b[31mKernel panic - not syncing\r\n");
                    say(json!({"event": "GUEST_PANICKED", "data": {"action": "poweroff"}}));
                    off("guest-panic");
                }
                other => panic!("{other}"),
            };
        });
        if is("chatty") {
            let mut console = console.try_clone().unwrap();
            scope.spawn(move || while console.write_all(b"and another thing\n").is_ok() {});
        }
        let mut window = None;
        let mut asleep = is("asleep");
        loop {
            let mut text = [0; 4096];
            let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(4))];
            let mut along = RecvAncillaryBuffer::new(&mut space);
            let mut into = [IoSliceMut::new(&mut text)];
            let got = recvmsg(&control, &mut into, &mut along, RecvFlags::empty()).unwrap();
            if got.bytes == 0 {
                std::process::exit(0);
            }
            for message in along.drain() {
                if let RecvAncillaryMessage::ScmRights(mut sockets) = message {
                    window = sockets.next().map(UnixStream::from);
                }
            }
            let command: Value = serde_json::from_slice(&text[..got.bytes]).unwrap();
            let name = command["execute"].as_str().unwrap();
            note(
                log,
                "qemu.commands",
                &format!("{name} {}", command["arguments"]),
            );
            if is("frozen") && name != "qmp_capabilities" {
                continue;
            }
            if name == "add_client" {
                window.take().unwrap().write_all(b"this is QEMU").unwrap();
            }
            say(json!({"return": {}, "id": command["id"]}));
            match name {
                "system_powerdown" if asleep => asleep = false,
                "system_powerdown" if !is("deaf") => off("guest-shutdown"),
                "quit" => off("host-qmp-quit"),
                _ => {}
            }
        }
    });
}
