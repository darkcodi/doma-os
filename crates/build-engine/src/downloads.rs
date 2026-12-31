//! A completed download can serve any worktree. A change to a Rust source file
//! needn't make Cargo walk the whole dependency graph a second time. Cargo still
//! checks fingerprints and runs normally on every build.

use crate::request::{Request, read, regular};
use crate::tools::Tools;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use walkdir::WalkDir;

type Key = [u8; 32];
const INDEX: &str = "index.crates.io-1949cf8c6b5b557f";
pub(crate) const PUBLIC: &str = "registry+https://github.com/rust-lang/crates.io-index";

// The two public repositories in Doma's lock file. Never expose the rest of the
// server owner's Git cache, checkouts, hooks, credentials or Cargo configuration.
const GIT: &[(&str, &str)] = &[
    (
        "git+https://github.com/Smithay/smithay?",
        "smithay-312425d48e59d8c8",
    ),
    (
        "git+https://github.com/alacritty/alacritty?",
        "alacritty-3f987db619102200",
    ),
];

#[derive(Default)]
pub(crate) struct Downloads {
    ready: Mutex<VecDeque<Key>>,
    copying: Mutex<()>,
}

#[derive(Clone)]
pub(crate) struct Plan {
    pub(crate) key: Option<Key>,
    pub(crate) host: String,
    pub ready: bool,
    pub copied: u64,
}

impl Downloads {
    pub fn plan(&self, state: &Path, root: &Path, req: &Request, tools: &Tools) -> Plan {
        let mut plan = Plan {
            host: tools.host.clone(),
            key: None,
            ready: false,
            copied: 0,
        };
        let Some(lock) = req
            .manifest
            .ancestors()
            .skip(1)
            .find_map(|dir| read(root, &dir.join("Cargo.lock"), 16 * 1024 * 1024))
        else {
            return plan;
        };
        if let Some(key) = key(root, req, tools, &lock) {
            plan.key = Some(key);
            plan.ready = self.ready.lock().unwrap().contains(&key);
        }
        if !plan.ready
            && let Some(home) = cargo_home()
        {
            let _guard = self.copying.lock().unwrap();
            plan.copied = seed(&home, state, &lock);
        }
        plan
    }

    pub fn completed(&self, plan: Plan, succeeded: bool) {
        if let Some(key) = plan.key {
            let mut ready = self.ready.lock().unwrap();
            ready.retain(|k| *k != key);
            if succeeded {
                if ready.len() >= 512 {
                    ready.pop_front();
                }
                ready.push_back(key);
            }
        }
    }
}

fn key(root: &Path, req: &Request, tools: &Tools, lock: &[u8]) -> Option<Key> {
    let mut hash = Sha256::new();
    let mut add = |bytes: &[u8]| {
        hash.update((bytes.len() as u64).to_le_bytes());
        hash.update(bytes);
    };
    add(lock);
    add(tools.host.as_bytes());
    add(tools.version.as_bytes());
    add(req.manifest.as_os_str().as_encoded_bytes());
    for target in &req.targets {
        add(target.as_bytes());
    }
    let mut count = 0;
    for file in WalkDir::new(root)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|e| e.file_name() != ".git")
    {
        let file = file.ok()?;
        if file.file_name() != "Cargo.toml" {
            continue;
        }
        count += 1;
        if count > 4096 {
            return None;
        }
        let relative = file.path().strip_prefix(root).ok()?;
        add(relative.as_os_str().as_encoded_bytes());
        add(&read(root, relative, 4 * 1024 * 1024)?);
    }
    Some(hash.finalize().into())
}

fn cargo_home() -> Option<PathBuf> {
    let path = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".cargo")))?;
    (path.is_absolute() && path.is_dir()).then_some(path)
}

#[derive(Deserialize)]
struct Lock {
    package: Vec<Package>,
}
#[derive(Deserialize)]
struct Package {
    name: String,
    version: String,
    source: Option<String>,
}

/// Copy only public archives requested by this lock file. Create new files, never
/// hard links back to the owner's own cache. Missing entries use regular Cargo fetch.
fn seed(home: &Path, state: &Path, lock: &[u8]) -> u64 {
    let Ok(lock) = std::str::from_utf8(lock) else {
        return 0;
    };
    let Ok(lock) = toml::from_str::<Lock>(lock) else {
        return 0;
    };
    let mut copied = 0;
    for (url, name) in GIT {
        if lock
            .package
            .iter()
            .any(|p| p.source.as_deref().is_some_and(|s| s.starts_with(url)))
        {
            copied += public_git(home, state, name);
        }
    }
    let index = Path::new("registry/index").join(INDEX);
    let cache = Path::new("registry/cache").join(INDEX);
    let mut configured = false;
    for package in lock.package.into_iter().take(16_384) {
        if package.source.as_deref() != Some(PUBLIC) {
            continue;
        }
        let name = package.name;
        let version = package.version;
        if name.is_empty()
            || name.len() > 128
            || version.len() > 128
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
            || !version
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-+.".contains(&b))
        {
            continue;
        }
        let lower = name.to_ascii_lowercase();
        let prefix = match name.len() {
            1 => "1".to_owned(),
            2 => "2".to_owned(),
            3 => format!("3/{}", &lower[..1]),
            _ => format!("{}/{}", &lower[..2], &lower[2..4]),
        };
        if !configured && regular(home, &index.join("config.json")).is_some() {
            let _ = new_file(&state.join(&index).join("config.json"), |f| {
                f.write_all(
                    br#"{"dl":"https://static.crates.io/crates","api":"https://crates.io"}"#,
                )?;
                Ok(0)
            });
            configured = true;
        }
        copied += copy(home, state, &index.join(".cache").join(prefix).join(lower));
        copied += copy(home, state, &cache.join(format!("{name}-{version}.crate")));
    }
    copied
}

fn public_git(home: &Path, state: &Path, name: &str) -> u64 {
    let db = Path::new("git/db").join(name);
    let packs = db.join("objects/pack");
    let Ok(sources) = fs::read_dir(home.join(&packs)) else {
        return 0;
    };
    let target = state.join(db);
    let _ = fs::create_dir_all(target.join("refs/heads"));
    let _ = fs::create_dir_all(target.join("refs/tags"));
    for (file, text) in [
        ("HEAD", "ref: refs/heads/main\n"),
        (
            "config",
            "[core]\nrepositoryformatversion = 0\nbare = true\n",
        ),
    ] {
        let _ = new_file(&target.join(file), |f| {
            f.write_all(text.as_bytes())?;
            Ok(0)
        });
    }
    let mut copied = 0;
    for entry in sources.flatten() {
        let name = entry.file_name();
        let Some((id, ext)) = name
            .to_str()
            .and_then(|s| s.strip_prefix("pack-"))
            .and_then(|s| s.split_once('.'))
        else {
            continue;
        };
        if matches!(ext, "pack" | "idx")
            && id.len() == 40
            && id.bytes().all(|b| b.is_ascii_hexdigit())
        {
            copied += copy(home, state, &packs.join(name));
        }
    }
    copied
}

fn new_file(to: &Path, write: impl FnOnce(&mut fs::File) -> io::Result<u64>) -> io::Result<u64> {
    if to.exists() {
        return Ok(0);
    }
    let parent = to.parent().unwrap();
    fs::create_dir_all(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    let count = write(file.as_file_mut())?;
    file.persist_noclobber(to)?;
    Ok(count)
}

fn copy(home: &Path, state: &Path, path: &Path) -> u64 {
    let Some(mut input) = regular(home, path) else {
        return 0;
    };
    new_file(&state.join(path), |target| io::copy(&mut input, target)).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn only_public_archives_in_the_lock_and_no_links_or_credentials_are_borrowed()
    -> anyhow::Result<()> {
        let home = tempfile::tempdir()?;
        let state = tempfile::tempdir()?;
        let cache = Path::new("registry/cache").join(INDEX);
        fs::create_dir_all(home.path().join(&cache))?;
        fs::write(home.path().join("credentials.toml"), "private")?;
        fs::write(home.path().join(&cache).join("known-1.crate"), b"known")?;
        fs::write(home.path().join(&cache).join("unused-1.crate"), b"unused")?;
        symlink(
            home.path().join("credentials.toml"),
            home.path().join(&cache).join("trick-1.crate"),
        )?;
        let lock = format!(
            "[[package]]\nname='known'\nversion='1'\nsource='{PUBLIC}'\n[[package]]\nname='trick'\nversion='1'\nsource='{PUBLIC}'"
        );
        assert_eq!(seed(home.path(), state.path(), lock.as_bytes()), 5);
        let copy = state.path().join(cache);
        assert!(!copy.join("trick-1.crate").exists());
        assert!(!copy.join("unused-1.crate").exists());
        assert!(!state.path().join("credentials.toml").exists());
        fs::write(copy.join("known-1.crate"), "changed")?;
        assert_eq!(
            fs::read(
                home.path()
                    .join("registry/cache")
                    .join(INDEX)
                    .join("known-1.crate")
            )?,
            b"known"
        );
        Ok(())
    }
}
