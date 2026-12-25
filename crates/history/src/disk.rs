//! The profile folder on the disk: what is in it, and replacing files without ever losing one.

use crate::error::{Error, Result, at, at_os};
use crate::git::Git;
use crate::tree::{Entry, Id, Kind, Name, Store, Tree};
use rustix::fs::{AtFlags, FileType, Mode, OFlags, RenameFlags, ResolveFlags};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs::File;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// Notices that a file was written to, or replaced by another one. The time of the last change of its name or rights
/// isn't part of it, because moving a file out of the way changes that.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stamp {
    inode: u64,
    size: u64,
    seconds: i64,
    nanoseconds: i64,
}

/// The files in the profile folder at one moment.
#[derive(Debug, Clone, Default)]
pub(crate) struct Disk {
    pub tree: Tree,
    stamps: BTreeMap<Name, Stamp>,
}

/// One file that becomes another one.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Move {
    pub name: Name,
    pub from: Option<Entry>,
    pub to: Option<Entry>,
}

impl Move {
    pub(crate) fn reversed(&self) -> Move {
        Move {
            name: self.name.clone(),
            from: self.to.clone(),
            to: self.from.clone(),
        }
    }
}

/// Files in the home folder are taken whatever a `.gitignore` says. Everywhere else, one is respected.
fn takes_everything(name: &Name) -> bool {
    let mut parts = name.bytes().split(|&b| b == b'/');
    match parts.next() {
        Some(b"home" | b"secrets") => true,
        Some(b"hosts") => matches!(parts.nth(1), Some(b"home" | b"secrets")),
        _ => false,
    }
}

/// Every file in the folder, without Git's own and those of repositories inside it: they are stored as plain files.
/// Pipes, sockets and devices have no content to store.
fn walk(root: &Path) -> Result<BTreeMap<Name, (Kind, Stamp)>> {
    let mut found = BTreeMap::new();
    let mut folders = vec![PathBuf::new()];
    while let Some(folder) = folders.pop() {
        let path = root.join(&folder);
        let entries = match std::fs::read_dir(&path) {
            Ok(entries) => entries,
            // Gone since its name was read.
            Err(e)
                if e.kind() == std::io::ErrorKind::NotFound && !folder.as_os_str().is_empty() =>
            {
                continue;
            }
            Err(e) => return Err(at(&path)(e)),
        };
        for entry in entries {
            let entry = entry.map_err(at(&path))?;
            let relative = folder.join(entry.file_name());
            let Some(name) = Name::new(relative.as_os_str().as_bytes()) else {
                continue;
            };
            let about = match entry.metadata() {
                Ok(about) => about,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(at(entry.path())(e)),
            };
            // A secret that was being written when the computer stopped. It isn't encrypted yet.
            if entry.file_name().as_bytes().starts_with(b".doma-draft-") {
                continue;
            }
            let kind = about.file_type();
            let kind = if kind.is_dir() {
                folders.push(relative);
                continue;
            } else if kind.is_symlink() {
                // Git refuses this one, because older versions of it could be tricked with it.
                if entry.file_name().eq_ignore_ascii_case(".gitmodules") {
                    continue;
                }
                Kind::Link
            } else if !kind.is_file() {
                continue;
            } else if about.mode() & 0o100 != 0 {
                Kind::Program
            } else {
                Kind::File
            };
            let stamp = Stamp {
                inode: about.ino(),
                size: about.size(),
                seconds: about.mtime(),
                nanoseconds: about.mtime_nsec(),
            };
            found.insert(name, (kind, stamp));
        }
    }
    Ok(found)
}

/// Every name in the folder, for tests.
#[cfg(test)]
pub(crate) fn look_names(root: &Path) -> Result<Vec<(Name, Kind)>> {
    let found = walk(root)?.into_iter();
    Ok(found.map(|(name, (kind, _))| (name, kind)).collect())
}

/// Reads the profile folder. `known` are the files that are in the repository already: a new file that a `.gitignore`
/// names is left out.
///
/// The IDs come from an index that Doma keeps for itself, so only files that changed since the last time are read.
/// Their contents aren't stored. [`Disk::store`] does that.
pub(crate) fn look(git: &Git, own: &Path, known: &Tree) -> Result<Disk> {
    let mut found = walk(&git.work)?;
    leave_out_ignored(git, &mut found, known)?;

    let index = own.join("index");
    let ids = match ids(git, &index, &found) {
        // An index is only a memory of what was read before. After a power cut it can be damaged.
        Err(Error::Git { .. }) => {
            std::fs::remove_file(&index).ok();
            ids(git, &index, &found)?
        }
        ids => ids?,
    };
    let mut disk = Disk::default();
    for (name, (kind, stamp)) in found {
        // Files that went away in between are gone, and that is all there is to say.
        if let Some(id) = ids.get(&name) {
            let id = id.clone();
            disk.tree.insert(name.clone(), Entry { kind, id });
            disk.stamps.insert(name, stamp);
        }
    }
    Ok(disk)
}

fn ids(
    git: &Git,
    index: &Path,
    found: &BTreeMap<Name, (Kind, Stamp)>,
) -> Result<BTreeMap<Name, Id>> {
    const DOING: &str = "look at your profile folder";
    let listed = |index: &Path| -> Result<BTreeMap<Name, Id>> {
        if !index.exists() {
            return Ok(BTreeMap::new());
        }
        let listed = git
            .call(DOING)
            .index(index)
            .args(["ls-files", "-s", "-z"])
            .run()?;
        let lines = listed.stdout.split(|&b| b == 0);
        Ok(lines.filter_map(index_line).collect())
    };
    let gone = {
        let mut gone = Vec::new();
        for name in listed(index)?.keys().filter(|n| !found.contains_key(*n)) {
            gone.extend(name.bytes());
            gone.push(0);
        }
        gone
    };
    if !gone.is_empty() {
        git.call(DOING)
            .index(index)
            .args(["update-index", "--force-remove", "-z", "--stdin"])
            .input(gone)
            .run()?;
    }
    update_index(git.call(DOING), index, found.keys(), false)?;
    listed(index)
}

/// A line of `git ls-files -s -z`.
pub(crate) fn index_entry(line: &[u8]) -> Option<(Name, Entry)> {
    let tab = line.iter().position(|&b| b == b'\t')?;
    let mut about = std::str::from_utf8(&line[..tab]).ok()?.split(' ');
    let kind = match about.next()? {
        "120000" => Kind::Link,
        "100755" => Kind::Program,
        _ => Kind::File,
    };
    let id = Id::new(about.next()?)?;
    Some((Name::new(&line[tab + 1..])?, Entry { kind, id }))
}

fn index_line(line: &[u8]) -> Option<(Name, Id)> {
    index_entry(line).map(|(name, entry)| (name, entry.id))
}

/// Waiting for the disk after every single file takes a second for about a hundred of them. From here on, all wait
/// together.
const MANY: usize = 32;

fn update_index<'a>(
    call: crate::git::Call<'_>,
    index: &Path,
    names: impl Iterator<Item = &'a Name>,
    store: bool,
) -> Result<()> {
    let mut input = Vec::new();
    for name in names {
        input.extend(name.bytes());
        input.push(0);
    }
    if input.is_empty() {
        return Ok(());
    }
    let mut call = call.index(index);
    if store && input.iter().filter(|&&byte| byte == 0).count() > MANY {
        // All of them in one file of Git's, so it waits for the disk only once.
        call = call.setting("core.bigFileThreshold=1");
    }
    call = call.args(["update-index", "--add", "--remove", "--replace"]);
    if !store {
        call = call.arg("--info-only");
    }
    call.args(["-z", "--stdin"]).input(input).run()?;
    Ok(())
}

fn leave_out_ignored(
    git: &Git,
    found: &mut BTreeMap<Name, (Kind, Stamp)>,
    known: &Tree,
) -> Result<()> {
    const DOING: &str = "look at your profile folder";
    let mut asked = Vec::new();
    for name in found.keys() {
        if !known.contains_key(name) && !takes_everything(name) {
            // A colon at the beginning would mean something else.
            asked.extend(b"./");
            asked.extend(name.bytes());
            asked.push(0);
        }
    }
    if asked.is_empty() {
        return Ok(());
    }
    let answer = git
        .call(DOING)
        .args(["check-ignore", "--no-index", "-z", "--stdin"])
        .input(asked)
        .output()?;
    match answer.code {
        Some(0) => {}
        // None of them is ignored.
        Some(1) => return Ok(()),
        _ => return Err(git.failed(DOING, &answer)),
    }
    for name in answer.stdout.split(|&b| b == 0).filter(|n| !n.is_empty()) {
        if let Some(name) = name.strip_prefix(b"./").and_then(Name::new) {
            found.remove(&name);
        }
    }
    Ok(())
}

impl Disk {
    /// Stores the contents of these files, so that they can become part of a version. A file that changed since it was
    /// looked at gets its present content, and [`Folder::put`] notices.
    pub(crate) fn store<'a>(
        &mut self,
        store: &Store,
        names: impl Iterator<Item = &'a Name>,
    ) -> Result<()> {
        const DOING: &str = "save your files";
        let index = store.temporary("disk-index");
        std::fs::remove_file(&index).ok();
        let names: Vec<&Name> = names.filter(|n| self.tree.contains_key(*n)).collect();
        if names.is_empty() {
            return Ok(());
        }
        update_index(store.call(DOING), &index, names.iter().copied(), true)?;
        let listed = store
            .call(DOING)
            .index(&index)
            .args(["ls-files", "-s", "-z"])
            .run()?;
        let lines = listed.stdout.split(|&b| b == 0);
        let ids: BTreeMap<Name, Id> = lines.filter_map(index_line).collect();
        for name in names {
            match (ids.get(name), self.tree.get_mut(name)) {
                (Some(id), Some(entry)) => entry.id = id.clone(),
                _ => {
                    self.tree.remove(name);
                }
            }
        }
        Ok(())
    }
}

/// Changes files in the profile folder. Until [`Folder::finish`], everything can be put back.
pub(crate) struct Folder<'a> {
    path: &'a Path,
    root: OwnedFd,
    /// Where new files are written and old ones wait, on the same disk as the profile.
    aside_path: PathBuf,
    aside: OwnedFd,
    count: usize,
    done: Vec<Done>,
    /// Folders to write out at the end, so that new names survive a power cut.
    touched: BTreeSet<Vec<u8>>,
}

enum Done {
    /// The old file waits under this name.
    Replaced(Name, String),
    Removed(Name, String),
    Added(Name),
    MadeFolder(Name),
    RemovedFolder(Name),
}

/// Never through a symbolic link, wherever one was put: a profile can hold links, and they can lead anywhere.
const INSIDE: ResolveFlags = ResolveFlags::BENEATH
    .union(ResolveFlags::NO_SYMLINKS)
    .union(ResolveFlags::NO_MAGICLINKS);
const FOLDER: OFlags = OFlags::DIRECTORY
    .union(OFlags::RDONLY)
    .union(OFlags::CLOEXEC);

impl<'a> Folder<'a> {
    pub(crate) fn open(path: &'a Path, own: &Path) -> Result<Folder<'a>> {
        let aside_path = own.join("aside");
        // Left behind by a run that was interrupted. Both the old and the new files of that run are in the repository.
        empty(&aside_path)?;
        std::fs::create_dir_all(&aside_path).map_err(at(&aside_path))?;
        Ok(Folder {
            path,
            root: rustix::fs::open(path, FOLDER, Mode::empty()).map_err(at_os(path))?,
            aside: rustix::fs::open(&aside_path, FOLDER, Mode::empty())
                .map_err(at_os(&aside_path))?,
            aside_path,
            count: 0,
            done: Vec::new(),
            touched: BTreeSet::new(),
        })
    }

    /// Makes all these changes. `disk` is what the caller saw: a file that has changed since is an error. After any error,
    /// call [`Folder::put_back`].
    pub(crate) fn change(&mut self, store: &Store, disk: &Disk, moves: &[Move]) -> Result<()> {
        let new: BTreeSet<&Name> = moves
            .iter()
            .filter(|m| m.to.is_some())
            .map(|m| &m.name)
            .collect();
        let folders: BTreeSet<Name> = new.iter().flat_map(|name| name.above()).collect();
        // A file where a folder has to be, or the other way round, has to go first.
        let in_the_way =
            |name: &Name| folders.contains(name) || name.above().any(|f| new.contains(&f));
        let (first, last): (Vec<&Move>, Vec<&Move>) = moves
            .iter()
            .filter(|m| m.to.is_none())
            .partition(|m| in_the_way(&m.name));
        for gone in first {
            self.remove(&gone.name, disk)?;
        }

        // The settings come after the files they name, so that nobody reads about a wallpaper that isn't there yet.
        let mut put: Vec<(&Move, &Entry)> = moves
            .iter()
            .filter_map(|m| Some((m, m.to.as_ref()?)))
            .collect();
        put.sort_by_key(|(m, _)| {
            let name = m.name.bytes();
            (name == b"doma.toml", name.ends_with(b".toml"))
        });
        let ids: Vec<&Id> = put.iter().map(|(_, to)| &to.id).collect();
        let many = put.len() > MANY;
        let mut written = Vec::new();
        store.each(&ids, |at, _, content| {
            let (change, to) = put[at];
            written.push(self.write(&change.name, to.kind, content, !many)?);
            Ok(())
        })?;
        if many {
            rustix::fs::syncfs(&self.aside).map_err(at_os(&self.aside_path))?;
        }
        for ((change, _), aside) in put.iter().zip(written) {
            self.put(&change.name, disk, aside)?;
        }

        for gone in last {
            self.remove(&gone.name, disk)?;
        }
        Ok(())
    }

    fn full(&self, name: &Name) -> PathBuf {
        self.path.join(name.path())
    }

    fn next_aside(&mut self) -> String {
        self.count += 1;
        self.count.to_string()
    }

    /// Opens the folder that a file is in. `None` if it doesn't exist.
    fn parent<'n>(&self, name: &'n Name) -> Result<Option<(OwnedFd, &'n OsStr)>> {
        let path = name.path();
        let file = path.file_name().unwrap_or_default();
        let parent = match path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent,
            _ => Path::new("."),
        };
        match rustix::fs::openat2(&self.root, parent, FOLDER, Mode::empty(), INSIDE) {
            Ok(folder) => Ok(Some((folder, file))),
            Err(rustix::io::Errno::NOENT) => Ok(None),
            // A file or link where the profile has a folder.
            Err(rustix::io::Errno::NOTDIR | rustix::io::Errno::LOOP) => {
                Err(Error::InTheWay(self.path.join(parent)))
            }
            Err(e) => Err(at_os(self.path.join(parent))(e)),
        }
    }

    fn make_parents(&mut self, name: &Name) -> Result<()> {
        let mut folders: Vec<Name> = name.above().collect();
        folders.reverse();
        for folder in folders {
            let Some((parent, file)) = self.parent(&folder)? else {
                return Err(Error::KeepsChanging(self.path.into()));
            };
            match rustix::fs::mkdirat(&parent, file, Mode::from_raw_mode(0o777)) {
                Ok(()) => {
                    self.touch(&folder);
                    self.done.push(Done::MadeFolder(folder));
                }
                Err(rustix::io::Errno::EXIST) => {}
                Err(e) => return Err(at_os(self.full(&folder))(e)),
            }
        }
        Ok(())
    }

    /// Remembers to write out the folder that `name` is in.
    fn touch(&mut self, name: &Name) {
        let folder = name.above().next();
        self.touched
            .insert(folder.map_or_else(|| b".".to_vec(), |f| f.bytes().to_vec()));
    }

    /// Writes a new file where the owner doesn't see it. Returns its name there. It has to be on the disk before
    /// [`Folder::put`] swaps it in, so either this waits for that or the caller does.
    fn write(
        &mut self,
        name: &Name,
        kind: Kind,
        content: &mut dyn std::io::Read,
        wait: bool,
    ) -> Result<String> {
        let full = self.full(name);
        let aside = self.next_aside();
        let aside_path = self.aside_path.join(&aside);
        if kind == Kind::Link {
            let mut leads_to = Vec::new();
            content.read_to_end(&mut leads_to).map_err(at(&full))?;
            rustix::fs::symlinkat(OsStr::from_bytes(&leads_to), &self.aside, &aside)
                .map_err(at_os(&full))?;
        } else {
            let mut file = File::create_new(&aside_path).map_err(at(&aside_path))?;
            std::io::copy(content, &mut file).map_err(at(&full))?;
            let new = file.metadata().map_err(at(&aside_path))?.mode() & 0o777;
            // Rights that the owner gave or took stay. The repository only knows whether a file is a program.
            let old = match std::fs::symlink_metadata(&full) {
                Ok(about) if about.is_file() => about.mode() & 0o777,
                _ => new,
            };
            let runs = (old & 0o444) >> 2;
            let mode = match kind {
                Kind::Program => old | runs | 0o100,
                _ => old & !0o111,
            };
            rustix::fs::fchmod(&file, Mode::from_raw_mode(mode)).map_err(at_os(&aside_path))?;
            if wait {
                file.sync_all().map_err(at(&full))?;
            }
        }
        Ok(aside)
    }

    /// Swaps in a file that has been written completely.
    fn put(&mut self, name: &Name, disk: &Disk, aside: String) -> Result<()> {
        let full = self.full(name);
        self.make_parents(name)?;
        let Some((parent, file)) = self.parent(name)? else {
            return Err(Error::KeepsChanging(self.path.into()));
        };
        self.touch(name);
        let Some(seen) = disk.stamps.get(name) else {
            // There was nothing, so there must be nothing now. An empty folder is nothing: Git doesn't know any.
            let add = |folder: &Self| {
                rename(&folder.aside, &aside, &parent, file, RenameFlags::NOREPLACE)
            };
            let mut added = add(self);
            if matches!(added, Err(rustix::io::Errno::EXIST))
                && rustix::fs::unlinkat(&parent, file, AtFlags::REMOVEDIR).is_ok()
            {
                self.done.push(Done::RemovedFolder(name.clone()));
                added = add(self);
            }
            return match added {
                Ok(()) => {
                    self.done.push(Done::Added(name.clone()));
                    Ok(())
                }
                Err(rustix::io::Errno::EXIST) => Err(Error::InTheWay(full)),
                Err(e) => Err(at_os(full)(e)),
            };
        };
        match rename(&self.aside, &aside, &parent, file, RenameFlags::EXCHANGE) {
            Ok(()) => {}
            Err(rustix::io::Errno::NOENT) => return Err(Error::KeepsChanging(self.path.into())),
            Err(rustix::io::Errno::INVAL | rustix::io::Errno::NOSYS) => {
                return self.put_without_swap(name, &aside, *seen);
            }
            Err(e) => return Err(at_os(full)(e)),
        }
        // Now the old file is out of the way, and nobody can replace it any more. Was it the one that the caller saw?
        self.done.push(Done::Replaced(name.clone(), aside.clone()));
        if stamp(&self.aside, OsStr::new(&aside)) != Some(*seen) {
            return Err(Error::KeepsChanging(self.path.into()));
        }
        Ok(())
    }

    /// For disks that can't swap two files. The old one is moved away first, so there is a moment without either.
    fn put_without_swap(&mut self, name: &Name, new: &str, seen: Stamp) -> Result<()> {
        let old = self.next_aside();
        let Some((parent, file)) = self.parent(name)? else {
            return Err(Error::KeepsChanging(self.path.into()));
        };
        let full = self.full(name);
        rename(&parent, file, &self.aside, &old, RenameFlags::empty()).map_err(at_os(&full))?;
        self.done.push(Done::Removed(name.clone(), old.clone()));
        if stamp(&self.aside, OsStr::new(&old)) != Some(seen) {
            return Err(Error::KeepsChanging(self.path.into()));
        }
        rename(&self.aside, new, &parent, file, RenameFlags::empty()).map_err(at_os(&full))?;
        self.done.push(Done::Added(name.clone()));
        Ok(())
    }

    fn remove(&mut self, name: &Name, disk: &Disk) -> Result<()> {
        let aside = self.next_aside();
        let (Some((parent, file)), Some(seen)) = (self.parent(name)?, disk.stamps.get(name)) else {
            return Err(Error::KeepsChanging(self.path.into()));
        };
        match rename(&parent, file, &self.aside, &aside, RenameFlags::empty()) {
            Ok(()) => {}
            Err(rustix::io::Errno::NOENT) => return Err(Error::KeepsChanging(self.path.into())),
            Err(e) => return Err(at_os(self.full(name))(e)),
        }
        self.touch(name);
        self.done.push(Done::Removed(name.clone(), aside.clone()));
        if stamp(&self.aside, OsStr::new(&aside)) != Some(*seen) {
            return Err(Error::KeepsChanging(self.path.into()));
        }
        // A folder that is empty now was only there for its files.
        for folder in name.above() {
            let Some((parent, file)) = self.parent(&folder)? else {
                break;
            };
            if rustix::fs::unlinkat(&parent, file, AtFlags::REMOVEDIR).is_err() {
                break;
            }
            self.touch(&folder);
            self.done.push(Done::RemovedFolder(folder));
        }
        Ok(())
    }

    /// Undoes everything, the last change first.
    pub(crate) fn put_back(&mut self) -> Result<()> {
        while let Some(done) = self.done.pop() {
            let name = match &done {
                Done::Replaced(name, _)
                | Done::Removed(name, _)
                | Done::Added(name)
                | Done::MadeFolder(name)
                | Done::RemovedFolder(name) => name.clone(),
            };
            let full = self.full(&name);
            let Some((parent, file)) = self.parent(&name)? else {
                continue;
            };
            let result = match &done {
                Done::Replaced(_, aside) => {
                    rename(&self.aside, aside, &parent, file, RenameFlags::EXCHANGE)
                }
                Done::Removed(_, aside) => {
                    rename(&self.aside, aside, &parent, file, RenameFlags::NOREPLACE)
                }
                Done::Added(_) => rustix::fs::unlinkat(&parent, file, AtFlags::empty()),
                Done::MadeFolder(_) => {
                    // Somebody may have put something into it. Then it stays.
                    let _ = rustix::fs::unlinkat(&parent, file, AtFlags::REMOVEDIR);
                    Ok(())
                }
                Done::RemovedFolder(_) => {
                    match rustix::fs::mkdirat(&parent, file, Mode::from_raw_mode(0o777)) {
                        Err(rustix::io::Errno::EXIST) => Ok(()),
                        made => made,
                    }
                }
            };
            result.map_err(at_os(full))?;
        }
        Ok(())
    }

    /// Waits until the new names are on the disk for good.
    pub(crate) fn sync(&mut self) -> Result<()> {
        for folder in std::mem::take(&mut self.touched) {
            let path = Path::new(OsStr::from_bytes(&folder));
            // One that was removed because it was empty can't be opened. The one above is on the list, too.
            if let Ok(folder) = rustix::fs::openat2(&self.root, path, FOLDER, Mode::empty(), INSIDE)
            {
                rustix::fs::fsync(&folder).map_err(at_os(self.path.join(path)))?;
            }
        }
        Ok(())
    }

    /// Lets go of the old files. From here on, nothing can be put back.
    pub(crate) fn finish(self) -> Result<()> {
        empty(&self.aside_path)
    }
}

/// Removes everything in one of Doma's own folders.
pub(crate) fn empty(folder: &Path) -> Result<()> {
    let entries = match std::fs::read_dir(folder) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        entries => entries.map_err(at(folder))?,
    };
    for entry in entries {
        let path = entry.map_err(at(folder))?.path();
        let removed = if path.symlink_metadata().is_ok_and(|about| about.is_dir()) {
            std::fs::remove_dir_all(&path)
        } else {
            std::fs::remove_file(&path)
        };
        removed.map_err(at(&path))?;
    }
    Ok(())
}

fn rename(
    from: impl AsFd,
    old: impl AsRef<OsStr>,
    to: impl AsFd,
    new: impl AsRef<OsStr>,
    how: RenameFlags,
) -> rustix::io::Result<()> {
    rustix::fs::renameat_with(from, old.as_ref(), to, new.as_ref(), how)
}

fn stamp(folder: impl AsFd, name: &OsStr) -> Option<Stamp> {
    let about = rustix::fs::statat(folder, name, AtFlags::SYMLINK_NOFOLLOW).ok()?;
    let kind = FileType::from_raw_mode(about.st_mode);
    // The types of these fields differ between processors.
    #[allow(clippy::unnecessary_cast, clippy::useless_conversion)]
    (kind != FileType::Directory).then_some(Stamp {
        inode: about.st_ino as u64,
        size: about.st_size as u64,
        seconds: about.st_mtime as i64,
        nanoseconds: about.st_mtime_nsec as i64,
    })
}
