//! **Keep after restart** and **Stop keeping**, as docs/ARCHITECTURE.md, docs/PROFILES.md and tests 2 and 15 in
//! docs/TESTING.md promise them.

mod common;

use common::{path, tree, world};
use doma_folder_helper::error::Code;
use doma_folder_helper::job::{Cancel, Phase, Quiet, Report, Step, Steps, Why};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::process::{Command, Stdio};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[test]
fn kept_and_temporary() {
    // Acceptance test 2.
    world("kept_and_temporary", |w| {
        w.put("~/Sample/Projects/film.txt", "scene 1");
        w.put("~/Scratch/note", "gone soon");
        w.keep("~/Sample").unwrap();
        w.assert_tidy();
        assert_eq!(w.read("~/Sample/Projects/film.txt"), "scene 1");
        w.put("~/Sample/later", "after it was kept");
        w.reboot();
        assert_eq!(w.read("~/Sample/Projects/film.txt"), "scene 1");
        assert_eq!(w.read("~/Sample/later"), "after it was kept");
        assert!(!w.exists("~/Scratch"));
        assert_eq!(w.list(), ["~/Sample"]);
        // And again: the second restart has nothing to do with the move any more.
        w.reboot();
        assert_eq!(w.read("~/Sample/Projects/film.txt"), "scene 1");
        w.assert_tidy();
    });
}

#[test]
fn nothing_about_a_file_changes() {
    world("nothing_about_a_file_changes", |w| {
        w.put("~/Sample/a", "a");
        w.put("~/Sample/run.sh", "#!/bin/sh");
        w.put("~/Sample/deep/er/b", vec![1; 5 << 20]);
        fs::hard_link(w.at("~/Sample/a"), w.at("~/Sample/deep/a again")).unwrap();
        symlink("/etc/passwd", w.at("~/Sample/link")).unwrap();
        w.give(&w.at("~/Sample/link"));
        let mode = |p: &str, mode| {
            fs::set_permissions(w.at(p), fs::Permissions::from_mode(mode)).unwrap();
        };
        mode("~/Sample/run.sh", 0o4755);
        mode("~/Sample/deep", 0o3775);
        mode("~/Sample", 0o700);
        if w.real {
            // Files of other people stay theirs, and an access list goes along.
            std::os::unix::fs::chown(w.at("~/Sample/deep/er/b"), Some(5), Some(7)).unwrap();
            let set = Command::new("setfacl")
                .args(["-m", "u:1001:rwx,d:u:1001:r"])
                .arg(w.at("~/Sample/deep/er"))
                .status();
            assert!(set.unwrap().success());
        }
        let old = std::time::UNIX_EPOCH + Duration::new(981_173_106, 5);
        for p in [
            "~/Sample/a",
            "~/Sample/deep/er",
            "~/Sample/deep",
            "~/Sample",
        ] {
            fs::File::open(w.at(p)).unwrap().set_modified(old).unwrap();
        }
        let list = |p: &str| {
            let output = Command::new("getfacl").args(["-cpn"]).arg(w.at(p)).output();
            String::from_utf8(output.unwrap().stdout).unwrap()
        };
        let before = (tree(&w.at("~/Sample")), list("~/Sample/deep/er"));
        let top = fs::metadata(w.at("~/Sample")).unwrap();

        w.keep("~/Sample").unwrap();
        w.reboot();

        assert_eq!((tree(&w.at("~/Sample")), list("~/Sample/deep/er")), before);
        let now = fs::metadata(w.at("~/Sample")).unwrap();
        assert_eq!(
            (now.mode(), now.uid(), now.modified().unwrap()),
            (top.mode(), top.uid(), top.modified().unwrap())
        );
        assert_eq!(
            fs::metadata(w.at("~/Sample/a")).unwrap().ino(),
            fs::metadata(w.at("~/Sample/deep/a again")).unwrap().ino()
        );
    });
}

#[test]
fn asking_again_and_inherited_folders_change_nothing() {
    world("asking_again_and_inherited_folders_change_nothing", |w| {
        w.put("~/Sample/Projects/a", "a");
        w.keep("~/Sample").unwrap();
        w.keep("~/Sample").unwrap();
        w.keep("~/Sample/Projects").unwrap();
        assert_eq!(w.list(), ["~/Sample"]);
        let e = w
            .helper()
            .stop_keeping(&w.person, &path("~/Sample/Projects"))
            .unwrap_err();
        assert_eq!(e.code, Code::Refused);
        assert_eq!(
            e.message,
            "~/Sample/Projects is kept with ~/Sample. Stop keeping ~/Sample, or leave it."
        );
    });
}

#[test]
fn a_parent_of_a_kept_folder() {
    // "The files that were already kept stay where they are."
    world("a_parent_of_a_kept_folder", |w| {
        w.put("~/Sample/Work/Projects/film", "kept first");
        w.put("~/Sample/Work/note", "note");
        w.keep("~/Sample/Work/Projects").unwrap();
        let first = fs::metadata(w.at("~/Sample/Work/Projects/film"))
            .unwrap()
            .ino();
        w.put("~/Sample/Work/Projects/film", "changed since");
        w.keep("~/Sample").unwrap();
        assert_eq!(w.list(), ["~/Sample/Work/Projects", "~/Sample"]);
        for _ in 0..2 {
            assert_eq!(w.read("~/Sample/Work/Projects/film"), "changed since");
            assert_eq!(w.read("~/Sample/Work/note"), "note");
            let now = fs::metadata(w.at("~/Sample/Work/Projects/film"))
                .unwrap()
                .ino();
            assert_eq!(now, first);
            w.reboot();
        }
        // The parent loses its rule, and the first rule goes on.
        w.helper()
            .stop_keeping(&w.person, &path("~/Sample"))
            .unwrap();
        w.reboot();
        assert_eq!(w.read("~/Sample/Work/Projects/film"), "changed since");
        assert!(!w.exists("~/Sample/Work/note"));
    });
}

#[test]
fn stop_keeping_clears_at_the_next_reboot() {
    world("stop_keeping_clears_at_the_next_reboot", |w| {
        w.put("~/Sample/a", "a");
        w.keep("~/Sample").unwrap();
        w.put("~/Sample/b", "b");
        fs::remove_file(w.at("~/Sample/a")).unwrap();
        let helper = w.helper();
        helper.stop_keeping(&w.person, &path("~/Sample")).unwrap();
        assert!(w.list().is_empty());
        assert_eq!(w.read("~/Sample/b"), "b", "stays until the restart");
        w.put("~/Sample/c", "c");
        w.reboot();
        assert!(!w.exists("~/Sample"));
        assert!(!w.base.join("persistent/home/amber/Sample").exists());
        // Its files went the way of all temporary files. What Amber had deleted didn't come back.
        let before = w.previous().join("home/amber/Sample");
        let names: Vec<_> = tree(&before).into_keys().collect();
        assert_eq!(names, ["/b", "/c"]);
        w.assert_tidy();
        let e = helper
            .stop_keeping(&w.person, &path("~/Sample"))
            .unwrap_err();
        assert_eq!(
            (e.code, e.message.as_str()),
            (Code::NotFound, "~/Sample isn't kept.")
        );
    });
}

#[test]
fn stopping_and_keeping_in_the_same_boot() {
    world("stopping_and_keeping_in_the_same_boot", |w| {
        w.put("~/Sample/Projects/a", "a");
        w.put("~/Sample/b", "b");
        w.keep("~/Sample").unwrap();
        let helper = w.helper();
        helper.stop_keeping(&w.person, &path("~/Sample")).unwrap();
        w.keep("~/Sample").unwrap();
        assert_eq!(w.read("~/Sample/b"), "b");
        // Keep only a part of what is about to go.
        helper.stop_keeping(&w.person, &path("~/Sample")).unwrap();
        w.keep("~/Sample/Projects").unwrap();
        assert_eq!(w.keep("~/Sample/nothing").unwrap_err().code, Code::NotFound);
        w.reboot();
        assert_eq!(w.read("~/Sample/Projects/a"), "a");
        assert!(!w.exists("~/Sample/b"));
        assert!(w.previous().join("home/amber/Sample/b").exists());
        assert!(!w.previous().join("home/amber/Sample/Projects/a").exists());
    });
}

#[test]
fn the_list_is_edited_by_hand() {
    world("the_list_is_edited_by_hand", |w| {
        w.put("~/Documents/letter", "dear");
        w.put("~/Music/song", "la");
        w.put("~/Sample/Projects/a", "a");
        w.keep("~/Music").unwrap();
        // One goes, one is new, one doesn't exist yet, and one is inside another.
        w.set_list(&["~/Sample/Projects", "~/Documents", "~/Later/on", "~/Sample"])
            .unwrap();
        assert_eq!(
            w.list(),
            ["~/Sample/Projects", "~/Documents", "~/Later/on", "~/Sample"]
        );
        assert_eq!(w.read("~/Music/song"), "la");
        w.put("~/Later/on/x", "x");
        w.reboot();
        assert_eq!(w.read("~/Documents/letter"), "dear");
        assert_eq!(w.read("~/Later/on/x"), "x");
        assert_eq!(w.read("~/Sample/Projects/a"), "a");
        assert!(!w.exists("~/Music"));
        // The rule moves from a folder to its parent. The files must not notice.
        w.set_list(&["~/Later"]).unwrap();
        assert_eq!(w.read("~/Later/on/x"), "x");
        w.reboot();
        assert_eq!(w.read("~/Later/on/x"), "x");
        assert!(!w.exists("~/Sample"));
        // Doma's own folder needs no entry.
        w.set_list(&["~/Later", "~/.config/doma"]).unwrap();
        assert_eq!(w.list(), ["~/Later"]);
    });
}

#[test]
fn one_problem_doesnt_stop_the_others() {
    world("one_problem_doesnt_stop_the_others", |w| {
        w.put("~/A/a", "a");
        w.put("~/file", "x");
        w.put("~/Z/z", "z");
        let e = w.set_list(&["~/A", "~/file", "~/Z"]).unwrap_err();
        assert_eq!(e.message, "~/file is a file. Only folders can be kept.");
        assert_eq!(w.list(), ["~/A", "~/Z"]);
    });
}

#[test]
fn back_past_a_kept_folder() {
    // Acceptance test 15: an older system has the same list, because the list isn't part of a system.
    world("back_past_a_kept_folder", |w| {
        w.put("~/Sample/a", "a");
        w.keep("~/Sample").unwrap();
        // The older helper finds something in the list that it doesn't know.
        let list = w.base.join("persistent/doma/folders/amber.json");
        let text = fs::read_to_string(&list).unwrap();
        fs::write(&list, text.replacen('{', r#"{"from-the-future":[1],"#, 1)).unwrap();
        w.reboot();
        assert_eq!(w.read("~/Sample/a"), "a");
        w.keep("~/Sample").unwrap();
        w.folder("~/Other");
        w.keep("~/Other").unwrap();
        assert!(
            fs::read_to_string(&list)
                .unwrap()
                .contains("from-the-future")
        );
    });
}

#[test]
fn domas_own_profile_is_always_kept() {
    world("domas_own_profile_is_always_kept", |w| {
        w.put("~/.config/doma/doma.toml", "schema = 1");
        w.put("~/.config/app/x", "x");
        w.set_list(&[]).unwrap();
        // Before the first boot nothing is mounted. The installer puts the profile into persistent storage.
        let own = w.base.join("persistent/home/amber/.config/doma");
        fs::create_dir_all(&own).unwrap();
        fs::write(own.join("doma.toml"), "schema = 1").unwrap();
        w.give(&own);
        w.reboot();
        assert_eq!(w.read("~/.config/doma/doma.toml"), "schema = 1");
        assert!(w.list().is_empty());
        for p in ["~/.config/doma", "~/.config/doma/assets"] {
            let e = w.helper().stop_keeping(&w.person, &path(p)).unwrap_err();
            assert_eq!(
                e.message,
                "Doma's own profile is in this folder, so it is always kept."
            );
        }
        // The key that opens the owner's passwords is in here, and no rule of the profile says so.
        w.put("~/.local/state/doma/key", "AGE-SECRET-KEY-1");
        w.put("~/.local/state/other", "x");
        // Keeping and losing its parent doesn't touch it.
        w.put("~/.config/app/x", "x");
        w.keep("~/.config").unwrap();
        w.reboot();
        assert_eq!(w.read("~/.config/app/x"), "x");
        assert_eq!(w.read("~/.local/state/doma/key"), "AGE-SECRET-KEY-1");
        assert!(!w.exists("~/.local/state/other"));
        // It can have a rule, and it needs none.
        w.set_list(&["~/.config", "~/.local/state/doma"]).unwrap();
        w.set_list(&["~/.config"]).unwrap();
        let e = w
            .helper()
            .stop_keeping(&w.person, &path("~/.local/state/doma"))
            .unwrap_err();
        assert!(e.message.ends_with("so it is always kept."), "{e}");
        w.helper()
            .stop_keeping(&w.person, &path("~/.config"))
            .unwrap();
        w.reboot();
        assert!(!w.exists("~/.config/app"));
        assert_eq!(w.read("~/.config/doma/doma.toml"), "schema = 1");
    });
}

#[test]
fn the_whole_home_folder() {
    world("the_whole_home_folder", |w| {
        w.put("~/a", "a");
        w.put("~/Sample/b", "b");
        w.keep("~/Sample").unwrap();
        w.keep("~/").unwrap();
        w.put("~/new", "new");
        w.reboot();
        for (p, content) in [("~/a", "a"), ("~/Sample/b", "b"), ("~/new", "new")] {
            assert_eq!(w.read(p), content, "{p}");
        }
        w.helper().stop_keeping(&w.person, &path("~/")).unwrap();
        w.reboot();
        assert!(!w.exists("~/a"));
        assert_eq!(w.read("~/Sample/b"), "b");
        assert!(w.previous().join("home/amber/new").exists());
    });
}

#[test]
fn files_that_were_there_before_stay() {
    world("files_that_were_there_before_stay", |w| {
        // Something is in persistent storage already, such as from a restored backup.
        let there = w.base.join("persistent/home/amber/Sample");
        fs::create_dir_all(&there).unwrap();
        for (name, content) in [
            ("notes.txt", "restored"),
            ("only here", "x"),
            ("same", "same"),
        ] {
            fs::write(there.join(name), content).unwrap();
            w.give(&there.join(name));
        }
        w.give(&there);
        w.put("~/Sample/notes.txt", "from today");
        w.put("~/Sample/same", "same");
        w.keep("~/Sample").unwrap();
        assert_eq!(w.read("~/Sample/notes.txt"), "restored");
        assert_eq!(w.read("~/Sample/notes 2.txt"), "from today");
        assert_eq!(w.read("~/Sample/only here"), "x");
        assert_eq!(tree(&w.at("~/Sample")).len(), 4);
    });
}

/// Hands every signal to the test.
struct Listener(Mutex<Sender<(Phase, String)>>);

impl Report for Listener {
    fn moving(&self, _: &str, phase: Phase, _: u64, _: u64, detail: &str) {
        let _ = self.0.lock().unwrap().send((phase, detail.into()));
    }
}

const PATIENCE: Duration = Duration::from_secs(30);

#[test]
fn asks_to_close_a_program_and_goes_on_when_it_does() {
    world("asks_to_close_a_program_and_goes_on_when_it_does", |w| {
        w.put("~/Sample/log", "one\n");
        let mut program = Command::new("bash")
            .args([
                "-c",
                r#"exec 7>>"$0"; echo ready; read; echo two >&7; exec 7>&-; read"#,
            ])
            .arg(w.at("~/Sample/log"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(program.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let (sender, signals) = channel();
        let listener = Listener(Mutex::new(sender));
        std::thread::scope(|scope| {
            // On a failed assertion the shell must see EOF before the scope joins the move.
            let mut input = program.stdin.take().unwrap();
            let moving = scope.spawn(|| {
                let cancel = Arc::new(Cancel::new().unwrap());
                w.helper()
                    .keep(&w.person, &path("~/Sample"), &listener, &cancel)
            });
            loop {
                let (phase, detail) = signals.recv_timeout(PATIENCE).unwrap();
                if phase == Phase::Waiting {
                    assert_eq!(detail, format!("bash ({})", program.id()));
                    break;
                }
                assert_ne!(phase, Phase::Switching, "too early");
            }
            assert!(w.list().is_empty(), "the rule comes last");
            writeln!(input).unwrap();
            moving.join().unwrap().unwrap();
            program.stdin = Some(input);
        });
        // What it wrote while it was asked to close is there, and it never had to end.
        assert_eq!(w.read("~/Sample/log"), "one\ntwo\n");
        assert!(program.try_wait().unwrap().is_none());
        program.kill().unwrap();
        program.wait().unwrap();
        w.reboot();
        assert_eq!(w.read("~/Sample/log"), "one\ntwo\n");
    });
}

/// Starts a move that has to wait for a shell in the folder, and does something once it waits.
fn while_waiting(
    w: &common::World,
    then: impl FnOnce(&doma_folder_helper::Helper, &Cancel),
) -> doma_folder_helper::error::Error {
    let mut shell = Command::new("bash")
        .args(["-c", r#"cd "$0"; echo ready; read"#])
        .arg(w.at("~/Sample"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(shell.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let (sender, signals) = channel();
    let listener = Listener(Mutex::new(sender));
    let helper = w.helper();
    let cancel = Arc::new(Cancel::new().unwrap());
    let result = std::thread::scope(|scope| {
        let moving = scope.spawn(|| helper.keep(&w.person, &path("~/Sample"), &listener, &cancel));
        while signals.recv_timeout(PATIENCE).unwrap().0 != Phase::Waiting {}
        then(&helper, &cancel);
        moving.join().unwrap()
    });
    shell.kill().unwrap();
    shell.wait().unwrap();
    result.unwrap_err()
}

#[test]
fn stopping_while_it_waits_leaves_no_trace() {
    world("stopping_while_it_waits_leaves_no_trace", |w| {
        w.put("~/Sample/a", "a");
        let e = while_waiting(w, |helper, _| {
            // The same folder, one in it and the one above are taken. Others aren't.
            for p in ["~/Sample", "~/Sample/x", "~/"] {
                let e = w.keep_with(helper, p).unwrap_err();
                assert_eq!(e.code, Code::Busy, "{p}");
            }
            w.folder("~/Other");
            w.keep_with(helper, "~/Other").unwrap();
            helper.stop_keeping(&w.person, &path("~/Sample")).unwrap();
        });
        assert_eq!(e.message, "~/Sample isn't kept. Nothing was changed.");
        assert_eq!(w.list(), ["~/Other"]);
        assert_eq!(w.read("~/Sample/a"), "a");
        w.assert_tidy();
        w.reboot();
        assert!(!w.exists("~/Sample"));
    });
}

#[test]
fn a_new_helper_leaves_a_running_move_alone() {
    // The bus starts the helper for a request. While that is answered, the helper looks for what the one before it left.
    world("a_new_helper_leaves_a_running_move_alone", |w| {
        w.put("~/Sample/a", "a");
        let copies = || {
            let moves = fs::read_dir(w.base.join("persistent/doma/moves")).unwrap();
            moves.flatten().filter(|e| e.path().is_dir()).count()
        };
        while_waiting(w, |helper, _| {
            assert_eq!(copies(), 1);
            helper.go_on();
            assert_eq!(copies(), 1);
            helper.stop_keeping(&w.person, &path("~/Sample")).unwrap();
        });
    });
}

#[test]
fn an_interrupted_move_of_a_folder_that_is_kept_with_its_parent_now() {
    world(
        "an_interrupted_move_of_a_folder_that_is_kept_with_its_parent_now",
        |w| {
            w.put("~/Sample/a", "a");
            while_waiting(w, |_, cancel| cancel.cancel(Why::Interrupted));
            w.keep("~/").unwrap();
            w.put("~/Sample/a", "changed since");
            w.reboot();
            assert_eq!(w.read("~/Sample/a"), "changed since");
            assert!(!w.exists("~/Sample/a 2"));
            assert_eq!(w.list(), ["~/"]);
            w.assert_tidy();
        },
    );
}

#[test]
fn a_restart_while_it_waits_finishes_the_move() {
    world("a_restart_while_it_waits_finishes_the_move", |w| {
        w.put("~/Sample/a", "a");
        let e = while_waiting(w, |_, cancel| cancel.cancel(Why::Interrupted));
        assert!(e.message.contains("Restart the computer"), "{e}");
        w.put("~/Sample/a", "changed since");
        w.reboot();
        assert_eq!(w.read("~/Sample/a"), "changed since");
        assert_eq!(w.list(), ["~/Sample"]);
        w.assert_tidy();
    });
}

#[test]
fn the_way_to_a_kept_folder_looks_the_same_after_an_interruption() {
    world(
        "the_way_to_a_kept_folder_looks_the_same_after_an_interruption",
        |w| {
            w.put("~/Work/Projects/a", "a");
            fs::set_permissions(w.at("~/Work"), fs::Permissions::from_mode(0o751)).unwrap();
            // The computer goes off as soon as the note is written.
            let cancel = Arc::new(Cancel::new().unwrap());
            cancel.cancel(Why::Interrupted);
            let projects = path("~/Work/Projects");
            w.helper()
                .keep(&w.person, &projects, &Quiet, &cancel)
                .unwrap_err();
            for _ in 0..2 {
                w.reboot();
                assert_eq!(w.read("~/Work/Projects/a"), "a");
                let work = fs::metadata(w.at("~/Work")).unwrap();
                assert_eq!((work.mode() & 0o777, work.uid()), (0o751, w.person.uid));
            }
        },
    );
}

/// A shell that works in this folder until it is dropped.
struct Shell(std::process::Child);

impl Shell {
    fn in_folder(w: &common::World, folder: &str) -> Self {
        let mut shell = Command::new("bash")
            .args(["-c", "echo ready; read"])
            .current_dir(w.at(folder))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(shell.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        Shell(shell)
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Sends a list, and does something once it waits for a program.
fn list_while_waiting(
    w: &common::World,
    list: &[&str],
    then: impl FnOnce(&str, &Cancel),
) -> doma_folder_helper::error::Result<()> {
    let (sender, signals) = channel();
    let listener = Listener(Mutex::new(sender));
    let helper = w.helper();
    let cancel = Arc::new(Cancel::new().unwrap());
    let list: Vec<_> = list.iter().map(|p| path(p)).collect();
    std::thread::scope(|scope| {
        let moving = scope.spawn(|| helper.set_list(&w.person, &list, &listener, &cancel));
        let programs = loop {
            let (phase, detail) = signals.recv_timeout(PATIENCE).unwrap();
            if phase == Phase::Waiting {
                break detail;
            }
        };
        then(&programs, &cancel);
        moving.join().unwrap()
    })
}

#[test]
fn a_folder_in_use_holds_up_only_itself() {
    world("a_folder_in_use_holds_up_only_itself", |w| {
        for p in ["~/Music/song", "~/Videos/film", "~/Pictures/photo"] {
            w.put(p, "x");
        }
        let shell = Shell::in_folder(w, "~/Music");
        let list = ["~/Music", "~/Videos", "~/Pictures"];
        list_while_waiting(w, &list, |programs, _| {
            assert_eq!(programs, format!("bash ({})", shell.0.id()));
            assert_eq!(w.list(), ["~/Videos", "~/Pictures"]);
            drop(shell);
        })
        .unwrap();
        assert_eq!(w.list(), list);
        w.assert_tidy();
    });
}

#[test]
fn a_restart_finishes_a_whole_list() {
    world("a_restart_finishes_a_whole_list", |w| {
        w.put("~/Music/song", "song");
        w.put("~/Videos/film", "film");
        let list = ["~/Music", "~/Videos", "~/Not there"];
        {
            let _shells = (
                Shell::in_folder(w, "~/Music"),
                Shell::in_folder(w, "~/Videos"),
            );
            let interrupted = |_: &str, cancel: &Cancel| cancel.cancel(Why::Interrupted);
            let e = list_while_waiting(w, &list, interrupted).unwrap_err();
            assert_eq!(
                e.message,
                "~/Music isn't kept yet. Restart the computer to finish it.\n~/Videos isn't kept yet. Restart the computer to finish it."
            );
        }
        w.put("~/Videos/film", "changed since");
        w.reboot();
        assert_eq!(w.read("~/Music/song"), "song");
        assert_eq!(w.read("~/Videos/film"), "changed since");
        w.assert_tidy();
        // At sign-in, the profile service sends the list again.
        w.set_list(&list).unwrap();
        assert_eq!(w.list(), list);
        assert_eq!(w.read("~/Videos/film"), "changed since");
    });
}

#[test]
fn a_restart_finishes_a_folder_that_was_filled_before_its_turn() {
    /// As soon as the first folder moves, a program saves something in the last one, and the computer restarts.
    struct Meanwhile<'a>(&'a common::World, Arc<Cancel>);
    impl Report for Meanwhile<'_> {
        fn moving(&self, path: &str, _: Phase, _: u64, _: u64, _: &str) {
            assert_eq!(path, "~/Music");
            self.0.put("~/.local/share/keyrings/login", "saved");
            self.1.cancel(Why::Interrupted);
        }
    }
    world(
        "a_restart_finishes_a_folder_that_was_filled_before_its_turn",
        |w| {
            w.put("~/Music/song", "song");
            let list = ["~/Music", "~/.local/share"];
            let cancel = Arc::new(Cancel::new().unwrap());
            let meanwhile = Meanwhile(w, cancel.clone());
            w.helper()
                .set_list(&w.person, &list.map(path), &meanwhile, &cancel)
                .unwrap_err();
            assert!(w.list().is_empty());
            w.reboot();
            assert_eq!(w.read("~/Music/song"), "song");
            assert_eq!(w.read("~/.local/share/keyrings/login"), "saved");
            // The start goes through the notes as it finds them, whatever came first in the list.
            let mut kept = w.list();
            kept.sort();
            assert_eq!(kept, ["~/.local/share", "~/Music"]);
            w.assert_tidy();
        },
    );
}

#[test]
fn a_folder_that_leaves_the_list_before_its_turn_stays_temporary() {
    world(
        "a_folder_that_leaves_the_list_before_its_turn_stays_temporary",
        |w| {
            w.put("~/Music/song", "song");
            let shell = Shell::in_folder(w, "~/Music");
            let interrupted = |_: &str, cancel: &Cancel| cancel.cancel(Why::Interrupted);
            list_while_waiting(w, &["~/Music"], interrupted).unwrap_err();
            drop(shell);
            w.set_list(&[]).unwrap();
            w.assert_tidy();
            w.reboot();
            assert!(w.list().is_empty() && !w.exists("~/Music"));
        },
    );
}

#[test]
fn a_list_never_keeps_an_empty_folder_instead_of_an_unfinished_one() {
    world(
        "a_list_never_keeps_an_empty_folder_instead_of_an_unfinished_one",
        |w| {
            for by_click in [false, true] {
                w.renew(false);
                w.put("~/Sample/a", "a");
                fs::set_permissions(w.at("~/Sample"), fs::Permissions::from_mode(0o750)).unwrap();
                while_waiting(w, |_, cancel| cancel.cancel(Why::Interrupted));
                // The next start can't finish it, and neither can the session at first.
                let full = || w.helper_with(Arc::new(common::FailAt(Step::Copying)));
                assert_eq!(w.reboot_with(&full()).len(), 1);
                assert!(!w.exists("~/Sample"));
                let e = w.keep_with(&full(), "~/Sample").unwrap_err();
                assert!(e.message.ends_with("Doma finishes this."), "{e}");
                assert!(w.list().is_empty());
                if by_click {
                    // Its owner has made a new one meanwhile.
                    w.put("~/Sample/new", "new");
                    w.keep("~/Sample").unwrap();
                    assert_eq!(w.read("~/Sample/new"), "new");
                } else {
                    w.set_list(&["~/Sample"]).unwrap();
                    let mode = fs::metadata(w.at("~/Sample")).unwrap().mode();
                    assert_eq!(mode & 0o777, 0o750);
                }
                for _ in 0..2 {
                    assert_eq!(w.read("~/Sample/a"), "a");
                    assert_eq!(w.list(), ["~/Sample"]);
                    w.assert_tidy();
                    w.reboot();
                }
            }
        },
    );
}

#[test]
fn a_container_with_the_folder_is_a_program_that_uses_it() {
    world(
        "a_container_with_the_folder_is_a_program_that_uses_it",
        |w| {
            if !w.real {
                return;
            }
            // The folder itself, a part of it, and one above it.
            for (shown, below) in [
                ("~/Sample", "a"),
                ("~/Sample/in", "../a"),
                ("~/", "Sample/a"),
            ] {
                w.renew(false);
                w.put("~/Sample/a", "a");
                w.folder("~/Sample/in");
                let volume = w.base.join("volume");
                fs::create_dir(&volume).unwrap();
                // As `podman run -v` does it. It has no file open, and its working folder is somewhere else.
                let mut container = Command::new("unshare")
                    .args(["--mount", "--propagation", "private", "bash", "-c"])
                    .arg(r#"mount --bind "$0" "$1"; cd /; echo ready; read; echo late > "$1/$2""#)
                    .arg(w.at(shown))
                    .arg(&volume)
                    .arg(if below == "../a" { "late" } else { below })
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .spawn()
                    .unwrap();
                let mut line = String::new();
                BufReader::new(container.stdout.take().unwrap())
                    .read_line(&mut line)
                    .unwrap();
                let (sender, signals) = channel();
                let listener = Listener(Mutex::new(sender));
                std::thread::scope(|scope| {
                    let mut input = container.stdin.take().unwrap();
                    let moving = scope.spawn(|| {
                        let cancel = Arc::new(Cancel::new().unwrap());
                        w.helper()
                            .keep(&w.person, &path("~/Sample"), &listener, &cancel)
                    });
                    loop {
                        let (phase, detail) = signals.recv_timeout(PATIENCE).unwrap();
                        assert_ne!(phase, Phase::Switching, "{shown}: too early");
                        if phase == Phase::Waiting {
                            assert_eq!(detail, format!("bash ({})", container.id()), "{shown}");
                            break;
                        }
                    }
                    writeln!(input).unwrap();
                    container.wait().unwrap();
                    moving.join().unwrap().unwrap();
                });
                let late = if below == "../a" {
                    "~/Sample/in/late"
                } else {
                    "~/Sample/a"
                };
                assert_eq!(w.read(late), "late\n", "{shown}");
            }
        },
    );
}

/// Saves a file in the original while it is compared for the last time: when the comparison opens `~/Sample/many`, it
/// has seen the names in `~/Sample` already.
struct SavesLate {
    folder: std::path::PathBuf,
    /// Whether the file was saved before anything else happened.
    in_time: Arc<Mutex<Option<bool>>>,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl Steps for SavesLate {
    fn at(&self, step: Step) -> rustix::io::Result<()> {
        use rustix::fs::inotify;
        if step != Step::Switching {
            return Ok(());
        }
        let folder = doma_folder_helper::disk::open_own(&self.folder)?;
        let watch = inotify::init(inotify::CreateFlags::CLOEXEC)?;
        let many = self.folder.join("many");
        inotify::add_watch(&watch, &many, inotify::WatchFlags::OPEN)?;
        let in_time = self.in_time.clone();
        let opened = move |watch: &rustix::fd::OwnedFd| {
            let mut buffer = [std::mem::MaybeUninit::uninit(); 4096];
            inotify::Reader::new(watch, &mut buffer).next().is_ok()
        };
        *self.thread.lock().unwrap() = Some(std::thread::spawn(move || {
            assert!(opened(&watch));
            let flags = rustix::fs::OFlags::CREATE | rustix::fs::OFlags::WRONLY;
            let file = rustix::fs::openat(&folder, "last", flags, 0o644.into()).unwrap();
            rustix::io::write(&file, b"last").unwrap();
            // Another comparison may have begun if this thread had to wait for its turn.
            rustix::io::ioctl_fionbio(&watch, true).unwrap();
            *in_time.lock().unwrap() = Some(!opened(&watch));
        }));
        Ok(())
    }
}

#[test]
fn a_file_saved_during_the_last_comparison_is_not_lost() {
    world("a_file_saved_during_the_last_comparison_is_not_lost", |w| {
        if !w.real {
            // Without being root, a mapped file of any program counts if its number is one of these 2000.
            return;
        }
        for _ in 0..20 {
            w.renew(true);
            w.folder("~/Sample/many");
            for n in 0..2000 {
                fs::write(w.at("~/Sample/many").join(n.to_string()), "").unwrap();
            }
            let saves = Arc::new(SavesLate {
                folder: w.at("~/Sample"),
                in_time: Arc::default(),
                thread: Mutex::default(),
            });
            w.keep_with(&w.helper_with(saves.clone()), "~/Sample")
                .unwrap();
            let thread = saves.thread.lock().unwrap().take();
            thread.unwrap().join().unwrap();
            let in_time = saves.in_time.lock().unwrap().unwrap();
            if in_time {
                assert_eq!(w.read("~/Sample/last"), "last");
                return;
            }
        }
        panic!("this computer is too busy to save a file in time");
    });
}

#[test]
fn an_interrupted_move_can_be_asked_for_or_dropped_again() {
    world(
        "an_interrupted_move_can_be_asked_for_or_dropped_again",
        |w| {
            w.put("~/Sample/a", "a");
            while_waiting(w, |_, cancel| cancel.cancel(Why::Interrupted));
            w.keep("~/Sample").unwrap();
            w.assert_tidy();
            w.reboot();
            assert_eq!(w.read("~/Sample/a"), "a");

            w.helper()
                .stop_keeping(&w.person, &path("~/Sample"))
                .unwrap();
            w.reboot();
            w.put("~/Sample/b", "b");
            while_waiting(w, |_, cancel| cancel.cancel(Why::Interrupted));
            w.helper()
                .stop_keeping(&w.person, &path("~/Sample"))
                .unwrap();
            w.assert_tidy();
            w.reboot();
            assert!(!w.exists("~/Sample"));
        },
    );
}

#[test]
fn progress_is_told_in_bytes() {
    struct Bytes(Mutex<Vec<(Phase, u64, u64)>>);
    impl Report for Bytes {
        fn moving(&self, path: &str, phase: Phase, done: u64, total: u64, _: &str) {
            assert_eq!(path, "~/Sample");
            self.0.lock().unwrap().push((phase, done, total));
        }
    }
    world("progress_is_told_in_bytes", |w| {
        w.put("~/Sample/a", vec![0; 3000]);
        w.put("~/Sample/b", vec![0; 2000]);
        let bytes = Bytes(Mutex::default());
        let cancel = Arc::new(Cancel::new().unwrap());
        w.helper()
            .keep(&w.person, &path("~/Sample"), &bytes, &cancel)
            .unwrap();
        let heard = bytes.0.into_inner().unwrap();
        assert_eq!(heard[0], (Phase::Copying, 0, 5000));
        assert!(heard.contains(&(Phase::Checking, 5000, 5000)), "{heard:?}");
        assert_eq!(heard.last().unwrap().0, Phase::Switching);
    });
}

#[test]
fn quiet_is_a_listener_too() {
    Quiet.moving("~/x", Phase::Copying, 0, 0, "");
}
