//! A job gets a private writable layer over the server's completed sccache entries.
//! No build can edit another job's cached files. Only immutable regular entries from
//! a finished sandbox are admitted. Doma pairs the server only with trusted clients.

use crate::request::relative;
use anyhow::{Result, ensure};
use std::fs::{self, File};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use walkdir::WalkDir;

const MAX_ENTRY: u64 = 512 * 1024 * 1024;

fn bytes(gib: u32) -> u64 {
    u64::from(gib) << 30
}

/// Pin a scope while compiling, publishing or importing its units. Advisory
/// directory locks go away on process death. Check the identity *after*
/// acquiring the lock in case eviction won the race with open().
pub(crate) struct Lease {
    directory: File,
    cache: PathBuf,
    budget: u64,
    changed: OnceLock<()>,
}

fn identity(meta: &fs::Metadata) -> (u64, u64) {
    (meta.dev(), meta.ino())
}

impl Lease {
    pub(crate) fn acquire(state: &Path, scope: &Path, gib: u32) -> Result<Self> {
        fs::create_dir_all(scope)?;
        let directory = File::open(scope)?;
        directory.try_lock_shared()?;
        ensure!(identity(&directory.metadata()?) == identity(&scope.symlink_metadata()?));
        Ok(Self {
            directory,
            cache: state.join("cache"),
            budget: bytes(gib),
            changed: OnceLock::new(),
        })
    }

    pub(crate) fn changed(&self) {
        let _ = self.changed.set(());
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let _ = self.directory.unlock();
        // Publishing may have pushed this scope over budget. If another
        // reader is still using it, the last reader will retry the trim.
        let pending = self.cache.with_file_name("trim-pending");
        if self.changed.get().is_some() || pending.exists() {
            let _ = fs::remove_file(pending);
            trim(&self.cache, self.budget);
        }
    }
}

fn evict(path: &Path, expected: (u64, u64), scratch: &Path) -> Result<()> {
    let directory = File::open(path)?;
    directory.try_lock()?;
    ensure!(
        identity(&directory.metadata()?) == expected
            && identity(&path.symlink_metadata()?) == expected
    );
    let aside = tempfile::tempdir_in(scratch)?;
    // Never expose a half-removed unit, even if the server dies during
    // recursive deletion. A new producer can immediately start afresh.
    fs::rename(path, aside.path().join("old"))?;
    drop(directory);
    aside.close()?;
    Ok(())
}

pub(crate) fn prepare(root: &Path, gib: u32) -> Result<()> {
    for name in ["cache", "registry", "git", "scratch"] {
        fs::create_dir_all(root.join(name))?;
    }
    for name in [".package-cache", ".package-cache-mutate"] {
        File::options()
            .create(true)
            .append(true)
            .open(root.join(name))?;
    }
    trim(&root.join("cache"), bytes(gib));
    Ok(())
}

pub(crate) fn publish(from: &Path, into: &Path, gib: u32) -> bool {
    let budget = bytes(gib);
    let mut added = 0;
    for entry in WalkDir::new(from).max_depth(5).into_iter().flatten() {
        if !entry.file_type().is_file() {
            continue;
        }
        let Ok(name) = entry.path().strip_prefix(from) else {
            continue;
        };
        if !relative(name)
            || !name.iter().all(|part| {
                let bytes = part.as_encoded_bytes();
                matches!(bytes.len(), 1 | 2 | 64) && bytes.iter().all(u8::is_ascii_hexdigit)
            })
            || name.file_name().is_none_or(|p| p.len() != 64)
        {
            continue;
        }
        let Ok(data) = entry.metadata() else { continue };
        if data.len() == 0 || data.len() > MAX_ENTRY {
            continue;
        }
        let path = into.join(name);
        if fs::create_dir_all(path.parent().unwrap()).is_ok()
            && fs::hard_link(entry.path(), &path).is_ok()
        {
            added += data.len();
            if added >= budget {
                break;
            }
        }
    }
    if added > 0 {
        trim(into, budget);
    }
    added > 0
}

fn trim(root: &Path, budget: u64) {
    let mut files = Vec::new();
    let mut total = 0;
    for entry in WalkDir::new(root).max_depth(5).into_iter().flatten() {
        if entry.file_type().is_file()
            && let Ok(meta) = entry.metadata()
        {
            total += meta.len();
            files.push((meta.modified().ok(), meta.len(), entry.into_path(), None));
        }
    }
    // A registry unit and its fingerprints must leave together. Evict a
    // complete scope, including its command indexes, under the same byte
    // limit as the compiler cache. The worktrees own their private copies.
    if let Some(state) = root.parent()
        && let Ok(scopes) = fs::read_dir(state.join("seeds"))
    {
        for scope in scopes.flatten() {
            let Ok(meta) = scope.metadata() else { continue };
            if !meta.is_dir() {
                continue;
            }
            let mut size = 4096;
            for entry in WalkDir::new(scope.path()).into_iter().flatten() {
                if entry.file_type().is_file()
                    && let Ok(meta) = entry.metadata()
                {
                    size += meta.len().max(4096);
                }
            }
            total += size;
            files.push((
                meta.modified().ok(),
                size,
                scope.path(),
                Some(identity(&meta)),
            ));
        }
    }
    if total > budget {
        files.sort_unstable();
        for (_, len, path, scope) in files {
            let removed = if let Some(expected) = scope {
                evict(&path, expected, &root.with_file_name("scratch")).is_ok()
            } else {
                fs::remove_file(&path).is_ok()
            };
            if removed {
                total -= len;
            }
            if total <= budget * 9 / 10 {
                break;
            }
        }
        if total > budget {
            let _ = File::create_new(root.with_file_name("trim-pending"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cold_publication_reports_only_entries_actually_added() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let private = temp.path().join("private");
        let shared = temp.path().join("shared");
        fs::create_dir(&private)?;
        fs::write(private.join("unfinished"), "partial")?;
        assert!(!publish(&private, &shared, 1));
        let name = "a".repeat(64);
        fs::write(private.join(&name), "finished")?;
        assert!(publish(&private, &shared, 1));
        assert_eq!(fs::read(shared.join(name))?, b"finished");
        assert!(!publish(&private, &shared, 1));
        Ok(())
    }

    #[test]
    fn eviction_skips_active_readers_and_cannot_remove_a_replacement() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let state = temp.path();
        prepare(state, 1)?;
        let root = state.join("cache");
        let scope = state.join("seeds/shared");
        let publisher = Lease::acquire(state, &scope, 1)?;
        let reader = Lease::acquire(state, &scope, 1)?;
        let old = File::open(&scope)?;
        fs::write(scope.join("fingerprint"), "ready")?;
        fs::write(scope.join("object"), "compiled")?;
        trim(&root, 0);
        assert!(scope.join("fingerprint").exists());
        drop(publisher);
        trim(&root, 0);
        assert_eq!(fs::read_to_string(scope.join("object"))?, "compiled");
        drop(reader);
        trim(&root, 0);
        assert!(!scope.exists());

        // Another trim may already have recorded the old path and size.
        fs::create_dir(&scope)?;
        fs::write(scope.join("new"), "new")?;
        assert!(evict(&scope, identity(&old.metadata()?), &state.join("scratch")).is_err());
        assert!(scope.join("new").exists());
        Ok(())
    }

    #[test]
    fn lowering_the_shared_cache_budget_leaves_project_outputs_alone() -> Result<()> {
        let temp = tempfile::tempdir()?;
        prepare(temp.path(), 1)?;
        let shared = temp.path().join("cache/entry");
        let scope = temp.path().join("seeds/one");
        fs::create_dir_all(&scope)?;
        fs::write(scope.join("dependency"), "shared")?;
        let private = temp.path().join("target");
        fs::write(&shared, "shared")?;
        fs::write(&private, "private")?;
        prepare(temp.path(), 0)?;
        assert!(!shared.exists());
        assert!(!scope.exists());
        assert!(private.exists());
        Ok(())
    }
}
