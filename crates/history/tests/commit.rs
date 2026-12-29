//! What isn't committed, and making versions of it (docs/DESIGN.md, "Your changes", and docs/TESTING.md, test 22).

mod common;

use common::{Computer, PROFILE, STUDIO};
use doma_history::Error;
use std::os::unix::fs::{PermissionsExt, symlink};

fn studio() -> Computer {
    let computer = Computer::with_profile("desktop");
    computer.write("doma.toml", STUDIO);
    computer.write("assets/harbor.jpg", "a harbor");
    computer
}

#[test]
fn every_click_is_one_change_in_plain_words() {
    let computer = studio();
    let changes = computer.uncommitted();
    let said: Vec<&str> = changes.iter().map(|c| c.difference.text.as_str()).collect();
    assert_eq!(
        said,
        [
            "Blender installed",
            "Super + B opens Blender",
            "Wallpaper: harbor.jpg"
        ]
    );
    // The picture belongs to the click that chose it.
    assert_eq!(changes[2].files, ["assets/harbor.jpg", "doma.toml"]);
    assert_eq!(changes[0].files, ["doma.toml"]);
}

#[test]
fn three_clicks_become_one_commit() {
    let computer = studio();
    let version = computer.commit("Set up my animation studio");
    assert_eq!(computer.head(), version);
    assert!(computer.uncommitted().is_empty());
    assert_eq!(computer.git(&["show", "HEAD:doma.toml"]) + "\n", STUDIO);
    assert_eq!(
        computer.git(&["show", "HEAD:assets/harbor.jpg"]),
        "a harbor"
    );
    let stat = computer.git(&["show", "--numstat", "--format=", "HEAD", "--", "doma.toml"]);
    assert_eq!(
        stat, "6\t1\tdoma.toml",
        "only the lines of the three clicks"
    );
    let latest = &computer.versions()[0];
    assert_eq!(latest.message, "Set up my animation studio");
    assert_eq!(latest.computer, "desktop");
    assert!(latest.current && !latest.local);
}

#[test]
fn picked_changes_share_a_file_with_others() {
    let computer = studio();
    let blender = computer.change("Blender installed");
    computer.repository.commit("Blender", &[blender]).unwrap();
    // One line of the file is in the version. The picture isn't, because nothing in it needs it yet.
    let committed = computer.git(&["show", "HEAD:doma.toml"]) + "\n";
    assert_eq!(
        committed,
        PROFILE.replace("  \"firefox\",\n", "  \"firefox\",\n  \"blender\",\n")
    );
    let files = computer.git(&["ls-tree", "-r", "--name-only", "HEAD"]);
    assert_eq!(files, "assets/default.jpg\ndoma.toml\nflake.lock");
    // The folder is as it was, and the others are still waiting.
    assert_eq!(computer.read("doma.toml"), STUDIO);
    assert_eq!(
        computer.said(),
        ["Super + B opens Blender", "Wallpaper: harbor.jpg"]
    );

    let wallpaper = computer.change("Wallpaper");
    computer
        .repository
        .commit("Wallpaper", &[wallpaper])
        .unwrap();
    assert_eq!(
        computer.git(&["show", "HEAD:assets/harbor.jpg"]),
        "a harbor"
    );
    computer.commit("Shortcut");
    assert_eq!(computer.git(&["show", "HEAD:doma.toml"]) + "\n", STUDIO);
    assert!(computer.uncommitted().is_empty());
}

#[test]
fn ids_stay_while_other_things_change() {
    let computer = studio();
    let blender = computer.change("Blender installed");
    let shortcut = computer.change("opens Blender");
    computer.edit(
        "doma.toml",
        "\"blender\",\n]",
        "\"blender\",\n  \"krita\",\n]",
    );
    assert_eq!(computer.change("Blender installed"), blender);
    computer.edit("doma.toml", "open = \"blender\"", "open = \"krita\"");
    assert_eq!(computer.change("opens Krita"), shortcut, "the same keys");
    let krita = computer.change("Krita installed");
    computer
        .repository
        .commit("Krita", std::slice::from_ref(&krita))
        .unwrap();
    assert_eq!(computer.change("Blender installed"), blender);
    let gone = computer
        .repository
        .commit("Again", std::slice::from_ref(&krita));
    assert!(matches!(gone, Err(Error::NoSuchChange(id)) if id == krita));
}

#[test]
fn an_app_that_moves_to_one_computer_is_one_change() {
    let computer = Computer::with_profile("desktop");
    computer.write(
        "hosts/desktop/doma.toml",
        "[software]\napps = [\n  \"krita\",\n]\n",
    );
    computer.write("hosts/thinkpad/doma.toml", "[night-light]\non = true\n");
    computer.commit("Two computers");
    computer.edit("doma.toml", "  \"firefox\",\n", "");
    computer.edit(
        "hosts/desktop/doma.toml",
        "  \"krita\",\n",
        "  \"krita\",\n  \"firefox\",\n",
    );
    assert_eq!(computer.said(), ["Firefox removed on thinkpad"]);
    let changes = computer.uncommitted();
    assert_eq!(changes[0].files, ["doma.toml", "hosts/desktop/doma.toml"]);
    computer
        .repository
        .commit("", &[changes[0].id.clone()])
        .unwrap();
    assert!(computer.uncommitted().is_empty());
    assert_eq!(
        computer.versions()[0].message,
        "Firefox removed on thinkpad"
    );
}

#[test]
fn one_computers_own_value_is_a_change_of_its_own() {
    let computer = Computer::with_profile("desktop");
    computer.write(
        "hosts/desktop/doma.toml",
        "[software]\napps = [\n  \"krita\",\n]\n",
    );
    computer.write(
        "hosts/thinkpad/doma.toml",
        "[software]\napps = [\n  \"foot\",\n]\n",
    );
    computer.commit("Two computers");
    computer.write("assets/harbor.jpg", "a harbor");
    computer.write("hosts/thinkpad/assets/small.jpg", "a small one");
    computer.edit("doma.toml", "assets/default.jpg", "assets/harbor.jpg");
    computer.write(
        "hosts/thinkpad/doma.toml",
        "[software]\napps = [\n  \"foot\",\n]\n\n[appearance]\nwallpaper = { file = \"assets/small.jpg\", fit = \"fill\" }\n",
    );
    assert_eq!(
        computer.said(),
        [
            "Wallpaper on desktop: harbor.jpg",
            "Wallpaper on thinkpad: small.jpg"
        ]
    );
    let small = computer.change("small.jpg");
    computer.repository.commit("Small", &[small]).unwrap();
    assert_eq!(
        computer.git(&["show", "HEAD:hosts/thinkpad/assets/small.jpg"]),
        "a small one"
    );
    assert_eq!(computer.uncommitted().len(), 1);
}

#[test]
fn a_comment_is_a_change_too() {
    let computer = Computer::with_profile("desktop");
    computer.edit(
        "doma.toml",
        "# The profile of the tests.",
        "# My own words.",
    );
    assert_eq!(computer.said(), ["Comments and order in doma.toml"]);
    computer.commit("Words");
    assert!(computer.uncommitted().is_empty());
}

#[test]
fn a_setting_in_another_file_has_not_changed() {
    let computer = Computer::with_profile("desktop");
    computer.edit("doma.toml", "[services]\nprinting = true\n\n", "");
    computer.edit(
        "doma.toml",
        "build = \"1.0\"\n",
        "build = \"1.0\"\nimports = [\"more.toml\"]\n",
    );
    computer.write("more.toml", "[services]\nprinting = true\n");
    assert_eq!(
        computer.said(),
        ["Comments and order in doma.toml, more.toml"]
    );
    computer.commit("Two files");
    assert_eq!(
        computer.git(&["show", "HEAD:more.toml"]),
        "[services]\nprinting = true"
    );
}

#[test]
fn included_files_change_one_by_one() {
    let computer = Computer::with_profile("desktop");
    computer.write(
        "doma.toml",
        format!("{PROFILE}\n[files]\n\"~/film\" = {{ include = true }}\n\"~/.aws/credentials\" = {{ include = true, encrypted = true }}\n"),
    );
    computer.write("home/film/plan.txt", "a plan");
    computer.write("home/film/.hidden", "hidden");
    // A folder that is a repository itself, with rules of its own about what to leave out and how to store it.
    computer.write("home/film/.gitignore", "*.txt\n*\n");
    computer.write(
        "home/film/.gitattributes",
        "* text eol=crlf\n*.txt filter=evil\n",
    );
    computer.write("home/film/.git/config", "[core]\n");
    computer.write("home/film/windows.txt", "one\r\ntwo\r\n");
    computer.write(
        "secrets/home/.aws/credentials.age",
        "age-encryption.org/v1\n...",
    );
    let said = computer.said();
    assert_eq!(said.len(), 2, "each entry goes with its files: {said:?}");
    assert!(
        computer.uncommitted()[1]
            .files
            .contains(&"home/film/.hidden".into())
    );
    computer.commit("Film");
    let files = computer.git(&["ls-tree", "-r", "--name-only", "HEAD", "home", "secrets"]);
    assert_eq!(
        files,
        "home/film/.gitattributes\nhome/film/.gitignore\nhome/film/.hidden\nhome/film/plan.txt\nhome/film/windows.txt\nsecrets/home/.aws/credentials.age"
    );
    let blob = computer.git(&["cat-file", "-s", "HEAD:home/film/windows.txt"]);
    assert_eq!(blob, "10", "byte for byte");

    computer.write("home/film/plan.txt", "a better plan");
    computer.write("home/film/new.txt", "new");
    computer.remove("home/film/.hidden");
    computer.write(
        "secrets/home/.aws/credentials.age",
        "age-encryption.org/v1\nother",
    );
    let mut said = computer.said();
    said.sort();
    assert_eq!(
        said,
        [
            "~/.aws/credentials changed",
            "~/film/.hidden removed",
            "~/film/new.txt added",
            "~/film/plan.txt changed",
        ]
    );
    let plan = computer.change("plan.txt");
    computer.repository.commit("Plan", &[plan]).unwrap();
    assert_eq!(computer.uncommitted().len(), 3);
}

#[test]
fn a_value_that_makes_no_difference_has_a_name_too() {
    let computer = Computer::with_profile("desktop");
    // The default of both.
    computer.edit(
        "doma.toml",
        "[keep]",
        "[night-light]\non = false\nwarmth = 3400\n\n[keep]",
    );
    let mut said = computer.said();
    said.sort();
    assert_eq!(
        said,
        [
            "Night light: the same as before",
            "Warmth of the night light: the same as before"
        ]
    );
    // While nobody can read the profile, nobody can tell what it does.
    computer.edit("doma.toml", "warmth = 3400", "warmth = \"warm\"");
    let said = computer.said();
    assert!(said.contains(&"Night light changed".into()), "{said:?}");
}

#[test]
fn updates_displays_and_passwords_have_names() {
    let computer = Computer::with_profile("desktop");
    let display = "[[display]]\nname = \"DP-1\"\nx = 0\ny = 0\nwidth = 1920\nheight = 1080\nrefresh = 60000\n";
    let hardware = format!("platform = \"x86_64-linux\"\n\n{display}");
    computer.write("hosts/desktop/hardware.toml", &hardware);
    computer.edit(
        "doma.toml",
        "[keep]",
        "[[wifi]]\nname = \"Home\"\npassword = \"home\"\n\n[keep]",
    );
    computer.write("secrets/home.age", "encrypted");
    computer.commit("Hardware");

    computer.write("flake.lock", common::lock(200, 200));
    computer.write(
        "hosts/desktop/hardware.toml",
        hardware.replace("x = 0", "x = 1920"),
    );
    computer.write("secrets/home.age", "encrypted again");
    let mut said = computer.said();
    said.sort();
    assert_eq!(
        said,
        [
            "Display layout",
            "System update",
            "The Wi-Fi password for Home changed"
        ]
    );
    let display = computer.change("Display");
    computer.repository.commit("Displays", &[display]).unwrap();
    assert!(
        computer
            .git(&["show", "HEAD:hosts/desktop/hardware.toml"])
            .contains("x = 1920")
    );
}

#[test]
fn a_new_computer_is_one_change() {
    let computer = Computer::with_profile("desktop");
    computer.write("hosts/desktop/doma.toml", "[night-light]\non = true\n");
    computer.commit("One");
    computer.write("hosts/thinkpad/doma.toml", "[night-light]\non = false\n");
    computer.write(
        "hosts/thinkpad/hardware.toml",
        "platform = \"x86_64-linux\"\n",
    );
    assert_eq!(computer.said(), ["thinkpad is new in your setup"]);
    let id = computer.change("thinkpad");
    computer.repository.commit("", &[id]).unwrap();
    assert!(computer.uncommitted().is_empty());
}

#[test]
fn diff_shows_the_toml_itself() {
    let computer = studio();
    computer.write("secrets/token.age", "age-encryption.org/v1\nsecret bytes");
    let diff = computer.repository.diff(&[]).unwrap();
    for line in [
        "+  \"blender\",",
        "-wallpaper = { file = \"assets/default.jpg\", fit = \"fill\" }",
        "+keys = \"Super+B\"",
        "+a harbor",
    ] {
        assert!(diff.lines().any(|l| l == line), "{line} in\n{diff}");
    }
    assert!(
        diff.contains("secrets/token.age"),
        "every secret that changed is named"
    );
    assert!(!diff.contains("secret bytes"));

    let shortcut = computer.change("opens Blender");
    let diff = computer.repository.diff(&[shortcut]).unwrap();
    assert!(diff.contains("+open = \"blender\""));
    assert!(
        !diff.contains("harbor") && !diff.contains("+  \"blender\""),
        "{diff}"
    );
    // Looking stores nothing.
    let objects = computer.git(&["count-objects"]);
    computer.repository.diff(&[]).unwrap();
    assert_eq!(computer.git(&["count-objects"]), objects);
}

#[test]
fn undo_takes_one_change_back_and_loses_nothing() {
    let computer = studio();
    let saved = computer
        .repository
        .undo(&[computer.change("Blender installed")])
        .unwrap();
    assert_eq!(
        computer.read("doma.toml"),
        STUDIO.replace("  \"blender\",\n", "")
    );
    assert_eq!(
        computer.said(),
        ["Super + B opens Blender", "Wallpaper: harbor.jpg"]
    );
    let versions = computer.versions();
    let local = versions.iter().find(|v| v.id == saved).unwrap();
    assert!(local.local);

    computer.repository.undo(&[]).unwrap();
    assert_eq!(computer.read("doma.toml"), PROFILE);
    assert!(!computer.has("assets/harbor.jpg"));
}

#[test]
fn a_broken_profile_is_listed_but_not_committed() {
    let computer = Computer::with_profile("desktop");
    computer.edit("doma.toml", "wallpaper =", "wallpapper =");
    assert!(!computer.uncommitted().is_empty());
    let refused = computer.repository.commit("Typo", &[]).unwrap_err();
    assert_eq!(refused.code(), "invalid-profile");
    assert!(refused.to_string().contains("doma.toml:7"), "{refused}");
    computer.write("doma.toml", "this isn't = = toml");
    assert_eq!(computer.said().len(), 1);
}

#[test]
fn the_owners_own_git_is_left_alone() {
    let computer = studio();
    computer.write("notes.txt", "mine");
    computer.git(&["add", "notes.txt"]);
    let blender = computer.change("Blender installed");
    computer.repository.commit("Blender", &[blender]).unwrap();
    let staged = computer.git(&["diff", "--cached", "--name-only"]);
    assert_eq!(
        staged, "notes.txt",
        "what they staged stays staged, and nothing waits to be undone"
    );
}

#[test]
fn hooks_filters_and_settings_have_no_effect() {
    let computer = studio();
    let trap = computer.dir.path().join("trapped");
    let script = format!("#!/bin/sh\ntouch {}\n", trap.display());
    for hook in [
        "pre-commit",
        "commit-msg",
        "post-commit",
        "reference-transaction",
        "post-index-change",
    ] {
        computer.write(&format!(".git/hooks/{hook}"), &script);
        let path = computer.folder().join(".git/hooks").join(hook);
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let hook = computer.folder().join(".git/hooks/pre-commit");
    let hook = hook.to_str().unwrap();
    for (name, value) in [
        ("core.fsmonitor", hook),
        ("filter.evil.clean", hook),
        ("diff.external", hook),
        ("core.hooksPath", ".git/hooks"),
        ("commit.gpgSign", "true"),
        ("core.pager", hook),
        ("core.autocrlf", "true"),
    ] {
        computer.git(&["config", name, value]);
    }
    computer.write(".gitattributes", "* filter=evil diff=evil\n");
    computer.write("assets/crlf.txt", "a\r\nb\r\n");
    computer.uncommitted();
    computer.repository.diff(&[]).unwrap();
    computer.commit("Trapped?");
    assert!(!trap.exists());
    assert_eq!(
        computer.git(&["cat-file", "-s", "HEAD:assets/crlf.txt"]),
        "6"
    );
}

#[test]
fn names_can_be_anything() {
    let computer = Computer::with_profile("desktop");
    computer.edit(
        "doma.toml",
        "[keep]",
        "[files]\n\"~/odd\" = { include = true }\n\n[keep]",
    );
    let names = [
        "a\nb", "tab\t", "quote\"'", "-n", "50% #1", "*", "a\\b", "Grüße",
    ];
    for name in names {
        computer.write(&format!("home/odd/{name}"), name);
    }
    let raw: std::ffi::OsString = std::os::unix::ffi::OsStringExt::from_vec(b"bad\xff".to_vec());
    std::fs::write(computer.folder().join("home/odd").join(raw), "raw").unwrap();
    symlink("/etc/passwd", computer.folder().join("home/odd/link")).unwrap();
    computer.commit("Odd names");
    assert!(computer.uncommitted().is_empty());
    let listed = computer.git(&["ls-tree", "-r", "HEAD", "home/odd"]);
    assert_eq!(listed.lines().count(), names.len() + 2);
    assert!(
        listed
            .lines()
            .any(|l| l.starts_with("120000") && l.ends_with("home/odd/link"))
    );
    // A link is only a link.
    assert_eq!(computer.git(&["show", "HEAD:home/odd/link"]), "/etc/passwd");

    computer.write("home/odd/a\nb", "changed");
    let id = computer.uncommitted()[0].id.clone();
    computer.repository.commit("", &[id]).unwrap();
    assert!(computer.uncommitted().is_empty());
}

#[test]
fn left_overs_of_editors_and_ignored_files_stay_out() {
    let computer = Computer::with_profile("desktop");
    computer.write(".doma.toml.swp", "vim");
    computer.write("doma.toml~", "emacs");
    computer.write("secrets/.doma-draft-1", "a secret that isn't encrypted yet");
    assert!(computer.said().is_empty());
    computer.write(".gitignore", "notes/\n");
    computer.write("notes/a.txt", "a");
    assert_eq!(computer.said(), [".gitignore added"]);
}

#[test]
fn nothing_to_commit() {
    let computer = Computer::with_profile("desktop");
    assert!(matches!(
        computer.repository.commit("x", &[]),
        Err(Error::NothingToCommit)
    ));
    assert!(matches!(
        computer.repository.commit("x", &["feed".into()]),
        Err(Error::NothingToCommit)
    ));
}

#[test]
fn a_message_is_only_words() {
    let computer = Computer::with_profile("desktop");
    computer.edit("doma.toml", "printing = true", "printing = false");
    let message = "--amend\n\nDoma-Computer: somebody-else\n\0\x1b[31m# not a comment";
    computer.commit(message);
    let latest = &computer.versions()[0];
    assert_eq!(latest.computer, "desktop");
    assert_eq!(
        latest.message,
        "--amend\n\nDoma-Computer: somebody-else\n[31m# not a comment"
    );
    assert_eq!(computer.versions().len(), 2);
}

#[test]
fn a_new_profile_is_in_plain_words_too() {
    let computer = Computer::empty("desktop");
    assert!(computer.uncommitted().is_empty());
    computer.write("doma.toml", PROFILE);
    computer.write("assets/default.jpg", "a picture");
    let mut said = computer.said();
    said.sort();
    assert_eq!(
        said,
        [
            "A new profile",
            "Firefox installed",
            "Printing on",
            "Wallpaper: default.jpg",
            "~/Documents is kept",
            "~/Projects is kept",
        ]
    );
    // An app alone is no profile.
    let refused = computer
        .repository
        .commit("x", &[computer.change("Firefox")]);
    assert!(matches!(refused, Err(Error::Needs(_))), "{refused:?}");
    let first = [computer.change("A new profile"), computer.change("Firefox")];
    computer.repository.commit("First", &first).unwrap();
    assert_eq!(computer.uncommitted().len(), 4);
}

#[test]
fn every_undo_has_a_name_of_its_own() {
    let computer = Computer::with_profile("desktop");
    for (old, new) in [
        ("printing = true", "printing = false"),
        ("  \"~/Projects\",\n", ""),
    ] {
        computer.edit("doma.toml", old, new);
        computer.repository.undo(&[]).unwrap();
        assert!(computer.uncommitted().is_empty());
    }
    let mut names = computer.messages();
    assert_eq!(names.pop().as_deref(), Some("Start"));
    names.sort();
    assert_eq!(
        names,
        [
            "Before you undid \"Printing off\"",
            "Before you undid \"~/Projects is kept without an entry\""
        ]
    );
}

#[test]
fn undo_before_the_first_version() {
    let computer = Computer::empty("desktop");
    computer.write("doma.toml", PROFILE);
    computer.write("assets/default.jpg", "a picture");
    let printing = computer.change("Printing");
    let saved = computer.repository.undo(&[printing]).unwrap();
    assert!(!computer.read("doma.toml").contains("printing"));
    let versions = computer.versions();
    assert_eq!(versions.len(), 1);
    assert!(versions[0].id == saved && versions[0].local);

    // Every change on the list can be named. This one is needed by all others.
    let profile = computer.change("A new profile");
    let refused = computer.repository.undo(&[profile]).unwrap_err();
    assert!(
        refused.to_string().contains("need another one"),
        "{refused}"
    );
    // Without any of them, there would be no profile at all.
    computer.repository.undo(&[]).unwrap_err();
    assert!(computer.has("doma.toml"));
    assert_eq!(computer.versions().len(), 1);
}

/// It is a file that no setting names, because an older Doma would refuse a setting that it doesn't know.
#[test]
fn a_photo_of_your_own_is_your_picture() {
    let computer = studio();
    computer.commit("Start");
    let account = "\n[account]\nname = \"ana\"\npicture = \"cat\"\n";
    let text = computer.read("doma.toml");
    computer.write("doma.toml", format!("{text}{account}"));
    computer.commit("Me");
    computer.write("assets/account-photo.png", "a photo");
    let changes = computer.uncommitted();
    assert_eq!(changes.len(), 1);
    let difference = &changes[0].difference;
    assert_eq!(difference.key, "account.picture");
    assert_eq!(difference.text, "Your picture: a photo of your own");
    computer.commit("My photo");

    computer.write("assets/account-photo.png", "another photo");
    assert_eq!(computer.said(), ["Your picture: another photo of your own"]);
    let change = computer.change("Your picture");
    computer.repository.undo(&[change]).unwrap();
    assert_eq!(computer.read("assets/account-photo.png"), "a photo");

    // The drawing from before, and then another one: one click, one change.
    computer.remove("assets/account-photo.png");
    assert_eq!(
        computer.said(),
        ["Your picture: no photo of your own any more"]
    );
    computer.edit("doma.toml", "\"cat\"", "\"duck\"");
    assert_eq!(computer.said(), ["Your picture: Duck"]);
    computer.commit("A duck");
    // Earlier versions still have it. The page says so.
    assert_eq!(
        computer.git(&["show", "HEAD~1:assets/account-photo.png"]),
        "a photo"
    );
}

#[test]
fn git_author_recovers_stale_config_locks_but_respects_a_running_git() {
    use doma_bus::types::GitAuthor;
    use std::process::{Command, Stdio};
    let computer = studio();
    let repo = &computer.repository;
    let author = GitAuthor {
        name: "Mira Vale".into(),
        email: "mira@example.org".into(),
    };
    let lock = ".git/config.lock";
    computer.write(lock, "in progress");
    assert!(matches!(repo.set_author(&author), Err(Error::Busy(_))));
    let age = |name: &str| {
        std::fs::File::open(computer.folder().join(name))
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH)
            .unwrap();
    };
    age(lock);
    // Its input pipe keeps Git in the repository until we close it, including if this test ends early.
    let mut git = Command::new("git")
        .args(["cat-file", "--batch"])
        .current_dir(computer.folder())
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let result = repo.set_author(&author);
    assert!(git.wait().unwrap().success());
    assert!(matches!(result, Err(Error::Busy(_))));
    assert_eq!(computer.read(lock), "in progress");
    assert!(repo.author().unwrap().missing());
    repo.set_author(&author).unwrap();
    assert_eq!(repo.author().unwrap(), author);
    let nested = ".git/config.lock.lock";
    computer.write(nested, "interrupted");
    age(nested);
    repo.set_author(&author).unwrap();
    assert!(!computer.has(nested));
    assert!(!computer.has(lock));
}

#[test]
fn automatic_commit_checks_contents_and_leaves_staged_and_unrelated_work() {
    let computer = studio();
    let edits = computer.repository.edits().unwrap();
    let wallpaper = edits.iter().find(|e| e.key.contains("wallpaper")).unwrap();
    computer.write("assets/harbor.jpg", "replaced by hand");
    assert!(matches!(
        computer
            .repository
            .commit_edits(std::slice::from_ref(wallpaper)),
        Err(Error::NothingToCommit)
    ));
    let app = edits
        .iter()
        .find(|e| e.key == "software.apps.blender")
        .unwrap();
    computer.write("notes.txt", "a draft");
    computer.git(&["add", "notes.txt"]);
    computer
        .repository
        .commit_edits(std::slice::from_ref(app))
        .unwrap();
    assert_eq!(
        computer.git(&["diff", "--cached", "--name-only"]),
        "notes.txt"
    );
    assert!(!computer.git(&["show", "HEAD:doma.toml"]).contains("harbor"));
    computer.git(&["add", "doma.toml"]);
    let changes = computer.repository.edits().unwrap();
    let picture: Vec<_> = changes
        .into_iter()
        .filter(|e| e.key.contains("wallpaper"))
        .collect();
    assert!(matches!(
        computer.repository.commit_edits(&picture),
        Err(Error::NothingToCommit)
    ));
    assert!(matches!(
        computer.repository.commit_edits(&[]),
        Err(Error::NothingToCommit)
    ));
}

#[test]
fn automatic_push_never_sends_unapproved_ancestors_or_a_newer_tip() {
    use common::Shared;
    use doma_history::Cancel;
    let remote = Shared::new();
    let computer = Computer::with_profile("desktop");
    let start = computer.head();
    computer.write("notes.txt", "a draft");
    let manual = computer.commit("Manual");
    computer.write("doma.toml", STUDIO);
    computer.write("assets/harbor.jpg", "harbor");
    let automatic = computer.commit("Click");
    let push = |ids: &[String]| {
        computer
            .repository
            .push_known(&remote.address(), &Cancel::new(), ids)
    };
    assert!(matches!(
        push(std::slice::from_ref(&automatic)),
        Err(Error::PushRefused(_))
    ));
    assert!(matches!(
        push(&[start.clone(), manual.clone()]),
        Err(Error::PushRefused(_))
    ));
    push(&[start, manual, automatic.clone()]).unwrap();
    assert_eq!(remote.git(&["rev-parse", "refs/heads/main"]), automatic);
}

#[test]
fn automatic_edits_refuse_new_comments_modes_and_previously_dirty_wallpaper() {
    let computer = Computer::with_profile("desktop");
    computer.write("assets/harbor.jpg", "private draft");
    let before = computer.repository.edits().unwrap();
    computer.write("doma.toml", STUDIO);
    let edits = computer.repository.edits().unwrap();
    let wallpaper = edits.iter().find(|e| e.key.contains("wallpaper")).unwrap();
    assert!(wallpaper.takes_file_from(&before));
    let pick = || {
        computer
            .repository
            .commit_edits(std::slice::from_ref(wallpaper))
    };
    computer.edit(
        "doma.toml",
        "fit = \"fill\" }",
        "fit = \"fill\" } # private note",
    );
    assert!(matches!(pick(), Err(Error::NothingToCommit)));
    computer.write("doma.toml", STUDIO);
    std::fs::set_permissions(
        computer.folder().join("doma.toml"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    assert!(matches!(pick(), Err(Error::NothingToCommit)));
    assert_eq!(computer.versions().len(), 1);
}
