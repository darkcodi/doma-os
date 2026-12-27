//! The versions of the system that are on the disk.
//!
//! NixOS calls them generations. Each is a numbered link beside the system profile, and the profile itself is a link to
//! the one that starts by default. This module only reads them; changes are in [`crate::change`].

use crate::error::{Error, Result};
use crate::files::MOST_LIST;
use crate::journal::Journal;
use crate::machine::{resolved, text_up_to};
use crate::places::Places;
use doma_bus::types;
use jiff::Timestamp;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// One version of the system.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Generation {
    pub number: u64,
    /// Its place in the Nix store.
    pub system: PathBuf,
    pub made: Timestamp,
}

/// All of them, the oldest first.
pub fn all(places: &Places) -> Result<Vec<Generation>> {
    let folder = &places.profiles;
    let mut all = Vec::new();
    let entries = std::fs::read_dir(folder).map_err(|error| Error::io(folder, error))?;
    for entry in entries {
        let entry = entry.map_err(|error| Error::io(folder, error))?;
        let name = entry.file_name();
        let Some(number) = name.to_str().and_then(number_in) else {
            continue;
        };
        let link = entry.path();
        // One that leads nowhere can't be switched to, and one outside of the store isn't NixOS's.
        let target = std::fs::read_link(&link).map_err(|error| Error::io(&link, error))?;
        let Ok(system) = places.in_store(&target) else {
            tracing::warn!("{} isn't a system", link.display());
            continue;
        };
        if !system.exists() {
            tracing::warn!("{} is gone", system.display());
            continue;
        }
        let made = std::fs::symlink_metadata(&link).and_then(|found| found.modified());
        let made = made.map_err(|error| Error::io(&link, error))?;
        all.push(Generation {
            number,
            system,
            made: Timestamp::try_from(made).unwrap_or(Timestamp::UNIX_EPOCH),
        });
    }
    all.sort_by_key(|generation| generation.number);
    Ok(all)
}

/// The number of the generation that starts by default.
pub fn default(places: &Places) -> Option<u64> {
    let target = std::fs::read_link(places.profile()).ok()?;
    number_in(target.file_name()?.to_str()?)
}

pub fn find(places: &Places, number: u64) -> Result<Generation> {
    all(places)?
        .into_iter()
        .find(|generation| generation.number == number)
        .ok_or_else(|| Error::not_found("This version isn't on the disk any more."))
}

/// For the bus: the newest first.
pub fn list(places: &Places) -> Result<Vec<types::Generation>> {
    let all = all(places)?;
    let current = running(places, &all, &places.running);
    let booted = running(places, &all, &places.booted);
    let list = all.iter().rev().map(|generation| types::Generation {
        number: generation.number,
        system: generation.system.display().to_string(),
        snapshot: snapshot_of(&generation.system),
        time: generation.made.to_string(),
        current: Some(generation.number) == current,
        booted: Some(generation.number) == booted,
    });
    Ok(list.collect())
}

/// Which generation a link such as `/run/current-system` belongs to.
///
/// Two generations can have the same system, after going back and forth. Then it is the default one, or else the newest.
pub fn running(places: &Places, all: &[Generation], link: &Path) -> Option<u64> {
    let system = resolved(link)?;
    let same = |generation: &&Generation| resolved(&generation.system).as_ref() == Some(&system);
    let default = default(places);
    all.iter()
        .filter(same)
        .map(|generation| generation.number)
        .max_by_key(|&number| (Some(number) == default, number))
}

/// The version to start for a system: the newest one that has it. One that didn't start only counts if there is no other, because
/// the boot menu may skip its entry.
pub fn with(all: &[Generation], journal: &Journal, system: &Path) -> Option<u64> {
    let same = || {
        all.iter()
            .rev()
            .filter(|one| one.system == system)
            .map(|one| one.number)
    };
    same()
        .find(|number| !journal.was_passed_over(*number))
        .or_else(|| same().next())
}

/// The snapshot a system says it was built from.
///
/// The system has the whole list of the snapshot, with a line for each file. A Doma build that isn't a release brings
/// thousands of them.
pub fn snapshot_of(system: &Path) -> Option<String> {
    #[derive(serde::Deserialize)]
    struct List {
        id: String,
    }
    let text = text_up_to(&system.join("doma/snapshot.json"), MOST_LIST as u64)?;
    let list: List = serde_json::from_str(&text).ok()?;
    Some(list.id)
}

/// The generations to remove, so that earlier versions stay for this many days.
///
/// Never the running one, the one the computer was started with, the default one, or the newest one, which is where a
/// visit in History came from. Never the one before any of the first three either, so that there is always a way back:
/// the one that ran when it was made, and the one that ran last, wherever those are in the list. The next lower number
/// could be an update that the owner went back from.
///
/// The days count from when a version was replaced, not from when it was made. Otherwise a version that ran for weeks
/// would go away together with the update that replaced it.
pub fn too_old(
    places: &Places,
    all: &[Generation],
    journal: &Journal,
    days: u32,
    now: Timestamp,
) -> Vec<u64> {
    let mut keep: BTreeSet<u64> = all.last().map(|newest| newest.number).into_iter().collect();
    let in_use = [
        running(places, all, &places.running),
        running(places, all, &places.booted),
        default(places),
    ];
    if in_use[0].is_none() && in_use[2].is_none() {
        // Without knowing what runs, nothing is safe to remove.
        return Vec::new();
    }
    keep.extend(journal.left_last(in_use[0]));
    for number in in_use.into_iter().flatten() {
        keep.insert(number);
        let known = journal
            .before(number)
            .filter(|before| all.iter().any(|other| other.number == *before));
        let lower = || all.iter().rev().find(|other| other.number < number);
        keep.extend(known.or_else(|| lower().map(|before| before.number)));
    }
    let age = i64::from(days) * 24 * 60 * 60;
    let replaced = |index: usize| {
        let one = &all[index];
        // Without a better source, it was replaced when the next one was made.
        let next = || all.get(index + 1).map(|next| next.made);
        let when = journal.ran(one.number).or_else(next)?;
        Some(when.max(one.made))
    };
    all.iter()
        .enumerate()
        .filter(|(_, generation)| !keep.contains(&generation.number))
        .filter(|&(index, _)| {
            replaced(index)
                .is_some_and(|when| now.as_second().saturating_sub(when.as_second()) >= age)
        })
        .map(|(_, generation)| generation.number)
        .collect()
}

/// `system-12-link` is number 12.
fn number_in(name: &str) -> Option<u64> {
    let number = name.strip_prefix("system-")?.strip_suffix("-link")?;
    let digits = !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit());
    digits.then(|| number.parse().ok()).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::places::tests::inside;
    use rustix::fs::{AtFlags, CWD, Timespec, Timestamps};
    use std::fs;
    use std::os::unix::fs::symlink;

    const HASH: &str = "1zwi6bgrgmvrb4z318v1xwxyv4rm8fl";
    const DAY: i64 = 24 * 60 * 60;
    const NOW: i64 = 1_800_000_000;

    /// Generations with a number, the last character of their system's hash and an age in days.
    fn computer(folder: &Path, generations: &[(u64, char, i64)]) -> Places {
        let places = inside(folder);
        fs::create_dir_all(folder.join("run")).unwrap();
        fs::create_dir_all(&places.profiles).unwrap();
        for &(number, mark, age) in generations {
            let system = system(&places, mark);
            fs::create_dir_all(system.join("doma")).unwrap();
            let id = format!(r#"{{"id":"sha256-{mark}"}}"#);
            fs::write(system.join("doma/snapshot.json"), id).unwrap();
            let link = places.profiles.join(format!("system-{number}-link"));
            symlink(&system, &link).unwrap();
            let time = Timespec {
                tv_sec: NOW - age * DAY,
                tv_nsec: 0,
            };
            let times = Timestamps {
                last_access: time,
                last_modification: time,
            };
            rustix::fs::utimensat(CWD, &link, &times, AtFlags::SYMLINK_NOFOLLOW).unwrap();
        }
        places
    }

    fn system(places: &Places, mark: char) -> PathBuf {
        places
            .store
            .join(format!("{HASH}{mark}-nixos-system-desktop"))
    }

    fn uses(places: &Places, default: u64, running: char, booted: char) {
        for link in [&places.profile(), &places.running, &places.booted] {
            let _ = fs::remove_file(link);
        }
        symlink(format!("system-{default}-link"), places.profile()).unwrap();
        symlink(system(places, running), &places.running).unwrap();
        symlink(system(places, booted), &places.booted).unwrap();
    }

    fn removed(places: &Places, days: u32) -> Vec<u64> {
        removed_with(places, &Journal::default(), days)
    }

    fn removed_with(places: &Places, journal: &Journal, days: u32) -> Vec<u64> {
        too_old(places, &all(places).unwrap(), journal, days, ago(0))
    }

    fn ago(days: i64) -> Timestamp {
        Timestamp::from_second(NOW - days * DAY).unwrap()
    }

    #[test]
    fn the_list_says_what_runs() {
        let folder = tempfile::tempdir().unwrap();
        let places = computer(folder.path(), &[(9, 'a', 3), (10, 'b', 2), (11, 'c', 1)]);
        uses(&places, 11, 'c', 'b');
        // Things that aren't generations of the system.
        symlink(system(&places, 'a'), places.profiles.join("system-x-link")).unwrap();
        symlink("/etc", places.profiles.join("system-12-link")).unwrap();
        symlink(system(&places, 'z'), places.profiles.join("system-13-link")).unwrap();
        symlink(system(&places, 'a'), places.profiles.join("other-14-link")).unwrap();
        fs::create_dir(places.profiles.join("per-user")).unwrap();

        let list = list(&places).unwrap();
        let short: Vec<_> = list
            .iter()
            .map(|g| (g.number, g.snapshot.as_deref(), g.current, g.booted))
            .collect();
        assert_eq!(
            short,
            [
                (11, Some("sha256-c"), true, false),
                (10, Some("sha256-b"), false, true),
                (9, Some("sha256-a"), false, false),
            ]
        );
        assert_eq!(list[0].time, "2027-01-14T08:00:00Z");
    }

    #[test]
    fn a_system_without_a_snapshot_is_still_listed() {
        let folder = tempfile::tempdir().unwrap();
        let places = computer(folder.path(), &[(1, 'a', 1), (2, 'b', 1)]);
        fs::remove_file(system(&places, 'a').join("doma/snapshot.json")).unwrap();
        fs::write(system(&places, 'b').join("doma/snapshot.json"), "{").unwrap();
        let list = list(&places).unwrap();
        assert_eq!(list.len(), 2);
        assert!(list.iter().all(|generation| generation.snapshot.is_none()));
        assert!(list.iter().all(|generation| !generation.current));
    }

    #[test]
    fn two_generations_with_one_system() {
        let folder = tempfile::tempdir().unwrap();
        let places = computer(folder.path(), &[(1, 'a', 3), (2, 'b', 2), (3, 'a', 1)]);
        let current = |default| {
            uses(&places, default, 'a', 'a');
            running(&places, &all(&places).unwrap(), &places.running)
        };
        assert_eq!(current(1), Some(1));
        assert_eq!(current(3), Some(3));
        assert_eq!(current(2), Some(3));
    }

    #[test]
    fn earlier_versions_stay_for_some_days_after_they_were_replaced() {
        let folder = tempfile::tempdir().unwrap();
        // Number 2 ran for 20 days and was replaced 5 days ago.
        let places = computer(
            folder.path(),
            &[
                (1, 'a', 30),
                (2, 'b', 25),
                (3, 'c', 5),
                (4, 'd', 2),
                (5, 'f', 1),
            ],
        );
        uses(&places, 5, 'f', 'f');
        assert_eq!(removed(&places, 7), [1]);
        assert_eq!(removed(&places, 5), [1, 2]);
        assert_eq!(removed(&places, 26), [0u64; 0]);
        assert_eq!(removed(&places, u32::MAX), [0u64; 0]);
    }

    #[test]
    fn the_current_one_and_the_one_before_always_stay() {
        let folder = tempfile::tempdir().unwrap();
        let old = [
            (1, 'a', 90),
            (3, 'b', 80),
            (4, 'c', 70),
            (6, 'd', 60),
            (7, 'f', 50),
        ];
        let places = computer(folder.path(), &old);
        uses(&places, 7, 'f', 'f');
        assert_eq!(removed(&places, 0), [1, 3, 4]);
        // The next start brings number 6, but number 4 still runs. The computer was started with number 3.
        uses(&places, 6, 'c', 'b');
        assert_eq!(removed(&places, 0), [0u64; 0]);
        // On a visit to number 3, the way back to number 7 stays as well.
        uses(&places, 3, 'b', 'b');
        assert_eq!(removed(&places, 0), [4, 6]);
    }

    #[test]
    fn nothing_goes_while_nobody_knows_what_runs() {
        let folder = tempfile::tempdir().unwrap();
        let places = computer(folder.path(), &[(1, 'a', 90), (2, 'b', 80), (3, 'c', 70)]);
        assert_eq!(removed(&places, 0), [0u64; 0]);
    }

    #[test]
    fn a_clock_that_was_wrong_removes_nothing_early() {
        let folder = tempfile::tempdir().unwrap();
        // Number 2 was made while the clock was years behind. Number 1 was replaced after it was made.
        let places = computer(
            folder.path(),
            &[(1, 'a', 3), (2, 'b', 9000), (3, 'c', 1), (4, 'd', 0)],
        );
        uses(&places, 4, 'd', 'd');
        assert_eq!(removed(&places, 7), [0u64; 0]);
    }

    #[test]
    fn a_version_that_ran_until_today_isnt_old() {
        let folder = tempfile::tempdir().unwrap();
        // Number 5 was a bad update. The owner went back to number 3, used it for 20 days, and installs an app today.
        let places = computer(
            folder.path(),
            &[
                (1, 'a', 40),
                (2, 'b', 30),
                (3, 'c', 22),
                (4, 'd', 21),
                (5, 'f', 20),
                (6, 'g', 0),
            ],
        );
        let mut journal = Journal::default();
        let all = all(&places).unwrap();
        uses(&places, 5, 'f', 'f');
        journal.look(&places, &all, ago(20), "one");
        uses(&places, 3, 'c', 'c');
        journal.look(&places, &all, ago(0), "two");
        journal.made(&all, 6, Some(3));
        uses(&places, 6, 'g', 'g');
        // The bad update has been out of use for 20 days, although number 6 is from today.
        assert_eq!(removed_with(&places, &journal, 7), [1, 2, 4, 5]);
        assert_eq!(removed_with(&places, &journal, 21), [1, 2]);
        // However little is kept, there is a way back to what ran before.
        assert_eq!(removed_with(&places, &journal, 0), [1, 2, 4, 5]);
    }

    #[test]
    fn a_visit_keeps_the_version_before_and_the_visited_one() {
        let folder = tempfile::tempdir().unwrap();
        let places = computer(
            folder.path(),
            &[(1, 'a', 40), (2, 'b', 30), (3, 'c', 20), (4, 'd', 10)],
        );
        let all = all(&places).unwrap();
        let mut journal = Journal::default();
        journal.made(&all, 4, Some(3));
        // A visit to number 2, and back again.
        uses(&places, 2, 'b', 'd');
        journal.look(&places, &all, ago(0), "one");
        uses(&places, 4, 'd', 'd');
        assert_eq!(removed_with(&places, &journal, 0), [1]);
    }

    #[test]
    fn a_version_that_didnt_start_is_remembered() {
        let folder = tempfile::tempdir().unwrap();
        let places = computer(folder.path(), &[(1, 'a', 9), (2, 'b', 1)]);
        let all = all(&places).unwrap();
        let mut journal = Journal::default();
        let mut look = |default, running, boot| {
            uses(&places, default, running, running);
            journal.look(&places, &all, ago(0), boot);
            journal.was_passed_over(2)
        };
        assert!(!look(1, 'a', "one"));
        // Chosen for the next start. That hasn't happened yet.
        assert!(!look(2, 'a', "one"));
        assert!(look(2, 'a', "two"));
        // Whatever is the default later, it didn't start.
        assert!(look(1, 'a', "two"));
        assert!(look(1, 'a', "three"));
        // Chosen by hand in the boot menu, it did.
        assert!(!look(1, 'b', "four"));
    }

    #[test]
    fn a_number_that_is_given_again_starts_over() {
        let folder = tempfile::tempdir().unwrap();
        let places = computer(folder.path(), &[(1, 'a', 9), (2, 'b', 1)]);
        fs::create_dir(&places.state).unwrap();
        uses(&places, 2, 'a', 'a');
        let mut journal = Journal::default();
        journal.look(&places, &all(&places).unwrap(), ago(0), "one");
        assert!(journal.was_passed_over(2));
        journal.write(&places).unwrap();
        journal = Journal::read(&places);
        assert!(journal.was_passed_over(2));

        let link = places.profiles.join("system-2-link");
        fs::remove_file(&link).unwrap();
        fs::create_dir_all(system(&places, 'c')).unwrap();
        symlink(system(&places, 'c'), &link).unwrap();
        journal.look(&places, &all(&places).unwrap(), ago(0), "one");
        assert!(!journal.was_passed_over(2));

        fs::write(places.state.join("versions.json"), "{").unwrap();
        assert_eq!(Journal::read(&places), Journal::default());
    }

    #[test]
    fn a_system_with_thousands_of_files_says_where_it_comes_from() {
        let folder = tempfile::tempdir().unwrap();
        fs::create_dir(folder.path().join("doma")).unwrap();
        let files: std::collections::BTreeMap<String, &str> = (0..20_000)
            .map(|number| (format!("doma-source/crates/x/src/file-{number}.rs"), HASH))
            .collect();
        let list = serde_json::json!({"files": files, "id": "sha256-a"}).to_string();
        assert!(list.len() > 1024 * 1024);
        fs::write(folder.path().join("doma/snapshot.json"), list).unwrap();
        assert_eq!(snapshot_of(folder.path()).as_deref(), Some("sha256-a"));
    }
}
