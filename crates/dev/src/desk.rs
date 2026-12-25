//! A folder where a frozen tree is laid out and tested. Each task has one of its own, and so has the combined tree of
//! a repository. It stays between checks, so that Cargo builds only what changed.

use crate::error::{Error, Result};
use crate::git::{Git, names};
use crate::places::{Lock, make_folder, remove_folder};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub(crate) struct Desk {
    folder: PathBuf,
    _lock: Lock,
}

impl Desk {
    /// Only one check at a time works here.
    pub(crate) fn open(folder: &Path) -> Result<Desk> {
        make_folder(folder)?;
        make_folder(&folder.join("target"))?;
        let lock = Lock::try_take(&folder.join("lock"))?;
        let lock = lock.ok_or_else(|| {
            Error::Busy(
                "Another check of the same work is still running. Wait for it, or stop it.".into(),
            )
        })?;
        Ok(Desk {
            folder: folder.into(),
            _lock: lock,
        })
    }

    pub(crate) fn source(&self) -> PathBuf {
        self.folder.join("source")
    }

    pub(crate) fn target(&self) -> PathBuf {
        self.folder.join("target")
    }

    /// Puts exactly the files of this tree into the source folder. Files that are the same stay untouched, and with
    /// them everything Cargo has built from them.
    pub(crate) fn lay_out(&self, git: &Git, bwrap: &Path, tree: &str) -> Result<()> {
        let source = self.source();
        let index = self.folder.join("index");
        let git = git.at(&git.common, &source, bwrap);
        for fresh in [false, true] {
            if fresh {
                // Somebody interrupted the last one, or the folder isn't what the index says.
                remove_folder(&source)?;
                let _ = fs::remove_file(self.folder.join("index.lock"));
                let _ = fs::remove_file(&index);
            }
            make_folder(&source)?;
            let args = ["read-tree", "--reset", "-u", tree];
            let laid = git
                .call("lay out the files")
                .args(args)
                .index(&index)
                .write_files()
                .output()?;
            let edited = ["diff-files", "-z", "--name-only"];
            let edited = git
                .call("lay out the files")
                .args(edited)
                .index(&index)
                .output()?;
            let extra = ["ls-files", "--others", "-z"];
            let extra = git
                .call("lay out the files")
                .args(extra)
                .index(&index)
                .output()?;
            if laid.success
                && edited.success
                && extra.success
                && names(&edited.stdout).is_empty()
                && names(&extra.stdout).is_empty()
            {
                return Ok(());
            }
            if fresh {
                return Err(Error::Git {
                    doing: "lay out the files".into(),
                    said: laid.said,
                });
            }
        }
        Ok(())
    }
}

/// Copies finished work of Cargo with its times, which Cargo goes by. On Btrfs and XFS the copy takes no space.
pub(crate) fn copy_built(from: &Path, to: &Path) -> io::Result<()> {
    make_folder(to).map_err(io::Error::other)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let (source, kind) = (entry.path(), entry.file_type()?);
        let target = to.join(entry.file_name());
        // Every task has its own half-finished work.
        if entry.file_name() == "incremental" {
            continue;
        }
        if kind.is_dir() {
            copy_built(&source, &target)?;
        } else if kind.is_file() {
            fs::copy(&source, &target)?;
            let time = entry.metadata()?.modified()?;
            fs::OpenOptions::new()
                .write(true)
                .open(&target)
                .or_else(|_| fs::File::open(&target))?
                .set_modified(time)?;
        } else if kind.is_symlink() {
            std::os::unix::fs::symlink(fs::read_link(&source)?, &target)?;
        }
    }
    Ok(())
}
