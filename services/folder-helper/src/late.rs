//! Catches files that were saved at the last moment.
//!
//! Between the last comparison and the mount, a program can still save something. That lands in the original, which is
//! hidden under the mount from then on. So the original is compared once more with what the manifest says. A power cut
//! in between changes nothing: the original is then in a previous root, untouched since.
//!
//! By now programs may have changed the kept folder too. A file that was saved late takes its place only if the one
//! there is still the copy made during the move. Otherwise both stay, and the late one gets a name of its own.

use crate::copy::{Copier, Known, Manifest, Side, same, same_apart_from_time};
use crate::disk::{self, Device, MAX_DEPTH, Mounts, Skip, Stat};
use crate::error::{Error, Result, Say};
use crate::holders;
use crate::job::{Job, NoSteps, Step};
use crate::meta::{self, Thing};
use crate::path::{self, Rel};
use crate::place::{Spot, folders_like, place_with_own_name};
use rustix::fd::{AsFd, BorrowedFd, OwnedFd};
use rustix::fs::RenameFlags;
use rustix::io::{self, Errno};
use std::collections::{HashMap, HashSet};
use std::ffi::{CStr, CString};

/// The two sides of a move whose copy is in place.
pub struct Late<'a> {
    pub job: Job<'a>,
    /// The original folder, hidden or in a previous root.
    pub original: &'a OwnedFd,
    /// The kept folder.
    pub kept: &'a OwnedFd,
    /// A folder on the same file system as the kept one, which only root can enter.
    pub desk: &'a OwnedFd,
    pub manifest: &'a mut Manifest,
    pub skip: &'a Skip,
    /// How the folder is called in messages.
    pub shown: String,
    /// Whose folder it is, for folders without a model.
    pub owner: (u32, u32),
}

/// What a look at the original has found.
#[derive(Default)]
pub struct Found {
    /// New or different since the copy was made. Folders come before what is in them.
    pub late: Vec<(Rel, Stat)>,
    /// Everything there is. For finding programs that have it open.
    pub inodes: HashSet<(Device, u64)>,
}

impl Late<'_> {
    /// Compares the original with the manifest. Changes nothing.
    pub fn look(&self) -> Result<Found> {
        let mut found = Found::default();
        let stat = disk::stat_open(self.original).or_say(|| self.cant(b""))?;
        self.note(&mut found, Vec::new(), stat);
        self.look_into(self.original.as_fd(), &Vec::new(), &mut found, 0)?;
        Ok(found)
    }

    fn note(&self, found: &mut Found, relative: Rel, stat: Stat) {
        found.inodes.insert((stat.device, stat.inode));
        let known = self.manifest.0.get(&relative);
        if !known.is_some_and(|k| k.settled && k.stat.untouched(&stat)) {
            found.late.push((relative, stat));
        }
    }

    fn look_into(
        &self,
        folder: BorrowedFd<'_>,
        at: &Rel,
        found: &mut Found,
        depth: usize,
    ) -> Result<()> {
        if depth > MAX_DEPTH {
            return Err(Error::failed(format!(
                "{} has too many folders inside each other.",
                self.shown
            )));
        }
        for name in disk::names(folder).or_say(|| self.cant(at))? {
            let relative = path::join(at, name.to_bytes());
            if self.skip.has(&relative) {
                continue;
            }
            let Some(stat) = disk::look(folder, &name).or_say(|| self.cant(&relative))? else {
                continue;
            };
            if !stat.is_folder() {
                self.note(found, relative, stat);
                continue;
            }
            match disk::open_folder(folder, name.to_bytes(), Mounts::Refuse) {
                Ok(inner) => {
                    self.note(found, relative.clone(), stat);
                    self.look_into(inner.as_fd(), &relative, found, depth + 1)?;
                }
                Err(Errno::NOENT | Errno::NOTDIR | Errno::LOOP) => {}
                // Somebody has mounted something here since. It isn't part of the folder.
                Err(Errno::XDEV) => {
                    tracing::warn!("{} was mounted meanwhile", self.show(&relative))
                }
                Err(e) => return Err(e).or_say(|| self.cant(&relative)),
            }
        }
        Ok(())
    }

    /// Brings what was found into the kept folder. Returns how many things that were.
    pub fn apply(&mut self, late: Vec<(Rel, Stat)>) -> Result<usize> {
        if late.is_empty() {
            return Ok(0);
        }
        let open = holders::everything_open().or_say(|| "Open files can't be looked up".into())?;
        let mut work = Applying {
            open,
            links: HashMap::new(),
            moved: HashMap::new(),
            new_folders: Vec::new(),
        };
        let count = late.len();
        for (relative, stat) in late {
            if stat.is_folder() {
                self.apply_folder(&mut work, relative, &stat)?;
            } else {
                self.apply_file(&mut work, relative, &stat)?;
            }
            self.job
                .steps
                .at(Step::Late)
                .or_say(|| format!("{} can't be put in place", self.shown))?;
        }
        // New folders get their times back once everything is in them, the innermost first.
        for (relative, stat) in work.new_folders.iter().rev() {
            let place = work.moved.get(relative).unwrap_or(relative);
            let (Ok(from), Ok(to)) = (
                disk::open_folder(self.original, relative, Mounts::Refuse),
                disk::open_folder(self.kept, place, Mounts::Refuse),
            ) else {
                continue;
            };
            meta::copy(Thing::Open(from.as_fd()), Thing::Open(to.as_fd()), stat)
                .or_say(|| self.cant(relative))?;
        }
        Ok(count)
    }

    fn apply_folder(&mut self, work: &mut Applying, relative: Rel, stat: &Stat) -> Result<()> {
        let known = self.manifest.0.get(&relative).cloned();
        let say = || self.cant(&relative);
        let mut copy = known.as_ref().map_or(0, |k| k.copy);
        let present = if relative.is_empty() {
            Some(disk::stat_open(self.kept).or_say(say)?)
        } else {
            let (folder, name) = path::split(&relative);
            let folder = self.kept_folder(work, folder).or_say(say)?;
            let name = disk::c_name(name).or_say(say)?;
            disk::look(&folder, &name).or_say(say)?
        };
        match (present, &known) {
            // Files were added to it or removed, or its owner or mode changed. The files have entries of their own.
            (Some(present), Some(known)) if present.is_folder() => {
                let untouched = present.mode == known.stat.mode
                    && present.uid == known.stat.uid
                    && present.gid == known.stat.gid;
                if untouched {
                    let place = work.moved.get(&relative).unwrap_or(&relative);
                    let from = disk::open_folder(self.original, &relative, Mounts::Refuse);
                    let to = disk::open_folder(self.kept, place, Mounts::Refuse);
                    if let (Ok(from), Ok(to)) = (from, to) {
                        let kept_times = Stat {
                            accessed: present.accessed,
                            modified: present.modified,
                            ..*stat
                        };
                        meta::copy(
                            Thing::Open(from.as_fd()),
                            Thing::Open(to.as_fd()),
                            &kept_times,
                        )
                        .or_say(say)?;
                    }
                }
            }
            // Removed from the kept folder since. It comes back only if there is something late in it.
            (None, Some(_)) => {}
            _ => {
                let made = self.kept_folder(work, &relative).or_say(say)?;
                copy = disk::stat_open(&made).or_say(say)?.inode;
                work.new_folders.push((relative.clone(), *stat));
            }
        }
        self.manifest.0.insert(
            relative,
            Known {
                stat: *stat,
                copy,
                proven: true,
                settled: true,
            },
        );
        Ok(())
    }

    /// Opens a folder in the kept one by the path it has in the original, and makes what is missing.
    fn kept_folder(&self, work: &mut Applying, relative: &[u8]) -> io::Result<OwnedFd> {
        let mut folder = disk::open_folder(self.kept, b"", Mounts::Refuse)?;
        if relative.is_empty() {
            return Ok(folder);
        }
        let (mut from, mut to) = (Rel::new(), Rel::new());
        for name in relative.split(|b| *b == b'/') {
            from = path::join(&from, name);
            to = match work.moved.get(&from) {
                Some(moved) => moved.clone(),
                None => path::join(&to, name),
            };
            let last = path::split(&to).1.to_vec();
            folder = match folders_like(&folder, &last, None, self.owner, false) {
                Ok(inner) => inner,
                // Meanwhile a file or a link has this name.
                Err(Errno::NOTDIR | Errno::LOOP) => {
                    let mut number = 2;
                    loop {
                        let own = disk::own_name(name, number);
                        match folders_like(&folder, &own, None, self.owner, false) {
                            Ok(inner) => {
                                let parent = path::split(&to).0.to_vec();
                                to = path::join(&parent, &own);
                                work.moved.insert(from.clone(), to.clone());
                                break inner;
                            }
                            Err(Errno::NOTDIR | Errno::LOOP) if number < 100_000 => number += 1,
                            Err(e) => return Err(e),
                        }
                    }
                }
                Err(e) => return Err(e),
            };
        }
        Ok(folder)
    }

    fn apply_file(&mut self, work: &mut Applying, relative: Rel, stat: &Stat) -> Result<()> {
        let (folder, name) = path::split(&relative);
        let Some((staged, copied)) = self.stage(folder, name, &relative, stat)? else {
            // Gone before it could be read, so it was only something in between.
            return Ok(());
        };
        let say = || self.cant(&relative);
        let name = disk::c_name(name).or_say(say)?;
        let target = self.kept_folder(work, folder).or_say(say)?;
        let from = Spot::new(self.desk, &staged);
        let to = Spot::new(&target, &name);

        // Another name of a file that has just been brought over.
        if stat.links > 1
            && let Some(first) = work.links.get(&(stat.device, stat.inode))
            && disk::look(&target, &name).or_say(say)?.is_none()
        {
            let (first_folder, first_name) = path::split(first);
            let linked = disk::open_folder(self.kept, first_folder, Mounts::Refuse).and_then(|f| {
                rustix::fs::linkat(
                    &f,
                    &*disk::c_name(first_name)?,
                    &target,
                    &*name,
                    rustix::fs::AtFlags::empty(),
                )
            });
            if linked.is_ok() {
                disk::remove(self.desk, &staged, &NoSteps).or_say(say)?;
                return self.remember(relative, copied, &target, &name);
            }
        }
        let known = self.manifest.0.get(&relative).cloned();
        let name = put(from, to, known.as_ref(), &work.open).or_say(say)?;
        if stat.links > 1 {
            let place = self.place_of(work, folder, name.to_bytes());
            work.links.insert((stat.device, stat.inode), place);
        }
        self.remember(relative, copied, &target, &name)
    }

    /// The path in the kept folder that belongs to a name in this folder of the original.
    fn place_of(&self, work: &Applying, folder: &[u8], name: &[u8]) -> Rel {
        let mut from = Rel::new();
        let mut to = Rel::new();
        for part in folder.split(|b| *b == b'/').filter(|p| !p.is_empty()) {
            from = path::join(&from, part);
            to = match work.moved.get(&from) {
                Some(moved) => moved.clone(),
                None => path::join(&to, part),
            };
        }
        path::join(&to, name)
    }

    fn remember(
        &mut self,
        relative: Rel,
        copied: Known,
        target: &OwnedFd,
        name: &CStr,
    ) -> Result<()> {
        let now = disk::look(target, name).or_say(|| self.cant(&relative))?;
        self.manifest.0.insert(
            relative,
            Known {
                copy: now.map_or(copied.copy, |n| n.inode),
                ..copied
            },
        );
        Ok(())
    }

    /// Makes a complete copy on the desk. `None` if the original is gone.
    fn stage(
        &self,
        folder: &[u8],
        name: &[u8],
        relative: &[u8],
        stat: &Stat,
    ) -> Result<Option<(CString, Known)>> {
        let say = || self.cant(relative);
        let folder = match disk::open_folder(self.original, folder, Mounts::Refuse) {
            Ok(folder) => folder,
            Err(Errno::NOENT | Errno::NOTDIR | Errno::LOOP) => return Ok(None),
            Err(e) => return Err(e).or_say(say),
        };
        let name = disk::c_name(name).or_say(say)?;
        let mut stat = *stat;
        for attempt in 0.. {
            disk::remove(self.desk, &name, &NoSteps).or_say(say)?;
            let mut copier = Copier::new(self.job, Skip::default(), self.shown.clone());
            let copied = copier.copy_one(
                folder.as_fd(),
                self.desk.as_fd(),
                self.desk.as_fd(),
                &name,
                relative,
                &stat,
            )?;
            match copied {
                // A file that keeps changing has somebody who has it open, and its turn comes again.
                Some(known) if known.settled || attempt >= 4 => return Ok(Some((name, known))),
                Some(_) => {}
                None => disk::remove(self.desk, &name, &NoSteps).or_say(say)?,
            }
            stat = match disk::look(&folder, &name).or_say(say)? {
                Some(now) if !now.is_folder() && attempt < 9 => now,
                _ => return Ok(None),
            };
        }
        Ok(None)
    }

    fn show(&self, relative: &[u8]) -> String {
        let relative = String::from_utf8_lossy(relative);
        let relative: String = relative.chars().filter(|c| !c.is_control()).collect();
        if relative.is_empty() {
            self.shown.clone()
        } else {
            format!("{}/{relative}", self.shown.trim_end_matches('/'))
        }
    }

    fn cant(&self, relative: &[u8]) -> String {
        format!("{} can't be compared once more", self.show(relative))
    }
}

struct Applying {
    /// Every file that a program has open right now.
    open: HashSet<(Device, u64)>,
    /// Files with several names that were brought over: where the first one is in the kept folder.
    links: HashMap<(Device, u64), Rel>,
    /// Folders that needed a name of their own, by their path in the original.
    moved: HashMap<Rel, Rel>,
    new_folders: Vec<(Rel, Stat)>,
}

/// Puts a finished file where it belongs. Returns the name it has now.
fn put(
    from: Spot<'_>,
    to: Spot<'_>,
    known: Option<&Known>,
    open: &HashSet<(Device, u64)>,
) -> io::Result<CString> {
    let new = disk::stat(from.folder, from.name)?;
    let mut present = disk::look(to.folder, to.name)?;
    if present.is_none() {
        match disk::rename_new(from.folder, from.name, to.folder, to.name) {
            Ok(()) => return Ok(to.name.to_owned()),
            Err(Errno::EXIST) => present = disk::look(to.folder, to.name)?,
            Err(e) => return Err(e),
        }
    }
    let Some(present) = present else {
        return Err(Errno::BUSY);
    };
    // Still the file that this move has put here, and nobody works with it.
    let is_ours = |stat: &Stat| {
        known.is_some_and(|k| {
            k.copy == stat.inode
                && k.stat.kind == stat.kind
                && k.stat.size == stat.size
                && k.stat.modified == stat.modified
        })
    };
    let (a, b) = (
        Side {
            folder: from.folder,
            name: from.name,
            stat: &new,
        },
        Side {
            folder: to.folder,
            name: to.name,
            stat: &present,
        },
    );
    let ours = is_ours(&present) && !open.contains(&(present.device, present.inode));
    let nothing_to_do = !present.is_folder()
        && if ours {
            same(a, b, true, &mut |_| {})?
        } else {
            same_apart_from_time(a, b, true, &mut |_| {})?
        };
    if nothing_to_do {
        disk::remove(from.folder, from.name, &NoSteps)?;
        return Ok(to.name.to_owned());
    }
    if ours {
        let swap = || {
            rustix::fs::renameat_with(
                from.folder,
                from.name,
                to.folder,
                to.name,
                RenameFlags::EXCHANGE,
            )
        };
        swap()?;
        // Somebody may have been faster by a moment. Their file is on the desk now, so look at it before it goes.
        let taken = disk::stat(from.folder, from.name)?;
        let in_use = holders::everything_open()?.contains(&(taken.device, taken.inode));
        if is_ours(&taken) && !in_use {
            disk::remove(from.folder, from.name, &NoSteps)?;
            return Ok(to.name.to_owned());
        }
        swap()?;
    }
    place_with_own_name(from, to.folder, to.name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::job::{Cancel, Quiet};
    use std::fs;
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
    use std::path::Path;

    struct Fixture {
        dir: tempfile::TempDir,
        cancel: Cancel,
        manifest: Manifest,
    }

    fn put(path: &Path, content: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    impl Fixture {
        /// A move that has been copied and is in place.
        fn new(files: &[(&str, &str)]) -> Self {
            let dir = tempfile::tempdir().unwrap();
            for folder in ["original", "kept", "desk"] {
                fs::create_dir(dir.path().join(folder)).unwrap();
            }
            for (path, content) in files {
                put(&dir.path().join("original").join(path), content);
            }
            let mut f = Fixture {
                dir,
                cancel: Cancel::new().unwrap(),
                manifest: Manifest::default(),
            };
            let cancel = Cancel::new().unwrap();
            let mut copier = Copier::new(job(&cancel), Skip::default(), "~/Sample");
            let (original, kept) = (f.fd("original"), f.fd("kept"));
            assert!(copier.copy(original.as_fd(), kept.as_fd()).unwrap());
            f.manifest = std::mem::take(&mut copier.manifest);
            f
        }
        fn fd(&self, name: &str) -> OwnedFd {
            disk::open_own(&self.dir.path().join(name)).unwrap()
        }
        fn original(&self, path: &str) -> std::path::PathBuf {
            self.dir.path().join("original").join(path)
        }
        fn kept(&self, path: &str) -> std::path::PathBuf {
            self.dir.path().join("kept").join(path)
        }
        fn read(&self, path: &str) -> String {
            fs::read_to_string(self.kept(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
        }
        fn catch_up(&mut self) -> usize {
            // What a power cut would leave behind, so that both ways are tested at once.
            let mut manifest = Manifest::from_bytes(&self.manifest.to_bytes()).unwrap();
            let (original, kept, desk) = (self.fd("original"), self.fd("kept"), self.fd("desk"));
            let mut late = Late {
                job: job(&self.cancel),
                original: &original,
                kept: &kept,
                desk: &desk,
                manifest: &mut manifest,
                skip: &Skip::default(),
                shown: "~/Sample".into(),
                owner: (
                    rustix::process::geteuid().as_raw(),
                    rustix::process::getegid().as_raw(),
                ),
            };
            let found = late.look().unwrap();
            let count = late.apply(found.late).unwrap();
            // Everything is known now, so there is nothing left to do.
            assert!(late.look().unwrap().late.is_empty());
            assert!(disk::names(&desk).unwrap().is_empty());
            count
        }
    }

    fn job(cancel: &Cancel) -> Job<'_> {
        Job {
            report: &Quiet,
            cancel,
            steps: &NoSteps,
        }
    }

    #[test]
    fn nothing_late_is_nothing_to_do() {
        let mut f = Fixture::new(&[("a", "a"), ("folder/b", "b")]);
        // The owner goes on working in the kept folder.
        put(&f.kept("a"), "newer");
        fs::remove_file(f.kept("folder/b")).unwrap();
        assert_eq!(f.catch_up(), 0);
        assert_eq!(f.read("a"), "newer");
        assert!(!f.kept("folder/b").exists());
    }

    #[test]
    fn late_files_arrive() {
        let mut f = Fixture::new(&[("notes", "old"), ("folder/b", "b"), ("replaced", "old")]);
        put(&f.original("notes"), "new");
        put(&f.original("folder/new/deep"), "deep");
        // The way most programs save: another file takes the name.
        put(&f.original(".replaced.tmp"), "new");
        fs::rename(f.original(".replaced.tmp"), f.original("replaced")).unwrap();
        fs::hard_link(f.original("folder/new/deep"), f.original("again")).unwrap();
        symlink("notes", f.original("link")).unwrap();
        fs::set_permissions(f.original("folder/b"), fs::Permissions::from_mode(0o600)).unwrap();
        assert!(f.catch_up() >= 6);
        assert_eq!(f.read("notes"), "new");
        assert_eq!(f.read("replaced"), "new");
        assert_eq!(f.read("folder/new/deep"), "deep");
        assert_eq!(
            fs::metadata(f.kept("again")).unwrap().ino(),
            fs::metadata(f.kept("folder/new/deep")).unwrap().ino()
        );
        assert_eq!(fs::read_link(f.kept("link")).unwrap(), Path::new("notes"));
        let mode = fs::metadata(f.kept("folder/b")).unwrap().mode();
        assert_eq!(mode & 0o777, 0o600);
        for path in ["notes", "folder/new", "folder/new/deep"] {
            assert_eq!(
                fs::metadata(f.kept(path)).unwrap().modified().unwrap(),
                fs::metadata(f.original(path)).unwrap().modified().unwrap(),
                "{path}"
            );
        }
        // A power cut right after that repeats everything, and finds that it is done.
        f.catch_up();
        assert_eq!(fs::read_dir(f.kept("")).unwrap().count(), 5);
    }

    #[test]
    fn both_versions_stay_when_both_changed() {
        let mut f = Fixture::new(&[("notes.txt", "old"), ("same", "old"), ("folder/x", "x")]);
        put(&f.kept("notes.txt"), "written into the kept folder");
        put(&f.original("notes.txt"), "saved late");
        put(&f.kept("same"), "both");
        put(&f.original("same"), "both");
        fs::remove_dir_all(f.kept("folder")).unwrap();
        put(&f.kept("folder"), "a file now");
        put(&f.original("folder/late"), "late");
        f.catch_up();
        assert_eq!(f.read("notes.txt"), "written into the kept folder");
        assert_eq!(f.read("notes 2.txt"), "saved late");
        assert_eq!(f.read("same"), "both");
        assert!(!f.kept("same 2").exists());
        assert_eq!(f.read("folder"), "a file now");
        assert_eq!(f.read("folder 2/late"), "late");
        f.catch_up();
        assert!(!f.kept("notes 3.txt").exists());
    }

    #[test]
    fn a_file_somebody_works_with_is_not_pulled_away() {
        let mut f = Fixture::new(&[("notes.txt", "old")]);
        put(&f.original("notes.txt"), "saved late");
        // Another program has the kept file open, although it hasn't changed anything yet.
        let mut child = std::process::Command::new("bash")
            .args(["-c", r#"exec 7>>"$0"; echo ready; read; echo more >&7"#])
            .arg(f.kept("notes.txt"))
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        use std::io::BufRead;
        std::io::BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        f.catch_up();
        drop(child.stdin.take());
        child.wait().unwrap();
        assert_eq!(f.read("notes.txt"), "oldmore\n");
        assert_eq!(f.read("notes 2.txt"), "saved late");
    }

    #[test]
    fn what_the_owner_deleted_comes_back_only_if_it_was_saved_late() {
        let mut f = Fixture::new(&[("folder/a", "a"), ("folder/b", "b")]);
        fs::remove_dir_all(f.kept("folder")).unwrap();
        put(&f.original("folder/b"), "late");
        f.catch_up();
        assert_eq!(f.read("folder/b"), "late");
        assert!(!f.kept("folder/a").exists());
    }

    #[test]
    fn a_new_mode_of_a_folder_arrives() {
        let mut f = Fixture::new(&[("folder/a", "a")]);
        fs::set_permissions(f.original("folder"), fs::Permissions::from_mode(0o700)).unwrap();
        f.catch_up();
        let mode = fs::metadata(f.kept("folder")).unwrap().mode();
        assert_eq!(mode & 0o777, 0o700);
    }
}
