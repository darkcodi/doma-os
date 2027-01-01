//! Looks from beginning to end, with files on both sides.

use super::made_up::{self, Process};
use super::*;
use doma_firefox::look::Refused;
use doma_firefox::words::Sentence;
use doma_firefox::{Extension, Part, Permission, Rule};

const OPENS: &str = "user_pref(\"browser.startup.page\", 3);";

fn camera() -> (Key, Value) {
    let site = Key::Site("https://meet.example".into(), Permission::Camera);
    (site, Value::Site(Rule::Allow))
}

#[test]
fn the_first_look_writes_down_what_somebody_has_chosen_so_far() {
    let mut computer = Computer::with_firefox();
    computer.files().sets(PAGE, Some("3"));
    computer.files().has_bookmarks(&toolbar(&["doma"]), 5);
    let looked = computer.look();
    let both = Which {
        settings: true,
        bookmarks: true,
    };
    assert_eq!(looked.changed, both);
    assert_eq!(
        looked.commits_itself,
        Which::default(),
        "nobody has seen it"
    );
    assert_eq!(looked.question, None);
    assert_eq!(computer.says(), [(page(), Value::Number(3))].into());
    assert_eq!(titles(&computer.says_bookmarks()), ["doma"]);
    computer.is_even();
    computer.is_quiet();
    computer.restarts();
    computer.is_quiet();
}

#[test]
fn a_firefox_that_nobody_has_touched_makes_no_file() {
    let computer = Computer::with_firefox();
    let looked = computer.look();
    assert_eq!((looked.changed, looked.says), (Which::default(), vec![]));
    assert!(!computer.profile_folder().join(SETTINGS).exists());
    assert_eq!(computer.memory().firefox.unwrap().folder, made_up::NAME);
    computer.is_quiet();
}

#[test]
fn a_click_goes_into_the_file_and_into_a_version() {
    let mut computer = Computer::with_firefox();
    computer.files().sets(PAGE, Some("3"));
    computer.look();
    computer.commits();
    computer.files().makes_container(6, "Work");
    let looked = computer.look();
    assert!(looked.changed.settings && looked.commits_itself.settings);
    assert!(computer.text(SETTINGS).contains("[container.6]"));
    computer.files().sets(PAGE, None);
    assert!(computer.look().commits_itself.settings);
    assert!(!computer.says().contains_key(&page()));
    computer.is_even();
}

#[test]
fn a_wish_gets_into_a_firefox_that_is_closed() {
    let computer = Computer::settled();
    let before = computer.files().text("prefs.js");
    computer.wishes(page(), Some(Value::Number(3)));
    computer.wishes(Key::MenuBar, Some(Value::Flag(false)));
    let looked = computer.look();
    assert_eq!(looked.changed, Which::default());
    assert_eq!((looked.question, looked.says), (None, vec![]));
    let after = computer.files().text("prefs.js");
    assert!(after.contains(OPENS));
    let is_there = |line: &str| after.lines().any(|one| one == line);
    assert!(before.lines().all(is_there), "all other lines stay");
    computer.is_even();
    computer.is_quiet();
    // Once this Firefox was open and has kept it, a click counts again.
    computer.files().starts();
    computer.files().sets("browser.made.up", Some("1"));
    computer.files().quits();
    assert_eq!(computer.look().changed, Which::default());
    computer.files().starts();
    computer.files().sets(PAGE, None);
    computer.files().quits();
    assert!(computer.look().changed.settings);
    assert!(!computer.says().contains_key(&page()));
    computer.is_even();
}

#[test]
fn while_firefox_is_open_a_wish_waits_and_a_click_does_not() {
    let computer = Computer::settled();
    let files = computer.files();
    let process = Process::start(&files);
    computer.wishes(page(), Some(Value::Number(3)));
    files.makes_container(6, "Work");
    let looked = computer.look();
    assert!(looked.says.contains(&Sentence::Waits));
    assert!(!files.has_line(OPENS));
    assert!(looked.changed.settings, "the click");
    assert!(computer.says().contains_key(&page()), "the wish");
    // Without the bookmarks, because each page is in the same file.
    let looked = computer.try_look(Why::News).unwrap();
    assert!(looked.says.contains(&Sentence::Waits));
    files.quits();
    process.ends();
    let looked = computer.try_look(Why::End).unwrap();
    assert_eq!(looked.says, []);
    assert!(files.has_line(OPENS));
    computer.is_even();
}

#[test]
fn what_opens_something_waits_for_an_answer() {
    let mut computer = Computer::settled();
    let (key, value) = camera();
    computer.wishes(key.clone(), Some(value));
    let looked = computer.look();
    let question = looked.question.unwrap();
    let lines = question.lines(&looked.memory, &|_| None);
    assert_eq!(lines.len(), 1);
    assert!(lines[0].contains("meet.example"), "{lines:?}");
    assert!(!computer.files().has("permissions.sqlite"));

    // Nobody has answered. It isn't asked again before the next sign-in, whatever else happens.
    computer.answers(&question, Answer::Nobody);
    computer.restarts();
    assert_eq!(computer.look().question, None);
    computer.sign_in += 1;
    assert_eq!(computer.look().question.as_ref(), Some(&question));
    assert!(computer.says().contains_key(&key));

    let looked = computer.answers(&question, Answer::Yes);
    assert_eq!(looked.question, None);
    assert!(computer.files().has("permissions.sqlite"));
    computer.is_even();
    computer.is_quiet();
}

#[test]
fn a_no_takes_only_that_line_out() {
    let computer = Computer::settled();
    computer.wishes(page(), Some(Value::Number(3)));
    let (key, value) = camera();
    computer.wishes(key.clone(), Some(value.clone()));
    let question = computer.look().question.unwrap();
    let looked = computer.answers(&question, Answer::No);
    assert!(looked.changed.settings && !looked.commits_itself.settings);
    assert_eq!(computer.says(), [(page(), Value::Number(3))].into());
    computer.is_even();
    let refused = computer.memory().refused.unwrap();
    let expected = Refused {
        sign_in: "1".into(),
        settings: [(key.clone(), Some(value.clone()))].into(),
        ..Refused::default()
    };
    assert_eq!(refused, expected);
    // A program that writes it again gets no second question.
    computer.wishes(key, Some(value));
    assert_eq!(computer.look().question, None);
}

#[test]
fn what_somebody_trusted_has_put_there_needs_no_question() {
    let computer = Computer::settled();
    let (key, value) = camera();
    computer.wishes(key, Some(value));
    computer.trusts();
    assert_eq!(computer.look().question, None);
    assert!(computer.files().has("permissions.sqlite"));
    computer.is_even();
}

#[test]
fn a_file_with_a_mistake_stays_as_it_is_and_nothing_moves() {
    let computer = Computer::settled();
    computer.wishes(page(), Some(Value::Number(3)));
    computer.look();
    let broken = ["[firefox-settings\n", "\u{feff}[[[", "x = 1\nx = 2\n"];
    for (number, broken) in (6..).zip(broken) {
        computer.writes(SETTINGS, broken);
        computer.files().makes_container(number, "Work");
        let looked = computer.look();
        let says = looked.says.first().unwrap().to_string();
        assert!(says.starts_with("firefox.toml doesn't count"), "{says}");
        assert_eq!(computer.text(SETTINGS), broken);
        assert!(computer.files().has_line(OPENS));
    }
    // Neither is one that isn't text, or that is a link.
    let file = computer.profile_folder().join(SETTINGS);
    fs::write(&file, b"\xff\xfe").unwrap();
    assert_eq!(computer.look().says.len(), 1);
    fs::remove_file(&file).unwrap();
    std::os::unix::fs::symlink("/etc/hostname", &file).unwrap();
    assert_eq!(computer.look().says.len(), 1);
    assert!(file.is_symlink());
    fs::remove_file(&file).unwrap();
    fs::write(&file, "#".repeat((1 << 20) + 1)).unwrap();
    let says = computer.look().says;
    assert_eq!(
        says,
        [Sentence::Broken(SETTINGS, doma_firefox::Broken::TooLong)]
    );
    // A file that says nothing takes nothing away.
    fs::remove_file(&file).unwrap();
    computer.look();
    assert!(computer.says().contains_key(&page()));
    assert!(computer.files().has_line(OPENS));
}

#[test]
fn a_damaged_file_of_firefox_is_unknown_and_never_empty() {
    let mut computer = Computer::with_firefox();
    computer.files().makes_container(6, "Work");
    computer.files().sets(PAGE, Some("3"));
    computer.look();
    computer.commits();
    let whole = computer.files().text("containers.json");
    let known = computer.says();
    let huge = vec![b' '; 9 << 20];
    for damaged in [&b""[..], b"{\"version\":99}", b"[[", &huge] {
        computer.files().put("containers.json", damaged);
        let looked = computer.look();
        assert_eq!(looked.changed, Which::default());
        assert!(!looked.says.is_empty());
        assert_eq!(computer.says(), known);
        let there = fs::read(computer.files().path("containers.json")).unwrap();
        assert_eq!(there, damaged);
    }
    computer.files().put("containers.json", whole.as_bytes());
    assert_eq!(computer.look().says, []);
    // Without these lines, nobody knows anything.
    computer.files().put("prefs.js", b"user_pref(\"a\", ");
    let looked = computer.look();
    assert_eq!(looked.changed, Which::default());
    assert!(
        looked
            .says
            .contains(&Sentence::Unreadable(Part::Preferences))
    );
    assert_eq!(computer.says(), known);
    assert_eq!(computer.seen().settings.as_ref(), Some(&known));
}

#[test]
fn a_firefox_with_a_link_in_it_is_left_alone() {
    let computer = Computer::settled();
    computer.files().sets(PAGE, Some("3"));
    computer.look();
    let list = computer.files().path("user.js");
    std::os::unix::fs::symlink("/nix/store/made-up/user.js", &list).unwrap();
    computer.files().sets(PAGE, None);
    let before = computer.files().text("prefs.js");
    computer.wishes(Key::MenuBar, Some(Value::Flag(false)));
    let looked = computer.look();
    assert_eq!((looked.changed, looked.says), (Which::default(), vec![]));
    assert_eq!(computer.files().text("prefs.js"), before);
    assert!(computer.says().contains_key(&page()));
}

#[test]
fn a_newer_firefox_is_left_alone_and_somebody_hears_of_it() {
    let computer = Computer::settled();
    let newer = b"[Compatibility]\nLastVersion=163.0_1/1\n";
    computer.files().put("compatibility.ini", newer);
    computer.wishes(page(), Some(Value::Number(3)));
    let looked = computer.look();
    assert_eq!(looked.says, [Sentence::NewerFirefox]);
    assert!(!computer.files().has_line(OPENS));
    let own = b"[Compatibility]\nLastVersion=162.1_1/1\n";
    computer.files().put("compatibility.ini", own);
    assert_eq!(computer.look().says, []);
    assert!(computer.files().has_line(OPENS));
}

#[test]
fn if_nothing_can_be_written_nothing_has_happened() {
    use std::os::unix::fs::PermissionsExt;
    let computer = Computer::settled();
    computer.wishes(page(), Some(Value::Number(3)));
    let folder = computer.files().0;
    let before = computer.files().text("prefs.js");
    let may_write = |mode| fs::set_permissions(&folder, fs::Permissions::from_mode(mode)).unwrap();
    may_write(0o500);
    if fs::write(folder.join("x"), "").is_ok() {
        // Root may write everywhere.
        return may_write(0o700);
    }
    assert!(computer.try_look(Why::Asked).is_err());
    may_write(0o700);
    assert_eq!(computer.files().text("prefs.js"), before);
    assert!(computer.seen().step.is_none());
    computer.look();
    assert!(computer.files().has_line(OPENS));
    computer.is_even();
}

#[test]
fn both_switches_are_in_the_file() {
    let computer = Computer::with_firefox();
    computer.writes(SETTINGS, "[firefox]\nsettings = false\n");
    computer.files().sets(PAGE, Some("3"));
    computer.files().has_bookmarks(&toolbar(&["doma"]), 5);
    let looked = computer.look();
    assert!(!looked.changed.settings && looked.changed.bookmarks);
    assert_eq!(computer.text(SETTINGS), "[firefox]\nsettings = false\n");
    // Only somebody whom Doma trusts turns that on without a question.
    computer.writes(SETTINGS, "[firefox]\nbookmarks = false\n");
    let question = computer.look().question.unwrap();
    assert!(question.turns_on.settings && !question.turns_on.bookmarks);
    assert!(computer.says().is_empty());
    let looked = computer.answers(&question, Answer::Yes);
    assert!(looked.changed.settings);
    let text = computer.text(SETTINGS);
    assert!(text.contains("bookmarks = false") && text.contains(PAGE));
    // A file with a mistake turns nothing on, and a click in a window of Doma needs no question.
    computer.writes(SETTINGS, "[firefox]\nsettings = false\n");
    computer.look();
    computer.writes(SETTINGS, "[firefox\n");
    assert_eq!(computer.look().question, None);
    let on = Question {
        turns_on: Which {
            settings: true,
            bookmarks: true,
        },
        ..Question::default()
    };
    computer.writes(SETTINGS, "");
    let looked = computer.answers(&on, Answer::Yes);
    assert!(looked.question.is_none() && looked.changed.settings);
}

#[test]
fn an_older_memory_takes_nothing_out_of_firefox() {
    let mut computer = Computer::settled();
    let memory = computer.home().join(PLACE).join(FILE);
    let old = fs::read(&memory).unwrap();
    computer.files().makes_container(6, "Work");
    computer.files().sets(PAGE, Some("3"));
    computer.look();
    computer.commits();
    assert_eq!(computer.number(), computer.memory().number.to_string());
    let number: u64 = computer.number().parse().unwrap();
    // Somebody has restored a backup of the whole folder, but not of Doma's own.
    fs::write(&memory, old).unwrap();
    computer.restarts();
    let known = computer.says();
    computer.look();
    assert_eq!(computer.says(), known);
    assert!(computer.files().has_line(OPENS));
    assert!(computer.files().text("containers.json").contains("Work"));
    assert!(computer.memory().number > number);
    computer.is_even();
    computer.is_quiet();
}

#[test]
fn a_memory_of_a_newer_doma_is_not_touched() {
    let computer = Computer::settled();
    let memory = computer.home().join(PLACE).join(FILE);
    let newer = b"{\"version\":2,\"agreed\":[\"in another form\"]}";
    fs::write(&memory, newer).unwrap();
    computer.files().sets(PAGE, Some("3"));
    assert_eq!(computer.look(), Looked::default());
    assert_eq!(fs::read(&memory).unwrap(), newer);
    assert!(computer.says().is_empty());
    // A damaged one is none, and everything begins with a first look.
    fs::write(&memory, "{").unwrap();
    assert!(computer.look().changed.settings);
    computer.is_even();
}

#[test]
fn an_extension_comes_from_elsewhere_first() {
    let mut computer = Computer::settled();
    let id = "uBlock0@raymondhill.net";
    let key = Key::Extension(id.into());
    let wanted = Value::Extension(Extension {
        name: "uBlock Origin".into(),
        ..Extension::default()
    });
    computer.wishes(key.clone(), Some(wanted));
    computer.wishes(page(), Some(Value::Number(3)));
    let question = computer.look().question.unwrap();
    assert_eq!(question.extensions, [id.into()].into());
    let looked = computer.answers(&question, Answer::Yes);
    assert_eq!(looked.get, [id.into()].into());
    assert!(computer.files().has_line(OPENS), "the others don't wait");
    let file = format!("extensions/{id}.xpi");
    assert!(!computer.files().has(&file));
    assert!(!computer.files().text("extensions.json").contains(id));

    computer.firefox.keep_extension(id, b"signed").unwrap();
    computer.fetched.here.insert(id.into(), false);
    let looked = computer.look();
    assert!(looked.get.is_empty());
    let there = fs::read(computer.files().path(&file)).unwrap();
    assert_eq!(there, b"signed");
    assert!(computer.files().text("extensions.json").contains(id));
    assert!(computer.seen().arriving.contains_key(id));
    let kept = computer.home().join(PLACE).join("extensions");
    assert_eq!(fs::read_dir(kept).unwrap().count(), 0);
    computer.is_quiet();

    computer.files().starts();
    computer.files().takes_extensions();
    computer.files().quits();
    computer.look();
    assert!(computer.seen().arriving.is_empty());
    assert!(computer.says().contains_key(&key));
    computer.is_even();
    // Gone from the profile, it is off here, and its file stays.
    let wish = write(&computer.text(SETTINGS), &[(key.clone(), None)].into()).unwrap();
    computer.writes(SETTINGS, &wish);
    computer.trusts();
    computer.look();
    assert!(computer.files().has(&file));
    assert!(computer.seen().parked.contains(id));
}

/// Firefox would take its file for one that another program has put there.
#[test]
fn an_extension_that_is_not_wanted_any_more_goes_before_it_arrives() {
    let mut computer = Computer::settled();
    let id = "uBlock0@raymondhill.net";
    let key = Key::Extension(id.into());
    let wanted = Value::Extension(Extension {
        name: "uBlock Origin".into(),
        ..Extension::default()
    });
    computer.wishes(page(), Some(Value::Number(3)));
    computer.wishes(key.clone(), Some(wanted));
    computer.trusts();
    computer.firefox.keep_extension(id, b"signed").unwrap();
    computer.fetched.here.insert(id.into(), false);
    computer.look();
    let file = format!("extensions/{id}.xpi");
    assert!(computer.files().has(&file));
    computer.wishes(key, None);
    computer.trusts();
    computer.look();
    assert!(!computer.files().has(&file));
    assert!(!computer.files().text("extensions.json").contains(id));
    computer.is_even();
    computer.is_quiet();
}

#[test]
fn an_extension_that_nobody_has_is_tried_once_for_each_start() {
    let mut computer = Computer::settled();
    let id = "gone@nowhere.example";
    let wanted = Value::Extension(Extension {
        name: "Gone".into(),
        ..Extension::default()
    });
    computer.wishes(Key::Extension(id.into()), Some(wanted));
    let question = computer.look().question.unwrap();
    computer.answers(&question, Answer::Yes);
    computer.fetched.nowhere.insert(id.into());
    computer.look();
    let looked = computer.look();
    assert_eq!(looked.says, [Sentence::NoExtension("Gone".into())]);
    assert!(looked.get.is_empty());
    computer.is_quiet();
    computer.fetched = Fetched::default();
    computer.files().starts();
    computer.files().quits();
    assert_eq!(computer.look().get, [id.into()].into());
}

/// The last piece of an import tells whether all of it has come, and somebody can delete just that one.
#[test]
fn an_import_is_over_while_firefox_is_still_open() {
    let mut computer = Computer::with_firefox();
    computer.files().has_bookmarks(&toolbar(&["one", "two"]), 5);
    computer.look();
    computer.commits();
    computer.wishes_bookmarks(&toolbar(&["one", "three", "two"]));
    computer.trusts();
    computer.look();
    let mut tree = computer.seen().import.unwrap().tree;
    let files = computer.files();
    let process = Process::start(&files);
    files.has_bookmarks(&tree, 7);
    computer.try_look(Why::News).unwrap();
    assert!(
        computer.seen().import.is_some(),
        "it still says that it goes on"
    );
    files.sets("browser.places.importBookmarksHTML", Some("false"));
    computer.try_look(Why::News).unwrap();
    assert!(computer.seen().import.is_none());
    let (root, last) = doma_firefox::look::last_piece(&tree).unwrap();
    tree.root_mut(root).remove(last);
    files.has_bookmarks(&tree, 7);
    files.quits();
    process.ends();
    computer.look();
    assert_eq!(computer.says_bookmarks().marks().len(), 2);
    assert!(
        !computer
            .files()
            .has_line("\"browser.places.importBookmarksHTML\", true")
    );
}

#[test]
fn a_file_of_firefox_that_is_gone_takes_nothing_with_it() {
    let computer = Computer::with_firefox();
    computer.files().makes_container(6, "Work");
    computer.look();
    let text = computer.text(SETTINGS);
    assert!(text.contains("Work"));
    fs::remove_file(computer.files().path("containers.json")).unwrap();
    assert_eq!(computer.look().changed, Which::default());
    computer.is_quiet();
    assert_eq!(computer.text(SETTINGS), text);
}

#[test]
fn bookmarks_get_into_firefox_by_its_own_import() {
    let mut computer = Computer::with_firefox();
    computer.files().has_bookmarks(&toolbar(&["one", "two"]), 5);
    computer.look();
    computer.commits();
    let wanted = toolbar(&["one", "three", "two"]);
    computer.wishes_bookmarks(&wanted);
    let question = computer.look().question.unwrap();
    assert!(question.bookmarks.is_some());
    assert!(!computer.files().has("doma-bookmarks.html"));
    computer.answers(&question, Answer::Yes);
    let html = computer.files().text("doma-bookmarks.html");
    assert!(html.contains("https://three.example/"));
    let waits = "user_pref(\"browser.places.importBookmarksHTML\", true);";
    assert!(computer.files().has_line(waits));
    let place = format!(
        "{}/doma-bookmarks.html",
        computer.files().0.to_str().unwrap()
    );
    assert!(computer.files().has_line(&place));
    computer.is_quiet();
    // All of them from before are kept.
    let kept = computer.home().join(PLACE).join("bookmarks");
    let kept: Vec<_> = fs::read_dir(kept).unwrap().flatten().collect();
    assert_eq!(kept.len(), 1);
    let kept: Tree = serde_json::from_slice(&fs::read(kept[0].path()).unwrap()).unwrap();
    assert_eq!(titles(&kept), ["one", "two"]);

    // Somebody closes Firefox in the middle, and it says that all is done. Nothing that is missing was deleted by a person.
    let done = Some("false");
    let line = "browser.places.importBookmarksHTML";
    computer.files().starts();
    computer.files().has_bookmarks(&toolbar(&["one"]), 6);
    computer.files().sets(line, done);
    computer.files().quits();
    let looked = computer.look();
    assert_eq!(looked.changed, Which::default());
    assert_eq!(titles(&computer.says_bookmarks()), ["one", "three", "two"]);
    assert!(computer.files().has("doma-bookmarks.html"));
    assert_eq!(computer.seen().import.unwrap().rounds, 2);
    // Looking again before it has started changes nothing, and neither does another service.
    computer.look();
    computer.restarts();
    computer.is_quiet();
    assert_eq!(titles(&computer.says_bookmarks()), ["one", "three", "two"]);

    // The next time it gets to the end.
    let import = computer.seen().import.unwrap().tree;
    computer.files().starts();
    computer.files().has_bookmarks(&import, 7);
    computer.files().sets(line, done);
    computer.files().quits();
    let looked = computer.look();
    assert_eq!((looked.changed, looked.says), (Which::default(), vec![]));
    assert!(computer.seen().import.is_none());
    assert!(!computer.files().has("doma-bookmarks.html"));
    computer.is_quiet();
    // And from then on, a click is a click.
    computer.files().has_bookmarks(&toolbar(&["three"]), 7);
    assert!(computer.look().changed.bookmarks);
    assert_eq!(titles(&computer.says_bookmarks()), ["three"]);
}

#[test]
fn only_so_many_old_bookmarks_are_kept() {
    let computer = Computer::settled();
    let home = super::super::folder::Folder::home(&computer.home()).unwrap();
    let places = &computer.firefox.places;
    let (keeper, _) = super::super::memory::Keeper::open(&home, places)
        .unwrap()
        .unwrap();
    for at in 0..20 {
        keeper.keep_tree(&toolbar(&["x"]), now() + at).unwrap();
    }
    let kept = fs::read_dir(computer.home().join(PLACE).join("bookmarks"));
    assert_eq!(kept.unwrap().count(), 15);
}

#[test]
fn a_visit_brings_an_earlier_version_and_a_return_brings_today_back() {
    let mut computer = Computer::settled();
    computer.wishes(page(), Some(Value::Number(3)));
    computer.look();
    computer.commits();
    let today = computer.text(SETTINGS);
    let earlier = "[firefox-window]\nmenu-bar = false\n";
    computer.writes(SETTINGS, earlier);
    computer.is_visit = true;
    computer.trusts();
    computer.look();
    assert!(!computer.files().has_line(OPENS));
    // A click waits, and nothing is written into the profile.
    computer.files().makes_container(6, "Work");
    let looked = computer.look();
    assert_eq!(looked.changed, Which::default());
    assert_eq!(computer.text(SETTINGS), earlier);
    computer.writes(SETTINGS, &today);
    computer.is_visit = false;
    let looked = computer.look();
    assert!(looked.changed.settings, "the click");
    assert!(computer.files().has_line(OPENS));
    assert!(computer.text(SETTINGS).contains("[container.6]"));
    computer.is_even();
}

#[test]
fn a_new_firefox_begins_with_everything() {
    let mut computer = Computer::new();
    let has_one = |computer: &Computer| computer.place().join("profiles.ini").exists();
    computer.look();
    assert!(!has_one(&computer), "nobody has chosen anything");
    computer.writes(
        SETTINGS,
        "[firefox-settings]\n\"browser.startup.page\" = 3\n[firefox-window]\nzoom = 125\n\
         [container.6]\nname = \"Work\"\ncolor = \"purple\"\nicon = \"briefcase\"\n",
    );
    computer.writes(
        BOOKMARKS,
        "[folders]\ntoolbar = [{ name = \"doma\", url = \"https://doma.example/\" }, { folder = \"More\" }]\n\
         \"toolbar/More\" = [{ name = \"Rust\", url = \"https://www.rust-lang.org/\", tags = [\"dev\"], keyword = \"r\" }]\n",
    );
    computer.trusts();
    computer.is_visit = true;
    computer.look();
    assert!(
        !has_one(&computer),
        "it would begin with an earlier version"
    );
    computer.is_visit = false;
    let looked = computer.look();
    assert_eq!((looked.changed, looked.question), (Which::default(), None));
    let list = fs::read_to_string(computer.place().join("profiles.ini")).unwrap();
    let name = computer.memory().firefox.unwrap().folder;
    assert!(list.contains(&format!("Path={name}\n")), "{list}");
    assert!(name.len() == 16 && name.ends_with(".default"), "{name}");
    let own = Files(computer.place().join(&name));
    assert!(own.has_line(OPENS) && own.has("doma-bookmarks.html"));
    let mode = |path: &Path| {
        use std::os::unix::fs::PermissionsExt;
        path.metadata().unwrap().permissions().mode() & 0o777
    };
    assert_eq!((mode(&own.0), mode(&own.path("prefs.js"))), (0o700, 0o600));
    let memory = computer.memory();
    assert_eq!(memory.seen.len(), 1);
    assert!(memory.seen[&name].step.is_none());
    assert!(!own.has(".parentlock"), "it was all written at once");
    computer.look();
    computer.is_quiet();
    // A wish from before its first start gets in as well.
    computer.wishes(Key::MenuBar, Some(Value::Flag(false)));
    computer.look();
    assert!(own.has("xulstore.json"));
    computer.is_quiet();
}
