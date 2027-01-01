//! A link in the repository or in Git's folder leads nowhere, also one that comes between two steps. Whoever calls this crate may open files
//! that the maker of the link can't (docs/PROTECTED        repository.visit(start).map(|_| ())FILES.md).
//!
//! `git` runs without such rights, so it doesn't count here what it does: it never gets to see the links that come in between.

mod common;

use common::{Computer, Shared, files_in, git};
use doma_bus::types::GitAuthor;
use doma_history::{Error, NoKey, Options, Repository};
use std::collections::BTreeMap;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A folder with what a careless step would read, empty, replace or remove.
struct Outside {
    folder: PathBuf,
    before: BTreeMap<PathBuf, Vec<u8>>,
}

const PRIVATE: &str = "[private]\nkey = \"made up\"\n";

impl Outside {
    fn new(dir: &Path) -> Outside {
        let folder = dir.join("outside");
        for name in [
            "1",
            "config",
            "doma.toml",
            "default.jpg",
            "exclude",
            "index.lock",
            "lock",
            "step.json",
            "temporary/file",
            "aside/1",
            "store-1/objects/file",
            "assets/default.jpg",
            "doma/temporary/file",
            "info/exclude",
        ] {
            let path = folder.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, PRIVATE).unwrap();
        }
        let before = files_in(&folder);
        Outside { folder, before }
    }

    #[track_caller]
    fn is_untouched(&self, when: &str) {
        assert_eq!(files_in(&self.folder), self.before, "{when}");
    }
}

fn options(git: &Path, folder: &Path) -> Options {
    Options {
        computer: Some("desktop".into()),
        home: Some(folder.join("../home")),
        git: git.into(),
        ..Options::default()
    }
}

fn author() -> GitAuthor {
    GitAuthor {
        name: "Sam".into(),
        email: "sam@example.org".into(),
    }
}

/// Another process writes it. One that this test starts in the same moment would have the file open for writing, too, and then nobody can run it.
fn script(path: &Path, text: &str) {
    let made = Command::new("sh")
        .args([
            "-c",
            "printf '#!/bin/sh\\n%s' \"$2\" > \"$1\" && chmod 755 \"$1\"",
            "sh",
        ])
        .arg(path)
        .arg(text)
        .status();
    assert!(made.unwrap().success());
}

/// A profile with two versions and something that nobody has committed.
fn changed() -> (Computer, String) {
    let computer = Computer::with_profile("desktop");
    let start = computer.head();
    computer.write("assets/harbor.jpg", "a harbor");
    computer.edit("doma.toml", "assets/default.jpg", "assets/harbor.jpg");
    computer.remove("assets/default.jpg");
    computer.commit("Harbor");
    computer.edit("doma.toml", "printing = true", "printing = false");
    computer.write("assets/more.jpg", "more");
    (computer, start)
}

/// Puts a link in the place of something. What was there goes to `aside`.
fn swap(place: &Path, to: &Path, aside: &Path) {
    if place.symlink_metadata().is_ok() {
        std::fs::rename(place, aside).unwrap();
    }
    symlink(to, place).unwrap();
}

fn swap_back(place: &Path, aside: &Path) {
    if place
        .symlink_metadata()
        .is_ok_and(|about| about.is_symlink())
    {
        std::fs::remove_file(place).unwrap();
    }
    if aside.symlink_metadata().is_ok() && place.symlink_metadata().is_err() {
        std::fs::rename(aside, place).unwrap();
    }
}

#[test]
fn a_link_in_gits_folder_leads_nowhere() {
    // The place, and what the link there leads to.
    for (name, to) in [
        (".git/doma", ""),
        (".git/doma/temporary", ""),
        (".git/doma/aside", ""),
        (".git/doma/lock", "new"),
        (".git/doma/network", "new"),
        (".git/doma/step.json", "step.json"),
        (".git/doma/step.json.new", "step.json"),
        (".git/doma/arriving.json.new", "step.json"),
        (".git/info", "info"),
        (".git/info/exclude", "new"),
        (".git/info/attributes", "exclude"),
        (".git/config", "config"),
        (".git/config.lock", "new"),
    ] {
        let shared = Shared::new();
        let (computer, start) = changed();
        let outside = Outside::new(computer.dir.path());
        let (place, aside) = (
            computer.folder().join(name),
            computer.dir.path().join("real"),
        );
        swap(&place, &outside.folder.join(to), &aside);

        let plain = || options("git".as_ref(), &computer.folder());
        let _ = Repository::open(&computer.folder(), plain());
        // One that is open for longer.
        let repository = &computer.repository;
        let _ = repository.uncommitted();
        let _ = repository.set_author(&author());
        let _ = repository.undo(&[]);
        let _ = repository.visit(&start);
        let _ = repository.end_visit();
        let _ = repository.push(&shared.address(), &doma_history::Cancel::new());
        outside.is_untouched(name);

        swap_back(&place, &aside);
        let repository = Repository::open(&computer.folder(), plain()).unwrap();
        repository.uncommitted().unwrap();
        repository.set_author(&author()).unwrap();
        assert_eq!(repository.author().unwrap(), author(), "{name}");
        outside.is_untouched(name);
    }
}

#[test]
fn the_settings_of_git_are_a_file_of_its_own() {
    let (computer, _) = changed();
    let dir = computer.dir.path();
    let outside = Outside::new(dir);
    let (config, seen) = (computer.folder().join(".git/config"), dir.join("seen"));
    swap(&config, &outside.folder.join("config"), &dir.join("real"));
    // Everybody can read the draft while Git changes it.
    let slow = dir.join("git-that-shows");
    let text = "for one in \"$@\"; do case $one in */config.lock) cat \"$one\" >> SEEN;; esac; done\nexec git \"$@\"\n";
    script(&slow, &text.replace("SEEN", &seen.display().to_string()));
    let repository =
        Repository::open(&computer.folder(), options(&slow, &computer.folder())).unwrap();
    let refused = repository.set_author(&author());
    assert!(
        matches!(&refused, Err(Error::InTheWay(path)) if *path == config),
        "{refused:?}"
    );
    assert!(!seen.exists());
    assert!(!computer.has(".git/config.lock"));

    swap_back(&config, &dir.join("real"));
    repository.set_author(&author()).unwrap();
    assert!(!std::fs::read_to_string(&seen).unwrap().contains("private"));
    outside.is_untouched("afterwards");
}

/// Does `what` again and again, each time with a link for a moment longer after `git` ran: from the end of its first run to the beginning of
/// the second one, then between the next two, and so on.
fn a_link_between_two_steps(what: impl Fn(&Repository, &str) -> Result<(), Error> + Sync) {
    let (computer, start) = changed();
    let places = [
        "",
        ".git",
        ".git/doma",
        ".git/doma/temporary",
        ".git/doma/aside",
        ".git/info",
        "assets",
    ];
    std::thread::scope(|scope| {
        for name in places {
            let (what, computer, start) = (&what, &computer, &start);
            scope.spawn(move || {
                for stop in 1.. {
                    let when = format!("{name:?} is a link after {stop} runs of git");
                    let dir = tempfile::tempdir().unwrap();
                    let dir = dir.path();
                    let folder = dir.join("doma");
                    let copied = Command::new("cp")
                        .arg("-a")
                        .args([&computer.folder(), &folder])
                        .status();
                    assert!(copied.unwrap().success());
                    std::fs::create_dir(dir.join("home")).unwrap();
                    let outside = Outside::new(dir);
                    let place = folder.join(name);
                    let place = place.to_str().unwrap().trim_end_matches('/');
                    std::fs::write(dir.join("count"), "0").unwrap();
                    let text = format!(
                        "n=$(($(cat DIR/count) + 1))\necho $n > DIR/count\n\
                         if [ -L {place} ]; then rm {place}; [ ! -e DIR/real ] || mv DIR/real {place}; fi\n\
                         git \"$@\"\ncode=$?\n\
                         if [ $n = {stop} ]; then mv {place} DIR/real 2> /dev/null; ln -s DIR/outside {place}; fi\n\
                         exit $code\n"
                    );
                    let slow = dir.join("git-that-swaps");
                    script(&slow, &text.replace("DIR", &dir.display().to_string()));

                    let done = Repository::open(&folder, options(&slow, &folder))
                        .and_then(|repository| what(&repository, start));
                    outside.is_untouched(&when);
                    swap_back(place.as_ref(), &dir.join("real"));
                    let repository =
                        Repository::open(&folder, options("git".as_ref(), &folder)).unwrap();
                    repository.uncommitted().unwrap();
                    git(&folder, &["fsck", "--strict", "--no-dangling"]);
                    outside.is_untouched(&when);
                    let runs: u32 = std::fs::read_to_string(dir.join("count"))
                        .unwrap()
                        .trim()
                        .parse()
                        .unwrap();
                    if runs < stop {
                        done.unwrap();
                        assert!(stop > 5, "only {runs} runs of git");
                        break;
                    }
                }
            });
        }
    });
}

#[test]
fn a_link_that_comes_during_an_undo_leads_nowhere() {
    a_link_between_two_steps(|repository, _| repository.undo(&[]).map(|_| ()));
}

#[test]
fn a_link_that_comes_during_a_visit_leads_nowhere() {
    a_link_between_two_steps(|repository, start| repository.visit(start).map(|_| ()));
}

/// The owner may keep the profile somewhere else, and Git's files as well.
#[test]
fn links_of_the_owner_go_on_working() {
    let (computer, start) = changed();
    let (dir, folder) = (computer.dir.path(), computer.folder());
    let real = dir.join("dotfiles");
    std::fs::rename(&folder, &real).unwrap();
    symlink("dotfiles", &folder).unwrap();
    std::fs::rename(real.join(".git"), dir.join("gits")).unwrap();
    let gits = real.join(".git");
    symlink("../gits", &gits).unwrap();
    computer.write("home/note.txt", "a note");
    symlink("note.txt", real.join("home/link")).unwrap();

    let repository = Repository::open(&folder, options("git".as_ref(), &folder)).unwrap();
    assert_eq!(repository.folder(), folder);
    repository.set_author(&author()).unwrap();
    repository.commit("With links", &[]).unwrap();
    repository.visit(&start).unwrap();
    repository.end_visit().unwrap();
    repository.get_changes(&[], &NoKey).unwrap();
    assert_eq!(
        std::fs::read_link(real.join("home/link")).unwrap(),
        Path::new("note.txt")
    );
    assert!(repository.uncommitted().unwrap().is_empty());

    // Git itself writes such a file in place of the folder.
    std::fs::remove_file(&gits).unwrap();
    std::fs::write(&gits, "gitdir: ../gits\n").unwrap();
    computer.write("home/note.txt", "another note");
    repository.commit("With a file", &[]).unwrap();
    let repository = Repository::open(&folder, options("git".as_ref(), &folder)).unwrap();
    repository.visit(&start).unwrap();
    repository.end_visit().unwrap();
    assert!(repository.uncommitted().unwrap().is_empty());
}
