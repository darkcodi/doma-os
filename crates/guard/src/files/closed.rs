//! Which file is protected, for a program that may open all of them and works for others: the profile service. The kernel doesn't stop that one, so
//! it asks here before it copies a file or writes one.
//!
//! **A name says too little.** The same file is reached by links, by another name of its own, by another case of its letters on some drives, and in
//! the Trash. So this goes by where a file really is, and by the numbers that its file system has for the folders above it. Whoever has opened a
//! file asks once more with [`Closed::opened`], because its name can lead elsewhere a moment later. Nobody can take a file out of a protected
//! folder meanwhile: that needs a program from the list.

use super::list::Thing;
use super::rules::{Rules, is_folder};
use rustix::fs::{AtFlags, CWD, FileType, Stat, fstat, readlink, statat};
use rustix::time::{ClockId, clock_gettime};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::io;
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::ffi::OsStringExt;
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, PoisonError};

/// A drive with a link in a circle, or more folders in each other than anybody has.
const DEEPEST: usize = 64;

/// A protected place that isn't on the list by its name.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Elsewhere {
    /// As in [`Rules::things`].
    pub thing: String,
    /// The whole path, without links.
    pub path: PathBuf,
    /// It is in the Trash, and then nothing in it is open to everybody.
    pub in_trash: bool,
}

/// The number of a file or folder, and that of its file system.
type FileId = (u64, u64);

/// Everything that is protected right now.
#[derive(Debug, Default)]
pub struct Closed {
    places: Vec<Place>,
    /// Files in there that have another name somewhere, and when somebody has begun to look for them. That is only once a file with two names turns
    /// up, and again for each one that has got a name since.
    other_names: Mutex<Option<(Moment, HashMap<FileId, usize>)>>,
}

/// Seconds and nanoseconds, as a file system writes them down.
type Moment = (i64, i64);

/// One protected folder or file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// As in [`Rules::things`].
    pub thing: String,
    /// `~/.config/gh`, or a whole path if it is outside of the home folder.
    pub name: String,
    /// By its name, and where it really is. Both without a link on the way to it.
    whole: PathBuf,
    real: PathBuf,
    /// `None` if it isn't there.
    id: Option<FileId>,
    is_in_trash: bool,
}

fn id_of(about: &Stat) -> FileId {
    (about.st_dev, about.st_ino)
}

/// What has this very name, without following it.
fn look(path: &Path) -> Option<Stat> {
    statat(CWD, path, AtFlags::SYMLINK_NOFOLLOW).ok()
}

/// Where something is or would be, without links and `..` on the way. If it is a link itself, it stays one.
fn whereabouts(path: &Path) -> PathBuf {
    let (Some(name), Some(folder)) = (path.file_name(), path.parent()) else {
        return path.canonicalize().unwrap_or_else(|_| path.to_owned());
    };
    for above in folder.ancestors() {
        let Ok(mut real) = above.canonicalize() else {
            continue;
        };
        // What isn't there can't be a link.
        for part in folder.strip_prefix(above).unwrap_or(folder).components() {
            match part {
                Component::ParentDir => _ = real.pop(),
                Component::Normal(name) => real.push(name),
                _ => {}
            }
        }
        return real.join(name);
    }
    path.to_owned()
}

impl Closed {
    /// Reads the disk. `elsewhere` is what the guard knows beside the list.
    pub fn new(rules: &Rules, elsewhere: &[Elsewhere], home: &Path) -> Closed {
        if !rules.on {
            return Closed::default();
        }
        let home = home.canonicalize().unwrap_or_else(|_| home.to_owned());
        let place = |thing: &str, path: &Path, is_in_trash| {
            let whole = whereabouts(path);
            let real = path.canonicalize().unwrap_or_else(|_| whole.clone());
            Place {
                thing: thing.into(),
                name: match path.strip_prefix(&home) {
                    Ok(rest) => format!("~/{}", rest.display()),
                    Err(_) => path.display().to_string(),
                },
                id: look(&real).as_ref().map(id_of),
                whole,
                real,
                is_in_trash,
            }
        };
        let mut places = Vec::new();
        for thing in rules.protected() {
            match (Thing::of(thing), thing.strip_prefix("~/")) {
                (Some(usual), _) => {
                    let folders = usual.places();
                    places.extend(folders.map(|folder| place(thing, &home.join(folder), false)));
                }
                (None, Some(own)) => places.push(place(thing, &home.join(own), false)),
                (None, None) if is_folder(thing) => {
                    places.push(place(thing, Path::new(thing), false));
                }
                (None, None) => {}
            }
        }
        let elsewhere = elsewhere.iter().filter(|one| rules.protects(&one.thing));
        places.extend(elsewhere.map(|one| place(&one.thing, &one.path, one.in_trash)));
        Closed {
            places,
            other_names: Mutex::new(None),
        }
    }

    /// Both of them. For a program that works in another home folder than that of its account.
    pub fn and(mut self, other: Closed) -> Closed {
        self.places.extend(other.places);
        self.other_names = Mutex::new(None);
        self
    }

    /// The place that a file or folder with this whole path belongs to, also if it isn't there yet. If it is a link, this is about the link.
    pub fn at(&self, path: &Path) -> Option<&Place> {
        if self.places.is_empty() {
            return None;
        }
        self.within(&whereabouts(path))
            .or_else(|| self.with_two_names(&look(path)?))
    }

    /// The same for something that is open. Whatever its name leads to by now, this is about what was opened.
    pub fn opened(&self, file: impl AsFd) -> io::Result<Option<&Place>> {
        if self.places.is_empty() {
            return Ok(None);
        }
        let about = fstat(&file)?;
        let found = self.within(&way_of(&file)?);
        Ok(found.or_else(|| self.with_two_names(&about)))
    }

    /// The same for a name in a folder that is open.
    pub fn below(&self, folder: impl AsFd, name: &OsStr) -> io::Result<Option<&Place>> {
        if self.places.is_empty() {
            return Ok(None);
        }
        let about = statat(&folder, name, AtFlags::SYMLINK_NOFOLLOW).ok();
        let found = self.within(&way_of(&folder)?.join(name));
        Ok(found.or_else(|| self.with_two_names(&about?)))
    }

    /// `path` has no link on the way. The innermost place counts.
    fn within(&self, path: &Path) -> Option<&Place> {
        let mut below = None;
        for at in path.ancestors() {
            let id = look(at).as_ref().map(id_of);
            if let Some(place) = self.places.iter().find(|place| place.is(at, id)) {
                return (!place.leaves_open(below)).then_some(place);
            }
            below = at.file_name();
        }
        None
    }

    fn with_two_names(&self, about: &Stat) -> Option<&Place> {
        if FileType::from_raw_mode(about.st_mode) != FileType::RegularFile || about.st_nlink < 2 {
            return None;
        }
        let mut known = self
            .other_names
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        // A new name changes this time, so what was found before that says nothing about this file.
        let changed = (about.st_ctime, about.st_ctime_nsec as i64);
        if known.as_ref().is_none_or(|(since, _)| changed >= *since) {
            let now = clock_gettime(ClockId::RealtimeCoarse);
            let mut found = HashMap::new();
            for (at, place) in self.places.iter().enumerate() {
                place.find_other_names(&place.real, 0, at, &mut found);
            }
            *known = Some(((now.tv_sec, now.tv_nsec), found));
        }
        let (_, found) = known.as_ref()?;
        found.get(&id_of(about)).map(|at| &self.places[*at])
    }
}

impl Place {
    fn is(&self, path: &Path, id: Option<FileId>) -> bool {
        match (self.id, id) {
            (Some(own), Some(id)) if own == id => true,
            // On some drives, `.SSH` would be the same. While neither of them is there, nobody can say.
            (None, None) => path.as_os_str().eq_ignore_ascii_case(self.real.as_os_str()),
            _ => path == self.real || path == self.whole,
        }
    }

    /// Whether this name right in it is open to everybody.
    fn leaves_open(&self, name: Option<&OsStr>) -> bool {
        let name = name.and_then(OsStr::to_str).filter(|_| !self.is_in_trash);
        let thing = Thing::of(&self.thing);
        name.is_some_and(|name| thing.is_some_and(|thing| thing.leaves_open(name)))
    }

    fn find_other_names(
        &self,
        folder: &Path,
        depth: usize,
        at: usize,
        found: &mut HashMap<FileId, usize>,
    ) {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let name = entry.file_name();
            let Some(about) = look(&entry.path()) else {
                continue;
            };
            if depth == 0 && self.leaves_open(Some(&name)) {
                continue;
            }
            match FileType::from_raw_mode(about.st_mode) {
                FileType::Directory if depth < DEEPEST => {
                    self.find_other_names(&entry.path(), depth + 1, at, found);
                }
                FileType::RegularFile if about.st_nlink > 1 => _ = found.insert(id_of(&about), at),
                _ => {}
            }
        }
    }
}

/// Where something open really is. Only the kernel knows.
fn way_of(file: impl AsFd) -> io::Result<PathBuf> {
    let link = format!("/proc/self/fd/{}", file.as_fd().as_raw_fd());
    let way = OsString::from_vec(readlink(link, Vec::new())?.into_bytes());
    let way = PathBuf::from(way);
    match way.is_absolute() {
        true => Ok(way),
        false => Err(io::Error::other("it isn't in a folder")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::Step;
    use std::fs;
    use std::os::unix::fs::symlink;

    struct Tried {
        folder: tempfile::TempDir,
        rules: Rules,
        elsewhere: Vec<Elsewhere>,
    }

    impl Tried {
        fn new(own: &[&str], files: &[&str]) -> Tried {
            let folder = tempfile::tempdir().unwrap();
            for file in files {
                let file = folder.path().join(file);
                fs::create_dir_all(file.parent().unwrap()).unwrap();
                fs::write(file, "x").unwrap();
            }
            let mut rules = Rules::default();
            for own in own {
                assert!(rules.apply(&Step::Add {
                    folder: (*own).into(),
                    programs: Default::default(),
                }));
            }
            Tried {
                folder,
                rules,
                elsewhere: Vec::new(),
            }
        }

        fn at(&self, path: &str) -> PathBuf {
            self.folder.path().join(path)
        }

        fn closed(&self) -> Closed {
            Closed::new(&self.rules, &self.elsewhere, self.folder.path())
        }

        /// By its name, and once it is open.
        fn thing(&self, path: &str) -> Option<String> {
            let closed = self.closed();
            let found = closed.at(&self.at(path)).map(|place| place.thing.clone());
            if let Ok(file) = fs::File::open(self.at(path)) {
                let opened = closed.opened(&file).unwrap();
                assert_eq!(opened.map(|place| place.thing.clone()), found, "{path}");
            }
            found
        }
    }

    #[test]
    fn a_file_belongs_to_the_innermost_place() {
        let tried = Tried::new(
            &["~/Documents", "~/Documents/Taxes", "~/.netrc"],
            &[
                ".ssh/id",
                ".ssh/config",
                ".ssh/work/config",
                ".config/gh/hosts.yml",
                "Documents/a",
                "Documents/Taxes/b",
                ".netrc",
                "Projects/x",
            ],
        );
        for (path, thing) in [
            (".ssh", Some("ssh-keys")),
            (".ssh/id", Some("ssh-keys")),
            (".ssh/new/deep", Some("ssh-keys")),
            (".ssh/config", None),
            (".ssh/work/config", Some("ssh-keys")),
            (".config", None),
            (".config/gh/hosts.yml", Some("github-token")),
            // These aren't there.
            (".config/op/config", Some("1password")),
            (".config/OP/config", Some("1password")),
            (".SSH/id", None),
            ("Documents/a", Some("~/Documents")),
            ("Documents/Taxes/b", Some("~/Documents/Taxes")),
            (".netrc", Some("~/.netrc")),
            ("Projects/x", None),
            ("Projects/../.ssh/id", Some("ssh-keys")),
            ("Projects/none/../../.ssh/new", Some("ssh-keys")),
            (".sshx", None),
        ] {
            assert_eq!(tried.thing(path).as_deref(), thing, "{path}");
        }
        let closed = tried.closed();
        assert_eq!(
            closed.at(&tried.at(".config/gh/x")).unwrap().name,
            "~/.config/gh"
        );
    }

    #[test]
    fn links_and_second_names_lead_nobody_around_it() {
        let tried = Tried::new(
            &["~/Documents"],
            &[
                "dotfiles/ssh/id",
                "dotfiles/ssh/config",
                "Documents/a",
                "x/y",
            ],
        );
        symlink("dotfiles/ssh", tried.at(".ssh")).unwrap();
        symlink("../Documents", tried.at("x/there")).unwrap();
        symlink(tried.at(".ssh/id"), tried.at("x/link")).unwrap();
        fs::hard_link(tried.at("Documents/a"), tried.at("x/second")).unwrap();
        fs::hard_link(tried.at("dotfiles/ssh/config"), tried.at("x/config")).unwrap();
        fs::hard_link(tried.at("x/y"), tried.at("x/z")).unwrap();
        let closed = tried.closed();
        for (path, thing) in [
            ("dotfiles/ssh/id", Some("ssh-keys")),
            ("dotfiles/ssh/config", None),
            ("dotfiles", None),
            (".ssh/id", Some("ssh-keys")),
            ("x/there/a", Some("~/Documents")),
            ("x/there/new", Some("~/Documents")),
            ("x/second", Some("~/Documents")),
            ("x/config", None),
            ("x/y", None),
            // Of a link, only the link counts, and what it leads to once it is open.
            ("x/link", None),
        ] {
            let found = closed.at(&tried.at(path)).map(|place| &*place.thing);
            assert_eq!(found, thing, "{path}");
        }
        let through = fs::File::open(tried.at("x/link")).unwrap();
        assert!(closed.opened(&through).unwrap().is_some());
        let folder = fs::File::open(tried.at("x/there")).unwrap();
        assert!(closed.below(&folder, OsStr::new("new")).unwrap().is_some());
    }

    /// One look at all files of the owner can take a while.
    #[test]
    fn a_second_name_that_comes_meanwhile_is_found() {
        let tried = Tried::new(&[], &[".ssh/id", ".ssh/new", "x/y"]);
        fs::hard_link(tried.at("x/y"), tried.at("x/z")).unwrap();
        let closed = tried.closed();
        assert!(
            closed.at(&tried.at("x/z")).is_none(),
            "it has looked by now"
        );
        for (from, to) in [(".ssh/id", "x/second"), (".ssh/new", "x/third")] {
            fs::hard_link(tried.at(from), tried.at(to)).unwrap();
            assert!(closed.at(&tried.at(to)).is_some(), "{to}");
            let file = fs::File::open(tried.at(to)).unwrap();
            assert!(closed.opened(&file).unwrap().is_some(), "{to}");
        }
        assert!(closed.at(&tried.at("x/z")).is_none());
    }

    #[test]
    fn what_the_guard_knows_beside_the_list() {
        let mut tried = Tried::new(&[], &["old/id", "old/config", "Trash/files/ssh/config"]);
        for (path, in_trash) in [("old", false), ("Trash/files/ssh", true)] {
            tried.elsewhere.push(Elsewhere {
                thing: "ssh-keys".into(),
                path: tried.at(path),
                in_trash,
            });
        }
        assert_eq!(tried.thing("old/id").as_deref(), Some("ssh-keys"));
        assert_eq!(tried.thing("old/config"), None);
        let trashed = "Trash/files/ssh/config";
        assert_eq!(tried.thing(trashed).as_deref(), Some("ssh-keys"));
        assert!(tried.rules.apply(&Step::Open {
            thing: "ssh-keys".into()
        }));
        assert_eq!(tried.thing(trashed), None);
        assert!(tried.rules.apply(&Step::TurnOff));
        assert_eq!(tried.thing(".config/gh/hosts.yml"), None);
    }
}
