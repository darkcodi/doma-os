//! A job gets a private writable layer over the server's completed sccache entries.
//! No build can edit another job's cached files. Only immutable regular entries from
//! a finished sandbox are admitted. Doma pairs the server only with trusted clients.

use crate::request::relative;
use anyhow::Result;
use std::fs::{self, File};
use std::path::Path;
use walkdir::WalkDir;

const MAX_ENTRY: u64 = 512 * 1024 * 1024;

fn bytes(gib: u32) -> u64 {
    u64::from(gib) << 30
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
            files.push((meta.modified().ok(), meta.len(), entry.into_path()));
        }
    }
    if total > budget {
        files.sort_unstable();
        for (_, len, path) in files {
            if fs::remove_file(&path).is_ok() {
                total -= len;
            }
            if total <= budget * 9 / 10 {
                break;
            }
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
    fn lowering_the_shared_cache_budget_leaves_project_outputs_alone() -> Result<()> {
        let temp = tempfile::tempdir()?;
        prepare(temp.path(), 1)?;
        let shared = temp.path().join("cache/entry");
        let private = temp.path().join("target");
        fs::write(&shared, "shared")?;
        fs::write(&private, "private")?;
        prepare(temp.path(), 0)?;
        assert!(!shared.exists());
        assert!(private.exists());
        Ok(())
    }
}
