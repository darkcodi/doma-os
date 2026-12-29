//! The lasting answers as lines, and which copy of them wins.

use doma_permissions::files::{ARRIVING, Arrival, Arriving, Here, file_name};
use doma_permissions::{
    App, Change, Everywhere, FileRule, Kept, Kind, Level, Lines, May, Request, Verdict,
};

fn lines(all: &[(&str, &str)]) -> Lines {
    let all = all.iter();
    all.map(|(name, value)| (name.to_string(), value.to_string()))
        .collect()
}

const ALL: &[(&str, &str)] = &[
    ("address *.blender.org", "yes"),
    ("address 203.0.113.7", "no"),
    ("change-file ~/Documents/a.txt", "no"),
    ("device printer.local", "yes"),
    ("file ~/Documents/a.txt", "read"),
    ("first-start", "answered"),
    ("folder ~/Documents", "read-and-change"),
    ("folder ~/Secret", "no"),
    ("internet", "ask"),
    ("own-program helper", "no"),
    ("own-programs", "ask"),
    ("program ffmpeg", "yes"),
];

fn blender(all: &[(&str, &str)]) -> App {
    App::new("blender").with_lines(&lines(all)).unwrap()
}

#[test]
fn answers_become_lines_and_come_back() {
    assert_eq!(blender(ALL).kept(), lines(ALL));
    let all = [("camera", "off"), ("folder ~/Secret", "closed")];
    let everywhere = Everywhere::default().with_lines(&lines(&all)).unwrap();
    assert!(everywhere.camera_off && everywhere.closes("~/Secret/a"));
    assert_eq!(everywhere.kept(), lines(&all));
    for bad in [
        ("internet", "perhaps"),
        ("internets", "yes"),
        ("folder ~/a/../..", "read"),
        ("folder ~/a/", "read"),
        ("folder /etc", "read"),
        ("folder ~/.config/doma/hosts", "read"),
        ("folder ~/a\nb", "read"),
        ("address Blender.org", "yes"),
        ("address localhost", "yes"),
        ("program a/b", "yes"),
        ("change-file ~/a", "yes"),
    ] {
        assert!(App::new("a").with_lines(&lines(&[bad])).is_err(), "{bad:?}");
    }
}

#[test]
fn using_an_app_changes_no_line() {
    let mut app = blender(ALL);
    let before = app.kept();
    let file = |path: &str, may: May| FileRule {
        path: path.into(),
        may,
        is_folder: false,
        last_used: None,
        until_closed: false,
    };
    // Also a file that was refused before, and then chosen.
    let chosen = ["~/Pictures/sea.png", "~/Secret", "~/Documents/a.txt"];
    let files = chosen.map(|path| file(path, May::ReadAndChange));
    app.chosen(&Everywhere::default(), &files).unwrap();
    let sea = Request::File {
        path: "~/Pictures/sea.png".into(),
        is_folder: false,
        change: true,
    };
    assert_eq!(app.verdict(&Everywhere::default(), &sea), Verdict::Yes);
    app.used(&sea, 1_798_500_000);
    app.for_now.insert(Kind::Internet, Level::Yes);
    app.close();
    assert_eq!(app.kept(), before);
    // Saying it in a window is an answer.
    let file = file("~/Pictures/sea.png", May::Read);
    app.apply(&[Change::File { file }]).unwrap();
    assert_eq!(app.kept()["file ~/Pictures/sea.png"], "read");
}

#[test]
fn nobody_has_answered_for_an_app_from_before() {
    let old = r#"{"app":"firefox","decided":true,"everything":true}"#;
    let old: App = serde_json::from_str(old).unwrap();
    assert!(old.clone().known_as("firefox", true).kept().is_empty());
    let chosen = lines(&[("everything", "yes"), ("first-start", "answered")]);
    assert_eq!(old.clone().known_as("firefox", false).kept(), chosen);
    let mut app = old.known_as("firefox", true);
    app.apply(&[Change::Everything { on: false }]).unwrap();
    app.apply(&[Change::Everything { on: true }]).unwrap();
    assert_eq!(app.kept(), chosen);
}

#[test]
fn what_allows_more_comes_only_if_somebody_agreed() {
    let here = blender(&[("folder ~/Pictures", "no"), ("internet", "ask")]);
    let was = here.kept();
    let more = lines(&[("folder ~/Pictures", "read"), ("internet", "yes")]);
    let less = lines(&[
        ("camera", "no"),
        ("folder ~/Pictures", "no"),
        ("internet", "no"),
    ]);
    assert_eq!(here.take(&was, &more, false).kept(), was);
    assert_eq!(here.take(&was, &more, true).kept(), more);
    assert_eq!(here.take(&was, &less, false).kept(), less);
    // The owner has said something else since. Of two answers, the one that allows less.
    let since = blender(&[("folder ~/Pictures", "no"), ("internet", "no")]);
    let agreed = lines(&[("folder ~/Pictures", "read"), ("internet", "yes")]);
    let taken = since.take(&was, &agreed, true).kept();
    assert_eq!(taken["internet"], "no");
    assert_eq!(taken["folder ~/Pictures"], "read");
    // Without the line that only lets it read, the folder around it counts, and that allows more.
    let here = blender(&[("folder ~/a", "read-and-change"), ("folder ~/a/b", "read")]);
    let without = lines(&[("folder ~/a", "read-and-change")]);
    assert_eq!(here.take(&here.kept(), &without, false).kept(), here.kept());
}

#[test]
fn what_arrives_counts_before_the_service_has_taken_it() {
    let folder = tempfile::tempdir().unwrap();
    let write = |name: &str, text: &str| std::fs::write(folder.path().join(name), text).unwrap();
    let here = blender(&[("internet", "yes")]);
    write(
        &file_name("blender"),
        &serde_json::to_string(&here).unwrap(),
    );
    write(&file_name("gimp"), "{ broken");
    let arrival = Arrival {
        was: here.kept(),
        then: lines(&[("internet", "no")]),
    };
    let all = ["blender", "gimp", "krita", "../evil"];
    let all = all.map(|id| (id.to_owned(), arrival.clone()));
    write(
        ARRIVING,
        &serde_json::to_string(&Arriving(all.into())).unwrap(),
    );
    let here = Here::read(folder.path()).unwrap();
    assert_eq!(
        here.apps["blender"].as_ref().unwrap().kept()["internet"],
        "no"
    );
    assert_eq!(here.apps["gimp"], None);
    assert_eq!(here.apps.len(), 3);
}
