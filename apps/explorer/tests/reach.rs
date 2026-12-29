//! The tab Apps in the properties of a folder: who can reach it, and what a click there changes.

mod common;

use common::*;
use doma_explorer::model::{Ask, News, Properties, Reach, Show, Tab};
use doma_permissions::May;

const SCRATCH: &str = "properties:~/Scratch";
const INSIDE: &str = "properties:~/Projects/film";

fn home() -> Stage {
    let folders = ["Scratch/frame.png", "Projects/film/", "notes.txt"];
    Stage::with(&folders, |service| service.answers.apps = reaching())
}

fn sheet<'a>(s: &'a Stage, key: &str) -> &'a Properties {
    match &s.files.window(key).unwrap().what {
        Show::Properties(sheet) => sheet,
        _ => panic!("{key} is something else"),
    }
}

fn reach<'a>(s: &'a Stage, key: &str) -> &'a Reach {
    sheet(s, key).reach.as_ref().unwrap()
}

fn rows(s: &Stage, key: &str) -> Vec<String> {
    let rows = reach(s, key).rows.iter();
    rows.map(|row| match &row.through {
        Some(through) => format!("{} | {} | {through}", row.name, row.answer()),
        None => format!("{} | {}", row.name, row.answer()),
    })
    .collect()
}

fn open(s: &mut Stage, folder: &str, name: &str, key: &str) {
    s.open(folder);
    s.choose(folder, name, "explorer.properties");
    s.files.turn_to(key, 1);
    s.settle();
    assert_eq!(sheet(s, key).front(), Tab::Apps);
}

/// The small window that is open.
fn small(s: &Stage) -> String {
    let windows = s.files.windows();
    let small = windows
        .iter()
        .find(|window| matches!(window.what, Show::Right(_)));
    small.unwrap().key.clone()
}

#[test]
fn a_folder_shows_who_can_reach_it() {
    let mut s = home();
    open(&mut s, "~", "Scratch", SCRATCH);
    let all = [
        "Firefox | Not isolated",
        "KeePassXC | Read",
        "Telegram | No",
        "VS Codium | Read and change",
    ];
    assert_eq!(rows(&s, SCRATCH), all);
    open(&mut s, "~/Projects", "film", INSIDE);
    assert_eq!(
        rows(&s, INSIDE),
        [
            "Firefox | Not isolated",
            "GIMP | Read and change | Projects"
        ]
    );
    // It is changed where it belongs, or gets one of its own.
    s.select(INSIDE, &["1"]);
    assert!(!reach(&s, INSIDE).can_remove() && reach(&s, INSIDE).can_change());
    s.select(INSIDE, &["0"]);
    assert!(!reach(&s, INSIDE).can_remove() && !reach(&s, INSIDE).can_change());
}

#[test]
fn a_file_has_no_such_tab() {
    let mut s = home();
    s.open("~");
    s.choose("~", "notes.txt", "explorer.properties");
    let tabs = sheet(&s, "properties:~/notes.txt").tabs();
    assert_eq!(tabs, [Tab::General, Tab::Earlier]);
}

#[test]
fn what_is_changed_counts_with_apply() {
    let mut s = home();
    open(&mut s, "~", "Scratch", SCRATCH);
    s.select(SCRATCH, &["1"]);
    s.click(SCRATCH, "properties.apps.change");
    let window = small(&s);
    s.click(&window, "right.answer.1");
    s.click(&window, "right.ok");
    s.select(SCRATCH, &["2"]);
    s.click(SCRATCH, "properties.apps.remove");
    s.click(SCRATCH, "properties.apps.close-folder");
    assert_eq!(
        rows(&s, SCRATCH),
        [
            "Firefox | Not isolated",
            "KeePassXC | Read and change",
            "VS Codium | Read and change"
        ]
    );
    assert!(s.files.has_wishes(sheet(&s, SCRATCH)));
    let files = |s: &Stage, id: &str| {
        let mut apps = s.service.answers.apps.iter();
        let known = apps.find(|known| known.app.app == id).unwrap();
        known.app.files.clone()
    };
    assert_eq!(files(&s, "keepassxc")[0].may, May::Read);
    s.click(SCRATCH, "properties.apply");
    assert_eq!(files(&s, "keepassxc")[0].may, May::ReadAndChange);
    assert!(files(&s, "keepassxc")[0].last_used.is_some());
    assert!(files(&s, "telegram").is_empty());
    let closed = &s.service.answers.everywhere.closed_folders;
    assert_eq!(*closed, ["~/Scratch"]);
    assert!(!s.files.has_wishes(sheet(&s, SCRATCH)));
    assert!(reach(&s, SCRATCH).closed().on);
}

#[test]
fn an_app_is_added_and_a_running_one_is_asked_about() {
    let mut s = home();
    s.service.running = vec!["blender".into()];
    open(&mut s, "~", "Scratch", SCRATCH);
    s.click(SCRATCH, "properties.apps.add");
    let window = small(&s);
    let Show::Right(right) = &s.files.window(&window).unwrap().what else {
        unreachable!()
    };
    let names: Vec<&str> = right.apps.iter().map(|(_, name)| &**name).collect();
    // The others have an answer already, or can do everything.
    assert_eq!(names, ["Blender", "GIMP"]);
    s.click(&window, "right.ok");
    assert!(s.files.window(&window).is_some(), "no app is chosen yet");
    s.files.choose_right(&window, 0);
    s.click(&window, "right.ok");
    s.click(SCRATCH, "properties.ok");
    assert!(s.files.window(SCRATCH).is_none());
    let alert = s.files.windows().last().unwrap().clone();
    let Show::Alert(message) = &alert.what else {
        panic!("nobody asks")
    };
    assert!(message.text.starts_with("Blender has to start again"));
    s.click(&alert.key, "alert.restart-now");
    assert_eq!(s.service.restarted, ["blender"]);
}

#[test]
fn a_closed_folder_closes_what_is_in_it() {
    let mut s = home();
    s.service.answers.everywhere.closed_folders = vec!["~/Projects".into()];
    open(&mut s, "~/Projects", "film", INSIDE);
    let closed = reach(&s, INSIDE).closed();
    assert!(closed.on && closed.fixed);
    assert_eq!(closed.note, "It is so for Projects.");
    s.click(INSIDE, "properties.apps.close-folder");
    assert!(reach(&s, INSIDE).closed().on);
}

#[test]
fn without_the_service_the_tab_says_so_and_news_bring_it_back() {
    let mut s = home();
    s.service.refuses = Some("Nobody is there.".into());
    open(&mut s, "~", "Scratch", SCRATCH);
    assert_eq!(reach(&s, SCRATCH).gone.as_deref(), Some("Nobody is there."));
    s.click(SCRATCH, "properties.apps.add");
    assert!(s.files.windows().len() < 3);
    s.service.refuses = None;
    s.files.news(News::RightsChanged);
    s.settle();
    assert_eq!(rows(&s, SCRATCH).len(), 4);
    // A window without the tab asks nobody.
    s.click(SCRATCH, "properties.cancel");
    s.hold(|ask| matches!(ask, Ask::Apps { .. }));
    s.files.news(News::RightsChanged);
    s.settle();
    assert!(s.held.is_empty());
}
