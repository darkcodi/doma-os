use anyhow::{Context, Result, bail, ensure};
use doma_launch_proof::protected;
use serde::Deserialize;
use std::{
    fs,
    os::unix::fs::MetadataExt,
    path::{Component, Path, PathBuf},
};

#[derive(Deserialize)]
struct System {
    version: u32,
    owner: String,
    uid: u32,
}

#[derive(PartialEq, Eq)]
pub(super) struct Account {
    pub uid: u32,
    pub gid: u32,
    pub home: PathBuf,
}

impl Account {
    pub(super) fn installed() -> Result<Self> {
        let account = Self::read(&file("/etc/doma/system.json")?, &file("/etc/passwd")?)?;
        protected(account.home.parent().context("Missing home folder")?)?;
        let home = fs::symlink_metadata(&account.home)?;
        ensure!(home.is_dir() && home.uid() == account.uid && home.mode() & 0o022 == 0);
        Ok(account)
    }

    pub(super) fn read(system: &str, passwd: &str) -> Result<Self> {
        let System {
            version,
            owner,
            uid,
        } = serde_json::from_str(system)?;
        ensure!(version == 1 && !matches!(uid, 0 | u32::MAX));
        ensure!(
            owner.len() <= 32
                && owner != "root"
                && owner.starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
                && owner.bytes().all(|c| c.is_ascii_lowercase()
                    || c.is_ascii_digit()
                    || matches!(c, b'_' | b'-'))
        );
        let mut found = None;
        for line in passwd.lines() {
            let fields = line.split(':').collect::<Vec<_>>();
            let [name, _, user, group, _, home, _] = fields.as_slice() else {
                bail!("Invalid account record.");
            };
            ensure!(!name.is_empty() && !line.chars().any(char::is_control));
            let number = user.parse::<u32>()?;
            let gid = group.parse::<u32>()?;
            if *name != owner && number != uid {
                continue;
            }
            ensure!(found.is_none() && *name == owner && number == uid);
            ensure!(
                *user == uid.to_string()
                    && *group == gid.to_string()
                    && !matches!(gid, 0 | u32::MAX)
            );
            ensure!(
                home.strip_prefix('/')
                    .is_some_and(|s| s.split('/').all(|part| !matches!(part, "" | "." | "..")))
            );
            found = Some(Self {
                uid,
                gid,
                home: home.into(),
            });
        }
        found.context("Missing owner account.")
    }
}

// NixOS links /etc files through /etc/static into the store. Check each
// directory before following the next link, including relative targets.
// Checking only the final canonical path could trust a link in /tmp.
fn resolve(path: &Path, links: &mut u8) -> Result<PathBuf> {
    let mut here = PathBuf::new();
    for part in path.components() {
        if part == Component::ParentDir {
            ensure!(here.pop());
            continue;
        }
        here.push(part);
        let info = fs::symlink_metadata(&here)?;
        if info.is_symlink() {
            ensure!(info.uid() == 0 && *links > 0);
            *links -= 1;
            let target = fs::read_link(&here)?;
            here.pop();
            here = resolve(&here.join(target), links)?;
        } else {
            protected(&here)?;
        }
    }
    Ok(here)
}

fn file(path: &str) -> Result<String> {
    let path = resolve(Path::new(path), &mut 12)?;
    let info = protected(&path)?;
    ensure!(info.is_file() && info.len() <= 1024 * 1024);
    Ok(fs::read_to_string(path)?)
}
