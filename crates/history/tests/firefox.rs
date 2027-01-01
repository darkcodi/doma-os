//! What somebody has chosen in Firefox: the rows in Your changes, what goes along to another version, and two computers put together.

mod common;

use common::{Computer, PROFILE, two_computers};
use doma_bus::types::Question;
use doma_firefox::{Changes, Key, Value};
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
            "Firefox: camera allowed for https://meet.example",
            "Krita installed",
            "Firefox: turned off: Open previous windows and tabs",
            "Firefox: camera not allowed for https://news.example",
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

/// The profile service lets count what Doma itself has written after a click, and by then the disk can say something else.
#[test]
fn whoever_moves_the_files_says_what_they_were_and_what_they_are() {
    let computer = thinkpad();
    let first = computer.head();
    let new = FIREFOX.replace("= 3", "= 1") + CAMERA;
    computer.write(SETTINGS, &new);
    let camera = [computer.change("camera allowed")];
    let moved = computer.repository.if_undone(&camera).unwrap();
    assert_eq!(moved.from.settings, new);
    assert_eq!(moved.to.settings, FIREFOX.replace("= 3", "= 1"));
    assert_eq!(
        (&*moved.from.bookmarks, &*moved.to.bookmarks),
        (MARKS, MARKS)
    );
    assert_eq!(computer.read(SETTINGS), new, "nothing has changed");
    computer.repository.undo(&camera).unwrap();
    assert_eq!(computer.read(SETTINGS), moved.to.settings);

    computer.write(SETTINGS, "[firefox]\nbookmarks = false\n".to_owned() + &new);
    computer.commit("Later");
    let texts = computer.repository.firefox_in_the_last_version().unwrap();
    assert_eq!(texts.settings, computer.read(SETTINGS));
    let there = computer.repository.firefox_on_a_visit(&first).unwrap();
    computer.repository.visit(&first).unwrap();
    assert_eq!(there.unwrap().settings, computer.read(SETTINGS));
    let today = computer.versions()[0].id.clone();
    let back = computer.repository.firefox_on_a_visit(&today).unwrap();
    assert_eq!(back, None, "that is no version but today's text");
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
            (
                true,
                "Bookmark “Bank”: bonk.example instead of bank.example"
            ),
            (
                true,
                "Firefox: “uBlock Origin” added, allowed in private windows (evil@example.org)"
            ),
            (
                true,
                "Firefox: “uBlock Origin” removed (uBlock0@raymondhill.net)"
            ),
            (false, "Krita installed"),
            (false, "Firefox removed"),
        ]
    );
    let here = thinkpad.read(SETTINGS);
    let firefox = thinkpad.get(&shared).firefox;
    assert_eq!(firefox.from.settings, here);
    assert_eq!(firefox.to.settings, thinkpad.read(SETTINGS));
    assert!(firefox.to.bookmarks.contains("bonk.example"));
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

/// Both have this file. Then one of them changes it here, and the other one there. The questions as they are on screen.
fn both_change(base: &str, here: &str, there: &str) -> (Computer, Vec<Question>, Vec<[String; 3]>) {
    let (shared, desktop, thinkpad) = two_computers();
    thinkpad.write(SETTINGS, base);
    thinkpad.commit("");
    thinkpad.push(&shared);
    desktop.get(&shared);
    desktop.write(SETTINGS, there);
    desktop.commit("");
    desktop.push(&shared);
    thinkpad.write(SETTINGS, here);
    thinkpad.commit("");
    let questions = thinkpad.questions(&shared);
    let asked = questions
        .iter()
        .map(|one| [one.about.clone(), one.here.clone(), one.there.clone()]);
    let asked = asked.collect();
    (thinkpad, questions, asked)
}

#[test]
fn a_question_about_firefox_is_in_plain_words() {
    let bar = "[firefox-window.toolbar]\nversion = 28\ntabs = [\"tabbrowser-tabs\"]\n\n";
    let moved = |button: &str| bar.replace("[\"tab", &format!("[\"{button}\", \"tab"));
    let page = "\"browser.startup.page\" = 3  # Open previous windows and tabs\n";
    let site = |rule: &str| {
        format!("\n[site.\"https://meet.example\"]\ncamera = \"{rule}\"\nmicrophone = \"{rule}\"\n")
    };
    let private = "private-windows = true\nenabled = false\n";
    let (thinkpad, questions, asked) = both_change(
        &format!("{bar}{FIREFOX}{}", site("ask")),
        // 1 is as Firefox comes, so both have turned it off, and nobody has to choose between two spellings of that.
        &[
            &moved("b-button"),
            &FIREFOX.replace(page, ""),
            "private-windows = false\n",
            &site("block"),
        ]
        .concat(),
        &[
            &moved("a-button"),
            &FIREFOX.replace("= 3", "= 1"),
            private,
            &site("allow"),
        ]
        .concat(),
    );
    assert_eq!(
        asked,
        [
            [
                "Firefox: toolbar",
                "The one on this computer",
                "The one from desktop"
            ],
            [
                "Firefox: private windows for extension uBlock0@raymondhill.net",
                "Not allowed",
                "Allowed"
            ],
            [
                "Firefox: camera on https://meet.example",
                "Not allowed",
                "Allowed"
            ],
            [
                "Firefox: microphone on https://meet.example",
                "Not allowed",
                "Allowed"
            ],
        ]
        .map(|one| one.map(String::from))
    );
    let sides = ["there", "here", "here", "there"];
    let ids = questions.iter().map(|one| one.id.as_str());
    thinkpad.answer(&ids.zip(sides).collect::<Vec<_>>());
    let text = thinkpad.read(SETTINGS);
    let has = |what: &str| text.contains(what);
    assert!(has("a-button") && !has("b-button"), "{text}");
    assert!(!has("browser.startup.page"), "{text}");
    assert!(
        has("camera = \"block\"\nmicrophone = \"allow\"\n"),
        "{text}"
    );
    assert_eq!(thinkpad.uncommitted(), []);
}

/// Half an entry counts for nothing, so the owner would have chosen something and got nothing.
#[test]
fn what_one_side_has_removed_is_chosen_as_a_whole() {
    let entries = [
        (
            "\n[extension.\"a@a.example\"]\nname = \"A\"\nshortcuts = { go = \"Ctrl+Alt+U\" }\n",
            "name = \"A\"\n",
            "name = \"A\"\nenabled = false\n",
            ["Firefox: extension a@a.example", "Removed", "Off"],
        ),
        (
            "\n[search-engine.ac5a02f3-7d0e-4a3b-9a58-0d4b9b1c2d3e]\nname = \"Docs\"\nurl = \"https://docs.example/?q={searchTerms}\"\n",
            "docs.example",
            "find.example",
            [
                "Firefox: search engine “Docs”",
                "Removed",
                "“Docs” (find.example)",
            ],
        ),
        (
            "\n[container.6]\nname = \"Shop\"\ncolor = \"blue\"\nicon = \"cart\"\n",
            "blue",
            "red",
            ["Firefox: container “Shop”", "Removed", "“Shop”, red"],
        ),
        (
            "\n[open-file.\"application/pdf\"]\ndo = \"app\"\napp = \"one.desktop\"\n",
            "one.desktop",
            "two.desktop",
            ["Firefox: PDF files", "As usual", "Opened with two.desktop"],
        ),
    ];
    let all: String = entries.iter().map(|one| one.0).collect();
    let changed: String = entries
        .iter()
        .map(|(entry, from, to, _)| entry.replace(from, to))
        .collect();
    let texts = [&all, "", &changed].map(|more| FIREFOX.to_owned() + more);
    let [base, here, there] = &texts;
    for side in ["there", "here"] {
        let (thinkpad, questions, asked) = both_change(base, here, there);
        assert_eq!(asked, entries.map(|one| one.3.map(String::from)));
        let ids = questions.iter().map(|one| (one.id.as_str(), side));
        thinkpad.answer(&ids.collect::<Vec<_>>());
        let read = doma_firefox::read(&thinkpad.read(SETTINGS)).unwrap();
        assert_eq!(read.notes, [], "nothing half is left");
        let wanted = if side == "there" { there } else { here };
        assert_eq!(read.known, doma_firefox::read(wanted).unwrap().known);
        assert_eq!(thinkpad.uncommitted(), []);
    }
}

/// The service writes each click behind the one before, and both go into one version.
#[test]
fn two_clicks_that_commit_themselves_leave_nothing() {
    let computer = thinkpad();
    let click = |name: &str, value: Value| {
        let clicks = Changes::from([(Key::preference(name), Some(value))]);
        let text = doma_firefox::write(&computer.read(SETTINGS), &clicks);
        computer.write(SETTINGS, text.unwrap());
    };
    click("general.autoScroll", Value::Flag(true));
    click("browser.uidensity", Value::Number(2));
    let edits = computer.repository.edits().unwrap();
    assert_eq!(edits.len(), 2);
    computer.repository.commit_edits(&edits).unwrap();
    assert_eq!(computer.uncommitted(), []);
}

/// Otherwise the same row would be there again after the next look at Firefox.
#[test]
fn discarding_the_first_file_leaves_firefox_alone() {
    let computer = Computer::with_profile("thinkpad");
    computer.write("hosts/thinkpad/doma.toml", "");
    computer.commit("Mine");
    computer.write(SETTINGS, FIREFOX);
    computer.write(BOOKMARKS, MARKS);
    let first = |key: &str| {
        let changes = computer.uncommitted();
        let first = changes.iter().find(|one| one.difference.key == key);
        first.map(|one| one.id.clone())
    };
    let marks = first(FIRST_BOOKMARKS_KEY).unwrap();
    computer.repository.undo(&[marks]).unwrap();
    assert!(!computer.has(BOOKMARKS));
    let text = computer.read(SETTINGS);
    assert_eq!(text, format!("{FIREFOX}\n[firefox]\nbookmarks = false\n"));
    assert_eq!(
        computer.said(),
        ["Firefox: what you have chosen there so far, Firefox bookmarks in your profile: off"]
    );
    computer.repository.undo(&[]).unwrap();
    let off = "Firefox settings in your profile: off";
    assert_eq!(computer.said(), [off]);
    assert_eq!(first(FIRST_SETTINGS_KEY), None, "the file came again");
    computer.commit("");
    assert_eq!(computer.messages()[0], "Firefox settings");
    // Whoever takes the line out, or the whole file, turns it on again.
    computer.remove(SETTINGS);
    let changes = computer.uncommitted();
    let said = &changes[0].difference;
    assert_eq!(said.text, "Firefox settings in your profile: on");
    assert!(said.sensitive);
    computer.repository.undo(&[]).unwrap();
    assert!(computer.read(SETTINGS).ends_with("settings = false\n"));
}

/// Not what the owner has chosen in Firefox, but whether Doma may take it along at all.
#[test]
fn the_switches_stay_as_they_are_today() {
    let computer = thinkpad();
    let first = computer.head();
    let before = computer.versions().pop().unwrap().id;
    let off = "\n[firefox]\nsettings = false\n";
    let today = FIREFOX.replace("= 3", "= 1") + off;
    computer.write(SETTINGS, &today);
    computer.commit("");
    // Doma leaves Firefox alone, so nothing changes there.
    let visit = computer.repository.visit(&first).unwrap();
    assert_eq!(visit.differences, []);
    assert_eq!(computer.read(SETTINGS), FIREFOX.to_owned() + off);
    assert_eq!(computer.uncommitted(), []);
    computer.repository.visit(&before).unwrap();
    assert!(computer.read(SETTINGS).ends_with(off));
    computer.repository.end_visit().unwrap();
    assert_eq!(computer.read(SETTINGS), today);
    assert_eq!(computer.uncommitted(), []);
}

/// Firefox had nothing taken away on the way there, so nothing comes back.
#[test]
fn on_the_way_back_from_a_version_from_before_nothing_is_added() {
    let computer = thinkpad();
    let today = computer.head();
    let before = computer.versions().pop().unwrap().id;
    computer.repository.visit(&before).unwrap();
    assert_eq!(computer.repository.compare(&today).unwrap().differences, []);
    assert_eq!(computer.repository.end_visit().unwrap().differences, []);
}

/// It doesn't know this file, so it took it along into the past.
#[test]
fn an_older_doma_that_began_the_visit_costs_no_bookmarks() {
    let computer = thinkpad();
    let before = computer.versions().pop().unwrap().id;
    computer.repository.visit(&before).unwrap();
    computer.remove(BOOKMARKS);
    let index = computer.git(&["write-tree"]);
    computer.git(&["read-tree", "refs/doma/visit/placed"]);
    computer.git(&["rm", "--quiet", "--cached", BOOKMARKS]);
    let placed = computer.git(&["write-tree"]);
    computer.git(&["read-tree", &index]);
    computer.git(&["update-ref", "refs/doma/visit/placed", &placed]);
    // Something else has changed in the meantime, so the folder isn't as it was put there.
    let answers = "hosts/thinkpad/permissions.toml";
    computer.write(answers, "app.blender.camera = \"yes\"\n");
    computer.repository.end_visit().unwrap();
    assert_eq!(computer.read(BOOKMARKS), MARKS);
    assert_eq!(computer.read(SETTINGS), FIREFOX);
    assert!(computer.has(answers));
    assert_eq!(computer.uncommitted().len(), 1);
}

/// A settings file of the owner's own can have any name. It was there before Doma wrote one that is called like that.
#[test]
fn a_file_that_another_one_imports_is_the_owners() {
    let computer = Computer::empty("thinkpad");
    let apps = |more: &str| format!("[software]\napps = [\"firefox\"{more}]\n");
    let imports = "schema = 1\nimports = [\"firefox.toml\"]\n";
    let profile = PROFILE.replace("schema = 1\n", imports);
    computer.write(
        "doma.toml",
        profile.replace("[software]\napps = [\n  \"firefox\",\n]\n", ""),
    );
    computer.write("assets/default.jpg", "a picture");
    computer.write("flake.lock", common::lock(1, 1));
    let missing = computer.repository.commit("", &[]).unwrap_err();
    assert!(missing.to_string().contains("firefox.toml"), "{missing}");
    computer.write("firefox.toml", apps(""));
    let first = computer.commit("Start");
    computer.write("firefox.toml", apps(", \"krita\""));
    assert_eq!(computer.said(), ["Krita installed"]);
    computer.commit("");
    let visit = computer.repository.visit(&first).unwrap();
    assert_eq!(visit.differences[0].text, "Krita removed");
    assert_eq!(computer.read("firefox.toml"), apps(""));
    let folder = computer.dir.path().join("system");
    computer.repository.lay_out(&first, &folder).unwrap();
    assert!(folder.join("firefox.toml").exists());
    computer.repository.end_visit().unwrap();
    assert_eq!(computer.read("firefox.toml"), apps(", \"krita\""));
}

#[test]
fn a_file_of_the_owners_own_merges_like_all_settings() {
    let (shared, desktop, thinkpad) = two_computers();
    let apps = |more: &str| format!("[software]\napps = [\"firefox\"{more}]\n");
    let imports = "schema = 1\nimports = [\"modules/firefox.toml\"]\n";
    let file = "modules/firefox.toml";
    desktop.edit("doma.toml", "schema = 1\n", imports);
    desktop.edit("doma.toml", "[software]\napps = [\n  \"firefox\",\n]\n", "");
    desktop.write(file, apps(""));
    desktop.commit("Modules");
    desktop.push(&shared);
    thinkpad.get(&shared);
    desktop.write(file, apps(", \"krita\""));
    desktop.commit("");
    desktop.push(&shared);
    thinkpad.write(file, apps(", \"blender\""));
    let got = thinkpad.get(&shared);
    assert_eq!(got.differences[0].text, "Krita installed");
    let both = "[software]\napps = [\n  \"firefox\",\n  \"blender\",\n  \"krita\",\n]\n";
    assert_eq!(thinkpad.read(file), both);
}

/// A newer Doma can write something into a line that this one doesn't know. It would be gone without a word.
#[test]
fn bookmarks_that_a_newer_doma_has_written_are_a_question() {
    let (shared, desktop, thinkpad) = two_computers();
    thinkpad.write(BOOKMARKS, MARKS);
    thinkpad.commit("");
    thinkpad.push(&shared);
    desktop.get(&shared);
    let there = MARKS.replace("menu = []", "menu = [{ later = \"a new kind of line\" }]");
    desktop.write(BOOKMARKS, &there);
    desktop.commit("");
    desktop.push(&shared);
    thinkpad.write(BOOKMARKS, MARKS.replace("Doma", "Doma OS"));
    let questions = thinkpad.questions(&shared);
    assert_eq!(questions.len(), 1);
    assert_eq!(questions[0].about, BOOKMARKS);
    thinkpad.answer(&[(&questions[0].id, "there")]);
    assert_eq!(thinkpad.read(BOOKMARKS), there);
}
