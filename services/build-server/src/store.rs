//! The server's content store. Sources shared by different worktrees are immutable.
//! Each worktree has a private, persistent source view and Cargo target directory.

use crate::files::{self, Item, Manifest, checked_copy};
use crate::state::{State, atomic, private, remove};
use anyhow::{Context, Result, ensure};
use std::collections::BTreeSet;
use std::fs::{self, File, Permissions};
use std::io::{BufRead, ErrorKind};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use tempfile::NamedTempFile;

pub(crate) struct Store {
    blobs: PathBuf,
    manifest: PathBuf,
    _lease: File,
    pub(crate) source: PathBuf,
    pub(crate) target: PathBuf,
}

fn key(name: &str) -> bool {
    name.len() == 64 && name.bytes().all(|b| b.is_ascii_hexdigit())
}

impl Store {
    /// The lock survives until artifacts have been read. Agents in different
    /// worktrees never hold each other up.
    pub(crate) fn acquire(state: &State, client: &str, worktree: &str) -> Result<Self> {
        ensure!(key(client) && key(worktree), "Invalid build directory.");
        let owner = state.cache.join("clients").join(client);
        let blobs = owner.join("files");
        let folder = owner.join("trees").join(worktree);
        private(&blobs)?;
        private(&folder)?;
        let lease = File::options()
            .create(true)
            .write(true)
            .truncate(false)
            .open(folder.join("lease"))?;
        lease.lock()?;
        let target = folder.join("target");
        private(&target)?;
        Ok(Self {
            blobs,
            manifest: folder.join("source.json"),
            source: folder.join("source"),
            target,
            _lease: lease,
        })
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
                    let count = fs::copy(self.blobs.join(hash), &path)
                        .with_context(|| format!("Cannot restore {}", name.display()))?;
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
    use std::os::unix::fs::MetadataExt;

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
    fn same_bytes_cross_worktrees_but_changes_are_private_and_reverts_are_fresh() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let state = State::new(dir.path().join("state"), dir.path().join("cache"));
        let owner = "a".repeat(64);
        let a = Store::acquire(&state, &owner, &"1".repeat(64))?;
        let b = Store::acquire(&state, &owner, &"2".repeat(64))?;
        assert_ne!(a.target, b.target);
        assert!(Store::acquire(&state, &owner, "../outside").is_err());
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
