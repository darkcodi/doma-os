//! What a lock file says.

use serde::Deserialize;
use std::collections::{BTreeSet, HashMap};
use std::fmt;

/// The longest name on npm has 214 letters, and no other list allows more.
const LONGEST: usize = 214;

/// Where the packages of a lock file are published.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Ecosystem {
    CratesIo,
    Npm,
    PyPi,
}

impl Ecosystem {
    /// As lists of known holes [write it](https://ossf.github.io/osv-schema/#affectedpackage-field).
    pub fn name(self) -> &'static str {
        match self {
            Ecosystem::CratesIo => "crates.io",
            Ecosystem::Npm => "npm",
            Ecosystem::PyPi => "PyPI",
        }
    }
}

/// A kind of lock file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    /// `Cargo.lock`
    Cargo,
    /// `package-lock.json`, and `npm-shrinkwrap.json`, which is the same.
    Npm,
    /// `pnpm-lock.yaml`
    Pnpm,
    /// `uv.lock`
    Uv,
    /// `requirements.txt` and the like. Only lines with one fixed version count.
    Requirements,
}

/// Where a package comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Source {
    /// The public list of its ecosystem, such as crates.io.
    Public,
    /// The project itself, a Git repository, or a list of somebody's own. A package with the same name can be something else there.
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Package {
    pub ecosystem: Ecosystem,
    /// Those of Python are written as `typing-extensions`, whatever the file says.
    pub name: String,
    pub version: String,
    pub source: Source,
}

/// Why a lock file can't be read, as the end of a sentence: `it is too large`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unreadable(pub(crate) String);

impl fmt::Display for Unreadable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Unreadable {}

impl Kind {
    /// The kind of a file with this name.
    pub fn of(name: &str) -> Option<Kind> {
        match name {
            "Cargo.lock" => Some(Kind::Cargo),
            "package-lock.json" | "npm-shrinkwrap.json" => Some(Kind::Npm),
            "pnpm-lock.yaml" => Some(Kind::Pnpm),
            "uv.lock" => Some(Kind::Uv),
            _ => (name.starts_with("requirements") && name.ends_with(".txt"))
                .then_some(Kind::Requirements),
        }
    }

    pub fn ecosystem(self) -> Ecosystem {
        match self {
            Kind::Cargo => Ecosystem::CratesIo,
            Kind::Npm | Kind::Pnpm => Ecosystem::Npm,
            Kind::Uv | Kind::Requirements => Ecosystem::PyPi,
        }
    }

    /// No lock file that people work with is larger. That of a project with 5000 packages from npm has 3 MB.
    pub const MOST: usize = 24 * 1024 * 1024;

    /// The packages in it, each version once, in order.
    pub fn read(self, content: &[u8]) -> Result<Vec<Package>, Unreadable> {
        if content.len() > Self::MOST {
            return Err(Unreadable("it is too large".into()));
        }
        let text = std::str::from_utf8(content).map_err(|_| Unreadable("it isn't text".into()))?;
        let mut all = All {
            ecosystem: self.ecosystem(),
            packages: BTreeSet::new(),
        };
        match self {
            Kind::Cargo => cargo(text, &mut all)?,
            Kind::Npm => npm(text, &mut all)?,
            Kind::Pnpm => pnpm(text, &mut all),
            Kind::Uv => uv(text, &mut all)?,
            Kind::Requirements => requirements(text, &mut all),
        }
        Ok(all.packages.into_iter().collect())
    }
}

struct All {
    ecosystem: Ecosystem,
    packages: BTreeSet<Package>,
}

impl All {
    fn add(&mut self, name: &str, version: &str, source: Source) {
        let is_plain = |text: &str| {
            (1..=LONGEST).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_graphic())
        };
        if !is_plain(name) || !is_plain(version) {
            return;
        }
        let name = match self.ecosystem {
            Ecosystem::PyPi => normal(name),
            _ => name.to_owned(),
        };
        self.packages.insert(Package {
            ecosystem: self.ecosystem,
            name,
            version: version.to_owned(),
            source,
        });
    }
}

/// [One way to write a name](https://packaging.python.org/en/latest/specifications/name-normalization/) of a Python package.
fn normal(name: &str) -> String {
    let words = name.split(['-', '_', '.']).filter(|word| !word.is_empty());
    words.collect::<Vec<_>>().join("-").to_ascii_lowercase()
}

fn wrong(error: impl fmt::Display) -> Unreadable {
    // The first line has the reason and the place. What follows quotes the file.
    let text = error.to_string();
    let first = text.lines().next().unwrap_or_default();
    let plain: String = first
        .chars()
        .filter(|c| !c.is_control())
        .take(120)
        .collect();
    Unreadable(format!("something is wrong in it: {plain}"))
}

#[derive(Deserialize)]
struct CargoLock {
    #[serde(default)]
    package: Vec<Crate>,
}

#[derive(Deserialize)]
struct Crate {
    name: String,
    version: String,
    source: Option<String>,
}

fn cargo(text: &str, all: &mut All) -> Result<(), Unreadable> {
    let lock: CargoLock = toml::from_str(text).map_err(wrong)?;
    for one in lock.package {
        let is_public = matches!(
            one.source.as_deref(),
            Some(
                "registry+https://github.com/rust-lang/crates.io-index"
                    | "sparse+https://index.crates.io/"
            )
        );
        all.add(&one.name, &one.version, public(is_public));
    }
    Ok(())
}

fn public(yes: bool) -> Source {
    if yes { Source::Public } else { Source::Other }
}

#[derive(Deserialize)]
struct NpmLock {
    /// Since npm 7: every folder with a package.
    #[serde(default)]
    packages: HashMap<String, Installed>,
    /// Before that: packages with their own packages in them. Newer files have both.
    #[serde(default)]
    dependencies: HashMap<String, Nested>,
}

#[derive(Deserialize)]
struct Installed {
    /// Only if it isn't that of the folder.
    name: Option<String>,
    version: Option<String>,
    resolved: Option<String>,
    #[serde(default)]
    link: bool,
}

#[derive(Deserialize)]
struct Nested {
    #[serde(default)]
    version: String,
    resolved: Option<String>,
    #[serde(default)]
    dependencies: HashMap<String, Nested>,
}

/// npm leaves the address out if somebody wants it so.
fn is_npm(resolved: Option<&str>) -> bool {
    resolved.is_none_or(|address| {
        address.starts_with("https://registry.npmjs.org/")
            || address.starts_with("https://registry.yarnpkg.com/")
    })
}

fn npm(text: &str, all: &mut All) -> Result<(), Unreadable> {
    let lock: NpmLock = serde_json::from_str(text).map_err(wrong)?;
    for (folder, one) in &lock.packages {
        // The project itself and its own parts are at other places.
        let Some((_, name)) = folder.rsplit_once("node_modules/") else {
            continue;
        };
        if let Some(version) = one.version.as_deref().filter(|_| !one.link) {
            let name = one.name.as_deref().unwrap_or(name);
            all.add(name, version, public(is_npm(one.resolved.as_deref())));
        }
    }
    if lock.packages.is_empty() {
        let mut left: Vec<_> = lock.dependencies.iter().collect();
        while let Some((name, one)) = left.pop() {
            left.extend(&one.dependencies);
            // `npm:string-width@4.2.3` is a package under another name.
            let alias = one.version.strip_prefix("npm:");
            let (name, version) = alias
                .and_then(|alias| alias.rsplit_once('@'))
                .unwrap_or((name, &one.version));
            // Otherwise it is an address or a file.
            if version.starts_with(|c: char| c.is_ascii_digit()) {
                all.add(name, version, public(is_npm(one.resolved.as_deref())));
            }
        }
    }
    Ok(())
}

/// Only the names of the section `packages`, which are lines of their own. That needs no reader for all of YAML.
fn pnpm(text: &str, all: &mut All) {
    let mut inside = false;
    for line in text.lines() {
        if line.starts_with(|c: char| !c.is_whitespace() && c != '#') {
            inside = line.trim_end() == "packages:";
            continue;
        }
        let key = line
            .strip_prefix("  ")
            .filter(|rest| inside && !rest.starts_with(' '))
            // An empty one ends in `: {}`.
            .and_then(|rest| {
                rest.trim_end()
                    .trim_end_matches("{}")
                    .trim_end()
                    .strip_suffix(':')
            });
        let Some(key) = key else { continue };
        let key = key.trim_matches(['\'', '"']).trim_start_matches('/');
        // Which other packages it was put together with: `(react@18.2.0)`, and `_react@18.2.0` in older files.
        let key = key.split('(').next().unwrap_or(key);
        // `left-pad@1.3.0`, and `left-pad/1.3.0` in older files.
        let is_name = |name: &str| match name.strip_prefix('@') {
            Some(scoped) => scoped.matches('/').count() == 1,
            None => !name.contains('/'),
        };
        let (name, version) = key
            .rsplit_once('@')
            .filter(|(name, _)| !name.is_empty() && is_name(name))
            .or_else(|| key.rsplit_once('/'))
            .unwrap_or_default();
        let version = version.split('_').next().unwrap_or(version);
        if version.starts_with(|c: char| c.is_ascii_digit()) {
            all.add(name, version, Source::Public);
        }
    }
}

#[derive(Deserialize)]
struct UvLock {
    #[serde(default)]
    package: Vec<Python>,
}

#[derive(Deserialize)]
struct Python {
    name: String,
    /// Missing if the project works it out while it is built.
    version: Option<String>,
    #[serde(default)]
    source: HashMap<String, toml::Value>,
}

fn uv(text: &str, all: &mut All) -> Result<(), Unreadable> {
    let lock: UvLock = toml::from_str(text).map_err(wrong)?;
    for one in lock.package {
        let list = one.source.get("registry").and_then(|list| list.as_str());
        let is_public = list == Some("https://pypi.org/simple");
        if let Some(version) = &one.version {
            all.add(&one.name, version, public(is_public));
        }
    }
    Ok(())
}

/// `requests[socks]==2.32.0 ; python_version > "3.8" \`
fn requirements(text: &str, all: &mut All) {
    for line in text.lines() {
        let line = line.split(['#', ';', '\\']).next().unwrap_or_default();
        // After a space there are options such as `--hash`.
        let Some((name, version)) = line.split_once("==") else {
            continue;
        };
        let name = name.split('[').next().unwrap_or(name).trim();
        let version = version.trim_start_matches('=').split_whitespace().next();
        let version = version.unwrap_or_default();
        let is_name = name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b));
        if is_name && !version.contains(['*', ',']) {
            all.add(name, version, Source::Public);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(kind: Kind, text: &str) -> Vec<String> {
        let packages = kind.read(text.as_bytes()).unwrap();
        let line = |one: &Package| {
            let other = if one.source == Source::Other {
                " other"
            } else {
                ""
            };
            format!("{} {}{other}", one.name, one.version)
        };
        packages.iter().map(line).collect()
    }

    const CARGO: &str = r#"
version = 4

[[package]]
name = "shop"
version = "0.1.0"
dependencies = ["arrayref", "tools"]

[[package]]
name = "arrayref"
version = "0.3.10"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "76a2e8124351fda1ef8aaaa3bbd7ebbcb486bbcd4225aca0aa0d84bb2db8fecb"

[[package]]
name = "tools"
version = "1.0.0"
source = "git+https://example.org/tools#0123456789"
"#;

    const NPM: &str = r#"{
  "name": "shop", "lockfileVersion": 3, "packages": {
    "": { "name": "shop", "version": "1.0.0" },
    "packages/part": { "version": "2.0.0" },
    "node_modules/part": { "resolved": "packages/part", "link": true },
    "node_modules/left-pad": { "version": "1.3.0", "resolved": "https://registry.npmjs.org/left-pad/-/left-pad-1.3.0.tgz" },
    "node_modules/@babel/core": { "version": "7.0.0" },
    "node_modules/@babel/core/node_modules/ms": { "version": "2.0.0" },
    "node_modules/wide": { "name": "string-width", "version": "4.2.3" },
    "node_modules/mine": { "version": "1.0.0", "resolved": "git+ssh://git@example.org/mine.git#abc" }
  } }"#;

    const OLD_NPM: &str = r#"{ "lockfileVersion": 1, "dependencies": {
    "debug": { "version": "2.6.9", "dependencies": { "ms": { "version": "2.0.0" } } },
    "wide": { "version": "npm:string-width@4.2.3" },
    "mine": { "version": "git+ssh://git@example.org/mine.git#abc" }
  } }"#;

    const PNPM: &str = "lockfileVersion: '9.0'

importers:

  .:
    dependencies:

packages:

  '@babel/core@7.0.0':
    resolution: {integrity: sha512-x==}
    engines: {node: '>=6.9.0'}

  left-pad@1.3.0:
    resolution: {integrity: sha512-x==}

  /react-dom@18.2.0(react@18.2.0): {}

  /@types/node/12.0.0:
    dev: true

  /older/1.2.3_react@18.2.0:
    dev: true

  mine@https://example.org/mine.tgz:
    resolution: {tarball: https://example.org/mine.tgz}

snapshots:

  hidden@1.0.0: {}
";

    const UV: &str = r#"
version = 1

[[package]]
name = "shop"
version = "0.1.0"
source = { editable = "." }

[[package]]
name = "Typing_Extensions"
version = "4.12.2"
source = { registry = "https://pypi.org/simple" }
sdist = { url = "https://files.pythonhosted.org/x.tar.gz", hash = "sha256:00", size = 1 }
"#;

    #[test]
    fn each_kind_names_its_packages() {
        assert_eq!(
            named(Kind::Cargo, CARGO),
            ["arrayref 0.3.10", "shop 0.1.0 other", "tools 1.0.0 other"]
        );
        assert_eq!(
            named(Kind::Npm, NPM),
            [
                "@babel/core 7.0.0",
                "left-pad 1.3.0",
                "mine 1.0.0 other",
                "ms 2.0.0",
                "string-width 4.2.3"
            ]
        );
        assert_eq!(
            named(Kind::Npm, OLD_NPM),
            ["debug 2.6.9", "ms 2.0.0", "string-width 4.2.3"]
        );
        assert_eq!(
            named(Kind::Pnpm, PNPM),
            [
                "@babel/core 7.0.0",
                "@types/node 12.0.0",
                "left-pad 1.3.0",
                "older 1.2.3",
                "react-dom 18.2.0"
            ]
        );
        assert_eq!(
            named(Kind::Uv, UV),
            ["shop 0.1.0 other", "typing-extensions 4.12.2"]
        );
        let lines = "# all\nrequests[socks]==2.32.0 ; python_version > \"3.8\" \\\n    --hash=sha256:aa==\nflask>=2\n\
                     Django==4.2.*\nzope.interface === 6.0  # why\n-r other.txt\n";
        assert_eq!(
            named(Kind::Requirements, lines),
            ["requests 2.32.0", "zope-interface 6.0"]
        );
    }

    #[test]
    fn names_of_files_say_what_they_are() {
        assert_eq!(Kind::of("Cargo.lock"), Some(Kind::Cargo));
        assert_eq!(Kind::of("requirements-dev.txt"), Some(Kind::Requirements));
        assert_eq!(Kind::of("npm-shrinkwrap.json"), Some(Kind::Npm));
        assert_eq!(Kind::of("cargo.lock"), None);
        assert_eq!(Kind::of("requirements.txt.bak"), None);
    }

    #[test]
    fn nothing_odd_gets_out_of_a_lock_file() {
        let odd = |name: &str, version: &str| {
            let quoted = |text: &str| serde_json::to_string(text).unwrap();
            let text = format!(
                "[[package]]\nname = {}\nversion = {}",
                quoted(name),
                quoted(version)
            );
            Kind::Cargo.read(text.as_bytes()).unwrap()
        };
        assert_eq!(odd("good", "1.0.0").len(), 1);
        for (name, version) in [
            ("a\nClick here", "1.0.0"),
            ("\u{202e}live", "1.0.0"),
            ("a b", "1.0.0"),
            ("", "1.0.0"),
            ("good", ""),
            ("good", "1.0.0\u{1b}[2J"),
            (&*"x".repeat(5000), "1.0.0"),
        ] {
            assert_eq!(odd(name, version), [], "{name:?} {version:?}");
        }
    }

    #[test]
    fn a_broken_or_hostile_file_is_refused_and_nothing_more() {
        let large = vec![b' '; Kind::MOST + 1];
        assert!(Kind::Cargo.read(&large).is_err());
        assert!(Kind::Npm.read(&[0xff, 0xfe]).is_err());
        // As deep as it gets, in each language.
        let deep = format!("package = {}{}", "[".repeat(200_000), "]".repeat(200_000));
        assert!(Kind::Cargo.read(deep.as_bytes()).is_err());
        assert!(Kind::Uv.read(deep.as_bytes()).is_err());
        let one = r#"{"dependencies":{"a":{"version":"1.0.0","#;
        let deep = one.repeat(100_000);
        assert!(Kind::Npm.read(deep.as_bytes()).is_err());

        // Cut off or changed anywhere, nothing breaks.
        for (kind, text) in [
            (Kind::Cargo, CARGO),
            (Kind::Npm, NPM),
            (Kind::Npm, OLD_NPM),
            (Kind::Pnpm, PNPM),
            (Kind::Uv, UV),
            (Kind::Requirements, "a==1 ; b\n[==[\n=="),
        ] {
            for at in 0..text.len() {
                let _ = kind.read(&text.as_bytes()[..at]);
                for byte in *b"\0'\"@/_({:\n=\xc3" {
                    let mut changed = text.as_bytes().to_vec();
                    changed[at] = byte;
                    let _ = kind.read(&changed);
                }
            }
        }
    }
}
