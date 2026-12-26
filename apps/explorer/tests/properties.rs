//! Property sheets: attributes, names, several things at once, and earlier versions.

mod common;

use common::*;
use doma_explorer::model::{Ask, News, Properties, Show};

fn home() -> Stage {
    Stage::with(
        &["Documents/", "Scratch/frame.png", "studio-notes.txt"],
        |service| {
            service.keeps(&["~/Documents"]);
            service.includes("~/studio-notes.txt", false);
        },
    )
}

fn sheet<'a>(s: &'a Stage, key: &str) -> &'a Properties {
    match &s.files.window(key).unwrap().what {
        Show::Properties(sheet) => sheet,
        _ => panic!("{key} is something else"),
    }
}

const NOTES: &str = "properties:~/studio-notes.txt";

#[test]
fn an_earlier_version_comes_back() {
    let mut s = home();
    s.service.versions = vec![
        version("c1", "Warmer evenings", "2026-12-24T11:06:00+01:00"),
        version("c0", "Firefox and printing", "2026-12-21T18:40:00+01:00"),
    ];
    s.service.uncommitted = vec!["home/studio-notes.txt".into()];
    s.open("~");
    s.hold(|ask| matches!(ask, Ask::Versions { .. }));
    s.choose("~", "studio-notes.txt", "explorer.earlier-versions");
    let earlier = |s: &Stage| sheet(s, NOTES).earlier.clone().unwrap();
    assert_eq!(earlier(&s).versions, None);
    s.click(NOTES, "properties.restore");
    assert!(s.sent.is_empty(), "there is nothing to bring back yet");
    s.release();
    assert_eq!(earlier(&s).versions.unwrap().unwrap().len(), 2);
    assert_eq!(earlier(&s).unsaved, Some(true));
    s.select(NOTES, &["1"]);
    let (path, version) = ("~/studio-notes.txt".to_string(), "c0".to_string());
    s.click(NOTES, "properties.view");
    s.click(NOTES, "properties.copy");
    s.click(NOTES, "properties.restore");
    let asks = [
        Ask::ViewVersion {
            path: path.clone(),
            version: version.clone(),
        },
        Ask::CopyVersion {
            path: path.clone(),
            version: version.clone(),
        },
        Ask::BringBack {
            path: path.clone(),
            version,
        },
    ];
    assert_eq!(s.sent, asks);
    s.write("~/studio-notes 2.txt", "older");
    s.hears(News::BroughtBack {
        path,
        result: Ok("~/studio-notes 2.txt".into()),
    });
    assert!(!earlier(&s).busy);
    assert_eq!(s.folder("~").chosen()[0].name, "studio-notes 2.txt");
}

#[test]
fn earlier_versions_say_what_happens_to_the_file_of_today() {
    let mut s = home();
    s.service.versions = vec![version(
        "c1",
        "Warmer evenings",
        "2026-12-24T11:06:00+01:00",
    )];
    s.open("~");
    // It was edited a moment ago, and the versions are faster than the news about that.
    s.service.uncommitted = vec!["home/studio-notes.txt".into()];
    s.hold(|ask| matches!(ask, Ask::Status));
    s.choose("~", "studio-notes.txt", "explorer.earlier-versions");
    let unsaved = |s: &Stage| {
        let earlier = sheet(s, NOTES).earlier.as_ref().unwrap();
        (earlier.versions.is_some(), earlier.unsaved)
    };
    assert_eq!(unsaved(&s), (true, None), "nobody knows yet");
    s.release();
    assert_eq!(unsaved(&s), (true, Some(true)));
    // Committed while the window is open.
    s.service.uncommitted.clear();
    s.hears(News::StatusChanged);
    assert_eq!(unsaved(&s), (true, Some(false)));
}

#[test]
fn attributes_count_when_they_are_applied() {
    let mut s = home();
    s.open("~");
    s.choose("~", "Scratch", "explorer.properties");
    let key = "properties:~/Scratch";
    let ticks = |s: &Stage| s.files.ticks(sheet(s, key)).unwrap();
    assert!(!ticks(&s).keep.on && !s.files.has_wishes(sheet(&s, key)));
    s.click(key, "properties.keep");
    assert!(ticks(&s).keep.on && s.files.has_wishes(sheet(&s, key)));
    s.click(key, "properties.keep");
    assert!(!s.files.has_wishes(sheet(&s, key)), "as it was");
    // Encrypted files are in the repository, and those are kept.
    s.click(key, "properties.encrypt");
    let all = ticks(&s);
    assert!(all.encrypted.on && all.include.on && all.keep.on && all.keep.fixed);
    s.click(key, "properties.include");
    assert!(!ticks(&s).encrypted.on && !ticks(&s).keep.on);
    s.click(key, "properties.keep");
    s.click(key, "properties.ok");
    assert!(!s.is_open(key));
    assert!(s.service.kept().contains(&"~/Scratch"));
}

#[test]
fn several_things_have_one_sheet() {
    let mut s = home();
    s.open("~");
    s.select("~", &["Scratch", "Documents"]);
    s.click("~", "explorer.properties");
    let key = s.files.windows().last().unwrap().key.clone();
    let title = s.files.title(s.files.window(&key).unwrap());
    assert_eq!(title, "Documents, … Properties");
    let ticks = s.files.ticks(sheet(&s, &key)).unwrap();
    assert!(ticks.keep.partly && !ticks.keep.on);
    s.click(&key, "properties.keep");
    s.click(&key, "properties.apply");
    assert!(s.is_open(&key));
    assert!(s.service.kept().contains(&"~/Scratch"));
}

#[test]
fn a_name_can_be_changed_in_properties() {
    let mut s = home();
    s.open("~");
    s.choose("~", "studio-notes.txt", "explorer.properties");
    s.files.typed(NOTES, "properties.name", "a/b");
    s.click(NOTES, "properties.ok");
    assert!(s.is_open(NOTES), "there is something wrong with the name");
    s.files.typed(NOTES, "properties.name", "notes.txt");
    s.click(NOTES, "properties.ok");
    assert!(!s.is_open(NOTES));
    assert!(s.folder("~").entry("notes.txt".as_ref()).is_some());
}
