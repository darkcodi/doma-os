//! Protected files over the bus: the real service with a made-up kernel, and everything that a bad program could send. What the kernel does is
//! in `crates/protected`, and both together are in `crates/machines` and in the small machine.

mod common;

use common::{Computer, soon};
use doma_guard::files::{Files, InProfile, InRoom, Rules, Step};
use futures_util::StreamExt;
use std::time::Duration;

async fn computer() -> (Computer, Files) {
    let folder = tempfile::tempdir().unwrap();
    let (home, store) = (folder.path().join("home"), folder.path().join("store"));
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    std::fs::create_dir_all(home.join("Documents")).unwrap();
    std::fs::create_dir_all(&store).unwrap();
    let mut computer = Computer::new(&[common::NOT_YET]).await;
    // It is gone with the folder of the computer.
    let root = computer.folder.path().to_owned();
    std::fs::rename(folder.keep(), root.join("files")).unwrap();
    let at = |name: &str| root.join("files").join(name).to_str().unwrap().to_owned();
    computer.home = Some(at("home").into());
    computer
        .start(&["--files", &at("store"), "--running", &at("home")])
        .await;
    let address = zbus::connection::Builder::address(computer.address.as_str());
    let files = Files::on(&address.build().await.unwrap()).await.unwrap();
    (computer, files)
}

fn add(folder: &str) -> Step {
    Step::Add {
        folder: folder.into(),
        programs: Default::default(),
    }
}

#[tokio::test]
async fn the_list_over_the_bus() {
    let (_computer, files) = computer().await;
    let state = files.state().await.unwrap();
    assert!(state.on && state.trouble.is_empty() && state.rows.len() == 6);
    assert_eq!(state.began_with, ["ssh-keys"]);
    let mut news = files.proxy().receive_files_changed().await.unwrap();
    files.change(&add("~/Documents")).await.unwrap();
    soon("news", news.next()).await;
    let state = files.state().await.unwrap();
    assert_eq!(state.rows.len(), 7);
    assert!(state.rows[6].is_there && state.rules.protects("~/Documents"));
    assert!(
        files.change(&add("~/Documents")).await.is_err(),
        "it is there already"
    );
    assert!(files.refused().await.unwrap().is_empty());
    assert!(files.allow(7).await.is_err());
    let seen = files.look("/bin/sh").await.unwrap();
    assert!(seen.program.is_none() && !seen.why_not.is_empty());
    assert!(files.using("/".as_ref()).await.is_ok());
    let settled = files.settle(&InProfile::default()).await.unwrap();
    assert!(!settled.waits && settled.rules == state.rules);
}

/// The kernel holds the protection, so nobody may be able to end the service with what they send.
#[tokio::test]
async fn nonsense_ends_nothing() {
    let (mut computer, files) = computer().await;
    let proxy = files.proxy();
    let long = "x".repeat(600 * 1024);
    let deep = "[".repeat(100_000);
    let texts = [
        "",
        "{",
        "null",
        "[]",
        "\"\"",
        "{\"step\":7}",
        "{\"app\":\"../..\"}",
        "[\"/\",\"\"]",
        "~/..",
        long.as_str(),
        deep.as_str(),
    ];
    for text in texts {
        let _ = proxy.change(text).await;
        let _ = proxy.look(text).await;
        let _ = proxy.using(text).await;
        let _ = proxy.settle(text).await;
        let _ = proxy.room(text).await;
        let _ = proxy.trashed(text, text).await;
        let _ = proxy.trashed("ssh-keys", text).await;
        let me = doma_who::hold(std::process::id() as i32).unwrap();
        let _ = proxy
            .picked(text, std::os::fd::AsFd::as_fd(&me).into())
            .await;
        let null = std::fs::File::open("/dev/null").unwrap();
        let _ = proxy
            .picked("[\"/etc/passwd\"]", std::os::fd::AsFd::as_fd(&null).into())
            .await;
    }
    for odd in [0, 1, u64::MAX] {
        let _ = proxy.allow(odd).await;
    }
    for folder in [
        "~",
        "~/",
        "~/../x",
        "/",
        "/etc",
        "~/.config",
        "~/a\nb",
        &format!("~/{}", "a/".repeat(2000)),
    ] {
        assert!(files.change(&add(folder)).await.is_err(), "{folder:?}");
    }
    let mut rules = Rules::default();
    for number in 0..5000 {
        rules
            .things
            .insert(format!("~/{number}"), Default::default());
    }
    let settled = files
        .settle(&InProfile {
            rules: Some(rules),
            was_seen: true,
        })
        .await
        .unwrap();
    assert!(settled.rules.things.len() <= doma_guard::files::MOST_FOLDERS);
    // All at once, and nobody waits for the answers.
    let many = (0..300).map(|number| {
        let files = files.clone();
        async move {
            let room = InRoom {
                app: format!("app-{number}"),
                program: "/none".into(),
                ..InRoom::default()
            };
            let _ = tokio::time::timeout(Duration::from_millis(1), files.room(&room)).await;
            let _ = tokio::time::timeout(Duration::from_millis(1), files.look("/bin/sh")).await;
        }
    });
    futures_util::future::join_all(many).await;
    // The bus holds back whoever asks for too much. Somebody else still gets an answer.
    let other = zbus::connection::Builder::address(computer.address.as_str());
    let files = Files::on(&other.build().await.unwrap()).await.unwrap();
    let state = files.state().await.unwrap();
    assert!(state.on && state.rules.protects("ssh-keys"));
    assert!(
        computer
            .service
            .as_mut()
            .unwrap()
            .try_wait()
            .unwrap()
            .is_none(),
        "it has ended"
    );
}
