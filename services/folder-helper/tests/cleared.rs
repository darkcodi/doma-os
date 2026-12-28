//! **Cleared away** and what each boot does with files that aren't kept, as docs/DESIGN.md ("Explorer") and
//! docs/DECISIONS.md ("How the root is reset") promise them.

mod common;

use common::{FailAt, World, path, world};
use doma_bus::types::Cleared;
use doma_folder_helper::error::Code;
use doma_folder_helper::job::{Step, Steps};
use rustix::io::{self, Errno};
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

fn cleared(w: &World, folder: &str) -> Vec<Cleared> {
    w.helper().cleared(&w.person, &path(folder)).unwrap()
}

fn paths(w: &World, folder: &str) -> Vec<String> {
    cleared(w, folder).into_iter().map(|c| c.path).collect()
}

fn id_of(w: &World, wanted: &str) -> String {
    let folder = wanted.rsplit_once('/').unwrap().0;
    let all = cleared(w, &format!("{folder}/"));
    let found = all.into_iter().find(|c| c.path == wanted);
    found.unwrap_or_else(|| panic!("{wanted} isn't listed")).id
}

#[test]
fn lists_what_was_cleared_and_nothing_else() {
    world("lists_what_was_cleared_and_nothing_else", |w| {
        w.put("~/Sample/Projects/film", "kept");
        w.put("~/Music/song", "kept");
        w.put("~/Scratch/a", "12345");
        w.put("~/Scratch/more/b", "123");
        w.put("~/note", "1");
        assert!(cleared(w, "~/").is_empty());
        w.keep("~/Sample/Projects").unwrap();
        w.keep("~/Music").unwrap();
        w.reboot();
        // Neither the hidden originals nor the folder that only led to one.
        assert_eq!(paths(w, "~/"), ["~/Scratch", "~/note"]);
        let all = cleared(w, "~/");
        assert_eq!((all[0].folder, all[0].size), (true, 8));
        assert_eq!((all[1].folder, all[1].size), (false, 1));
        assert_eq!(all[0].cleared, "2026-12-24T12:01:00Z");
        assert_eq!(all[0].until, "2026-12-31T12:01:00Z");
        assert_eq!(paths(w, "~/Scratch"), ["~/Scratch/a", "~/Scratch/more"]);
        assert!(paths(w, "~/Music").is_empty());
        assert!(paths(w, "~/Sample").is_empty());
        assert!(paths(w, "~/never").is_empty());

        // The newest boot comes first. A folder that is kept now can still have had temporary files before.
        w.put("~/note", "2");
        w.keep_new("~/Scratch");
        w.reboot();
        assert_eq!(paths(w, "~/"), ["~/note", "~/Scratch", "~/note"]);
    });
}

impl World {
    /// Makes a folder and keeps it.
    fn keep_new(&self, text: &str) {
        self.folder(text);
        self.keep(text).unwrap();
    }
}

#[test]
fn brings_back_files_and_folders() {
    world("brings_back_files_and_folders", |w| {
        w.put("~/Scratch/Work/notes.txt", "from before");
        w.put("~/Scratch/Work/big", vec![5; 2 << 20]);
        fs::set_permissions(w.at("~/Scratch"), fs::Permissions::from_mode(0o750)).unwrap();
        fs::set_permissions(w.at("~/Scratch/Work"), fs::Permissions::from_mode(0o711)).unwrap();
        w.put("~/alone", "x");
        w.reboot();
        let helper = w.helper();
        // A single file, and the folders on the way with it, as they were.
        let id = id_of(w, "~/Scratch/Work/notes.txt");
        assert_eq!(
            helper.bring_back(&w.person, &id).unwrap(),
            "~/Scratch/Work/notes.txt"
        );
        assert_eq!(w.read("~/Scratch/Work/notes.txt"), "from before");
        let mode = |p: &str| fs::metadata(w.at(p)).unwrap().mode() & 0o777;
        assert_eq!((mode("~/Scratch"), mode("~/Scratch/Work")), (0o750, 0o711));
        let file = fs::metadata(w.at("~/Scratch/Work/notes.txt")).unwrap();
        assert_eq!(file.uid(), w.person.uid);
        // It isn't cleared away any more.
        assert_eq!(paths(w, "~/Scratch/Work"), ["~/Scratch/Work/big"]);
        assert_eq!(
            helper.bring_back(&w.person, &id).unwrap_err().code,
            Code::NotFound
        );

        // The rest of the folder. There is one of that name now, and it stays.
        let id = id_of(w, "~/Scratch");
        assert_eq!(helper.bring_back(&w.person, &id).unwrap(), "~/Scratch 2");
        assert_eq!(
            fs::read(w.at("~/Scratch 2/Work/big")).unwrap().len(),
            2 << 20
        );
        assert_eq!(w.read("~/Scratch/Work/notes.txt"), "from before");

        w.put("~/alone", "somebody else");
        let id = id_of(w, "~/alone");
        assert_eq!(helper.bring_back(&w.person, &id).unwrap(), "~/alone 2");
        assert_eq!(
            (w.read("~/alone"), w.read("~/alone 2")),
            ("somebody else".into(), "x".into())
        );
        assert!(cleared(w, "~/").is_empty());
        w.assert_tidy();
    });
}

#[test]
fn brings_back_into_a_kept_folder() {
    world("brings_back_into_a_kept_folder", |w| {
        w.put("~/Pictures/cat.jpg", "meow");
        w.reboot();
        w.put("~/Pictures/dog.jpg", "wuff");
        w.keep("~/Pictures").unwrap();
        let id = id_of(w, "~/Pictures/cat.jpg");
        let helper = w.helper();
        assert_eq!(
            helper.bring_back(&w.person, &id).unwrap(),
            "~/Pictures/cat.jpg"
        );
        w.assert_tidy();
        w.reboot();
        assert_eq!(w.read("~/Pictures/cat.jpg"), "meow");
        assert_eq!(w.read("~/Pictures/dog.jpg"), "wuff");
    });
}

#[test]
fn a_folder_with_a_kept_one_in_it() {
    world("a_folder_with_a_kept_one_in_it", |w| {
        w.put("~/Sample/Projects/film", "old original");
        w.put("~/Sample/note", "note");
        w.keep("~/Sample/Projects").unwrap();
        w.put("~/Sample/Projects/film", "kept");
        w.reboot();
        let id = id_of(w, "~/Sample");
        // The folder is there again, because the kept one is mounted in it.
        assert_eq!(w.helper().bring_back(&w.person, &id).unwrap(), "~/Sample 2");
        assert_eq!(w.read("~/Sample 2/note"), "note");
        assert!(
            !w.exists("~/Sample 2/Projects"),
            "that one is kept, and its original is old"
        );
        assert_eq!(w.read("~/Sample/Projects/film"), "kept");
        assert!(cleared(w, "~/").is_empty());
    });
}

#[test]
fn what_lost_its_rule_can_be_brought_back() {
    world("what_lost_its_rule_can_be_brought_back", |w| {
        w.put("~/Sample/a", "a");
        w.keep("~/Sample").unwrap();
        w.put("~/Sample/b", "b");
        w.helper()
            .stop_keeping(&w.person, &path("~/Sample"))
            .unwrap();
        w.reboot();
        let all = cleared(w, "~/");
        assert_eq!((all.len(), all[0].path.as_str()), (1, "~/Sample"));
        w.helper().bring_back(&w.person, &all[0].id).unwrap();
        assert_eq!(
            (w.read("~/Sample/a"), w.read("~/Sample/b")),
            ("a".into(), "b".into())
        );
    });
}

#[test]
fn erases_for_good() {
    world("erases_for_good", |w| {
        w.put("~/secret", "x");
        w.put("~/Scratch/a", "a");
        w.put("~/Scratch/b", "b");
        w.reboot();
        let ids = [id_of(w, "~/secret"), id_of(w, "~/Scratch/a")];
        w.helper().erase(&w.person, &ids).unwrap();
        assert_eq!(paths(w, "~/"), ["~/Scratch"]);
        assert!(!w.previous().join("home/amber/secret").exists());
        // Gone already is as good as erased.
        w.helper().erase(&w.person, &ids).unwrap();
        // One that makes no sense stops all of them.
        let mixed = [id_of(w, "~/Scratch/b"), "nonsense".to_string()];
        assert_eq!(
            w.helper().erase(&w.person, &mixed).unwrap_err().code,
            Code::Refused
        );
        assert_eq!(paths(w, "~/Scratch"), ["~/Scratch/b"]);
    });
}

#[test]
fn days_count_from_the_boot_that_replaced_a_root() {
    world("days_count_from_the_boot_that_replaced_a_root", |w| {
        w.put("~/note", "1");
        // The computer runs for a month without a restart.
        w.clock.pass(30 * DAY);
        w.reboot();
        assert_eq!(
            paths(w, "~/"),
            ["~/note"],
            "a script that counts from its beginning would erase it"
        );
        w.clock.pass(6 * DAY);
        w.helper().tidy(&w.person, 7).unwrap();
        assert_eq!(paths(w, "~/"), ["~/note"]);
        w.clock.pass(DAY);
        w.helper().tidy(&w.person, 7).unwrap();
        assert!(cleared(w, "~/").is_empty());
        assert_eq!(fs::read_dir(w.base.join("old-roots")).unwrap().count(), 0);
    });
}

#[test]
fn the_number_of_days_is_remembered() {
    world("the_number_of_days_is_remembered", |w| {
        w.helper().tidy(&w.person, 2).unwrap();
        w.put("~/note", "1");
        w.reboot();
        assert_eq!(cleared(w, "~/")[0].until, "2026-12-26T12:01:00Z");
        w.clock.pass(DAY);
        w.reboot();
        assert_eq!(fs::read_dir(w.base.join("old-roots")).unwrap().count(), 2);
        // The boot erases what is due by itself.
        w.clock.pass(DAY);
        w.reboot();
        assert!(!paths(w, "~/").contains(&"~/note".to_string()));
        // Zero days: nothing stays.
        w.helper().tidy(&w.person, 0).unwrap();
        assert_eq!(fs::read_dir(w.base.join("old-roots")).unwrap().count(), 0);
    });
}

#[test]
fn a_root_that_a_move_still_needs_is_not_erased() {
    world("a_root_that_a_move_still_needs_is_not_erased", |w| {
        w.put("~/Sample/a", "a");
        w.keep("~/Sample").unwrap();
        // As if the power had gone out in the middle, and the move couldn't be finished yet.
        let marker = fs::read_to_string(w.root().join("var/lib/doma-folder-helper/root.json"));
        let marker = marker.unwrap();
        let root = marker
            .split("\"id\":\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap();
        w.power_cut();
        w.start();
        let note = format!(
            r#"{{"version":1,"user":"amber","uid":{},"path":"~/Other","step":"noted","started":"2026-12-24T12:00:00Z","root":"{root}"}}"#,
            w.person.uid
        );
        fs::write(w.base.join("persistent/doma/moves/abc.json"), note).unwrap();
        w.helper().tidy(&w.person, 0).unwrap();
        assert_eq!(fs::read_dir(w.base.join("old-roots")).unwrap().count(), 1);
        w.helper().boot();
        // The boot found that there is nothing to finish, so now it can go.
        assert_eq!(fs::read_dir(w.base.join("old-roots")).unwrap().count(), 0);
    });
}

#[test]
fn included_files_come_along() {
    // docs/PROFILES.md: "The file also survives every restart", kept folder or not.
    world("included_files_come_along", |w| {
        w.put("~/test.txt", "1");
        w.put("~/Code/film/a", "a");
        w.put("~/Code/other", "x");
        w.put("~/Sample/b", "b");
        w.keep("~/Sample").unwrap();
        let carried = ["~/test.txt", "~/Code/film", "~/Sample/b", "~/not there"];
        let carried = carried.iter().map(|p| path(p)).collect();
        w.helper().set_carried(&w.person, carried).unwrap();
        w.put("~/test.txt", "2, not committed");
        w.reboot();
        assert_eq!(w.read("~/test.txt"), "2, not committed");
        assert_eq!(w.read("~/Code/film/a"), "a");
        assert_eq!(w.read("~/Sample/b"), "b");
        assert!(!w.exists("~/Code/other"));
        // It wasn't cleared away, so it isn't listed.
        assert_eq!(paths(w, "~/"), ["~/Code"]);
        assert_eq!(paths(w, "~/Code"), ["~/Code/other"]);
        w.reboot();
        assert_eq!(w.read("~/test.txt"), "2, not committed");
        // Deleted is deleted, although an older root still has it.
        fs::remove_file(w.at("~/test.txt")).unwrap();
        w.reboot();
        assert!(!w.exists("~/test.txt"));
        assert_eq!(w.read("~/Code/film/a"), "a");
        w.assert_tidy();
    });
}

#[test]
fn included_files_survive_a_boot_that_was_cut_short() {
    world("included_files_survive_a_boot_that_was_cut_short", |w| {
        w.put("~/test.txt", "1");
        w.helper()
            .set_carried(&w.person, vec![path("~/test.txt")])
            .unwrap();
        w.power_cut();
        w.start();
        // The power goes out before the helper runs, twice. The newest previous root is empty then.
        w.power_cut();
        w.start();
        w.reboot();
        assert_eq!(w.read("~/test.txt"), "1");
    });
}

#[test]
fn an_included_folder_with_a_kept_one_inside() {
    world("an_included_folder_with_a_kept_one_inside", |w| {
        w.put("~/Sample/A.txt", "a");
        w.put("~/Sample/z.txt", "z");
        w.put("~/Sample/Projects/film", "film");
        w.set_list(&["~/Sample/Projects"]).unwrap();
        w.helper()
            .set_carried(&w.person, vec![path("~/Sample")])
            .unwrap();
        for day in 0..10 {
            w.reboot();
            w.clock.pass(DAY);
            assert_eq!(w.read("~/Sample/A.txt"), "a", "day {day}");
            assert_eq!(w.read("~/Sample/z.txt"), "z", "day {day}");
            assert_eq!(w.read("~/Sample/Projects/film"), "film", "day {day}");
        }
        // Without its rule, the inner folder is an ordinary part of the included one.
        w.put("~/Sample/Projects/film", "changed");
        w.set_list(&[]).unwrap();
        for _ in 0..2 {
            w.reboot();
            assert_eq!(w.read("~/Sample/Projects/film"), "changed");
            assert_eq!(w.read("~/Sample/z.txt"), "z");
        }
        w.assert_tidy();
    });
}

#[test]
fn a_drive_inside_an_included_folder_is_left_out() {
    world("a_drive_inside_an_included_folder_is_left_out", |w| {
        if !w.real {
            return;
        }
        w.put("~/Sample/Drive/x", "from before there was a drive");
        w.put("~/Sample/z.txt", "z");
        w.helper()
            .set_carried(&w.person, vec![path("~/Sample")])
            .unwrap();
        w.power_cut();
        w.start();
        w.folder("~/Sample/Drive");
        let mounted = std::process::Command::new("mount")
            .args(["-t", "tmpfs", "none"])
            .arg(w.at("~/Sample/Drive"))
            .status();
        assert!(mounted.unwrap().success());
        assert!(w.helper().boot().is_empty());
        assert_eq!(w.read("~/Sample/z.txt"), "z");
        assert!(!w.exists("~/Sample/Drive/x"));
    });
}

#[test]
fn an_included_folder_that_arrived_only_in_part() {
    /// Fails when the second file gets its place.
    struct Second(AtomicU32);
    impl Steps for Second {
        fn at(&self, step: Step) -> io::Result<()> {
            match step == Step::Placing && self.0.fetch_add(1, Ordering::SeqCst) == 1 {
                true => Err(Errno::NOSPC),
                false => Ok(()),
            }
        }
    }
    world("an_included_folder_that_arrived_only_in_part", |w| {
        for file in ["a", "b", "c"] {
            w.put(&format!("~/Sample/{file}"), file);
        }
        // The kept folder is made first, so the others arrive one by one.
        w.put("~/Sample/Kept/x", "x");
        w.set_list(&["~/Sample/Kept"]).unwrap();
        w.put("~/other", "other");
        let carried = vec![path("~/Sample"), path("~/other")];
        w.helper().set_carried(&w.person, carried).unwrap();
        // Even without days for cleared files, the only copy of these isn't one of them.
        w.helper().tidy(&w.person, 0).unwrap();
        let problems = w.reboot_with(&w.helper_with(Arc::new(Second(AtomicU32::new(0)))));
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(!w.exists("~/Sample/c"));
        assert_eq!(w.read("~/other"), "other");
        // The session goes on with what is there.
        w.put("~/Sample/a", "newer");
        fs::remove_file(w.at("~/other")).unwrap();
        w.helper().tidy(&w.person, 0).unwrap();
        w.reboot();
        assert_eq!(w.read("~/Sample/a"), "newer");
        assert_eq!(w.read("~/Sample/b"), "b");
        assert_eq!(w.read("~/Sample/c"), "c");
        assert!(!w.exists("~/other"), "deleted is deleted");
        // Everything has arrived now, so the older roots have done their duty.
        assert_eq!(fs::read_dir(w.base.join("old-roots")).unwrap().count(), 0);
        w.assert_tidy();
    });
}

#[test]
fn an_included_file_that_cant_arrive_is_not_erased() {
    world("an_included_file_that_cant_arrive_is_not_erased", |w| {
        w.put("~/test.txt", "1");
        w.helper()
            .set_carried(&w.person, vec![path("~/test.txt")])
            .unwrap();
        w.helper().tidy(&w.person, 0).unwrap();
        for _ in 0..3 {
            let problems = w.reboot_with(&w.helper_with(Arc::new(FailAt(Step::Returning))));
            assert_eq!(problems.len(), 1, "{problems:?}");
            assert!(!w.exists("~/test.txt"));
        }
        w.reboot();
        assert_eq!(w.read("~/test.txt"), "1");
        assert_eq!(fs::read_dir(w.base.join("old-roots")).unwrap().count(), 0);
    });
}

#[test]
fn a_clock_that_is_behind_mixes_nothing_up() {
    world("a_clock_that_is_behind_mixes_nothing_up", |w| {
        w.put("~/test.txt", "1");
        w.put("~/Sample/a", "a");
        w.keep("~/Sample").unwrap();
        w.helper()
            .set_carried(&w.person, vec![path("~/test.txt")])
            .unwrap();
        w.reboot();
        w.put("~/test.txt", "2");
        w.helper()
            .stop_keeping(&w.person, &path("~/Sample"))
            .unwrap();
        w.start_at("2026-12-24T11:00:00Z");
        assert!(w.helper().boot().is_empty());
        assert_eq!(w.read("~/test.txt"), "2");
        // What was cleared away just now went to the root that was in use just now.
        let sample = cleared(w, "~/").into_iter().find(|c| c.path == "~/Sample");
        let id = sample.unwrap().id;
        assert!(id.starts_with("2026-12-24T11-00-00Z/"), "{id}");
    });
}

#[test]
fn a_kept_folder_is_there_before_anything_was_put_in_it() {
    world(
        "a_kept_folder_is_there_before_anything_was_put_in_it",
        |w| {
            w.set_list(&["~/.ssh", "~/Pictures"]).unwrap();
            w.reboot();
            let mode = fs::metadata(w.at("~/.ssh")).unwrap();
            assert_eq!((mode.mode() & 0o777, mode.uid()), (0o700, w.person.uid));
            w.put("~/.ssh/key", "k");
            w.reboot();
            assert_eq!(w.read("~/.ssh/key"), "k");
        },
    );
}

#[test]
fn something_in_the_way_gets_another_name() {
    world("something_in_the_way_gets_another_name", |w| {
        w.put("~/Sample/a", "a");
        w.keep("~/Sample").unwrap();
        w.power_cut();
        w.start();
        // Another service was faster.
        symlink("/tmp", w.root().join("home/amber/Sample")).unwrap();
        assert!(w.helper().boot().is_empty());
        assert_eq!(w.read("~/Sample/a"), "a");
        assert!(w.at("~/Sample 2").is_symlink());
    });
}

#[test]
fn the_home_folder_is_made_if_it_is_missing() {
    world("the_home_folder_is_made_if_it_is_missing", |w| {
        w.put("~/Sample/a", "a");
        w.keep("~/Sample").unwrap();
        w.power_cut();
        w.start();
        fs::remove_dir_all(w.root().join("home")).unwrap();
        assert!(w.helper().boot().is_empty());
        assert_eq!(w.read("~/Sample/a"), "a");
        let home = fs::metadata(w.root().join("home/amber")).unwrap();
        assert_eq!((home.uid(), home.mode() & 0o777), (w.person.uid, 0o700));
    });
}

#[test]
fn a_root_that_wasnt_replaced() {
    // Somebody boots with the reset switched off. Nothing is cleared, and nothing gets lost.
    world("a_root_that_wasnt_replaced", |w| {
        w.put("~/Sample/a", "a");
        w.put("~/Music/song", "la");
        w.keep("~/Sample").unwrap();
        w.keep("~/Music").unwrap();
        w.put("~/Sample/a", "changed");
        w.helper()
            .stop_keeping(&w.person, &path("~/Music"))
            .unwrap();
        w.put("~/Music/song", "la la");
        w.power_cut();
        w.clock.restart();
        assert!(w.helper().boot().is_empty());
        assert_eq!(w.read("~/Sample/a"), "changed");
        assert_eq!(w.read("~/Music/song"), "la la");
        w.reboot();
        assert_eq!(w.read("~/Sample/a"), "changed");
        assert!(!w.exists("~/Music"));
        assert_eq!(paths(w, "~/"), ["~/Music"]);
    });
}

#[test]
fn kept_files_survive_replacement_and_interrupted_boot_but_not_swaps_or_deletion() {
    world(
        "kept_files_survive_replacement_and_interrupted_boot_but_not_swaps_or_deletion",
        |w| {
            let files = [
                "~/Work/note",
                "~/removed",
                "~/link",
                "~/directory",
                "~/via/link",
            ];
            for file in files {
                w.put(file, "original");
            }
            let helper = w.helper();
            assert!(
                helper
                    .set_carried_files(&w.person, vec![], vec![path("~/")])
                    .is_err()
            );
            helper
                .set_carried_files(&w.person, vec![], files.map(path).to_vec())
                .unwrap();
            w.put("~/Work/other", "temporary");
            w.put("~/Work/new", "saved");
            fs::rename(w.at("~/Work/new"), w.at("~/Work/note")).unwrap();
            for file in ["~/removed", "~/link", "~/directory", "~/via/link"] {
                fs::remove_file(w.at(file)).unwrap();
            }
            fs::remove_dir(w.at("~/via")).unwrap();
            symlink("Work", w.at("~/via")).unwrap();
            symlink("Work/note", w.at("~/link")).unwrap();
            w.put("~/directory/private", "temporary");
            w.power_cut();
            w.start();
            w.power_cut();
            w.start();
            w.reboot();
            assert_eq!(w.read("~/Work/note"), "saved");
            for file in [
                "~/removed",
                "~/link",
                "~/directory",
                "~/via",
                "~/Work/other",
            ] {
                assert!(fs::symlink_metadata(w.at(file)).is_err(), "{file}");
            }
            fs::remove_file(w.at("~/Work/note")).unwrap();
            w.reboot();
            assert!(!w.exists("~/Work/note"));
        },
    );
}
