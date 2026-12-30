//! What it costs: for a protected file, for any other, for many of them, and at rest. The numbers are only worth something
//! with `--release`.

use std::fs;
use std::path::Path;
use std::time::Instant;

use doma_fanotify::{Answer, Group, Identity, mark_all};
use rustix::fs::CWD;

use crate::common::{AMBER, Guard, Home, SECRET, drives, opens, run, sort};

const TIMES: &str = "200000";

#[test]
#[ignore = "runs only in doma-small-vm"]
fn an_opening() {
    for drive in drives() {
        let home = Home::new(&drive, "opening");
        fs::write(home.beside.join("other"), SECRET).unwrap();
        let often = |file: &Path, times: &str| {
            let mut all: Vec<String> = (0..3)
                .map(|_| opens(AMBER, "often", file, &[Path::new(times)]).unwrap())
                .collect();
            all.sort_by_key(|said| said.split(' ').next().and_then(|ns| ns.parse::<u64>().ok()));
            all.swap_remove(0)
        };
        println!("\n{}, opening and closing, the best of three", sort(&drive));
        println!(
            "  another file, no guard:            {}",
            often(&home.beside.join("other"), TIMES)
        );
        println!(
            "  protected file, no guard:          {}",
            often(&home.ssh.join("id"), TIMES)
        );
        let program = Path::new(&std::env::var_os("DOMA_TEST_PROGRAMS").unwrap()).join("opens");
        let allowed = Identity::of(&program).unwrap();
        for (name, how) in [
            ("allowed at once", 0),
            ("refused at once", 1),
            ("asked who it is", 2),
        ] {
            let guard = Guard::start(move |opening| match how {
                0 => Answer::Allow,
                1 => Answer::Refuse,
                _ => match (opening.program(), opening.person()) {
                    (Ok(program), Ok(person)) if program == allowed && !person.is_root() => {
                        Answer::Allow
                    }
                    _ => Answer::Refuse,
                },
            });
            guard.protect(&home.ssh);
            if how == 0 {
                println!(
                    "  another file, with guard:          {}",
                    often(&home.beside.join("other"), TIMES)
                );
            }
            println!(
                "  protected file, {name}:   {}",
                often(&home.ssh.join("id"), "20000")
            );
        }
    }
}

/// Some numbers of the kernel about its memory, in KiB.
fn memory() -> Vec<(&'static str, u64)> {
    let all = fs::read_to_string("/proc/meminfo").unwrap();
    let find = |name: &str| {
        all.lines()
            .find_map(|line| {
                line.strip_prefix(name)?
                    .split_whitespace()
                    .next()?
                    .parse()
                    .ok()
            })
            .unwrap_or(0)
    };
    let mut found = vec![
        ("slab", find("Slab:")),
        ("reclaimable", find("SReclaimable:")),
    ];
    let slabs = fs::read_to_string("/proc/slabinfo").unwrap_or_default();
    for name in [
        "fanotify_mark",
        "fsnotify_mark_connector",
        "fsnotify_inode_mark_connector",
        "btrfs_inode",
        "ext4_inode_cache",
        "dentry",
    ] {
        let line = slabs
            .lines()
            .find(|line| line.split(' ').next() == Some(name));
        let numbers: Vec<u64> = line
            .into_iter()
            .flat_map(|line| line.split_whitespace().filter_map(|word| word.parse().ok()))
            .collect();
        if let [active, _, size, ..] = numbers[..] {
            found.push((name, active * size / 1024));
        }
    }
    found
}

fn forget() {
    run("sync", &[]);
    fs::write("/proc/sys/vm/drop_caches", "3").unwrap();
    fs::write("/proc/sys/vm/drop_caches", "3").unwrap();
}

#[test]
#[ignore = "runs only in doma-small-vm"]
fn a_folder_with_twenty_thousand_files() {
    for drive in drives() {
        let home = Home::new(&drive, "many");
        for folder in 0..1000 {
            let folder = home.kept.join(format!("{}/{folder}", folder % 10));
            fs::create_dir_all(&folder).unwrap();
            for file in 0..20 {
                fs::write(
                    folder.join(format!("a letter {file}.txt")),
                    "Dear Amber,\n".repeat(20),
                )
                .unwrap();
            }
        }
        println!("\n{}", sort(&drive));
        forget();
        let before = memory();
        let guard = Guard::start(|_| Answer::Allow);
        let start = Instant::now();
        let marked = mark_all(&guard.group, None, CWD, &home.ssh).unwrap();
        println!("  {marked:?}, read from the disk: {:?}", start.elapsed());
        let start = Instant::now();
        mark_all(&guard.group, None, CWD, &home.ssh).unwrap();
        println!("  the same again, already in memory: {:?}", start.elapsed());
        forget();
        println!("  what stays in the kernel's memory when it is short of it:");
        for ((name, before), (_, after)) in before.iter().zip(memory()) {
            println!("    {name:30} {before:>8} KiB, then {after:>8} KiB");
        }
        let start = Instant::now();
        guard.group.unmark_all().unwrap();
        println!("  all marks gone after {:?}", start.elapsed());
    }
}

#[test]
#[ignore = "runs only in doma-small-vm"]
fn limits() {
    let Some(drive) = drives().into_iter().next() else {
        return;
    };
    let home = Home::new(&drive, "limits");
    for file in 0..200 {
        fs::write(home.kept.join(file.to_string()), "").unwrap();
    }
    let limits = Path::new("/proc/sys/fs/fanotify");
    for name in [
        "max_user_marks",
        "max_queued_events",
        "max_user_groups",
        "watchdog_timeout",
    ] {
        println!(
            "  {name}: {}",
            fs::read_to_string(limits.join(name)).unwrap().trim()
        );
    }
    fs::write(limits.join("max_user_marks"), "100").unwrap();
    for (name, flags) in [("with a limit", 0), ("without", libc::FAN_UNLIMITED_MARKS)] {
        let guard = Guard::with(Group::with(flags).unwrap(), |_| Answer::Allow);
        let done = mark_all(&guard.group, None, CWD, &home.ssh);
        println!("  100 marks allowed, {name}: {done:?}");
    }
    fs::write(limits.join("max_user_marks"), "500000").unwrap();

    // Whoever makes enough openings wait gets the next ones for nothing, if the queue has an end.
    fs::write(limits.join("max_queued_events"), "8").unwrap();
    for (name, flags) in [("with a limit", 0), ("without", libc::FAN_UNLIMITED_QUEUE)] {
        let group = std::sync::Arc::new(Group::with(flags).unwrap());
        mark_all(&group, None, CWD, &home.ssh.join("id")).unwrap();
        let file = home.ssh.join("id");
        let waiting: Vec<_> = (0..12)
            .map(|_| {
                let file = file.clone();
                std::thread::spawn(move || opens(AMBER, "plain", &file, &[]).is_ok())
            })
            .collect();
        std::thread::sleep(std::time::Duration::from_millis(1500));
        let through = waiting.iter().filter(|one| one.is_finished()).count();
        println!("  12 openings and nobody answers, room for 8, {name}: {through} went through");
        // Closing it lets everybody go on.
        drop(group);
        for one in waiting {
            one.join().unwrap();
        }
    }
    fs::write(limits.join("max_queued_events"), "16384").unwrap();
}

#[test]
#[ignore = "runs only in doma-small-vm"]
fn at_rest_nothing_wakes_up() {
    let Some(drive) = drives().into_iter().next() else {
        return;
    };
    let home = Home::new(&drive, "rest");
    fs::write(home.beside.join("other"), SECRET).unwrap();
    let group = std::sync::Arc::new(Group::new().unwrap());
    let limit = std::time::Duration::from_secs(1);
    doma_fanotify::answer_all(group.clone(), limit, Answer::Refuse, |_| Answer::Refuse).unwrap();
    mark_all(&group, None, CWD, &home.ssh).unwrap();
    assert!(opens(AMBER, "plain", &home.ssh.join("id"), &[]).is_err());
    std::thread::sleep(2 * limit);
    let switches = || -> u64 {
        let mut all = 0;
        for thread in fs::read_dir("/proc/self/task").unwrap() {
            let status = fs::read_to_string(thread.unwrap().path().join("status")).unwrap();
            let name = status.lines().next().unwrap_or_default();
            if name.ends_with("answers") || name.ends_with("late") {
                let line = status
                    .lines()
                    .find_map(|line| line.strip_prefix("voluntary_ctxt_switches:"));
                all += line.unwrap().trim().parse::<u64>().unwrap();
            }
        }
        all
    };
    let before = switches();
    let said = opens(
        AMBER,
        "often",
        &home.beside.join("other"),
        &[Path::new("1000000")],
    );
    std::thread::sleep(3 * limit);
    println!("  a million openings of another file: {said:?}");
    println!(
        "  the threads that answer woke up {} times meanwhile",
        switches() - before
    );
    assert_eq!(switches(), before);
}
