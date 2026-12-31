//! Finished programs of a source from before Doma 0.3.0, and what happens if nobody has them any more.
//!
//! Such a repository can have two entries on its Releases page whose files are a package cache for Nix: one for its releases
//! and one for its main branch. They are asked during a single build: that of the system that the owner has chosen to run.
//! The official repository has none any more, and a newer source has a list of archives instead (docs/ARCHITECTURE.md,
//! "Finished programs").
//!
//! Nothing in such a cache is signed. Nix takes its word that a program is what its name says, and keeps it for everything
//! else on the computer. For the system that will run here, that gives nothing away: whoever controls the repository also
//! wrote the source of this system. For a preview it would, so only [`crate::helper`] can ask for it. If the source says
//! what its programs have to be, [`crate::finished`] compares them.

use crate::finished::Listed;
use doma_profile::Origin;
use doma_snapshot::{Build, Manifest};
use serde_json::Value;
use std::path::Path;

/// A part of the address that every such cache has.
pub(crate) const RELEASE: &str = "/releases/download/programs-";
/// What comes after it.
const ENTRIES: [&str; 2] = ["releases", "main"];

/// What the owner's choice says about the programs of a source without a complete list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Offer {
    /// Whoever chooses a folder wants it compiled.
    Folder,
    /// The official repository. `lost`: a release whose programs nobody has any more, whatever its source says.
    Official { lost: bool },
    /// Another repository, and its caches if it can have some.
    Fork(Option<Programs>),
}

impl Offer {
    /// `snapshot` is the folder of one that was checked.
    pub fn of(snapshot: &Path) -> Offer {
        let manifest = std::fs::read(snapshot.join("snapshot.json")).ok();
        let manifest = manifest.and_then(|text| serde_json::from_slice::<Manifest>(&text).ok());
        let Some(manifest) = manifest else {
            return Offer::Fork(None);
        };
        let reviewed = match manifest.build {
            Build::Release { version } => Origin::Release(version),
            Build::Repository { url, .. } => Origin::of(&url),
            Build::Folder => return Offer::Folder,
        };
        match reviewed.is_official() {
            true => Offer::Official {
                lost: reviewed.has_lost_its_programs(),
            },
            false => Offer::Fork(Programs::of(&reviewed, snapshot)),
        }
    }

    pub fn programs(&self) -> Option<&Programs> {
        match self {
            Offer::Fork(programs) => programs.as_ref(),
            _ => None,
        }
    }

    /// Whether Doma may be compiled for this system. That takes hours, so a source that names finished programs isn't
    /// compiled because they are gone. A fork that offers none never said so.
    pub fn may_compile(&self, listed: Option<&Listed>) -> bool {
        match self {
            Offer::Folder => true,
            Offer::Official { lost } => !lost && listed.is_none(),
            Offer::Fork(_) => !listed.is_some_and(Listed::names_all),
        }
    }
}

/// The finished programs of one repository on GitHub.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Programs {
    owner: String,
    name: String,
}

impl Programs {
    /// Those of the repository that the owner has read in the review.
    ///
    /// The lock file that Nix gets can't say it, because the source of a fork comes from the snapshot. That of the
    /// profile can, and it only counts if it names the same one.
    fn of(reviewed: &Origin, snapshot: &Path) -> Option<Programs> {
        let (owner, name) = reviewed.on_github()?;
        let lock = std::fs::read(snapshot.join("flake.lock")).ok()?;
        let lock: Value = serde_json::from_slice(&lock).ok()?;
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

    /// As an option of Nix that is a list. Each is written exactly as in the settings of these versions, so that Nix asks
    /// nobody twice. The priority makes them the last place to look, after cache.nixos.org with its 40. So they can't bring
    /// another program under the name of one that it has.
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

    fn offer(build: Value, locked: Value) -> Offer {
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
        Offer::of(folder.path())
    }

    fn of(build: Value, locked: Value) -> Option<String> {
        offer(build, locked).programs().map(Programs::addresses)
    }

    fn repository(url: &str) -> Value {
        json!({"from": "repository", "url": url, "commit": "1".repeat(40)})
    }

    fn github(owner: &str, repo: &str) -> Value {
        json!({"type": "github", "owner": owner, "repo": repo, "rev": "1".repeat(40)})
    }

    #[test]
    fn only_a_fork_can_have_a_cache_of_its_own() {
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
        // Nix would ask for what isn't there, and find a stranger's programs if somebody else had the name one day.
        for official in [
            json!({"from": "release", "version": "0.2.6"}),
            repository("https://github.com/Darkcodi/doma-os"),
        ] {
            assert_eq!(of(official, github("darkcodi", "doma-os")), None);
        }
    }

    #[test]
    fn an_older_source_is_only_compiled_where_nobody_promised_programs() {
        let listed = |programs: Value| -> Listed {
            let needs = json!([{"plan": "/nix/store/x.drv", "path": "/nix/store/x"}]);
            serde_json::from_value(json!({"needs": needs, "programs": programs})).unwrap()
        };
        let named = listed(json!({"/nix/store/x": {"narHash": "sha256-x"}}));
        let changed = listed(json!({}));
        let release = |version: &str| json!({"from": "release", "version": version});
        let official = "https://github.com/darkcodi/doma-os";
        for (build, lists) in [
            (json!({"from": "folder"}), [true, true, true]),
            (
                repository("https://github.com/mira/doma"),
                [false, true, true],
            ),
            (repository(official), [false, false, true]),
            // The first one has no list at all.
            (release("0.1.0"), [false, false, false]),
        ] {
            let offer = offer(build.clone(), json!(null));
            let may = [Some(&named), Some(&changed), None].map(|list| offer.may_compile(list));
            assert_eq!(may, lists, "{build}");
        }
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
