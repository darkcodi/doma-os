//! The computer stops before each step on the disk, one after the other. Afterwards the service starts again with what is there, and both sides end up
//! as if nothing had happened.

use super::*;
use crate::firefox::folder::Folder;
use crate::firefox::lock::take;
use doma_firefox::look::Import;
use std::cell::Cell;
use std::rc::Rc;

/// What somebody would notice.
#[derive(Debug, PartialEq)]
struct End {
    settings: Settings,
    bookmarks: Vec<String>,
    agreed: Settings,
    had: Option<Settings>,
    has: Vec<String>,
    import: Option<Vec<String>>,
}

fn end_of(computer: &Computer) -> End {
    let memory = computer.memory();
    let name = memory.firefox.clone().unwrap().folder;
    let files = Files(computer.place().join(&name));
    let seen = &memory.seen[&name];
    assert!(seen.step.is_none(), "a step is still there");
    assert_eq!(leftovers(&computer.root), Vec::<PathBuf>::new());
    let folders = fs::read_dir(computer.place()).unwrap().flatten();
    let folders = folders.filter(|one| one.path().is_dir());
    assert_eq!(folders.count(), 2, "a folder of nobody is left");
    let mut has: Vec<String> = files.text("prefs.js").lines().map(String::from).collect();
    has.retain(|line| !line.contains("browser.bookmarks.file"));
    has.sort();
    let others = ["containers.json", "xulstore.json", "permissions.sqlite"];
    let others = others.iter().filter(|name| files.has(name));
    has.extend(others.map(|name| name.to_string()));
    let of = |import: &Import| titles(&import.tree);
    End {
        settings: computer.says(),
        bookmarks: titles(&computer.says_bookmarks()),
        agreed: memory.agreed.clone(),
        had: seen.settings.clone(),
        has,
        import: seen.import.as_ref().map(of),
    }
}

/// Does `work` in copies of a computer, and stops each of them one step later. Returns how many steps there are.
fn stop_everywhere(
    computer: &Computer,
    work: &dyn Fn(&Computer),
    between: &dyn Fn(&Computer),
) -> usize {
    let whole = computer.copy("whole");
    work(&whole);
    whole.look();
    let expected = end_of(&whole);
    for steps in 0.. {
        let mut copy = computer.copy(&format!("stops-{steps}"));
        cuts::stop_after(Some(steps));
        work(&copy);
        let has_stopped = cuts::is_over();
        cuts::stop_after(None);
        if !has_stopped {
            return steps;
        }
        copy.restarts();
        between(&copy);
        // Once to go on, and once to find out that nothing is left.
        copy.look();
        copy.look();
        assert_eq!(end_of(&copy), expected, "after {steps} steps");
        copy.is_quiet();
        fs::remove_dir_all(&copy.root).unwrap();
    }
    unreachable!()
}

fn looks(computer: &Computer) {
    // It fails if the computer stops.
    let _ = computer.try_look(Why::Asked);
}

fn nothing(_: &Computer) {}

#[test]
fn a_click_survives_every_stop() {
    let computer = Computer::settled();
    computer.files().sets(PAGE, Some("3"));
    computer.files().makes_container(6, "Work");
    computer.files().has_bookmarks(&toolbar(&["doma"]), 5);
    let steps = stop_everywhere(&computer, &looks, &nothing);
    assert!(steps > 12, "{steps}");
}

#[test]
fn a_wish_gets_there_after_every_stop() {
    let computer = Computer::settled();
    wishes_much(&computer);
    let steps = stop_everywhere(&computer, &looks, &nothing);
    assert!(steps > 20, "{steps}");
}

/// Settings in several files, and bookmarks, all of them trusted.
fn wishes_much(computer: &Computer) {
    computer.wishes(page(), Some(Value::Number(3)));
    computer.wishes(Key::MenuBar, Some(Value::Flag(false)));
    let camera = Key::Site(
        "https://meet.example".into(),
        doma_firefox::Permission::Camera,
    );
    computer.wishes(camera, Some(Value::Site(doma_firefox::Rule::Allow)));
    computer.wishes_bookmarks(&toolbar(&["doma"]));
    let folder = Root::open(&computer.profile_folder()).unwrap();
    computer.firefox.trusts(&folder).unwrap();
}

/// Firefox was faster than the next service: it has read half of the files, and has written its own.
#[test]
fn a_firefox_that_starts_after_a_stop_loses_nothing() {
    let computer = Computer::settled();
    computer.wishes(page(), Some(Value::Number(3)));
    computer.wishes(Key::MenuBar, Some(Value::Flag(false)));
    let density = "user_pref(\"browser.uidensity\", 2);";
    let steps = stop_everywhere(&computer, &looks, &|computer| {
        let files = computer.files();
        files.starts();
        files.sets("browser.uidensity", Some("2"));
        files.quits();
        computer.look();
        assert!(files.has_line(density));
        // Back again, so that the end is the same.
        files.starts();
        files.sets("browser.uidensity", None);
        files.quits();
    });
    assert!(steps > 12, "{steps}");
}

/// Somebody opens Firefox, clicks and closes it, while Doma is writing. Only the lock can keep them away.
#[test]
fn a_click_at_any_moment_counts_and_so_does_the_wish() {
    let computer = Computer::settled();
    computer.wishes(page(), Some(Value::Number(3)));
    computer.wishes(Key::MenuBar, Some(Value::Flag(false)));
    let density = Key::preference("browser.uidensity");
    let mut came_too_late = 0;
    for steps in 0.. {
        let copy = computer.copy(&format!("clicks-{steps}"));
        let files = copy.files();
        let has_clicked = Rc::new(Cell::new(false));
        let clicked = Rc::clone(&has_clicked);
        cuts::meanwhile(steps, move || {
            let lock = take(&Folder::home(&files.0).unwrap()).unwrap();
            if lock.is_some() {
                files.starts();
                files.sets("browser.uidensity", Some("2"));
                files.quits();
                clicked.set(true);
            }
        });
        copy.look();
        if cuts::never_came() {
            break;
        }
        came_too_late += usize::from(!has_clicked.get());
        copy.look();
        let files = copy.files();
        assert!(files.has_line("browser.startup.page\", 3"), "{steps}");
        let is_there = files.has_line("browser.uidensity\", 2");
        assert_eq!(is_there, has_clicked.get(), "after {steps} steps");
        assert_eq!(copy.says().contains_key(&density), has_clicked.get());
        copy.is_even();
        copy.is_quiet();
    }
    assert!(came_too_late > 2, "{came_too_late}");
}

/// After **Restart**, the next Firefox is there within the blink of an eye.
#[test]
fn only_the_look_at_an_end_begins_with_the_lock() {
    let computer = Computer::settled();
    for why in [Why::Asked, Why::End] {
        computer.files().sets(PAGE, Some("3"));
        let files = computer.files();
        let is_free = Rc::new(Cell::new(None));
        let found = Rc::clone(&is_free);
        cuts::meanwhile(0, move || {
            let lock = take(&Folder::home(&files.0).unwrap()).unwrap();
            found.set(Some(lock.is_some()));
        });
        computer.try_look(why).unwrap();
        assert_eq!(is_free.get(), Some(why == Why::Asked), "{why:?}");
        computer.files().sets(PAGE, None);
        computer.look();
    }
}

/// Each try of a Firefox that waits for the lock looks like another start.
#[test]
fn a_firefox_that_waits_finds_everything() {
    let computer = Computer::settled();
    computer.wishes(page(), Some(Value::Number(3)));
    computer.wishes(Key::MenuBar, Some(Value::Flag(false)));
    for steps in 0.. {
        let copy = computer.copy(&format!("waits-{steps}"));
        // So that it knows which Firefox has ended.
        copy.try_look(Why::Asked).unwrap();
        let density = Key::preference("browser.uidensity");
        copy.wishes(density, Some(Value::Number(2)));
        copy.wishes(Key::MenuBar, None);
        let lock = copy.files().path(".parentlock");
        cuts::meanwhile(steps, move || drop(fs::File::create(lock).unwrap()));
        let looked = copy.try_look(Why::End).unwrap();
        if cuts::never_came() {
            break;
        }
        assert_eq!(looked.says, [], "after {steps} steps");
        assert!(copy.files().has_line("browser.uidensity\", 2"));
        copy.is_even();
    }
}

#[test]
fn a_new_firefox_is_there_whole_or_not_at_all() {
    let computer = Computer::new();
    computer.wishes(page(), Some(Value::Number(3)));
    computer.wishes_bookmarks(&toolbar(&["doma"]));
    let folder = Root::open(&computer.profile_folder()).unwrap();
    computer.firefox.trusts(&folder).unwrap();
    let steps = stop_everywhere(&computer, &looks, &|computer| {
        // Firefox doesn't start if the list names a folder that isn't there.
        let list = fs::read_to_string(computer.place().join("profiles.ini"));
        if let Ok(list) = list {
            let path = list.lines().find_map(|line| line.strip_prefix("Path="));
            let own = Files(computer.place().join(path.unwrap()));
            assert!(own.has_line("browser.startup.page") && own.has("doma-bookmarks.html"));
        }
    });
    assert!(steps > 12, "{steps}");
}

/// Somebody opens Firefox for the first time while Doma prepares its profile.
#[test]
fn a_list_of_firefox_itself_is_never_replaced() {
    let computer = Computer::new();
    computer.wishes(page(), Some(Value::Number(3)));
    let mut is_after_the_note = false;
    for steps in 0.. {
        let mut copy = computer.copy(&format!("stops-{steps}"));
        cuts::stop_after(Some(steps));
        looks(&copy);
        let has_stopped = cuts::is_over();
        cuts::stop_after(None);
        if !has_stopped {
            break;
        }
        copy.restarts();
        if copy.place().join("profiles.ini").exists() {
            continue;
        }
        let folders = || {
            let all = fs::read_dir(copy.place()).into_iter().flatten().flatten();
            let is_one = |name: &str| name.ends_with(".default");
            all.filter(|one| is_one(one.file_name().to_str().unwrap()))
                .count()
        };
        is_after_the_note |= folders() == 1;
        fs::create_dir_all(copy.place()).unwrap();
        let files = Files::make(&copy.place());
        let list = fs::read(copy.place().join("profiles.ini")).unwrap();
        copy.look();
        assert_eq!(fs::read(copy.place().join("profiles.ini")).unwrap(), list);
        assert_eq!(folders(), 1, "only that of Firefox, after {steps} steps");
        assert!(files.has_line("browser.startup.page\", 3"));
        assert_eq!(copy.memory().seen.len(), 1);
        copy.is_even();
    }
    assert!(is_after_the_note);
}
