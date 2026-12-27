//! The small things of everyday work: several names at once, new files, erasing for good, windows beside each other, and an
//! address that helps.

mod common;

use common::Stage;
use doma_explorer::model::{Node, Place};
use std::ffi::OsStr;

#[test]
fn a_new_text_file_can_be_named_at_once_and_taken_back() {
    let mut s = Stage::new(&["a.txt"]);
    s.open("~");
    s.click("~", "explorer.new-file");
    assert_eq!(s.text("~/New text file.txt"), "");
    let rename = s.files.renaming("~").expect("its name is a field").clone();
    assert_eq!(rename.name, "New text file.txt");
    s.files.typed("~", "explorer.rename.name", "Shopping.txt");
    s.files.end_rename("~", true);
    s.settle();
    assert_eq!(s.names("~"), ["a.txt", "Shopping.txt"]);
    s.click("~", "explorer.undo");
    assert_eq!(
        s.command("~", "explorer.undo-last").unwrap().text,
        "Undo new text file"
    );
    s.click("~", "explorer.undo");
    assert_eq!(s.names("~"), ["a.txt"]);
}

#[test]
fn erasing_for_good_asks_first_and_leaves_nothing_in_the_trash() {
    let mut s = Stage::with(&["a.txt", "b.txt", "Kept/x", "c.txt"], |service| {
        service.keeps(&["~/Kept"]);
    });
    s.open("~");
    s.select("~", &["Kept", "a.txt", "b.txt"]);
    s.click("~", "explorer.erase");
    let (text, more) = s.message().unwrap();
    assert_eq!(text, "Erase these 3 items for good?");
    assert_eq!(
        more,
        "They don't go to the Trash, and Undo can't bring them back."
    );
    let question = s.last().key.clone();
    s.click(&question, "alert.cancel");
    assert_eq!(s.names("~"), ["Kept", "a.txt", "b.txt", "c.txt"]);
    s.click("~", "explorer.erase");
    let question = s.last().key.clone();
    s.click(&question, "alert.erase");
    assert_eq!(s.names("~"), ["c.txt"]);
    assert!(!s.exists("~/.local/share/Trash/files/a.txt"));
    // What was kept there isn't any more, or an empty folder would come back.
    assert!(s.service.kept().is_empty());
    let undo = s.command("~", "explorer.undo-last").unwrap();
    assert_eq!((undo.text.as_str(), undo.off), ("Can't undo erasing", true));
}

#[test]
fn the_middle_button_opens_a_folder_in_a_window_of_its_own() {
    let mut s = Stage::new(&["Music/a", "notes.txt"]);
    s.open("~");
    s.files.open_beside("~", OsStr::new("Music"));
    s.files.open_beside("~", OsStr::new("notes.txt"));
    let music = Node::Place(Place::Folder(s.path("~/Music")));
    s.files.open_node_beside("~", &music);
    s.settle();
    let titles = s.files.windows().iter().map(|window| s.files.title(window));
    assert_eq!(titles.collect::<Vec<_>>(), ["Home", "Music", "Music"]);
}

#[test]
fn several_files_get_one_name_with_numbers_in_the_order_they_show() {
    let mut s = Stage::with(&["b.jpg", "a.png", "c.jpg", "Harbor (2).jpg"], |service| {
        service.includes("~/a.png", false);
        service.includes("~/c.jpg", false);
    });
    s.open("~");
    s.select("~", &["c.jpg", "b.jpg", "a.png"]);
    s.click("~", "explorer.rename");
    // The first one has the field, and all of them stay selected.
    assert_eq!(s.files.renaming("~").unwrap().name, "a.png");
    assert_eq!(s.folder("~").chosen().len(), 3);
    s.files.typed("~", "explorer.rename.name", "Harbor.png");
    s.files.end_rename("~", true);
    s.settle();
    let new = [
        "Harbor (1).png",
        "Harbor (2).jpg",
        "Harbor (3).jpg",
        "Harbor (4).jpg",
    ];
    let new = [new[0], new[1], new[2], new[3]];
    assert_eq!(s.names("~"), new);
    let chosen = s.folder("~").chosen();
    let chosen: Vec<_> = chosen.iter().map(|entry| entry.shown_name()).collect();
    assert_eq!(chosen, [new[0], new[2], new[3]]);
    assert_eq!(s.service.rule("~/Harbor (1).png"), Some((true, false)));
    assert_eq!(s.service.rule("~/Harbor (4).jpg"), Some((true, false)));
    // One step back, for all of them.
    s.click("~", "explorer.undo");
    assert_eq!(s.names("~"), ["a.png", "b.jpg", "c.jpg", "Harbor (2).jpg"]);
    assert_eq!(s.service.rule("~/c.jpg"), Some((true, false)));
    assert!(s.command("~", "explorer.undo-last").unwrap().off);
}

#[test]
fn files_can_change_names_among_each_other_and_their_rules_go_along() {
    let mut s = Stage::with(&["x (1).a", "x (2).a"], |service| {
        service.includes("~/x (1).a", true);
    });
    s.write("~/x (1).a", "one");
    s.write("~/x (2).a", "two");
    s.open("~");
    s.files.sort_by("~", doma_explorer::model::Sort::Name, true);
    s.select("~", &["x (1).a", "x (2).a"]);
    s.click("~", "explorer.rename");
    s.files.typed("~", "explorer.rename.name", "x");
    s.files.end_rename("~", true);
    s.settle();
    assert_eq!(
        (s.text("~/x (1).a"), s.text("~/x (2).a")),
        ("two".into(), "one".into())
    );
    assert_eq!(s.service.rule("~/x (2).a"), Some((true, true)));
    assert_eq!(s.service.rule("~/x (1).a"), None);
}

#[test]
fn a_name_that_cant_be_stays_and_one_that_is_the_same_does_nothing() {
    let mut s = Stage::new(&["a.txt", "b.txt"]);
    s.open("~");
    s.select("~", &["a.txt", "b.txt"]);
    s.click("~", "explorer.rename");
    s.files.end_rename("~", true);
    s.settle();
    assert_eq!(s.names("~"), ["a.txt", "b.txt"]);
    s.click("~", "explorer.rename");
    s.files.typed("~", "explorer.rename.name", "a/b");
    s.files.end_rename("~", true);
    let (text, more) = s.message().unwrap();
    assert_eq!(text, "A name can't have a slash in it.");
    assert_eq!(more, "They keep their names.");
}

#[test]
fn what_was_found_leads_to_its_folder() {
    let mut s = Stage::new(&["walk.txt", "film/cuts/walk.mp4", "film/cuts/other"]);
    s.open("~");
    s.click("~", "explorer.search");
    s.files.typed("~", "explorer.search.words", "walk");
    s.click("~", "explorer.search.start");
    s.choose("~", "film/cuts/walk.mp4", "explorer.open-its-folder");
    let key = s.last().key.clone();
    assert_eq!(s.title(&key), "cuts");
    let chosen = |s: &Stage, key: &str| -> Vec<String> {
        let chosen = s.folder(key).chosen().into_iter();
        chosen.map(|entry| entry.shown_name()).collect()
    };
    assert_eq!(chosen(&s, &key), ["walk.mp4"]);
    // The results are still there, also for something in the folder that was searched.
    assert_eq!(s.folder("~").count(), 2);
    s.choose("~", "walk.txt", "explorer.open-its-folder");
    let key = s.last().key.clone();
    assert_ne!(key, "~");
    assert_eq!(
        (s.title(&key), chosen(&s, &key)),
        ("Home".into(), vec!["walk.txt".into()])
    );
    // It is only there for what was found.
    assert!(
        s.item(&key, "walk.txt", "explorer.open-its-folder")
            .is_none()
    );
}
