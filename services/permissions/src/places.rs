//! Where everything is. Tests put all of it into a temporary folder.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Places {
    pub home: PathBuf,
    /// Doma's own state of this user.
    pub state: PathBuf,
    /// For what is over with the session. `None`: nobody has one.
    pub runtime: Option<PathBuf>,
    /// The programs of this Doma build, next to this one.
    pub programs: PathBuf,
    /// Folders with links to systems: this one, the one that the computer started with, and those to go back to.
    pub systems: Vec<PathBuf>,
    /// Folders with `applications/` in them.
    pub data: Vec<PathBuf>,
}

impl Places {
    /// The places on this computer, as the environment has them.
    pub fn here() -> std::io::Result<Places> {
        let absolute = |name: &str| {
            std::env::var_os(name)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        };
        let home = absolute("HOME").ok_or_else(|| {
            std::io::Error::other("HOME isn't set, so nobody knows whose answers these are.")
        })?;
        let program = doma_beside::program()?;
        let state = absolute("DOMA_STATE").unwrap_or_else(|| home.join(".local/state/doma"));
        // The systems and apps of the computer aren't those of a screen on it. A screen counts as a new computer, unless a test gives
        // it systems.
        let on_a_screen = std::env::var_os("DOMA_SCREEN").and(home.parent());
        let systems = match on_a_screen {
            Some(folder) => vec![folder.join("profiles")],
            None => vec!["/nix/var/nix/profiles".into(), "/run".into()],
        };
        let mut data: Vec<PathBuf> = absolute("XDG_DATA_HOME").into_iter().collect();
        data.push(home.join(".local/share"));
        let shared = std::env::var_os("XDG_DATA_DIRS").unwrap_or_default();
        data.extend(std::env::split_paths(&shared).filter(|folder| folder.is_absolute()));
        if on_a_screen.is_none() {
            // The bus that starts this may know less than the session does.
            data.push("/run/current-system/sw/share".into());
            if let Some(owner) = home.file_name() {
                data.push(
                    Path::new("/etc/profiles/per-user")
                        .join(owner)
                        .join("share"),
                );
                let own = Path::new("/nix/var/nix/profiles/per-user").join(owner);
                data.push(own.join("profile/share"));
            }
        }
        Ok(Places {
            state,
            runtime: absolute("XDG_RUNTIME_DIR").map(|folder| folder.join("doma")),
            programs: program.parent().unwrap_or(Path::new("/")).to_owned(),
            systems,
            data,
            home,
        })
    }

    /// One file per app. Whatever begins with a dot is about all of them.
    pub fn answers(&self) -> PathBuf {
        self.state.join("permissions")
    }

    pub fn runs(&self) -> Option<PathBuf> {
        Some(self.runtime.as_ref()?.join("permission-runs.json"))
    }
}

/// Replaces a file in one step, readable only by the owner. After a power cut, there is the old one or the new one.
pub fn write_whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::DirBuilderExt;
    let folder = path.parent().unwrap_or(Path::new("/"));
    let mut private = std::fs::DirBuilder::new();
    private.recursive(true).mode(0o700).create(folder)?;
    let mut file = tempfile::NamedTempFile::new_in(folder)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|error| error.error)?;
    std::fs::File::open(folder)?.sync_all()
}
