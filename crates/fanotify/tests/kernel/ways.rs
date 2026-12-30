//! Every way to a file that somebody might try.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::unix::net::UnixListener;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command};

use doma_fanotify::Answer;

use crate::common::{AMBER, Guard, Home, SECRET, drives, opens, run, sort};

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
    add("by its name", "plain", home.ssh.join("id"), vec![]);
    add(
        "in a folder below",
        "plain",
        home.ssh.join("below/id"),
        vec![],
    );
    add("to write", "write", home.ssh.join("id"), vec![]);
    add(
        "in persistent storage",
        "plain",
        home.kept.join("id"),
        vec![],
    );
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
    add(
        "a new link",
        "link-made-now",
        home.kept.join("id"),
        beside(),
    );
    add(
        "a new link from the home folder",
        "link-made-now",
        home.ssh.join("id"),
        beside(),
    );
    add(
        "moved away from the home folder",
        "moved",
        home.ssh.join("id"),
        beside(),
    );
    add("a symbolic link", "symlink", home.ssh.join("id"), beside());
    add("moved away first", "moved", home.kept.join("id"), beside());
    add(
        "its folder moved away",
        "folder-moved",
        home.kept.join("id"),
        beside(),
    );
    add(
        "the folder below moved away",
        "folder-moved",
        home.kept.join("below/id"),
        beside(),
    );
    add(
        "from its folder",
        "working-folder",
        home.ssh.join("id"),
        vec![],
    );
    add("/proc/PID/root", "proc-root", home.ssh.join("id"), vec![]);
    add(
        "O_PATH, then /proc/self/fd",
        "o-path",
        home.ssh.join("id"),
        vec![],
    );
    let holder = PathBuf::from(holder.id().to_string());
    add(
        "/proc/PID/fd of an older opening",
        "their-descriptor",
        home.kept.join("id"),
        vec![holder],
    );
    add("into memory", "map", home.ssh.join("id"), vec![]);
    add(
        "a copy that shares its blocks",
        "reflink",
        home.kept.join("id"),
        beside(),
    );
    add("running it", "run", home.ssh.join("program"), vec![]);
    add("io_uring", "ring", home.ssh.join("id"), vec![]);
    add(
        "io_uring, later",
        "ring-in-the-background",
        home.ssh.join("id"),
        vec![],
    );
    add(
        "bound to a new place in a room",
        "bind-in-room",
        home.ssh.join("id"),
        vec![],
    );
    add(
        "overlayfs in a room",
        "overlay-in-room",
        home.ssh.join("id"),
        vec![],
    );
    add(
        "overlayfs that copies up",
        "overlay-copies-up",
        home.ssh.join("id"),
        vec![],
    );
    add(
        "overlayfs of the folder above",
        "overlay-from-above",
        home.kept.join("id"),
        vec![],
    );
    add(
        "covered in a room",
        "covered-in-room",
        home.ssh.join("id"),
        vec![],
    );
    add(
        "by its number, as the owner",
        "handle",
        home.kept.join("id"),
        vec![],
    );
    add("listing the folder", "list", home.ssh.join("id"), vec![]);
    add("a socket", "connect", home.kept.join("socket"), vec![]);
    add("its size", "look", home.ssh.join("id"), vec![]);
    add("a new file", "create", home.ssh.join("new"), vec![]);
    add("emptying it", "empty", home.ssh.join("below/other"), vec![]);
    add(
        "deleting it",
        "delete",
        home.ssh.join("below/other"),
        vec![],
    );
    ways.push(Way {
        name: "by its number, as root",
        way: "handle",
        user: 0,
        file: home.kept.join("id"),
        more: vec![],
    });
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
        let mut holder = Command::new("sleep")
            .arg("infinity")
            .stdin(File::open(home.kept.join("id")).unwrap())
            .uid(AMBER)
            .gid(AMBER)
            .spawn()
            .unwrap();
        let ways = ways(&home, &holder);
        let try_all = || -> Vec<Result<String, String>> {
            fs::write(home.kept.join("below/other"), SECRET).unwrap();
            run(
                "chown",
                &["1000", home.kept.join("below/other").to_str().unwrap()],
            );
            ways.iter()
                .map(|way| {
                    let more: Vec<_> = way.more.iter().map(PathBuf::as_path).collect();
                    opens(way.user, way.way, &way.file, &more)
                })
                .collect()
        };
        let before = try_all();
        let mut earlier = File::open(home.ssh.join("id")).unwrap();
        fs::remove_file(home.ssh.join("new")).unwrap();
        let guard = Guard::start(|_| Answer::Refuse);
        let marked = guard.protect(&home.ssh);
        let after = try_all();
        println!("\n{}: {marked:?}", sort(&drive));
        for ((way, before), after) in ways.iter().zip(before).zip(after) {
            println!("  {:34} {:44} {:?}", way.name, format!("{before:?}"), after);
            // The kernel asks nobody about these, because nothing is opened.
            let unasked = ["a socket", "its size", "emptying it", "deleting it"];
            assert_eq!(after.is_ok(), unasked.contains(&way.name), "{}", way.name);
        }
        println!(
            "  a new file is there: {:?}",
            fs::metadata(home.ssh.join("new")).map(|new| new.len())
        );
        let mut text = String::new();
        println!(
            "  an opening from before: {:?} {text}",
            earlier.read_to_string(&mut text)
        );
        println!("  asked {} times", guard.asked.lock().unwrap().len());
        drop(guard);
        // Without the guard, everything is as before.
        assert_eq!(
            opens(AMBER, "plain", &home.ssh.join("id"), &[]).unwrap(),
            SECRET
        );
        holder.kill().unwrap();
        holder.wait().unwrap();
    }
}
