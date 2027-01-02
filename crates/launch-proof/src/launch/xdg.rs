//! An existing XDG profile selected by the trusted launcher. The guest
//! cannot supply environment entries, a mount source or a destination.
use super::{Group, refused};
use crate::Identity;
use rustix::fs::{Mode, OFlags, ResolveFlags, fstat, openat2};
use std::{
    ffi::CString,
    fs::File,
    io,
    os::fd::{AsFd, BorrowedFd, OwnedFd},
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

pub(super) const RUNTIME: &std::ffi::CStr = c"/run/doma-launch/runtime";
pub(super) const SHM: &std::ffi::CStr = c"/dev/shm";

#[cfg(feature = "build-proof")]
fn shm_target(info: &rustix::fs::Stat) -> bool {
    // The usual mode is 1777. Only the protected parent can replace
    // this entry, and nothing underneath it enters the new mount.
    info.st_uid == 0 && info.st_mode & libc::S_IFMT == libc::S_IFDIR
}

/// Display-only XDG launches use the installed system's read-only fonts,
/// precomputed caches and pointers. No search through the owner's home.
#[cfg(feature = "build-proof")]
pub fn display_graphics() -> io::Result<[(&'static str, std::path::PathBuf); 3]> {
    let asset = |name: &str| -> io::Result<std::path::PathBuf> {
        let path = Path::new(name).canonicalize()?;
        if !path.starts_with("/nix/store") || !crate::protected(&path)?.is_file() {
            return Err(refused());
        }
        Ok(path)
    };
    let fonts = asset("/run/current-system/etc/fonts/fonts.conf")?;
    asset("/run/current-system/etc/fonts/conf.d/00-nixos-cache.conf")?;
    let cursor = asset("/run/current-system/sw/share/icons/doma/cursors/left_ptr")?;
    graphics_paths(&fonts, &cursor)
}

#[cfg(feature = "build-proof")]
fn graphics_paths(
    fonts: &Path,
    cursor: &Path,
) -> io::Result<[(&'static str, std::path::PathBuf); 3]> {
    let icons = cursor.ancestors().nth(3).ok_or_else(refused)?;
    if !fonts.ends_with("etc/fonts/fonts.conf")
        || !cursor.ends_with("share/icons/doma/cursors/default")
        || !icons.starts_with("/nix/store")
        || !fonts.starts_with("/nix/store")
        || icons.as_os_str().as_encoded_bytes().contains(&b':')
    {
        return Err(refused());
    }
    Ok([
        ("FONTCONFIG_FILE", fonts.to_owned()),
        ("XCURSOR_PATH", icons.to_owned()),
        ("XCURSOR_THEME", "doma".into()),
    ])
}

/// Only an empty root-owned mount point is shared. All ancestors are
/// protected before creating it and no app can rename or fill it.
#[cfg(feature = "build-proof")]
pub(super) fn prepare_runtime() -> io::Result<()> {
    use rustix::fs::{AtFlags, CWD, statat};
    use std::{fs, os::unix::fs::DirBuilderExt};

    if !crate::protected(Path::new("/dev"))?.is_dir()
        || !shm_target(&statat(CWD, SHM, AtFlags::SYMLINK_NOFOLLOW)?)
    {
        return Err(refused());
    }
    let parent = Path::new(crate::RECORDS);
    if !crate::protected(parent)?.is_dir() {
        return Err(refused());
    }
    let target = parent.join("runtime");
    if target.as_os_str().as_encoded_bytes() != RUNTIME.to_bytes() {
        return Err(refused());
    }
    match fs::DirBuilder::new().mode(0o700).create(&target) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    if !crate::protected(&target)?.is_dir() || fs::read_dir(target)?.next().is_some() {
        return Err(refused());
    }
    Ok(())
}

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
}

pub(super) fn bind_machine(source: &super::mounts::Detached) -> bool {
    let none = std::ptr::null::<libc::c_char>();
    let target = c"/etc/machine-id";
    if !source.attach(target) {
        return false;
    }
    // SAFETY: raw syscall with live C strings in the private child namespace.
    unsafe {
        libc::syscall(
            libc::SYS_mount,
            none,
            target.as_ptr(),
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

    #[cfg(feature = "build-proof")]
    #[test]
    fn shared_memory_needs_a_real_root_owned_directory() -> io::Result<()> {
        let mut info = fstat(File::open(".")?)?;
        info.st_uid = 0;
        info.st_mode = libc::S_IFDIR | 0o1777;
        assert!(shm_target(&info));
        info.st_uid = 1000;
        assert!(!shm_target(&info));
        info.st_uid = 0;
        for kind in [libc::S_IFLNK, libc::S_IFREG, libc::S_IFCHR] {
            info.st_mode = kind | 0o777;
            assert!(!shm_target(&info));
        }
        Ok(())
    }

    #[cfg(feature = "build-proof")]
    #[test]
    fn display_graphics_use_only_the_installed_font_and_cursor_outputs() -> io::Result<()> {
        let fonts = Path::new("/nix/store/fc/etc/fonts/fonts.conf");
        let cursor = Path::new("/nix/store/dress/share/icons/doma/cursors/default");
        assert_eq!(
            graphics_paths(fonts, cursor)?,
            [
                ("FONTCONFIG_FILE", fonts.to_owned()),
                ("XCURSOR_PATH", "/nix/store/dress/share/icons".into()),
                ("XCURSOR_THEME", "doma".into()),
            ]
        );
        assert!(graphics_paths(Path::new("/etc/fonts/fonts.conf"), cursor).is_err());
        for path in [
            "/home/owner/share/icons/doma/cursors/default",
            "/nix/store/other:/tmp/share/icons/doma/cursors/default",
            "/nix/store/dress/share/icons/other/cursors/default",
        ] {
            assert!(graphics_paths(fonts, Path::new(path)).is_err());
        }
        Ok(())
    }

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
