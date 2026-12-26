//! Finished programs of a fork, so that nobody has to compile them on a laptop.
//!
//! A repository with Doma can have two entries on its Releases page whose files are a package cache for Nix: one for its
//! releases and one for its main branch (`nix/programs.sh`). A running system asks those of its own repository about
//! everything (`nix/modules/nix.nix`). Those of another repository are asked during a single build: that of the system
//! that the owner has chosen to run.
//!
//! Nothing in such a cache is signed. Nix takes its word that a program is what its name says, and keeps it for everything
//! else on the computer. For the system that will run here, that gives nothing away: whoever controls the repository also
//! wrote the source of this system. For a preview it would, so only [`crate::helper`] can ask for it. If the source says
//! what its programs have to be, [`crate::finished`] compares them.

use doma_profile::Origin;
use doma_snapshot::{Build, Manifest};
use serde_json::Value;
use std::path::Path;

/// A part of the address that every such cache has.
pub(crate) const RELEASE: &str = "/releases/download/programs-";
/// What comes after it.
const ENTRIES: [&str; 2] = ["releases", "main"];

/// The finished programs of one repository on GitHub.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Programs {
    owner: String,
    name: String,
}

impl Programs {
    /// Those of the repository that a snapshot takes its Doma build from. `snapshot` is the folder of one that was
    /// checked.
    ///
    /// The lock file that Nix gets can't say it, because the source of a fork comes from the snapshot. That of the
    /// profile can, and it only counts if it names the repository that the owner has read in the review.
    pub fn of(snapshot: &Path) -> Option<Programs> {
        let read = |name: &str| std::fs::read(snapshot.join(name)).ok();
        let manifest: Manifest = serde_json::from_slice(&read("snapshot.json")?).ok()?;
        let reviewed = match manifest.build {
            Build::Release { version } => Origin::Release(version),
            Build::Repository { url, .. } => Origin::of(&url),
            Build::Folder => return None,
        };
        let (owner, name) = reviewed.on_github()?;

        let lock: Value = serde_json::from_slice(&read("flake.lock")?).ok()?;
        let build = &lock["nodes"][lock["root"].as_str()?]["inputs"]["doma"];
        let locked = &lock["nodes"][build.as_str()?]["locked"];
        // With a `host`, it is on a GitHub of somebody's own.
        if locked["type"] != "github" || !locked["host"].is_null() {
            return None;
        }
        let same = |key: &str, reviewed: &str| {
            let locked = locked[key].as_str().unwrap_or_default();
            locked.eq_ignore_ascii_case(reviewed)
        };
        // The rules of GitHub. Both become a part of an address, and that of an option of Nix that is a list.
        let fine = |text: &str, longest: usize, also: &[u8]| {
            (1..=longest).contains(&text.len())
                && text
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || also.contains(&byte))
        };
        let good = same("owner", owner)
            && same("repo", name)
            && fine(owner, 39, b"-")
            && fine(name, 100, b"-_.");
        good.then(|| Programs {
            owner: owner.to_owned(),
            name: name.to_owned(),
        })
    }

    /// As an option of Nix that is a list. Each is written exactly as in `nix/modules/nix.nix`, so that Nix asks nobody
    /// twice. The reasons are there as well.
    pub fn addresses(&self) -> String {
        let Programs { owner, name } = self;
        ENTRIES
            .map(|entry| {
                format!("https://github.com/{owner}/{name}{RELEASE}{entry}?trusted=1&priority=50")
            })
            .join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn of(build: Value, locked: Value) -> Option<String> {
        let folder = tempfile::tempdir().unwrap();
        let manifest = json!({
            "id": "x", "format": 1, "schema": 1, "entry": "doma.toml", "build": build, "files": {},
        });
        // The name of a node means nothing.
        let lock = json!({
            "nodes": {
                "top": {"inputs": {"doma": "doma_2"}},
                "doma_2": {"locked": locked},
                "doma": {"locked": {"type": "github", "owner": "eve", "repo": "doma"}},
            },
            "root": "top",
            "version": 7,
        });
        for (name, content) in [("snapshot.json", manifest), ("flake.lock", lock)] {
            std::fs::write(folder.path().join(name), content.to_string()).unwrap();
        }
        Programs::of(folder.path()).map(|programs| programs.addresses())
    }

    fn repository(url: &str) -> Value {
        json!({"from": "repository", "url": url, "commit": "1".repeat(40)})
    }

    fn github(owner: &str, repo: &str) -> Value {
        json!({"type": "github", "owner": owner, "repo": repo, "rev": "1".repeat(40)})
    }

    #[test]
    fn a_fork_and_a_release_have_programs() {
        let mira = "https://github.com/mira/doma/releases/download/programs-releases?trusted=1&priority=50 \
                    https://github.com/mira/doma/releases/download/programs-main?trusted=1&priority=50";
        for url in [
            "https://github.com/mira/doma",
            "https://github.com/mira/doma.git",
        ] {
            assert_eq!(
                of(repository(url), github("Mira", "doma")).as_deref(),
                Some(mira)
            );
        }
        assert_eq!(
            of(
                json!({"from": "release", "version": "1.0"}),
                github("darkcodi", "doma-os")
            )
            .as_deref(),
            Some(
                "https://github.com/darkcodi/doma-os/releases/download/programs-releases?trusted=1&priority=50 \
                 https://github.com/darkcodi/doma-os/releases/download/programs-main?trusted=1&priority=50"
            )
        );
    }

    #[test]
    fn nobody_gets_in_by_a_lie() {
        let mira = || repository("https://github.com/mira/doma");
        // The lock file names somebody else than the review, or no place on GitHub.
        for locked in [
            github("eve", "doma"),
            github("mira", "other"),
            json!({"type": "github", "owner": "mira", "repo": "doma", "host": "evil.example"}),
            json!({"type": "git", "url": "https://github.com/mira/doma"}),
            json!({"type": "path", "path": "/doma-source"}),
            json!({"owner": "mira", "repo": "doma"}),
            json!(null),
        ] {
            assert_eq!(of(mira(), locked.clone()), None, "{locked}");
        }
        // The review names no repository, although the lock file does.
        assert_eq!(of(json!({"from": "folder"}), github("mira", "doma")), None);
        let release = json!({"from": "release", "version": "1.0"});
        assert_eq!(of(release, github("mira", "doma")), None);
        // Both say the same, and it would become more than one address, or another one.
        for (owner, name) in [
            ("mira", "doma https://evil.example"),
            ("mira", "doma?trusted=1"),
            ("mira", "doma/../../eve/doma"),
            ("mira", ".."),
            ("mira", ""),
            ("-mira.evil", "doma"),
            ("mira@evil.example", "doma"),
            ("m\u{131}ra", "doma"),
            (&"m".repeat(40), "doma"),
            ("mira", &"d".repeat(101)),
        ] {
            let url = format!("https://github.com/{owner}/{name}");
            assert_eq!(of(repository(&url), github(owner, name)), None, "{url}");
        }
    }
}
