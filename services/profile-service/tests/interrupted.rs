//! The service is killed, or the disk is full. Whatever was answered stays true, and nothing is ever half done.

mod common;

use common::{Activation, Computer, PROFILE, Prompt, in_time};
use doma_bus::types::{JobState, Opened};
use doma_profile::{Change, Computers};
use std::path::Path;
use std::time::Duration;

fn add_app(app: &str) -> Change {
    Change::AddApp {
        app: app.into(),
        computers: Computers::All,
    }
}

async fn committed() -> Computer {
    let mut computer = Computer::empty().await;
    computer.write(".config/doma/doma.toml", PROFILE);
    computer.commit_by_hand();
    computer.start().await;
    computer
}

/// Files that somebody has begun to write.
fn drafts(folder: &Path) -> Vec<String> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder).unwrap().flatten() {
        let name = entry.file_name().into_string().unwrap();
        if entry.file_type().unwrap().is_dir() {
            if name != ".git" {
                found.extend(drafts(&entry.path()));
            }
        } else if name.starts_with(".doma-") {
            found.push(name);
        }
    }
    found
}

/// Not a wait for anything: these are the moments at which the service dies.
fn a_moment(round: u64) {
    std::thread::sleep(Duration::from_micros(300 + round * 2_700));
}

#[tokio::test]
async fn whatever_was_answered_survives_a_kill() {
    let mut computer = committed().await;
    let mut apps = vec!["firefox".to_owned()];
    for round in 0..12 {
        let app = format!("app-{round}");
        computer.apply(&[add_app(&app)]).await.unwrap();
        apps.push(app);
        // One of the three is under way when the service dies. Nobody hears how it ended.
        let (one, profile) = (computer.other().await, round % 3);
        let work = tokio::spawn(async move {
            let service = doma_bus::ProfileProxy::new(&one).await.unwrap();
            let _ = match profile {
                0 => service.commit("Killed", &[]).await,
                1 => service
                    .undo("software.apps.firefox")
                    .await
                    .map(|()| String::new()),
                _ => match service.versions(1).await {
                    Ok(_) => service.visit("HEAD").await,
                    Err(error) => Err(error),
                },
            };
        });
        tokio::task::yield_now().await;
        a_moment(round % 5);
        computer.stop().await;
        work.abort();
        computer.start().await;
        // A Git that died with it may have left a lock. It is there for a few seconds, in case somebody else uses it.
        let status = computer.status_until(|s| s.notice.is_none()).await;
        assert!(status.visiting.is_none(), "{round}");
        let there = computer.setup().await.software.apps;
        for app in &apps {
            assert!(there.contains(app), "{round}: {app} is gone from {there:?}");
        }
        assert_eq!(drafts(&computer.home(".config/doma")), [""; 0], "{round}");
    }
    in_time(computer.proxy().await.commit("Everything", &[]))
        .await
        .unwrap();
    assert_eq!(computer.git(&["status", "--porcelain"]), "");
    computer.git(&["fsck", "--strict"]);
}

const MIRA: &str =
    "schema = 1\nname = \"Mira's studio\"\nbuild = \"1.0\"\n[software]\napps = [\"blender\"]\n";

/// The `flake.lock` of another version of Doma.
const LOCK: &str = r#"{"nodes":{"doma":{"original":{"type":"github","owner":"darkcodi","repo":"doma-os"},"locked":{"type":"github","owner":"darkcodi","repo":"doma-os","rev":"1111111111111111111111111111111111111111","narHash":"sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="}},"root":{"inputs":{"doma":"doma"}}},"root":"root","version":7}"#;

#[tokio::test]
async fn a_setup_is_taken_over_as_a_whole_or_not_at_all() {
    let (mut mine, mut theirs) = (0, 0);
    for round in 0..16 {
        let mut computer = committed().await;
        let helper = Activation::default();
        let _bus = helper.on(&computer).await;
        let (_prompt, _prompt_bus) = Prompt::on(&computer, "yes").await;
        let folder = computer.outside("mira");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("doma.toml"), MIRA).unwrap();
        std::fs::write(folder.join("flake.lock"), LOCK).unwrap();
        let service = computer.proxy().await;
        let opened = in_time(service.open(folder.to_str().unwrap(), "")).await;
        let opened: Opened = serde_json::from_str(&opened.unwrap()).unwrap();
        in_time(service.use_here(&opened.snapshot, &[]))
            .await
            .unwrap();
        a_moment(round);
        computer.stop().await;
        computer.start().await;
        let status = computer.status().await;
        assert_eq!(drafts(&computer.home(".config/doma")), [""; 0], "{round}");
        let has_lock = computer.home(".config/doma/flake.lock").exists();
        if computer.doma_toml() == PROFILE {
            assert!(!has_lock, "{round}");
            assert!(status.uncommitted.is_empty(), "{:?}", status.uncommitted);
            mine += 1;
        } else {
            assert!(has_lock, "{round}");
            assert_eq!(computer.setup().await.software.apps, ["blender"]);
            theirs += 1;
        }
    }
    println!("{mine} times it was the owner's, {theirs} times the author's");
}

#[tokio::test]
async fn a_full_disk_changes_nothing_and_stops_nothing_for_good() {
    let computer = committed().await;
    computer.write("notes.txt", "first");
    let include = Change::SetFile {
        path: "~/notes.txt".into(),
        include: Some(true),
        encrypted: None,
        computers: Computers::All,
    };
    computer.apply(&[include, add_app("krita")]).await.unwrap();
    let (before, head) = (computer.doma_toml(), computer.git(&["rev-parse", "HEAD"]));
    let service = computer.proxy().await;

    computer.disk_is_full(true);
    computer.apply(&[add_app("blender")]).await.unwrap_err();
    in_time(service.commit("Full", &[])).await.unwrap_err();
    in_time(service.undo("software.apps.krita"))
        .await
        .unwrap_err();
    assert_eq!(computer.doma_toml(), before);
    assert_eq!(computer.git(&["rev-parse", "HEAD"]), head);
    // It still answers, and the desktop has its settings.
    assert_eq!(computer.setup().await.software.apps, ["firefox", "krita"]);
    computer.status().await;
    let mut listener = computer.listen().await;
    let job = in_time(service.build()).await.unwrap();
    assert_eq!(listener.end_of(&job).await.state, JobState::Failed);

    computer.disk_is_full(false);
    computer.apply(&[add_app("blender")]).await.unwrap();
    in_time(service.commit("There is room again", &[]))
        .await
        .unwrap();
    assert_eq!(computer.git(&["show", "HEAD:home/notes.txt"]), "first");
    assert_eq!(drafts(&computer.home(".config/doma")), [""; 0]);
    let status = computer.status().await;
    assert_eq!((status.notice, status.uncommitted.len()), (None, 0));
}
