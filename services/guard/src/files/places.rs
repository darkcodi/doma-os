//! Finds the folders of a list on the disk, without going where somebody else wants the guard to go.
//!
//! The owner's folders belong to every program of theirs. So a name on the list can lead to `/etc`, to a drive that never answers, or to
//! another folder a moment later. A folder is opened once, as a place only, then the guard looks where that is, and from there on it goes by
//! what it holds.

use doma_guard::files::{can_be_protected, folder_id};
use rustix::fs::inotify;
use rustix::fs::{AtFlags, FileType, Mode, OFlags, StatxFlags, open, statx};
use rustix::io::Errno;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

/// A file on its drive: which drive, its number there, and when it was made. A number can be used again, and not in the same moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FileId(pub u64, pub u64, pub i64);

impl FileId {
    /// `None` if it can't be found out. Never waits for somebody at the other end of a drive.
    pub fn of(file: BorrowedFd) -> Option<FileId> {
        let flags = AtFlags::EMPTY_PATH | AtFlags::STATX_DONT_SYNC;
        let about = statx(file, "", flags, StatxFlags::BASIC_STATS | StatxFlags::BTIME).ok()?;
        let drive = u64::from(about.stx_dev_major) << 32 | u64::from(about.stx_dev_minor);
        let since =
            about.stx_btime.tv_sec.wrapping_mul(1_000_000_000) + i64::from(about.stx_btime.tv_nsec);
        Some(FileId(drive, about.stx_ino, since))
    }
}

/// Something on the disk that belongs to a list. It isn't held for long, because then nobody could take its drive out.
#[derive(Debug)]
pub struct Place {
    /// Where it really is.
    pub path: PathBuf,
    pub held: OwnedFd,
    pub id: FileId,
    pub is_folder: bool,
    pub sockets: bool,
    /// Nobody but root sees it yet, see [`kept`].
    pub is_shown: bool,
    /// The folders that it is in, below the owner's home folder or on its drive.
    pub above: Vec<(OwnedFd, FileId)>,
}

#[derive(Debug)]
pub enum Found {
    Here(Place),
    /// It isn't there yet.
    Missing,
    /// It can't be protected, as a sentence.
    Not(String),
    /// Nobody can say whether it is there, as a sentence: another program shows something in its place, or it can't be opened. **The real one
    /// can still be behind that.**
    Hidden(String),
}

/// The owner's home folder.
#[derive(Debug, Clone)]
pub struct Home {
    /// As in `/etc/passwd`, without links.
    pub path: PathBuf,
    pub user: u32,
    /// `/run/media`, but for tests.
    pub drives: PathBuf,
    /// Where the folder helper has the folders that are kept: `/persistent/home/amber`. Only root gets in there.
    pub kept: PathBuf,
}

impl Home {
    pub fn new(path: &Path, user: u32) -> Home {
        Home {
            path: path.canonicalize().unwrap_or_else(|_| path.into()),
            user,
            drives: "/run/media".into(),
            kept: Path::new("/persistent/home").join(path.file_name().unwrap_or_default()),
        }
    }

    /// `~/Documents` as a whole path. What isn't one goes nowhere.
    pub fn whole(&self, name: &str) -> PathBuf {
        match name.strip_prefix("~/") {
            Some(rest) => self.path.join(rest),
            None => name.into(),
        }
    }

    /// Where the folder helper has this one, if it or a folder around it is kept.
    pub fn kept_at(&self, name: &str) -> Option<PathBuf> {
        let whole = self.whole(name);
        let rest = whole.strip_prefix(&self.path).ok()?;
        (!rest.as_os_str().is_empty()).then(|| self.kept.join(rest))
    }

    /// The other way round. `None` for a name that nobody can read.
    pub fn short(&self, path: &Path) -> Option<String> {
        let text = match path.strip_prefix(&self.path) {
            Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
            Ok(rest) => format!("~/{}", rest.to_str()?),
            Err(_) => path.to_str()?.into(),
        };
        Some(text)
    }

    /// The folder around it that no program of the owner can rename: the home folder, or that of a drive.
    fn root_of(&self, path: &Path) -> Option<PathBuf> {
        if path.starts_with(&self.path) {
            return Some(self.path.clone());
        }
        let mut rest = path.strip_prefix(&self.drives).ok()?.components();
        let (user, drive) = (rest.next()?, rest.next()?);
        Some(self.drives.join(user).join(drive))
    }
}

const NOT_A_FOLDER: &str = "This isn't a folder.";
const FOREIGN: &str = "This folder leads to a place that can't be protected.";
const SLOW: &str = "Another program shows this folder, so Doma can't protect it.";

/// Looks for a folder of a list, or for a single file that the owner has put on it. A usual one has to be where it belongs, or in another folder
/// that could be protected.
pub fn find(home: &Home, name: &str, is_usual: bool) -> Found {
    let wanted = home.whole(name);
    let held = match open(&wanted, OFlags::PATH | OFlags::CLOEXEC, Mode::empty()) {
        Ok(held) => held,
        Err(Errno::NOENT | Errno::NOTDIR) => return Found::Missing,
        Err(Errno::LOOP) => return Found::Not(FOREIGN.into()),
        Err(error) => return Found::Hidden(format!("This folder can't be opened: {error}.")),
    };
    let Some(path) = path_of(held.as_fd()) else {
        return Found::Missing;
    };
    if is_shown_by_a_program(&path) {
        return Found::Hidden(SLOW.into());
    }
    if path != wanted || !is_usual {
        // A link can lead to a folder that every program needs, and then nothing would start any more.
        if let Err(why) = folder_id(&home.path, &path) {
            return Found::Not(if path == wanted { why } else { FOREIGN.into() });
        }
    }
    match place(home, held, path) {
        Found::Here(place) if !place.is_folder && is_usual => Found::Not(NOT_A_FOLDER.into()),
        // Nothing can be read out of a socket or a device that belongs to the owner, and somebody may wait for one.
        Found::Here(place) if !place.is_folder && !is_a_file(&place.held) => {
            Found::Not("This is neither a folder nor a file.".into())
        }
        found => found,
    }
}

/// What **Keep after restart** will show in the place of this one, or shows already. **It has to be protected before anybody sees it,**
/// because every program can ask for that and wait for it.
pub fn kept(home: &Home, name: &str) -> Found {
    let Some(place) = home.kept_at(name) else {
        return Found::Missing;
    };
    match single(home, &place, false) {
        Found::Here(place) => Found::Here(Place {
            is_shown: false,
            ..place
        }),
        found => found,
    }
}

fn is_a_file(held: &OwnedFd) -> bool {
    let about = rustix::fs::fstat(held);
    about.is_ok_and(|about| FileType::from_raw_mode(about.st_mode) == FileType::RegularFile)
}

/// Where something is that is held. `None` if it is gone.
pub fn path_of(held: BorrowedFd) -> Option<PathBuf> {
    let path = std::fs::read_link(format!("/proc/self/fd/{}", held.as_raw_fd())).ok()?;
    let is_gone = path.as_os_str().as_bytes().ends_with(b" (deleted)");
    (path.is_absolute() && !is_gone).then_some(path)
}

/// What is held is this file or folder of the owner's.
fn place(home: &Home, held: OwnedFd, path: PathBuf) -> Found {
    let unknown = || Found::Hidden("Nobody can say which folder this is.".into());
    let (Ok(about), Some(id)) = (rustix::fs::fstat(&held), FileId::of(held.as_fd())) else {
        return unknown();
    };
    if about.st_uid != home.user {
        return Found::Not("This folder belongs to somebody else.".into());
    }
    let mut above = Vec::new();
    if let Some(root) = home.root_of(&path) {
        let is_below = |folder: &&Path| *folder != root && folder.starts_with(&root);
        for folder in path.ancestors().skip(1).take_while(is_below) {
            let flags = OFlags::PATH | OFlags::NOFOLLOW | OFlags::DIRECTORY | OFlags::CLOEXEC;
            // One that is gone in this moment is no reason to leave the place itself open.
            if let Ok(folder) = open(folder, flags, Mode::empty())
                && let Some(id) = FileId::of(folder.as_fd())
            {
                above.push((folder, id));
            }
        }
    }
    Found::Here(Place {
        id,
        is_folder: FileType::from_raw_mode(about.st_mode) == FileType::Directory,
        held,
        path,
        sockets: false,
        is_shown: true,
        above,
    })
}

/// A single file or folder that somebody has named by its whole path: picked in a dialog, or in the Trash. Links in it are followed only for
/// `links`. **It is missing only if it is gone,** and not if something else is in the way.
pub fn single(home: &Home, path: &Path, links: bool) -> Found {
    let follow = if links {
        OFlags::empty()
    } else {
        OFlags::NOFOLLOW
    };
    let held = match open(path, OFlags::PATH | OFlags::CLOEXEC | follow, Mode::empty()) {
        Ok(held) => held,
        Err(Errno::NOENT | Errno::NOTDIR) => return Found::Missing,
        Err(error) => return Found::Hidden(format!("This can't be opened: {error}.")),
    };
    let Some(real) = path_of(held.as_fd()) else {
        return Found::Missing;
    };
    if is_shown_by_a_program(&real) {
        return Found::Hidden(SLOW.into());
    }
    if !links && real != path {
        return Found::Not(FOREIGN.into());
    }
    place(home, held, real)
}

/// Something in the Trash. It is gone only if its Trash is there without it: a drive can be out, and a folder that is kept comes a moment
/// after the guard.
pub fn in_the_trash(home: &Home, item: &Path, trash: &Path) -> Found {
    let flags = OFlags::PATH | OFlags::NOFOLLOW | OFlags::DIRECTORY | OFlags::CLOEXEC;
    let is_there = || {
        let held = open(trash, flags, Mode::empty()).ok()?;
        let is_it =
            path_of(held.as_fd()).as_deref() == Some(trash) && !is_shown_by_a_program(trash);
        // Nobody takes the drive out while this is held.
        is_it.then_some(held)
    };
    let before = is_there();
    match single(home, item, false) {
        Found::Missing if before.is_none() || is_there().is_none() => {
            Found::Not("Its Trash isn't there right now.".into())
        }
        found => found,
    }
}

/// Where something in the Trash really is, and its Trash. If a link leads there, every program can change that, so only this counts from then
/// on.
pub fn really_in_the_trash(home: &Home, item: &Path) -> Option<(PathBuf, PathBuf)> {
    let trash = trash_of(home, item)?;
    if is_shown_by_a_program(&trash) {
        return Some((item.into(), trash));
    }
    let real = trash.canonicalize().ok();
    let above = item.parent()?.canonicalize().ok();
    let (Some(real), Some(above)) = (real, above) else {
        return Some((item.into(), trash));
    };
    // A folder in there can have links of its own.
    let is_inside = above.starts_with(&real) && home.root_of(&real).is_some();
    is_inside.then(|| (above.join(item.file_name().unwrap_or_default()), real))
}

/// Whether a drive is really a program that answers for one, such as `rclone mount`. It could let the guard wait for ever.
fn is_shown_by_a_program(path: &Path) -> bool {
    let mounts = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
    let mut longest = (0, false);
    for line in mounts.lines() {
        let Some((first, last)) = line.split_once(" - ") else {
            continue;
        };
        let place = PathBuf::from(unescaped(first.split(' ').nth(4).unwrap_or_default()));
        if path.starts_with(&place) && place.as_os_str().len() >= longest.0 {
            let sort = last.split(' ').next().unwrap_or_default();
            // `fuseblk` is a real drive that root has added.
            let is_program = (sort.starts_with("fuse") && sort != "fuseblk")
                || sort == "9p"
                || sort.starts_with("nfs");
            longest = (place.as_os_str().len(), is_program);
        }
    }
    longest.1
}

/// The kernel writes a space in a name as `\040`.
fn unescaped(text: &str) -> OsString {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let number = bytes.get(at + 1..at + 4).filter(|_| bytes[at] == b'\\');
        let number = number.and_then(|digits| std::str::from_utf8(digits).ok());
        match number.and_then(|digits| u8::from_str_radix(digits, 8).ok()) {
            Some(byte) => {
                out.push(byte);
                at += 4;
            }
            None => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    OsStr::from_bytes(&out).into()
}

/// The Trash that something is in: that of the home folder, or that of a drive. What was deleted together with a folder around it is somewhere
/// below.
pub fn trash_of(home: &Home, item: &Path) -> Option<PathBuf> {
    let own = home.path.join(".local/share/Trash/files");
    let trash = if item.starts_with(&own) {
        own
    } else {
        let drive = home.root_of(item).filter(|root| *root != home.path)?;
        drive.join(format!(".Trash-{}/files", home.user))
    };
    let rest = item.strip_prefix(&trash).ok()?;
    let mut parts = rest.components();
    let is_plain = parts.all(|part| matches!(part, Component::Normal(_)));
    (!rest.as_os_str().is_empty() && is_plain).then_some(trash)
}

/// Waits for folders that aren't there yet: watches the last folder on the way that is. And for links that lead somewhere else.
#[derive(Debug)]
pub struct Expected {
    watch: OwnedFd,
    names: BTreeMap<i32, BTreeSet<OsString>>,
    /// What [`Expected::is_late`] has said already.
    late: BTreeSet<(PathBuf, FileId)>,
}

impl Expected {
    pub fn new() -> std::io::Result<Expected> {
        let flags = inotify::CreateFlags::CLOEXEC | inotify::CreateFlags::NONBLOCK;
        Ok(Expected {
            watch: inotify::init(flags)?,
            names: BTreeMap::new(),
            late: BTreeSet::new(),
        })
    }

    /// Something to read in here is a reason to look at [`Expected::came`].
    pub fn watch(&self) -> std::io::Result<OwnedFd> {
        Ok(rustix::io::fcntl_dupfd_cloexec(&self.watch, 0)?)
    }

    fn look_into(&self, folder: &Path) -> Option<i32> {
        let flags = inotify::WatchFlags::CREATE
            | inotify::WatchFlags::MOVED_TO
            | inotify::WatchFlags::DELETE_SELF
            | inotify::WatchFlags::MOVE_SELF
            | inotify::WatchFlags::ONLYDIR;
        inotify::add_watch(&self.watch, folder, flags).ok()
    }

    /// Waits for these from now on, and for nothing else: for `places` to come, or for another file in the place of one that is there, and for
    /// each link on the way to `linked` to be another one.
    pub fn wait_for(&mut self, places: &[PathBuf], linked: &[PathBuf]) {
        let mut names: BTreeMap<i32, BTreeSet<OsString>> = BTreeMap::new();
        for link in linked.iter().flat_map(|place| place.ancestors()) {
            if link.is_symlink()
                && let (Some(folder), Some(name)) = (link.parent(), link.file_name())
                && let Some(number) = self.look_into(folder)
            {
                names.entry(number).or_default().insert(name.into());
            }
        }
        for place in places {
            // A folder can come while somebody looks for it, so it is one more round until nothing is new.
            for _ in 0..8 {
                let mut above = place.ancestors().skip(1);
                let Some(folder) = above.find(|folder| folder.is_dir()) else {
                    break;
                };
                let Some(number) = self.look_into(folder) else {
                    break;
                };
                let Ok(rest) = place.strip_prefix(folder) else {
                    break;
                };
                let Some(next) = rest.components().next() else {
                    break;
                };
                names
                    .entry(number)
                    .or_default()
                    .insert(next.as_os_str().into());
                if !folder.join(next).exists() {
                    break;
                }
            }
        }
        for number in self
            .names
            .keys()
            .filter(|number| !names.contains_key(number))
        {
            let _ = inotify::remove_watch(&self.watch, *number);
        }
        self.names = names;
    }

    /// Whether one of these has come, or is another one, since somebody looked for it. **Ask that after [`Expected::wait_for`],** or nobody looks
    /// again: what happened before that is no event here. Says it only once for each, because not everything that is there can be found.
    pub fn is_late(&mut self, seen: &[(PathBuf, Option<FileId>)]) -> bool {
        let id_of = |path: &Path| {
            let held = open(path, OFlags::PATH | OFlags::CLOEXEC, Mode::empty()).ok()?;
            FileId::of(held.as_fd())
        };
        let late = seen.iter().filter_map(|(path, was)| {
            let now = id_of(path).filter(|now| Some(*now) != *was)?;
            Some((path.clone(), now))
        });
        let late: BTreeSet<_> = late.collect();
        let is_new = !late.is_subset(&self.late);
        self.late = late;
        is_new
    }

    /// Whether one of them could be there now.
    pub fn came(&mut self) -> bool {
        let mut some = false;
        let mut room = [std::mem::MaybeUninit::uninit(); 4096];
        let mut events = inotify::Reader::new(&self.watch, &mut room);
        while let Ok(event) = events.next() {
            let name = event
                .file_name()
                .map(|name| OsStr::from_bytes(name.to_bytes()));
            some |= match (name, self.names.get(&event.wd())) {
                (Some(name), Some(names)) => names.contains(name),
                // The folder itself has gone.
                (None, Some(_)) => true,
                (_, None) => false,
            };
        }
        some
    }
}

/// Whether a name on the list can stay there, for the lines that a profile brings.
pub fn is_possible(name: &str) -> bool {
    can_be_protected(name).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;

    fn home(folder: &Path) -> Home {
        fs::create_dir_all(folder.join("sam")).unwrap();
        Home::new(&folder.join("sam"), rustix::process::getuid().as_raw())
    }

    fn found(home: &Home, name: &str, is_usual: bool) -> Result<PathBuf, String> {
        match find(home, name, is_usual) {
            Found::Here(place) => Ok(place.path),
            Found::Missing => Err("missing".into()),
            Found::Not(why) => Err(why),
            Found::Hidden(why) => Err(why),
        }
    }

    #[test]
    fn a_link_leads_nowhere_else() {
        let folder = tempfile::tempdir().unwrap();
        let home = home(folder.path());
        let at = |name: &str| home.path.join(name);
        for name in [
            "Documents/Taxes",
            ".config/gh",
            "dotfiles/ssh",
            ".local/share",
        ] {
            fs::create_dir_all(at(name)).unwrap();
        }
        assert_eq!(found(&home, "~/.config/gh", true), Ok(at(".config/gh")));
        assert_eq!(found(&home, "~/.ssh", true), Err("missing".into()));
        // Some people keep their settings elsewhere.
        symlink("dotfiles/ssh", at(".ssh")).unwrap();
        assert_eq!(found(&home, "~/.ssh", true), Ok(at("dotfiles/ssh")));
        for (name, to) in [
            ("a", "/etc"),
            ("b", "/"),
            ("c", "."),
            ("d", ".config"),
            ("e", "/proc/self"),
            ("f", ".local/share"),
            ("g", "g"),
        ] {
            symlink(to, at(name)).unwrap();
            assert!(found(&home, &format!("~/{name}"), false).is_err(), "{to}");
            assert!(found(&home, &format!("~/{name}"), true).is_err(), "{to}");
        }
        assert_eq!(
            found(&home, "~/Documents/Taxes", false),
            Ok(at("Documents/Taxes"))
        );
        let Found::Here(place) = find(&home, "~/Documents/Taxes", false) else {
            panic!("it isn't there");
        };
        let above: Vec<PathBuf> = place
            .above
            .iter()
            .map(|(held, _)| path_of(held.as_fd()).unwrap())
            .collect();
        assert_eq!(above, [at("Documents")]);
        fs::write(at("file"), "").unwrap();
        // The owner can put a single file on the list. The usual ones are folders.
        assert_eq!(found(&home, "~/file", false), Ok(at("file")));
        assert_eq!(found(&home, "~/file", true), Err(NOT_A_FOLDER.into()));
    }

    #[test]
    fn what_is_in_the_trash() {
        let home = Home {
            path: "/home/sam".into(),
            user: 1000,
            drives: "/run/media".into(),
            kept: "/persistent/home/sam".into(),
        };
        for (item, is) in [
            ("/home/sam/.local/share/Trash/files/a", true),
            // Its folder was deleted, and not the thing by itself.
            ("/home/sam/.local/share/Trash/files/a/b", true),
            ("/home/sam/.local/share/Trash/files/a/../../../b", false),
            ("/home/sam/.local/share/Trash/files", false),
            ("/home/sam/.local/share/Trash/info/a", false),
            ("/run/media/sam/USB/.Trash-1000/files/a", true),
            ("/run/media/sam/USB/.Trash-1001/files/a", false),
            ("/run/media/sam/.Trash-1000/files/a", false),
            ("/etc/files/a", false),
        ] {
            assert_eq!(trash_of(&home, Path::new(item)).is_some(), is, "{item}");
        }
        assert_eq!(
            unescaped(r"/run/My\040Drive\134"),
            OsString::from("/run/My Drive\\")
        );
    }

    #[test]
    fn a_folder_that_comes_later() {
        let folder = tempfile::tempdir().unwrap();
        let home = home(folder.path());
        let mut expected = Expected::new().unwrap();
        let places = [home.whole("~/.config/gh"), home.whole("~/.ssh")];
        expected.wait_for(&places, &[]);
        assert!(!expected.came());
        fs::create_dir(home.path.join("other")).unwrap();
        assert!(!expected.came(), "nobody waits for this one");
        fs::create_dir(home.path.join(".config")).unwrap();
        assert!(expected.came());
        expected.wait_for(&places, &[]);
        fs::write(home.path.join(".config/other"), "").unwrap();
        assert!(!expected.came());
        fs::create_dir(home.path.join(".config/gh")).unwrap();
        assert!(expected.came());
        expected.wait_for(&places[1..], &[]);
        fs::create_dir(home.path.join(".ssh")).unwrap();
        assert!(expected.came());
    }

    /// An app makes `~/.config` and then its own folder in there, while the guard still looks.
    #[test]
    fn a_folder_that_comes_during_the_look() {
        let folder = tempfile::tempdir().unwrap();
        let home = home(folder.path());
        let place = home.whole("~/.config/gh");
        let mut expected = Expected::new().unwrap();
        expected.wait_for(std::slice::from_ref(&place), &[]);
        let missing = [(place.clone(), None)];
        assert!(!expected.is_late(&missing));
        fs::create_dir_all(&place).unwrap();
        expected.wait_for(std::slice::from_ref(&place), &[]);
        assert!(!expected.came(), "nobody would look again");
        assert!(expected.is_late(&missing));
        assert!(!expected.is_late(&missing), "that would never end");
        let Found::Here(found) = find(&home, "~/.config/gh", true) else {
            panic!("it isn't there");
        };
        assert!(!expected.is_late(&[(place.clone(), Some(found.id))]));
        // Many programs write a new file and put it in the place of the old one.
        fs::create_dir(home.path.join("new")).unwrap();
        fs::rename(home.path.join("new"), &place).unwrap();
        assert!(expected.is_late(&[(place, Some(found.id))]));
    }

    /// Any program can have a link lead somewhere else, and the folder that is behind it now has to be protected as well.
    #[test]
    fn a_link_that_leads_somewhere_else() {
        let folder = tempfile::tempdir().unwrap();
        let home = home(folder.path());
        let at = |name: &str| home.path.join(name);
        fs::create_dir_all(at("dotfiles/config/gh")).unwrap();
        fs::create_dir(at("other")).unwrap();
        symlink("dotfiles/config", at(".config")).unwrap();
        let mut expected = Expected::new().unwrap();
        expected.wait_for(&[], &[home.whole("~/.config/gh")]);
        fs::write(at("dotfiles/config/x"), "").unwrap();
        fs::write(at("x"), "").unwrap();
        assert!(!expected.came());
        symlink("other", at("new")).unwrap();
        fs::rename(at("new"), at(".config")).unwrap();
        assert!(expected.came());
    }

    #[test]
    fn the_folders_above_one_on_a_drive() {
        let folder = tempfile::tempdir().unwrap();
        let home = Home {
            drives: folder.path().canonicalize().unwrap().join("media"),
            ..home(folder.path())
        };
        let usb = home.drives.join("sam/USB");
        fs::create_dir_all(usb.join("Work/2026/Taxes")).unwrap();
        let above = |path: &Path| match single(&home, path, false) {
            Found::Here(place) => {
                let above = place.above.iter();
                above
                    .map(|(held, _)| path_of(held.as_fd()).unwrap())
                    .collect()
            }
            _ => Vec::new(),
        };
        assert_eq!(
            above(&usb.join("Work/2026/Taxes")),
            [usb.join("Work/2026"), usb.join("Work")]
        );
        assert!(above(&usb).is_empty(), "nobody can rename the drive itself");
    }
}
