//! Whose computer this is, and what its system has.

use crate::hand::Hand;
use crate::look::System;
use serde::Deserialize;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Longer than any healthy computer needs, and short enough to wait for (`nix/modules/starts.nix` gives the whole step more).
const PATIENCE: Duration = Duration::from_secs(8);

/// `/etc/doma/system.json`, as far as it matters here.
#[derive(Debug, Deserialize)]
struct Owner {
    owner: String,
    uid: u32,
}

/// `/etc/doma/starts.json`, which `nix/modules/starts.nix` writes.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
struct Settings {
    git: PathBuf,
    declared: Vec<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct Computer {
    pub user: u32,
    pub hand: Hand,
}

fn read<T: serde::de::DeserializeOwned>(path: &Path) -> io::Result<T> {
    let named = |error| io::Error::other(format!("{}: {error}", path.display()));
    let text = fs::read(path).map_err(|error| named(error.to_string()))?;
    serde_json::from_slice(&text).map_err(|error| named(error.to_string()))
}

impl Computer {
    /// `etc` is `/etc`.
    pub fn read(etc: &Path) -> io::Result<Computer> {
        let owner: Owner = read(&etc.join("doma/system.json"))?;
        let settings: Settings = read(&etc.join("doma/starts.json"))?;
        let users = fs::read_to_string(etc.join("passwd"))?;
        let (group, home) = users
            .lines()
            .find_map(|line| of_user(line, owner.uid))
            .filter(|(group, _)| owner.uid != 0 && *group != 0)
            .ok_or_else(|| {
                io::Error::other("The owner of this computer isn't in its list of users.")
            })?;
        let profile = Path::new("/etc/profiles/per-user").join(&owner.owner);
        let system = Path::new("/run/current-system");
        Ok(Computer {
            user: owner.uid,
            hand: Hand {
                home,
                system: System {
                    programs: vec![
                        "/run/wrappers/bin".into(),
                        system.join("doma/cargo/bin"),
                        system.join("sw/bin"),
                        profile.join("bin"),
                    ],
                    apps: vec![
                        system.join("sw/share/applications"),
                        profile.join("share/applications"),
                    ],
                    declared: settings.declared,
                    git: settings.git,
                },
                owner: Some((owner.uid, group)),
                program: std::env::current_exe()?,
                patience: PATIENCE,
            },
        })
    }
}

/// `amber:x:1000:100:Amber:/home/amber:/bin/bash`
fn of_user(line: &str, user: u32) -> Option<(u32, PathBuf)> {
    let parts: Vec<&str> = line.split(':').collect();
    let [_, _, id, group, _, home, ..] = parts[..] else {
        return None;
    };
    let is_plain = home.starts_with('/') && home.len() > 1 && !home.contains("..");
    (id.parse() == Ok(user) && is_plain).then_some((group.parse().ok()?, home.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_owner_comes_from_the_files_of_the_system() {
        let etc = tempfile::tempdir().unwrap();
        let write = |name: &str, text: &str| {
            let path = etc.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        write(
            "doma/system.json",
            r#"{"version": 1, "owner": "amber", "uid": 1000}"#,
        );
        write(
            "doma/starts.json",
            r#"{"git": "/nix/store/x-git/bin/git", "declared": []}"#,
        );
        write(
            "passwd",
            "root:x:0:0::/root:/bin/sh\namber:x:1000:100::/home/amber:/bin/bash\n",
        );
        let computer = Computer::read(etc.path()).unwrap();
        assert_eq!(computer.hand.home, Path::new("/home/amber"));
        assert_eq!(computer.hand.owner, Some((1000, 100)));
        write("doma/system.json", r#"{"owner": "root", "uid": 0}"#);
        assert!(Computer::read(etc.path()).is_err());
    }
}
