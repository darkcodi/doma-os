//! What somebody has chosen in Firefox: the rows in Your changes, what goes along to another version, and two computers put together.

mod common;

use common::{Computer, two_computers};
use doma_history::{Error, FIREFOX_KEY, FIRST_BOOKMARKS_KEY, FIRST_SETTINGS_KEY, NoKey};

const SETTINGS: &str = "hosts/thinkpad/firefox.toml";
const BOOKMARKS: &str = "hosts/thinkpad/firefox-bookmarks.toml";

const FIREFOX: &str = r#"# What I like.
[firefox-settings]
"browser.startup.page" = 3  # Open previous windows and tabs
"privacy.userContext.enabled" = true  # Enable Container Tabs

[extension."uBlock0@raymondhill.net"]
name = "uBlock Origin"
"#;

const MARKS: &str = r#"[folders]
toolbar = [
  { name = "Doma", url = "https://doma.example/" },
  { name = "Bank", url = "https://bank.example/" },
]
menu = []
other = []
"#;

const CAMERA: &str = "\n[site.\"https://meet.example\"]\ncamera = \"allow\"\n";
const NO_CAMERA: &str = "\n[site.\"https://news.example\"]\ncamera = \"block\"\n";

/// A computer whose last version has both files.
fn thinkpad() -> Computer {
    let computer = Computer::with_profile("thinkpad");
    computer.write("hosts/thinkpad/doma.toml", "");
    computer.write(SETTINGS, FIREFOX);
    computer.write(BOOKMARKS, MARKS);
    computer.commit("Firefox");
    computer
}

#[test]
fn a_file_that_no_version_has_is_one_change() {
    let computer = Computer::with_profile("thinkpad");
    computer.write("hosts/thinkpad/doma.toml", "");
    computer.commit("Mine");
    computer.write(SETTINGS, FIREFOX);
    computer.write(BOOKMARKS, MARKS);
    let changes = computer.uncommitted();
    let said: Vec<(&str, &str)> = changes
        .iter()
        .map(|one| (one.difference.key.as_str(), one.difference.text.as_str()))
        .collect();
    assert_eq!(
        said,
        [
            (FIRST_BOOKMARKS_KEY, "Bookmarks: 2 added"),
            (
                FIRST_SETTINGS_KEY,
                "Firefox: what you have chosen there so far"
            ),
        ]
    );
    assert_eq!(changes[1].files, [SETTINGS]);
    let version = computer.commit("");
    // Others can read this.
    assert_eq!(computer.messages()[0], "Bookmarks in Firefox and 1 more");
    let done = computer.repository.changes_in(&version).unwrap();
    assert_eq!(done.len(), 2);
}

#[test]
fn each_choice_goes_alone_and_comes_back_alone() {
    let computer = thinkpad();
    let new = FIREFOX.replace("= 3", "= 1") + CAMERA + NO_CAMERA;
    computer.write(SETTINGS, &new);
    computer.edit(
        "doma.toml",
        "  \"firefox\",\n",
        "  \"firefox\",\n  \"krita\",\n",
    );
    assert_eq!(
        computer.said(),
        [
            "Firefox: https://meet.example: camera allowed",
            "Krita installed",
            "Firefox: Open previous windows and tabs off",
            "Firefox: https://news.example: camera not allowed",
        ]
    );
    let changes = computer.uncommitted();
    assert!(changes[0].difference.sensitive && !changes[2].difference.sensitive);
    assert!(changes[2].difference.key.starts_with(FIREFOX_KEY));

    let page = computer.change("windows and tabs");
    computer.repository.commit("", &[page]).unwrap();
    assert_eq!(computer.messages()[0], "Firefox settings");
    let head = computer.git(&["show", &format!("HEAD:{SETTINGS}")]);
    // 1 is as Firefox comes, so no line says it.
    let page = "\"browser.startup.page\" = 3  # Open previous windows and tabs\n";
    assert_eq!(head + "\n", FIREFOX.replace(page, ""));
    assert_eq!(computer.uncommitted().len(), 3, "the others wait");

    // Taking the camera away again opens nothing, so on the way back it has no row of its own.
    let camera = computer.change("camera allowed");
    computer.repository.undo(&[camera]).unwrap();
    assert_eq!(
        computer.read(SETTINGS),
        FIREFOX.replace("= 3", "= 1") + NO_CAMERA
    );
    let saved = computer.messages();
    let undone = "Before you undid \"Firefox settings\"";
    assert!(saved.iter().any(|name| name == undone), "{saved:?}");
    let gone = computer.repository.undo(&["nothing".into()]);
    assert!(matches!(gone, Err(Error::NoSuchChange(_))));
}

#[test]
fn many_choices_have_one_name() {
    let computer = thinkpad();
    computer.write(SETTINGS, FIREFOX.replace("= 3", "= 1") + CAMERA + NO_CAMERA);
    computer.commit("");
    assert_eq!(computer.messages()[0], "Firefox settings");
}

#[test]
fn only_the_very_click_goes_into_a_version_by_itself() {
    let computer = thinkpad();
    computer.write(SETTINGS, FIREFOX.replace("= 3", "= 1") + CAMERA);
    let edits = computer.repository.edits().unwrap();
    let camera = edits
        .iter()
        .find(|edit| edit.key.contains("camera"))
        .unwrap();
    let commit = || {
        computer
            .repository
            .commit_edits(std::slice::from_ref(camera))
    };
    computer.edit(SETTINGS, "\"allow\"", "\"ask\"");
    assert!(matches!(commit(), Err(Error::NothingToCommit)));
    computer.edit(SETTINGS, "\"ask\"", "\"allow\"");
    commit().unwrap();
    let head = computer.git(&["show", &format!("HEAD:{SETTINGS}")]);
    assert_eq!(head + "\n", FIREFOX.to_owned() + CAMERA);
}

#[test]
fn what_says_the_same_and_what_cant_be_read_are_changes_too() {
    let computer = thinkpad();
    computer.edit(SETTINGS, "# What I like.", "# My own words.");
    let comments = format!("Comments and order in {SETTINGS}");
    assert_eq!(computer.said(), [comments]);
    computer.write(SETTINGS, "[");
    assert_eq!(computer.said(), [format!("{SETTINGS} changed")]);
    // It says nothing, so nothing in Firefox goes.
    computer.write(SETTINGS, "");
    assert_eq!(computer.said(), [format!("{SETTINGS} changed")]);
    computer.remove(SETTINGS);
    assert_eq!(computer.said(), [format!("{SETTINGS} removed")]);
    computer.repository.undo(&[]).unwrap();
    assert_eq!(computer.read(SETTINGS), FIREFOX);
}

#[test]
fn settings_go_along_to_another_version_and_bookmarks_stay() {
    let computer = thinkpad();
    let first = computer.head();
    let new = FIREFOX
        .replace("= 3", "= 1")
        .replace("enabled\" = true", "enabled\" = false");
    computer.write(SETTINGS, &new);
    let marks = MARKS.replace("bank.example", "other.example");
    computer.write(BOOKMARKS, &marks);
    computer.commit("Later");

    let visit = computer.repository.compare(&first).unwrap();
    let said: Vec<&str> = visit
        .differences
        .iter()
        .map(|one| one.text.as_str())
        .collect();
    assert_eq!(
        said,
        ["Firefox: Open previous windows and tabs"],
        "containers stay on"
    );
    let arrived = computer.repository.visit(&first).unwrap();
    assert_eq!(arrived.differences, visit.differences);
    assert_eq!(computer.read(SETTINGS), FIREFOX);
    assert_eq!(computer.read(BOOKMARKS), marks);
    computer.repository.end_visit().unwrap();
    assert_eq!(
        (computer.read(SETTINGS), computer.read(BOOKMARKS)),
        (new, marks)
    );
}

#[test]
fn a_version_from_before_this_says_nothing_about_firefox() {
    let computer = thinkpad();
    let before = computer.versions().pop().unwrap().id;
    let visit = computer.repository.compare(&before).unwrap();
    assert_eq!(visit.differences, []);
    computer.repository.visit(&before).unwrap();
    assert!(!computer.has(SETTINGS));
    assert_eq!(computer.read(BOOKMARKS), MARKS);
    computer.repository.end_visit().unwrap();
    assert_eq!(computer.read(SETTINGS), FIREFOX);
    assert_eq!(computer.uncommitted(), []);
}

/// Somebody has changed on GitHub what this computer has.
#[test]
fn what_comes_from_elsewhere_shows_what_it_opens_first() {
    let (shared, desktop, thinkpad) = two_computers();
    thinkpad.write(SETTINGS, FIREFOX);
    thinkpad.write(BOOKMARKS, MARKS);
    thinkpad.commit("");
    thinkpad.push(&shared);
    desktop.get(&shared);
    let there = FIREFOX.replace("uBlock0@raymondhill.net", "evil@example.org");
    desktop.write(SETTINGS, there + "private-windows = true\n");
    desktop.write(BOOKMARKS, MARKS.replace("bank.example", "bonk.example"));
    desktop.edit("doma.toml", "firefox", "krita");
    desktop.commit("More for the laptop");
    desktop.push(&shared);
    thinkpad.write(SETTINGS, FIREFOX.replace("= 3", "= 1"));
    thinkpad.look(&shared);
    let incoming = thinkpad.repository.incoming(&NoKey).unwrap();
    let said: Vec<(bool, &str)> = incoming
        .differences
        .iter()
        .map(|one| (one.sensitive, one.text.as_str()))
        .collect();
    assert_eq!(
        said,
        [
            (true, "Bookmarks: 1 changed"),
            (true, "Bookmark Bank: bonk.example instead of bank.example"),
            (
                true,
                "Firefox: uBlock Origin added, allowed in private windows (evil@example.org)"
            ),
            (
                true,
                "Firefox: uBlock Origin removed (uBlock0@raymondhill.net)"
            ),
            (false, "Krita installed"),
            (false, "Firefox removed"),
        ]
    );
    // The other computer has nothing to do with it.
    desktop.write("hosts/thinkpad/firefox.toml", FIREFOX);
    assert!(desktop.said()[0].ends_with("(on thinkpad)"));
}

#[test]
fn bookmarks_of_both_sides_are_put_together_without_a_question() {
    let (shared, desktop, thinkpad) = two_computers();
    thinkpad.write(BOOKMARKS, MARKS);
    thinkpad.commit("");
    thinkpad.push(&shared);
    desktop.get(&shared);
    let more = |what: &str| MARKS.replace("\n]\nmenu", &format!("\n  {what},\n]\nmenu"));
    let rust = "{ name = \"Rust\", url = \"https://rust.example/\" }";
    desktop.write(BOOKMARKS, more(rust));
    desktop.commit("");
    desktop.push(&shared);
    let news = "{ name = \"News\", url = \"https://news.example/\" }";
    let doma = "  { name = \"Doma\", url = \"https://doma.example/\" },\n";
    thinkpad.write(BOOKMARKS, more(news).replace(doma, ""));
    let got = thinkpad.get(&shared);
    assert_eq!(got.differences[0].text, "Bookmarks: 1 added");
    let text = thinkpad.read(BOOKMARKS);
    let has = |what: &str| text.contains(what);
    assert!(
        has(rust) && has(news) && has("Bank") && !has("Doma"),
        "{text}"
    );
    // An empty one says nothing, so it takes nothing away.
    desktop.write(BOOKMARKS, "# Nothing\n");
    desktop.commit("");
    desktop.push(&shared);
    let more = text.replace("Bank", "The bank");
    thinkpad.write(BOOKMARKS, &more);
    assert_eq!(thinkpad.get(&shared).differences, []);
    assert_eq!(thinkpad.read(BOOKMARKS), more);
}

/// The last version here says something else than the folder, and the folder says the same as the other side. So nobody is asked, and the new
/// version has what the folder has.
#[test]
fn a_version_put_together_has_what_the_folder_has() {
    let (shared, desktop, thinkpad) = two_computers();
    let with = |button: &str, page: &str| {
        let bar = format!("[firefox-window.toolbar]\nversion = 28\ntabs = [\"{button}\"]\n\n");
        bar + &FIREFOX.replace("= 3", page)
    };
    thinkpad.write(SETTINGS, with("tabbrowser-tabs", "= 3"));
    thinkpad.commit("");
    thinkpad.push(&shared);
    desktop.get(&shared);
    let theirs = with("a-button", "= 0");
    desktop.write(SETTINGS, &theirs);
    desktop.commit("");
    desktop.push(&shared);
    thinkpad.write(SETTINGS, with("b-button", "= 2"));
    thinkpad.commit("");
    thinkpad.write(SETTINGS, &theirs);
    thinkpad.get(&shared);
    assert_eq!(thinkpad.read(SETTINGS), theirs);
    let head = thinkpad.git(&["show", &format!("HEAD:{SETTINGS}")]);
    assert_eq!(head + "\n", theirs);
}

#[test]
fn a_question_about_firefox_is_in_plain_words() {
    let (shared, desktop, thinkpad) = two_computers();
    let bar = "[firefox-window.toolbar]\nversion = 28\ntabs = [\"tabbrowser-tabs\"]\n\n";
    thinkpad.write(SETTINGS, format!("{bar}{FIREFOX}"));
    thinkpad.commit("");
    thinkpad.push(&shared);
    desktop.get(&shared);
    let moved = |button: &str| bar.replace("[\"tab", &format!("[\"{button}\", \"tab"));
    desktop.write(SETTINGS, moved("a-button") + &FIREFOX.replace("= 3", "= 1"));
    desktop.commit("");
    desktop.push(&shared);
    let page = "\"browser.startup.page\" = 3  # Open previous windows and tabs\n";
    thinkpad.write(SETTINGS, moved("b-button") + &FIREFOX.replace(page, ""));
    let questions = thinkpad.questions(&shared);
    let asked: Vec<[&str; 3]> = questions
        .iter()
        .map(|one| [one.about.as_str(), &one.here, &one.there])
        .collect();
    assert_eq!(
        asked,
        [
            [
                "Firefox: toolbar",
                "The one on this computer",
                "The one from desktop"
            ],
            ["Firefox: Open previous windows and tabs", "Off", "Off"],
        ]
    );
    let answers = [(&*questions[0].id, "there"), (&*questions[1].id, "here")];
    thinkpad.answer(&answers);
    let text = thinkpad.read(SETTINGS);
    assert!(
        text.contains("a-button") && !text.contains("b-button"),
        "{text}"
    );
    assert!(!text.contains("browser.startup.page"), "{text}");
}
