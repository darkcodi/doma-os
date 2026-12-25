//! The home folder of the other desktop: the author's setup, the files they sent along, and the copy of yours.

use crate::error::{Error, Result, at};
use crate::folder::Folder;
use crate::profile;
use crate::yours::Yours;
use doma_snapshot::Snapshot;
use std::fs::File;
use std::path::{Path, PathBuf};

/// The folder in the home folder of the other desktop that holds the copy of your files.
pub const YOUR_FILES: &str = "Your files";

/// Fills the empty home folder. Returns the name of the folder with the copy, relative to the home folder. Empty if
/// there is nothing to copy.
pub(crate) fn fill(
    into: &Path,
    author: Option<&Snapshot>,
    yours: &Yours,
    home: &Path,
) -> Result<PathBuf> {
    let folder = Folder::open(into).map_err(at(into))?;
    if let Some(author) = author {
        profile::write(author, &folder)?;
        author_files(author, into)?;
    }
    if yours.files().is_empty() {
        return Ok(PathBuf::new());
    }
    // The author may have a folder with this name.
    let mut copy = PathBuf::from(YOUR_FILES);
    let mut number = 2;
    while folder.look(&copy).is_ok() {
        copy = format!("{YOUR_FILES} {number}").into();
        number += 1;
    }
    let place = folder.make(&copy).map_err(at(into.join(&copy)))?;
    yours.copy(home, &place)?;
    Ok(copy)
}

/// Puts the files that came along with a profile into a home folder. Never replaces anything, and never leaves the
/// folder, whatever links came along.
pub fn author_files(author: &Snapshot, home: &Path) -> Result<()> {
    let folder = Folder::open(home).map_err(at(home))?;
    let files = author
        .along()
        .map_err(|error| Error::System(error.to_string()))?;
    for file in files {
        let path = Path::new(file.path.strip_prefix("~/").unwrap_or_default());
        let done = match &file.link {
            Some(target) => folder.put_link(path, target),
            None => File::open(&file.file).and_then(|from| folder.copy(path, &from)),
        };
        match done {
            Ok(()) => {}
            // Two of them want the same place, or one wants to be below a link. A desktop that lacks one file is
            // better than none.
            Err(error) => {
                tracing::warn!(path = file.path, %error, "a file that came along was left out");
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_profile::Profile;
    use doma_snapshot::{Computer, Options, Source, resolve_with};
    use std::os::unix::fs::symlink;

    const PROFILE: &str = r#"# Mira wrote this
schema = 1
name = "Mira's desktop"
build = "1.0"
imports = ["parts/shortcuts.toml"]

[appearance]
wallpaper = { file = "assets/harbor.jpg" }

[files]
"~/notes" = { include = true }
"~/notes/private.txt" = { include = false }
"#;
    const SHORTCUTS: &str = "[[shortcut]]\nkeys = \"Super+B\"\nopen = \"firefox\" # mine\n";

    /// Somebody's profile, in a folder with other things in it.
    struct Author(tempfile::TempDir);

    impl Author {
        fn new() -> Author {
            let author = Author(tempfile::tempdir().unwrap());
            author.put("profile/doma.toml", PROFILE);
            author.put("profile/parts/shortcuts.toml", SHORTCUTS);
            author.put("profile/assets/harbor.jpg", "a harbor");
            author.put("profile/home/notes/a.txt", "a note");
            author.put("profile/home/notes/private.txt", "private");
            author.put("profile/bank.pdf", "private");
            author.put("profile/assets/family.jpg", "private");
            author
        }

        fn put(&self, path: &str, text: &str) {
            let path = self.0.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }

        fn snapshot(&self, computer: Option<&str>) -> Snapshot {
            let source = Source::Folder {
                path: self.0.path().join("profile"),
                entry: None,
            };
            let options = Options {
                computer: computer.map_or(Computer::Ask, Computer::Named),
                along: Some(true),
                ..Options::default()
            };
            resolve_with(&source, &self.0.path().join("store"), &options).unwrap()
        }

        /// What the other desktop finds.
        fn home(&self, snapshot: &Snapshot) -> PathBuf {
            let home = self.0.path().join("inside");
            std::fs::create_dir(&home).unwrap();
            fill(
                &home,
                Some(snapshot),
                &Yours::default(),
                Path::new("/nowhere"),
            )
            .unwrap();
            home
        }
    }

    fn files(folder: &Path) -> Vec<String> {
        let mut found = Vec::new();
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if path.is_dir() && !path.is_symlink() {
                found.extend(
                    files(&path)
                        .into_iter()
                        .map(|inner| format!("{name}/{inner}")),
                );
            } else {
                found.push(name);
            }
        }
        found.sort();
        found
    }

    #[test]
    fn the_authors_setup_and_files_and_nothing_else_from_that_folder() {
        let author = Author::new();
        let snapshot = author.snapshot(None);
        let home = author.home(&snapshot);
        assert_eq!(
            files(&home),
            [
                ".config/doma/assets/harbor.jpg",
                ".config/doma/doma.toml",
                ".config/doma/parts/shortcuts.toml",
                "notes/a.txt",
            ]
        );
        // With every comment.
        let text = std::fs::read_to_string(home.join(".config/doma/doma.toml")).unwrap();
        assert_eq!(text, PROFILE);
        let inside = Profile::load(&home.join(".config/doma"), None).unwrap();
        assert_eq!(inside.setup(None).unwrap(), snapshot.setup);
    }

    #[test]
    fn what_was_opened_is_what_is_tried() {
        let author = Author::new();
        let snapshot = author.snapshot(None);
        author.put("profile/doma.toml", &PROFILE.replace("harbor", "family"));
        let home = author.home(&snapshot);
        let inside = Profile::load(&home.join(".config/doma"), None).unwrap();
        assert_eq!(inside.setup(None).unwrap(), snapshot.setup);
        let picture = std::fs::read(home.join(".config/doma/assets/harbor.jpg")).unwrap();
        assert_eq!(picture, b"a harbor");
    }

    #[test]
    fn a_picture_that_was_replaced_since_is_still_the_one_that_was_opened() {
        let author = Author::new();
        let snapshot = author.snapshot(None);
        author.put("profile/assets/harbor.jpg", "another picture");
        author.put("profile/home/notes/a.txt", "another note");
        let home = author.home(&snapshot);
        let read = |path: &str| std::fs::read_to_string(home.join(path)).unwrap();
        assert_eq!(read(".config/doma/assets/harbor.jpg"), "a harbor");
        assert_eq!(read("notes/a.txt"), "a note");
    }

    #[test]
    fn other_computers_of_the_author_stay_behind() {
        let author = Author::new();
        author.put(
            "profile/hosts/desktop/doma.toml",
            "[appearance]\nwallpaper = { file = \"assets/own.jpg\" }\n",
        );
        author.put("profile/hosts/desktop/assets/own.jpg", "only here");
        author.put(
            "profile/hosts/thinkpad/doma.toml",
            "[software]\napps = [\"krita\"]\n",
        );
        let snapshot = author.snapshot(Some("desktop"));
        let home = author.home(&snapshot);
        let found = files(&home.join(".config/doma"));
        assert_eq!(found.len(), 2, "{found:?}");
        let text = std::fs::read_to_string(home.join(".config/doma/doma.toml")).unwrap();
        assert!(
            !text.contains("krita") && !text.contains("thinkpad"),
            "{text}"
        );
        let inside = Profile::load(&home.join(".config/doma"), None).unwrap();
        assert_eq!(inside.setup(None).unwrap(), snapshot.setup);
    }

    #[test]
    fn a_link_that_came_along_leads_no_file_out() {
        let author = Author::new();
        author.put("profile/hosts/desktop/doma.toml", "");
        author.put("profile/home/notes/x/authorized_keys", "theirs");
        let home = author.0.path().join("profile/hosts/desktop/home/notes");
        std::fs::create_dir_all(&home).unwrap();
        let mine = author.0.path().join("mine");
        std::fs::create_dir(&mine).unwrap();
        symlink(&mine, home.join("x")).unwrap();

        let snapshot = author.snapshot(Some("desktop"));
        assert_eq!(snapshot.along().unwrap().len(), 3);
        let home = author.home(&snapshot);
        assert!(home.join("notes/a.txt").exists());
        assert_eq!(files(&mine), [""; 0]);
    }

    #[test]
    fn the_copy_of_your_files_has_a_folder_of_its_own() {
        let author = Author::new();
        author.put(
            "profile/doma.toml",
            &PROFILE.replace("~/notes\"", "~/Your files\""),
        );
        author.put("profile/home/Your files/theirs.txt", "theirs");
        let snapshot = author.snapshot(None);
        author.put("me/a.txt", "mine");
        let me = author.0.path().join("me");
        let rule = doma_profile::FileRule {
            include: true,
            encrypted: false,
        };
        let yours = Yours::look(&me, &[("~/a.txt".into(), rule)].into(), &[]).unwrap();
        let home = author.0.path().join("inside");
        std::fs::create_dir(&home).unwrap();
        let copy = fill(&home, Some(&snapshot), &yours, &me).unwrap();
        assert_eq!(copy, Path::new("Your files 2"));
        assert_eq!(
            std::fs::read(home.join("Your files 2/a.txt")).unwrap(),
            b"mine"
        );
        assert_eq!(
            std::fs::read(home.join("Your files/theirs.txt")).unwrap(),
            b"theirs"
        );
    }
}
