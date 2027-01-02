//! Stage the app's existing private data in place. No copying into the owner's
//! dot folders, no merging of credentials and no change to any answer.
use super::{Identity, denied, verified};
use doma_permissions::{App, May, Source, is_app};
use rustix::fs::{Dir, FileType, Mode, OFlags, ResolveFlags, fstat, openat2};
use rustix::io::Errno;
use std::ffi::OsStr;
use std::io;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// Held only by the launcher. Dropping this cancels staging. Never give the
/// app the home descriptor, a writable profile in the owner's home, or a key.
pub struct Staged {
    /// Also the existing app ID for the Secret portal.
    pub who: Identity,
    /// Retain the room's machine ID for programs that bind their login to it.
    pub machine: OwnedFd,
    private: OwnedFd,
}

fn below(base: impl AsFd, path: &Path, flags: OFlags) -> Result<OwnedFd, Errno> {
    openat2(
        base,
        path,
        flags | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_XDEV,
    )
}

fn directory(base: impl AsFd, path: &Path) -> io::Result<OwnedFd> {
    Ok(below(base, path, OFlags::RDONLY | OFlags::DIRECTORY)?)
}

fn regular(base: impl AsFd, path: &Path) -> io::Result<OwnedFd> {
    // Even inspecting a device or a pipe must have no side effects.
    let held = below(base, path, OFlags::PATH)?;
    let stat = fstat(&held)?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile || stat.st_nlink != 1 {
        return Err(denied());
    }
    Ok(held)
}

impl Staged {
    /// Pin an existing regular file for the next check. A path in this profile
    /// never resolves against the real HOME, even through a link after staging.
    pub fn file(&self, path: &Path) -> io::Result<OwnedFd> {
        if !ROOTS.iter().any(|root| path.starts_with(root))
            || path
                .components()
                .any(|c| c == std::path::Component::ParentDir)
        {
            return Err(denied());
        }
        regular(&self.private, path)
    }
}

const ROOTS: [&str; 4] = [".config", ".cache", ".local/share", ".local/state"];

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

fn prepare(who: &Identity, home: BorrowedFd<'_>, answers: &App) -> io::Result<Staged> {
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
    let room = directory(home, &Path::new(".local/share/doma/rooms").join(&who.app))?;
    let empty = directory(&room, Path::new("empty"))?;
    // The app may have written into an earlier Empty folder.
    for entry in Dir::new(empty)? {
        if !matches!(entry?.file_name().to_bytes(), b"." | b"..") {
            return Err(denied());
        }
    }
    let private = directory(&room, Path::new("home"))?;
    for parent in ["", ".local"].into_iter().chain(ROOTS) {
        let at = Path::new(parent);
        let folder = match parent {
            "" => directory(&private, Path::new("."))?,
            _ => match directory(&private, at) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                other => other?,
            },
        };
        for entry in Dir::new(folder)? {
            let entry = entry?;
            let name = entry.file_name().to_bytes();
            if matches!(name, b"." | b"..") {
                continue;
            }
            let path = at.join(OsStr::from_bytes(name));
            if matches!(parent, "" | ".local") {
                if path != Path::new(".local") && !ROOTS.iter().any(|root| path == Path::new(root))
                {
                    return Err(denied());
                }
                continue;
            }
            // Even a dangling link or unreadable location counts as a conflict.
            if !matches!(below(home, &path, OFlags::PATH), Err(Errno::NOENT)) {
                return Err(denied());
            }
            let item = below(&private, &path, OFlags::PATH)?;
            let stat = fstat(&item)?;
            match FileType::from_raw_mode(stat.st_mode) {
                FileType::Directory => {}
                FileType::RegularFile if stat.st_nlink == 1 => {}
                _ => return Err(denied()),
            }
        }
    }
    let machine = regular(&room, Path::new("machine-id"))?;
    Ok(Staged {
        who: who.clone(),
        machine,
        private,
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
        fs::hard_link(home.join(".secret"), private.join(".config/Claude/alias")).unwrap();
        assert!(ready.file(Path::new(".config/Claude/alias")).is_err());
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
}
