//! Which files of yours the other desktop can read: a copy of those you included without encryption, and no others
//! (docs/PROFILES.md, "Files in your repository").
//!
//! Nothing is taken away from a copy of the home folder. It starts empty, and a file gets in only if the closest entry
//! above it says so. So a mistake here leaves something out, and lets nothing in.

use crate::error::{Error, Result, at};
use crate::folder::Folder;
use doma_profile::{FileRule, file_rule};
use rustix::fs::{FileType, Stat};
use rustix::io::Errno;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// What would be copied, before anything is.
#[derive(Debug, Clone, Default)]
pub struct Yours {
    files: Vec<PathBuf>,
    /// Entries of the profile whose file isn't there any more, sorted. The owner has to see them before anything is
    /// tried.
    pub gone: Vec<Gone>,
    /// What an entry includes but nobody can copy, such as a file that Doma may not read.
    pub left_out: Vec<String>,
    /// Entries that keep something out, and whose file is there.
    guards: Vec<PathBuf>,
}

/// An entry of the profile without a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gone {
    /// As it is in the profile, such as `~/Projects/film/contract.pdf`.
    pub path: String,
    /// It keeps the file out of a preview, because the file is excluded or encrypted. If somebody renamed the file
    /// with a program other than Explorer, nothing keeps it out any more, and it may be in a folder that is included.
    pub private: bool,
}

impl Yours {
    /// Looks at what the rules include. `rules` are those the owner has now, also while another version is visited:
    /// entries don't travel in time.
    ///
    /// `own` are Doma's own folders, the profile repository and its state. They never go along, whatever they are
    /// called and wherever they are.
    pub fn look(home: &Path, rules: &BTreeMap<String, FileRule>, own: &[PathBuf]) -> Result<Yours> {
        let folder = Folder::open(home).map_err(at(home))?;
        let own = own
            .iter()
            .filter_map(|path| rustix::fs::stat(path).ok())
            .map(|stat| identity(&stat))
            .collect();
        let mut found = Yours::default();
        let mut files = BTreeSet::new();
        for (entry, rule) in rules {
            let private = !rule.include || rule.encrypted;
            // A checked profile has no path that isn't below the home folder.
            let Some(path) = entry.strip_prefix("~/").map(Path::new) else {
                continue;
            };
            match folder.look(path) {
                Ok(_) if private => found.guards.push(path.to_owned()),
                Ok(_) => {}
                // Behind a link is another place, and an entry says nothing about that one.
                Err(Errno::NOENT | Errno::NOTDIR | Errno::LOOP) => {
                    found.gone.push(Gone {
                        path: entry.clone(),
                        private,
                    });
                    continue;
                }
                Err(error) if private => return Err(at(home.join(path))(error)),
                Err(_) => {
                    found.left_out.push(entry.clone());
                    continue;
                }
            }
            if !private {
                let walk = Walk {
                    folder: &folder,
                    rules,
                    own: &own,
                };
                walk.collect(path, &mut files, &mut found.left_out);
            }
        }
        found.files = files.into_iter().collect();
        found.left_out.sort();
        found.left_out.dedup();
        Ok(found)
    }

    /// The paths of all files and links that would be copied, relative to the home folder.
    pub fn files(&self) -> &[PathBuf] {
        &self.files
    }

    /// Refuses to go on while an entry that keeps something out has lost its file, unless the owner has seen it.
    pub fn check(&self, seen: &[String]) -> Result<()> {
        let lost: Vec<String> = self
            .gone
            .iter()
            .filter(|gone| gone.private && !seen.contains(&gone.path))
            .map(|gone| gone.path.clone())
            .collect();
        // With nothing to copy, nothing can slip in.
        if lost.is_empty() || self.files.is_empty() {
            return Ok(());
        }
        Err(Error::Gone(lost))
    }

    /// Makes the copy, in an empty folder.
    pub(crate) fn copy(&self, home: &Path, into: &Folder) -> Result<()> {
        let folder = Folder::open(home).map_err(at(home))?;
        for path in &self.files {
            let place = || at::<std::io::Error>(home.join(path));
            let stat = match folder.look(path) {
                Ok(stat) => stat,
                // Deleted a moment ago.
                Err(Errno::NOENT | Errno::NOTDIR) => continue,
                Err(error) => return Err(place()(error.into())),
            };
            if FileType::from_raw_mode(stat.st_mode) == FileType::Symlink {
                let target = folder.link(path).map_err(|e| place()(e.into()))?;
                into.put_link(path, &target).map_err(place())?;
            } else {
                let from = match folder.file(path) {
                    Ok(from) => from,
                    Err(Errno::NOENT | Errno::NOTDIR | Errno::LOOP | Errno::INVAL) => continue,
                    Err(error) => return Err(place()(error.into())),
                };
                into.copy(path, &from).map_err(place())?;
            }
        }
        // If one of these was renamed in the meantime, a file above may have been the one it keeps out.
        for guard in &self.guards {
            if folder.look(guard).is_err() {
                return Err(Error::KeepsChanging);
            }
        }
        Ok(())
    }
}

fn identity(stat: &Stat) -> (u64, u64) {
    (stat.st_dev, stat.st_ino)
}

struct Walk<'a> {
    folder: &'a Folder,
    rules: &'a BTreeMap<String, FileRule>,
    own: &'a BTreeSet<(u64, u64)>,
}

impl Walk<'_> {
    fn collect(&self, start: &Path, files: &mut BTreeSet<PathBuf>, left_out: &mut Vec<String>) {
        // An entry inside Doma's folders, or inside the history of a repository, is still in there.
        for above in start.ancestors() {
            if is_git(above) || self.is_own(above) {
                left_out.push(shown(start));
                return;
            }
        }
        let mut todo = vec![start.to_owned()];
        while let Some(path) = todo.pop() {
            if files.contains(&path) {
                continue;
            }
            let stat = match self.folder.look(&path) {
                Ok(stat) => stat,
                Err(Errno::NOENT | Errno::NOTDIR) => continue,
                Err(_) => {
                    left_out.push(shown(&path));
                    continue;
                }
            };
            match FileType::from_raw_mode(stat.st_mode) {
                FileType::Directory => {
                    // The history of a repository can hold what is excluded today.
                    if is_git(&path) || self.own.contains(&identity(&stat)) {
                        continue;
                    }
                    match self.folder.names(&path) {
                        Ok(names) => todo.extend(names.iter().map(|name| path.join(name))),
                        Err(_) if self.included(&path) => left_out.push(shown(&path)),
                        Err(_) => {}
                    }
                }
                FileType::Symlink if self.included(&path) => {
                    files.insert(path);
                }
                FileType::RegularFile if self.included(&path) && !is_git(&path) => {
                    match self.folder.file(&path) {
                        Ok(_) => _ = files.insert(path),
                        Err(_) => left_out.push(shown(&path)),
                    }
                }
                // Private, or a socket or pipe that some program left there.
                _ => {}
            }
        }
    }

    fn included(&self, path: &Path) -> bool {
        file_rule(self.rules, &shown(path)).is_some_and(|(_, rule)| rule.include && !rule.encrypted)
    }

    fn is_own(&self, path: &Path) -> bool {
        self.folder
            .look(path)
            .is_ok_and(|stat| self.own.contains(&identity(&stat)))
    }
}

/// A folder with history, or the file that names one.
fn is_git(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case(".git"))
}

/// A name that isn't text can't have an entry of its own, so it doesn't matter what stands for it here.
pub(crate) fn shown(path: &Path) -> String {
    format!("~/{}", path.display())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::symlink;

    /// A home folder, and the copy that a preview would get.
    struct Owner {
        folder: tempfile::TempDir,
        rules: BTreeMap<String, FileRule>,
        own: Vec<PathBuf>,
    }

    impl Owner {
        fn new() -> Owner {
            let folder = tempfile::tempdir().unwrap();
            std::fs::create_dir(folder.path().join("home")).unwrap();
            Owner {
                folder,
                rules: BTreeMap::new(),
                own: Vec::new(),
            }
        }

        fn home(&self) -> PathBuf {
            self.folder.path().join("home")
        }

        /// Every file says what it is, so that it is found wherever it ends up.
        fn file(&self, path: &str) {
            let place = self.home().join(path);
            std::fs::create_dir_all(place.parent().unwrap()).unwrap();
            std::fs::write(place, format!("content of {path}")).unwrap();
        }

        fn rule(&mut self, path: &str, include: bool, encrypted: bool) {
            self.rules
                .insert(path.into(), FileRule { include, encrypted });
        }

        fn look(&self) -> Yours {
            Yours::look(&self.home(), &self.rules, &self.own).unwrap()
        }

        fn copy(&self) -> Vec<(String, String)> {
            let yours = self.look();
            let copy = tempfile::tempdir_in(self.folder.path()).unwrap();
            yours
                .copy(&self.home(), &Folder::open(copy.path()).unwrap())
                .unwrap();
            read(copy.path(), copy.path())
        }

        fn copied(&self) -> Vec<String> {
            self.copy().into_iter().map(|(path, _)| path).collect()
        }
    }

    /// Everything in a folder: files with their content, and links with where they point.
    fn read(root: &Path, folder: &Path) -> Vec<(String, String)> {
        let mut found = Vec::new();
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let name = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            if path.is_symlink() {
                let target = std::fs::read_link(&path).unwrap();
                found.push((name, format!("-> {}", target.display())));
            } else if path.is_dir() {
                found.extend(read(root, &path));
            } else {
                found.push((name, std::fs::read_to_string(&path).unwrap()));
            }
        }
        found.sort();
        found
    }

    #[test]
    fn only_what_is_included_without_encryption() {
        let mut owner = Owner::new();
        for path in [
            "test.txt",
            "unlisted.txt",
            ".aws/credentials",
            ".ssh/id_ed25519",
            "Projects/film/script.txt",
            "Projects/film/.hidden/x",
            "Projects/film/contract.pdf",
            "Projects/film/private/a",
            "Projects/film/private/open/b",
            "Projects/film/budget.ods",
            "Projects/filmstrip/c",
            "Projects/other/d",
        ] {
            owner.file(path);
        }
        assert_eq!(owner.copied(), [""; 0]);
        owner.rule("~/test.txt", true, false);
        owner.rule("~/.aws/credentials", true, true);
        owner.rule("~/Projects/film", true, false);
        owner.rule("~/Projects/film/contract.pdf", false, false);
        owner.rule("~/Projects/film/private", false, false);
        owner.rule("~/Projects/film/private/open", true, false);
        owner.rule("~/Projects/film/budget.ods", true, true);
        assert_eq!(
            owner.copied(),
            [
                "Projects/film/.hidden/x",
                "Projects/film/private/open/b",
                "Projects/film/script.txt",
                "test.txt",
            ]
        );
        assert_eq!(owner.look().gone, []);
    }

    /// Acceptance test 27, as far as files go.
    #[test]
    fn a_renamed_file_stays_out() {
        let mut owner = Owner::new();
        owner.file("film/script.txt");
        owner.file("film/contract.pdf");
        owner.rule("~/film", true, false);
        owner.rule("~/film/contract.pdf", false, false);
        let rename = || {
            let film = owner.home().join("film");
            std::fs::rename(film.join("contract.pdf"), film.join("deal.pdf")).unwrap();
        };

        // Renamed with a program that doesn't know about the profile.
        rename();
        let yours = owner.look();
        let gone = Gone {
            path: "~/film/contract.pdf".into(),
            private: true,
        };
        assert_eq!(yours.gone, [gone]);
        let error = yours.check(&[]).unwrap_err();
        assert_eq!(error.code(), "needs-answer");
        assert!(error.to_string().contains("~/film/contract.pdf"), "{error}");
        yours.check(&["~/film/contract.pdf".into()]).unwrap();

        // Renamed in Explorer, which takes the entry along.
        let rule = owner.rules.remove("~/film/contract.pdf").unwrap();
        owner.rules.insert("~/film/deal.pdf".into(), rule);
        owner.look().check(&[]).unwrap();
        assert_eq!(owner.copied(), ["film/script.txt"]);
    }

    #[test]
    fn an_entry_that_only_includes_can_be_gone() {
        let mut owner = Owner::new();
        owner.file("a");
        owner.rule("~/a", true, false);
        owner.rule("~/b", true, false);
        let yours = owner.look();
        assert_eq!(yours.gone.len(), 1);
        assert!(!yours.gone[0].private);
        yours.check(&[]).unwrap();

        // Without any copy, a lost one can't be in it.
        owner.rules.clear();
        owner.rule("~/c", true, true);
        owner.look().check(&[]).unwrap();
    }

    #[test]
    fn a_file_renamed_during_the_copy_stops_it() {
        let mut owner = Owner::new();
        owner.file("film/script.txt");
        owner.file("film/contract.pdf");
        owner.rule("~/film", true, false);
        owner.rule("~/film/contract.pdf", false, false);
        let yours = owner.look();
        let film = owner.home().join("film");
        std::fs::rename(film.join("contract.pdf"), film.join("script.txt")).unwrap();
        let copy = tempfile::tempdir().unwrap();
        let error = yours
            .copy(&owner.home(), &Folder::open(copy.path()).unwrap())
            .unwrap_err();
        assert!(matches!(error, Error::KeepsChanging), "{error}");
    }

    #[test]
    fn links_bring_nothing_along() {
        let mut owner = Owner::new();
        owner.file("secret/key");
        owner.file("open/a");
        let home = owner.home();
        symlink("../secret/key", home.join("open/file")).unwrap();
        symlink("../secret", home.join("open/folder")).unwrap();
        symlink(home.join("secret"), home.join("listed")).unwrap();
        owner.rule("~/open", true, false);
        owner.rule("~/listed", true, false);
        // Behind a link on the way is another place.
        owner.rule("~/open/folder/key", true, false);
        let copy = owner.copy();
        let target = format!("-> {}", home.join("secret").display());
        let expected = [
            ("listed", target.as_str()),
            ("open/a", "content of open/a"),
            ("open/file", "-> ../secret/key"),
            ("open/folder", "-> ../secret"),
        ];
        assert_eq!(copy, expected.map(|(a, b)| (a.to_owned(), b.to_owned())));
        assert_eq!(owner.look().gone.len(), 1);
    }

    #[test]
    fn a_file_swapped_for_a_link_brings_nothing_along() {
        let mut owner = Owner::new();
        owner.file("secret/key");
        owner.file("open/a/b");
        owner.rule("~/open", true, false);
        let yours = owner.look();
        let home = owner.home();
        std::fs::remove_dir_all(home.join("open/a")).unwrap();
        symlink("../secret", home.join("open/a")).unwrap();
        std::fs::rename(home.join("secret/key"), home.join("secret/b")).unwrap();
        let copy = tempfile::tempdir().unwrap();
        assert!(
            yours
                .copy(&home, &Folder::open(copy.path()).unwrap())
                .is_err()
        );
        assert_eq!(read(copy.path(), copy.path()), []);
    }

    #[test]
    fn history_and_doma_stay_out() {
        let mut owner = Owner::new();
        for path in [
            "code/main.rs",
            "code/.git/objects/ab/cdef",
            "code/module/.git",
            ".config/app/a",
            ".config/doma/doma.toml",
            ".local/state/doma/key",
            "elsewhere/state/key",
            "elsewhere/b",
        ] {
            owner.file(path);
        }
        owner.rule("~/", true, false);
        owner.rule("~/code/.git/objects", true, false);
        owner.rule("~/elsewhere/state/key", true, false);
        owner.own = vec![owner.home().join("elsewhere/state")];
        assert_eq!(
            owner.copied(),
            [".config/app/a", "code/main.rs", "elsewhere/b"]
        );
        let left_out = owner.look().left_out;
        assert_eq!(left_out, ["~/code/.git/objects", "~/elsewhere/state/key"]);
    }

    #[test]
    fn odd_files_do_no_harm() {
        let mut owner = Owner::new();
        owner.file("a/fine");
        let home = owner.home();
        let _socket = std::os::unix::net::UnixListener::bind(home.join("a/socket")).unwrap();
        let odd = std::ffi::OsStr::from_bytes(b"caf\xe9\n");
        std::fs::write(home.join("a").join(odd), "odd").unwrap();
        std::fs::write(home.join("a/closed"), "closed").unwrap();
        let mut closed = std::fs::metadata(home.join("a/closed"))
            .unwrap()
            .permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut closed, 0);
        std::fs::set_permissions(home.join("a/closed"), closed).unwrap();
        owner.rule("~/a", true, false);
        assert_eq!(owner.copied().len(), 2);
        assert_eq!(owner.look().left_out, ["~/a/closed"]);
    }

    /// Random folders and random entries. A second, much simpler way to work out the answer has to agree.
    #[test]
    fn every_copy_is_exactly_what_the_entries_say() {
        let mut seed = 0x2026_1224_u64;
        let mut dice = move |sides: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % sides
        };
        for round in 0..60 {
            let mut owner = Owner::new();
            let mut path = || {
                let names: Vec<&str> = (0..1 + dice(3))
                    .map(|_| ["a", "b", "ab", ".c"][dice(4) as usize])
                    .collect();
                names.join("/")
            };
            let wanted: BTreeSet<String> = (0..12).map(|_| path()).collect();
            let entries: Vec<String> = (0..5).map(|_| path()).collect();
            let mut files = Vec::new();
            for file in wanted {
                let place = owner.home().join(&file);
                // One that needs a file as a folder, or the other way around.
                if place.exists() || place.ancestors().any(|above| above.is_file()) {
                    continue;
                }
                owner.file(&file);
                files.push(file);
            }
            for entry in entries {
                owner.rule(&format!("~/{entry}"), dice(3) > 0, dice(4) == 0);
            }
            let expected: Vec<(String, String)> = files
                .iter()
                .filter(|file| {
                    let closest = Path::new(file)
                        .ancestors()
                        .find_map(|above| owner.rules.get(&format!("~/{}", above.display())));
                    closest.is_some_and(|rule| rule.include && !rule.encrypted)
                })
                .map(|file| (file.clone(), format!("content of {file}")))
                .collect();
            assert_eq!(owner.copy(), expected, "round {round}: {:?}", owner.rules);
        }
    }
}
