//! Acceptance test 16 in docs/TESTING.md without a virtual machine: "Cut the power at every step of **Keep after
//! restart**. Every file is complete afterwards, in the kept folder or in the previous root."
//!
//! A second process does the work and kills itself at one step after the other. After that, either the computer starts
//! again, or only the helper does. What this can't show is a disk that hasn't written everything yet. The order of
//! writing is checked here through the notes, and for real by `vm-power-cut`, at the most dangerous step (`--pause-at`).

mod common;

use common::{Seen, World, is_killed, path, tree, world};
use doma_folder_helper::disk;
use doma_folder_helper::job::{Cancel, NoSteps, Quiet, Step, Steps};
use rustix::fd::OwnedFd;
use rustix::io::{self, Errno};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::os::unix::fs::{MetadataExt, symlink};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

/// What a step does in a test.
#[derive(Clone, Copy, PartialEq)]
enum End {
    /// The process is gone at once, as after a power cut.
    Kill,
    /// The disk reports an error, once.
    Fail,
}

/// Counts steps, writes them down, and ends the work at one of them.
struct Counting {
    count: AtomicU32,
    /// 0 never ends it.
    at: u32,
    end: End,
    log: Mutex<fs::File>,
    /// Somebody who saves a file at the last moment, through a folder that was opened before the move.
    late: Option<(Step, OwnedFd)>,
}

impl Counting {
    fn new(w: &World, at: u32, end: End, late: Option<(Step, OwnedFd)>) -> Self {
        let log = fs::File::create(w.base.join("steps")).unwrap();
        Counting {
            count: AtomicU32::new(0),
            at,
            end,
            log: Mutex::new(log),
            late,
        }
    }
}

impl Steps for Counting {
    fn at(&self, step: Step) -> io::Result<()> {
        writeln!(self.log.lock().unwrap(), "{step}").unwrap();
        if let Some((when, folder)) = &self.late
            && *when == step
        {
            save_late(folder);
        }
        if self.count.fetch_add(1, Ordering::SeqCst) + 1 != self.at {
            return Ok(());
        }
        match self.end {
            End::Kill => {
                let me = rustix::process::getpid();
                rustix::process::kill_process(me, rustix::process::Signal::KILL).unwrap();
                unreachable!()
            }
            End::Fail => Err(Errno::IO),
        }
    }
}

const LATE: &str = "saved at the last moment";

/// Saves the way most programs do: a new file takes the name of the old one. And a new file in a new folder.
fn save_late(folder: &OwnedFd) {
    use rustix::fd::AsRawFd;
    let base = std::path::PathBuf::from(format!("/proc/self/fd/{}", folder.as_raw_fd()));
    let owner = fs::metadata(&base).unwrap();
    let give = |p: &std::path::Path| {
        std::os::unix::fs::chown(p, Some(owner.uid()), Some(owner.gid())).unwrap();
    };
    fs::write(base.join(".notes.tmp"), LATE).unwrap();
    give(&base.join(".notes.tmp"));
    fs::rename(base.join(".notes.tmp"), base.join("notes")).unwrap();
    if !base.join("late").exists() {
        fs::create_dir(base.join("late")).unwrap();
        give(&base.join("late"));
    }
    fs::write(base.join("late/file"), LATE).unwrap();
    give(&base.join("late/file"));
}

/// A folder with one of everything.
fn fill(w: &World) {
    w.put("~/Sample/notes", "notes");
    w.put("~/Sample/Projects/film/scene 1", vec![b'x'; 300_000]);
    w.put("~/Sample/Projects/empty", "");
    fs::hard_link(w.at("~/Sample/notes"), w.at("~/Sample/Projects/same notes")).unwrap();
    symlink("film/scene 1", w.at("~/Sample/Projects/link")).unwrap();
    w.give(&w.at("~/Sample/Projects/link"));
    w.folder("~/Sample/nothing in it");
}

/// The end of a process that was told to end at a step.
fn child_ends(w: &World, test: &str, at: u32, late: &str) -> bool {
    let variables = [
        ("DOMA_TEST_AT", at.to_string()),
        ("DOMA_TEST_LATE", late.to_string()),
    ];
    is_killed(w.child(test, &variables))
}

/// The steps that the last process went through.
fn steps(w: &World) -> Vec<String> {
    let text = fs::read_to_string(w.base.join("steps")).unwrap();
    text.lines().map(ToString::to_string).collect()
}

/// Runs only as a process of its own, started by the tests below.
#[test]
fn child_keeps() {
    let Ok(at) = std::env::var("DOMA_TEST_AT") else {
        return;
    };
    world("child_keeps", |w| {
        let late = match std::env::var("DOMA_TEST_LATE").unwrap().parse::<Step>() {
            Ok(step) => Some((step, disk::open_own(&w.at("~/Sample")).unwrap())),
            Err(_) => None,
        };
        let steps = Counting::new(w, at.parse().unwrap(), End::Kill, late);
        w.keep_with(&w.helper_with(Arc::new(steps)), "~/Sample")
            .unwrap();
    });
}

#[test]
fn child_boots() {
    let Ok(at) = std::env::var("DOMA_TEST_AT") else {
        return;
    };
    world("child_boots", |w| {
        let steps = Counting::new(w, at.parse().unwrap(), End::Kill, None);
        let problems = w.helper_with(Arc::new(steps)).boot();
        assert!(problems.is_empty(), "{problems:?}");
    });
}

/// Files and links with everything about them, but folders without their times: a folder that was put together again
/// has the time at which that happened.
fn files(tree: BTreeMap<String, Seen>) -> BTreeMap<String, Seen> {
    tree.into_iter()
        .map(|(path, mut seen)| {
            if seen.mode & 0o170000 == 0o040000 {
                seen.modified = (0, 0);
            }
            (path, seen)
        })
        .collect()
}

/// Every file is complete, in the kept folder or in the previous root.
fn assert_complete(w: &World, expected: &BTreeMap<String, Seen>, what: &str) -> bool {
    let kept = w.list() == ["~/Sample"];
    let folder = match kept {
        true => w.at("~/Sample"),
        false => {
            assert!(!w.exists("~/Sample"), "{what}: temporary, but still there");
            w.previous().join("home/amber/Sample")
        }
    };
    let found = files(tree(&folder));
    assert_eq!(&found, expected, "{what}, kept: {kept}");
    w.assert_tidy();
    // One more restart changes nothing about that.
    if kept {
        w.reboot();
        assert_eq!(&files(tree(&w.at("~/Sample"))), expected, "{what}, later");
        w.assert_tidy();
    }
    kept
}

/// Kills the move at every step and starts the computer again.
fn cut_everywhere(w: &World, in_memory: bool) {
    let mut seen = BTreeSet::new();
    let mut finished = 0;
    for at in 1.. {
        w.renew(in_memory);
        fill(w);
        let expected = files(tree(&w.at("~/Sample")));
        let killed = child_ends(w, "child_keeps", at, "");
        let done = steps(w);
        let last = done.last().cloned().unwrap_or_default();
        w.reboot();
        let kept = assert_complete(w, &expected, &format!("step {at}, {last}"));
        if !killed {
            break;
        }
        // From the moment the note is on the disk, the folder will be kept, whatever happens.
        assert_eq!(
            kept,
            done.contains(&"saved".to_string()) && noted(&done),
            "{last}"
        );
        finished += u32::from(kept);
        seen.extend(done);
    }
    for step in [
        "saving",
        "saved",
        "noted",
        "copying",
        "checked",
        "copied",
        "placing",
        "placed",
        "switching",
        "mounted",
        "compared",
        "listed",
        "finished",
    ] {
        assert!(seen.contains(step), "never got to {step}: {seen:?}");
    }
    // Nearly every step comes after the note.
    assert!(finished > seen.len() as u32, "only {finished}");
}

/// Whether the note was written. The marker of the root is saved before it, so the first file isn't the note.
fn noted(done: &[String]) -> bool {
    done.iter().filter(|s| *s == "saved").count() >= 2
}

#[test]
fn a_power_cut_at_every_step() {
    world("a_power_cut_at_every_step", |w| cut_everywhere(w, false));
}

#[test]
fn a_power_cut_at_every_step_without_btrfs() {
    world("a_power_cut_at_every_step_without_btrfs", |w| {
        cut_everywhere(w, true)
    });
}

/// Runs only as a process of its own, started by the test below.
#[test]
fn child_lists() {
    let Ok(at) = std::env::var("DOMA_TEST_AT") else {
        return;
    };
    world("child_lists", |w| {
        let steps = Counting::new(w, at.parse().unwrap(), End::Kill, None);
        let list = ["~/Music", "~/Later"].map(path);
        let cancel = Arc::new(Cancel::new().unwrap());
        w.helper_with(Arc::new(steps))
            .set_list(&w.person, &list, &Quiet, &cancel)
            .unwrap();
    });
}

#[test]
fn a_power_cut_at_every_step_of_a_list() {
    world("a_power_cut_at_every_step_of_a_list", |w| {
        let mut was_kept = false;
        for at in 1.. {
            w.renew(true);
            w.put("~/Music/song", "song");
            let killed = child_ends(w, "child_lists", at, "");
            let what = format!("step {at}, {:?}", steps(w).last());
            w.reboot();
            // The notes about all of them are there at the same time, also about the one that nobody has made yet.
            let kept = !w.list().is_empty();
            assert!(kept || !was_kept, "{what}");
            if kept {
                assert_eq!(w.list().len(), 2, "{what}");
                assert_eq!(w.read("~/Music/song"), "song", "{what}");
                assert!(w.exists("~/Later"), "{what}");
            }
            w.assert_tidy();
            was_kept = kept;
            if !killed {
                break;
            }
        }
        assert!(was_kept);
    });
}

#[test]
fn a_file_saved_at_the_last_moment_survives_every_cut() {
    world("a_file_saved_at_the_last_moment_survives_every_cut", |w| {
        // After the last comparison, after the copy got its place, and right after the mount.
        for late in [Step::Checked, Step::Placed, Step::Switching, Step::Mounted] {
            for at in 1.. {
                w.renew(true);
                fill(w);
                let killed = child_ends(w, "child_keeps", at, late.name());
                let done = steps(w);
                let saved = done.iter().any(|s| s == late.name());
                w.reboot();
                let what = format!("saved at {late}, cut at step {at}: {:?}", done.last());
                if w.list() == ["~/Sample"] && saved {
                    assert_eq!(w.read("~/Sample/notes"), LATE, "{what}");
                    assert_eq!(w.read("~/Sample/late/file"), LATE, "{what}");
                    assert_eq!(w.read("~/Sample/Projects/same notes"), "notes", "{what}");
                    let names: Vec<_> = tree(&w.at("~/Sample")).into_keys().collect();
                    assert_eq!(names.len(), 10, "{what}: {names:?}");
                } else if !saved && w.list() == ["~/Sample"] {
                    assert_eq!(w.read("~/Sample/notes"), "notes", "{what}");
                }
                w.assert_tidy();
                if !killed {
                    break;
                }
            }
        }
    });
}

#[test]
fn a_second_cut_while_the_first_one_is_repaired() {
    world("a_second_cut_while_the_first_one_is_repaired", |w| {
        w.renew(true);
        fill(w);
        child_ends(w, "child_keeps", 0, "");
        let all = steps(w);
        // One place for each stage that a note can be in.
        let place = |name: &str| all.iter().position(|s| s == name).unwrap() as u32 + 1;
        for first in ["noted", "copied", "switching", "mounted", "compared"].map(place) {
            for second in 1.. {
                w.renew(true);
                fill(w);
                let expected = files(tree(&w.at("~/Sample")));
                assert!(child_ends(w, "child_keeps", first, ""));
                w.power_cut();
                w.start();
                let killed = child_ends(w, "child_boots", second, "");
                let what = format!("cut at {first}, then at {second}: {:?}", steps(w).last());
                // The home folder that the second boot had begun with is in a previous root now.
                w.reboot();
                assert_eq!(w.list(), ["~/Sample"], "{what}");
                assert_eq!(files(tree(&w.at("~/Sample"))), expected, "{what}");
                w.assert_tidy();
                if !killed {
                    break;
                }
            }
        }
    });
}

#[test]
fn only_the_helper_dies() {
    // The computer goes on, so programs may have the folder open and go on writing. The next helper takes over.
    world("only_the_helper_dies", |w| {
        if !w.real {
            // What stands in for mounts would die with the helper.
            return;
        }
        for at in 1.. {
            w.renew(true);
            fill(w);
            let killed = child_ends(w, "child_keeps", at, "");
            let last = steps(w).last().cloned().unwrap_or_default();
            let what = format!("step {at}, {last}");
            assert_eq!(w.read("~/Sample/notes"), "notes", "{what}, at once");
            w.helper().go_on();
            assert_eq!(w.read("~/Sample/notes"), "notes", "{what}, afterwards");
            w.put("~/Sample/notes", "written meanwhile");
            w.put("~/Sample/new", "new");
            w.reboot();
            if w.list() == ["~/Sample"] {
                assert_eq!(w.read("~/Sample/notes"), "written meanwhile", "{what}");
                assert_eq!(w.read("~/Sample/new"), "new", "{what}");
                assert_eq!(tree(&w.at("~/Sample")).len(), 9, "{what}");
            } else {
                let before = w.previous().join("home/amber/Sample/notes");
                assert_eq!(fs::read_to_string(before).unwrap(), "written meanwhile");
            }
            w.assert_tidy();
            if !killed {
                break;
            }
        }
    });
}

#[test]
fn an_error_at_every_step() {
    world("an_error_at_every_step", |w| {
        for at in 1.. {
            w.renew(true);
            fill(w);
            let expected = files(tree(&w.at("~/Sample")));
            let failing = Arc::new(Counting::new(w, at, End::Fail, None));
            let result = w.keep_with(&w.helper_with(failing.clone()), "~/Sample");
            let last = steps(w).last().cloned().unwrap_or_default();
            let what = format!("step {at}, {last}: {result:?}");
            // Whatever happened, Amber sees all her files.
            assert_eq!(files(tree(&w.at("~/Sample"))), expected, "{what}");
            let Err(e) = result else {
                assert!(
                    failing.count.load(Ordering::SeqCst) < at,
                    "an error was swallowed: {what}"
                );
                break;
            };
            assert!(e.message.ends_with('.'), "{e}");
            let promised = e.message.contains("Doma finishes this");
            if !promised && w.list().is_empty() {
                // Then nothing is left of the attempt.
                w.assert_tidy();
            }
            // Trying again works, without a restart in between.
            if at % 2 == 0 {
                w.keep("~/Sample")
                    .unwrap_or_else(|e| panic!("{what}, again: {e}"));
                w.assert_tidy();
                assert_eq!(files(tree(&w.at("~/Sample"))), expected, "{what}, again");
            }
            w.reboot();
            if promised || at % 2 == 0 {
                assert_eq!(w.list(), ["~/Sample"], "{what}");
            }
            assert_complete(w, &expected, &what);
        }
    });
}

#[test]
fn a_power_cut_at_every_step_of_clearing() {
    world("a_power_cut_at_every_step_of_clearing", |w| {
        let mut seen = BTreeSet::new();
        for at in 1.. {
            w.renew(true);
            fill(w);
            w.put("~/Sample/Kept/x", "x");
            w.set_list(&["~/Sample", "~/Sample/Kept"]).unwrap();
            w.put("~/Sample/notes", "changed since it was kept");
            w.helper()
                .stop_keeping(&w.person, &path("~/Sample"))
                .unwrap();
            let mut expected = files(tree(&w.at("~/Sample")));
            expected.retain(|path, _| !path.starts_with("/Kept"));
            w.power_cut();
            w.start();
            let killed = child_ends(w, "child_boots", at, "");
            let done = steps(w);
            let what = format!("step {at}, {:?}", done.last());
            seen.extend(done);
            w.reboot();
            assert_eq!(w.list(), ["~/Sample/Kept"], "{what}");
            assert_eq!(w.read("~/Sample/Kept/x"), "x", "{what}");
            assert!(!w.exists("~/Sample/notes"), "{what}");
            // Complete in one of the two previous roots that this can have begun with.
            let complete = fs::read_dir(w.base.join("old-roots")).unwrap().any(|root| {
                let folder = root.unwrap().path().join("home/amber/Sample");
                folder.exists() && {
                    let mut found = files(tree(&folder));
                    found.retain(|path, _| !path.starts_with("/Kept"));
                    found == expected
                }
            });
            assert!(complete, "{what}");
            w.assert_tidy();
            if !killed {
                break;
            }
        }
        for step in ["clearing", "cleared", "removing", "removed"] {
            assert!(seen.contains(step), "never got to {step}: {seen:?}");
        }
    });
}

#[test]
fn an_error_at_every_step_of_clearing_and_kept_again() {
    // The start goes on after a problem, so there is a whole session before the next one tries again.
    world("an_error_at_every_step_of_clearing_and_kept_again", |w| {
        w.renew(true);
        fill(w);
        child_ends(w, "child_keeps", 0, "");
        let all = steps(w);
        let place = |name: &str| all.iter().position(|s| s == name).unwrap() as u32 + 1;
        // The power stays on, or goes out while the folder is on its way back.
        let cuts = [0, place("copied"), place("switching"), place("compared")];
        for at in 1.. {
            let mut was_reached = false;
            for cut in cuts {
                w.renew(true);
                fill(w);
                w.keep("~/Sample").unwrap();
                w.helper()
                    .stop_keeping(&w.person, &path("~/Sample"))
                    .unwrap();
                w.power_cut();
                w.start();
                let failing = Arc::new(Counting::new(w, at, End::Fail, None));
                let problems = w.helper_with(failing.clone()).boot();
                was_reached |= failing.count.load(Ordering::SeqCst) >= at;
                let what = format!("step {at}, {:?}, then {cut}: {problems:?}", steps(w).last());
                w.put("~/Sample/new work", "weeks of it");
                w.folder("~/Sample/new folder");
                child_ends(w, "child_keeps", cut, "");
                for _ in 0..2 {
                    w.reboot();
                    assert_eq!(w.list(), ["~/Sample"], "{what}");
                    assert_eq!(w.read("~/Sample/new work"), "weeks of it", "{what}");
                }
                w.assert_tidy();
                // What was there before is in one of the two places.
                let mut places = vec![w.at("~/Sample")];
                for root in fs::read_dir(w.base.join("old-roots")).unwrap() {
                    places.push(root.unwrap().path().join("home/amber/Sample"));
                }
                let is_there = places
                    .iter()
                    .any(|p| fs::read_to_string(p.join("notes")).is_ok_and(|text| text == "notes"));
                assert!(is_there, "{what}");
            }
            if !was_reached {
                break;
            }
        }
    });
}

#[test]
fn an_error_at_every_step_of_the_repair_and_a_session_after_it() {
    world(
        "an_error_at_every_step_of_the_repair_and_a_session_after_it",
        |w| {
            w.renew(true);
            fill(w);
            child_ends(w, "child_keeps", 0, "");
            let all = steps(w);
            let place = |name: &str| all.iter().position(|s| s == name).unwrap() as u32 + 1;
            for first in ["noted", "copied", "switching", "mounted", "compared"].map(place) {
                for at in 1.. {
                    w.renew(true);
                    fill(w);
                    let expected = files(tree(&w.at("~/Sample")));
                    assert!(child_ends(w, "child_keeps", first, ""));
                    w.power_cut();
                    w.start();
                    let failing = Arc::new(Counting::new(w, at, End::Fail, None));
                    let problems = w.helper_with(failing.clone()).boot();
                    let what = format!("cut at {first}, error at {at}: {problems:?}");
                    // Signing in: the profile service sends its list.
                    w.set_list(&["~/Sample"])
                        .unwrap_or_else(|e| panic!("{what}, the list: {e}"));
                    assert_eq!(files(tree(&w.at("~/Sample"))), expected, "{what}");
                    w.reboot();
                    assert_eq!(w.list(), ["~/Sample"], "{what}");
                    assert_eq!(files(tree(&w.at("~/Sample"))), expected, "{what}, later");
                    w.assert_tidy();
                    if failing.count.load(Ordering::SeqCst) < at {
                        break;
                    }
                }
            }
        },
    );
}

#[test]
fn a_full_disk_hides_no_folder() {
    world("a_full_disk_hides_no_folder", |w| {
        struct Full;
        impl Steps for Full {
            fn at(&self, step: Step) -> io::Result<()> {
                match step {
                    Step::Saving => Err(Errno::NOSPC),
                    _ => Ok(()),
                }
            }
        }
        fill(w);
        let expected = files(tree(&w.at("~/Sample")));
        w.keep("~/Sample").unwrap();
        w.power_cut();
        w.start();
        let problems = w.helper_with(Arc::new(Full)).boot();
        assert!(
            problems.iter().any(|e| e.message.contains("disk is full")),
            "{problems:?}"
        );
        assert_eq!(files(tree(&w.at("~/Sample"))), expected);
        // Its owner makes room, and the next start is an ordinary one.
        fs::remove_file(w.at("~/Sample/Projects/film/scene 1")).unwrap();
        let expected = files(tree(&w.at("~/Sample")));
        w.reboot();
        assert_eq!(files(tree(&w.at("~/Sample"))), expected);
        w.assert_tidy();
    });
}

#[test]
fn a_refused_mount_loses_nothing() {
    world("a_refused_mount_loses_nothing", |w| {
        struct Refusing;
        impl doma_folder_helper::mounter::Mounter for Refusing {
            fn mount(
                &self,
                _: rustix::fd::BorrowedFd<'_>,
                _: rustix::fd::BorrowedFd<'_>,
            ) -> io::Result<OwnedFd> {
                Err(Errno::PERM)
            }
            fn unmount(&self, _: OwnedFd) -> io::Result<()> {
                Ok(())
            }
        }
        fill(w);
        let expected = files(tree(&w.at("~/Sample")));
        let helper = doma_folder_helper::Helper::new(
            w.places(),
            Arc::new(Refusing),
            Arc::new(NoSteps),
            w.clock.clone(),
        );
        let cancel = Arc::new(Cancel::new().unwrap());
        let e = helper
            .keep(&w.person, &path("~/Sample"), &Quiet, &cancel)
            .unwrap_err();
        assert_eq!(
            e.message,
            "~/Sample can't be mounted: the system doesn't allow it. Every file is safe. Restart the computer, and Doma finishes this."
        );
        assert_eq!(files(tree(&w.at("~/Sample"))), expected);
        w.put("~/Sample/notes", "edited before the restart");
        w.reboot();
        assert_eq!(w.list(), ["~/Sample"]);
        assert_eq!(w.read("~/Sample/notes"), "edited before the restart");
        assert_eq!(tree(&w.at("~/Sample")).len(), expected.len());
    });
}
