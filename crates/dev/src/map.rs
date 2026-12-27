//! `tests/map.toml`: what Cargo can't see. Assets, messages between programs, schemas and Nix modules.
//!
//! ```toml
//! schema = 1
//!
//! [cases]
//! folder = "tests/cases"
//! fixtures = "tests/fixtures"
//! # `{case}` is replaced. Ends with 0 if the case passed, and prints its result as JSON.
//! command = ["cargo", "run", "--quiet", "--package", "doma-cli", "--", "test", "--source", ".", "--screen", "--case", "{case}"]
//! # The same with the programs that the command above has built last, for `doma dev watch` after a change of what a
//! # running program can load again. Compiles nothing. Without it, the first one runs.
//! reload = ["sh", "tests/reload.sh", "{case}"]
//!
//! # Which programs the cases of a folder use. They run again when one of these packages is affected.
//! # `*` is for what every case uses. A folder without a line of its own runs after every change of code.
//! [uses]
//! "*" = ["doma-compositor", "doma-profile-service"]
//! explorer = ["doma-explorer"]
//!
//! [[map]]
//! files = ["crates/toolkit/look/**"]
//! why = "colors, fonts and spacing"
//! compiled = false            # no Rust code contains them, although they are in a crate
//! reload = true               # a running program can load them again
//! cases = ["explorer"]
//!
//! [[map]]
//! files = ["crates/bus/**"]
//! why = "messages between programs"
//! packages = ["doma-profile-service"]            # as if these had changed, too
//! tests = { doma-cli = "test(/^contract/)" }     # some tests of a package, as a nextest filter
//!
//! [[map]]
//! files = ["docs/**", "*.md"]
//! why = "text for people"     # nothing to run
//! ```
//!
//! A changed file that neither Cargo nor this map knows makes everything run.

use crate::error::{Error, Result};
use globset::{GlobBuilder, GlobMatcher};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

pub const MAP: &str = "tests/map.toml";
const SCHEMA: u32 = 1;
/// Stands for every case in `[uses]`.
pub(crate) const EVERY: &str = "*";

#[derive(Debug, Clone, Default)]
pub struct Map {
    pub(crate) cases: Cases,
    /// Case, or folder of cases, to the packages it uses.
    pub(crate) uses: BTreeMap<String, Vec<String>>,
    pub(crate) entries: Vec<Entry>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "kebab-case", default, deny_unknown_fields)]
pub(crate) struct Cases {
    pub(crate) folder: String,
    pub(crate) fixtures: String,
    pub(crate) command: Vec<String>,
    pub(crate) reload: Vec<String>,
}

impl Default for Cases {
    fn default() -> Self {
        Cases {
            folder: "tests/cases".into(),
            fixtures: "tests/fixtures".into(),
            command: Vec::new(),
            reload: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Entry {
    globs: Vec<GlobMatcher>,
    pub(crate) why: String,
    pub(crate) compiled: bool,
    pub(crate) reload: bool,
    pub(crate) packages: Vec<String>,
    pub(crate) tests: BTreeMap<String, String>,
    pub(crate) cases: Vec<String>,
}

impl Entry {
    pub(crate) fn covers(&self, path: &str) -> bool {
        self.globs.iter().any(|glob| glob.is_match(path))
    }

    /// `[tests/map.toml]` says that these files change nothing that runs.
    pub(crate) fn is_empty(&self) -> bool {
        self.packages.is_empty() && self.tests.is_empty() && self.cases.is_empty()
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct MapFile {
    schema: u32,
    #[serde(default)]
    cases: Cases,
    #[serde(default)]
    uses: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    map: Vec<EntryFile>,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct EntryFile {
    files: Vec<String>,
    why: String,
    #[serde(default = "yes")]
    compiled: bool,
    #[serde(default)]
    reload: bool,
    #[serde(default)]
    packages: Vec<String>,
    #[serde(default)]
    tests: BTreeMap<String, String>,
    #[serde(default)]
    cases: Vec<String>,
}

fn yes() -> bool {
    true
}

impl Map {
    pub fn read(text: &str) -> Result<Map> {
        let problem =
            |error: String| Error::refused(format!("{MAP} can't be used: {}", error.trim_end()));
        let file: MapFile = toml::from_str(text).map_err(|error| problem(error.to_string()))?;
        if file.schema != SCHEMA {
            return Err(problem(format!(
                "it has schema {}, and this version of Doma knows {SCHEMA}.",
                file.schema
            )));
        }
        let entries = file.map.into_iter().map(|entry| {
            let globs = entry.files.iter().map(|pattern| {
                let glob = GlobBuilder::new(pattern).literal_separator(true).build();
                glob.map(|glob| glob.compile_matcher())
                    .map_err(|error| problem(error.to_string()))
            });
            Ok(Entry {
                globs: globs.collect::<Result<_>>()?,
                why: entry.why,
                compiled: entry.compiled,
                reload: entry.reload,
                packages: entry.packages,
                tests: entry.tests,
                cases: entry.cases,
            })
        });
        Ok(Map {
            cases: file.cases,
            uses: file.uses,
            entries: entries.collect::<Result<_>>()?,
        })
    }

    /// `explorer.persistence` for `tests/cases/explorer/persistence.toml`.
    pub(crate) fn case_name(&self, path: &str) -> Option<String> {
        let name = path.strip_prefix(self.cases.folder.trim_end_matches('/'))?;
        Some(
            name.strip_prefix('/')?
                .strip_suffix(".toml")?
                .replace('/', "."),
        )
    }

    pub(crate) fn case_file(&self, name: &str) -> String {
        format!(
            "{}/{}.toml",
            self.cases.folder.trim_end_matches('/'),
            name.replace('.', "/")
        )
    }

    /// Packages that a case uses. `None` if the map doesn't say.
    pub(crate) fn used_by_case(&self, case: &str) -> Option<BTreeSet<&str>> {
        let own = self.uses.iter().filter(|(name, _)| case_in(case, name));
        let own: Vec<_> = own.map(|(_, packages)| packages).collect();
        if own.is_empty() {
            return None;
        }
        let packages = own.into_iter().chain(self.uses.get(EVERY)).flatten();
        Some(packages.map(String::as_str).collect())
    }
}

/// `explorer.persistence` is in `explorer`, and in itself.
pub(crate) fn case_in(case: &str, name: &str) -> bool {
    case.strip_prefix(name)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    /// A name that is there twice, or a folder that isn't there any more, would only be seen by `doma dev check`.
    #[test]
    fn the_map_of_this_repository_can_be_read() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let map = Map::read(&std::fs::read_to_string(root.join(MAP)).unwrap()).unwrap();
        for name in map.uses.keys().filter(|name| *name != EVERY) {
            let folder = name.split('.').next().unwrap();
            assert!(root.join(&map.cases.folder).join(folder).is_dir(), "{name}");
        }
    }

    #[test]
    fn stars_stop_at_folders_unless_there_are_two() {
        let map =
            Map::read("schema = 1\n[[map]]\nfiles = [\"docs/**\", \"*.md\"]\nwhy = \"text\"\n")
                .unwrap();
        let entry = &map.entries[0];
        assert!(entry.covers("docs/a/b.md") && entry.covers("README.md"));
        assert!(!entry.covers("crates/a/README.md"));
        assert!(entry.is_empty() && entry.compiled && !entry.reload);
    }

    #[test]
    fn a_typo_is_named() {
        for (text, says) in [
            (
                "schema = 1\n[[map]]\nfile = [\"x\"]\nwhy = \"\"",
                "unknown field `file`",
            ),
            ("schema = 2", "schema 2"),
            ("schema = 1\n[[map]]\nfiles = [\"[\"]\nwhy = \"\"", "["),
        ] {
            let error = Map::read(text).unwrap_err().to_string();
            assert!(
                error.starts_with("tests/map.toml can't be used: ") && error.contains(says),
                "{error}"
            );
        }
    }

    #[test]
    fn what_every_case_uses_is_said_once() {
        let map = Map::read("schema = 1\n[uses]\n\"*\" = [\"base\"]\nexplorer = [\"explorer\"]\n");
        let map = map.unwrap();
        let expected = BTreeSet::from(["base", "explorer"]);
        assert_eq!(map.used_by_case("explorer.open"), Some(expected));
        // Nobody has looked yet what this one uses besides.
        assert_eq!(map.used_by_case("history.open"), None);
    }

    #[test]
    fn cases_are_named_after_their_place() {
        let map = Map::default();
        assert_eq!(
            map.case_name("tests/cases/explorer/persistence.toml")
                .as_deref(),
            Some("explorer.persistence")
        );
        assert_eq!(map.case_name("tests/cases/explorer/picture.png"), None);
        assert_eq!(
            map.case_file("explorer.persistence"),
            "tests/cases/explorer/persistence.toml"
        );
        assert!(
            case_in("explorer.persistence", "explorer") && !case_in("filesystem.x", "explorer")
        );
    }
}
