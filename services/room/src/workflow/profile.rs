//! Check the app's existing private data in place. No copying into the
//! owner's dot folders, merging of credentials or change to any answer.
#[cfg(feature = "managed-proof")]
mod first;
#[cfg(all(test, feature = "managed-proof"))]
mod legacy;
#[cfg(feature = "managed-proof")]
pub(crate) use first::initialize;

use super::{Identity, denied, verified};
use doma_permissions::{App, May, Source, is_app};
use rustix::fs::{
    Dir, FileType, FlockOperation, Mode, OFlags, ResolveFlags, flock, fstat, openat2,
};
use rustix::io::Errno;
use std::ffi::OsStr;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path};

/// Never give the app the home descriptor or a key.
pub struct Staged {
    pub who: Identity,
    pub machine: OwnedFd,
    pub(crate) roots: [OwnedFd; 4],
    _lease: OwnedFd,
}

const ROOTS: [&str; 4] = [".config", ".cache", ".local/share", ".local/state"];

fn below(base: impl AsFd, path: &Path, flags: OFlags) -> Result<OwnedFd, Errno> {
    openat2(
        base,
        path,
        flags | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_XDEV,
    )
}

fn owned(file: impl AsFd, uid: u32) -> io::Result<FileType> {
    let stat = fstat(file)?;
    let kind = FileType::from_raw_mode(stat.st_mode);
    if stat.st_uid != uid
        || stat.st_mode & 0o6022 != 0
        || !(kind == FileType::Directory || kind == FileType::RegularFile && stat.st_nlink == 1)
    {
        return Err(denied());
    }
    Ok(kind)
}

fn directory(base: impl AsFd, path: &Path, uid: u32) -> io::Result<OwnedFd> {
    let folder = below(base, path, OFlags::RDONLY | OFlags::DIRECTORY)?;
    owned(&folder, uid)?;
    Ok(folder)
}

fn regular(base: impl AsFd, path: &Path, uid: u32) -> io::Result<OwnedFd> {
    // Even inspecting a device or a pipe must have no side effects.
    let held = below(base, path, OFlags::PATH)?;
    if owned(&held, uid)? != FileType::RegularFile {
        return Err(denied());
    }
    Ok(held)
}

impl Staged {
    /// Resolve only below the pinned root, even if its old name is replaced.
    pub fn file(&self, path: &Path) -> io::Result<OwnedFd> {
        if path.components().any(|c| c == Component::ParentDir) {
            return Err(denied());
        }
        for (name, held) in ROOTS.iter().zip(&self.roots) {
            if let Ok(rest) = path.strip_prefix(name) {
                return regular(held, rest, fstat(held)?.st_uid);
            }
        }
        Err(denied())
    }
}

/// List through a fresh open description so the pinned descriptor is never
/// consumed. A closed, unreadable or partly enumerated tree fails the check.
fn entries(folder: &OwnedFd, mut visit: impl FnMut(&Path) -> io::Result<()>) -> io::Result<()> {
    let listing = below(folder, Path::new("."), OFlags::RDONLY | OFlags::DIRECTORY)?;
    for entry in Dir::new(listing)? {
        let entry = entry?;
        let name = entry.file_name().to_bytes();
        if !matches!(name, b"." | b"..") {
            visit(Path::new(OsStr::from_bytes(name)))?;
        }
    }
    Ok(())
}

fn inspect(folder: &OwnedFd, uid: u32, depth: usize) -> io::Result<()> {
    // Stay within the ancestor walk in the project LSM.
    entries(folder, |name| {
        if depth >= 63 {
            return Err(denied());
        }
        let held = below(folder, name, OFlags::PATH)?;
        if owned(&held, uid)? == FileType::Directory {
            inspect(&held, uid, depth + 1)?;
        }
        Ok(())
    })
}

/// The launcher holds the app stopped, uses the owner's rights and an open
/// descriptor of the real home. Any error leaves the app in its old room.
/// Success alone never authorizes a launch or access to a file.
pub fn stage(peer: BorrowedFd<'_>, home: BorrowedFd<'_>, answers: &App) -> io::Result<Staged> {
    let who = verified(peer)?;
    let staged = prepare(&who, home, answers)?;
    if verified(peer)? != who {
        return Err(denied());
    }
    Ok(staged)
}

fn check(who: &Identity, home: BorrowedFd<'_>, answers: &App) -> io::Result<u32> {
    if !is_app(&who.app)
        || who.app.starts_with('.')
        || who.app != answers.app
        || answers.source != Source::of(&who.app)
        || answers.everything
        || answers
            .files
            .iter()
            .any(|line| line.may == May::EmptyFolder)
    {
        return Err(denied());
    }
    let uid = rustix::process::geteuid().as_raw();
    if owned(home, uid)? != FileType::Directory {
        return Err(denied());
    }
    Ok(uid)
}

const ROOMS: [&str; 4] = [".local", "share", "doma", "rooms"];

enum Missing {
    Refuse,
    #[cfg(feature = "managed-proof")]
    Create,
}

fn prepare(who: &Identity, home: BorrowedFd<'_>, answers: &App) -> io::Result<Staged> {
    existing(who, home, answers, Missing::Refuse)
}

/// Only the broker launching a verified XDG image can complete an old room.
#[cfg(feature = "managed-proof")]
pub(crate) fn reopen(who: &Identity, home: BorrowedFd<'_>, answers: &App) -> io::Result<Staged> {
    if !answers.decided || who.group == 0 {
        return Err(denied());
    }
    existing(who, home, answers, Missing::Create)
}

fn existing(
    who: &Identity,
    home: BorrowedFd<'_>,
    answers: &App,
    missing: Missing,
) -> io::Result<Staged> {
    let uid = check(who, home, answers)?;
    let mut room = home.try_clone_to_owned()?;
    for name in ROOMS.into_iter().chain([who.app.as_str()]) {
        room = directory(&room, Path::new(name), uid)?;
    }
    inspect_room(who, home, uid, room, missing)
}

fn inspect_room(
    who: &Identity,
    home: BorrowedFd<'_>,
    uid: u32,
    room: OwnedFd,
    missing: Missing,
) -> io::Result<Staged> {
    // The same directory as run::share_profile. A first launch locks
    // its private staging directory before the no-replace rename. The
    // lock follows that inode into place, without a window for a writer.
    flock(&room, FlockOperation::NonBlockingLockExclusive)?;
    let empty = directory(&room, Path::new("empty"), uid)?;
    entries(&empty, |_| Err(denied()))?;
    let private = directory(&room, Path::new("home"), uid)?;
    let local = directory(&private, Path::new(".local"), uid)?;
    entries(&private, |name| match name.to_str() {
        Some(".config" | ".cache" | ".local") => Ok(()),
        _ => Err(denied()),
    })?;
    let config = directory(&private, Path::new(".config"), uid)?;
    let cache = directory(&private, Path::new(".cache"), uid)?;
    // Ordinary rooms always have .local, but the app may never have
    // used either child. A failed lookup of a listed child is an error.
    let (mut data, mut state) = (None, None);
    entries(&local, |name| {
        let slot = match name.to_str() {
            Some("share") => &mut data,
            Some("state") => &mut state,
            _ => return Err(denied()),
        };
        *slot = Some(directory(&local, name, uid)?);
        Ok(())
    })?;
    let existing = [Some(&config), Some(&cache), data.as_ref(), state.as_ref()];
    for (path, root) in ROOTS.iter().zip(existing) {
        let Some(root) = root else { continue };
        entries(root, |name| {
            // Even a dangling link or unreadable location is a conflict.
            if !matches!(
                below(home, &Path::new(path).join(name), OFlags::PATH),
                Err(Errno::NOENT)
            ) {
                return Err(denied());
            }
            Ok(())
        })?;
        inspect(root, uid, 0)?;
    }
    let machine = regular(&room, Path::new("machine-id"), uid)?;
    if !matches!(fstat(&machine)?.st_size, 32 | 33) {
        return Err(denied());
    }
    // Finish every check before the first mkdirat. Never adopt an entry
    // that appeared after the listing, or remove one on a later failure.
    let complete = |root: Option<OwnedFd>, name: &'static str| match (root, &missing) {
        (Some(held), _) => Ok(held),
        (None, Missing::Refuse) => Err(io::Error::new(io::ErrorKind::NotFound, name)),
        #[cfg(feature = "managed-proof")]
        (None, Missing::Create) => {
            let held = first::create(&local, name, uid)?;
            entries(&held, |_| Err(denied()))?;
            Ok(held)
        }
    };
    let roots = [
        config,
        cache,
        complete(data, "share")?,
        complete(state, "state")?,
    ];
    Ok(Staged {
        who: who.clone(),
        machine,
        roots,
        _lease: room,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_permissions::FileRule;
    use std::fs;
    use std::os::unix::fs::symlink;

    #[test]
    fn sign_in_stays_private_and_conflicts_keep_the_room() {
        let fixture = tempfile::tempdir().unwrap();
        let home = fixture.path();
        let room = home.join(".local/share/doma/rooms/claude");
        let private = room.join("home");
        let login = private.join(".config/Claude/session");
        fs::create_dir_all(login.parent().unwrap()).unwrap();
        for root in ROOTS {
            fs::create_dir_all(private.join(root)).unwrap();
        }
        fs::create_dir(room.join("empty")).unwrap();
        fs::write(room.join("machine-id"), "a".repeat(32)).unwrap();
        fs::write(&login, "session in the room").unwrap();
        fs::create_dir(home.join(".config")).unwrap();
        fs::write(home.join(".secret"), "owner").unwrap();
        let dir = fs::File::open(home).unwrap();
        let who = Identity {
            app: "claude".into(),
            group: 7,
        };
        let mut app = App {
            app: who.app.clone(),
            ..App::default()
        };
        let stage = |app: &App| prepare(&who, dir.as_fd(), app);
        let ready = stage(&app).unwrap();
        let session = ready.file(Path::new(".config/Claude/session")).unwrap();
        assert_eq!(
            fstat(session).unwrap().st_ino,
            rustix::fs::stat(&login).unwrap().st_ino
        );
        assert!(!home.join(".config/Claude").exists());
        assert!(ready.file(Path::new(".config/../.secret")).is_err());
        symlink(home.join(".secret"), private.join(".config/Claude/link")).unwrap();
        assert!(ready.file(Path::new(".config/Claude/link")).is_err());
        drop(ready);
        assert!(stage(&app).is_err());
        fs::remove_file(private.join(".config/Claude/link")).unwrap();
        let ready = stage(&app).unwrap();
        fs::hard_link(home.join(".secret"), private.join(".config/Claude/alias")).unwrap();
        assert!(ready.file(Path::new(".config/Claude/alias")).is_err());
        drop(ready);
        assert!(stage(&app).is_err());
        fs::remove_file(private.join(".config/Claude/alias")).unwrap();
        app.files.push(FileRule {
            path: "~/Documents".into(),
            may: May::EmptyFolder,
            is_folder: true,
            last_used: None,
            until_closed: false,
        });
        assert!(stage(&app).is_err());
        app.files.clear();
        fs::write(room.join("empty/kept"), "private").unwrap();
        assert!(stage(&app).is_err());
        fs::remove_file(room.join("empty/kept")).unwrap();
        fs::create_dir(private.join(".mozilla")).unwrap();
        assert!(stage(&app).is_err());
        fs::remove_dir(private.join(".mozilla")).unwrap();
        assert!(stage(&app).is_ok());
        fs::create_dir(home.join(".config/Claude")).unwrap();
        fs::write(home.join(".config/Claude/session"), "owner login").unwrap();
        assert!(stage(&app).is_err());
        assert_eq!(fs::read_to_string(&login).unwrap(), "session in the room");
        assert_eq!(
            fs::read_to_string(home.join(".config/Claude/session")).unwrap(),
            "owner login"
        );
        assert_eq!(fs::read_to_string(home.join(".secret")).unwrap(), "owner");
    }

    #[test]
    fn all_four_roots_stay_pinned_and_every_nested_entry_is_checked() -> io::Result<()> {
        let fixture = tempfile::tempdir()?;
        let home = fixture.path();
        let room = home.join(".local/share/doma/rooms/one");
        let private = room.join("home");
        let who = Identity {
            app: "one".into(),
            group: 9,
        };
        let answers = App {
            app: who.app.clone(),
            ..App::default()
        };
        let dir = fs::File::open(home)?;
        let stage = || prepare(&who, dir.as_fd(), &answers);
        fs::create_dir_all(room.join("empty"))?;
        fs::write(room.join("machine-id"), "b".repeat(32))?;
        for root in ROOTS {
            assert!(stage().is_err());
            fs::create_dir_all(private.join(root).join("app/nested"))?;
        }
        let file = private.join(".local/state/app/nested/login");
        fs::write(&file, "fixture")?;
        rustix::fs::mkfifoat(rustix::fs::CWD, file.with_file_name("pipe"), Mode::RUSR)?;
        assert!(stage().is_err());
        fs::remove_file(file.with_file_name("pipe"))?;
        let ready = stage()?;
        let old = fstat(ready.file(Path::new(".local/state/app/nested/login"))?)?;
        assert!(owned(&ready.machine, old.st_uid.wrapping_add(1)).is_err());
        fs::rename(private.join(".local/state"), room.join("moved"))?;
        fs::create_dir_all(file.parent().unwrap())?;
        fs::write(&file, "replacement")?;
        let same = fstat(ready.file(Path::new(".local/state/app/nested/login"))?)?;
        assert_eq!(same.st_ino, old.st_ino);
        assert_ne!(rustix::fs::stat(&file)?.st_ino, same.st_ino);
        drop(ready);
        fs::write(room.join("machine-id"), "short")?;
        assert!(stage().is_err());
        Ok(())
    }
}
