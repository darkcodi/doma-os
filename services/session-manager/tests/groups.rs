//! The groups that apps are in, with the real systemd. Runs in a small virtual machine, see `crates/small-vm/src/main.rs`.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::Path;
use std::time::{Duration, Instant};

use doma_processes::{Reader, group};
use doma_session_manager::{
    groups,
    machine::Signal,
    process::{self, Program, Rank, Started},
    surroundings::Shared,
};
use zbus::Connection;

const SOON: Duration = Duration::from_secs(20);

fn start(script: &str) -> Started {
    start_as(Rank::App, script)
}

fn start_as(rank: Rank, script: &str) -> Started {
    let name = |name: &str| (OsString::from(name), std::env::var_os(name).unwrap());
    process::start(&Program {
        path: Path::new("/usr/bin/bash"),
        arguments: &["-c".into(), script.into()],
        environment: &["PATH", "XDG_RUNTIME_DIR"].map(name).into(),
        folder: Path::new("/"),
        descriptors: &[],
        belongs_to_us: false,
        rank,
    })
    .unwrap()
}

/// The groups of an app and of everything that it has started, once that is so many.
async fn groups(pid: u32, count: usize) -> Vec<String> {
    let mut reader = Reader::default();
    let until = Instant::now() + SOON;
    loop {
        let look = reader.look();
        let all = look.below(pid as i32);
        let sleeping = all.iter().filter(|process| &*process.name == "sleep");
        if sleeping.count() == count {
            let group = |pid| group(reader.proc(), pid).unwrap();
            return all.iter().map(|process| group(process.pid)).collect();
        }
        assert!(Instant::now() < until, "{} programs", all.len());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
#[ignore = "needs the small virtual machine"]
async fn an_app_and_what_it_has_started_already_get_a_group() {
    assert_eq!(std::env::var("DOMA_TEST_VM").as_deref(), Ok("yes"));
    let bus = Connection::session().await.unwrap();
    let shared = Shared::connect(&bus, true, BTreeMap::new()).await.unwrap();
    // An office suite that starts a helper, which starts another one. And a browser that has made a group for itself.
    let office = start("bash -c 'sleep 1000 & sleep 1001' & sleep 1002 & wait");
    let browser =
        start("systemd-run --user --scope --unit=own-group sleep 1000 & sleep 1001 & wait");
    let before = groups(office.pid, 3).await;
    assert!(
        before.iter().all(|group| group.contains("/session-")),
        "{before:?}"
    );
    groups(browser.pid, 2).await;
    let own = |groups: &[String]| {
        let own = groups.iter().filter(|group| group.contains("own-group"));
        own.count()
    };
    let until = Instant::now() + SOON;
    while own(&groups(browser.pid, 2).await) == 0 {
        assert!(Instant::now() < until, "systemd-run made no group");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    shared.separate("org.example.Office", office.pid).await;
    shared.separate("browser", browser.pid).await;
    let scope = format!("app-doma-org.example.Office-{}.scope", office.pid);
    let after = groups(office.pid, 3).await;
    assert!(
        after.iter().all(|group| group.ends_with(&scope)),
        "{after:?}"
    );
    let after = groups(browser.pid, 2).await;
    assert_eq!(own(&after), 1, "{after:?}");
    let scope = format!("app-doma-browser-{}.scope", browser.pid);
    let in_it = after.iter().filter(|group| group.ends_with(&scope));
    assert_eq!(in_it.count(), after.len() - 1, "{after:?}");

    // What starts from now on is in it by itself. And one that has ended meanwhile keeps nobody out.
    let short = start("sleep 0.01 & sleep 1000 & wait");
    shared.separate("short", short.pid).await;
    let scope = format!("app-doma-short-{}.scope", short.pid);
    let until = Instant::now() + SOON;
    while !groups(short.pid, 1)
        .await
        .iter()
        .all(|group| group.ends_with(&scope))
    {
        assert!(Instant::now() < until, "it stays with the session");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    // The session manager goes when Doma is updated, and the apps stay.
    drop((shared, bus));
    assert_eq!(groups(office.pid, 3).await.len(), 5);
    for app in [office, browser, short] {
        process::signal_group(app.pid, Signal::Kill);
    }
}

fn group_of(pid: u32) -> Option<String> {
    group(Path::new("/proc"), pid as i32)
}

fn read(group: &str, name: &str) -> String {
    let path = format!("/sys/fs/cgroup{group}/{name}");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    text.trim().to_owned()
}

async fn until(what: &str, mut done: impl FnMut() -> bool) {
    let limit = Instant::now() + SOON;
    while !done() {
        assert!(Instant::now() < limit, "{what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// The number that a script has written into this file.
async fn number(file: &str) -> u32 {
    let read = || std::fs::read_to_string(file).ok()?.trim().parse().ok();
    until(file, || read().is_some()).await;
    read().unwrap()
}

/// What closing a tab does to those in there, and what doesn't end with it.
#[tokio::test]
#[ignore = "needs the small virtual machine"]
async fn the_desktop_goes_before_a_tab_and_what_was_meant_to_stay_does() {
    let (bus, system) = (
        Connection::session().await.unwrap(),
        Connection::system().await.unwrap(),
    );
    let shared = Shared::connect(&bus, true, BTreeMap::new()).await.unwrap();
    groups::desktop_goes_first(&system).await.unwrap();
    let desktop = group_of(std::process::id()).unwrap();
    assert_eq!(read(&desktop, "cpu.weight"), "1000");

    // Terminal, with a tab. Its shell has a program that ends with the tab, one that was started with nohup, and one in a
    // session of its own, such as the server of tmux.
    let shell = "echo $$ > /tmp/shell; sleep 1001 & echo $! > /tmp/ends; \
        nohup sleep 1002 > /dev/null 2>&1 & echo $! > /tmp/nohup; \
        setsid --fork bash -c 'echo $$ > /tmp/tmux; exec sleep 1003'; \
        trap 'kill $(cat /tmp/ends); exit' HUP; while :; do wait; done";
    let terminal = start(&format!(
        "setsid bash -c \"{}\" & wait",
        shell.replace('$', "\\$")
    ));
    let shell = number("/tmp/shell").await;
    let (ends, nohup) = (number("/tmp/ends").await, number("/tmp/nohup").await);
    let tmux = number("/tmp/tmux").await;
    shared.separate("terminal", terminal.pid).await;
    shared.separate_tab(shell).await;
    let tab = format!("doma-tab-{shell}.scope");
    let mine = [shell, ends, nohup].map(|pid| group_of(pid).unwrap());
    assert!(mine.iter().all(|group| group.ends_with(&tab)), "{mine:?}");
    let terminals = group_of(terminal.pid).unwrap();
    assert!(terminals.ends_with(&format!("app-doma-terminal-{}.scope", terminal.pid)));
    // It is below the group of apps, which has a tenth of the desktop's weight.
    let person = desktop.rsplit_once('/').unwrap().0;
    let apps = format!("{person}/user@1000.service");
    assert!(mine[0].starts_with(&apps), "{mine:?}");
    assert_eq!(read(&apps, "cpu.weight"), "100");

    // What starts from now on is in there as well, also in the background.
    process::signal(shell, Signal::Retire);
    // The tab is closed. Whoever ends today ends, and nobody else.
    let hang_up = rustix::process::Signal::HUP;
    let shell = rustix::process::Pid::from_raw(shell as i32).unwrap();
    rustix::process::kill_process_group(shell, hang_up).unwrap();
    until("the shell ends", || group_of(ends).is_none()).await;
    for stays in [nohup, tmux] {
        assert!(group_of(stays).is_some(), "{stays} should stay");
    }
    // The group goes with the last one in it.
    let folder = format!("/sys/fs/cgroup{}", mine[0]);
    assert!(Path::new(&folder).exists());
    process::signal(nohup, Signal::Kill);
    process::signal(tmux, Signal::Kill);
    until("the group is gone", || !Path::new(&folder).exists()).await;
    process::signal_group(terminal.pid, Signal::Kill);
}

/// The last test of all: the machine signs out after it, and looks whether this one stays (`last.sh`).
#[tokio::test]
#[ignore = "needs the small virtual machine"]
async fn z_after_signing_out_a_program_from_terminal_goes_on() {
    let bus = Connection::session().await.unwrap();
    let shared = Shared::connect(&bus, true, BTreeMap::new()).await.unwrap();
    let environment = ["PATH", "XDG_RUNTIME_DIR"]
        .map(|name| (OsString::from(name), std::env::var_os(name).unwrap()))
        .into();
    let program = std::env::var("DOMA_TEST_PROGRAMS").unwrap() + "/doma-session-manager";
    // Nobody is left in any tab, so nothing stays.
    groups::stay_for_tabs(Path::new(&program), &environment)
        .await
        .unwrap();
    let shell = start("trap '' HUP; exec sleep 1004");
    shared.separate_tab(shell.pid).await;
    assert!(group_of(shell.pid).unwrap().contains("doma-tab-"));
    groups::stay_for_tabs(Path::new(&program), &environment)
        .await
        .unwrap();
    std::fs::write("/out/stays", shell.pid.to_string()).unwrap();
}

/// What of a process is in compressed memory, in KB.
fn swapped(pid: u32) -> u64 {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
    let mut lines = status.lines();
    let line = lines.find_map(|line| line.strip_prefix("VmSwap:")).unwrap();
    line.trim_end_matches("kB").trim().parse().unwrap()
}

/// Something that holds so many MB and rests. Nothing of that can be compressed.
fn rests(megabytes: u64) -> String {
    let bytes = megabytes << 20;
    format!("(head -c {bytes} /dev/urandom; sleep 1000) | tail -c {bytes}")
}

/// Of a program and all that it has started, the one that holds the most.
async fn holder(pid: u32, megabytes: u64) -> u32 {
    let mut reader = Reader::default();
    let limit = Instant::now() + SOON;
    loop {
        let look = reader.look();
        let mut all = look.below(pid as i32).into_iter();
        if let Some(found) = all.find(|process| process.memory >= megabytes << 20) {
            return found.pid as u32;
        }
        assert!(Instant::now() < limit, "nobody holds {megabytes} MB");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
#[ignore = "needs the small virtual machine"]
async fn the_memory_of_the_desktop_stays_when_an_app_takes_all() {
    let (bus, system) = (
        Connection::session().await.unwrap(),
        Connection::system().await.unwrap(),
    );
    let shared = Shared::connect(&bus, true, BTreeMap::new()).await.unwrap();
    groups::desktop_goes_first(&system).await.unwrap();
    let desktop = group_of(std::process::id()).unwrap();
    let all = Reader::default().look().computer.memory;
    let protected = groups::protected(all);
    for group in [&*desktop, "/user.slice", "/user.slice/user-1000.slice"] {
        // In whole pages.
        let min: u64 = read(group, "memory.min").parse().unwrap();
        assert!(protected - min < 4096, "{group}: {min} of {protected}");
    }

    // Two that rest: one is a part of the desktop, and the other one an app.
    let megabytes = (protected >> 20) / 2;
    let (part, app) = (start(&rests(megabytes)), start(&rests(megabytes)));
    shared.separate("rests", app.pid).await;
    let own = holder(part.pid, megabytes).await;
    let other = holder(app.pid, megabytes).await;
    // And an app that takes more than there is. What it holds can be compressed, or there would be no way to make room but to
    // take it from the desktop after all.
    let much = all * 5 / 4;
    let takes = format!("sleep 1; (head -c {much} /dev/zero; sleep 1000) | tail -c {much}");
    let takes = start(&takes);
    shared.separate("takes", takes.pid).await;
    let group = group_of(takes.pid).unwrap();
    let held = |name| read(&group, name).parse::<u64>().unwrap();
    let has_all = || held("memory.current") + held("memory.swap.current") > much;
    until("the app has it all", has_all).await;
    assert!(
        held("memory.swap.current") > 200 << 20,
        "there was enough for all"
    );
    println!(
        "of {megabytes} MB each: {} KB of the desktop are compressed, and {} KB of the app",
        swapped(own),
        swapped(other)
    );
    assert_eq!(swapped(own), 0);
    for program in [part, app, takes] {
        process::signal_group(program.pid, Signal::Kill);
    }
}

#[tokio::test]
#[ignore = "needs the small virtual machine"]
async fn when_memory_runs_out_an_app_ends_and_the_desktop_goes_on() {
    let bus = Connection::session().await.unwrap();
    let shared = Shared::connect(&bus, true, BTreeMap::new()).await.unwrap();
    let system = Connection::system().await.unwrap();
    groups::desktop_goes_first(&system).await.unwrap();
    let mark = |pid: u32| std::fs::read_to_string(format!("/proc/{pid}/oom_score_adj")).unwrap();
    // A part of the desktop that holds much more than an app next to it.
    let part = start_as(Rank::Part, &rests(300));
    let app = start(&rests(100));
    shared.separate("rests", app.pid).await;
    let (own, other) = (holder(part.pid, 300).await, holder(app.pid, 100).await);
    assert_eq!((&*mark(own), &*mark(other)), ("0\n", "300\n"));
    // An app with a page that takes everything, until there is nothing left. The rest of it goes on.
    let browser = start("sleep 1003 & tail /dev/zero; echo $? > /tmp/page; wait");
    shared.separate("browser", browser.pid).await;
    let killed = number("/tmp/page").await;
    assert_eq!(killed, 137);
    assert!(group_of(browser.pid).unwrap().contains("app-doma-browser-"));
    assert!(group_of(own).is_some(), "the desktop has to stay");
    for program in [part, app, browser] {
        process::signal_group(program.pid, Signal::Kill);
    }
}

#[tokio::test]
#[ignore = "needs the small virtual machine"]
async fn only_the_compositor_may_put_itself_before_all_others() {
    let mut may = Vec::new();
    for rank in [Rank::Compositor, Rank::Part, Rank::App] {
        let file = format!("/tmp/may-{rank:?}");
        let _ = std::fs::remove_file(&file);
        start_as(rank, &format!("ulimit -Hr > {file}"));
        may.push(number(&file).await);
    }
    assert_eq!(may, [1, 0, 0]);
}
