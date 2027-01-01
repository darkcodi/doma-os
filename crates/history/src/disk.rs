//! The profile folder on the disk: what is in it, and replacing files without ever losing one.

use crate::beneath::{Root, kind};
use crate::error::{Error, Result, at, at_os};
use crate::git::Git;
use crate::tree::{Entry, Id, Kind, Name, Store, Tree};
use rustix::fs::{AtFlags, FileType, Mode, RenameFlags, Stat};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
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

impl Stamp {
    // The types of these fields differ between processors.
    #[allow(clippy::unnecessary_cast, clippy::useless_conversion)]
    fn of(about: &Stat) -> Stamp {
        Stamp {
            inode: about.st_ino as u64,
            size: about.st_size as u64,
            seconds: about.st_mtime as i64,
            nanoseconds: about.st_mtime_nsec as i64,
        }
    }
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
fn walk(root: &Root) -> Result<BTreeMap<Name, (Kind, Stamp)>> {
    let mut found = BTreeMap::new();
    let mut folders = vec![PathBuf::new()];
    while let Some(folder) = folders.pop() {
        let open = match root.folder(&folder) {
            Ok(Some(open)) => open,
            // Gone since its name was read, or something else by now.
            Ok(None) | Err(Error::InTheWay(_)) => continue,
            Err(error) => return Err(error),
        };
        for file in open.names()? {
            let relative = folder.join(&file);
            let Some(name) = Name::new(relative.as_os_str().as_bytes()) else {
                continue;
            };
            let about = match open.stat(&file) {
                Ok(about) => about,
                Err(rustix::io::Errno::NOENT) => continue,
                Err(e) => return Err(at_os(open.path().join(&file))(e)),
            };
            // A secret that was being written when the computer stopped. It isn't encrypted yet.
            if file.as_bytes().starts_with(b".doma-draft-") {
                continue;
            }
            let kind = match kind(&about) {
                FileType::Directory => {
                    folders.push(relative);
                    continue;
                }
                // Git refuses this one, because older versions of it could be tricked with it.
                FileType::Symlink if file.eq_ignore_ascii_case(".gitmodules") => continue,
                FileType::Symlink => Kind::Link,
                FileType::RegularFile if about.st_mode & 0o100 != 0 => Kind::Program,
                FileType::RegularFile => Kind::File,
                _ => continue,
            };
            found.insert(name, (kind, Stamp::of(&about)));
        }
    }
    Ok(found)
}

/// Every name in the folder, for tests.
#[cfg(test)]
pub(crate) fn look_names(root: &Path) -> Result<Vec<(Name, Kind)>> {
    let found = walk(&Root::open(root)?)?.into_iter();
    Ok(found.map(|(name, (kind, _))| (name, kind)).collect())
}

/// Reads the profile folder. `known` are the files that are in the repository already: a new file that a `.gitignore`
/// names is left out.
///
/// The IDs come from an index that Doma keeps for itself, so only files that changed since the last time are read.
/// Their contents aren't stored. [`Disk::store`] does that.
pub(crate) fn look(git: &Git, own: &Root, known: &Tree) -> Result<Disk> {
    let mut found = walk(&git.root()?)?;
    leave_out_ignored(git, &mut found, known)?;

    let ids = match ids(git, own, &found) {
        // An index is only a memory of what was read before. After a power cut it can be damaged.
        Err(Error::Git { .. }) => {
            own.remove("index").ok();
            ids(git, own, &found)?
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

fn ids(git: &Git, own: &Root, found: &BTreeMap<Name, (Kind, Stamp)>) -> Result<BTreeMap<Name, Id>> {
    const DOING: &str = "look at your profile folder";
    let index = &own.path().join("index");
    let listed = || -> Result<BTreeMap<Name, Id>> {
        if !own.has("index") {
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
        for name in listed()?.keys().filter(|n| !found.contains_key(*n)) {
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
    listed()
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
        let index = store.draft("disk-index")?;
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
pub(crate) struct Folder {
    root: Root,
    /// Where new files are written and old ones wait, on the same disk as the profile.
    aside: Root,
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

impl Folder {
    pub(crate) fn open(git: &Git, own: &Root) -> Result<Folder> {
        Ok(Folder {
            root: git.checkout().root()?,
            // Left behind by a run that was interrupted. Both the old and the new files of that run are in the repository.
            aside: own.fresh("aside")?,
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
            rustix::fs::syncfs(&self.aside).map_err(at_os(self.aside.path()))?;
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
        self.root.path().join(name.path())
    }

    fn keeps_changing(&self) -> Error {
        Error::KeepsChanging(self.root.path().into())
    }

    fn next_aside(&mut self) -> String {
        self.count += 1;
        self.count.to_string()
    }

    /// Opens the folder that a file is in. `None` if it doesn't exist. Never through a link, wherever one was put: a profile can hold links,
    /// and they can lead anywhere.
    fn parent<'n>(&self, name: &'n Name) -> Result<Option<(Root, &'n OsStr)>> {
        self.root.parent(name.path())
    }

    fn make_parents(&mut self, name: &Name) -> Result<()> {
        let mut folders: Vec<Name> = name.above().collect();
        folders.reverse();
        for folder in folders {
            let Some((parent, file)) = self.parent(&folder)? else {
                return Err(self.keeps_changing());
            };
            if parent.add_folder(file, 0o777)? {
                self.touch(&folder);
                self.done.push(Done::MadeFolder(folder));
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
        if kind == Kind::Link {
            let mut leads_to = Vec::new();
            content.read_to_end(&mut leads_to).map_err(at(&full))?;
            self.aside.link(&leads_to, &aside)?;
        } else {
            let aside_path = self.aside.path().join(&aside);
            let mut file = self.aside.create(&aside, 0o666)?;
            std::io::copy(content, &mut file).map_err(at(&full))?;
            let new = rustix::fs::fstat(&file).map_err(at_os(&aside_path))?;
            // Rights that the owner gave or took stay. The repository only knows whether a file is a program.
            let there = match self.parent(name) {
                Ok(Some((parent, file))) => parent.stat(file).ok(),
                _ => None,
            };
            let there = there.filter(|about| crate::beneath::kind(about) == FileType::RegularFile);
            let old = there.unwrap_or(new).st_mode & 0o777;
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
            return Err(self.keeps_changing());
        };
        self.touch(name);
        let Some(seen) = disk.stamps.get(name) else {
            // There was nothing, so there must be nothing now. An empty folder is nothing: Git doesn't know any.
            let add = |folder: &Self| {
                folder
                    .aside
                    .rename(&aside, &parent, file, RenameFlags::NOREPLACE)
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
        match self
            .aside
            .rename(&aside, &parent, file, RenameFlags::EXCHANGE)
        {
            Ok(()) => {}
            Err(rustix::io::Errno::NOENT) => return Err(self.keeps_changing()),
            Err(rustix::io::Errno::INVAL | rustix::io::Errno::NOSYS) => {
                return self.put_without_swap(name, &aside, *seen);
            }
            Err(e) => return Err(at_os(full)(e)),
        }
        // Now the old file is out of the way, and nobody can replace it any more. Was it the one that the caller saw?
        self.done.push(Done::Replaced(name.clone(), aside.clone()));
        if stamp(&self.aside, &aside) != Some(*seen) {
            return Err(self.keeps_changing());
        }
        Ok(())
    }

    /// For disks that can't swap two files. The old one is moved away first, so there is a moment without either.
    fn put_without_swap(&mut self, name: &Name, new: &str, seen: Stamp) -> Result<()> {
        let old = self.next_aside();
        let Some((parent, file)) = self.parent(name)? else {
            return Err(self.keeps_changing());
        };
        let full = self.full(name);
        parent
            .rename(file, &self.aside, &old, RenameFlags::empty())
            .map_err(at_os(&full))?;
        self.done.push(Done::Removed(name.clone(), old.clone()));
        if stamp(&self.aside, &old) != Some(seen) {
            return Err(self.keeps_changing());
        }
        self.aside
            .rename(new, &parent, file, RenameFlags::empty())
            .map_err(at_os(&full))?;
        self.done.push(Done::Added(name.clone()));
        Ok(())
    }

    fn remove(&mut self, name: &Name, disk: &Disk) -> Result<()> {
        let aside = self.next_aside();
        let (Some((parent, file)), Some(seen)) = (self.parent(name)?, disk.stamps.get(name)) else {
            return Err(self.keeps_changing());
        };
        match parent.rename(file, &self.aside, &aside, RenameFlags::empty()) {
            Ok(()) => {}
            Err(rustix::io::Errno::NOENT) => return Err(self.keeps_changing()),
            Err(e) => return Err(at_os(self.full(name))(e)),
        }
        self.touch(name);
        self.done.push(Done::Removed(name.clone(), aside.clone()));
        if stamp(&self.aside, &aside) != Some(*seen) {
            return Err(self.keeps_changing());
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
                    self.aside
                        .rename(aside, &parent, file, RenameFlags::EXCHANGE)
                }
                Done::Removed(_, aside) => {
                    self.aside
                        .rename(aside, &parent, file, RenameFlags::NOREPLACE)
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
            // One that was removed because it was empty can't be opened. The one above is on the list, too.
            if let Ok(Some(folder)) = self.root.folder(OsStr::from_bytes(&folder)) {
                folder.sync()?;
            }
        }
        Ok(())
    }

    /// Lets go of the old files. From here on, nothing can be put back.
    pub(crate) fn finish(self) -> Result<()> {
        self.aside.clear()
    }
}

fn stamp(folder: &Root, name: &str) -> Option<Stamp> {
    let about = folder.stat(name).ok()?;
    (kind(&about) != FileType::Directory).then(|| Stamp::of(&about))
}
