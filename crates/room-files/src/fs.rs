//! Where everything is, and what the app may do there.

use crate::Folders;
use crate::disk::{self, Identity, Stat, beneath};
use crate::links;
use crate::nodes::{Nodes, Place, Side, Spot};
use doma_permissions::{App, Everywhere, Gate, Request, Verdict, written};
use rustix::fs::{Mode, OFlags};
use rustix::io::Errno;
use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

/// Why a call doesn't go on.
pub enum Stop {
    Error(Errno),
    /// The owner has to decide first. Then the whole call begins again with the answer.
    Ask(Request),
    /// Somebody else has a lock.
    Locked(crate::locks::Wait),
}

impl From<Errno> for Stop {
    fn from(error: Errno) -> Stop {
        Stop::Error(error)
    }
}

/// What the owner has answered while this one call was waiting.
pub type Answers = [(Request, Verdict)];

/// Something in a folder.
pub struct Found {
    pub place: Place,
    pub stat: Stat,
    /// The app may read it, or it is its own. Then the kernel may remember it for a moment.
    pub shown: bool,
}

/// Folders of Home that show in its listing before anybody has decided about them.
const USUAL: [&str; 7] = [
    "Desktop",
    "Documents",
    "Downloads",
    "Music",
    "Pictures",
    "Videos",
    "Projects",
];

/// Always the app's own, and bound over ours by the room.
pub const OWN_FOLDERS: [&str; 3] = [".config", ".cache", ".local"];

pub struct Fs {
    pub folders: Folders,
    home: OwnedFd,
    own: OwnedFd,
    empty: OwnedFd,
    home_dev: (u32, u32),
    pub uid: u32,
    pub gid: u32,
    pub gate: Arc<dyn Gate>,
    everywhere: RwLock<Everywhere>,
    /// The closed folders themselves, because their disk can also be mounted somewhere else.
    shut: RwLock<HashSet<Identity>>,
    usual: HashSet<OsString>,
    pub nodes: Mutex<Nodes>,
    /// Where the app has made files in this run beside one that it may change: what is there, and that one. By their places, because
    /// somebody else may write into such a file and give it another name. Then it is not the app's any more.
    made: Mutex<HashMap<Place, (Identity, Place)>>,
    /// Files of the owner that are open right now, and how often.
    in_use: Mutex<HashMap<Identity, usize>>,
    /// The names in the last folder whose disk doesn't tell `a` from `A`.
    exact: Mutex<Option<(Identity, HashSet<OsString>)>>,
    /// Nobody makes a link in the owner's folders while a folder with links is moved.
    pub moving: RwLock<()>,
}

impl Fs {
    pub fn new(folders: Folders, gate: Arc<dyn Gate>, everywhere: Everywhere) -> io::Result<Fs> {
        let private = |path: &Path| {
            let mut make = std::fs::DirBuilder::new();
            make.recursive(true).mode(0o700).create(path)
        };
        private(&folders.own)?;
        for name in OWN_FOLDERS {
            private(&folders.own.join(name))?;
        }
        let beside = folders.own.parent().ok_or(io::ErrorKind::InvalidInput)?;
        let empty = beside.join("empty");
        private(&empty)?;
        let open = |path: &Path| {
            let flags = OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC;
            rustix::fs::open(path, flags, Mode::empty())
        };
        let home = open(&folders.home)?;
        let home_dev = disk::stat(&home, OsStr::new(""))?.id.dev;
        let fs = Fs {
            home_dev,
            own: open(&folders.own)?,
            empty: open(&empty)?,
            home,
            uid: rustix::process::geteuid().as_raw(),
            gid: rustix::process::getegid().as_raw(),
            gate,
            everywhere: RwLock::default(),
            shut: RwLock::default(),
            usual: usual(&folders.home),
            nodes: Mutex::new(Nodes::new(folders.others.len())),
            made: Mutex::default(),
            in_use: Mutex::default(),
            exact: Mutex::default(),
            moving: RwLock::default(),
            folders,
        };
        fs.everywhere(everywhere);
        Ok(fs)
    }

    pub fn everywhere(&self, now: Everywhere) {
        let (now, shut) = self.with_real_folders(now);
        *self.shut.write().unwrap() = shut;
        *self.everywhere.write().unwrap() = now;
    }

    /// If the way to a closed folder goes over a link, the folder that it leads to is closed, too. The app would find it there.
    fn with_real_folders(&self, mut all: Everywhere) -> (Everywhere, HashSet<Identity>) {
        let mut shut = HashSet::new();
        let here = |open: &OwnedFd| {
            let path = rustix::fs::readlink(disk::path_of(open), Vec::new()).ok()?;
            Some(PathBuf::from(OsStr::from_bytes(path.as_bytes())))
        };
        let home = here(&self.home).unwrap_or_else(|| self.folders.home.clone());
        let mut real = |folder: &String| {
            let flags = OFlags::PATH | OFlags::CLOEXEC;
            let open = match folder.strip_prefix("~/") {
                Some(rel) => rustix::fs::openat(&self.home, rel, flags, Mode::empty()),
                None => rustix::fs::open(folder.as_str(), flags, Mode::empty()),
            };
            let open = open.ok()?;
            shut.extend(disk::stat(&open, OsStr::new("")).map(|stat| stat.id));
            let path = here(&open)?;
            let path = match path.strip_prefix(&home) {
                Ok(rel) => self.folders.home.join(rel),
                Err(_) => path,
            };
            written(&path, &self.folders.home).filter(|path| path != folder)
        };
        let more: Vec<String> = all.closed_folders.iter().filter_map(&mut real).collect();
        all.closed_folders.extend(more);
        (all, shut)
    }

    /// Whether this is a closed folder, by whatever way somebody has come to it.
    pub fn is_shut(&self, stat: &Stat) -> bool {
        self.shut.read().unwrap().contains(&stat.id)
    }

    // Places

    /// The number of a file as the app sees it. Those of other disks must not look like the ones of Home.
    pub fn number(&self, dev: (u32, u32), ino: u64) -> u64 {
        if dev == self.home_dev {
            return ino;
        }
        let disk = u64::from(dev.0 ^ dev.1.rotate_left(7)).wrapping_mul(0x9E37_79B9) & 0x7fff;
        ino ^ ((disk | 1) << 48)
    }

    pub fn open(&self, place: &Place, flags: OFlags, mode: Mode) -> Result<OwnedFd, Errno> {
        match (place.side, place.space) {
            (Side::Own, _) => beneath(&self.own, &place.rel, flags, mode),
            (Side::Empty, space) => {
                let rel = Path::new(&space.to_string()).join(&place.rel);
                beneath(&self.empty, &rel, flags, mode)
            }
            (Side::Owner, 0) => beneath(&self.home, &place.rel, flags, mode),
            // Drives come and go, so this one is looked up each time.
            (Side::Owner, space) => {
                let top = self.folders.others.get(space - 1).ok_or(Errno::NOENT)?;
                let flags_top = OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC;
                let top = rustix::fs::open(top, flags_top, Mode::empty())?;
                beneath(top, &place.rel, flags, mode)
            }
        }
    }

    /// The folder that something is in. A link in its place is `ESTALE`, so that the kernel looks at the names again.
    pub fn folder(&self, place: &Place) -> Result<OwnedFd, Errno> {
        let flags = OFlags::PATH | OFlags::DIRECTORY;
        match self.open(place, flags, Mode::empty()) {
            Err(Errno::LOOP | Errno::NOTDIR) => Err(Errno::STALE),
            other => other,
        }
    }

    pub fn around(&self, place: &Place) -> Result<OwnedFd, Errno> {
        self.folder(&place.parent().ok_or(Errno::BUSY)?)
    }

    pub fn stat(&self, place: &Place) -> Result<Stat, Errno> {
        match place.parent() {
            Some(folder) => disk::stat(self.folder(&folder)?, place.name()),
            None => disk::stat(self.folder(place)?, OsStr::new("")),
        }
    }

    /// The path outside of the room.
    pub fn path(&self, place: &Place) -> PathBuf {
        let top = match place.space {
            0 => &self.folders.home,
            other => &self.folders.others[other - 1],
        };
        match place.rel.as_os_str().is_empty() {
            true => top.clone(),
            false => top.join(&place.rel),
        }
    }

    /// Where a path of the owner is, if it is in one of our places.
    pub fn place_of(&self, path: &Path) -> Option<Place> {
        let others = self.folders.others.iter().enumerate();
        let mut spaces = others.map(|(n, top)| (n + 1, top)).collect::<Vec<_>>();
        spaces.push((0, &self.folders.home));
        spaces.into_iter().find_map(|(space, top)| {
            let rel = path.strip_prefix(top).ok()?.to_owned();
            let side = Side::Owner;
            Some(Place { side, space, rel })
        })
    }

    // Rights

    /// The path as the rules write it. For a name that isn't text it is the folder around it.
    fn words(&self, place: &Place, is_folder: bool) -> (String, bool) {
        let path = self.path(place);
        let mut at = path.as_path();
        loop {
            if let Some(words) = written(at, &self.folders.home) {
                return (words, is_folder || at != path);
            }
            match at.parent() {
                Some(parent) => at = parent,
                None => return ("/".into(), true),
            }
        }
    }

    pub fn request(&self, place: &Place, is_folder: bool, change: bool) -> Request {
        let (path, is_folder) = self.words(place, is_folder);
        Request::File {
            path,
            is_folder,
            change,
        }
    }

    /// Nobody gets this, by any name.
    pub fn closed(&self, place: &Place) -> bool {
        place.side == Side::Owner && {
            let words = self.words(place, false).0;
            self.everywhere.read().unwrap().closes(&words)
        }
    }

    /// What the answers say, without a note that anything was used or refused.
    pub fn look(&self, answers: &Answers, place: &Place, is_folder: bool, change: bool) -> Verdict {
        match place.side {
            Side::Owner => self.peek(answers, &self.request(place, is_folder, change)),
            _ => Verdict::Yes,
        }
    }

    fn peek(&self, answers: &Answers, request: &Request) -> Verdict {
        match answers.iter().find(|(asked, _)| asked == request) {
            Some((_, verdict)) => *verdict,
            None => self.gate.peek(request),
        }
    }

    /// The app has really used a right, or a no has stopped it. **Last used** and the balloon about an old no come from this.
    fn note(&self, answers: &Answers, request: &Request) {
        if !answers.iter().any(|(asked, _)| asked == request) {
            self.gate.look(request);
        }
    }

    /// Whether something in this folder is more closed than the folder itself. `None`: nobody knows.
    fn closed_inside(&self, place: &Place) -> Option<bool> {
        let folder = self.words(place, true).0;
        // The gate doesn't know what is behind a link.
        let ours = App::default().has_closed_inside(&self.everywhere.read().unwrap(), &folder);
        match ours {
            true => Some(true),
            false => self.gate.closed_inside(&folder),
        }
    }

    /// Whether the app may read everything in this folder, whatever its name is. Saves a look for each file.
    pub fn all_open(&self, answers: &Answers, place: &Place) -> bool {
        place.side != Side::Owner
            || (self.look(answers, place, true, false) == Verdict::Yes
                && self.closed_inside(place) == Some(false))
    }

    /// Whether a folder is still the owner's or still an empty one. If not, `ESTALE` lets the kernel look at the names again.
    pub fn still(&self, answers: &Answers, place: &Place) -> Result<(), Errno> {
        if place.side == Side::Own {
            return Ok(());
        }
        let owners = place.on(Side::Owner);
        let is_empty = self.look(answers, &owners, true, false) == Verdict::EmptyFolder;
        match is_empty == (place.side == Side::Empty) && !self.closed(&owners) {
            true => Ok(()),
            false => Err(Errno::STALE),
        }
    }

    /// Whether the app may do this. Without an answer, it is a question.
    pub fn right(
        &self,
        answers: &Answers,
        place: &Place,
        stat: &Stat,
        change: bool,
    ) -> Result<(), Stop> {
        if place.side != Side::Owner {
            return Ok(());
        }
        if self.closed(place) {
            return Err(Errno::NOENT.into());
        }
        let request = self.request(place, stat.is_folder(), change);
        match self.peek(answers, &request) {
            Verdict::Yes => {
                self.note(answers, &request);
                Ok(())
            }
            // The kernel looks at the name again, and finds the empty one.
            Verdict::EmptyFolder => Err(Errno::STALE.into()),
            _ if self.has_made(answers, place, &stat.id).is_some() => Ok(()),
            Verdict::Ask => Err(Stop::Ask(request)),
            Verdict::No => {
                self.note(answers, &request);
                Err(Errno::ACCESS.into())
            }
        }
    }

    /// Whether the app may make something that isn't there yet. If that is only because of a file beside it, it comes back.
    pub fn right_to_make(
        &self,
        answers: &Answers,
        place: &Place,
        folder: u64,
        is_folder: bool,
    ) -> Result<Option<Place>, Stop> {
        if place.side != Side::Owner {
            return Ok(None);
        }
        // It can't be made, so this says that something is there. Nothing else fits.
        if self.closed(place) {
            return Err(Errno::ACCESS.into());
        }
        let request = self.request(place, is_folder, true);
        let verdict = self.peek(answers, &request);
        match verdict {
            Verdict::Yes => {
                self.note(answers, &request);
                return Ok(None);
            }
            Verdict::EmptyFolder => return Err(Errno::STALE.into()),
            _ => {}
        }
        if !is_folder && let Some(beside) = self.beside(answers, place, folder) {
            return Ok(Some(beside));
        }
        if verdict == Verdict::Ask {
            return Err(Stop::Ask(request));
        }
        self.note(answers, &request);
        Err(Errno::ACCESS.into())
    }

    /// Programs save by writing a new file beside the old one and renaming it. So whoever may change a file may make one beside it, if
    /// its name says that it belongs to it or that it is there only for a while. This finds the file that it belongs to.
    fn beside(&self, answers: &Answers, place: &Place, folder: u64) -> Option<Place> {
        let around = place.parent()?;
        let may_change = |name: &OsStr| {
            let place = around.join(name);
            let yes = self.look(answers, &place, false, true) == Verdict::Yes;
            (yes && !self.closed(&place)).then_some(place)
        };
        let name = place.name().to_str()?;
        if starts_something(name) {
            return None;
        }
        for other in belongs_to(name) {
            if let Some(found) = may_change(OsStr::new(other)) {
                return Some(found);
            }
            // It is there for another file, and whoever saves that one may write into this one. Nobody waits for that here.
            let other = around.join(OsStr::new(other));
            if self.closed(&other) || self.stat(&other).is_ok() {
                return None;
            }
        }
        if !is_for_a_while(name) {
            return None;
        }
        let used = self.nodes.lock().unwrap().used_names(folder);
        used.iter().take(256).find_map(|name| may_change(name))
    }

    /// The file whose right counts for this one, if the app has made it here beside that.
    pub fn has_made(&self, answers: &Answers, place: &Place, id: &Identity) -> Option<Place> {
        let (made, beside) = self.made.lock().unwrap().get(place).cloned()?;
        if made != *id {
            return None;
        }
        let still = self.look(answers, &beside, false, true) == Verdict::Yes;
        still.then_some(beside)
    }

    /// Notes or forgets that the app has made a file here.
    pub fn made(&self, place: &Place, id: Identity, beside: Option<Place>) {
        let mut made = self.made.lock().unwrap();
        match beside {
            Some(beside) => made.insert(place.clone(), (id, beside)),
            None => made.remove(place),
        };
    }

    pub fn used(&self, id: Identity) {
        *self.in_use.lock().unwrap().entry(id).or_default() += 1;
    }

    pub fn unused(&self, id: Identity) {
        let mut all = self.in_use.lock().unwrap();
        if let Some(count) = all.get_mut(&id) {
            *count -= 1;
            if *count == 0 {
                all.remove(&id);
            }
        }
    }

    /// Whether a file is one that the app may read, has made, or has open.
    pub fn shown(&self, answers: &Answers, place: &Place, stat: &Stat) -> bool {
        place.side != Side::Owner
            || self.look(answers, place, stat.is_folder(), false) == Verdict::Yes
            || self.is_its_own(answers, place, &stat.id)
    }

    /// It has this file open, or has made it.
    fn is_its_own(&self, answers: &Answers, place: &Place, id: &Identity) -> bool {
        self.in_use.lock().unwrap().contains_key(id) || self.has_made(answers, place, id).is_some()
    }

    // Names

    /// Finds a name in a folder. `open` is that folder, if somebody has it open already.
    pub fn child(
        &self,
        answers: &Answers,
        folder: &Spot,
        name: &OsStr,
        open: Option<&OwnedFd>,
    ) -> Result<Found, Errno> {
        let place = match folder {
            Spot::Top | Spot::Others => return Err(Errno::NOENT),
            Spot::Home => {
                if let Some(found) = self.owners(answers, home(Side::Owner).join(name), None)? {
                    return Ok(found);
                }
                let place = self.new_at_home(answers, name);
                if place.side == Side::Owner {
                    return Err(Errno::NOENT);
                }
                place
            }
            Spot::In(place) if place.side == Side::Owner => {
                let found = self.owners(answers, place.join(name), open)?;
                return found.ok_or(Errno::NOENT);
            }
            Spot::In(place) => place.join(name),
        };
        let stat = match open {
            Some(open) => disk::stat(open, name)?,
            None => self.stat(&place)?,
        };
        Ok(Found {
            place,
            stat,
            shown: true,
        })
    }

    /// Where something new at the top of Home goes: into the app's own home, unless the owner has chosen a file with this name. He
    /// would look for it in vain. Hidden ones are always the app's own.
    pub fn new_at_home(&self, answers: &Answers, name: &OsStr) -> Place {
        let theirs = home(Side::Owner).join(name);
        let (words, is_around) = self.words(&theirs, false);
        let chosen = !is_around
            && !name.as_bytes().starts_with(b".")
            && self.gate.has_line(&words)
            && !self.closed(&theirs)
            && self.look(answers, &theirs, false, true) == Verdict::Yes;
        theirs.on(if chosen { Side::Owner } else { Side::Own })
    }

    /// The same for something of the owner. `None`: for the app, nothing is there.
    fn owners(
        &self,
        answers: &Answers,
        place: Place,
        open: Option<&OwnedFd>,
    ) -> Result<Option<Found>, Errno> {
        let hidden = place.space == 0
            && place.rel.parent().is_some_and(|p| p.as_os_str().is_empty())
            && place.name().as_bytes().starts_with(b".");
        // Only a line of its own gives such a file away. What the room binds over ours is never the owner's.
        if hidden
            && (OWN_FOLDERS.iter().any(|name| place.name() == *name)
                || self.look(answers, &place, false, false) != Verdict::Yes)
        {
            return Ok(None);
        }
        let mut request = self.request(&place, false, false);
        if let Request::File { path, .. } = &request
            && self.everywhere.read().unwrap().closes(path)
        {
            return Ok(None);
        }
        let around;
        let open = match open {
            Some(open) => open,
            None => {
                around = self.around(&place)?;
                &around
            }
        };
        let stat = match disk::stat(open, place.name()) {
            Ok(stat) => stat,
            Err(Errno::NOENT | Errno::NOTDIR) => return Ok(None),
            Err(error) => return Err(error),
        };
        if self.is_shut(&stat) {
            return Ok(None);
        }
        if !self.is_exact(open, place.name())? {
            return Ok(None);
        }
        if let Request::File { is_folder, .. } = &mut request {
            *is_folder |= stat.is_folder();
        }
        let verdict = self.peek(answers, &request);
        if verdict == Verdict::EmptyFolder {
            // If the folder around it is an empty one, too, then the app still has the owner's in its hand.
            let around = place.parent().filter(|p| !p.rel.as_os_str().is_empty());
            if around.is_some_and(|p| self.look(answers, &p, true, false) == Verdict::EmptyFolder) {
                return Err(Errno::STALE);
            }
            return match stat.is_folder() {
                true => self.emptied(place).map(Some),
                false => Ok(None),
            };
        }
        let shown = verdict == Verdict::Yes || self.is_its_own(answers, &place, &stat.id);
        Ok(Some(Found { place, stat, shown }))
    }

    /// The empty folder that the app sees in place of this one.
    fn emptied(&self, place: Place) -> Result<Found, Errno> {
        let place = place.on(Side::Empty);
        let mut at = PathBuf::from(place.space.to_string());
        let mut names = place.rel.iter();
        loop {
            // The app can write in there, so no link counts here either.
            let around = beneath(
                &self.empty,
                at.parent().unwrap_or(Path::new("")),
                OFlags::PATH | OFlags::DIRECTORY,
                Mode::empty(),
            )?;
            match rustix::fs::mkdirat(around, at.file_name().unwrap(), Mode::from(0o700)) {
                Ok(()) | Err(Errno::EXIST) => {}
                Err(error) => return Err(error),
            }
            match names.next() {
                Some(name) => at.push(name),
                None => break,
            }
        }
        let stat = self.stat(&place)?;
        Ok(Found {
            place,
            stat,
            shown: true,
        })
    }

    /// Whether the disk writes a name exactly so. On a stick with FAT, `SECRET` finds `Secret`, and no rule knows that name.
    fn is_exact(&self, folder: &OwnedFd, name: &OsStr) -> Result<bool, Errno> {
        if !disk::has_loose_names(folder) {
            return Ok(true);
        }
        let id = disk::stat(folder, OsStr::new(""))?.id;
        let mut exact = self.exact.lock().unwrap();
        if let Some((known, names)) = &*exact
            && *known == id
            && names.contains(name)
        {
            return Ok(true);
        }
        let flags = OFlags::RDONLY | OFlags::DIRECTORY;
        let names = disk::names(beneath(folder, Path::new(""), flags, Mode::empty())?)?;
        let names: HashSet<OsString> = names.into_iter().map(|(name, ..)| name).collect();
        let found = names.contains(name);
        *exact = Some((id, names));
        Ok(found)
    }

    /// What the app finds in a folder.
    pub fn listing(&self, answers: &Answers, folder: &Spot) -> Result<Vec<Listed>, Stop> {
        let mut all = Vec::new();
        let mut read = |place: &Place, keep: &dyn Fn(&OsStr) -> bool| -> Result<(), Errno> {
            let flags = OFlags::RDONLY | OFlags::DIRECTORY;
            let open = self.open(place, flags, Mode::empty())?;
            let dev = disk::stat(&open, OsStr::new(""))?.id.dev;
            let shut = self.shut.read().unwrap().clone();
            for (name, ino, kind) in disk::names(open)? {
                let is_shut = shut.iter().any(|id| (id.dev, id.ino) == (dev, ino));
                if keep(&name) && !is_shut {
                    let number = self.number(dev, ino);
                    all.push(Listed { name, number, kind });
                }
            }
            Ok(())
        };
        match folder {
            Spot::Top | Spot::Others => {}
            Spot::In(place) if place.side == Side::Owner => {
                let stat = self.stat(place)?;
                if self.closed(place) {
                    return Err(Errno::NOENT.into());
                }
                // A listing is whole or an error, also if something in the folder is allowed: whoever makes a copy the same as this one
                // would delete there what is missing here.
                self.right(answers, place, &stat, false)?;
                read(place, &|name| !self.closed(&place.join(name)))?;
            }
            Spot::In(place) => read(place, &|_| true)?,
            Spot::Home => {
                read(&home(Side::Own), &|_| true)?;
                let own: HashSet<OsString> = all.iter().map(|e| e.name.clone()).collect();
                let mut read = |keep: &dyn Fn(&OsStr) -> bool| -> Result<(), Errno> {
                    let flags = OFlags::RDONLY | OFlags::DIRECTORY;
                    let open = self.open(&home(Side::Owner), flags, Mode::empty())?;
                    for (name, ino, kind) in disk::names(open)? {
                        if !keep(&name) {
                            continue;
                        }
                        // The owner's goes first, as when the name is looked up.
                        all.retain(|e| !own.contains(&name) || e.name != name);
                        let number = self.number(self.home_dev, ino);
                        all.push(Listed { name, number, kind });
                    }
                    Ok(())
                };
                read(&|name| {
                    let child = home(Side::Owner).join(name);
                    if name.as_bytes().starts_with(b".") {
                        let ours = OWN_FOLDERS.iter().any(|own| name == *own);
                        return !ours && self.is_allowed(answers, &child);
                    }
                    !self.closed(&child)
                        && (self.usual.contains(name) || self.is_allowed(answers, &child))
                })?;
            }
        }
        Ok(all)
    }

    /// Whether the app has a yes for this one, or sees an empty folder there.
    fn is_allowed(&self, answers: &Answers, place: &Place) -> bool {
        let verdict = self.look(answers, place, false, false);
        matches!(verdict, Verdict::Yes | Verdict::EmptyFolder)
            || (!self.made.lock().unwrap().is_empty()
                && self
                    .stat(place)
                    .is_ok_and(|stat| self.has_made(answers, place, &stat.id).is_some()))
    }

    /// Whether a folder can go to another place. Rules go by paths, so nothing in it may be more closed than the folder itself. And
    /// a link in it must not lead out of what the app may see, once it is somewhere else.
    pub fn can_move(&self, answers: &Answers, from: &Place, to: &Place) -> Result<(), Errno> {
        /// More than this isn't looked at. Programs then copy, and each file is looked at by itself.
        const MOST: usize = 200_000;
        const MOST_WITH_RULES: usize = 20_000;
        let known = self.closed_inside(from);
        if known == Some(true) {
            return Err(Errno::BUSY);
        }
        let same_folder = from.parent() == to.parent();
        if known == Some(false) && same_folder {
            return Ok(());
        }
        let most = if known.is_some() {
            MOST
        } else {
            MOST_WITH_RULES
        };
        let mut folders = vec![from.clone()];
        let mut count = 0;
        while let Some(folder) = folders.pop() {
            let flags = OFlags::RDONLY | OFlags::DIRECTORY;
            let open = self.open(&folder, flags, Mode::empty())?;
            for (name, _, mut kind) in disk::names(open)? {
                count += 1;
                if count > most {
                    return Err(Errno::XDEV);
                }
                let child = folder.join(&name);
                if kind == rustix::fs::FileType::Unknown {
                    kind = self.stat(&child)?.kind();
                }
                let is_folder = kind == rustix::fs::FileType::Directory;
                if known.is_none()
                    && (self.closed(&child)
                        || self.look(answers, &child, is_folder, true) != Verdict::Yes)
                {
                    return Err(Errno::BUSY);
                }
                if is_folder {
                    folders.push(child);
                } else if kind == rustix::fs::FileType::Symlink && !same_folder {
                    let target = self.link(&child)?;
                    let below = child.rel.strip_prefix(&from.rel).unwrap();
                    let inside = below.parent().unwrap_or(Path::new(""));
                    let depth = inside.components().count();
                    if links::steps_up(&target) > depth || target.as_bytes().starts_with(b"/") {
                        let there = Place {
                            rel: to.rel.join(inside),
                            ..to.clone()
                        };
                        if !links::stays_inside(self, answers, &there, &target) {
                            return Err(Errno::PERM);
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// Where a link says that it leads.
    pub fn link(&self, place: &Place) -> Result<OsString, Errno> {
        let around = self.around(place)?;
        let target = rustix::fs::readlinkat(around, place.name(), Vec::new())?;
        Ok(OsStr::from_bytes(target.as_bytes()).to_owned())
    }
}

/// A line of a listing.
pub struct Listed {
    pub name: OsString,
    pub number: u64,
    pub kind: rustix::fs::FileType,
}

pub fn home(side: Side) -> Place {
    Place {
        side,
        space: 0,
        rel: PathBuf::new(),
    }
}

/// [`USUAL`], and what the owner calls them. An app would find those names in `user-dirs.dirs` anyway.
fn usual(home: &Path) -> HashSet<OsString> {
    let mut all: HashSet<OsString> = USUAL.iter().map(OsString::from).collect();
    let text = std::fs::read_to_string(home.join(".config/user-dirs.dirs")).unwrap_or_default();
    for line in text
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with("XDG_"))
    {
        let value = line.split_once('=').map_or("", |(_, value)| value);
        let below = value.trim_matches('"').strip_prefix("$HOME/");
        let first = below.and_then(|below| below.split('/').next());
        all.extend(first.filter(|name| !name.is_empty()).map(OsString::from));
    }
    all
}

/// The files that a name can belong to: `a.txt` for `a.txt~`, `.a.txt.swp`, `a.txt.Xy12Zw`, `.~lock.a.txt#` and `a.txt-journal`.
fn belongs_to(name: &str) -> Vec<&str> {
    let mut bare = vec![name];
    for front in [".~lock.", ".#", "~$", "._", "#", ".", "~"] {
        if let Some(rest) = name.strip_prefix(front) {
            bare.push(rest);
            break;
        }
    }
    let mut all = Vec::new();
    for bare in bare {
        let cuts = bare.char_indices().filter(|(_, c)| ".~#-_@".contains(*c));
        all.extend(cuts.map(|(at, _)| &bare[..at]));
        // Blender keeps `scene.blend1`
        all.push(bare.trim_end_matches(|c: char| c.is_ascii_digit()));
        all.push(bare);
    }
    all.retain(|other| !other.is_empty() && *other != name);
    all.sort_by_key(|other| std::cmp::Reverse(other.len()));
    all.dedup();
    all
}

/// Whether a file with this name is something that starts when somebody opens it, in Doma or in another file manager.
fn starts_something(name: &str) -> bool {
    const ENDS: [&str; 27] = [
        "desktop",
        "directory",
        "service",
        "sh",
        "bash",
        "zsh",
        "fish",
        "csh",
        "py",
        "pl",
        "rb",
        "lua",
        "run",
        "bin",
        "jar",
        "appimage",
        "deb",
        "rpm",
        "flatpak",
        "flatpakref",
        "flatpakrepo",
        "exe",
        "msi",
        "bat",
        "cmd",
        "com",
        "lnk",
    ];
    let end = name.rsplit_once('.').map(|(_, end)| end.to_lowercase());
    end.is_some_and(|end| ENDS.contains(&end.as_str()))
}

/// Names that programs give to a file which soon gets another name.
fn is_for_a_while(name: &str) -> bool {
    const FRONT: [&str; 4] = [".goutputstream-", ".org.chromium.", ".com.google.", ".tmp"];
    const END: [&str; 9] = [
        ".tmp",
        ".temp",
        ".part",
        ".crdownload",
        ".download",
        ".swp",
        ".swx",
        ".bak",
        "~",
    ];
    FRONT.iter().any(|front| name.starts_with(front))
        || END.iter().any(|end| name.ends_with(end))
        // vim tries with `4913` whether it can write in the folder.
        || name.bytes().all(|b| b.is_ascii_digit())
        // `sed -i`
        || (name.len() == 9 && name.starts_with("sed"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_says_what_it_belongs_to() {
        for name in [
            "a.txt~",
            ".a.txt.swp",
            "a.txt.Xy12Zw",
            ".~lock.a.txt#",
            ".#a.txt",
            "a.txt-journal",
            "a.txt1",
            "a.txt.part",
        ] {
            assert!(belongs_to(name).contains(&"a.txt"), "{name}");
        }
        for name in ["b.txt", "a.txt", "a", "aa.txt"] {
            assert!(!belongs_to(name).contains(&"a.txt"), "{name}");
        }
        assert!(is_for_a_while(".goutputstream-AB12CD") && is_for_a_while("4913"));
        assert!(!is_for_a_while(".envrc") && !is_for_a_while("evil.desktop"));
    }
}
