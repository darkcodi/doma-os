//! Fresh, nondelegated cgroup and its root-owned registration. The launcher
//! keeps this handle until the last descendant has ended.
mod events;
mod watch;
pub use events::Events;
pub use watch::watch_group;

use super::{GROUPS, Identity, RECORDS, protected, registered};
use doma_permissions::App;
use rustix::process::{Pid, PidfdFlags, pidfd_open};
use std::{
    fs::{self, File},
    io::{self, Write},
    os::{
        fd::{AsFd, OwnedFd},
        unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    },
    path::{Path, PathBuf},
};

pub struct Group {
    folder: PathBuf,
    registration: PathBuf,
    owner: u32,
    identity: Identity,
    watch: Option<watch::Watch>,
}

impl Group {
    pub fn create(slot: usize, app: &App, owner: u32) -> io::Result<Self> {
        if owner == 0 || !doma_permissions::is_app(&app.app) {
            return Err(super::refused());
        }
        for path in [GROUPS, RECORDS] {
            let dir = Path::new(path);
            protected(dir.parent().unwrap())?;
            match fs::create_dir(dir) {
                Ok(()) if path == RECORDS => {
                    fs::set_permissions(dir, fs::Permissions::from_mode(0o755))?
                }
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
            protected(dir)?;
        }
        if rustix::fs::statfs(GROUPS)?.f_type != 0x63677270 {
            return Err(io::Error::other("cgroup v2 is required"));
        }
        let name = format!("{}-{slot}", std::process::id());
        let folder = Path::new(GROUPS).join(&name);
        let registration = Path::new(RECORDS).join(&name);
        fs::create_dir(&folder)?;
        let id = protected(&folder)
            .inspect_err(|_| {
                let _ = fs::remove_dir(&folder);
            })?
            .ino();
        let mut file = File::options()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&registration)
            .inspect_err(|_| {
                let _ = fs::remove_dir(&folder);
            })?;
        let mut group = Group {
            watch: None,
            folder,
            registration,
            owner,
            identity: Identity {
                app: app.app.clone(),
                group: id,
            },
        };
        write!(file, "{id} {owner} {}", app.app)?;
        file.set_permissions(fs::Permissions::from_mode(0o644))?;
        group.watch = Some(watch::Watch::start(&group.folder, &group.registration)?);
        Ok(group)
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        // Before the watch is ready no launch is ever admitted. Afterwards
        // the watch owns teardown, including on launcher failure.
        if self.watch.is_none() {
            let _ = fs::remove_file(&self.registration);
            let _ = fs::remove_dir(&self.folder);
        }
    }
}

impl Group {
    pub fn owner(&self) -> u32 {
        self.owner
    }

    pub fn identity(&self) -> &Identity {
        &self.identity
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    pub fn registration(&self) -> &Path {
        &self.registration
    }

    /// Look again for each event. A child can outlive the original process.
    pub fn member(&self) -> io::Result<OwnedFd> {
        for line in fs::read_to_string(self.folder.join("cgroup.procs"))?.lines() {
            if let Some(pid) = line.parse().ok().and_then(Pid::from_raw)
                && let Ok(fd) = pidfd_open(pid, PidfdFlags::empty())
                && registered(fd.as_fd()).is_ok_and(|who| who.as_ref() == Some(&self.identity))
            {
                return Ok(fd);
            }
        }
        Err(super::refused())
    }
}
