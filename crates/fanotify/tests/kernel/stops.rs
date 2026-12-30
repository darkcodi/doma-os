//! What happens to whoever opens a protected file while the service hangs, dies, restarts or never comes back.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use doma_fanotify::{Answer, Group, mark_all};
use rustix::fs::CWD;

use crate::common::{AMBER, Home, SECRET, drives, opens, run};

/// What somebody read, or why not, and how long that took.
type Opened = (Result<String, String>, Duration);

fn open_it(home: &Home) -> Receiver<Opened> {
    let (tell, told) = channel();
    let file = home.ssh.join("id");
    std::thread::spawn(move || {
        let start = Instant::now();
        let said = opens(AMBER, "plain", &file, &[]);
        _ = tell.send((said, start.elapsed()));
    });
    told
}

fn said(opened: &Receiver<Opened>, seconds: u64) -> String {
    match opened.recv_timeout(Duration::from_secs(seconds)) {
        Ok((said, took)) => format!("{said:?} after {took:.1?}"),
        Err(_) => format!("still waits after {seconds} s"),
    }
}

fn systemctl(arguments: &[&str]) {
    _ = Command::new("systemctl").args(arguments).status();
}

fn shows(what: &str) -> String {
    let output = Command::new("systemctl")
        .args(["show", "holds.service", "--value", "-p", what])
        .output()
        .unwrap();
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// Starts the service with a word for each start, and with more lines for its unit.
fn start(home: &Home, words: &str, unit: &str) {
    systemctl(&["stop", "holds.service"]);
    systemctl(&["clean", "--what=fdstore", "holds.service"]);
    systemctl(&["reset-failed", "holds.service"]);
    fs::write("/run/holds-words", words).unwrap();
    let text = format!(
        "[Unit]\nDefaultDependencies=no\nStartLimitIntervalSec=30\nStartLimitBurst=5\n\
         [Service]\nType=notify\nExecStart=/work/programs/holds {} /run/holds-words\n\
         FileDescriptorStoreMax=2\nRestart=always\nRestartSec=20ms\nStandardError=append:/out/holds\n{unit}\n",
        home.ssh.display()
    );
    fs::create_dir_all("/run/systemd/system").unwrap();
    fs::write("/run/systemd/system/holds.service", text).unwrap();
    systemctl(&["daemon-reload"]);
    systemctl(&["start", "holds.service"]);
}

#[test]
#[ignore = "runs only in doma-small-vm"]
fn a_group_that_closes_lets_everybody_through() {
    let Some(drive) = drives().into_iter().next() else {
        return;
    };
    let home = Home::new(&drive, "closes");
    let group = Group::new().unwrap();
    mark_all(&group, None, CWD, &home.ssh.join("id")).unwrap();
    let (first, second) = (open_it(&home), open_it(&home));
    std::thread::sleep(Duration::from_millis(500));
    // One was read and one wasn't.
    let opening = group.read_one().unwrap().unwrap();
    println!("\n  before: {}", said(&first, 1));
    drop(group);
    let both = [said(&first, 5), said(&second, 5)];
    println!("  after the group was closed: {both:?}");
    drop(opening);
    assert!(both.iter().all(|one| one.contains(SECRET)));
}

#[test]
#[ignore = "runs only in doma-small-vm"]
fn somebody_who_waits_can_be_ended() {
    let Some(drive) = drives().into_iter().next() else {
        return;
    };
    let home = Home::new(&drive, "ended");
    let group = Arc::new(Group::new().unwrap());
    mark_all(&group, None, CWD, &home.ssh.join("id")).unwrap();
    let waits = || {
        let mut child = Command::new("cat")
            .arg(home.ssh.join("id"))
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_millis(300));
        let status = fs::read_to_string(format!("/proc/{}/status", child.id())).unwrap();
        let state = status
            .lines()
            .find(|line| line.starts_with("State"))
            .unwrap()
            .to_owned();
        assert!(child.try_wait().unwrap().is_none());
        (child, state)
    };
    for signal in ["INT", "TERM", "KILL"] {
        let (mut child, state) = waits();
        let start = Instant::now();
        run("kill", &["-s", signal, &child.id().to_string()]);
        let status = loop {
            match child.try_wait().unwrap() {
                None if start.elapsed() > Duration::from_secs(2) => break None,
                None => std::thread::sleep(Duration::from_millis(1)),
                status => break status,
            }
        };
        println!(
            "  {state}, {signal}: {status:?} after {:?}",
            start.elapsed()
        );
        if status.is_none() {
            child.kill().unwrap();
            child.wait().unwrap();
        }
        // The kernel has forgotten this opening.
        while let Ok(Some(opening)) = group.read_one() {
            println!(
                "    the answer to it: {:?}",
                group.answer(opening.number(), Answer::Allow)
            );
        }
    }
    // A laptop has to be able to sleep meanwhile.
    let (mut child, _) = waits();
    let frozen = fs::write("/sys/power/pm_test", "freezer")
        .and_then(|()| fs::write("/sys/power/state", "freeze"));
    println!("  going to sleep while somebody waits: {frozen:?}");
    // The kernel can say that nobody answers, but no more than that.
    fs::write("/proc/sys/fs/fanotify/watchdog_timeout", "1").unwrap();
    let second = Command::new("cat").arg(home.ssh.join("id")).spawn();
    let opening = group.read_one();
    std::thread::sleep(Duration::from_secs(3));
    let said = Command::new("dmesg").output().unwrap().stdout;
    for line in String::from_utf8_lossy(&said)
        .lines()
        .filter(|line| line.contains("respond"))
    {
        println!("  the kernel's watchdog: {line}");
    }
    fs::write("/proc/sys/fs/fanotify/watchdog_timeout", "0").unwrap();
    println!("  and it still waits: {:?}", child.try_wait());
    drop((group, opening));
    child.wait().unwrap();
    second.unwrap().wait().unwrap();
}

#[test]
#[ignore = "runs only in doma-small-vm"]
fn a_service_that_goes_wrong() {
    let Some(drive) = drives().into_iter().next() else {
        return;
    };
    let home = Home::new(&drive, "wrong");
    println!();
    let tried = |name: &str, words: &str, unit: &str, seconds: u64| -> String {
        start(&home, words, unit);
        let opened = open_it(&home);
        let said = said(&opened, seconds);
        println!(
            "  {name}: {said}. {} restarts, {}, {} kept",
            shows("NRestarts"),
            shows("ActiveState"),
            shows("NFileDescriptorStore")
        );
        said
    };
    let refused = "Operation not permitted";
    assert!(tried("answers", "answers", "", 10).contains(refused));
    assert!(tried("dies once in the middle", "dies answers", "", 10).contains(refused));
    assert!(tried("one decision that never ends", "is-slow", "", 10).contains(refused));
    tried("hangs, nothing looks after it", "hangs answers", "", 5);
    // It says nothing to the watchdog in either case.
    assert!(
        tried(
            "hangs, with a watchdog",
            "hangs answers",
            "WatchdogSec=2",
            10
        )
        .contains(refused)
    );
    tried(
        "opens it itself, a watchdog that asks",
        "opens-itself answers",
        "WatchdogSec=2\nTimeoutAbortSec=5",
        12,
    );
    tried(
        "opens it itself, a watchdog that ends it",
        "opens-itself answers",
        "WatchdogSec=2\nWatchdogSignal=KILL",
        12,
    );
    let through = tried("dies, and never starts again", "dies dies-at-start", "", 12);
    assert!(through.contains(SECRET));
    let through = tried(
        "dies, and never gets ready again",
        "dies hangs-at-start",
        "TimeoutStartSec=2",
        20,
    );
    assert!(through.contains(SECRET));
    tried(
        "the same, and systemd keeps the group",
        "dies dies-at-start",
        "FileDescriptorStorePreserve=yes",
        12,
    );

    start(&home, "answers", "");
    let look = |what: &str| println!("  {what}: {}", said(&open_it(&home), 5));
    systemctl(&["restart", "holds.service"]);
    look("after systemctl restart");
    systemctl(&["stop", "holds.service"]);
    look("after systemctl stop");
    start(&home, "answers", "FileDescriptorStorePreserve=yes");
    systemctl(&["stop", "holds.service"]);
    let opened = open_it(&home);
    println!(
        "  after systemctl stop, and systemd keeps the group: {}",
        said(&opened, 3)
    );
    let begun = Instant::now();
    systemctl(&["start", "holds.service"]);
    println!(
        "  and after the next start: {}, {:?} later",
        said(&opened, 5),
        begun.elapsed()
    );
    start(&home, "answers", "");
    systemctl(&["stop", "holds.service"]);
}

/// How long everybody waits while the service starts again.
#[test]
#[ignore = "runs only in doma-small-vm"]
fn a_new_version() {
    let Some(drive) = drives().into_iter().next() else {
        return;
    };
    let home = Home::new(&drive, "version");
    start(&home, "answers", "");
    let end = Instant::now() + Duration::from_secs(3);
    let restarts = std::thread::spawn(|| {
        for _ in 0..4 {
            std::thread::sleep(Duration::from_millis(400));
            systemctl(&["restart", "holds.service"]);
        }
    });
    let (mut longest, mut times, mut through) = (Duration::ZERO, 0, 0);
    while Instant::now() < end {
        let start = Instant::now();
        through += u32::from(opens(AMBER, "plain", Path::new(&home.ssh.join("id")), &[]).is_ok());
        longest = longest.max(start.elapsed());
        times += 1;
    }
    restarts.join().unwrap();
    println!(
        "\n  4 restarts, {times} openings: {through} went through, the longest took {longest:?}"
    );
    systemctl(&["stop", "holds.service"]);
    assert_eq!(through, 0);
}
