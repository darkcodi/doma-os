//! Going to other versions and coming back (docs/DESIGN.md, "History", and docs/TESTING.md, test 22).

mod common;

use common::{Computer, PROFILE, Shared, lock};
use doma_bus::types::Reach;
use doma_history::{Error, Options, Overview, Repository};
use std::path::PathBuf;

/// A wallpaper, an app and a service as three versions, a kept folder in the last one, and one more setting that isn't
/// committed.
struct Timeline {
    computer: Computer,
    start: String,
    wallpaper: String,
    app: String,
    last: String,
}

fn timeline() -> Timeline {
    let computer = Computer::with_profile("desktop");
    let start = computer.head();
    computer.write("assets/harbor.jpg", "a harbor");
    computer.edit("doma.toml", "assets/default.jpg", "assets/harbor.jpg");
    computer.remove("assets/default.jpg");
    let wallpaper = computer.commit("Harbor");
    computer.edit(
        "doma.toml",
        "  \"firefox\",\n",
        "  \"firefox\",\n  \"blender\",\n",
    );
    computer.write("flake.lock", lock(100, 200));
    let app = computer.commit("Blender");
    computer.edit("doma.toml", "printing = true", "printing = false");
    computer.edit(
        "doma.toml",
        "  \"~/Projects\",\n",
        "  \"~/Projects\",\n  \"~/Films\",\n",
    );
    let last = computer.commit("No printing");
    computer.edit(
        "doma.toml",
        "build = \"1.0\"\n",
        "build = \"1.0\" # not committed\n",
    );
    let text = computer.read("doma.toml") + "\n[night-light]\non = true\n";
    computer.write("doma.toml", text);
    Timeline {
        computer,
        start,
        wallpaper,
        app,
        last,
    }
}

#[test]
fn there_and_back() {
    let Timeline {
        computer,
        start,
        wallpaper,
        app,
        last,
    } = timeline();
    let before = computer.files();

    let arrived = computer.repository.visit(&start).unwrap();
    assert!(
        arrived.saved.is_some(),
        "what wasn't committed became a version"
    );
    // The setup is the one of that version, to the letter, and the folder kept later is still kept.
    let expected = PROFILE.replace("  \"~/Projects\",\n", "  \"~/Projects\",\n  \"~/Films\",\n");
    assert_eq!(computer.read("doma.toml"), expected);
    assert_eq!(computer.read("flake.lock"), lock(100, 100));
    assert!(computer.has("assets/default.jpg") && !computer.has("assets/harbor.jpg"));
    assert_eq!(computer.repository.visiting().unwrap().unwrap().id, start);
    assert_eq!(computer.head(), last, "the branch never moves on a visit");
    assert!(computer.uncommitted().is_empty());
    let keys: Vec<&str> = arrived.differences.iter().map(|d| d.key.as_str()).collect();
    for key in [
        "software.apps.blender",
        "services.printing",
        "appearance.wallpaper",
        "lock",
    ] {
        assert!(keys.contains(&key), "{key} in {keys:?}");
    }
    assert!(!keys.iter().any(|k| k.starts_with("keep")));

    // Back and Forward move one version at a time and remember where it began.
    for version in [&wallpaper, &app, &last, &wallpaper] {
        assert_eq!(computer.repository.visit(version).unwrap().saved, None);
        assert!(computer.read("doma.toml").contains("~/Films"));
    }
    assert!(computer.has("assets/harbor.jpg"));

    let arrived = computer.repository.end_visit().unwrap();
    assert_eq!(arrived.version, last);
    assert_eq!(
        computer.files(),
        before,
        "byte for byte, the uncommitted change included"
    );
    assert_eq!(computer.said().len(), 1);
    assert_eq!(computer.repository.visiting().unwrap(), None);
    // They are uncommitted again, so they aren't a version any more.
    assert!(!computer.versions().iter().any(|v| v.local));
    assert!(matches!(
        computer.repository.end_visit(),
        Err(Error::NotVisiting)
    ));
}

#[test]
fn the_timeline_shows_everything() {
    let Timeline {
        computer,
        start,
        last,
        ..
    } = timeline();
    computer.repository.visit(&start).unwrap();
    let versions = computer.versions();
    let messages: Vec<&str> = versions.iter().map(|v| v.message.as_str()).collect();
    assert_eq!(
        messages,
        [
            "Changes you hadn't committed",
            "No printing",
            "Blender",
            "Harbor",
            "Start"
        ]
    );
    assert!(versions[0].local);
    assert_eq!(versions.iter().filter(|v| v.current).count(), 1);
    assert!(versions[4].current);
    assert_eq!(
        versions[3].reach,
        Reach::RightAway,
        "only another wallpaper"
    );
    assert_eq!(versions[2].reach, Reach::Build);
    assert_eq!(computer.repository.versions(2).unwrap().len(), 2);
    let changed = computer.repository.changes_in(&last).unwrap();
    let said: Vec<&str> = changes_text(&changed);
    assert_eq!(said, ["Printing off", "~/Films is kept"]);
}

fn changes_text(changes: &[doma_profile::Difference]) -> Vec<&str> {
    changes.iter().map(|d| d.text.as_str()).collect()
}

#[test]
fn compare_says_what_would_change_and_changes_nothing() {
    let Timeline {
        computer,
        wallpaper,
        app,
        ..
    } = timeline();
    let before = computer.files();
    let visit = computer.repository.compare(&wallpaper).unwrap();
    let said = changes_text(&visit.differences);
    assert!(said.contains(&"Blender removed"), "{said:?}");
    assert!(said.contains(&"Printing on"), "{said:?}");
    assert_eq!(visit.version.reach, Reach::Build);
    assert_eq!(
        visit.older_apps,
        ["firefox"],
        "it could meet data from its newer version"
    );
    assert!(
        computer
            .repository
            .compare(&app)
            .unwrap()
            .older_apps
            .is_empty()
    );
    assert_eq!(computer.files(), before);
    assert_eq!(computer.said().len(), 1);

    // The system of that version can be built before anything changes.
    let folder = computer.dir.path().join("out");
    computer.repository.lay_out(&wallpaper, &folder).unwrap();
    let text = std::fs::read_to_string(folder.join("doma.toml")).unwrap();
    assert!(text.contains("harbor.jpg") && text.contains("~/Films") && !text.contains("blender"));
    assert_eq!(
        std::fs::read(folder.join("assets/harbor.jpg")).unwrap(),
        b"a harbor"
    );
    assert_eq!(computer.files(), before);
}

#[test]
fn what_never_travels_in_time() {
    let computer = Computer::with_profile("thinkpad");
    let own =
        "[[wifi]]\nname = \"Home\"\npassword = \"home\"\n\n[storage]\nversions-days = 1\n\n[keep]";
    computer.edit("doma.toml", "[keep]", own);
    let text = computer.read("doma.toml") + "\n[files]\n\"~/a.txt\" = { include = true }\n";
    computer.write("doma.toml", text);
    computer.write("home/a.txt", "old");
    computer.write("secrets/home.age", "old password");
    computer.write("secrets/keys.toml", "# old keys");
    computer.write("assets/account-photo.png", "old photo");
    computer.write(
        "hosts/thinkpad/doma.toml",
        "[software]\napps = [\n  \"foot\",\n]\n",
    );
    computer.write(
        "hosts/thinkpad/hardware.toml",
        "platform = \"x86_64-linux\"\n",
    );
    computer.write(
        "hosts/desktop/doma.toml",
        "[software]\napps = [\n  \"blender\",\n]\n",
    );
    let old = computer.commit("Old");

    computer.edit("doma.toml", "versions-days = 1", "versions-days = 30");
    computer.edit("doma.toml", "name = \"Home\"", "name = \"Home 5\"");
    computer.edit(
        "doma.toml",
        "\"~/a.txt\" = { include = true }",
        "\"~/a.txt\" = { include = false }\n\"~/b\" = { include = true, encrypted = true }",
    );
    computer.edit("doma.toml", "printing = true", "printing = false");
    computer.write("home/a.txt", "new");
    computer.write("home/more.txt", "more");
    computer.write("secrets/home.age", "new password");
    computer.write("secrets/keys.toml", "# new keys");
    computer.write("assets/account-photo.png", "new photo");
    computer.write(
        "hosts/thinkpad/doma.toml",
        "[software]\napps = [\n  \"krita\",\n]\n\n[keep]\nfolders = [\n  \"~/Games\",\n]\n",
    );
    computer.write(
        "hosts/thinkpad/hardware.toml",
        "platform = \"x86_64-linux\"\nfirmware = true\n",
    );
    computer.write(
        "hosts/desktop/doma.toml",
        "[software]\napps = [\n  \"gimp\",\n]\n",
    );
    computer.commit("New");
    let new = computer.files();

    computer.repository.visit(&old).unwrap();
    let there = computer.files();
    for file in [
        "home/a.txt",
        "home/more.txt",
        "secrets/home.age",
        "secrets/keys.toml",
        "assets/account-photo.png",
        "hosts/thinkpad/hardware.toml",
        "hosts/desktop/doma.toml",
    ] {
        assert_eq!(
            there.get(&PathBuf::from(file)),
            new.get(&PathBuf::from(file)),
            "{file}"
        );
    }
    let text = computer.read("doma.toml");
    for stays in [
        "versions-days = 30",
        "name = \"Home 5\"",
        "\"~/a.txt\" = { include = false }",
        "\"~/b\" = { include = true, encrypted = true }",
    ] {
        assert!(text.contains(stays), "{stays} in\n{text}");
    }
    assert!(!text.contains("name = \"Home\"\n"));
    assert!(text.contains("printing = true"), "the setup travels");
    let own = computer.read("hosts/thinkpad/doma.toml");
    assert!(
        own.contains("foot") && !own.contains("krita") && own.contains("~/Games"),
        "{own}"
    );

    computer.repository.end_visit().unwrap();
    assert_eq!(computer.files(), new);
}

#[test]
fn a_version_from_before_this_computer() {
    let computer = Computer::with_profile("thinkpad");
    let start = computer.head();
    let own = "[night-light]\non = true\n\n[keep]\nfolders = [\n  \"~/Games\",\n]\n";
    computer.write("hosts/thinkpad/doma.toml", own);
    computer.write(
        "hosts/thinkpad/hardware.toml",
        "platform = \"x86_64-linux\"\n",
    );
    computer.write("hosts/desktop/doma.toml", "[night-light]\non = false\n");
    computer.commit("Two computers");
    computer.repository.visit(&start).unwrap();
    assert!(
        computer.has("hosts/thinkpad/hardware.toml") && computer.has("hosts/desktop/doma.toml")
    );
    let own = computer.read("hosts/thinkpad/doma.toml");
    assert!(
        own.contains("~/Games") && !own.contains("night-light"),
        "{own}"
    );
}

#[test]
fn keeping_a_version_is_a_commit_on_top() {
    let Timeline {
        computer,
        wallpaper,
        last,
        ..
    } = timeline();
    computer.write("home/note.txt", "not committed either");
    computer.repository.visit(&wallpaper).unwrap();
    let kept = computer.repository.keep_version().unwrap();
    assert_eq!(computer.head(), kept);
    assert_eq!(
        computer.git(&["rev-parse", "HEAD^"]),
        last,
        "newer versions stay on the timeline"
    );
    assert_eq!(computer.repository.visiting().unwrap(), None);
    let committed = computer.git(&["show", "HEAD:doma.toml"]);
    assert!(!committed.contains("blender") && committed.contains("printing = true"));
    assert!(committed.contains("~/Films"));
    let versions = computer.versions();
    assert_eq!(versions[0].message, "Back to \"Harbor\"");
    assert!(versions[0].current);
    // What wasn't committed before the visit is still a version, and what never travels is still uncommitted.
    assert!(versions.iter().any(|v| v.local));
    assert_eq!(computer.said(), ["~/note.txt added"]);
    assert!(matches!(
        computer.repository.keep_version(),
        Err(Error::NotVisiting)
    ));
}

#[test]
fn local_versions_never_leave_the_computer() {
    let Timeline {
        computer, start, ..
    } = timeline();
    let shared = Shared::new();
    let saved = computer.repository.visit(&start).unwrap().saved.unwrap();
    computer.push(&shared);
    let there = shared.git(&["for-each-ref", "--format=%(refname)"]);
    assert_eq!(there, "refs/heads/main");
    let has = std::process::Command::new("git")
        .current_dir(shared.0.path())
        .args(["cat-file", "-e", &saved])
        .output()
        .unwrap();
    assert!(!has.status.success());
}

#[test]
fn what_changes_during_a_visit_is_not_lost() {
    let Timeline {
        computer, start, ..
    } = timeline();
    computer.repository.visit(&start).unwrap();
    // A folder to keep is a choice about files. It stays, whichever version comes next.
    computer.edit(
        "doma.toml",
        "  \"~/Films\",\n",
        "  \"~/Films\",\n  \"~/Music\",\n",
    );
    computer.edit(
        "doma.toml",
        "printing = true",
        "printing = true\nbluetooth = false",
    );
    assert_eq!(computer.said(), ["Bluetooth off", "~/Music is kept"]);
    assert!(matches!(
        computer.repository.commit("x", &[]),
        Err(Error::Visiting)
    ));

    let arrived = computer.repository.end_visit().unwrap();
    let saved = arrived
        .saved
        .expect("the service of the visited version is somewhere");
    assert_eq!(arrived.notes.len(), 1);
    let text = computer.read("doma.toml");
    assert!(
        text.contains("~/Music") && !text.contains("bluetooth"),
        "{text}"
    );
    assert!(
        text.contains("on = true"),
        "the change from before the visit is back"
    );
    let there = computer.git(&["show", &format!("{saved}:doma.toml")]);
    assert!(there.contains("bluetooth = false"));
}

#[test]
fn going_nowhere() {
    let computer = Computer::with_profile("desktop");
    let head = computer.head();
    assert!(
        computer
            .repository
            .visit(&head)
            .unwrap()
            .differences
            .is_empty()
    );
    assert_eq!(computer.repository.visiting().unwrap(), None);
    for missing in [
        "",
        "HEAD",
        "--all",
        "0123456789abcdef",
        "main",
        "abc",
        "zzzzzzzzzz",
    ] {
        let gone = computer.repository.visit(missing);
        assert!(matches!(gone, Err(Error::NoSuchVersion(_))), "{missing}");
    }
    // A beginning of the ID is enough for a person in a terminal.
    assert!(computer.repository.compare(&head[..10]).is_ok());
}

#[test]
fn a_version_with_a_problem_is_listed_and_refused() {
    let computer = Computer::with_profile("desktop");
    computer.edit("doma.toml", "[services]", "[servizes]");
    computer.git(&["add", "-A"]);
    computer.git(&["commit", "--quiet", "-m", "By hand"]);
    let broken = computer.head();
    computer.edit("doma.toml", "[servizes]", "[services]");
    computer.commit("Better");
    let versions = computer.versions();
    assert_eq!(versions[1].message, "By hand");
    assert_eq!(versions[1].computer, "Amber by hand");
    let before = computer.files();
    let refused = computer.repository.visit(&broken).unwrap_err();
    assert_eq!(refused.code(), "invalid-profile");
    assert!(refused.to_string().contains("servizes"), "{refused}");
    assert_eq!(computer.files(), before);
}

#[test]
fn history_helps_when_the_profile_is_broken() {
    let Timeline {
        computer, start, ..
    } = timeline();
    computer.write("doma.toml", "half a = = profile");
    let arrived = computer.repository.visit(&start).unwrap();
    assert!(arrived.saved.is_some());
    // Folders are kept as the last readable profile said.
    let expected = PROFILE.replace("  \"~/Projects\",\n", "  \"~/Projects\",\n  \"~/Films\",\n");
    assert_eq!(computer.read("doma.toml"), expected);
    computer.repository.end_visit().unwrap();
    assert_eq!(computer.read("doma.toml"), "half a = = profile");
}

#[test]
fn earlier_versions_of_a_file() {
    let computer = Computer::with_profile("desktop");
    computer.edit(
        "doma.toml",
        "[keep]",
        "[files]\n\"~/a.txt\" = { include = true }\n\n[keep]",
    );
    computer.write("home/a.txt", "one");
    computer.commit("One");
    computer.write("home/a.txt", "two!");
    computer.commit("Two");
    computer.edit("doma.toml", "printing = true", "printing = false");
    computer.commit("Something else");
    let versions = computer.repository.file_versions("~/a.txt").unwrap();
    let found: Vec<(&str, u64)> = versions
        .iter()
        .map(|v| (v.version.message.as_str(), v.size))
        .collect();
    assert_eq!(found, [("Two", 4), ("One", 3)]);
    let one = &versions[1];
    let content = computer
        .repository
        .read(&one.version.id, &one.stored)
        .unwrap();
    assert_eq!(content.as_deref(), Some(&b"one"[..]));
    assert!(
        computer
            .repository
            .file_versions("~/other")
            .unwrap()
            .is_empty()
    );
}

#[test]
fn an_older_doma_can_return_to_a_newer_profile() {
    let computer = Computer::with_profile("desktop");
    let start = computer.head();
    // Seen from this Doma, somebody updated it, committed the new format and then went back.
    computer.edit("doma.toml", "schema = 1", "schema = 2");
    computer.git(&["commit", "--quiet", "-a", "-m", "New format"]);
    let newer = computer.head();
    let before = computer.files();
    computer.repository.visit(&start).unwrap();
    assert!(computer.read("doma.toml").contains("schema = 1"));
    let refused = computer.repository.compare(&newer).unwrap_err();
    assert_eq!(refused.code(), "newer-schema");
    computer.repository.end_visit().unwrap();
    assert_eq!(computer.files(), before);
    // It changes nothing else.
    computer.edit("doma.toml", "printing = true", "printing = false");
    assert_eq!(
        computer.repository.commit("x", &[]).unwrap_err().code(),
        "newer-schema"
    );
}

#[test]
fn tidying_up_loses_nothing() {
    let Timeline {
        computer, start, ..
    } = timeline();
    let before = computer.files();
    computer.repository.visit(&start).unwrap();
    computer.repository.tidy().unwrap();
    assert!(computer.said().is_empty());
    computer.repository.end_visit().unwrap();
    assert_eq!(computer.files(), before);
}

#[test]
fn an_overview_says_where_the_folder_is() {
    let Timeline {
        computer,
        start,
        last,
        ..
    } = timeline();
    let ids = |computer: &Computer| -> Vec<String> {
        let versions = computer.versions().into_iter();
        versions.map(|version| version.id).collect()
    };
    let listed = |overview: &Overview| -> Vec<String> {
        let versions = overview.versions.iter();
        versions.map(|version| version.id.clone()).collect()
    };
    let before = computer.repository.overview().unwrap();
    assert_eq!(listed(&before), ids(&computer));
    assert_eq!(
        (before.head.as_ref(), before.current()),
        (Some(&last), Some(&*last))
    );
    assert!(!before.is_clean && before.visiting.is_none() && before.returns_to.is_none());
    let version = before.find(&last).unwrap();
    assert_eq!(version.message, "No printing");
    assert_eq!(version.parents, [before.versions[1].id.clone()]);

    let saved = computer.repository.visit(&start).unwrap().saved.unwrap();
    let there = computer.repository.overview().unwrap();
    assert_eq!(listed(&there), ids(&computer));
    assert_eq!(
        (there.head.as_ref(), there.current()),
        (Some(&last), Some(&*start))
    );
    assert_eq!(there.returns_to.as_ref(), Some(&saved));
    assert!(there.is_clean && there.find(&saved).unwrap().local);
    computer.write("shortcuts.toml", "[shortcut]\n");
    assert!(!computer.repository.overview().unwrap().is_clean);
    computer.remove("shortcuts.toml");
    computer.repository.end_visit().unwrap();
    assert_eq!(computer.repository.overview().unwrap(), before);
}

#[test]
fn asking_for_a_repository_makes_none() {
    let folder = tempfile::tempdir().unwrap();
    let exists = || Repository::exists(folder.path(), &Options::default()).unwrap();
    assert!(!exists());
    std::fs::create_dir(folder.path().join(".git")).unwrap();
    assert!(!exists());
    assert_eq!(
        std::fs::read_dir(folder.path().join(".git"))
            .unwrap()
            .count(),
        0
    );
    let empty = Repository::open(folder.path(), Options::default()).unwrap();
    assert!(exists());
    let nothing = empty.overview().unwrap();
    assert!(nothing.versions.is_empty() && nothing.current().is_none() && nothing.is_clean);
}
