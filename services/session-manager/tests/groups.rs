//! The groups that apps are in, with the real systemd. Runs in a small virtual machine, see `crates/small-vm/src/main.rs`.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::Path;
use std::time::{Duration, Instant};

use doma_processes::{Reader, group};
use doma_session_manager::{
    machine::Signal,
    process::{self, Program, Started},
    surroundings::Shared,
};
use zbus::Connection;

const SOON: Duration = Duration::from_secs(20);

fn start(script: &str) -> Started {
    let name = |name: &str| (OsString::from(name), std::env::var_os(name).unwrap());
    process::start(&Program {
        path: Path::new("/usr/bin/bash"),
        arguments: &["-c".into(), script.into()],
        environment: &["PATH", "XDG_RUNTIME_DIR"].map(name).into(),
        folder: Path::new("/"),
        descriptors: &[],
        belongs_to_us: false,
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
