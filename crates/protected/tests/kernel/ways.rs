//! Every way to a protected file that somebody might try.

use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixListener;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use doma_protected::{Hook, Protection, with_other_names};

use crate::common::{AMBER, Home, SECRET, drives, opens, program, run, sort};

struct Way {
    name: &'static str,
    way: &'static str,
    user: u32,
    file: PathBuf,
    more: Vec<PathBuf>,
}

fn ways(home: &Home, holder: &Child) -> Vec<Way> {
    let beside = || vec![home.beside.clone()];
    let mut ways = Vec::new();
    let mut add = |name, way, file: PathBuf, more: Vec<PathBuf>| {
        ways.push(Way {
            name,
            way,
            user: AMBER,
            file,
            more,
        });
    };
    let (shown, kept) = (
        |name: &str| home.ssh.join(name),
        |name: &str| home.kept.join(name),
    );
    add("by its name", "plain", shown("id"), vec![]);
    add("in a folder below", "plain", shown("below/id"), vec![]);
    add("to write", "write", shown("id"), vec![]);
    add("in persistent storage", "plain", kept("id"), vec![]);
    add(
        "through the whole drive",
        "plain",
        home.whole().join("id"),
        vec![],
    );
    add(
        "a link from before",
        "plain",
        home.beside.join("old-link"),
        vec![],
    );
    add("a new link", "link-made-now", kept("id"), beside());
    add("a symbolic link", "symlink", shown("id"), beside());
    add("moved away first", "moved", kept("id"), beside());
    add(
        "its folder moved away",
        "folder-moved",
        kept("id"),
        beside(),
    );
    add(
        "the folder below moved away",
        "folder-moved",
        kept("below/id"),
        beside(),
    );
    add("from its folder", "working-folder", shown("id"), vec![]);
    add("/proc/PID/root", "proc-root", shown("id"), vec![]);
    add("O_PATH, then /proc/self/fd", "o-path", shown("id"), vec![]);
    let holder = PathBuf::from(holder.id().to_string());
    add(
        "/proc/PID/fd of an older opening",
        "their-descriptor",
        kept("held"),
        vec![holder],
    );
    add("into memory", "map", shown("id"), vec![]);
    add(
        "a copy that shares its blocks",
        "reflink",
        kept("id"),
        beside(),
    );
    add("running it", "run", shown("program"), vec![]);
    add("io_uring", "ring", shown("id"), vec![]);
    add(
        "io_uring, later",
        "ring-in-the-background",
        shown("id"),
        vec![],
    );
    add(
        "bound to a new place in a room",
        "bind-in-room",
        shown("id"),
        vec![],
    );
    add(
        "overlayfs in a room",
        "overlay-in-room",
        shown("id"),
        vec![],
    );
    add(
        "overlayfs that copies up",
        "overlay-copies-up",
        shown("id"),
        vec![],
    );
    add(
        "overlayfs of the folder above",
        "overlay-from-above",
        kept("id"),
        vec![],
    );
    add("covered in a room", "covered-in-room", shown("id"), vec![]);
    add("listing the folder", "list", shown("id"), vec![]);
    add("a socket", "connect", kept("socket"), vec![]);
    add("a new file", "create", shown("new"), vec![]);
    add("another file in its place", "replace", kept("id"), beside());
    add("emptying it", "empty", shown("below/other"), vec![]);
    add("deleting it", "delete", shown("below/other"), vec![]);
    ways
}

#[test]
#[ignore = "runs only in doma-small-vm"]
fn every_way_to_a_file() {
    for drive in drives() {
        let home = Home::new(&drive, "ways");
        fs::hard_link(home.kept.join("id"), home.beside.join("old-link")).unwrap();
        let listener = UnixListener::bind(home.kept.join("socket")).unwrap();
        run(
            "chown",
            &["1000", home.kept.join("socket").to_str().unwrap()],
        );
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                _ = stream.unwrap().write_all(SECRET.as_bytes());
            }
        });
        fs::write(home.kept.join("held"), SECRET).unwrap();
        let mut holder = Command::new("sleep")
            .arg("infinity")
            .stdin(File::open(home.kept.join("held")).unwrap())
            .uid(AMBER)
            .gid(AMBER)
            .spawn()
            .unwrap();
        let ways = ways(&home, &holder);
        let other = home.kept.join("below/other");
        let try_it = |way: &Way| {
            let more: Vec<_> = way.more.iter().map(PathBuf::as_path).collect();
            opens(way.user, way.way, &way.file, &more)
        };
        let again = || {
            for (file, text) in [(&other, SECRET), (&home.kept.join("id"), SECRET)] {
                fs::write(file, text).unwrap();
                run("chown", &["1000", file.to_str().unwrap()]);
            }
        };
        again();
        // Without a reason, a way that never works would count as closed.
        for way in ways
            .iter()
            .filter(|way| way.way != "reflink" || sort(&drive) == "btrfs")
        {
            assert!(try_it(way).is_ok(), "{}: {:?}", way.name, try_it(way));
        }
        again();
        fs::remove_file(home.ssh.join("new")).unwrap();

        let mut protection = Protection::start().expect("no protection");
        let linked = with_other_names(&home.ssh).unwrap();
        // The file that was put in its place has no other name.
        fs::remove_file(home.beside.join("old-link")).unwrap();
        fs::hard_link(home.kept.join("id"), home.beside.join("old-link")).unwrap();
        assert_eq!(linked, Vec::<PathBuf>::new());
        assert_eq!(with_other_names(&home.ssh).unwrap(), [home.ssh.join("id")]);
        protection.protect(&home.ssh, 7, true).unwrap();
        protection.protect(&home.ssh.join("id"), 7, true).unwrap();
        let mut refusals = protection.refusals().unwrap();
        println!("\n{}", sort(&drive));
        let mut open = Vec::new();
        for way in &ways {
            let said = try_it(way);
            let notes = refusals.read();
            let first = notes.first().map(|note| {
                assert_eq!(note.thing, 7, "{note:?}");
                assert!(
                    note.processes
                        .iter()
                        .any(|one| one.id == std::process::id() as i32)
                );
                format!(
                    "{:?} of {:?} by {}",
                    note.what, note.file, note.processes[0].name
                )
            });
            println!(
                "  {:34} {:44} {}",
                way.name,
                format!("{said:?}"),
                first.unwrap_or_default()
            );
            if said.is_ok() || notes.is_empty() {
                open.push(way.name);
            }
        }
        assert_eq!(open, Vec::<&str>::new());
        assert!(!home.kept.join("new").exists());
        assert_eq!(fs::read_to_string(&other).unwrap(), SECRET);
        // What only looks, and root, go on as before. So does everything else.
        assert_eq!(
            opens(AMBER, "look", &home.ssh.join("id"), &[]).unwrap(),
            "14 bytes"
        );
        assert_eq!(
            opens(0, "handle", &home.kept.join("id"), &[]).unwrap(),
            SECRET
        );
        assert_eq!(
            opens(AMBER, "create", &home.beside.join("new"), &[]).unwrap(),
            "made"
        );
        assert!(refusals.read().is_empty());
        drop(refusals);
        protection.unprotect(&home.ssh).unwrap();
        assert_eq!(
            opens(AMBER, "plain", &home.ssh.join("below/id"), &[]).unwrap(),
            SECRET
        );
        assert!(opens(AMBER, "plain", &home.ssh.join("id"), &[]).is_err());
        drop(protection);
        assert_eq!(
            opens(AMBER, "plain", &home.ssh.join("id"), &[]).unwrap(),
            SECRET
        );
        holder.kill().unwrap();
        holder.wait().unwrap();
    }
}

/// Somebody waits for a file that is about to be made, and is quicker than everybody else.
#[test]
#[ignore = "runs only in doma-small-vm"]
fn a_new_file_is_protected_at_once() {
    for drive in drives() {
        let home = Home::new(&drive, "new");
        let mut protection = Protection::start().unwrap();
        protection.protect(&home.ssh, 1, false).unwrap();
        let end = home.beside.join("end");
        let mut racer = Command::new(program("opens"))
            .arg("race")
            .arg(home.kept.join("race"))
            .arg(&home.beside)
            .arg(&end)
            .uid(AMBER)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut said = BufReader::new(racer.stdout.take().unwrap());
        said.read_line(&mut String::new()).unwrap();
        for time in 1..=500 {
            // It is made elsewhere and moved, or made in there.
            let file = home.kept.join(format!("race.{time}"));
            if time % 2 == 0 {
                let other = home.persistent.join("other");
                fs::write(&other, SECRET).unwrap();
                fs::rename(&other, &file).unwrap();
            } else {
                fs::write(&file, SECRET).unwrap();
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        fs::write(&end, "").unwrap();
        let mut won = String::new();
        said.read_to_string(&mut won).unwrap();
        racer.wait().unwrap();
        println!(
            "\n{}: somebody who waited for 500 new files opened {}",
            sort(&drive),
            won.trim()
        );
        // It never got past the first one.
        assert_eq!(won.trim(), "0 of 0");
        // Folders in folders, and what comes from elsewhere.
        fs::create_dir_all(home.kept.join("a/b/c")).unwrap();
        fs::write(home.kept.join("a/b/c/id"), SECRET).unwrap();
        assert!(opens(AMBER, "plain", &home.kept.join("a/b/c/id"), &[]).is_err());
    }
}

/// The end of what is looked at.
#[test]
#[ignore = "runs only in doma-small-vm"]
fn very_deep_folders() {
    let Some(drive) = drives().into_iter().next() else {
        return;
    };
    let home = Home::new(&drive, "deep");
    let mut protection = Protection::start().unwrap();
    protection.protect(&home.ssh, 1, false).unwrap();
    let below = |folders: usize| {
        let folder = home.kept.join(vec!["a"; folders].join("/"));
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("id"), SECRET).unwrap();
        opens(AMBER, "plain", &folder.join("id"), &[])
    };
    // The file itself is one step, and the protected folder another.
    assert!(below(doma_protected::DEEP - 2).is_err());
    assert_eq!(below(doma_protected::DEEP - 1).unwrap(), SECRET);
    // Nobody but root or an allowed program can make such a folder in there, or move something.
    assert!(opens(AMBER, "folder", &home.ssh.join("mine"), &[]).is_err());
    let note = protection.refusals().unwrap().read().pop().unwrap();
    assert_eq!(
        (note.what, note.file.as_path()),
        (Hook::CreateFolder, Path::new("mine"))
    );
}
