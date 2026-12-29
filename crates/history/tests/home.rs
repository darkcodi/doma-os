//! Files from the home folder that go along with a profile (docs/PROFILES.md, "Files in your repository"), when other
//! computers change them.

mod common;

use common::{Backwards, Computer, Shared, encrypt, git, two_computers};
use doma_bus::types::Question;
use doma_history::{FileChange, Got, KeyHolder, NoKey, Outcome, Place};

const NOTES: &str = "\"~/notes.txt\" = { include = true }";
const SECRET: &str = "\"~/notes.txt\" = { include = true, encrypted = true }";
const STORED: &str = "home/notes.txt";
const LOCKED: &str = "secrets/home/notes.txt.age";

/// Both computers have `~/notes.txt` with "one".
fn with_notes() -> (Shared, Computer, Computer) {
    let (shared, desktop, thinkpad) = two_computers();
    let text = desktop.read("doma.toml") + "\n[files]\n" + NOTES + "\n";
    desktop.write("doma.toml", text);
    save(&desktop, "one");
    desktop.commit("Notes");
    desktop.push(&shared);
    get(&thinkpad, &shared);
    assert_eq!(home(&thinkpad), "one");
    (shared, desktop, thinkpad)
}

/// Saves the file and copies it into the profile folder, as the profile service does.
fn save(computer: &Computer, text: &str) {
    computer.write_home("notes.txt", text);
    computer.write(STORED, text);
}

fn home(computer: &Computer) -> String {
    std::fs::read_to_string(computer.home().join("notes.txt")).unwrap()
}

/// Does in the home folder what Get changes says.
fn receive(computer: &Computer, files: &[FileChange]) {
    for file in files {
        let path = match &file.place {
            Place::Put => &file.path,
            Place::Beside(path) => path,
            Place::Leave | Place::LeftOut => continue,
        };
        let text = content(computer, file);
        computer.write_home(path.trim_start_matches("~/"), &text);
    }
}

fn content(computer: &Computer, file: &FileChange) -> String {
    let stored = computer.repository.read(&file.version, &file.stored);
    let stored = stored.unwrap().unwrap();
    let content = match file.encrypted {
        true => Backwards.open(&stored).unwrap(),
        false => stored,
    };
    String::from_utf8(content).unwrap()
}

fn get(computer: &Computer, shared: &Shared) -> Got {
    computer.look(shared);
    let got = computer.answer_with(&[], &Backwards);
    receive(computer, &got.files);
    got
}

fn question(computer: &Computer, shared: &Shared) -> Question {
    computer.look(shared);
    match computer.repository.get_changes(&[], &Backwards).unwrap() {
        Outcome::Questions(mut questions) if questions.len() == 1 => questions.remove(0),
        other => panic!("{other:#?}"),
    }
}

fn places(got: &Got) -> Vec<&Place> {
    got.files.iter().map(|file| &file.place).collect()
}

/// Turns on **Encrypted**.
fn encrypt_notes(computer: &Computer, text: &str) {
    computer.edit("doma.toml", NOTES, SECRET);
    computer.remove(STORED);
    computer.write_home("notes.txt", text);
    computer.write(LOCKED, encrypt(text, 1));
}

#[test]
fn a_computers_own_file_wins() {
    let own = |rule: &str| format!("[files]\n\"~/notes.txt\" = {{ {rule} }}\n");
    for (rule, stored, mine) in [
        ("include = true", "hosts/thinkpad/home/notes.txt", "mine"),
        (
            "include = true, encrypted = true",
            "hosts/thinkpad/secrets/home/notes.txt.age",
            &encrypt("mine", 1),
        ),
        ("include = false", "", ""),
    ] {
        for pushed in [true, false] {
            let (shared, desktop, thinkpad) = with_notes();
            thinkpad.write("hosts/thinkpad/doma.toml", own(rule));
            thinkpad.write_home("notes.txt", "mine");
            if !stored.is_empty() {
                thinkpad.write(stored, mine);
            }
            if pushed {
                thinkpad.commit("Only here");
                thinkpad.push(&shared);
                desktop.get(&shared);
            }
            save(&desktop, "two");
            desktop.commit("Two");
            desktop.push(&shared);
            let got = get(&thinkpad, &shared);
            assert_eq!(got.files, [], "{rule}, pushed: {pushed}");
            assert_eq!(home(&thinkpad), "mine");
            assert_eq!(thinkpad.read(STORED), "two", "for the other computers");
        }
    }
}

#[test]
fn encrypted_there_and_edited_here() {
    for committed in [true, false] {
        let (shared, desktop, thinkpad) = with_notes();
        encrypt_notes(&desktop, "one");
        desktop.commit("Encrypted");
        desktop.push(&shared);
        save(&thinkpad, "one, and a day of work");
        if committed {
            thinkpad.commit("A day of work");
        }
        // Only this side changed what is in it, so there is nothing to ask.
        let got = get(&thinkpad, &shared);
        assert_eq!(places(&got), [&Place::Leave]);
        assert_eq!(home(&thinkpad), "one, and a day of work");
        assert!(!thinkpad.has(STORED), "no longer for everybody to read");
        assert_eq!(thinkpad.read(LOCKED), encrypt("one", 1));
        assert!(thinkpad.read("doma.toml").contains(SECRET));
        // The next look at the home folder encrypts it.
        thinkpad.write(LOCKED, encrypt("one, and a day of work", 2));
        assert_eq!(thinkpad.said(), ["~/notes.txt changed"]);
    }
}

#[test]
fn encrypted_there_and_edited_on_both() {
    for (keep, stays, places) in [
        ("here", "here", vec![Place::Leave]),
        ("there", "there", vec![Place::Put]),
        (
            "both",
            "here",
            vec![
                Place::Leave,
                Place::Beside("~/notes (from desktop).txt".into()),
            ],
        ),
    ] {
        let (shared, desktop, thinkpad) = with_notes();
        encrypt_notes(&desktop, "there");
        desktop.commit("Encrypted");
        desktop.push(&shared);
        save(&thinkpad, "here");
        thinkpad.commit("Here");
        let question = question(&thinkpad, &shared);
        assert_eq!(question.about, "~/notes.txt");
        assert_eq!(question.here, "The one on this computer");
        assert_eq!(question.there, "The one from desktop");
        let got = thinkpad.answer_with(&[(&question.id, keep)], &Backwards);
        receive(&thinkpad, &got.files);
        let found: Vec<Place> = got.files.iter().map(|f| f.place.clone()).collect();
        assert_eq!(found, places, "{keep}");
        assert_eq!(home(&thinkpad), stays);
        assert!(!thinkpad.has(STORED) && thinkpad.has(LOCKED));
        if keep == "both" {
            let beside = thinkpad.home().join("notes (from desktop).txt");
            assert_eq!(std::fs::read_to_string(beside).unwrap(), "there");
        }
        assert_eq!(thinkpad.repository.arriving().unwrap(), []);
    }
}

#[test]
fn encrypted_here_and_edited_there() {
    let (shared, desktop, thinkpad) = with_notes();
    save(&desktop, "two");
    desktop.commit("Two");
    desktop.push(&shared);
    encrypt_notes(&thinkpad, "one");
    thinkpad.commit("Encrypted");
    let got = get(&thinkpad, &shared);
    assert_eq!(places(&got), [&Place::Put]);
    assert_eq!(home(&thinkpad), "two", "the edit arrives");
    assert!(
        !thinkpad.has(STORED) && thinkpad.has(LOCKED),
        "and the file stays encrypted in the repository"
    );
}

#[test]
fn opened_here_and_edited_there() {
    let (shared, desktop, thinkpad) = with_notes();
    encrypt_notes(&desktop, "one");
    desktop.commit("Encrypted");
    desktop.push(&shared);
    get(&thinkpad, &shared);
    desktop.write_home("notes.txt", "two");
    desktop.write(LOCKED, encrypt("two", 2));
    desktop.commit("Two");
    desktop.push(&shared);
    thinkpad.edit("doma.toml", SECRET, NOTES);
    thinkpad.remove(LOCKED);
    thinkpad.write(STORED, "one");
    let got = get(&thinkpad, &shared);
    assert_eq!(places(&got), [&Place::Put]);
    assert!(!got.files[0].encrypted);
    assert_eq!(home(&thinkpad), "two");
    assert_eq!(thinkpad.read(STORED), "two");
    assert!(!thinkpad.has(LOCKED));
}

#[test]
fn both_included_it_and_one_encrypted_it() {
    for (rule, stays) in [("here", STORED), ("there", LOCKED)] {
        let (shared, desktop, thinkpad) = two_computers();
        let files = |computer: &Computer, entry: &str| {
            let text = computer.read("doma.toml") + "\n[files]\n" + entry + "\n";
            computer.write("doma.toml", text);
        };
        files(&desktop, SECRET);
        desktop.write_home("notes.txt", "there");
        desktop.write(LOCKED, encrypt("there", 1));
        desktop.commit("Encrypted");
        desktop.push(&shared);
        files(&thinkpad, NOTES);
        save(&thinkpad, "here");
        thinkpad.commit("Notes");
        // How it is stored, and what is in it, are two questions.
        thinkpad.look(&shared);
        let ask = |answers: &[(&str, &str)]| {
            let answers: Vec<_> = answers
                .iter()
                .map(|(question, keep)| doma_bus::types::Answer {
                    question: (*question).into(),
                    keep: (*keep).into(),
                })
                .collect();
            thinkpad.repository.get_changes(&answers, &Backwards)
        };
        let Outcome::Questions(first) = ask(&[]).unwrap() else {
            panic!()
        };
        let how = first.iter().find(|q| q.here == "In your repository");
        let how = how.unwrap().id.clone();
        let Outcome::Questions(second) = ask(&[(&how, rule)]).unwrap() else {
            panic!("nothing asked about the content")
        };
        assert_eq!(second.len(), 1, "{second:#?}");
        let Outcome::Got(got) = ask(&[(&how, rule), (&second[0].id, "here")]).unwrap() else {
            panic!()
        };
        receive(&thinkpad, &got.files);
        assert_eq!(home(&thinkpad), "here");
        assert!(thinkpad.has(stays));
        assert!(thinkpad.has(STORED) != thinkpad.has(LOCKED), "only once");
    }
}

#[test]
fn a_file_that_every_computer_has_for_itself_from_now_on() {
    let (shared, desktop, thinkpad) = with_notes();
    desktop.edit("doma.toml", &format!("\n[files]\n{NOTES}\n"), "");
    desktop.remove(STORED);
    for name in ["desktop", "thinkpad"] {
        desktop.write(
            &format!("hosts/{name}/doma.toml"),
            format!("[files]\n{NOTES}\n"),
        );
        desktop.write(&format!("hosts/{name}/home/notes.txt"), "one");
    }
    desktop.commit("One each");
    desktop.push(&shared);
    save(&thinkpad, "one, and a day of work");
    let got = get(&thinkpad, &shared);
    assert_eq!(places(&got), [&Place::Leave]);
    assert_eq!(home(&thinkpad), "one, and a day of work");
    assert!(!thinkpad.has(STORED));
}

#[test]
fn a_link_whose_target_is_encrypted() {
    let (shared, desktop, thinkpad) = two_computers();
    let text = desktop.read("doma.toml") + "\n[files]\n" + SECRET + "\n";
    desktop.write("doma.toml", text);
    desktop.write("secrets/links/notes.txt.age", encrypt("elsewhere", 1));
    desktop.commit("A link");
    desktop.push(&shared);
    thinkpad.look(&shared);
    let got = thinkpad.answer_with(&[], &Backwards);
    assert_eq!(got.files[0].path, "~/notes.txt");
    assert_eq!(content(&thinkpad, &got.files[0]), "elsewhere");
}

/// The home folder is written after Get changes, by another program. What if that one ends in between?
#[test]
fn files_that_were_not_written_yet() {
    let (shared, desktop, thinkpad) = with_notes();
    save(&desktop, "a week of work");
    desktop.commit("A week of work");
    desktop.push(&shared);
    let got = thinkpad.get(&shared);
    assert_eq!(places(&got), [&Place::Put]);

    let thinkpad = thinkpad.reopened();
    assert_eq!(thinkpad.repository.arriving().unwrap(), got.files);
    // The profile service copies the home folder first, as always.
    thinkpad.write(STORED, home(&thinkpad));
    assert_eq!(thinkpad.said(), [""; 0], "nobody has taken anything back");
    assert_eq!(thinkpad.read(STORED), "a week of work");
    thinkpad.write(STORED, home(&thinkpad));
    thinkpad.edit("doma.toml", "printing = true", "printing = false");
    let version = thinkpad.commit("No printing");
    let there = thinkpad.repository.read(&version, STORED).unwrap();
    assert_eq!(there.as_deref(), Some(&b"a week of work"[..]));

    // Another call returns it again, with new versions and without.
    let Outcome::Got(again) = thinkpad.repository.get_changes(&[], &NoKey).unwrap() else {
        panic!()
    };
    assert_eq!(again.files, got.files);
    desktop.write("assets/more.jpg", "more");
    desktop.commit("More");
    desktop.push(&shared);
    assert_eq!(thinkpad.get(&shared).files, got.files);
    // And a newer version of the same file takes its place, without a question.
    save(&desktop, "two weeks of work");
    desktop.commit("Two weeks of work");
    desktop.push(&shared);
    let got = thinkpad.get(&shared);
    assert_eq!(places(&got), [&Place::Put]);
    receive(&thinkpad, &thinkpad.repository.arriving().unwrap());
    assert_eq!(home(&thinkpad), "two weeks of work");
    assert_eq!(thinkpad.repository.arriving().unwrap(), []);
    assert_eq!(thinkpad.said(), [""; 0]);
    let nothing = thinkpad.repository.get_changes(&[], &NoKey).unwrap();
    assert_eq!(nothing, Outcome::Nothing);
}

#[test]
fn an_encrypted_file_that_was_not_written_yet() {
    let (shared, desktop, thinkpad) = with_notes();
    encrypt_notes(&desktop, "a week of work");
    desktop.commit("A week of work");
    desktop.push(&shared);
    thinkpad.look(&shared);
    thinkpad.answer_with(&[], &Backwards);
    // Encrypting the older file again makes another one every time.
    thinkpad.write(LOCKED, encrypt("one", 5));
    assert_eq!(thinkpad.said(), [""; 0]);
    assert_eq!(thinkpad.read(LOCKED), encrypt("a week of work", 1));
    let note = thinkpad.folder().join(".git/doma/arriving.json");
    assert!(!std::fs::read_to_string(note).unwrap().contains("week"));
}

#[test]
fn what_happened_to_a_file_in_the_meantime_counts() {
    let arrive = || {
        let (shared, desktop, thinkpad) = with_notes();
        save(&desktop, "two");
        desktop.commit("Two");
        desktop.push(&shared);
        thinkpad.get(&shared);
        assert_eq!(thinkpad.repository.arriving().unwrap().len(), 1);
        thinkpad
    };
    // An edit is an edit, also if the new version isn't here yet.
    let thinkpad = arrive();
    save(&thinkpad, "one, and mine");
    assert_eq!(thinkpad.said(), ["~/notes.txt changed"]);
    assert_eq!(thinkpad.repository.arriving().unwrap(), []);
    // The owner has left it out.
    let thinkpad = arrive();
    thinkpad.edit("doma.toml", NOTES, "");
    thinkpad.remove(STORED);
    assert_eq!(thinkpad.uncommitted().len(), 1);
    assert_eq!(thinkpad.repository.arriving().unwrap(), []);
    assert!(!thinkpad.has(STORED));
    // Somebody says so.
    let thinkpad = arrive();
    thinkpad.repository.arrived("~/other.txt").unwrap();
    assert_eq!(thinkpad.repository.arriving().unwrap().len(), 1);
    thinkpad.repository.arrived("~/notes.txt").unwrap();
    assert_eq!(thinkpad.repository.arriving().unwrap(), []);
}

#[test]
fn a_file_that_another_computer_left_out() {
    let (shared, desktop, thinkpad) = with_notes();
    desktop.edit(
        "doma.toml",
        NOTES,
        "\"~/Documents/a.txt\" = { include = true }",
    );
    desktop.remove(STORED);
    desktop.write("home/Documents/a.txt", "a");
    desktop.commit("Another file");
    desktop.push(&shared);
    let got = get(&thinkpad, &shared);
    assert_eq!(places(&got), [&Place::Put, &Place::LeftOut]);
    assert_eq!(home(&thinkpad), "one");
    assert_eq!(
        got.notes,
        [
            "desktop left ~/notes.txt out of your repository. It is still here, but the next restart clears it away. \
             To keep it, include it again or move it to a folder you keep."
        ]
    );
    // In a folder that is kept, it stays anyway.
    desktop.edit(
        "doma.toml",
        "\"~/Documents/a.txt\" = { include = true }",
        "",
    );
    desktop.remove("home/Documents/a.txt");
    desktop.commit("No files");
    desktop.push(&shared);
    let got = get(&thinkpad, &shared);
    assert_eq!(places(&got), [&Place::LeftOut]);
    assert_eq!(got.notes, [""; 0]);
}

#[test]
fn many_files_travel_at_once() {
    let (shared, desktop, thinkpad) = two_computers();
    let entry = "\n[files]\n\"~/film\" = { include = true }\n";
    desktop.write("doma.toml", desktop.read("doma.toml") + entry);
    for number in 0..150 {
        let text = format!("scene {number}");
        desktop.write_home(&format!("film/{number}.txt"), &text);
        desktop.write(&format!("home/film/{number}.txt"), &text);
    }
    desktop.commit("A film");
    // Waiting for the disk once and not 150 times.
    let loose = desktop.git(&["count-objects"]);
    let loose: u32 = loose.split(' ').next().unwrap().parse().unwrap();
    assert!(loose < 50, "{loose} files of their own");
    desktop.git(&["fsck", "--strict", "--no-dangling"]);
    desktop.push(&shared);
    let got = get(&thinkpad, &shared);
    assert_eq!(got.files.len(), 150);
    assert_eq!(thinkpad.read("home/film/149.txt"), "scene 149");
    assert!(thinkpad.uncommitted().is_empty());
    assert_eq!(thinkpad.repository.arriving().unwrap(), []);
}

#[test]
fn a_newer_doma_changes_folders_and_files_too() {
    let (shared, desktop, thinkpad) = with_notes();
    // What a newer Doma pushes.
    desktop.edit("doma.toml", "schema = 1", "schema = 2");
    desktop.edit(
        "doma.toml",
        "  \"~/Projects\",\n]",
        "]\ntemporary = [\"~/Projects\"]",
    );
    desktop.edit(
        "doma.toml",
        NOTES,
        &format!("{NOTES}\n\"~/new.txt\" = {{ include = true }}"),
    );
    desktop.write(STORED, "a week of work");
    desktop.write("home/new.txt", "new");
    desktop.git(&["add", "-A"]);
    desktop.git(&["commit", "--quiet", "-m", "Newer\n\nDoma-Computer: desktop"]);
    desktop.git(&["push", "--quiet", &shared.address(), "main"]);

    let got = thinkpad.get(&shared);
    assert_eq!(places(&got), [&Place::Put, &Place::Put]);
    assert_eq!(got.notes.len(), 2, "{:?}", got.notes);
    assert_eq!(
        got.notes[1],
        "desktop stopped keeping ~/Projects. This computer goes on keeping it."
    );
    assert_eq!(
        thinkpad.read("doma.toml"),
        desktop.read("doma.toml"),
        "an older Doma never edits a newer profile"
    );
    // The files wait like all others.
    thinkpad.write(STORED, home(&thinkpad));
    assert_eq!(thinkpad.repository.arriving().unwrap(), got.files);

    // This stands for the newer Doma that arrives with these versions: it can read the profile.
    thinkpad.edit("doma.toml", "schema = 2", "schema = 1");
    let thinkpad = thinkpad.reopened();
    let own = thinkpad.read("hosts/thinkpad/doma.toml");
    assert!(own.contains("\"~/Projects\""), "{own}");
    assert_eq!(thinkpad.read(STORED), "a week of work");
    receive(&thinkpad, &thinkpad.repository.arriving().unwrap());
    assert_eq!(home(&thinkpad), "a week of work");
    assert_eq!(thinkpad.repository.arriving().unwrap(), []);
    // Only once: whoever stops keeping it here now means it.
    thinkpad.remove("hosts/thinkpad/doma.toml");
    thinkpad.uncommitted();
    assert!(!thinkpad.has("hosts/thinkpad/doma.toml"));
}

/// The web pages of Git hosts offer to add a README to a new repository.
#[test]
fn a_repository_with_nothing_but_a_readme() {
    for committed in [true, false] {
        let shared = Shared::new();
        let web = tempfile::tempdir().unwrap();
        git(
            web.path(),
            &["init", "--quiet", "--initial-branch=main", "."],
        );
        std::fs::write(web.path().join("README.md"), "# doma\n").unwrap();
        git(web.path(), &["add", "."]);
        git(web.path(), &["commit", "--quiet", "-m", "Initial commit"]);
        git(web.path(), &["push", "--quiet", &shared.address(), "main"]);

        let desktop = match committed {
            true => Computer::with_profile("desktop"),
            false => {
                let desktop = Computer::empty("desktop");
                desktop.write("doma.toml", common::PROFILE);
                desktop.write("assets/default.jpg", "a picture");
                desktop
            }
        };
        if committed {
            assert_eq!(desktop.push(&shared), doma_history::Pushed::NeedsChanges);
        }
        desktop.get(&shared);
        assert_eq!(desktop.read("README.md"), "# doma\n");
        if !committed {
            desktop.commit("Start");
        }
        assert!(desktop.uncommitted().is_empty());
        desktop.push(&shared);
        let thinkpad = Computer::joining("thinkpad", &shared);
        assert_eq!(thinkpad.files(), desktop.files());
    }

    // A profile that somebody removed is something else.
    let (shared, desktop, thinkpad) = two_computers();
    desktop.git(&["rm", "--quiet", "doma.toml"]);
    desktop.git(&["commit", "--quiet", "-m", "By hand"]);
    desktop.git(&["push", "--quiet", &shared.address(), "main"]);
    thinkpad.look(&shared);
    let refused = thinkpad.repository.get_changes(&[], &NoKey).unwrap_err();
    assert_eq!(refused.code(), "invalid-profile");
    let said = refused.to_string();
    assert!(
        said.contains("doma.toml: not found in the profile."),
        "{said}"
    );
}

#[test]
fn the_file_that_lost_a_question_is_an_earlier_version() {
    let (shared, desktop, thinkpad) = with_notes();
    save(&thinkpad, "from the thinkpad");
    thinkpad.commit("Thinkpad's notes");
    thinkpad.push(&shared);
    save(&desktop, "from the desktop");
    desktop.commit("Desktop's notes");
    let question = desktop.questions(&shared).remove(0);
    desktop.answer(&[(&question.id, "here")]);
    let earlier = |computer: &Computer| -> Vec<String> {
        let found = computer.repository.file_versions("~/notes.txt").unwrap();
        found.into_iter().map(|v| v.version.message).collect()
    };
    let mut found = earlier(&desktop);
    found.sort();
    assert_eq!(found, ["Desktop's notes", "Notes", "Thinkpad's notes"]);

    // And so is an edit that was undone before it was committed.
    save(&desktop, "not good");
    desktop.repository.undo(&[]).unwrap();
    assert_eq!(
        earlier(&desktop)[0],
        "Before you undid \"~/notes.txt changed\""
    );
    let undone = desktop
        .repository
        .file_versions("~/notes.txt")
        .unwrap()
        .remove(0);
    assert!(undone.version.local);
    let text = desktop
        .repository
        .read(&undone.version.id, &undone.stored)
        .unwrap();
    assert_eq!(text.as_deref(), Some(&b"not good"[..]));
}
