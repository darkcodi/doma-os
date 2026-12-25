//! The service is killed, or the disk is full. Whatever was answered stays true, and nothing is ever half done.

mod common;

use common::{Activation, Computer, PROFILE, Prompt, in_time, kill_when};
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

#[tokio::test]
async fn whatever_was_answered_survives_a_kill() {
    let mut computer = committed().await;
    let (_prompt, _prompt_bus) = Prompt::on(&computer, "yes").await;
    let helper = Activation::default();
    let _bus = helper.on(&computer).await;
    let first = computer.git(&["rev-parse", "HEAD"]);
    let mut apps = vec!["firefox".to_owned()];
    let mut visits = 0;
    for round in 0..15 {
        let app = format!("app-{round}");
        computer
            .apply(&[add_app(&app), add_app(&format!("back-{round}"))])
            .await
            .unwrap();
        apps.push(app);
        // One of the three is under way when the service dies. Nobody hears how it ended.
        let (one, first) = (computer.other().await, first.clone());
        let work = tokio::spawn(async move {
            let service = doma_bus::ProfileProxy::new(&one).await.unwrap();
            match round % 3 {
                0 => service.commit("Killed", &[]).await.map(drop),
                1 => service.undo(&format!("software.apps.back-{round}")).await,
                _ => service.visit(&first).await.map(drop),
            }
        });
        // The other task needs this thread for its call to leave.
        tokio::time::sleep(Duration::from_millis(1)).await;
        let place = computer.home(".config/doma/doma.toml");
        let (kind, later) = (round % 3, round / 3);
        tokio::task::spawn_blocking(move || {
            let text = || std::fs::read_to_string(&place).unwrap_or_default();
            match kind {
                0 => kill_when(|| true, later * 9),
                1 => kill_when(|| !text().contains(&format!("\"back-{round}\"")), later),
                _ => kill_when(|| text() == PROFILE, later * 3),
            }
        })
        .await
        .unwrap();
        computer.stop().await;
        work.abort();
        computer.start().await;
        // A Git that died with it may have left a lock. It is there for a few seconds, in case somebody else uses it.
        let status = computer.status_until(|s| s.notice.is_none()).await;
        if status.visiting.is_some() {
            visits += 1;
            assert_eq!(computer.setup().await.software.apps, ["firefox"], "{round}");
            let mut listener = computer.listen().await;
            let job = in_time(computer.proxy().await.end_visit()).await.unwrap();
            assert_eq!(listener.end_of(&job).await.state, JobState::Done);
        }
        let there = computer.setup().await.software.apps;
        for app in &apps {
            assert!(there.contains(app), "{round}: {app} is gone from {there:?}");
        }
        assert_eq!(drafts(&computer.home(".config/doma")), [""; 0], "{round}");
    }
    assert!(visits > 0, "none of the kills hit a visit");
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
        let note = computer.home(".local/state/doma/taking-over.json");
        tokio::task::spawn_blocking(move || {
            kill_when(|| note.exists(), round);
            if round % 4 == 3 {
                // It has just ended well.
                kill_when(|| !note.exists(), 0);
            }
        })
        .await
        .unwrap();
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
    assert!(
        mine > 0 && theirs > 0,
        "{mine} times it was the owner's, {theirs} times the author's"
    );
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
