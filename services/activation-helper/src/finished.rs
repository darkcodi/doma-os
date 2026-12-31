//! Whether downloaded programs of Doma are those that its source names (docs/ARCHITECTURE.md, "Finished programs").
//!
//! Nothing in a cache with finished programs is signed, so whoever can change its files could put another program under the
//! name of a real one. The source has the hash of each in `nix/programs.json`, and the owner has chosen the source by its
//! commit. What the file says comes out of the evaluation together with the plan. So it is the file of the very source that
//! the system is made from, and neither a cache nor a caller has a say in it.

use crate::error::{Error, Result};
use crate::places::Places;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// `doma.finished` in the system (`nix/modules/options.nix`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub(crate) struct Listed {
    /// Doma's own programs in this system.
    needs: Vec<Need>,
    /// What can be downloaded, by its path in the store.
    programs: BTreeMap<PathBuf, Program>,
    /// A patch is assembled locally, after checking the finished programs of its base.
    /// The previous format has no such field. Even an empty list still needs its base.
    archives: Option<Archives>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct Need {
    plan: PathBuf,
    path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Program {
    nar_hash: String,
}

/// A fixed-output download and the program made from it, both from the evaluated source.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Archive {
    path: PathBuf,
    program: PathBuf,
    file_size: u64,
}

/// Fixed-output downloads. A complete release has no NAR base. Folder
/// assembly uses the same local recipes and an empty list of downloads.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(transparent)]
pub(crate) struct Archives(Vec<Archive>);

impl Archives {
    pub fn check(&self, places: &Places) -> Result<()> {
        for archive in &self.0 {
            places.in_store(&archive.path)?;
            places.in_store(&archive.program)?;
            if !(1..=536_870_912).contains(&archive.file_size) {
                return Err(Error::build("The size of a program download is invalid."));
            }
        }
        Ok(())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Nix lists these as builds in a dry run. A previous download or its unpacked program suffices.
    pub fn bytes(&self) -> u64 {
        self.0
            .iter()
            .filter(|archive| !archive.path.exists() && !archive.program.exists())
            .map(|archive| archive.file_size)
            .sum()
    }
}

/// What Nix knows about a path that is in the store.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Known {
    nar_hash: String,
    /// It was built on this computer.
    #[serde(default)]
    ultimate: bool,
}

impl Listed {
    pub fn needs(&self) -> impl Iterator<Item = (&Path, &Path)> {
        self.needs
            .iter()
            .map(|need| (need.plan.as_path(), need.path.as_path()))
    }

    /// Every path in here becomes an argument for Nix.
    pub fn check(&self, places: &Places) -> Result<()> {
        let needs = self.needs.iter().flat_map(|need| [&need.plan, &need.path]);
        for path in needs.chain(self.programs.keys()) {
            places.in_store(path)?;
        }
        if let Some(archives) = &self.archives {
            if self.needs.is_empty() || !self.names_all() {
                return Err(Self::missing_base());
            }
            archives.check(places)?;
        }
        Ok(())
    }

    pub fn patched(&self) -> bool {
        self.archives.is_some()
    }

    pub fn missing_base() -> Error {
        Error::build("The finished programs for this update are missing.")
    }

    /// Nobody has them any more. One paragraph, because the windows show no other.
    pub fn gone() -> Error {
        Error::build(
            "The finished programs of this older Doma can't be downloaded any more, and compiling them here would take \
             hours. The running system is unchanged. Choose a newer version in Doma Update. One that this computer had \
             before may still be in History.",
        )
    }

    pub fn different_base() -> Error {
        Error::build("The programs on this computer don't match this update.")
    }

    pub fn archive_bytes(&self) -> u64 {
        self.archives.as_ref().map_or(0, Archives::bytes)
    }

    /// Whether the source says what each of the programs has to be. If not, it was changed after they were packed.
    pub fn names_all(&self) -> bool {
        self.needs
            .iter()
            .all(|need| self.programs.contains_key(&need.path))
    }

    /// What Nix has to get.
    pub fn targets(&self) -> impl Iterator<Item = OsString> {
        self.needs.iter().map(|need| {
            let mut target = OsString::from(&need.plan);
            target.push("^out");
            target
        })
    }

    pub fn paths(&self) -> impl Iterator<Item = &Path> {
        self.programs.keys().map(PathBuf::as_path)
    }

    /// A matching published hash still counts for a locally built patch base.
    pub fn matches(&self, path: &Path, nar_hash: &str) -> bool {
        self.programs
            .get(path)
            .is_none_or(|program| program.nar_hash == nar_hash)
    }

    /// Bad downloads to refuse and remove. A patch needs the exact base, even
    /// for locally built programs behind its links. Never delete a local build.
    pub fn wrong<'a>(&self, known: &'a BTreeMap<PathBuf, Option<Known>>) -> Result<Vec<&'a Path>> {
        if self.patched()
            && self
                .needs()
                .any(|(_, path)| !matches!(known.get(path), Some(Some(_))))
        {
            return Err(Self::missing_base());
        }
        let mut wrong = Vec::new();
        for (path, info) in known {
            let Some(info) = info else { continue };
            if info.ultimate {
                if self.patched() && !self.matches(path, &info.nar_hash) {
                    return Err(Self::different_base());
                }
            } else if self
                .programs
                .get(path)
                .is_none_or(|named| named.nar_hash != info.nar_hash)
            {
                wrong.push(path.as_path());
            }
        }
        Ok(wrong)
    }
}

/// A program was refused. `left` says why it is still in the store, if it is.
pub(crate) fn refusal(wrong: &[PathBuf], left: Option<&str>) -> Error {
    let name = |path: &PathBuf| {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        name.get(33..).unwrap_or_default().to_owned()
    };
    let names: Vec<String> = wrong.iter().map(name).collect();
    let mut text = format!(
        "This download isn't the program that Doma's source names: {}. Nothing of it was started, and the running system is \
         unchanged.",
        names.join(", ")
    );
    match left {
        None => text.push_str(" It was deleted, so the next try downloads it again."),
        Some(why) => {
            text.push_str(&format!(
                " It couldn't be deleted, so the next try would find it again.\n\n{why}"
            ));
        }
    }
    Error::build(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOMA: &str = "/nix/store/22frcg7gw20ixnxq1aa8mp41swhn8vyb-doma-1.0";
    const OTHER: &str = "/nix/store/32frcg7gw20ixnxq1aa8mp41swhn8vyb-other-1.0";

    fn listed(path: &str) -> Listed {
        let text = format!(
            r#"{{"needs": [{{"plan": "{DOMA}.drv", "path": "{DOMA}"}}],
                "programs": {{"{path}": {{"narHash": "sha256-right", "narSize": 1}}}}}}"#
        );
        serde_json::from_str(&text).unwrap()
    }

    fn wrong(path: &str, known: &str) -> usize {
        let known = format!(r#"{{"{path}": {known}}}"#);
        listed(DOMA)
            .wrong(&serde_json::from_str(&known).unwrap())
            .unwrap()
            .len()
    }

    #[test]
    fn only_a_download_has_to_be_what_the_source_says() {
        let right = r#"{"narHash": "sha256-right", "ultimate": false}"#;
        let swapped = r#"{"narHash": "sha256-swapped", "ultimate": false}"#;
        assert_eq!(wrong(DOMA, right), 0);
        assert_eq!(wrong(DOMA, swapped), 1);
        let built_here = r#"{"narHash": "sha256-another", "ultimate": true}"#;
        assert_eq!(wrong(DOMA, built_here), 0);
        assert_eq!(wrong(DOMA, "null"), 0, "it isn't in the store");
        // Something else came from the same place.
        assert_eq!(wrong(OTHER, right), 1);
    }

    #[test]
    fn a_source_can_name_older_programs() {
        assert!(listed(DOMA).names_all());
        assert!(!listed(OTHER).names_all());
    }

    #[test]
    fn a_source_names_nothing_but_paths_of_the_store() {
        let places = Places::default();
        assert!(listed(DOMA).check(&places).is_ok());
        for odd in ["--store", "/etc/passwd", "/nix/store/../../etc/passwd"] {
            assert!(listed(odd).check(&places).is_err(), "{odd}");
        }
    }
}
