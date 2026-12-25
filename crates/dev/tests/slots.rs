//! One limit for compilers, linkers and VMs, across everything that runs (docs/DEVELOPMENT.md, "Sharing the machine").

mod common;

use common::*;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

/// A program that holds a slot until its input ends.
struct Holder {
    child: Child,
    input: Option<ChildStdin>,
    started: Receiver<()>,
}

impl Holder {
    fn new(slots: &Path, args: &[&str], urgent: bool) -> Holder {
        let mut child = Command::new(env!("CARGO_BIN_EXE_doma-slot"))
            .args(args)
            .args(["sh", "-c", "echo started; read line; true"])
            .env("DOMA_SLOTS", slots)
            .env("DOMA_SLOTS_URGENT", if urgent { "1" } else { "0" })
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let (sender, started) = channel();
        let out = child.stdout.take().unwrap();
        std::thread::spawn(move || {
            for _ in BufReader::new(out).lines() {
                let _ = sender.send(());
            }
        });
        Holder {
            input: child.stdin.take(),
            child,
            started,
        }
    }

    fn wait(&self) {
        self.started
            .recv_timeout(Duration::from_secs(30))
            .expect("it should have got a slot");
    }

    /// Asleep in the kernel, waiting for a lock.
    fn wait_until_it_waits(&self) {
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        let id = self.child.id();
        let waits = || {
            let locks = fs::read_to_string("/proc/locks").unwrap();
            locks.lines().any(|line| {
                line.contains("->") && line.split_whitespace().any(|part| part == id.to_string())
            })
        };
        while !waits() {
            assert!(std::time::Instant::now() < deadline, "it should be waiting");
            std::thread::yield_now();
        }
    }

    fn has_started(&self) -> bool {
        self.started.try_recv().is_ok()
    }

    fn end(mut self) {
        self.input.take();
        assert!(self.child.wait().unwrap().success());
    }
}

impl Drop for Holder {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn slots(limit: usize) -> (tempfile::TempDir, PathBuf) {
    let folder = tempfile::tempdir().unwrap();
    engine(folder.path()).slots().set_limit(limit).unwrap();
    let slots = folder.path().join("slots");
    (folder, slots)
}

#[test]
fn nobody_starts_before_there_is_room() {
    let (_folder, slots) = slots(2);
    let (one, two) = (
        Holder::new(&slots, &[], true),
        Holder::new(&slots, &[], true),
    );
    one.wait();
    two.wait();
    let three = Holder::new(&slots, &[], true);
    three.wait_until_it_waits();
    assert!(!three.has_started());
    one.end();
    three.wait();
}

#[test]
fn a_killed_program_leaves_its_slot() {
    let (_folder, slots) = slots(1);
    let mut one = Holder::new(&slots, &[], true);
    one.wait();
    let two = Holder::new(&slots, &[], false);
    two.wait_until_it_waits();
    one.child.kill().unwrap();
    two.wait();
}

#[test]
fn urgent_work_goes_first() {
    let (_folder, slots) = slots(1);
    let one = Holder::new(&slots, &[], false);
    one.wait();
    // The check in the background has been waiting for longer.
    let check = Holder::new(&slots, &[], false);
    check.wait_until_it_waits();
    let rerun = Holder::new(&slots, &[], true);
    rerun.wait_until_it_waits();
    one.end();
    rerun.wait();
    assert!(!check.has_started());
    rerun.end();
    check.wait();
}

#[test]
fn checks_leave_room_for_reruns() {
    let (_folder, slots) = slots(4);
    let checks: Vec<_> = (0..3).map(|_| Holder::new(&slots, &[], false)).collect();
    checks.iter().for_each(Holder::wait);
    let check = Holder::new(&slots, &[], false);
    check.wait_until_it_waits();
    // The fourth slot is free, but not for a check.
    assert!(!check.has_started());
    Holder::new(&slots, &[], true).wait();
}

#[test]
fn a_vm_takes_several() {
    let (_folder, slots) = slots(4);
    let vm = Holder::new(&slots, &["--slots", "3", "--"], true);
    vm.wait();
    let one = Holder::new(&slots, &[], true);
    one.wait();
    let (second_vm, two) = (
        Holder::new(&slots, &["--slots", "99", "--"], true),
        Holder::new(&slots, &[], true),
    );
    second_vm.wait_until_it_waits();
    two.wait_until_it_waits();
    vm.end();
    one.end();
    // Whoever is first, nobody waits for ever.
    second_vm.wait_or_yield(&two);
}

impl Holder {
    /// One of the two gets going, and once it has ended, so does the other.
    fn wait_or_yield(self, other: &Holder) {
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        let mut own = false;
        while !own && !other.has_started() {
            own = self.has_started();
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
        if own {
            self.end();
            other.wait();
        }
    }
}

#[test]
fn the_owner_can_write_another_number() {
    let (folder, slots) = slots(1);
    fs::write(slots.join("limit"), "2").unwrap();
    engine(folder.path());
    let first = Holder::new(&slots, &[], true);
    first.wait();
    Holder::new(&slots, &[], true).wait();
}

#[test]
fn a_question_needs_no_slot() {
    let (_folder, slots) = slots(1);
    let one = Holder::new(&slots, &[], true);
    one.wait();
    let ask = Command::new(env!("CARGO_BIN_EXE_doma-slot"))
        .args(["rustc", "-vV"])
        .env("DOMA_SLOTS", &slots)
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&ask.stdout).contains("host: "));
    // Somebody who holds one already doesn't wait for another.
    let mut inner = Command::new(env!("CARGO_BIN_EXE_doma-slot"));
    inner
        .args(["true", "--crate-name", "x"])
        .env("DOMA_SLOTS", &slots)
        .env("DOMA_SLOT_HELD", "1");
    assert!(inner.status().unwrap().success());
}

#[test]
fn mistakes_are_explained() {
    let run = |args: &[&str], slots: &str| {
        let output = Command::new(env!("CARGO_BIN_EXE_doma-slot"))
            .args(args)
            .env("DOMA_SLOTS", slots)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(127));
        String::from_utf8_lossy(&output.stderr).into_owned()
    };
    assert!(run(&[], "/x").contains("doma-slot COMMAND"));
    assert!(run(&["--slots", "x", "--", "true"], "/x").contains("--slots 4"));
    assert!(run(&["true"], "/nowhere").contains("/nowhere/limit"));
    let mut child = Holder::new(&slots(1).1, &["--slots", "1", "--"], true);
    if let Some(input) = &mut child.input {
        let _ = input.write_all(b"\n");
    }
}

/// Somebody anywhere on this computer waits for this very file.
fn is_waited_for(slot: &Path) -> bool {
    let inode = std::os::unix::fs::MetadataExt::ino(&fs::metadata(slot).unwrap());
    let locks = fs::read_to_string("/proc/locks").unwrap();
    let mut waiting = locks.lines().filter(|line| line.contains("->"));
    waiting.any(|line| line.contains(&format!(":{inode} ")))
}

/// Cargo really goes through it: with one slot taken for good, a check can't compile.
#[test]
fn compilers_of_a_check_count() {
    let project = Project::new();
    project.engine.slots().set_limit(1).unwrap();
    let task = project.start("slots", None);
    write(
        &task.worktree.join("crates/alone/src/lib.rs"),
        "pub fn one() {}\n",
    );
    let slots = project.folder.path().join("state/slots");
    let holder = Holder::new(&slots, &[], true);
    holder.wait();
    std::thread::scope(|scope| {
        let check = scope.spawn(|| project.check(&task, &[], &[]));
        // A compiler inside the sandbox waits for the slot outside.
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while !is_waited_for(&slots.join("slot-1")) {
            assert!(std::time::Instant::now() < deadline && !check.is_finished());
            std::thread::yield_now();
        }
        // The time is written down in milliseconds, so there has to be at least one.
        let seen = std::time::Instant::now();
        while seen.elapsed() < Duration::from_millis(5) {
            std::thread::yield_now();
        }
        assert!(!check.is_finished());
        holder.end();
        let result = check.join().unwrap();
        assert!(result.passed && result.ms.queue > 0, "{result:?}");
    });
}

/// A build script starts its C compiler by itself, without Cargo.
#[test]
fn compilers_of_build_scripts_count() {
    let project = Project::new();
    project.engine.slots().set_limit(1).unwrap();
    let task = project.start("c", None);
    write(
        &task.worktree.join("crates/alone/build.rs"),
        r#"use std::path::Path;
fn main() {
    std::fs::write("/doma/target/ready", "").unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !Path::new("/doma/target/go").exists() {
        assert!(std::time::Instant::now() < deadline);
        std::thread::yield_now();
    }
    let out = std::env::var("OUT_DIR").unwrap();
    std::fs::write(format!("{out}/a.c"), "int one(void) { return 1; }").unwrap();
    let mut cc = std::process::Command::new("cc");
    cc.args(["-c", "a.c", "-o", "a.o"]).current_dir(&out);
    assert!(cc.status().unwrap().success());
    assert!(Path::new(&out).join("a.o").is_file());
}
"#,
    );
    let slots = project.folder.path().join("state/slots");
    let target = project.folder.path().join("state/tasks/c/check/target");
    std::thread::scope(|scope| {
        let check = scope.spawn(|| project.check(&task, &["crates/alone/build.rs"], &[]));
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        let until = |ready: &dyn Fn() -> bool| {
            while !ready() {
                assert!(std::time::Instant::now() < deadline && !check.is_finished());
                std::thread::yield_now();
            }
        };
        until(&|| target.join("ready").exists());
        let holder = Holder::new(&slots, &[], true);
        holder.wait();
        fs::write(target.join("go"), "").unwrap();
        until(&|| is_waited_for(&slots.join("slot-1")));
        holder.end();
        // The linker for the tests has no slot of its own to wait for: its compiler holds the only one.
        let result = check.join().unwrap();
        assert!(result.passed, "{result:?}");
    });
}
