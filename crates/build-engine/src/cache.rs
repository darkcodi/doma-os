//! A job gets a private writable layer over the server's completed sccache entries.
//! No build can edit another job's cached files. Only immutable regular entries from
//! a finished sandbox are admitted. Doma pairs the server only with trusted clients.

use crate::request::relative;
use anyhow::Result;
use std::fs::{self, File};
use std::path::Path;
use walkdir::WalkDir;

const BUDGET: u64 = 16 * 1024 * 1024 * 1024;
const MAX_ENTRY: u64 = 512 * 1024 * 1024;

pub(crate) fn prepare(root: &Path) -> Result<()> {
    for name in ["cache", "registry", "git", "scratch"] {
        fs::create_dir_all(root.join(name))?;
    }
    for name in [".package-cache", ".package-cache-mutate"] {
        File::options()
            .create(true)
            .append(true)
            .open(root.join(name))?;
    }
    Ok(())
}

pub(crate) fn publish(from: &Path, into: &Path) {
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
            if added >= BUDGET {
                break;
            }
        }
    }
    if added > 0 {
        trim(into);
    }
}

fn trim(root: &Path) {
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
    if total > BUDGET {
        files.sort_unstable();
        for (_, len, path) in files {
            if fs::remove_file(&path).is_ok() {
                total -= len;
            }
            if total < BUDGET * 9 / 10 {
                break;
            }
        }
    }
}
