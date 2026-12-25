//! The system that starts in the machine, and the store paths it needs.
//!
//! Sharing the whole store would be easier. But it can hold the source of every project you ever built with Nix.

use crate::error::{Error, Result, at};
use crate::programs::Programs;
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// What Nix built for a preview.
#[derive(Debug, Clone)]
pub struct System {
    path: PathBuf,
    /// The system and everything it refers to, directly or not. All in the same folder.
    paths: BTreeSet<PathBuf>,
}

impl System {
    /// Asks Nix what a finished system needs. It has to be in the store already.
    pub fn of(programs: &Programs, path: &Path) -> Result<System> {
        let finished = Command::new(&programs.nix)
            .args(["--extra-experimental-features", "nix-command"])
            .args(["path-info", "--recursive", "--"])
            .arg(path)
            .stdin(Stdio::null())
            .output()
            .map_err(|error| Error::NoProgram { name: "Nix", error })?;
        if !finished.status.success() {
            let said = String::from_utf8_lossy(&finished.stderr);
            return Err(Error::System(said.trim().into()));
        }
        let answer = String::from_utf8_lossy(&finished.stdout);
        System::new(path, answer.lines().map(PathBuf::from))
    }

    /// `paths` are all the store paths that the system needs. Nothing else of the store can be seen inside.
    pub fn new(path: &Path, paths: impl IntoIterator<Item = PathBuf>) -> Result<System> {
        // A link such as `result` leads to it.
        let path = std::fs::canonicalize(path).map_err(at(path))?;
        let paths: BTreeSet<PathBuf> = paths.into_iter().collect();
        let odd = |path: &Path, why| Err(Error::System(format!("{} {why}.", path.display())));
        if !paths.contains(&path) {
            return odd(&path, "isn't among the paths it needs");
        }
        let store = path.parent().unwrap_or(Path::new("/"));
        for path in &paths {
            // `/nix/store` itself, or something above it, would show everything.
            let direct = path.parent() == Some(store) && path.file_name().is_some();
            if !direct || path.as_os_str() == store {
                return odd(path, "isn't a path in the store");
            }
        }
        let system = System { path, paths };
        for part in ["kernel", "initrd", "init", "kernel-params"] {
            if !system.path.join(part).exists() {
                return odd(
                    &system.path,
                    &format!("has no {part}, so it can't be started"),
                );
            }
        }
        Ok(system)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn paths(&self) -> impl Iterator<Item = (&Path, &OsStr)> {
        self.paths
            .iter()
            .filter_map(|path| Some((path.as_path(), path.file_name()?)))
    }

    /// What the kernel is told: where the rest of the system is, and what it was built with.
    pub(crate) fn kernel_line(&self) -> Result<String> {
        let place = self.path.join("kernel-params");
        let parameters = std::fs::read_to_string(&place).map_err(at(&place))?;
        let name = self.path.file_name().unwrap_or_default().to_string_lossy();
        // The last console is the one that programs write to, so that stays the screen.
        let serial = match cfg!(target_arch = "aarch64") {
            true => "ttyAMA0",
            false => "ttyS0",
        };
        Ok(format!(
            "console={serial} console=tty0 {} init=/nix/store/{name}/init",
            parameters.trim()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (tempfile::TempDir, PathBuf) {
        let folder = tempfile::tempdir().unwrap();
        let store = folder.path().canonicalize().unwrap();
        let system = store.join("aaa-system");
        std::fs::create_dir(&system).unwrap();
        for part in ["kernel", "initrd", "init"] {
            std::fs::write(system.join(part), "").unwrap();
        }
        std::fs::write(system.join("kernel-params"), "quiet\n").unwrap();
        (folder, system)
    }

    #[test]
    fn the_store_itself_is_never_shared() {
        let (_folder, system) = store();
        let store = system.parent().unwrap().to_owned();
        let with = |other: PathBuf| System::new(&system, [system.clone(), other]);
        assert!(with(store.join("bbb-glibc")).is_ok());
        for path in [
            store.clone(),
            store.join(".."),
            store.join("bbb/lib"),
            "/".into(),
            "/home".into(),
            "".into(),
            "bbb".into(),
        ] {
            assert!(with(path.clone()).is_err(), "{path:?}");
        }
        assert!(System::new(&system, []).is_err());
    }

    #[test]
    fn a_link_leads_to_the_system_and_the_kernel_hears_where_it_is() {
        let (folder, system) = store();
        let link = folder.path().join("result");
        std::os::unix::fs::symlink(&system, &link).unwrap();
        let found = System::new(&link, [system.clone()]).unwrap();
        assert_eq!(found.path(), system);
        let line = found.kernel_line().unwrap();
        assert!(
            line.ends_with(" quiet init=/nix/store/aaa-system/init"),
            "{line}"
        );
        std::fs::remove_file(system.join("initrd")).unwrap();
        let error = System::new(&system, [system.clone()]).unwrap_err();
        assert!(error.to_string().contains("has no initrd"), "{error}");
    }
}
