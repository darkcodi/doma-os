//! Moves a finished copy to its final place by giving it another name, which is one step however large it is.
//!
//! Usually nothing is there yet. If something is, both stay: folders are put together, and where two files have the
//! same name, the one that was there keeps it and the new one gets a name of its own.

use crate::copy::{Manifest, Side, same_apart_from_time};
use crate::disk::{self, Mounts, Stat};
use crate::job::{Step, Steps};
use crate::meta::{self, Thing};
use crate::path::{self, Rel};
use rustix::fd::{AsFd, BorrowedFd, OwnedFd};
use rustix::fs::{AtFlags, Mode};
use rustix::io::{self, Errno};
use std::ffi::{CStr, CString};

/// A name in an open folder.
#[derive(Clone, Copy)]
pub struct Spot<'a> {
    pub folder: BorrowedFd<'a>,
    pub name: &'a CStr,
}

impl<'a> Spot<'a> {
    pub fn new(folder: &'a OwnedFd, name: &'a CStr) -> Self {
        Spot {
            folder: folder.as_fd(),
            name,
        }
    }

    fn look(&self) -> io::Result<Option<Stat>> {
        disk::look(self.folder, self.name)
    }
}

/// What to do with a new file when another one has its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Conflict {
    /// The new one gets a name of its own.
    OwnName,
    /// The new one stays where it is.
    Leave,
}

/// Moves `from` to `to`. Can be repeated after a power cut: what has moved already is no longer at `from`.
///
/// `manifest` knows the times that folders had before their files moved out of them.
pub fn merge(
    from: Spot<'_>,
    to: Spot<'_>,
    conflict: Conflict,
    manifest: &Manifest,
    steps: &dyn Steps,
) -> io::Result<()> {
    merge_at(from, to, conflict, manifest, &Vec::new(), steps)
}

fn merge_at(
    from: Spot<'_>,
    to: Spot<'_>,
    conflict: Conflict,
    manifest: &Manifest,
    at: &Rel,
    steps: &dyn Steps,
) -> io::Result<()> {
    match disk::rename_new(from.folder, from.name, to.folder, to.name) {
        Ok(()) => return steps.at(Step::Placing),
        Err(Errno::NOENT) if from.look()?.is_none() => return Ok(()),
        Err(Errno::EXIST) => {}
        Err(e) => return Err(e),
    }
    let (Some(new), Some(present)) = (from.look()?, to.look()?) else {
        // Somebody took it away in this instant.
        return disk::rename_new(from.folder, from.name, to.folder, to.name);
    };
    if new.is_folder() && present.is_folder() {
        let source = disk::open_folder(from.folder, from.name.to_bytes(), Mounts::Refuse)?;
        let target = match disk::open_folder(to.folder, to.name.to_bytes(), Mounts::Refuse) {
            // Something is mounted here, such as a drive. Nothing can be moved into it, and the rest must still arrive.
            Err(Errno::XDEV) if conflict == Conflict::Leave => return Ok(()),
            target => target?,
        };
        for name in disk::names(&source)? {
            merge_at(
                Spot::new(&source, &name),
                Spot::new(&target, &name),
                conflict,
                manifest,
                &path::join(at, name.to_bytes()),
                steps,
            )?;
        }
        if conflict == Conflict::OwnName {
            let stat = manifest.0.get(at).map_or(new, |k| k.stat);
            meta::copy(
                Thing::Open(source.as_fd()),
                Thing::Open(target.as_fd()),
                &stat,
            )?;
        }
        return match rustix::fs::unlinkat(from.folder, from.name, AtFlags::REMOVEDIR) {
            Ok(()) => steps.at(Step::Placing),
            Err(Errno::NOTEMPTY | Errno::EXIST) if conflict == Conflict::Leave => Ok(()),
            Err(e) => Err(e),
        };
    }
    if conflict == Conflict::Leave {
        return Ok(());
    }
    if is_same(from, &new, to, &present)? {
        disk::remove(from.folder, from.name, steps)?;
        return Ok(());
    }
    place_with_own_name(from, to.folder, to.name)?;
    steps.at(Step::Placing)
}

/// Moves `from` into a folder under the first free name after `name`: `notes 2.txt`, `notes 3.txt`. If the same file
/// is there under one of these names, that is the one. Returns the name.
pub fn place_with_own_name(from: Spot<'_>, to: BorrowedFd<'_>, name: &CStr) -> io::Result<CString> {
    let new = from.look()?.ok_or(Errno::NOENT)?;
    for number in 2..100_000 {
        let own = disk::c_name(&disk::own_name(name.to_bytes(), number))?;
        let spot = Spot {
            folder: to,
            name: &own,
        };
        if let Some(present) = spot.look()? {
            if !new.is_folder() && is_same(from, &new, spot, &present)? {
                disk::remove(from.folder, from.name, &crate::job::NoSteps)?;
                return Ok(own);
            }
            continue;
        }
        match disk::rename_new(from.folder, from.name, to, &own) {
            Ok(()) => return Ok(own),
            Err(Errno::EXIST) => {}
            Err(e) => return Err(e),
        }
    }
    Err(Errno::EXIST)
}

fn is_same<'a>(a: Spot<'a>, a_stat: &'a Stat, b: Spot<'a>, b_stat: &'a Stat) -> io::Result<bool> {
    if a_stat.is_folder() || b_stat.is_folder() {
        return Ok(false);
    }
    let side = |spot: Spot<'a>, stat: &'a Stat| Side {
        folder: spot.folder,
        name: spot.name,
        stat,
    };
    same_apart_from_time(side(a, a_stat), side(b, b_stat), true, &mut |_| {})
}

/// Opens the folders on a path, and makes those that are missing with the owner, mode and attributes they have in
/// `model`. Where the model has none either, they belong to this person and are closed to others.
///
/// If something that isn't a folder is in the way, it gets a name of its own when `clear_the_way` says so.
pub fn folders_like(
    at: &OwnedFd,
    relative: &[u8],
    model: Option<&OwnedFd>,
    (uid, gid): (u32, u32),
    clear_the_way: bool,
) -> io::Result<OwnedFd> {
    let mut folder = disk::open_folder(at, b"", Mounts::Cross)?;
    if relative.is_empty() {
        return Ok(folder);
    }
    let mut done = Rel::new();
    for name in relative.split(|b| *b == b'/') {
        done = path::join(&done, name);
        let c = disk::c_name(name)?;
        folder = match disk::open_folder(&folder, name, Mounts::Refuse) {
            Ok(inner) => inner,
            Err(e @ (Errno::NOENT | Errno::NOTDIR | Errno::LOOP)) => {
                if e != Errno::NOENT {
                    if !clear_the_way {
                        return Err(e);
                    }
                    place_with_own_name(Spot::new(&folder, &c), folder.as_fd(), &c)?;
                }
                let inner = make_like(&folder, &c, &done, model, (uid, gid))?;
                match inner {
                    Some(inner) => inner,
                    None => disk::open_folder(&folder, name, Mounts::Refuse)?,
                }
            }
            Err(e) => return Err(e),
        };
    }
    Ok(folder)
}

/// Makes one folder. `None` if somebody else has just made it.
fn make_like(
    folder: &OwnedFd,
    name: &CStr,
    relative: &[u8],
    model: Option<&OwnedFd>,
    (uid, gid): (u32, u32),
) -> io::Result<Option<OwnedFd>> {
    match rustix::fs::mkdirat(folder, name, Mode::from_raw_mode(0o700)) {
        Ok(()) => {}
        Err(Errno::EXIST) => return Ok(None),
        Err(e) => return Err(e),
    }
    let made = disk::open_folder(folder, name.to_bytes(), Mounts::Refuse)?;
    // The folder it is in may belong to somebody who has just put another one here.
    let mine = rustix::process::geteuid().as_raw();
    if disk::stat_open(&made)?.uid != mine || !disk::names(&made)?.is_empty() {
        return Ok(Some(made));
    }
    let model = model.and_then(|m| disk::open_folder(m, relative, Mounts::Refuse).ok());
    match model {
        Some(model) => {
            let mut stat = disk::stat_open(&model)?;
            // An installer or a restored backup may have made the way to a kept folder as root. In a home folder, that
            // would lock its owner out of everything next to it.
            if stat.uid == 0 {
                (stat.uid, stat.gid) = (uid, gid);
            }
            meta::copy(Thing::Open(model.as_fd()), Thing::Open(made.as_fd()), &stat)?;
        }
        None => disk::chown(&made, uid, gid)?,
    }
    Ok(Some(made))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::job::NoSteps;
    use std::fs;
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

    fn folder() -> (tempfile::TempDir, OwnedFd) {
        let dir = tempfile::tempdir().unwrap();
        let fd = disk::open_own(dir.path()).unwrap();
        (dir, fd)
    }

    fn put(dir: &tempfile::TempDir, path: &str, content: &str) {
        let path = dir.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn get(dir: &tempfile::TempDir, path: &str) -> String {
        fs::read_to_string(dir.path().join(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
    }

    fn run(dir: &OwnedFd, conflict: Conflict) {
        merge(
            Spot::new(dir, c"new"),
            Spot::new(dir, c"here"),
            conflict,
            &Manifest::default(),
            &NoSteps,
        )
        .unwrap();
    }

    #[test]
    fn a_free_place_takes_one_step() {
        let (dir, fd) = folder();
        put(&dir, "new/a", "a");
        run(&fd, Conflict::OwnName);
        assert_eq!(get(&dir, "here/a"), "a");
        // Again, as after a power cut.
        run(&fd, Conflict::OwnName);
        assert!(!dir.path().join("new").exists());
    }

    #[test]
    fn both_files_stay() {
        let (dir, fd) = folder();
        put(&dir, "here/Projects/film", "kept long ago");
        put(&dir, "here/notes.txt", "older");
        put(&dir, "here/notes 2.txt", "older too");
        put(&dir, "here/same", "same");
        put(&dir, "here/file or folder", "file");
        put(&dir, "new/notes.txt", "newer");
        put(&dir, "new/same", "same");
        put(&dir, "new/other", "other");
        put(&dir, "new/file or folder/x", "x");
        fs::set_permissions(dir.path().join("new"), fs::Permissions::from_mode(0o750)).unwrap();
        run(&fd, Conflict::OwnName);
        assert_eq!(get(&dir, "here/Projects/film"), "kept long ago");
        assert_eq!(get(&dir, "here/notes.txt"), "older");
        assert_eq!(get(&dir, "here/notes 2.txt"), "older too");
        assert_eq!(get(&dir, "here/notes 3.txt"), "newer");
        assert_eq!(get(&dir, "here/other"), "other");
        assert_eq!(get(&dir, "here/file or folder"), "file");
        assert_eq!(get(&dir, "here/file or folder 2/x"), "x");
        assert!(!dir.path().join("here/same 2").exists());
        assert!(!dir.path().join("new").exists());
        let mode = fs::metadata(dir.path().join("here")).unwrap().mode();
        assert_eq!(mode & 0o777, 0o750);
    }

    #[test]
    fn a_link_in_the_kept_folder_leads_nowhere() {
        let (dir, fd) = folder();
        put(&dir, "outside/x", "untouched");
        put(&dir, "here/a", "a");
        symlink("../outside", dir.path().join("here/folder")).unwrap();
        put(&dir, "new/folder/x", "mine");
        run(&fd, Conflict::OwnName);
        assert_eq!(get(&dir, "outside/x"), "untouched");
        assert_eq!(get(&dir, "here/folder 2/x"), "mine");
    }

    #[test]
    fn can_leave_what_has_no_place() {
        let (dir, fd) = folder();
        put(&dir, "here/a", "here");
        put(&dir, "new/a", "new");
        put(&dir, "new/b", "b");
        run(&fd, Conflict::Leave);
        assert_eq!(get(&dir, "here/a"), "here");
        assert_eq!(get(&dir, "here/b"), "b");
        assert_eq!(get(&dir, "new/a"), "new");
        assert!(!dir.path().join("here/a 2").exists());
    }

    #[test]
    fn folders_on_the_way_look_like_their_model() {
        let (dir, fd) = folder();
        put(&dir, "model/a/b/x", "");
        put(&dir, "real/link target/x", "");
        fs::set_permissions(
            dir.path().join("model/a"),
            fs::Permissions::from_mode(0o751),
        )
        .unwrap();
        let me = (
            rustix::process::geteuid().as_raw(),
            rustix::process::getegid().as_raw(),
        );
        let model = disk::open_folder(&fd, b"model", Mounts::Refuse).unwrap();
        let real = disk::open_folder(&fd, b"real", Mounts::Refuse).unwrap();
        folders_like(&real, b"a/b/new", Some(&model), me, false).unwrap();
        let mode = |p: &str| fs::metadata(dir.path().join(p)).unwrap().mode() & 0o777;
        assert_eq!(mode("real/a"), 0o751);
        assert_eq!(mode("real/a/b/new"), 0o700);

        symlink("link target", dir.path().join("real/link")).unwrap();
        let refused = folders_like(&real, b"link/x", None, me, false);
        assert_eq!(refused.unwrap_err(), Errno::LOOP);
        folders_like(&real, b"link/x", None, me, true).unwrap();
        assert!(dir.path().join("real/link/x").is_dir());
        assert!(dir.path().join("real/link 2").is_symlink());
        assert!(!dir.path().join("real/link target/x").is_dir());
    }
}
