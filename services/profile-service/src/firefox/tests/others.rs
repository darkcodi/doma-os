//! Which Firefox takes part, and which are left alone.

use super::*;
use crate::firefox::folder::Folder;
use crate::firefox::who::{Found, installed, of_the_owner};

fn found(computer: &Computer) -> Found {
    computer.firefox.found().unwrap()
}

fn chosen(computer: &Computer) -> Option<String> {
    match found(computer) {
        Found::Here(target) => Some(target.chosen.folder.clone()),
        _ => None,
    }
}

#[test]
fn no_test_and_no_command_gets_near_a_real_firefox() {
    let places = Places::here().unwrap();
    assert!(places.firefox.is_none());
    assert!(Firefox::of(&places).is_none());
    // This test program isn't the service that the session has started, whatever its places are.
    assert!(of_the_owner(&places).is_none());
}

#[test]
fn the_one_in_the_start_menu_takes_part() {
    let computer = Computer::new();
    let places = &computer.firefox.places;
    // A part of the system has no room.
    let own = installed(places).unwrap();
    assert_eq!((own.home.as_str(), own.version.as_str()), ("", "162.0.2"));
    fs::remove_dir_all(computer.root.join("system/sw")).unwrap();
    assert_eq!(installed(places), None);
    assert!(matches!(found(&computer), Found::Nobody));

    // One from the set of apps has one.
    let set = computer.root.join("system/set");
    computer.installs("set");
    fs::create_dir_all(set.join("doma")).unwrap();
    fs::write(set.join("doma/apps.json"), "{\"apps\":[\"firefox\"]}").unwrap();
    fs::create_dir_all(computer.root.join("apps")).unwrap();
    std::os::unix::fs::symlink(&set, computer.root.join("apps/profile")).unwrap();
    let room = ".local/share/doma/rooms/firefox/home";
    assert_eq!(installed(places).unwrap().home, room);
    let answers = computer.home().join(".local/state/doma/permissions");
    fs::create_dir_all(&answers).unwrap();
    let answer = |everything| {
        let mut app = doma_permissions::App::new("firefox");
        app.everything = everything;
        let file = answers.join(doma_permissions::files::file_name("firefox"));
        fs::write(file, serde_json::to_vec(&app).unwrap()).unwrap();
    };
    answer(false);
    assert_eq!(installed(places).unwrap().home, room);
    // All Yes answers leave the private profile in place. Only a local legacy record selects the owner's home.
    let mut listed = doma_permissions::App::new("firefox");
    listed
        .apply(&[doma_permissions::Change::AllowListed])
        .unwrap();
    fs::write(
        answers.join("firefox.json"),
        serde_json::to_vec(&listed).unwrap(),
    )
    .unwrap();
    assert_eq!(installed(places).unwrap().home, room);
    answer(true);
    assert_eq!(installed(places).unwrap().home, "");
    // Nobody can say where one keeps its things whose answers can't be read.
    let file = answers.join(doma_permissions::files::file_name("firefox"));
    fs::write(file, "{").unwrap();
    assert_eq!(installed(places), None);
    answer(false);

    // Its files are in the room, and it sees them where the owner would.
    let place = computer.home().join(room).join(".config/mozilla/firefox");
    fs::create_dir_all(&place).unwrap();
    let files = Files::make(&place);
    computer.wishes_bookmarks(&toolbar(&["doma"]));
    computer.trusts();
    computer.look();
    let seen = computer.files().path("doma-bookmarks.html");
    assert!(files.has_line(seen.to_str().unwrap()));
    assert!(files.has("doma-bookmarks.html") && !computer.files().0.exists());
}

#[test]
fn a_room_without_a_firefox_gets_one() {
    let computer = Computer::new();
    fs::remove_dir_all(computer.root.join("system/sw")).unwrap();
    let set = computer.root.join("system/set");
    computer.installs("set");
    fs::create_dir_all(set.join("doma")).unwrap();
    fs::write(set.join("doma/apps.json"), "{\"apps\":[\"firefox\"]}").unwrap();
    fs::create_dir_all(computer.root.join("apps")).unwrap();
    std::os::unix::fs::symlink(&set, computer.root.join("apps/profile")).unwrap();
    let rooms = computer.home().join(".local/share/doma/rooms");
    computer.look();
    assert!(!rooms.exists(), "nothing is made without a wish");
    computer.wishes(page(), Some(Value::Number(3)));
    computer.look();
    let place = rooms.join("firefox/home/.config/mozilla/firefox");
    assert!(place.join("profiles.ini").exists());
}

#[test]
fn an_old_place_counts_if_it_is_there() {
    let computer = Computer::with_firefox();
    let old = computer.home().join(".mozilla/firefox");
    assert_eq!(chosen(&computer).as_deref(), Some(made_up::NAME));
    fs::create_dir_all(&old).unwrap();
    // It would begin anew in there, and nobody knows which of them somebody wants.
    assert!(matches!(found(&computer), Found::Alone(_)));
    Files::make(&old);
    let Found::Here(target) = found(&computer) else {
        panic!("it isn't there");
    };
    let there = Folder::home(&old.join(made_up::NAME)).unwrap();
    assert_eq!(target.folder.id().unwrap(), there.id().unwrap());
    // Behind a link is whatever somebody wants to be there.
    fs::remove_dir_all(computer.home().join(".mozilla")).unwrap();
    std::os::unix::fs::symlink(".config/mozilla", computer.home().join(".mozilla")).unwrap();
    assert!(matches!(found(&computer), Found::Alone(_)));
}

#[test]
fn a_profile_behind_a_link_is_left_alone() {
    let computer = Computer::with_firefox();
    let away = computer.home().join("elsewhere");
    fs::rename(&computer.files().0, &away).unwrap();
    std::os::unix::fs::symlink(&away, &computer.files().0).unwrap();
    computer.wishes(page(), Some(Value::Number(3)));
    assert_eq!(chosen(&computer), None);
    let before = fs::read(away.join("prefs.js")).unwrap();
    computer.look();
    assert_eq!(fs::read(away.join("prefs.js")).unwrap(), before);

    // Home Manager has the list in the store.
    let computer = Computer::with_firefox();
    let list = computer.place().join("profiles.ini");
    fs::rename(&list, computer.root.join("store/profiles.ini")).unwrap();
    std::os::unix::fs::symlink(computer.root.join("store/profiles.ini"), &list).unwrap();
    assert!(matches!(found(&computer), Found::Alone(_)));
    computer.wishes(page(), Some(Value::Number(3)));
    computer.look();
    assert!(!computer.files().has_line("browser.startup.page\", 3"));
}

#[test]
fn another_default_is_a_first_look_and_another_of_the_menu_is_not() {
    let mut computer = Computer::with_firefox();
    computer.files().sets(PAGE, Some("3"));
    computer.look();
    computer.commits();
    let list = computer.place().join("profiles.ini");
    let own = fs::read_to_string(&list).unwrap();
    let new = computer.place().join("aiSwKy0A.Profile 1");
    let done = Command::new("cp")
        .arg("-a")
        .arg(&computer.files().0)
        .arg(&new)
        .status();
    assert!(done.unwrap().success());
    let new = Files(new);
    new.sets(PAGE, None);
    let of_new = own.replace(made_up::NAME, "aiSwKy0A.Profile 1");

    // Somebody has made a second one in Firefox's own menu and is in it. These are apart on purpose.
    fs::write(
        &list,
        of_new.replace("Default=1", "Default=1\nStoreID=d47e"),
    )
    .unwrap();
    assert_eq!(chosen(&computer).as_deref(), Some(made_up::NAME));
    computer.look();
    assert!(!new.has_line("browser.startup.page\", 3"));

    // The window that says "Create New Profile" begins with an empty one. It gets what the profile has.
    let mut computer = computer.copy("other");
    let new = Files(computer.place().join("aiSwKy0A.Profile 1"));
    let list = computer.place().join("profiles.ini");
    let both = own.replace("Default=1", "") + &of_new.replace("Profile0", "Profile1");
    fs::write(&list, both.replace("[General]", "[Other]")).unwrap();
    computer.restarts();
    let looked = computer.look();
    assert_eq!(looked.changed, Which::default(), "nothing is taken away");
    assert!(new.has_line("browser.startup.page\", 3"));
    assert_eq!(computer.memory().seen.len(), 2);
}

/// Nothing goes from one to the other before the owner has agreed to it.
#[test]
fn two_that_somebody_uses_are_never_mixed() {
    let computer = Computer::with_firefox();
    computer.files().sets(PAGE, Some("3"));
    computer.look();
    let work = Files(computer.place().join("work0000.x"));
    let mut copy = Command::new("cp");
    let done = copy.arg("-a").arg(&computer.files().0).arg(&work.0);
    assert!(done.status().unwrap().success());
    work.sets(PAGE, None);
    work.makes_container(6, "Client");
    let list = computer.place().join("profiles.ini");
    let own = fs::read_to_string(&list).unwrap();
    let other = "\n[Profile1]\nName=work\nIsRelative=1\nPath=work0000.x\nDefault=1\n";
    fs::write(&list, own.replace("Default=1\n", "") + other).unwrap();
    let before = computer.says();
    let looked = computer.look();
    let opens = looked.opens.unwrap();
    assert_eq!(opens.folder, "work0000.x");
    assert_eq!(computer.says(), before);
    assert!(!work.has_line("browser.startup.page\", 3"));
    computer.is_quiet();

    computer.firefox.takes_over(opens).unwrap();
    let looked = computer.look();
    assert!(looked.opens.is_none() && looked.changed.settings);
    assert!(work.has_line("browser.startup.page\", 3"));
    assert!(computer.text(SETTINGS).contains("Client"));
}

#[test]
fn a_name_that_every_program_may_write_is_no_profile() {
    let computer = Computer::with_firefox();
    let list = computer.place().join("profiles.ini");
    let own = fs::read_to_string(&list).unwrap();
    for name in [
        "profiles.ini.d",
        "../../../elsewhere",
        "doma",
        "missing.default",
    ] {
        fs::create_dir_all(computer.place().join("profiles.ini.d")).unwrap();
        fs::write(&list, own.replace(made_up::NAME, name)).unwrap();
        assert_eq!(chosen(&computer), None, "{name}");
    }
}
