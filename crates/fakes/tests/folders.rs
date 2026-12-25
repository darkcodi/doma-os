//! `doma-fake folders` as the profile service and Files see it.

mod common;

use common::{Screen, error, in_time};
use doma_bus::types::Cleared;
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::fs;

async fn screen() -> Screen {
    let screen = Screen::new().await;
    screen.wish("takes-ms = 1");
    screen.write("home/Sample/Projects/plan.txt", "plan");
    screen.write("home/Sample/notes.txt", "notes");
    screen
}

fn list(screen: &Screen) -> Value {
    let path = screen.path("persistent/doma/folders/amber.json");
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

/// Whether the files of a folder are in storage, and still where they were for everybody else.
fn is_kept(screen: &Screen, name: &str) -> bool {
    let storage = screen.path("persistent/home/amber").join(name);
    storage.is_dir()
        && !storage.is_symlink()
        && screen.home(name).canonicalize().unwrap() == storage.canonicalize().unwrap()
}

#[tokio::test]
async fn a_kept_folder_moves_and_is_still_there() {
    let screen = screen().await;
    let folders = screen.folders().await;
    let mut progress = folders.receive_moving().await.unwrap();
    in_time(folders.keep("~/Sample/")).await.unwrap();
    assert!(is_kept(&screen, "Sample"));
    assert_eq!(
        fs::read_link(screen.home("Sample")).unwrap(),
        screen.path("persistent/home/amber/Sample")
    );
    assert_eq!(
        fs::read_to_string(screen.home("Sample/Projects/plan.txt")).unwrap(),
        "plan"
    );

    let mut phases = Vec::new();
    while phases.last().is_none_or(|phase| phase != "switching") {
        let signal = in_time(progress.next()).await.unwrap();
        let args = signal.args().unwrap();
        assert_eq!((args.path.as_str(), args.total), ("~/Sample", 9));
        phases.push(args.phase.clone());
    }
    assert_eq!(phases, ["copying", "copying", "checking", "switching"]);

    // What is in it is kept with it, without a rule of its own.
    folders.keep("~/Sample/Projects").await.unwrap();
    folders.keep("~/Sample").await.unwrap();
    assert_eq!(folders.list().await.unwrap(), ["~/Sample"]);
    let written = list(&screen);
    assert_eq!(written["folders"], json!(["~/Sample"]));
    assert_eq!(
        (&written["version"], &written["cleared-days"]),
        (&json!(1), &json!(7))
    );
}

#[tokio::test]
async fn a_parent_takes_its_kept_folders_along() {
    let screen = screen().await;
    let folders = screen.folders().await;
    folders.keep("~/Sample/Projects").await.unwrap();
    assert!(is_kept(&screen, "Sample/Projects") && !screen.home("Sample").is_symlink());
    folders.keep("~/Sample").await.unwrap();
    assert!(is_kept(&screen, "Sample") && is_kept(&screen, "Sample/Projects"));
    assert_eq!(
        fs::read_to_string(screen.home("Sample/Projects/plan.txt")).unwrap(),
        "plan"
    );
    assert_eq!(
        fs::read_to_string(screen.home("Sample/notes.txt")).unwrap(),
        "notes"
    );
    assert_eq!(
        folders.list().await.unwrap(),
        ["~/Sample/Projects", "~/Sample"]
    );
    let left: Vec<_> = fs::read_dir(screen.path("home"))
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(left.len(), 2, "{left:?}");
}

#[tokio::test]
async fn a_folder_without_a_rule_stays_until_the_next_boot() {
    let screen = screen().await;
    let folders = screen.folders().await;
    folders.keep("~/Sample").await.unwrap();
    let (name, text) = error(folders.stop_keeping("~/Sample/Projects").await);
    assert!(
        name == "Refused" && text.contains("is kept with ~/Sample"),
        "{text}"
    );
    folders.stop_keeping("~/Sample").await.unwrap();
    assert!(is_kept(&screen, "Sample") && folders.list().await.unwrap().is_empty());
    assert_eq!(list(&screen)["stopped"], json!(["~/Sample"]));
    assert_eq!(error(folders.stop_keeping("~/Sample").await).0, "NotFound");
    // Changed your mind.
    folders.keep("~/Sample/Projects").await.unwrap();
    folders.keep("~/Sample").await.unwrap();
    assert_eq!(
        folders.list().await.unwrap(),
        ["~/Sample/Projects", "~/Sample"]
    );
    assert_eq!(list(&screen)["stopped"], json!([]));
}

#[tokio::test]
async fn the_whole_list_counts_after_an_edit_by_hand() {
    let screen = screen().await;
    let folders = screen.folders().await;
    folders.keep("~/Sample").await.unwrap();
    folders
        .set_list(&["~/New/Deep", "~/.config/doma", "~/Sample/Projects", "~/New"])
        .await
        .unwrap();
    // Folders that weren't there are made.
    assert!(is_kept(&screen, "New") && is_kept(&screen, "New/Deep"));
    assert_eq!(
        folders.list().await.unwrap(),
        ["~/New/Deep", "~/Sample/Projects", "~/New"]
    );
    // One bad entry doesn't stop the others.
    let (name, _) = error(folders.set_list(&["~/Sample/notes.txt", "~/Other"]).await);
    assert_eq!(name, "Failed");
    assert_eq!(folders.list().await.unwrap(), ["~/Other"]);
    assert_eq!(error(folders.set_list(&["~/../x"]).await).0, "Refused");
    folders.set_list(&["~/"]).await.unwrap();
    assert!(!screen.path("home").is_symlink());
}

#[tokio::test]
async fn what_the_real_helper_refuses_is_refused() {
    let screen = screen().await;
    let folders = screen.folders().await;
    std::os::unix::fs::symlink(screen.home("Sample"), screen.home("Link")).unwrap();
    std::os::unix::fs::symlink("/", screen.home("Out")).unwrap();
    for (path, name) in [
        ("~/Nothing", "NotFound"),
        ("~/Link", "Refused"),
        ("~/Link/Projects", "Refused"),
        ("~/Out/tmp", "Refused"),
        ("~/Sample/notes.txt", "Refused"),
        ("~/../Sample", "Refused"),
        ("/etc", "Refused"),
        ("Sample", "Refused"),
        ("", "Refused"),
    ] {
        assert_eq!(error(folders.keep(path).await).0, name, "{path}");
    }
    assert!(folders.list().await.unwrap().is_empty());
    assert!(!screen.home("Sample").is_symlink());
    assert_eq!(
        error(folders.stop_keeping("~/.config/doma").await).0,
        "Refused"
    );
}

#[tokio::test]
async fn cleared_folders_come_back_under_a_free_name() {
    let screen = screen().await;
    let folders = screen.folders().await;
    let cleared = async |folder: &str| -> Vec<Cleared> {
        serde_json::from_str(&folders.cleared(folder).await.unwrap()).unwrap()
    };
    let all = cleared("~/").await;
    assert_eq!(all.len(), 2);
    assert!(
        all.iter()
            .all(|c| c.folder && c.size > 0 && c.cleared < c.until)
    );
    assert_eq!(cleared("~/Builds").await, all[..1]);
    assert!(cleared("~/Sample").await.is_empty());

    screen.write("home/Builds/robot-2/mine.txt", "mine");
    let back = folders.bring_back(&all[0].id).await.unwrap();
    assert_eq!(back, "~/Builds/robot-2 2");
    assert_eq!(
        fs::read_to_string(screen.home("Builds/robot-2/mine.txt")).unwrap(),
        "mine"
    );
    assert!(
        fs::read_dir(screen.home("Builds/robot-2 2"))
            .unwrap()
            .count()
            > 0
    );
    assert_eq!(error(folders.bring_back(&all[0].id).await).0, "NotFound");
    assert_eq!(error(folders.bring_back("../../etc").await).0, "Refused");

    folders.tidy(30).await.unwrap();
    assert_eq!(cleared("~/").await.len(), 1);
    folders.tidy(1).await.unwrap();
    assert!(cleared("~/").await.is_empty());
    folders.erase(&[&all[1].id]).await.unwrap();
}
