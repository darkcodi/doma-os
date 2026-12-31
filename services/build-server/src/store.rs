//! The server's content store. Sources shared by different worktrees are immutable.
//! Each worktree has a private, persistent source view and Cargo target directory.

use crate::files::{self, Item, Manifest, checked_copy};
use crate::state::{State, atomic, private, remove};
use anyhow::{Context, Result, ensure};
use rustix::event::{PollFd, PollFlags, poll};
use rustix::fs::inotify;
use rustix::io::retry_on_intr;
use std::collections::BTreeSet;
use std::fs::{self, File, Permissions, TryLockError};
use std::io::{BufRead, ErrorKind};
use std::os::fd::AsFd;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

pub(crate) struct Store {
    blobs: PathBuf,
    manifest: PathBuf,
    lease: File,
    pub(crate) waited: bool,
    pub(crate) source: PathBuf,
    pub(crate) target: PathBuf,
}

fn key(name: &str) -> bool {
    name.len() == 64 && name.bytes().all(|b| b.is_ascii_hexdigit())
}

impl Store {
    pub(crate) fn target_path(client: &str, worktree: &str) -> Result<PathBuf> {
        ensure!(key(client) && key(worktree), "Invalid build directory.");
        Ok(Path::new("clients")
            .join(client)
            .join("trees")
            .join(worktree)
            .join("target"))
    }

    /// The lock survives until artifacts have been read. Agents in different
    /// worktrees never hold each other up.
    pub(crate) fn acquire(
        state: &State,
        client: &str,
        worktree: &str,
        socket: &impl AsFd,
        queued: impl FnMut() -> Result<()>,
    ) -> Result<Self> {
        let target = state.cache.join(Self::target_path(client, worktree)?);
        let folder = target.parent().unwrap();
        let owner = state.cache.join("clients").join(client);
        let blobs = owner.join("files");
        private(&blobs)?;
        private(folder)?;
        let path = folder.join("lease");
        let lease = File::options()
            .create(true)
            .write(true)
            .truncate(false)
            .open(&path)?;
        private(&target)?;
        let mut store = Self {
            blobs,
            manifest: folder.join("source.json"),
            source: folder.join("source"),
            target,
            lease,
            waited: false,
        };
        store.wait_for_turn(&path, socket, queued)?;
        Ok(store)
    }

    // A monitor on the PC interrupts the read half of this connection. A
    // laptop can also go away while a different job still owns the tree.
    fn wait_for_turn(
        &mut self,
        path: &Path,
        socket: &impl AsFd,
        mut queued: impl FnMut() -> Result<()>,
    ) -> Result<()> {
        let mut changes = None;
        loop {
            match self.lease.try_lock() {
                Ok(()) => return Ok(()),
                Err(TryLockError::WouldBlock) => (),
                Err(TryLockError::Error(error)) => return Err(error.into()),
            }
            let Some(watch) = &changes else {
                self.waited = true;
                queued()?;
                let watch = inotify::init(inotify::CreateFlags::CLOEXEC)?;
                inotify::add_watch(&watch, path, inotify::WatchFlags::CLOSE_WRITE)?;
                changes = Some(watch);
                // Retry with the watch in place in case the other job just finished.
                continue;
            };
            let mut fds = [
                PollFd::new(socket, PollFlags::RDHUP),
                PollFd::new(watch, PollFlags::IN),
            ];
            retry_on_intr(|| poll(&mut fds, None))?;
            ensure!(fds[0].revents().is_empty(), "The build was cancelled.");
            retry_on_intr(|| rustix::io::read(watch, &mut [0; 512]))?;
        }
    }

    pub(crate) fn missing(&self, files: &Manifest) -> Result<Vec<PathBuf>> {
        files::validate(files, true)?;
        let mut requested = BTreeSet::new();
        let mut missing = Vec::new();
        for (path, item) in files {
            if let Item::File { hash, size, .. } = item
                && requested.insert(hash)
                && !fs::metadata(self.blobs.join(hash))
                    .is_ok_and(|m| m.is_file() && m.len() == *size)
            {
                missing.push(path.clone());
            }
        }
        Ok(missing)
    }

    pub(crate) fn receive(
        &self,
        input: &mut impl BufRead,
        files: &Manifest,
        wanted: &[PathBuf],
    ) -> Result<()> {
        files::receive(input, files, wanted, |_, hash, _, source| {
            let mut saved = NamedTempFile::new_in(&self.blobs)?;
            checked_copy(source, saved.as_file_mut(), hash)?;
            // Concurrent first builds can upload the same bytes. A rename
            // replaces an entire file and never changes another job's input.
            saved.persist(self.blobs.join(hash))?;
            Ok(())
        })
    }

    pub(crate) fn previous(&self) -> Option<Manifest> {
        fs::read(&self.manifest)
            .ok()
            .and_then(|data| serde_json::from_slice::<Manifest>(&data).ok())
            .filter(|old| self.source.is_dir() && files::validate(old, true).is_ok())
    }

    /// Preserve unchanged mtimes for Cargo. A changed file, including a revert
    /// to bytes already in the store, is installed with a new server timestamp.
    pub(crate) fn prepare(&self, files: &Manifest) -> Result<()> {
        self.prepare_view(files, None)
    }

    // Never mount an entire home folder or a checkout containing .git or
    // ignored secrets. Reflink only changed inputs into the sandbox view.
    // On filesystems with no cloning, copy just the changed files instead.
    pub(crate) fn prepare_view(&self, files: &Manifest, local: Option<&File>) -> Result<()> {
        files::validate(files, true)?;
        let previous = self.previous();
        if previous.as_ref() == Some(files) {
            return Ok(());
        }
        // The absence of the marker after an interruption forces a clean view
        // next time, including when a source directory became a symbolic link.
        remove(&self.manifest)?;
        let previous = match previous {
            Some(old) => old,
            None => {
                if self.source.try_exists()? {
                    fs::remove_dir_all(&self.source)?;
                }
                private(&self.source)?;
                Manifest::new()
            }
        };
        for (name, old) in &previous {
            if files.get(name) == Some(old) {
                continue;
            }
            let path = self.source.join(name);
            remove(&path)?;
            for dir in path.ancestors().skip(1).take_while(|p| *p != self.source) {
                match fs::remove_dir(dir) {
                    Ok(()) => (),
                    Err(e) if e.kind() == ErrorKind::DirectoryNotEmpty => break,
                    Err(e) if e.kind() == ErrorKind::NotFound => (),
                    Err(e) => return Err(e.into()),
                }
            }
        }
        for (name, item) in files {
            if previous.get(name) == Some(item) {
                continue;
            }
            let path = self.source.join(name);
            private(path.parent().unwrap())?;
            match item {
                Item::File {
                    hash,
                    execute,
                    size,
                } => {
                    let count = if let Some(root) = local {
                        let mut input = files::open(root, name)?;
                        let mut output = File::create_new(&path)?;
                        if rustix::fs::ioctl_ficlone(&output, &input).is_err() {
                            checked_copy(&mut input, &mut output, hash)?;
                        } else {
                            ensure!(
                                files::digest(File::open(&path)?)? == *hash,
                                files::Changed(
                                    "A file changed while preparing the build. Try again.".into()
                                )
                            );
                        }
                        output.metadata()?.len()
                    } else {
                        fs::copy(self.blobs.join(hash), &path)
                            .with_context(|| format!("Cannot restore {}", name.display()))?
                    };
                    ensure!(count == *size, "A file in the build cache was truncated.");
                    fs::set_permissions(
                        &path,
                        Permissions::from_mode(if *execute { 0o755 } else { 0o644 }),
                    )?;
                }
                Item::Link(target) => symlink(target, &path)?,
            }
        }
        atomic(&self.manifest, &serde_json::to_vec(files)?)
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        // A waiter must see the lock released by the time it gets CLOSE_WRITE.
        let _ = self.lease.unlock();
    }
}

pub(crate) fn wanted_outputs(
    root: &Path,
    index: &mut files::Index,
    files: &Manifest,
) -> Result<Vec<PathBuf>> {
    files::validate(files, false)?;
    let mut wanted = Vec::new();
    let dir = File::open(root)?;
    for (name, item) in files {
        if !index
            .file(&dir, name)
            .is_ok_and(|existing| existing == *item)
        {
            wanted.push(name.clone());
        }
    }
    Ok(wanted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::Index;
    use std::net::{Shutdown, TcpListener, TcpStream};
    use std::os::unix::fs::MetadataExt;
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    fn peers() -> Result<(TcpStream, TcpStream)> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let laptop = TcpStream::connect(listener.local_addr()?)?;
        Ok((laptop, listener.accept()?.0))
    }

    #[test]
    fn cancelling_a_job_waiting_for_its_worktree_leaves_the_running_job_alone() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let state = State::new(dir.path().join("state"), dir.path().join("cache"));
        let (owner, tree) = ("a".repeat(64), "b".repeat(64));
        let (_first_client, first_pc) = peers()?;
        for on_pc in [true, false] {
            let first = Store::acquire(&state, &owner, &tree, &first_pc, || unreachable!())?;
            let (laptop, pc) = peers()?;
            let (done, wait) = mpsc::channel();
            thread::scope(|scope| -> Result<()> {
                scope.spawn(|| {
                    let result = Store::acquire(&state, &owner, &tree, &pc, || Ok(()));
                    let _ = done.send(result);
                });
                if on_pc {
                    pc.shutdown(Shutdown::Read)?;
                } else {
                    laptop.shutdown(Shutdown::Both)?;
                }
                let outcome = wait.recv_timeout(Duration::from_secs(3));
                // Release the first lease even on a regression so that the
                // other thread can end before the test reports its failure.
                drop(first);
                let error = outcome?.err().context("The second job took the lease.")?;
                assert_eq!(error.to_string(), "The build was cancelled.");
                Ok(())
            })?;
        }
        Ok(())
    }

    fn send(store: &Store, dir: &Path, names: &[&str]) -> Result<usize> {
        let mut files = Manifest::new();
        let mut index = Index::default();
        for name in names {
            files.insert(
                (*name).into(),
                index.file(&File::open(dir)?, Path::new(name))?,
            );
        }
        let wanted = store.missing(&files)?;
        let mut bytes = Vec::new();
        files::send(&mut bytes, dir, &files, &wanted)?;
        store.receive(&mut bytes.as_slice(), &files, &wanted)?;
        store.prepare(&files)?;
        Ok(wanted.len())
    }

    #[test]
    fn a_racing_edit_restarts_the_whole_copy_once() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let state = State::new(dir.path().join("state"), dir.path().join("cache"));
        let (_laptop, pc) = peers()?;
        let store = Store::acquire(
            &state,
            &"a".repeat(64),
            &"1".repeat(64),
            &pc,
            || unreachable!(),
        )?;
        let root = File::open(dir.path())?;
        let write = |value: &str| -> Result<()> {
            fs::write(dir.path().join("first"), value)?;
            fs::write(dir.path().join("second"), value)?;
            Ok(())
        };
        for keep_editing in [false, true] {
            write("start")?;
            let mut attempts = 0;
            let result = files::retry_changed(|| {
                attempts += 1;
                if attempts == 2 {
                    fs::write(dir.path().join("first"), "edit1")?;
                }
                let mut index = Index::default();
                let mut files = Manifest::new();
                for name in ["first", "second"] {
                    files.insert(name.into(), index.file(&root, Path::new(name))?);
                }
                // The second file no longer matches its hash. A retry must
                // discard even the first file, already copied successfully.
                if attempts == 1 || keep_editing {
                    fs::write(dir.path().join("second"), format!("edit{attempts}"))?;
                }
                store.prepare_view(&files, Some(&root))
            });
            assert_eq!(attempts, 2);
            if keep_editing {
                assert!(result.unwrap_err().is::<files::Changed>());
                assert!(store.previous().is_none());
            } else {
                result?;
                for name in ["first", "second"] {
                    assert_eq!(fs::read_to_string(store.source.join(name))?, "edit1");
                }
            }
        }
        Ok(())
    }

    #[test]
    fn same_bytes_cross_worktrees_but_changes_are_private_and_reverts_are_fresh() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let state = State::new(dir.path().join("state"), dir.path().join("cache"));
        let owner = "a".repeat(64);
        let (_laptop, pc) = peers()?;
        let a = Store::acquire(&state, &owner, &"1".repeat(64), &pc, || unreachable!())?;
        let b = Store::acquire(&state, &owner, &"2".repeat(64), &pc, || unreachable!())?;
        assert_ne!(a.target, b.target);
        assert!(Store::acquire(&state, &owner, "../outside", &pc, || unreachable!()).is_err());
        fs::write(dir.path().join("a"), "same")?;
        fs::write(dir.path().join("b"), "same")?;
        assert_eq!(send(&a, dir.path(), &["a", "b"])?, 1);
        assert_eq!(send(&b, dir.path(), &["a"])?, 0);
        let original = File::open(a.source.join("a"))?;
        assert_eq!(send(&a, dir.path(), &["a"])?, 0);
        assert_eq!(
            fs::metadata(a.source.join("a"))?.ino(),
            original.metadata()?.ino()
        );
        assert!(!a.source.join("b").exists());
        fs::write(dir.path().join("a"), "new")?;
        assert_eq!(send(&a, dir.path(), &["a"])?, 1);
        assert_eq!(fs::read_to_string(b.source.join("a"))?, "same");
        fs::write(dir.path().join("a"), "same")?;
        assert_eq!(send(&a, dir.path(), &["a"])?, 0);
        assert_ne!(
            fs::metadata(a.source.join("a"))?.ino(),
            original.metadata()?.ino()
        );
        fs::remove_file(&a.manifest)?;
        fs::write(a.source.join("interrupted"), "unfinished")?;
        assert_eq!(send(&a, dir.path(), &["a"])?, 0);
        assert!(!a.source.join("interrupted").exists());
        Ok(())
    }
}
