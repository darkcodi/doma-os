//! A made-up profile in the guest. The launcher has the same mount view
//! before, during and after the worker that sees its own machine ID.
pub mod first;

use super::kernel::OWNER;
use anyhow::{Context, Result, ensure};
use std::{fs, io, path::Path};

const ROOTS: [(&str, &str); 4] = [
    ("XDG_CONFIG_HOME", ".config"),
    ("XDG_CACHE_HOME", ".cache"),
    ("XDG_DATA_HOME", ".local/share"),
    ("XDG_STATE_HOME", ".local/state"),
];
const ROOMS: &str = ".local/share/doma/rooms";
const PRIVATE_ID: &[u8] = b"fedcba9876543210fedcba9876543210\n";
const MACHINE: &str = "/etc/machine-id";
const OUTSIDE: [&str; 2] = [
    ".config/owner",
    ".local/share/doma/rooms/other/home/.config/kept",
];

// The made-up browser in the sign-in pair has an ordinary room with
// an existing login but has never written data or state under .local.
fn existed(app: &str, path: &str) -> bool {
    app != "firefox" || !path.starts_with(".local/")
}

pub struct Original {
    mounts: Vec<u8>,
    machine: Vec<u8>,
}

impl Original {
    pub fn prepare(home: &Path, app: &str) -> Result<Self> {
        Self::seed(home, app, false)
    }

    pub fn signed_in(home: &Path, app: &str) -> Result<Self> {
        Self::seed(home, app, true)
    }

    fn seed(home: &Path, app: &str, signed_in: bool) -> Result<Self> {
        let original = Self {
            mounts: fs::read("/proc/self/mountinfo")?,
            machine: fs::read(MACHINE)?,
        };
        ensure!(original.machine != PRIVATE_ID);
        // Only this temporary thread drops credentials. Build every directory
        // and file as the same ordinary user who owns both profiles.
        std::thread::scope(|scope| {
            scope
                .spawn(|| -> io::Result<()> {
                    use rustix::{
                        process::{Gid, Uid},
                        thread,
                    };
                    let uid = Uid::from_raw(OWNER);
                    let gid = Gid::from_raw(OWNER);
                    thread::set_thread_groups(&[])?;
                    thread::set_thread_res_gid(gid, gid, gid)?;
                    thread::set_thread_res_uid(uid, uid, uid)?;
                    let room = home.join(ROOMS).join(app);
                    fs::create_dir_all(room.join("empty"))?;
                    fs::write(room.join("machine-id"), PRIVATE_ID)?;
                    fs::create_dir_all(room.join("home/.local"))?;
                    for (key, path) in ROOTS {
                        if !existed(app, path) {
                            continue;
                        }
                        let root = room.join("home").join(path);
                        fs::create_dir_all(&root)?;
                        fs::write(root.join("kept"), key)?;
                    }
                    if signed_in {
                        fs::write(session(home, app), app)?;
                    }
                    for path in OUTSIDE {
                        let file = home.join(path);
                        fs::create_dir_all(file.parent().unwrap())?;
                        fs::write(file, "outside")?;
                    }
                    Ok(())
                })
                .join()
                .unwrap()
        })?;
        Ok(original)
    }

    pub fn check(&self, home: &Path, app: &str) -> Result<()> {
        self.unchanged(home, app)?;
        for (_, path) in ROOTS {
            let root = home.join(ROOMS).join(app).join("home").join(path);
            ensure!(fs::read(root.join("new"))? == b"saved");
        }
        Ok(())
    }

    pub fn unchanged(&self, home: &Path, app: &str) -> Result<()> {
        ensure!(fs::read("/proc/self/mountinfo")? == self.mounts);
        ensure!(fs::read(MACHINE)? == self.machine);
        let room = home.join(ROOMS).join(app);
        ensure!(fs::read(room.join("machine-id"))? == PRIVATE_ID);
        for (key, path) in ROOTS {
            let root = room.join("home").join(path);
            if existed(app, path) {
                ensure!(fs::read_to_string(root.join("kept"))? == key);
            } else {
                ensure!(!root.join("kept").try_exists()?);
            }
        }
        for path in OUTSIDE {
            ensure!(fs::read(home.join(path))? == b"outside");
        }
        Ok(())
    }
}

pub fn session(home: &Path, app: &str) -> std::path::PathBuf {
    home.join(ROOMS).join(app).join("home/.config/session")
}

pub fn worker(home: &Path, expected: &str) -> Result<()> {
    for (key, path) in ROOTS {
        if expected.is_empty() {
            ensure!(std::env::var_os(key).is_none());
            continue;
        }
        let root = home.join(ROOMS).join(expected).join("home").join(path);
        ensure!(std::env::var_os(key).as_deref() == Some(root.as_os_str()));
        if existed(expected, path) {
            ensure!(fs::read_to_string(root.join("kept")).context(key)? == key);
        } else {
            ensure!(fs::read_dir(&root).context(key)?.next().is_none());
        }
        fs::write(root.join("new"), "saved").context(key)?;
    }
    if !expected.is_empty() {
        ensure!(fs::read(MACHINE).context("read private machine ID")? == PRIVATE_ID);
        outside(home)?;
    }
    Ok(())
}

fn outside(home: &Path) -> Result<()> {
    let write = |path: &Path| fs::OpenOptions::new().write(true).open(path).unwrap_err();
    ensure!(write(Path::new(MACHINE)).kind() == io::ErrorKind::ReadOnlyFilesystem);
    for path in OUTSIDE {
        let file = home.join(path);
        ensure!(fs::read(&file).unwrap_err().kind() == io::ErrorKind::PermissionDenied);
        ensure!(write(&file).kind() == io::ErrorKind::PermissionDenied);
    }
    Ok(())
}

// Exercise the same operation on a read-only store directory, without
// running downloaded code or covering the guest's own library path.
pub fn directory(folder: &Path, grep: &Path) -> Result<()> {
    use super::mounts;
    use rustix::fs::{StatVfsMountFlags as Flags, fstatvfs};
    use std::{
        ffi::CString,
        os::{fd::AsFd, unix::fs::MetadataExt},
    };

    let target = folder.join("libraries");
    fs::create_dir(&target)?;
    let slot = CString::new(target.as_os_str().as_encoded_bytes())?;
    let original = fs::metadata(grep)?;
    let source = fs::File::open(grep.parent().unwrap())?;
    let tree = mounts::Detached::new(source.as_fd())?;
    std::thread::scope(|scope| {
        scope
            .spawn(|| -> Result<()> {
                ensure!(mounts::private_mounts() && tree.attach(&slot));
                let file = fs::File::open(target.join("grep"))?;
                let new = file.metadata()?;
                ensure!((new.dev(), new.ino()) == (original.dev(), original.ino()));
                let flags = fstatvfs(&file)?.f_flag;
                ensure!(flags.contains(Flags::RDONLY) && !flags.contains(Flags::NOEXEC));
                Ok(())
            })
            .join()
            .unwrap()
    })?;
    ensure!(fs::read_dir(target)?.next().is_none());
    Ok(())
}

#[cfg(feature = "downloaded-proof")]
pub fn check_environment(env: &[u8], home: &Path, app: &str) -> Result<()> {
    let private = home.join(ROOMS).join(app).join("home");
    for (key, path) in ROOTS
        .into_iter()
        .map(|(key, name)| (key, private.join(name)))
        .chain([("HOME", home.to_owned())])
    {
        let expected = format!("{key}={}", path.display());
        ensure!(
            env.split(|b| *b == 0).any(|s| s == expected.as_bytes()),
            "Missing {key}"
        );
    }
    Ok(())
}
