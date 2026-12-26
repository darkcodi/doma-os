//! What Cargo knows: which package a file belongs to, and who uses it.

use crate::error::{Error, Result};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// The packages in this source and how they depend on each other, from `cargo metadata`.
#[derive(Debug, Clone, Default)]
pub struct Packages {
    packages: Vec<Package>,
    /// For every package, those that use it directly. Dependencies from elsewhere are in here, too.
    used_by: BTreeMap<String, BTreeSet<String>>,
    /// Name and version of every package, by ID.
    all: BTreeMap<String, (String, String)>,
}

/// One package of the workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    pub name: String,
    id: String,
    /// Relative to the source, empty for the root.
    pub folder: String,
    pub programs: Vec<String>,
    /// Has a library whose documentation can hold tests.
    pub documented: bool,
}

#[derive(Deserialize)]
struct Metadata {
    packages: Vec<MetaPackage>,
    workspace_members: Vec<String>,
    resolve: Option<Resolve>,
}

#[derive(Deserialize)]
struct MetaPackage {
    name: String,
    version: String,
    id: String,
    manifest_path: String,
    targets: Vec<Target>,
}

#[derive(Deserialize)]
struct Target {
    name: String,
    kind: Vec<String>,
    #[serde(default)]
    doctest: bool,
}

#[derive(Deserialize)]
struct Resolve {
    nodes: Vec<Node>,
}

#[derive(Deserialize)]
struct Node {
    id: String,
    dependencies: Vec<String>,
}

impl Packages {
    /// `root` is the folder of the source, as Cargo saw it.
    pub(crate) fn read(json: &[u8], root: &Path) -> Result<Packages> {
        let metadata: Metadata = serde_json::from_slice(json).map_err(|error| Error::Io {
            what: "Can't read what Cargo says about the packages".into(),
            error: error.into(),
        })?;
        let members: BTreeSet<_> = metadata.workspace_members.into_iter().collect();
        let mut packages = Vec::new();
        let mut all = BTreeMap::new();
        for package in metadata.packages {
            all.insert(package.id.clone(), (package.name.clone(), package.version));
            let folder = Path::new(&package.manifest_path)
                .parent()
                .and_then(|p| p.strip_prefix(root).ok());
            let Some(folder) = folder.filter(|_| members.contains(&package.id)) else {
                continue;
            };
            let programs = package
                .targets
                .iter()
                .filter(|t| t.kind.iter().any(|k| k == "bin"));
            packages.push(Package {
                name: package.name,
                id: package.id,
                folder: folder.to_string_lossy().into_owned(),
                programs: programs.map(|t| t.name.clone()).collect(),
                documented: package.targets.iter().any(|t| t.doctest),
            });
        }
        let mut used_by: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for node in metadata.resolve.into_iter().flat_map(|r| r.nodes) {
            for used in node.dependencies {
                used_by.entry(used).or_default().insert(node.id.clone());
            }
        }
        packages.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(Packages {
            packages,
            used_by,
            all,
        })
    }

    pub fn iter(&self) -> impl Iterator<Item = &Package> {
        self.packages.iter()
    }

    pub fn get(&self, name: &str) -> Option<&Package> {
        self.packages.iter().find(|p| p.name == name)
    }

    /// The package whose folder holds this file. The root package owns only what Cargo looks at by itself, because
    /// everything else in the repository is below its folder, too.
    pub fn owner(&self, path: &str) -> Option<&Package> {
        let inside = |package: &&Package| match package.folder.as_str() {
            "" => {
                matches!(path, "Cargo.toml" | "build.rs")
                    || ["src/", "tests/", "examples/", "benches/"]
                        .iter()
                        .any(|folder| path.starts_with(folder) && path.ends_with(".rs"))
            }
            folder => path
                .strip_prefix(folder)
                .is_some_and(|rest| rest.starts_with('/')),
        };
        self.packages
            .iter()
            .filter(inside)
            .max_by_key(|p| p.folder.len())
    }

    /// These packages and all that use them, directly or through others.
    pub fn affected<'a>(&self, changed: impl IntoIterator<Item = &'a str>) -> BTreeSet<String> {
        let changed: BTreeSet<&str> = changed.into_iter().collect();
        let start = self
            .packages
            .iter()
            .filter(|p| changed.contains(p.name.as_str()));
        self.reach(start.map(|p| p.id.as_str()).collect())
    }

    /// Those that use one of these packages from elsewhere, given by name and version.
    pub(crate) fn using(&self, changed: &BTreeSet<(String, String)>) -> BTreeSet<String> {
        let start = self.all.iter().filter(|(_, name)| changed.contains(name));
        self.reach(start.map(|(id, _)| id.as_str()).collect())
    }

    fn reach<'a>(&'a self, mut open: Vec<&'a str>) -> BTreeSet<String> {
        let mut seen: BTreeSet<&str> = open.iter().copied().collect();
        while let Some(id) = open.pop() {
            for user in self.used_by.get(id).into_iter().flatten() {
                if seen.insert(user) {
                    open.push(user);
                }
            }
        }
        let members = self
            .packages
            .iter()
            .filter(|p| seen.contains(p.id.as_str()));
        members.map(|p| p.name.clone()).collect()
    }
}

/// Dependencies that are new or different in a lock file, by name and version. `None` if one of the two can't be read.
pub(crate) fn changed_locks(old: &str, new: &str) -> Option<BTreeSet<(String, String)>> {
    #[derive(Deserialize)]
    struct LockFile {
        #[serde(default)]
        package: Vec<toml::Table>,
    }
    let old: LockFile = toml::from_str(old).ok()?;
    let new: LockFile = toml::from_str(new).ok()?;
    let changed = new
        .package
        .into_iter()
        .filter(|package| !old.package.contains(package));
    let name = |package: &toml::Table, key: &str| Some(package.get(key)?.as_str()?.to_string());
    changed
        .map(|package| Some((name(&package, "name")?, name(&package, "version")?)))
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// `a <- b <- c`, `d` on its own, and `serde`, which only `d` uses. The root is a package, too.
    pub(crate) fn sample() -> Packages {
        let package = |name: &str, folder: &str, kind: &str| {
            serde_json::json!({
                "name": name, "version": "0.1.0", "id": format!("path+{name}"),
                "manifest_path": format!("/doma/source{folder}/Cargo.toml"),
                "targets": [{"name": name, "kind": [kind], "doctest": kind == "lib"}],
            })
        };
        let node = |name: &str, uses: &[&str]| {
            let uses: Vec<_> = uses.iter().map(|u| format!("path+{u}")).collect();
            serde_json::json!({"id": format!("path+{name}"), "dependencies": uses})
        };
        let json = serde_json::json!({
            "packages": [
                package("a", "/crates/a", "lib"), package("b", "/crates/b", "lib"),
                package("c", "/apps/c", "bin"), package("d", "/crates/d", "lib"),
                package("root", "", "bin"), package("serde", "/../registry/serde", "lib"),
            ],
            "workspace_members": ["path+a", "path+b", "path+c", "path+d", "path+root"],
            "resolve": {"nodes": [
                node("a", &[]), node("b", &["a"]), node("c", &["b"]), node("d", &["serde"]), node("root", &[]),
                node("serde", &[]),
            ]},
        });
        Packages::read(json.to_string().as_bytes(), Path::new("/doma/source")).unwrap()
    }

    fn set(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn a_change_reaches_everyone_who_uses_it() {
        let packages = sample();
        assert_eq!(packages.affected(["a"]), set(&["a", "b", "c"]));
        assert_eq!(packages.affected(["c"]), set(&["c"]));
        let serde = [("serde".to_string(), "0.1.0".to_string())].into();
        assert_eq!(packages.using(&serde), set(&["d"]));
    }

    #[test]
    fn files_belong_to_the_closest_package() {
        let packages = sample();
        let owner = |path| packages.owner(path).map(|p| p.name.as_str());
        assert_eq!(owner("crates/a/src/lib.rs"), Some("a"));
        assert_eq!(owner("crates/ab/src/lib.rs"), None);
        assert_eq!(owner("src/main.rs"), Some("root"));
        assert_eq!(owner("tests/cases/explorer/persistence.toml"), None);
        assert_eq!(owner("assets/look.toml"), None);
        assert_eq!(packages.get("c").unwrap().programs, ["c"]);
    }

    #[test]
    fn a_lock_file_says_which_dependency_changed() {
        let old = "[[package]]\nname = \"x\"\nversion = \"1.0.0\"\nchecksum = \"1\"\n[[package]]\nname = \"y\"\nversion = \"2.0.0\"\n";
        let new = old.replace("1.0.0", "1.0.1");
        let changed = changed_locks(old, &new).unwrap();
        assert_eq!(changed, [("x".to_string(), "1.0.1".to_string())].into());
        assert!(changed_locks(old, old).unwrap().is_empty());
        assert!(changed_locks("", "not toml [").is_none());
    }
}
