//! Protected files, as far as Explorer has to do with them: the tab in the properties of a folder, and what follows a folder that moves, goes
//! to the Trash or gets into the profile.

mod common;

use common::*;
use doma_explorer::model::{Ask, Properties, Protects, Show, Tab};
use doma_guard::files::{Program, Rules, Step};
use doma_toolkit::{Value, What};
use std::collections::BTreeSet;

const DOCUMENTS: &str = "properties:~/Documents";

fn home() -> Stage {
    let folders = [
        "Documents/taxes/2026.pdf",
        "Documents/plan.txt",
        ".ssh/id_ed25519",
        ".ssh/keys/work",
        "Scratch/idea.txt",
    ];
    let mut s = Stage::with(&folders, |_| {});
    s.settle();
    s
}

fn protect(s: &mut Stage, folder: &str, programs: &[&str]) {
    let programs = programs.iter().map(|one| Program::from(*one)).collect();
    let folder = folder.into();
    assert!(s.service.guard.does(Step::Add { folder, programs }));
    tell(s);
}

/// Somebody has changed the list, here or elsewhere.
fn tell(s: &mut Stage) {
    let news = s.service.protection();
    s.hears(news);
}

fn sheet<'a>(s: &'a Stage, key: &str) -> &'a Properties {
    match &s.files.window(key).unwrap().what {
        Show::Properties(sheet) => sheet,
        _ => panic!("{key} is something else"),
    }
}

fn shown(s: &Stage, key: &str) -> Protects {
    s.files.protects(sheet(s, key))
}

fn names(shown: &Protects) -> Vec<(&str, bool)> {
    let all = shown.who.choices.iter();
    all.map(|choice| (choice.name.as_str(), choice.on))
        .collect()
}

fn open(s: &mut Stage, folder: &str, name: &str, key: &str) {
    s.open(folder);
    s.choose(folder, name, "explorer.properties");
    s.files.turn_to(key, 2);
    s.settle();
    assert_eq!(sheet(s, key).front(), Tab::Protected);
}

fn moves(s: &Stage) -> Vec<(String, String)> {
    let steps = s.service.guard.steps().into_iter();
    steps
        .filter_map(|step| match step {
            Step::Move { from, to } => Some((from, to)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_folder_is_protected_with_a_tick_and_ok() {
    let mut s = home();
    open(&mut s, "~", "Documents", DOCUMENTS);
    let before = shown(&s, DOCUMENTS);
    assert!(!before.tick.on && !before.tick.fixed && before.thing.is_none());
    assert_eq!(names(&before)[0], ("Doma Keys", true));
    assert!(!s.files.has_wishes(sheet(&s, DOCUMENTS)));
    s.click(DOCUMENTS, "properties.protect");
    // Not Paint.
    s.click(DOCUMENTS, "properties.protect.who.2");
    assert!(s.files.has_wishes(sheet(&s, DOCUMENTS)));
    assert_eq!(
        s.service.guard.rules(),
        Rules::default(),
        "nothing counts yet"
    );
    s.click(DOCUMENTS, "properties.apply");
    let programs = s.service.guard.rules().programs("~/Documents");
    assert_eq!(programs.len(), 5);
    assert!(!programs.contains(&"doma-paint:bin/doma-paint".into()));
    assert!(!s.files.has_wishes(sheet(&s, DOCUMENTS)));
    let after = shown(&s, DOCUMENTS);
    assert!(after.tick.on && after.thing.as_deref() == Some("~/Documents"));
    // One more goes, and then all of it.
    s.click(DOCUMENTS, "properties.protect.who.0");
    s.click(DOCUMENTS, "properties.apply");
    assert_eq!(s.service.guard.rules().programs("~/Documents").len(), 4);
    s.click(DOCUMENTS, "properties.protect");
    s.click(DOCUMENTS, "properties.ok");
    assert_eq!(s.service.guard.rules(), Rules::default());
}

#[test]
fn another_program_gets_its_tick() {
    let mut s = home();
    open(&mut s, "~", "Documents", DOCUMENTS);
    s.click(DOCUMENTS, "properties.protect");
    s.click(DOCUMENTS, "properties.protect.allow");
    let window = s.last().key.clone();
    for (name, can) in [("bash", false), ("restic", true)] {
        let what = What::Change(Value::Text(name.into()));
        let pick = s.files.pick_mut(&window).unwrap();
        let apps = pick.apps.clone();
        let done = pick
            .picker
            .event("protected.pick.other", &what, apps.as_deref());
        let doma_protected_windows::picker::Done::Look(turn, wanted) = done else {
            panic!("nobody looks");
        };
        s.files.look_at_program(&window, turn, wanted);
        s.settle();
        let pick = s.files.pick(&window).unwrap();
        assert_eq!(pick.picker.taken().is_some(), can, "{name}");
    }
    let seen = s.files.pick(&window).unwrap().picker.taken().cloned();
    s.files.take_program(&window, &seen.unwrap());
    assert!(!s.is_open(&window));
    assert_eq!(names(&shown(&s, DOCUMENTS)).last(), Some(&("restic", true)));
    s.click(DOCUMENTS, "properties.ok");
    let programs = s.service.guard.rules().programs("~/Documents");
    assert!(programs.contains(&"restic:bin/restic".into()));
}

#[test]
fn what_belongs_to_something_else_says_so() {
    let mut s = home();
    let key = "properties:~/.ssh/keys";
    open(&mut s, "~/.ssh", "keys", key);
    let own = shown(&s, key);
    assert!(own.tick.on && own.tick.fixed);
    assert_eq!(own.tick.note, "This folder belongs to your SSH keys.");
    assert_eq!(names(&own), [("ssh", true)]);
    // The list in Control Panel, at that line.
    s.click(key, "properties.protect.list");
    let page = Ask::Settings("protected-files/ssh-keys".into());
    assert!(s.sent.contains(&page), "{:?}", s.sent);
    protect(&mut s, "~/Documents", &["libreoffice:*"]);
    let key = "properties:~/Documents/taxes";
    open(&mut s, "~/Documents", "taxes", key);
    let inside = shown(&s, key);
    assert!(!inside.tick.on && !inside.tick.fixed);
    assert!(
        inside.tick.note.contains("~/Documents"),
        "{}",
        inside.tick.note
    );
    s.service.guard_is_gone = Some("Nobody is there.".into());
    tell(&mut s);
    assert_eq!(shown(&s, key).gone.as_deref(), Some("Nobody is there."));
    s.click(key, "properties.protect");
    assert!(!s.files.has_wishes(sheet(&s, key)));
}

#[test]
fn a_protected_folder_keeps_its_line_when_it_moves() {
    let mut s = home();
    protect(&mut s, "~/Documents", &["libreoffice:*"]);
    protect(&mut s, "~/Documents/taxes", &[]);
    s.open("~");
    s.files.rename_for_test("~", "Documents", "Papers");
    s.settle();
    // The one in it goes with it.
    let pair = |from: &str, to: &str| (from.to_owned(), to.to_owned());
    assert_eq!(moves(&s), [pair("~/Documents", "~/Papers")]);
    let things: BTreeSet<String> = s.service.guard.rules().things.into_keys().collect();
    assert_eq!(
        things,
        ["~/Papers", "~/Papers/taxes"].map(String::from).into()
    );
    tell(&mut s);
    // A folder around the innermost one, which isn't on the list itself.
    s.files.rename_for_test("~", "Scratch", "Old");
    s.settle();
    assert_eq!(moves(&s).len(), 1);
}

#[test]
fn the_trash_keeps_it_protected() {
    let mut s = home();
    protect(&mut s, "~/Documents/taxes", &[]);
    for name in ["Documents", "Scratch"] {
        s.open("~");
        s.choose("~", name, "explorer.move-to-trash");
        s.settle();
    }
    let trashed = &s.service.trashed;
    assert_eq!(trashed.len(), 1, "{trashed:?}");
    assert_eq!(trashed[0].0, "~/Documents/taxes");
    assert!(trashed[0].1.ends_with("Trash/files/Documents/taxes"));
    assert!(trashed[0].1.is_dir());
    let mut s = home();
    s.open("~/.ssh");
    s.choose("~/.ssh", "id_ed25519", "explorer.move-to-trash");
    s.settle();
    assert_eq!(s.service.trashed[0].0, "ssh-keys");
}

#[test]
fn a_copy_in_the_profile_is_encrypted() {
    let mut s = home();
    protect(&mut s, "~/Documents", &[]);
    s.open("~/Documents");
    let sheet = "properties:~/Documents/plan.txt";
    s.choose("~/Documents", "plan.txt", "explorer.properties");
    s.click(sheet, "properties.include");
    s.click(sheet, "properties.ok");
    let Show::Include(include) = &s.last().what else {
        panic!("nobody asks");
    };
    assert!(include.encrypted && !include.looks_secret);
    let hints = include.hints();
    assert!(
        hints[0].starts_with("This is protected, and every program"),
        "{hints:?}"
    );
    let window = s.last().key.clone();
    s.click(&window, "include.confirm");
    assert_eq!(s.service.rule("~/Documents/plan.txt"), Some((true, true)));
}

/// Any program can have Explorer open a file, so that says nothing about the owner.
#[test]
fn the_guard_hears_nothing_of_what_is_opened() {
    let mut s = home();
    protect(&mut s, "~/Documents", &[]);
    let before = s.service.guard.steps().len();
    let path = s.path("~/Documents/plan.txt").display().to_string();
    s.files.open_named(&path);
    s.settle();
    s.open("~/Documents");
    s.files.open("~/Documents", "plan.txt".as_ref());
    s.settle();
    assert!(s.sent.iter().any(|ask| matches!(ask, Ask::Open(_))));
    let tells = |ask: &Ask| matches!(ask, Ask::Protect(_) | Ask::Trashed(_));
    assert!(!s.sent.iter().any(tells));
    assert_eq!(s.service.guard.steps().len(), before);
    assert!(s.service.trashed.is_empty() && s.service.guard.were_picked().is_empty());
}
