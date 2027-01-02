//! An existing XDG profile selected by the trusted launcher. The guest
//! cannot supply environment entries, a mount source or a destination.
use super::{Group, refused};
use crate::Identity;
use rustix::fs::{Mode, OFlags, ResolveFlags, fstat, openat2};
use std::{
    ffi::{CStr, CString},
    fs::File,
    io,
    os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd},
    path::Path,
};

pub struct Xdg<'a> {
    pub who: &'a Identity,
    pub roots: &'a [OwnedFd; 4],
    pub machine: BorrowedFd<'a>,
}

const PATHS: [(&str, &str); 4] = [
    ("XDG_CONFIG_HOME", ".config"),
    ("XDG_CACHE_HOME", ".cache"),
    ("XDG_DATA_HOME", ".local/share"),
    ("XDG_STATE_HOME", ".local/state"),
];

impl Xdg<'_> {
    /// Recheck all five names against the descriptors selected as the owner.
    /// Never grant a replacement reached by a second lookup.
    pub(super) fn settings(
        &self,
        group: &Group,
        home: &Path,
        directory: &File,
    ) -> io::Result<Vec<CString>> {
        if self.who != group.identity()
            || !crate::protected(Path::new("/etc/machine-id"))?.is_file()
        {
            return Err(refused());
        }
        self.paths(group.owner(), home, directory)
    }

    fn paths(&self, uid: u32, home: &Path, directory: &File) -> io::Result<Vec<CString>> {
        if self.who.app.starts_with('.') || !doma_permissions::is_app(&self.who.app) {
            return Err(refused());
        }
        let room = Path::new(".local/share/doma/rooms").join(&self.who.app);
        let same = |held: BorrowedFd<'_>, path: &Path, kind| -> io::Result<()> {
            let name = openat2(
                directory,
                path,
                OFlags::PATH | OFlags::CLOEXEC,
                Mode::empty(),
                ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_XDEV,
            )?;
            let original = fstat(held)?;
            let now = fstat(name)?;
            if (original.st_dev, original.st_ino) != (now.st_dev, now.st_ino)
                || now.st_uid != uid
                || now.st_mode & libc::S_IFMT != kind
                || now.st_mode & 0o6022 != 0
                || kind == libc::S_IFREG && (now.st_nlink != 1 || !matches!(now.st_size, 32 | 33))
            {
                return Err(refused());
            }
            Ok(())
        };
        same(self.machine, &room.join("machine-id"), libc::S_IFREG)?;
        let mut settings = Vec::new();
        for ((key, root), held) in PATHS.into_iter().zip(self.roots) {
            let path = room.join("home").join(root);
            same(held.as_fd(), &path, libc::S_IFDIR)?;
            let full = home.join(path);
            settings.push(CString::new(
                [key.as_bytes(), b"=", full.as_os_str().as_encoded_bytes()].concat(),
            )?);
        }
        Ok(settings)
    }

    pub(super) fn source(&self) -> CString {
        CString::new(format!("/proc/self/fd/{}", self.machine.as_raw_fd())).unwrap()
    }
}

/// Only in the child, before dropping root. Make every mount private before
/// the first bind, even when the parent's root is shared. Any error aborts exec.
pub(super) fn private_mounts() -> bool {
    let none = std::ptr::null::<libc::c_char>();
    // SAFETY: only raw syscalls with precomputed, live C strings. No allocation
    // or changes to the launcher's own mount namespace.
    unsafe {
        libc::syscall(libc::SYS_unshare, libc::CLONE_NEWNS) == 0
            && libc::syscall(
                libc::SYS_mount,
                none,
                c"/".as_ptr(),
                none,
                libc::MS_REC | libc::MS_PRIVATE,
                none,
            ) == 0
    }
}

pub(super) fn bind_machine(source: &CStr) -> bool {
    let none = std::ptr::null::<libc::c_char>();
    let target = c"/etc/machine-id".as_ptr();
    // SAFETY: raw syscalls with live C strings in the private child namespace.
    unsafe {
        libc::syscall(
            libc::SYS_mount,
            source.as_ptr(),
            target,
            none,
            libc::MS_BIND,
            none,
        ) == 0
            && libc::syscall(
                libc::SYS_mount,
                none,
                target,
                none,
                libc::MS_BIND
                    | libc::MS_REMOUNT
                    | libc::MS_RDONLY
                    | libc::MS_NODEV
                    | libc::MS_NOSUID
                    | libc::MS_NOEXEC,
                none,
            ) == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn a_different_app_directory_or_machine_id_cannot_replace_a_pin() -> io::Result<()> {
        let home = std::env::temp_dir().join(format!("xdg-profile-{}", std::process::id()));
        fs::create_dir(&home)?;
        struct Cleanup<'a>(&'a Path);
        impl Drop for Cleanup<'_> {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(self.0);
            }
        }
        let _cleanup = Cleanup(&home);
        let dir = File::open(&home)?;
        let mut who = Identity {
            app: "one".into(),
            group: 4,
        };
        let room = home.join(".local/share/doma/rooms/one");
        let private = room.join("home");
        let roots = PATHS.map(|(_, path)| {
            let at = private.join(path);
            fs::create_dir_all(&at).unwrap();
            OwnedFd::from(File::open(at).unwrap())
        });
        let id = room.join("machine-id");
        fs::write(&id, "a".repeat(32))?;
        let pin = File::open(&id)?;
        let settings = |who: &Identity| {
            Xdg {
                who,
                roots: &roots,
                machine: pin.as_fd(),
            }
            .paths(rustix::process::geteuid().as_raw(), &home, &dir)
        };
        let values = settings(&who)?;
        for (value, (name, root)) in values.iter().zip(PATHS) {
            assert_eq!(
                value.to_bytes(),
                format!("{name}={}", private.join(root).display()).as_bytes()
            );
        }
        who.app = "other".into();
        assert!(settings(&who).is_err());
        who.app = "one".into();
        fs::rename(&id, room.join("saved"))?;
        fs::write(&id, "a".repeat(32))?;
        assert!(settings(&who).is_err());
        fs::rename(room.join("saved"), &id)?;
        fs::rename(private.join(".config"), room.join("before"))?;
        fs::create_dir(private.join(".config"))?;
        assert!(settings(&who).is_err());
        Ok(())
    }
}
