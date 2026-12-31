//! One profile, several computers (docs/ARCHITECTURE.md, "Getting changes from your repository", and
//! docs/TESTING.md, tests 29 and 30, as far as they concern the repository).

mod common;

use common::{Backwards, Computer, Shared, encrypt, lock, two_computers};
use doma_history::{Error, FileChange, NoKey, Outcome, Place};
use doma_profile::Setups;

fn setup(computer: &Computer) -> doma_profile::Setup {
    let profile = doma_profile::Profile::load(&computer.folder(), None).unwrap();
    Setups::of(&profile).unwrap().computers[&computer.name].clone()
}

#[test]
fn one_profile_two_computers() {
    let (shared, desktop, thinkpad) = two_computers();
    // On the desktop: one app for this computer only, one for both, and a shortcut.
    desktop.write(
        "hosts/desktop/doma.toml",
        "[software]\napps = [\n  \"blender\",\n]\n",
    );
    desktop.edit(
        "doma.toml",
        "  \"firefox\",\n",
        "  \"firefox\",\n  \"krita\",\n",
    );
    let text = desktop.read("doma.toml") + "\n[[shortcut]]\nkeys = \"Super+K\"\nopen = \"krita\"\n";
    desktop.write("doma.toml", text);
    desktop.commit("Krita, and Blender here");
    desktop.push(&shared);
    // On the thinkpad: another wallpaper only there.
    thinkpad.write("hosts/thinkpad/assets/small.jpg", "small");
    let wallpaper = "[appearance]\nwallpaper = { file = \"assets/small.jpg\", fit = \"fill\" }\n";
    thinkpad.write("hosts/thinkpad/doma.toml", wallpaper);
    thinkpad.commit("Small wallpaper");

    let got = thinkpad.get(&shared);
    assert_eq!(got.from, ["desktop"]);
    let said: Vec<&str> = got.differences.iter().map(|d| d.text.as_str()).collect();
    assert_eq!(
        said,
        ["Krita installed", "Super + K opens Krita"],
        "only what concerns this one"
    );
    assert_eq!(thinkpad.messages()[0], "Got changes from desktop");
    thinkpad.push(&shared);
    let got = desktop.get(&shared);
    assert!(got.differences.is_empty());
    assert_eq!(desktop.head(), thinkpad.head());
    assert_eq!(desktop.files(), thinkpad.files());

    let (one, other) = (setup(&desktop), setup(&thinkpad));
    assert!(one.software.apps.contains(&"blender".into()));
    assert!(!other.software.apps.contains(&"blender".into()));
    assert!(
        one.software.apps.contains(&"krita".into())
            && other.software.apps.contains(&"krita".into())
    );
    assert_eq!(one.shortcuts, other.shortcuts);
    assert_eq!(one.appearance.wallpaper.unwrap().file, "assets/default.jpg");
    assert_eq!(
        other.appearance.wallpaper.unwrap().file,
        "hosts/thinkpad/assets/small.jpg"
    );

    // The same setting, changed differently on both: Doma asks.
    desktop.edit(
        "doma.toml",
        "build = \"1.0\"\n",
        "build = \"1.0\"\n\n[night-light]\nwarmth = 3000\n",
    );
    desktop.commit("Warmer");
    desktop.push(&shared);
    thinkpad.edit(
        "doma.toml",
        "build = \"1.0\"\n",
        "build = \"1.0\"\n\n[night-light]\nwarmth = 4000\n",
    );
    thinkpad.commit("Cooler");
    let before = thinkpad.files();
    let questions = thinkpad.questions(&shared);
    assert_eq!(questions.len(), 1);
    let question = &questions[0];
    assert_eq!(question.about, "Warmth of the night light");
    assert_eq!(
        (question.here.as_str(), question.there.as_str()),
        ("4000 K", "3000 K")
    );
    assert_eq!(question.from, "desktop");
    assert_eq!(
        thinkpad.files(),
        before,
        "nothing has changed before the answer"
    );
    thinkpad.answer(&[(&question.id, "there")]);
    assert_eq!(setup(&thinkpad).night_light.warmth, 3000);
    assert!(thinkpad.uncommitted().is_empty());
}

#[test]
fn a_kept_file_stays_here_when_another_computer_drops_the_rule() {
    let (shared, desktop, thinkpad) = two_computers();
    let entry = "files = [\"~/note.txt\"]\n";
    desktop.edit("doma.toml", "[keep]\n", &format!("[keep]\n{entry}"));
    desktop.commit("Keep the note");
    desktop.push(&shared);
    thinkpad.get(&shared);
    assert_eq!(setup(&thinkpad).keep.files, ["~/note.txt"]);
    desktop.edit("doma.toml", entry, "");
    desktop.commit("Let the note go");
    desktop.push(&shared);
    thinkpad.get(&shared);
    assert_eq!(setup(&thinkpad).keep.files, ["~/note.txt"]);
    assert!(setup(&thinkpad).files.is_empty());
}

#[test]
fn a_folder_that_another_computer_stopped_keeping_stays_here() {
    let (shared, desktop, thinkpad) = two_computers();
    desktop.edit(
        "doma.toml",
        "  \"~/Projects\",\n]",
        "]\ntemporary = [\"~/Projects\"]",
    );
    desktop.commit("No projects");
    desktop.push(&shared);
    let got = thinkpad.get(&shared);
    assert_eq!(thinkpad.read("doma.toml"), desktop.read("doma.toml"));
    assert_eq!(
        thinkpad.read("hosts/thinkpad/doma.toml"),
        "[keep]\nfolders = [\n  \"~/Projects\",\n]\n"
    );
    assert_eq!(setup(&thinkpad).keep.folders, ["~/Documents", "~/Projects"]);
    assert_eq!(
        got.notes,
        ["desktop stopped keeping ~/Projects. This computer goes on keeping it."]
    );
    assert!(
        got.differences.is_empty(),
        "nothing changes here: {:?}",
        got.differences
    );
    // An entry that waits to be committed, like any other change.
    assert_eq!(thinkpad.head(), desktop.head());
    assert_eq!(thinkpad.uncommitted().len(), 1);
    thinkpad.commit("Projects stay here");
    thinkpad.push(&shared);
    desktop.get(&shared);
    assert_eq!(setup(&desktop).keep.folders, ["~/Documents"]);

    // Stopped here, too: then it goes.
    let (shared, desktop, thinkpad) = two_computers();
    for computer in [&desktop, &thinkpad] {
        computer.edit(
            "doma.toml",
            "  \"~/Projects\",\n]",
            "]\ntemporary = [\"~/Projects\"]",
        );
        computer.commit("No projects");
    }
    desktop.push(&shared);
    thinkpad.get(&shared);
    assert_eq!(setup(&thinkpad).keep.folders, ["~/Documents"]);

    // Kept with its parent: no rule of its own is needed.
    let (shared, desktop, thinkpad) = two_computers();
    desktop.edit(
        "doma.toml",
        "  \"~/Projects\",\n",
        "  \"~/Projects/film\",\n  \"~/Projects\",\n",
    );
    desktop.commit("Film");
    desktop.push(&shared);
    thinkpad.get(&shared);
    desktop.edit("doma.toml", "  \"~/Projects/film\",\n", "");
    desktop.commit("Only the parent");
    desktop.push(&shared);
    assert!(thinkpad.get(&shared).notes.is_empty());
    assert!(!thinkpad.has("hosts/thinkpad/doma.toml"));
}

#[test]
fn what_was_uncommitted_still_is() {
    let (shared, desktop, thinkpad) = two_computers();
    desktop.edit("doma.toml", "printing = true", "printing = false");
    desktop.commit("No printing");
    desktop.push(&shared);
    thinkpad.edit(
        "doma.toml",
        "  \"firefox\",\n",
        "  \"firefox\",\n  \"foot\", # mine\n",
    );
    let got = thinkpad.get(&shared);
    assert_eq!(
        got.version,
        desktop.head(),
        "no version of its own without versions of its own"
    );
    assert_eq!(thinkpad.head(), desktop.head());
    assert_eq!(thinkpad.said(), ["Foot installed"]);
    let text = thinkpad.read("doma.toml");
    assert!(
        text.contains("printing = false") && text.contains("\"foot\", # mine"),
        "{text}"
    );
}

#[test]
fn an_uncommitted_value_is_asked_about_once() {
    let (shared, desktop, thinkpad) = two_computers();
    desktop.edit("doma.toml", "Animation studio", "From the desktop");
    desktop.commit("Name");
    desktop.push(&shared);
    // Committed one, and then changed again without a commit.
    thinkpad.edit("doma.toml", "Animation studio", "Committed");
    thinkpad.commit("Name here");
    thinkpad.edit("doma.toml", "Committed", "Uncommitted");
    let questions = thinkpad.questions(&shared);
    assert_eq!(questions.len(), 1);
    assert_eq!(questions[0].here, "Uncommitted");
    thinkpad.answer(&[(&questions[0].id, "here")]);
    assert!(thinkpad.read("doma.toml").contains("\"Uncommitted\""));
    assert!(
        thinkpad
            .git(&["show", "HEAD:doma.toml"])
            .contains("\"Committed\"")
    );
    let parents = thinkpad.git(&["rev-list", "--parents", "-1", "HEAD"]);
    assert_eq!(parents.split(' ').count(), 3, "both sides are its parents");
}

#[test]
fn an_answer_counts_only_for_its_question() {
    let (shared, desktop, thinkpad) = two_computers();
    desktop.edit("doma.toml", "Animation studio", "One");
    desktop.commit("One");
    desktop.push(&shared);
    thinkpad.edit("doma.toml", "Animation studio", "Mine");
    let old = thinkpad.questions(&shared)[0].id.clone();
    desktop.edit("doma.toml", "\"One\"", "\"Two\"");
    desktop.commit("Two");
    desktop.push(&shared);
    thinkpad.look(&shared);
    let answer = |id: &str, keep: &str| doma_bus::types::Answer {
        question: id.into(),
        keep: keep.into(),
    };
    for answer in [answer(&old, "there"), answer("nonsense", "there")] {
        let outcome = thinkpad.repository.get_changes(&[answer], &NoKey).unwrap();
        let Outcome::Questions(questions) = outcome else {
            panic!("{outcome:?}");
        };
        assert_eq!(questions[0].there, "Two");
        // Both is an answer for files, not for settings.
        let both = [doma_bus::types::Answer {
            question: questions[0].id.clone(),
            keep: "both".into(),
        }];
        let outcome = thinkpad.repository.get_changes(&both, &NoKey).unwrap();
        assert!(matches!(outcome, Outcome::Questions(_)));
    }
}

#[test]
fn incoming_shows_what_would_change_and_changes_nothing() {
    let (shared, desktop, thinkpad) = two_computers();
    desktop.edit("doma.toml", "printing = true", "printing = false");
    desktop.commit("No printing");
    desktop.push(&shared);
    assert!(
        thinkpad
            .repository
            .incoming(&NoKey)
            .unwrap()
            .versions
            .is_empty(),
        "not looked yet"
    );
    thinkpad.look(&shared);
    let before = thinkpad.files();
    let incoming = thinkpad.repository.incoming(&NoKey).unwrap();
    assert_eq!(incoming.versions.len(), 1);
    assert_eq!(incoming.versions[0].message, "No printing");
    assert_eq!(incoming.versions[0].computer, "desktop");
    assert_eq!(incoming.differences[0].text, "Printing off");
    assert!(incoming.questions.is_empty());
    assert_eq!(thinkpad.files(), before);
    assert_eq!(
        thinkpad
            .repository
            .get_changes(&[], &NoKey)
            .map(|o| o != Outcome::Nothing)
            .ok(),
        Some(true)
    );
    assert_eq!(
        thinkpad.repository.get_changes(&[], &NoKey).unwrap(),
        Outcome::Nothing
    );
}

#[test]
fn the_newer_versions_win() {
    for (here, there, wins) in [(300, 200, 300), (200, 300, 300)] {
        let (shared, desktop, thinkpad) = two_computers();
        desktop.write("flake.lock", lock(100, there));
        desktop.commit("Update there");
        desktop.push(&shared);
        thinkpad.write("flake.lock", lock(100, here));
        thinkpad.commit("Update here");
        thinkpad.get(&shared);
        assert_eq!(thinkpad.read("flake.lock"), lock(100, wins));
        assert!(
            thinkpad.uncommitted().is_empty(),
            "the same in the version and in the folder"
        );
    }
}

#[test]
fn a_wallpaper_that_only_one_side_still_needs() {
    let (shared, desktop, thinkpad) = two_computers();
    // The desktop goes on to another picture and throws the old one away. The thinkpad now names the old one itself.
    desktop.write("assets/harbor.jpg", "a harbor");
    desktop.edit("doma.toml", "assets/default.jpg", "assets/harbor.jpg");
    desktop.remove("assets/default.jpg");
    desktop.commit("Harbor");
    desktop.push(&shared);
    let own = "[appearance]\nwallpaper = { file = \"../../assets/default.jpg\", fit = \"tile\" }\n";
    thinkpad.write("hosts/thinkpad/doma.toml", own);
    thinkpad.commit("Tiles");
    thinkpad.get(&shared);
    assert_eq!(thinkpad.read("assets/default.jpg"), "a picture");
    assert!(thinkpad.uncommitted().is_empty());
}

const FILES: &str = "\n[files]\n\"~/notes.txt\" = { include = true }\n\"~/.aws/credentials\" = { include = true, encrypted = true }\n";
const ONLY_HERE: &str = "[files]\n\"~/film\" = { include = true }\n";

#[test]
fn files_that_follow_you() {
    let (shared, desktop, thinkpad) = two_computers();
    desktop.write("doma.toml", desktop.read("doma.toml") + FILES);
    desktop.write("home/notes.txt", "hello");
    desktop.write("secrets/home/.aws/credentials.age", encrypt("s3cret", 1));
    // A folder only for the desktop.
    desktop.write("hosts/desktop/doma.toml", ONLY_HERE);
    desktop.write("hosts/desktop/home/film/plan.txt", "a plan");
    desktop.commit("Files");
    desktop.push(&shared);
    assert_eq!(
        shared.git(&["show", "main:home/notes.txt"]),
        "hello",
        "the text as it is"
    );
    assert!(
        !shared
            .git(&["grep", "-I", "-e", "", "main"])
            .contains("s3cret")
    );

    let got = thinkpad.get(&shared);
    let put = |path: &str, stored: &str, encrypted: bool| FileChange {
        path: path.into(),
        stored: stored.into(),
        version: got.version.clone(),
        encrypted,
        place: Place::Put,
        content: shared.git(&["rev-parse", &format!("main:{stored}")]),
    };
    assert_eq!(
        got.files,
        [
            put("~/notes.txt", "home/notes.txt", false),
            put(
                "~/.aws/credentials",
                "secrets/home/.aws/credentials.age",
                true
            ),
        ],
        "the two files, and not the folder"
    );
    let content = thinkpad
        .repository
        .read(&got.version, "home/notes.txt")
        .unwrap();
    assert_eq!(content.as_deref(), Some(&b"hello"[..]));
    thinkpad.write_home("notes.txt", "hello");
    thinkpad.write_home(".aws/credentials", "s3cret");

    // Changed on both: Doma asks.
    desktop.write("home/notes.txt", "from the desktop");
    desktop.commit("Notes");
    desktop.push(&shared);
    thinkpad.write_home("notes.txt", "from the thinkpad");
    thinkpad.write("home/notes.txt", "from the thinkpad");
    let question = thinkpad.questions(&shared).remove(0);
    assert_eq!(question.about, "~/notes.txt");
    assert_eq!(question.here, "The one on this computer");
    assert_eq!(question.there, "The one from desktop");
    let got = thinkpad.answer(&[(&question.id, "both")]);
    assert_eq!(thinkpad.read("home/notes.txt"), "from the thinkpad");
    assert_eq!(got.files.len(), 1);
    assert_eq!(
        got.files[0].place,
        Place::Beside("~/notes (from desktop).txt".into())
    );
    let theirs = thinkpad
        .repository
        .read(&got.files[0].version, &got.files[0].stored)
        .unwrap();
    assert_eq!(theirs.as_deref(), Some(&b"from the desktop"[..]));
    assert_eq!(
        thinkpad.said(),
        ["~/notes.txt changed"],
        "mine is still waiting to be committed"
    );
}

#[test]
fn a_file_that_was_here_before_is_never_replaced_without_asking() {
    let arrive = || {
        let (shared, desktop, thinkpad) = two_computers();
        desktop.write("doma.toml", desktop.read("doma.toml") + FILES);
        desktop.write("home/notes.txt", "hello");
        desktop.write("secrets/home/.aws/credentials.age", encrypt("s3cret", 1));
        desktop.commit("Files");
        desktop.push(&shared);
        thinkpad.look(&shared);
        (shared, thinkpad)
    };
    let (_shared, thinkpad) = arrive();
    thinkpad.write_home("notes.txt", "something else");
    thinkpad.write_home("notes (from desktop).txt", "taken");
    thinkpad.write_home(".aws/credentials", "s3cret");
    let incoming = thinkpad.repository.incoming(&Backwards).unwrap();
    assert_eq!(
        incoming.questions.len(),
        1,
        "the same content is no question"
    );
    let question = incoming.questions[0].clone();
    assert_eq!(question.about, "~/notes.txt");
    let outcome = thinkpad.repository.get_changes(&[], &Backwards).unwrap();
    assert_eq!(outcome, Outcome::Questions(vec![question.clone()]));
    let got = thinkpad.answer_with(&[(&question.id, "both")], &Backwards);
    let notes = got.files.iter().find(|f| f.path == "~/notes.txt").unwrap();
    assert_eq!(
        notes.place,
        Place::Beside("~/notes (from desktop) 2.txt".into())
    );

    for (keep, place) in [("here", Place::Leave), ("there", Place::Put)] {
        let (_shared, thinkpad) = arrive();
        thinkpad.write_home("notes.txt", "something else");
        let question = thinkpad
            .repository
            .incoming(&Backwards)
            .unwrap()
            .questions
            .remove(0);
        let got = thinkpad.answer(&[(&question.id, keep)]);
        assert_eq!(
            got.files
                .iter()
                .find(|f| f.path == "~/notes.txt")
                .unwrap()
                .place,
            place
        );
        let home = std::fs::read_to_string(thinkpad.home().join("notes.txt")).unwrap();
        assert_eq!(
            home, "something else",
            "the home folder is somebody else's job"
        );
    }

    // Without the key, nobody can say that they are the same. So ask.
    let (_shared, thinkpad) = arrive();
    thinkpad.write_home(".aws/credentials", "s3cret");
    assert_eq!(
        thinkpad
            .repository
            .incoming(&NoKey)
            .unwrap()
            .questions
            .len(),
        1
    );
}

#[test]
fn what_was_left_out_elsewhere_stays_in_the_home_folder() {
    let (shared, desktop, thinkpad) = two_computers();
    desktop.write("doma.toml", desktop.read("doma.toml") + FILES);
    desktop.write("home/notes.txt", "hello");
    desktop.commit("Files");
    desktop.push(&shared);
    thinkpad.get(&shared);
    desktop.edit("doma.toml", "\"~/notes.txt\" = { include = true }\n", "");
    desktop.remove("home/notes.txt");
    desktop.commit("No notes");
    desktop.push(&shared);
    let got = thinkpad.get(&shared);
    assert_eq!(got.files[0].place, Place::LeftOut);
    assert!(!thinkpad.has("home/notes.txt"));
}

#[test]
fn secrets_are_compared_by_what_is_in_them() {
    let (shared, desktop, thinkpad) = two_computers();
    desktop.write("secrets/keys.toml", "a = 1\n");
    desktop.write("secrets/token.age", encrypt("token", 1));
    desktop.write("secrets/other.age", encrypt("other", 1));
    desktop.commit("Secrets");
    desktop.push(&shared);
    thinkpad.get(&shared);
    // Both let a computer in, so both encrypted everything again. One of them has a new token, too.
    desktop.write("secrets/keys.toml", "a = 1\nb = 1\n");
    desktop.write("secrets/token.age", encrypt("new token", 2));
    desktop.write("secrets/other.age", encrypt("other", 2));
    desktop.commit("b");
    desktop.push(&shared);
    thinkpad.write("secrets/keys.toml", "a = 1\nc = 1\n");
    thinkpad.write("secrets/token.age", encrypt("token", 3));
    thinkpad.write("secrets/other.age", encrypt("other", 3));
    thinkpad.commit("c");
    thinkpad.look(&shared);
    let outcome = thinkpad.repository.get_changes(&[], &Backwards).unwrap();
    assert!(matches!(outcome, Outcome::Got(_)), "{outcome:?}");
    assert_eq!(thinkpad.read("secrets/keys.toml"), "a = 1\nb = 1\nc = 1\n");
    assert_eq!(thinkpad.read("secrets/token.age"), encrypt("new token", 2));
    assert!(thinkpad.uncommitted().is_empty());
}

#[test]
fn both_removed_and_changed() {
    let (shared, desktop, thinkpad) = two_computers();
    desktop.write("assets/extra.jpg", "extra");
    desktop.commit("Extra");
    desktop.push(&shared);
    thinkpad.get(&shared);
    desktop.remove("assets/extra.jpg");
    desktop.commit("No extra");
    desktop.push(&shared);
    thinkpad.write("assets/extra.jpg", "better");
    thinkpad.commit("Better");
    let question = thinkpad.questions(&shared).remove(0);
    assert_eq!(
        (question.about.as_str(), question.there.as_str()),
        ("assets/extra.jpg", "Removed")
    );
    thinkpad.answer(&[(&question.id, "there")]);
    assert!(!thinkpad.has("assets/extra.jpg"));
    assert!(thinkpad.uncommitted().is_empty());
}

#[test]
fn a_broken_profile_there_changes_nothing_here() {
    let (shared, desktop, thinkpad) = two_computers();
    desktop.edit("doma.toml", "[services]", "[servizes]");
    desktop.git(&["commit", "--quiet", "-a", "-m", "By hand"]);
    desktop.git(&["push", "--quiet", &shared.address(), "main"]);
    let before = thinkpad.files();
    thinkpad.look(&shared);
    let refused = thinkpad.repository.get_changes(&[], &NoKey).unwrap_err();
    assert!(matches!(refused, Error::BrokenThere { .. }));
    assert!(
        refused
            .to_string()
            .contains("Correct them on Amber by hand"),
        "{refused}"
    );
    assert_eq!(thinkpad.files(), before);

    // And the other way round.
    thinkpad.write("doma.toml", "half = = done");
    let refused = thinkpad.repository.get_changes(&[], &NoKey).unwrap_err();
    assert!(matches!(refused, Error::Broken(_)), "{refused}");
    assert_eq!(thinkpad.read("doma.toml"), "half = = done");
}

#[test]
fn a_newer_doma_brings_its_own_profile() {
    let newer = |desktop: &Computer, shared: &Shared| {
        desktop.edit("doma.toml", "schema = 1", "schema = 2");
        desktop.git(&["commit", "--quiet", "-a", "-m", "Newer"]);
        desktop.git(&["push", "--quiet", &shared.address(), "main"]);
    };
    let (shared, desktop, thinkpad) = two_computers();
    newer(&desktop, &shared);
    let got = thinkpad.get(&shared);
    assert_eq!(thinkpad.files(), desktop.files());
    assert_eq!(got.notes.len(), 1);

    let (shared, desktop, thinkpad) = two_computers();
    newer(&desktop, &shared);
    thinkpad.edit("doma.toml", "printing = true", "printing = false");
    thinkpad.look(&shared);
    let refused = thinkpad.repository.get_changes(&[], &NoKey).unwrap_err();
    assert_eq!(
        refused.code(),
        "newer-schema",
        "an older Doma never edits a newer profile"
    );
}

#[test]
fn this_computer_is_still_here_when_another_took_it_out() {
    let (shared, desktop, thinkpad) = two_computers();
    desktop.remove("hosts/thinkpad/hardware.toml");
    desktop.edit("doma.toml", "printing = true", "printing = false");
    desktop.commit("One computer");
    desktop.push(&shared);
    let got = thinkpad.get(&shared);
    assert!(thinkpad.has("hosts/thinkpad/hardware.toml"));
    assert!(
        got.notes[0].starts_with("desktop took thinkpad out of your setup."),
        "{:?}",
        got.notes
    );
    assert_eq!(thinkpad.said(), ["thinkpad is new in your setup"]);
}

/// Doma was installed on another computer from the same repository. The old one still runs, and must not get the disks of the
/// new one: it wouldn't start again.
#[test]
fn a_computer_whose_place_was_taken_changes_nothing_any_more() {
    let shared = Shared::new();
    let disk = |device: &str| {
        format!(
            "platform = \"x86_64-linux\"\n\n[[disk]]\ndevice = \"/dev/disk/by-uuid/{device}\"\n"
        )
    };
    let old = Computer::with_profile("thinkpad");
    old.write("hosts/thinkpad/hardware.toml", disk("old"));
    old.commit("The old laptop");
    old.push(&shared);
    let new = Computer::joining("thinkpad", &shared);
    new.write("hosts/thinkpad/hardware.toml", disk("new"));
    new.commit("Install Doma on thinkpad again");
    new.push(&shared);

    old.edit("doma.toml", "printing = true", "printing = false");
    old.commit("Too late");
    old.look(&shared);
    let refused = old.repository.get_changes(&[], &Backwards).unwrap_err();
    assert!(refused.to_string().contains("taken the place"), "{refused}");
    assert!(old.read("hosts/thinkpad/hardware.toml").contains("/old"));
    // The new one goes on as if there had been no other.
    new.edit("doma.toml", "  \"firefox\",\n", "  \"foot\",\n");
    new.commit("More");
    new.push(&shared);
}

/// Between an installation and its first push, the repository can change, for example on the page of the Git host.
#[test]
fn a_computer_that_has_just_taken_a_place_still_gets_changes() {
    let shared = Shared::new();
    let disk = |device: &str| {
        format!(
            "platform = \"x86_64-linux\"\n\n[[disk]]\ndevice = \"/dev/disk/by-uuid/{device}\"\n"
        )
    };
    let old = Computer::with_profile("thinkpad");
    old.write("hosts/thinkpad/hardware.toml", disk("old"));
    old.commit("The old laptop");
    old.push(&shared);
    let new = Computer::joining("thinkpad", &shared);
    new.write("hosts/thinkpad/hardware.toml", disk("new"));
    new.commit("Install Doma on thinkpad again");

    old.edit("doma.toml", "printing = true", "printing = false");
    old.commit("Edited meanwhile");
    old.push(&shared);
    new.look(&shared);
    new.get(&shared);
    assert!(new.read("doma.toml").contains("printing = false"));
    assert!(new.read("hosts/thinkpad/hardware.toml").contains("/new"));
    new.push(&shared);
}

#[test]
fn two_profiles_without_a_common_past() {
    let shared = Shared::new();
    let desktop = Computer::with_profile("desktop");
    desktop.push(&shared);
    let thinkpad = Computer::with_profile("thinkpad");
    thinkpad.edit("doma.toml", "  \"firefox\",\n", "  \"foot\",\n");
    thinkpad.edit("doma.toml", "printing = true", "printing = false");
    thinkpad.commit("Mine");
    let questions = thinkpad.questions(&shared);
    assert_eq!(questions.len(), 1, "{questions:#?}");
    assert_eq!(questions[0].about, "Printing");
    thinkpad.answer(&[(&questions[0].id, "here")]);
    let text = thinkpad.read("doma.toml");
    assert!(text.contains("foot") && text.contains("firefox") && text.contains("printing = false"));
    thinkpad.push(&shared);
}

#[test]
fn not_during_a_visit() {
    let (shared, desktop, thinkpad) = two_computers();
    let start = thinkpad.versions().last().unwrap().id.clone();
    thinkpad.repository.visit(&start).unwrap();
    desktop.edit("doma.toml", "printing = true", "printing = false");
    desktop.commit("No printing");
    desktop.push(&shared);
    thinkpad.look(&shared);
    let refused = thinkpad.repository.get_changes(&[], &NoKey);
    assert!(matches!(refused, Err(Error::Visiting)));
    thinkpad.repository.end_visit().unwrap();
    thinkpad.get(&shared);
}

#[test]
fn two_sides_that_make_no_sense_together() {
    for (keep, on) in [("here", false), ("there", true)] {
        let (shared, desktop, thinkpad) = two_computers();
        // The same setting in two files. Each side is fine by itself.
        desktop.edit(
            "doma.toml",
            "build = \"1.0\"\n",
            "build = \"1.0\"\nimports = [\"night.toml\"]\n",
        );
        desktop.write("night.toml", "[night-light]\non = true\n");
        desktop.commit("Night");
        desktop.push(&shared);
        let text = thinkpad.read("doma.toml") + "\n[night-light]\non = false\nwarmth = 3000\n";
        thinkpad.write("doma.toml", text);
        thinkpad.commit("Night here");
        let question = thinkpad.questions(&shared).remove(0);
        assert!(question.about.starts_with("Your settings."), "{question:?}");
        thinkpad.answer(&[(&question.id, keep)]);
        assert_eq!(setup(&thinkpad).night_light.on, on);
        assert!(thinkpad.uncommitted().is_empty());
    }
}

#[test]
fn a_file_here_and_a_folder_there() {
    for (keep, stays) in [("here", "assets/x"), ("there", "assets/x/y")] {
        let (shared, desktop, thinkpad) = two_computers();
        desktop.write("assets/x/y", "in a folder");
        desktop.commit("Folder");
        desktop.push(&shared);
        thinkpad.write("assets/x", "a file");
        thinkpad.commit("File");
        let question = thinkpad.questions(&shared).remove(0);
        assert_eq!(question.about, "assets/x");
        thinkpad.answer(&[(&question.id, keep)]);
        assert!(thinkpad.files().contains_key(std::path::Path::new(stays)));
        assert!(thinkpad.uncommitted().is_empty());
    }
}

#[test]
fn a_file_that_is_encrypted_from_now_on_is_still_the_same_file() {
    let (shared, desktop, thinkpad) = two_computers();
    desktop.write("doma.toml", desktop.read("doma.toml") + FILES);
    desktop.write("home/notes.txt", "hello");
    desktop.commit("Files");
    desktop.push(&shared);
    thinkpad.get(&shared);
    thinkpad.write_home("notes.txt", "hello");
    let entry = "\"~/notes.txt\" = { include = true";
    desktop.edit("doma.toml", entry, &format!("{entry}, encrypted = true"));
    desktop.remove("home/notes.txt");
    desktop.write("secrets/home/notes.txt.age", encrypt("hello, and more", 1));
    desktop.commit("Encrypted");
    desktop.push(&shared);
    let got = thinkpad.get(&shared);
    assert_eq!(got.files.len(), 1, "{:?}", got.files);
    assert_eq!(
        (got.files[0].path.as_str(), &got.files[0].place),
        ("~/notes.txt", &Place::Put)
    );
    assert!(got.files[0].encrypted);
}

/// Every program may see the questions, and not every one may read the file here.
#[test]
fn a_question_gives_nothing_away_about_the_file_here() {
    use sha2::{Digest, Sha256};
    let (shared, desktop, thinkpad) = two_computers();
    desktop.write("doma.toml", desktop.read("doma.toml") + FILES);
    desktop.write("home/notes.txt", "from the desktop");
    desktop.commit("Files");
    desktop.push(&shared);
    thinkpad.write_home("notes.txt", "4711");
    let question = thinkpad.questions(&shared).remove(0);
    assert_eq!(question.about, "~/notes.txt");
    let hex = |bytes: &[u8]| -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() };
    let theirs = shared.git(&["rev-parse", "main:home/notes.txt"]);
    let guessed = (0..10_000).map(|pin| format!("{pin:04}")).find(|pin| {
        let here = hex(&Sha256::digest(pin));
        let all = ["home", "home/notes.txt", &here, &theirs].join("\0");
        hex(&Sha256::digest(all)[..8]) == question.id
    });
    assert_eq!(guessed, None);
    // It is the same question for as long as the file is the same, and an answer to it counts.
    assert_eq!(thinkpad.questions(&shared), std::slice::from_ref(&question));
    thinkpad.write_home("notes.txt", "4712");
    assert_ne!(thinkpad.questions(&shared)[0].id, question.id);
    thinkpad.write_home("notes.txt", "4711");
    let got = thinkpad.answer(&[(&question.id, "there")]);
    assert_eq!(got.files[0].place, Place::Put);
}

#[test]
fn an_edit_in_the_home_folder_that_nobody_copied_yet() {
    let (shared, desktop, thinkpad) = two_computers();
    desktop.write("doma.toml", desktop.read("doma.toml") + FILES);
    desktop.write("home/notes.txt", "one");
    desktop.commit("One");
    desktop.push(&shared);
    thinkpad.get(&shared);
    thinkpad.write_home("notes.txt", "one");
    desktop.write("home/notes.txt", "two");
    desktop.commit("Two");
    desktop.push(&shared);
    assert_eq!(thinkpad.get(&shared).files[0].place, Place::Put);
    thinkpad.write_home("notes.txt", "two, and something of mine");
    desktop.write("home/notes.txt", "three");
    desktop.commit("Three");
    desktop.push(&shared);
    assert_eq!(thinkpad.questions(&shared)[0].about, "~/notes.txt");
}

/// Somebody has changed on GitHub what the apps of this computer may do.
#[test]
fn answers_about_apps_are_put_together_and_shown_first() {
    const FILE: &str = "hosts/thinkpad/permissions.toml";
    let (shared, desktop, thinkpad) = two_computers();
    let secret = "app.blender.folder.\"~/Secret\" = \"no\"\n";
    let first = format!("{secret}app.blender.internet = \"ask\"\n");
    // No setting names it, so a Doma that doesn't know it reads the profile as before.
    let before = setup(&thinkpad);
    thinkpad.write(FILE, &first);
    assert_eq!(setup(&thinkpad), before);
    thinkpad.commit("");
    thinkpad.push(&shared);
    desktop.get(&shared);
    let more = first.replace("\"no\"", "\"read\"");
    desktop.write(FILE, format!("{more}app.gimp.internet = \"yes\"\n"));
    desktop.edit("doma.toml", "firefox", "krita");
    desktop.commit("More for the laptop");
    desktop.push(&shared);
    thinkpad.look(&shared);
    let incoming = thinkpad.repository.incoming(&doma_history::NoKey).unwrap();
    let said: Vec<_> = incoming
        .differences
        .iter()
        .map(|one| (one.sensitive, &*one.text))
        .collect();
    assert_eq!(
        said[..2],
        [
            (true, "What Blender may do: ~/Secret Read"),
            (true, "What GIMP may do: Internet Yes"),
        ]
    );
    // Another answer here meanwhile, and one about the same folder.
    thinkpad.write(
        FILE,
        first
            .replace("\"no\"", "\"empty-folder\"")
            .replace("ask", "no"),
    );
    let questions = thinkpad.questions(&shared);
    assert_eq!(questions.len(), 1);
    assert_eq!(questions[0].about, "What Blender may do: ~/Secret");
    thinkpad.answer(&[(&questions[0].id, "here")]);
    let text = thinkpad.read(FILE);
    let answers = doma_history::Answers::read(&text);
    assert!(answers.unsure.is_empty(), "{text}");
    assert_eq!(answers.apps["blender"]["folder ~/Secret"], "empty-folder");
    assert_eq!(answers.apps["blender"]["internet"], "no");
    assert_eq!(answers.apps["gimp"]["internet"], "yes");
}

/// Everybody with the repository can damage the list of who can read the secrets, or fill it until nobody can use it. With such a one, no computer
/// would open a secret any more.
#[test]
fn a_damaged_list_of_keys_there_closes_nothing_here() {
    let (shared, desktop, thinkpad) = two_computers();
    desktop.write("secrets/keys.toml", "a = 1\n");
    desktop.commit("Secrets");
    desktop.push(&shared);
    thinkpad.get(&shared);
    let get = || {
        thinkpad.look(&shared);
        match thinkpad.repository.get_changes(&[], &Backwards).unwrap() {
            Outcome::Got(got) => got.notes,
            other => panic!("{other:?}"),
        }
    };
    // Once with nothing new here, and once with a change of its own.
    for round in 1..3 {
        desktop.write("secrets/keys.toml", format!("junk {round}\n"));
        desktop.write("assets/new.jpg", format!("{round}"));
        desktop.commit("Junk");
        desktop.push(&shared);
        let good = thinkpad.read("secrets/keys.toml");
        let notes = get();
        assert!(notes[0].contains("keeps its own"), "{notes:?}");
        assert_eq!(thinkpad.read("secrets/keys.toml"), good);
        assert_eq!(thinkpad.read("assets/new.jpg"), round.to_string());
        thinkpad.write("secrets/keys.toml", format!("a = 1\nb = {round}\n"));
        thinkpad.commit("The list again");
    }
    // It goes back there, and nobody asks anything.
    thinkpad.push(&shared);
    desktop.look(&shared);
    let outcome = desktop.repository.get_changes(&[], &Backwards).unwrap();
    assert!(matches!(outcome, Outcome::Got(_)), "{outcome:?}");
    assert_eq!(desktop.read("secrets/keys.toml"), "a = 1\nb = 2\n");
}
