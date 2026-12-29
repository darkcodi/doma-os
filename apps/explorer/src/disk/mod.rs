//! Work on real files. Blocks for as long as it takes, so it never runs where a window is drawn.
//!
//! One promise is above all others: **no file is ever lost.** Nothing here replaces or removes a file that hasn't been
//! copied completely or asked for by name. What stands in the way goes to the Trash, and what changes while it is being
//! moved stays where it was.

pub mod archive;
pub mod back;
pub mod drives;
pub mod erase;
pub mod inspect;
pub mod many;
pub mod read;
pub mod shortcuts;
pub mod transfer;
pub mod trash;
pub mod watch;

use rustix::fs::{AtFlags, CWD, FileType, RenameFlags, Stat};
use rustix::io::Errno;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The names of half-finished copies begin like this. They are hidden, and no window shows them.
pub const UNFINISHED: &str = ".doma-unfinished-";

/// What went wrong, as the end of a sentence without a full stop: `the disk is full. Free some space and try again`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trouble(pub String);

impl Trouble {
    pub fn new(why: impl Into<String>) -> Self {
        Trouble(why.into())
    }
}

impl std::fmt::Display for Trouble {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Trouble {}

impl From<Errno> for Trouble {
    fn from(e: Errno) -> Self {
        Trouble(reason(e))
    }
}

impl From<io::Error> for Trouble {
    fn from(e: io::Error) -> Self {
        match Errno::from_io_error(&e) {
            Some(e) => e.into(),
            None => Trouble(e.to_string()),
        }
    }
}

/// The system's reason in plain words, with a fix where there is one.
fn reason(e: Errno) -> String {
    match e {
        Errno::NOSPC | Errno::DQUOT => "the disk is full. Free some space and try again".into(),
        Errno::IO => "the disk reports an error, so it may be failing".into(),
        Errno::ROFS => "the disk is read-only".into(),
        Errno::ACCESS | Errno::PERM => "it belongs to the system or to somebody else".into(),
        Errno::NOENT => "it isn't there any more".into(),
        Errno::NODEV | Errno::NXIO => "the drive isn't there any more".into(),
        Errno::EXIST | Errno::NOTEMPTY => "there is something by that name already".into(),
        Errno::NAMETOOLONG => "the name is too long".into(),
        Errno::INVAL => "this drive doesn't take that name".into(),
        Errno::FBIG => "it is larger than this drive takes".into(),
        Errno::NOTDIR => "it isn't a folder".into(),
        Errno::ISDIR => "it is a folder".into(),
        Errno::LOOP => "its links lead in a circle".into(),
        Errno::BUSY => "another program is using it".into(),
        Errno::TXTBSY => "it is a program that is running".into(),
        Errno::MFILE | Errno::NFILE => "too many files are open. Try again".into(),
        Errno::STALE | Errno::TIMEDOUT | Errno::HOSTDOWN | Errno::NOTCONN => {
            "the other computer doesn't answer".into()
        }
        e => {
            // "Something odd (os error 2)" without the number.
            let text = io::Error::from(e).to_string();
            let text = text.split(" (os error").next().unwrap_or_default();
            let mut letters = text.chars();
            match letters.next() {
                Some(first) => first.to_lowercase().chain(letters).collect(),
                None => format!("error {}", e.raw_os_error()),
            }
        }
    }
}

/// Ends work from another thread.
#[derive(Debug, Clone, Default)]
pub struct Stop(Arc<AtomicBool>);

impl Stop {
    pub fn now(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_set(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// What is at a path itself, without following a link.
pub fn look(path: &Path) -> Result<Stat, Errno> {
    rustix::fs::statat(CWD, path, AtFlags::SYMLINK_NOFOLLOW)
}

/// Where a link leads if nothing is there.
pub fn leads_nowhere(link: &Path) -> Option<PathBuf> {
    let to = fs::read_link(link).ok()?;
    let gone = [Errno::NOENT, Errno::NOTDIR, Errno::LOOP];
    let is_gone = |e: Errno| gone.contains(&e);
    let nothing = rustix::fs::stat(link).is_err_and(is_gone);
    nothing.then_some(to)
}

pub fn exists(path: &Path) -> bool {
    look(path).is_ok()
}

pub fn is_folder(stat: &Stat) -> bool {
    FileType::from_raw_mode(stat.st_mode) == FileType::Directory
}

/// Gives something another name, and never replaces what is there.
pub fn rename_new(from: &Path, to: &Path) -> Result<(), Errno> {
    match rustix::fs::renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
        // On a drive that knows no difference between large and small letters, `Notes` is in the way of `notes`.
        Err(Errno::EXIST) if same_thing(from, to) && from != to => rustix::fs::rename(from, to),
        // Some drives, above all those of other computers, can't promise it. Looking first is the best that is left.
        Err(Errno::INVAL | Errno::NOSYS | Errno::OPNOTSUPP) => match look(to) {
            Ok(_) => Err(Errno::EXIST),
            Err(Errno::NOENT) => rustix::fs::rename(from, to),
            Err(e) => Err(e),
        },
        result => result,
    }
}

fn same_thing(a: &Path, b: &Path) -> bool {
    match (look(a), look(b)) {
        (Ok(a), Ok(b)) => {
            // A second name of the same file is something else than the same name in other letters.
            (a.st_dev, a.st_ino) == (b.st_dev, b.st_ino) && (is_folder(&a) || a.st_nlink == 1)
        }
        _ => false,
    }
}

/// A name that is free in the folder: `notes.txt`, `notes 2.txt`, `notes 3.txt`.
pub fn free_name(folder: &Path, name: &OsStr) -> std::ffi::OsString {
    if !exists(&folder.join(name)) {
        return name.to_owned();
    }
    let text = name.to_string_lossy();
    let (stem, ending) = match name.to_str() {
        Some(name) => crate::kinds::stem(name),
        None => (&*text, ""),
    };
    // `notes 2.txt` is followed by `notes 3.txt`.
    let (stem, first) = match stem.rsplit_once(' ') {
        Some((stem, number)) if !stem.is_empty() && !number.starts_with('0') => {
            match number.parse::<u32>() {
                Ok(n) if n < 1000 => (stem, n + 1),
                _ => (text_before(&text, ending), 2),
            }
        }
        _ => (text_before(&text, ending), 2),
    };
    let mut number = first;
    loop {
        let after = format!(" {number}{ending}");
        let name = format!("{}{after}", fitting(stem, 255 - after.len().min(200)));
        if !exists(&folder.join(&name)) {
            return name.into();
        }
        number += 1;
    }
}

fn text_before<'a>(text: &'a str, ending: &str) -> &'a str {
    text.strip_suffix(ending).unwrap_or(text)
}

/// The longest beginning that fits into this many bytes.
fn fitting(text: &str, most: usize) -> &str {
    let mut end = text.len().min(most);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// `notes copy.txt` for `notes.txt`. Whoever uses it finds out whether it is free.
pub fn copy_name(name: &OsStr) -> std::ffi::OsString {
    let text = name.to_string_lossy();
    let (stem, ending) = crate::kinds::stem(&text);
    let copy = format!(" copy{ending}");
    format!(
        "{}{copy}",
        fitting(stem, 250usize.saturating_sub(copy.len()))
    )
    .into()
}

/// Makes `New folder`, `New folder 2` and so on, and says which one it became.
pub fn new_folder(folder: &Path) -> Result<PathBuf, Trouble> {
    loop {
        let path = folder.join(free_name(folder, OsStr::new("New folder")));
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            // Somebody was quicker.
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
    }
}

/// Makes an empty `New text file.txt`, with a number if there is one.
pub fn new_file(folder: &Path) -> Result<PathBuf, Trouble> {
    loop {
        let path = folder.join(free_name(folder, OsStr::new("New text file.txt")));
        match fs::File::create_new(&path) {
            Ok(_) => return Ok(path),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
    }
}

/// Gives something another name in the same folder.
pub fn rename(from: &Path, to: &Path) -> Result<(), Trouble> {
    rename_new(from, to).map_err(Trouble::from)
}

/// What is mounted at this path or in it, going by the system's list of mounts.
pub fn mounts_at(path: &Path) -> Vec<PathBuf> {
    match fs::read("/proc/self/mountinfo") {
        Ok(list) => mounts_in(&list, path),
        Err(_) => Vec::new(),
    }
}

fn mounts_in(list: &[u8], path: &Path) -> Vec<PathBuf> {
    list.split(|byte| *byte == b'\n')
        .filter_map(|line| line.split(|byte| *byte == b' ').nth(4))
        .map(|place| PathBuf::from(std::ffi::OsString::from_vec(unescape(place))))
        .filter(|place| place.starts_with(path))
        .collect()
}

/// Spaces and line breaks in a path are written as `\040` and `\012`.
fn unescape(text: &[u8]) -> Vec<u8> {
    let mut plain = Vec::with_capacity(text.len());
    let mut rest = text;
    while let Some((&first, after)) = rest.split_first() {
        let digits = after
            .get(..3)
            .filter(|digits| first == b'\\' && digits.iter().all(|d| (b'0'..=b'7').contains(d)));
        match digits {
            Some(digits) => {
                let value = digits
                    .iter()
                    .fold(0u32, |sum, d| sum * 8 + u32::from(d - b'0'));
                plain.push(value as u8);
                rest = &after[3..];
            }
            None => {
                plain.push(first);
                rest = after;
            }
        }
    }
    plain
}

/// Whether a window may show a file with this name.
pub fn is_unfinished(name: &OsStr) -> bool {
    name.as_bytes().starts_with(UNFINISHED.as_bytes())
}

/// A name nobody else uses. It only has to be new, not secret.
fn unique() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    std::hash::RandomState::new().build_hasher().finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    fn name(text: &str) -> &OsStr {
        OsStr::new(text)
    }

    #[test]
    fn free_names_count_on() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path();
        for name in [
            "notes.txt",
            "notes 2.txt",
            "backup.tar.gz",
            "Room 12",
            "2.txt",
            "a 07.txt",
        ] {
            fs::write(folder.join(name), "").unwrap();
        }
        let all = [
            ("new.txt", "new.txt"),
            ("notes.txt", "notes 3.txt"),
            ("notes 2.txt", "notes 3.txt"),
            ("backup.tar.gz", "backup 2.tar.gz"),
            ("Room 12", "Room 13"),
            ("2.txt", "2 2.txt"),
            ("a 07.txt", "a 07 2.txt"),
        ];
        for (taken, free) in all {
            assert_eq!(free_name(folder, name(taken)), free, "{taken}");
        }
        assert_eq!(copy_name(name("notes.txt")), "notes copy.txt");
        fs::write(folder.join("notes copy.txt"), "").unwrap();
        assert_eq!(
            free_name(folder, name("notes copy.txt")),
            "notes copy 2.txt"
        );
    }

    #[test]
    fn the_longest_name_still_finds_a_free_one() {
        let dir = tempfile::tempdir().unwrap();
        let long = "ü".repeat(125) + ".text";
        fs::write(dir.path().join(&long), "").unwrap();
        for new in [free_name(dir.path(), name(&long)), copy_name(name(&long))] {
            assert!(new.len() <= 255, "{}", new.len());
            fs::write(dir.path().join(&new), "").unwrap();
            assert!(new.to_str().unwrap().ends_with(".text"));
        }
    }

    #[test]
    fn a_new_name_never_replaces_anything() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        fs::write(&a, "a").unwrap();
        fs::write(&b, "b").unwrap();
        let e = rename(&a, &b).unwrap_err();
        assert_eq!(e.0, "there is something by that name already");
        assert_eq!(fs::read(&b).unwrap(), b"b");
        // Two names of one file: renaming one of them to the other would silently remove it.
        let c = dir.path().join("c");
        fs::hard_link(&a, &c).unwrap();
        assert!(rename(&a, &c).is_err());
        assert!(a.exists() && c.exists());
    }

    #[test]
    fn new_folders_count_on() {
        let dir = tempfile::tempdir().unwrap();
        let names: Vec<OsString> = (0..3)
            .map(|_| {
                new_folder(dir.path())
                    .unwrap()
                    .file_name()
                    .unwrap()
                    .to_owned()
            })
            .collect();
        assert_eq!(names, ["New folder", "New folder 2", "New folder 3"]);
        let file = || new_file(dir.path()).unwrap();
        assert!(file().ends_with("New text file.txt"));
        assert!(file().ends_with("New text file 2.txt"));
    }

    #[test]
    fn mounts_with_odd_names_are_found() {
        let list = b"1 1 0:1 / / rw - btrfs x\n2 1 0:1 / /home/a/My\\040Projects rw - btrfs x\n\
                     3 1 0:1 / /home/a/Myth rw - btrfs x\n";
        assert_eq!(mounts_in(list, Path::new("/home/a/My Projects")).len(), 1);
        assert_eq!(mounts_in(list, Path::new("/home/a")).len(), 2);
        assert!(mounts_in(list, Path::new("/home/a/My")).is_empty());
    }

    #[test]
    fn reasons_are_words() {
        assert_eq!(
            Trouble::from(Errno::ACCESS).0,
            "it belongs to the system or to somebody else"
        );
        assert_eq!(Trouble::from(Errno::XDEV).0, "invalid cross-device link");
        assert_eq!(Trouble::from(io::Error::other("odd")).0, "odd");
    }
}
