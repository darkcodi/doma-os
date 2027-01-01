//! Names that stay open, folders that keep their names, and places in the kernel's memory that somebody else gets.

use std::fs::{self, File};
use std::os::fd::AsFd;
use std::os::unix::fs::chown;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use doma_protected::{EVERYTHING, Hook, Protection, Reach};

use crate::common::{AMBER, Home, SECRET, drives, opens, program, run, shell};

/// As they are for SSH keys.
const OPEN: [&str; 7] = [
    "config*",
    ".config.sw*",
    "known_hosts*",
    "*.pub",
    "*sock",
    "rc",
    "agent.env",
];

#[test]
#[ignore = "runs only in doma-small-vm"]
fn the_settings_beside_a_key_stay_open() {
    for drive in drives() {
        let home = Home::new(&drive, "names");
        let ssh = home.ssh.to_str().unwrap();
        let mut protection = Protection::start().unwrap();
        for pattern in OPEN {
            protection.leave_open(1, pattern).unwrap();
        }
        for odd in ["", "*", "a*b", "*abcde", &"a".repeat(60)] {
            assert!(protection.leave_open(1, odd).is_err(), "{odd}");
        }
        protection.protect(&home.ssh, 1, true).unwrap();
        for open in [
            "config",
            "config.d",
            "config~",
            ".config.swp",
            "known_hosts.old",
            "id.pub",
            ".pub",
            "rc",
            "agent.env",
            "ssh_auth_sock",
            &format!("config{}", "x".repeat(100)),
        ] {
            let line = format!("cd {ssh} && echo x > '{open}' && cat '{open}' && rm '{open}'");
            assert_eq!(shell(&line).as_deref(), Ok("x"), "{open}");
        }
        for closed in [
            "id2",
            "pub",
            "id.pub.old",
            "my-config",
            "rc2",
            "r",
            "agent.en",
            "agent.env2",
            "sock2",
            "known",
            "conf",
        ] {
            let said = shell(&format!("cd {ssh} && echo x > '{closed}'"));
            assert!(said.is_err() && !home.ssh.join(closed).exists(), "{closed}");
        }
        // As an editor does it, and everything in an open folder.
        let line = format!(
            "cd {ssh} && echo a > config && echo b > .config.swp && mv .config.swp config && cat config \
             && mkdir config.d && mkdir config.d/more && echo c > config.d/more/work && cat config.d/more/work \
             && mv config.d/more/work config.work && ln config.work config.again && ls id"
        );
        assert_eq!(shell(&line).as_deref(), Ok("b\nc\nid"));
        // A key gets no name that is open, and an open one doesn't take its place.
        for line in [
            "mv id id.pub",
            "ln id id.pub",
            "ln id config.id",
            "mv below config.below",
            "mv config id",
            "cat below/id",
        ] {
            assert!(shell(&format!("cd {ssh} && {line}")).is_err(), "{line}");
        }
        assert_eq!(fs::read_to_string(home.ssh.join("id")).unwrap(), SECRET);
        // Another thing has none of these names.
        protection.protect(&home.ssh, 2, true).unwrap();
        assert!(shell(&format!("cat {ssh}/config")).is_err());
        protection.forget(2).unwrap();
        assert!(shell(&format!("cat {ssh}/config {ssh}/id")).is_ok());
        protection.forget(1).unwrap();
        protection.protect(&home.ssh, 1, true).unwrap();
        assert!(shell(&format!("cat {ssh}/config")).is_err());
    }
}

/// A program that may open one thing mustn't put something into another one.
#[test]
#[ignore = "runs only in doma-small-vm"]
fn both_names_of_a_file_count() {
    let Some(drive) = drives().into_iter().next() else {
        return;
    };
    let home = Home::new(&drive, "both");
    let mut protection = Protection::start().unwrap();
    protection.protect(&home.ssh, 1, false).unwrap();
    protection.protect(&home.beside, 2, false).unwrap();
    protection.allow(&program("opens"), 2, None, false).unwrap();
    let mut accesses = protection.accesses().unwrap();
    let mine = home.beside.join("mine");
    assert_eq!(opens(AMBER, "create", &mine, &[]).unwrap(), "made");
    assert!(
        accesses
            .read()
            .iter()
            .any(|one| one.note.what == Hook::Create)
    );
    // From the folder that it may open into the other one, and the other way round.
    for (from, to) in [
        (&mine, home.kept.join("id")),
        (&home.kept.join("id"), mine.clone()),
    ] {
        for way in ["rename-to", "link-to"] {
            let said = opens(AMBER, way, from, &[&to]);
            assert!(said.is_err(), "{way} {from:?}: {said:?}");
        }
    }
    assert_eq!(fs::read_to_string(home.kept.join("id")).unwrap(), SECRET);
    assert!(accesses.read().is_empty(), "both names must pass first");
    let next = home.beside.join("next");
    opens(AMBER, "rename-to", &mine, &[&next]).unwrap();
    let names = accesses
        .read()
        .into_iter()
        .filter(|one| one.note.what == Hook::Rename)
        .map(|one| one.note.file)
        .collect::<Vec<_>>();
    assert_eq!(names, [Path::new("mine"), Path::new("next")]);
}

#[test]
#[ignore = "runs only in doma-small-vm"]
fn a_folder_with_something_protected_keeps_its_name() {
    for drive in drives() {
        let home = Home::new(&drive, "above");
        let amber = home.persistent.join("home/amber");
        let line = |line: &str| shell(&format!("cd {} && {line}", amber.display()));
        line("mkdir -p settings/gh papers/taxes && echo x > settings/gh/hosts && echo x > papers/taxes/a").unwrap();
        let mut protection = Protection::start().unwrap();
        protection
            .protect(&amber.join("settings/gh"), 1, false)
            .unwrap();
        protection
            .protect(&amber.join("papers/taxes"), 2, false)
            .unwrap();
        let settings = File::open(amber.join("settings")).unwrap();
        let papers = File::open(amber.join("papers")).unwrap();
        protection.keep_name(settings.as_fd(), 1, true).unwrap();
        protection.keep_name(papers.as_fd(), 2, false).unwrap();
        let mut refusals = protection.refusals().unwrap();
        for refused in [
            "mv settings other",
            "mv papers other",
            "mv settings/gh other",
        ] {
            assert!(line(refused).is_err(), "{refused}");
            let notes = refusals.read();
            assert!(
                notes.iter().any(|note| note.what == Hook::Rename),
                "{refused}: {notes:?}"
            );
        }
        line("echo y > settings/other && mv settings/other settings/more && mkdir a && mv a b")
            .unwrap();
        // Whoever may open the one below it, such as Explorer, may rename the one of the owner.
        protection.guard(&program("opens"), false).unwrap();
        for thing in [1, 2] {
            protection
                .allow(&program("opens"), thing, None, false)
                .unwrap();
        }
        let moves =
            |name: &str| opens(AMBER, "rename-to", &amber.join(name), &[&amber.join("new")]);
        assert!(moves("settings").is_err());
        assert_eq!(moves("papers").unwrap(), "done");
        protection.forget(1).unwrap();
        line("mv settings other").unwrap();
    }
}

/// Two lists have something in one folder, and the first one ends. The guard gives the folder to the other one before that, under a number that
/// nobody is allowed.
#[test]
#[ignore = "runs only in doma-small-vm"]
fn a_folder_goes_from_one_list_to_another() {
    for drive in drives() {
        let home = Home::new(&drive, "lists");
        let amber = home.persistent.join("home/amber");
        let line = |line: &str| shell(&format!("cd {} && {line}", amber.display()));
        line("mkdir -p settings/gh settings/chrome").unwrap();
        let mut protection = Protection::start().unwrap();
        for (name, thing) in [("gh", 1), ("chrome", 3)] {
            let place = amber.join("settings").join(name);
            protection.protect(&place, thing, false).unwrap();
        }
        let settings = File::open(amber.join("settings")).unwrap();
        protection.guard(&program("opens"), false).unwrap();
        protection.allow(&program("opens"), 3, None, false).unwrap();
        let moves = || {
            let (from, to) = (amber.join("settings"), amber.join("new"));
            opens(AMBER, "rename-to", &from, &[&to])
        };
        protection.keep_name(settings.as_fd(), 2, true).unwrap();
        assert!(line("mv settings other").is_err() && moves().is_err());
        protection.keep_name(settings.as_fd(), 4, false).unwrap();
        for thing in [1, 2] {
            protection.forget(thing).unwrap();
        }
        assert!(line("mv settings other").is_err());
        // It may open what is in `chrome`, and that is all.
        assert!(moves().is_err());
        protection.forget(4).unwrap();
        line("mv settings other").unwrap();
    }
}

/// The kernel gives the place of a folder that is gone to another one.
#[test]
#[ignore = "runs only in doma-small-vm"]
fn a_deleted_folder_protects_nothing_else() {
    for drive in drives() {
        let home = Home::new(&drive, "gone");
        let mut protection = Protection::start().unwrap();
        for round in 0..20 {
            let gone = home.beside.join(format!("gone-{round}"));
            fs::create_dir(&gone).unwrap();
            let above = File::open(&gone).unwrap();
            fs::create_dir(gone.join("in")).unwrap();
            protection.protect(&gone.join("in"), 7, false).unwrap();
            protection.keep_name(above.as_fd(), 7, true).unwrap();
            fs::remove_dir_all(&gone).unwrap();
        }
        assert!(protection.changed().some);
        // The kernel gives their places back a moment later.
        std::thread::sleep(Duration::from_secs(1));
        assert_eq!(protection.counts(), [0; 4]);
        let others = home.beside.join("others");
        for at in 0..3000 {
            let other = others.join(at.to_string());
            fs::create_dir_all(&other).unwrap();
            chown(&other, Some(AMBER), Some(AMBER)).unwrap();
        }
        chown(&others, Some(AMBER), Some(AMBER)).unwrap();
        let line = format!(
            "cd {} && for d in *; do ( : > $d/f ) 2>/dev/null || echo $d; done",
            others.display()
        );
        assert_eq!(shell(&line).as_deref(), Ok(""));
    }
}

/// A watch doesn't hold a drive.
#[test]
#[ignore = "runs only in doma-small-vm"]
fn a_drive_can_be_taken_out() {
    let mut protection = Protection::start().unwrap();
    fs::create_dir_all("/run/usb").unwrap();
    // What is in memory alone, and a real one that is somewhere else at first.
    let mounts = fs::read_to_string("/proc/self/mounts").unwrap();
    let real = mounts
        .lines()
        .find_map(|line| line.split_once(" /drives/ext4 "));
    let mut drives = vec![["-t", "tmpfs", "usb"]];
    if let Some((device, _)) = real {
        run("umount", &["/drives/ext4"]);
        drives.push(["-t", "ext4", device]);
    }
    for drive in &drives {
        for _ in 0..3 {
            run("mount", &[drive[0], drive[1], drive[2], "/run/usb"]);
            fs::create_dir_all("/run/usb/taxes").unwrap();
            fs::write("/run/usb/taxes/a", SECRET).unwrap();
            run("chown", &["-R", "1000:1000", "/run/usb/taxes"]);
            let folder = File::open("/run/usb/taxes").unwrap();
            protection.protect_held(folder.as_fd(), 3, false).unwrap();
            drop(folder);
            assert!(shell("cat /run/usb/taxes/a").is_err());
            run("umount", &["/run/usb"]);
            assert!(protection.changed().drive);
            let end = Instant::now() + Duration::from_secs(5);
            while protection.counts()[0] != 0 {
                assert!(Instant::now() < end, "it still counts");
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
    if let Some((device, _)) = real {
        run("mount", &["-t", "ext4", device, "/drives/ext4"]);
    }
}

/// Everything for a process alone, as Explorer has it.
#[test]
#[ignore = "runs only in doma-small-vm"]
fn a_process_without_what_it_starts() {
    let Some(drive) = drives().into_iter().next() else {
        return;
    };
    let home = Home::new(&drive, "itself");
    let file = home.ssh.join("id");
    let mut protection = Protection::start().unwrap();
    protection.protect(&home.ssh, 1, false).unwrap();
    protection.guard(&program("opens"), false).unwrap();
    let mut refusals = protection.refusals().unwrap();
    // `opens` waits for the end of its input, then reads the file itself, then starts itself, then a shell, and a shell with itself.
    for (reach, wanted) in [
        (None, "no no no no"),
        (Some(Reach::Itself), "yes no no no"),
        (Some(Reach::Copies), "yes yes no no"),
        (Some(Reach::Family), "yes yes yes yes"),
    ] {
        for thing in [1, EVERYTHING] {
            use std::io::{Read, Write};
            use std::os::unix::process::CommandExt;
            use std::process::Stdio;
            let mut child = Command::new(program("opens"))
                .arg("family")
                .arg(&file)
                .uid(AMBER)
                .gid(AMBER)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let (mut input, mut output) =
                (child.stdin.take().unwrap(), child.stdout.take().unwrap());
            // It is refused once, and so there is a note with its beginning.
            output.read_exact(&mut [0]).unwrap();
            let note = refusals.read().pop().unwrap();
            assert_eq!(note.processes[0].id, child.id() as i32);
            if let Some(reach) = reach {
                protection
                    .allow_process(&note.processes[0], thing, None, reach)
                    .unwrap();
            }
            input.write_all(b"!").unwrap();
            let mut said = String::new();
            output.read_to_string(&mut said).unwrap();
            child.wait().unwrap();
            // For everything, somebody further down never counts.
            let wanted = match (reach, thing) {
                (Some(Reach::Family), EVERYTHING) => "yes yes yes no",
                _ => wanted,
            };
            assert_eq!(said.trim(), wanted, "{reach:?} {thing}");
            refusals.read();
        }
    }
}
