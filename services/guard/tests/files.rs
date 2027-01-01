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
async fn the_shell_can_wait_for_gh_but_cannot_allow_it() {
    let (_computer, files) = computer().await;
    let guard = files.proxy().inner();
    let gh = "/nix/store/01234567890123456789012345678901-gh-2.108.0/bin/.gh-wrapped";
    files
        .change(&Step::Refuse {
            thing: "github-token".into(),
            program: "gh:bin/gh".into(),
        })
        .await
        .unwrap();
    assert!(!guard.call::<_, _, bool>("WaitForGh", &gh).await.unwrap());
    files
        .change(&Step::Open {
            thing: "github-token".into(),
        })
        .await
        .unwrap();
    assert!(guard.call::<_, _, bool>("WaitForGh", &gh).await.unwrap());
    for other in ["/tmp/gh", "/etc/passwd", &"x".repeat(5000)] {
        assert!(!guard.call::<_, _, bool>("WaitForGh", &other).await.unwrap());
    }
}

#[tokio::test]
async fn asking_whether_this_program_is_ready_grants_nothing() {
    let (_computer, files) = computer().await;
    let guard = files.proxy();
    assert!(!guard.program_ready("firefox").await.unwrap());
    assert!(guard.program_ready("~/Documents").await.is_err());
    assert!(!guard.program_ready("firefox").await.unwrap());
    files
        .change(&Step::Open {
            thing: "firefox".into(),
        })
        .await
        .unwrap();
    assert!(guard.program_ready("firefox").await.unwrap());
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
        let _ = proxy.include(text).await;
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

/// The kernel is made up, and everything around it is real: this process is the program that wants the key.
#[tokio::test]
async fn a_click_lets_one_program_through_and_a_new_service_knows_it() {
    let (mut computer, files) = computer().await;
    let key = computer.home.clone().unwrap().join(".ssh/work");
    std::fs::write(&key, "secret").unwrap();
    let at = |name: &str| {
        computer
            .path("files")
            .join(name)
            .to_str()
            .unwrap()
            .to_owned()
    };
    let again = ["--files", &at("store"), "--running", &at("home")].map(ToOwned::to_owned);
    let bus = files.proxy().inner().connection().clone();
    let opens = async |file: &std::path::Path| {
        let (place, face) = ("/os/doma/PretendedKernel", "os.doma.PretendedKernel1");
        let said = bus.call_method(Some("os.doma.Guard"), place, Some(face), "Opens", &file);
        said.await.unwrap().body().deserialize::<bool>().unwrap()
    };
    assert!(opens(&computer.home.clone().unwrap().join("Documents")).await);
    let mut refusals = files.proxy().receive_refused_something().await.unwrap();
    assert!(!opens(&key).await);
    soon("the balloon", refusals.next()).await;
    let refused = files.refused().await.unwrap().remove(0);
    assert_eq!(
        (&*refused.thing, &*refused.file, refused.can_allow),
        ("ssh-keys", "~/.ssh/work", true),
        "{refused:?}"
    );
    let asks = tokio::spawn({
        let files = files.clone();
        async move { files.allow(refused.id).await }
    });
    let (kind, shown) = computer.shows().await;
    assert_eq!(kind, "file");
    assert_eq!(shown["question"]["wants"], "open your SSH keys", "{shown}");
    computer.clicks("until");
    let verdict = soon("an answer", asks).await.unwrap().unwrap();
    assert!(verdict.answer.is_yes() && verdict.until.is_some());
    assert!(opens(&key).await);
    let allowed = computer.guard.allowed().await.unwrap();
    assert_eq!((allowed.len(), &*allowed[0].item), (1, "ssh-keys"));

    // As if it had crashed. The next one has the list, and knows who may.
    files.change(&add("~/Documents")).await.unwrap();
    let mut service = computer.service.take().unwrap();
    service.kill().unwrap();
    service.wait().unwrap();
    computer
        .start(&again.iter().map(String::as_str).collect::<Vec<_>>())
        .await;
    assert!(files.state().await.unwrap().rules.protects("~/Documents"));
    assert!(opens(&key).await, "it was allowed before");
    let allowed = computer.guard.allowed().await.unwrap();
    computer.guard.take_back(allowed[0].id).await.unwrap();
    let is_over = async {
        while opens(&key).await {
            tokio::task::yield_now().await;
        }
    };
    soon("the end of it", is_over).await;
}

/// What Explorer sends after somebody has deleted a folder with a protected one in it, and a protected file beside it.
#[tokio::test]
async fn what_explorer_deletes_stays_protected() {
    let (computer, files) = computer().await;
    let home = computer.home.clone().unwrap();
    let trash = home.join(".local/share/Trash/files");
    for folder in ["Work/Plans", ".local/share/Trash/files"] {
        std::fs::create_dir_all(home.join(folder)).unwrap();
    }
    std::fs::write(home.join(".ssh/old"), "").unwrap();
    files.change(&add("~/Work/Plans")).await.unwrap();
    std::fs::rename(home.join("Work"), trash.join("Work")).unwrap();
    std::fs::rename(home.join(".ssh/old"), trash.join("old")).unwrap();
    let all = [
        ("~/Work/Plans".to_owned(), trash.join("Work/Plans")),
        // This one is no reason to leave the next one open.
        ("ssh-keys".to_owned(), home.join("Documents")),
        ("ssh-keys".to_owned(), trash.join("old")),
    ];
    let problems = files.all_trashed(&all).await;
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].1.sentence().contains("Trash"));
    let kept = std::fs::read_to_string(computer.path("files.json")).unwrap();
    let kept: serde_json::Value = serde_json::from_str(&kept).unwrap();
    let kept = kept["in-trash"].as_object().unwrap();
    assert_eq!(kept.len(), 2, "{kept:?}");
}

/// More than fit into one call, such as the photos of a holiday.
#[tokio::test]
async fn many_files_are_picked_at_once() {
    let (computer, files) = computer().await;
    let home = computer.home.clone().unwrap();
    files.change(&add("~/Documents")).await.unwrap();
    let all: Vec<_> = (0..450)
        .map(|number| home.join(format!("Documents/{number}.jpg")))
        .collect();
    for file in &all {
        std::fs::write(file, "").unwrap();
    }
    let me = || doma_who::hold(std::process::id() as i32).unwrap();
    files.picked(&all, me()).await.unwrap();
    // It says so in its own notes, which the next one reads.
    let running = std::fs::read_to_string(home.join("files.json")).unwrap();
    let running: serde_json::Value = serde_json::from_str(&running).unwrap();
    let picked = running["picked"].as_array().unwrap();
    assert_eq!(picked.len(), 1);
    assert_eq!(picked[0]["files"].as_array().unwrap().len(), all.len());
}
