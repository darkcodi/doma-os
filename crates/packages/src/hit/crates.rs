//! What Cargo has fetched: files in its cache, their sources beside it, and its own notes about when it used them last.

use super::asked::Asked;
use super::sqlite::{self, Value};
use super::{Part, Trace, What, changed, small};
use crate::Ecosystem;
use jiff::Timestamp;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Cargo's database has 200 KB on a computer with 700 crates.
const DATABASE: u64 = 256 * 1024 * 1024;

/// Looks into one Cargo home, such as `~/.cargo`.
pub(crate) fn look(asked: &[Asked], home: &Path) -> Part {
    let mut part = Part::default();
    // Both the packed crate and its sources. They come together, and either can be gone.
    type Files = Vec<(PathBuf, Option<Timestamp>)>;
    let mut found: BTreeMap<(usize, String), Files> = BTreeMap::new();
    let mut crates = BTreeSet::new();
    for folder in ["registry/cache", "registry/src"] {
        for list in entries(&home.join(folder)) {
            for one in entries(&list) {
                let Some(name) = one.file_name().and_then(|name| name.to_str()) else {
                    continue;
                };
                let name = name.strip_suffix(".crate").unwrap_or(name);
                for (index, asked) in cargo(asked) {
                    if let Some(version) = asked.version_in(name) {
                        // Cargo writes this file once everything is unpacked. The sources have the times of whoever packed them.
                        let done = one.join(".cargo-ok");
                        let time = changed(&done).or_else(|| changed(&one));
                        let key = (index, version.to_owned());
                        found.entry(key).or_default().push((one.clone(), time));
                    }
                }
                crates.insert(name.to_owned());
            }
        }
    }
    let database = small(&home.join(".global-cache"), DATABASE);
    // Its rows can outlive the files.
    let used = database.map(|file| used(asked, &file)).unwrap_or_default();
    for key in used.keys() {
        found.entry(key.clone()).or_default();
    }
    for (key, files) in found {
        let last = used.get(&key).copied();
        let place = files.first().map(|(place, _)| place.clone());
        part.traces.push(Trace {
            asked: key.0,
            version: key.1,
            what: What::Downloaded,
            is_there: !files.is_empty(),
            place: place.unwrap_or_else(|| home.join(".global-cache")),
            from: files.iter().filter_map(|(_, time)| *time).min().or(last),
            to: last,
            ..Trace::default()
        });
    }
    part.looked.crates = crates.len();
    part.add(installed(asked, home));
    part
}

fn cargo(asked: &[Asked]) -> impl Iterator<Item = (usize, &Asked)> {
    let all = asked.iter().enumerate();
    all.filter(|(_, asked)| asked.ecosystem == Ecosystem::CratesIo)
}

pub(crate) fn entries(folder: &Path) -> Vec<PathBuf> {
    let read = std::fs::read_dir(folder).into_iter().flatten();
    read.flatten().map(|entry| entry.path()).collect()
}

/// When Cargo used a crate last, by its own notes. It writes them once for each command, not for each crate that it compiles.
fn used(asked: &[Asked], database: &[u8]) -> BTreeMap<(usize, String), Timestamp> {
    let mut last = BTreeMap::new();
    for table in ["registry_crate", "registry_src"] {
        // The list it is from, its name, its size, and the time.
        for row in sqlite::rows(database, table).unwrap_or_default() {
            let name = row.get(1).and_then(Value::text).unwrap_or_default();
            let name = name.strip_suffix(".crate").unwrap_or(name);
            let time = row.get(3).and_then(Value::number);
            let time = time.and_then(|time| Timestamp::from_second(time).ok());
            let Some(time) = time else { continue };
            for (index, asked) in cargo(asked) {
                if let Some(version) = asked.version_in(name) {
                    let known = last.entry((index, version.to_owned())).or_insert(time);
                    *known = time.max(*known);
                }
            }
        }
    }
    last
}

/// Folders that Cargo has built into, and the projects it did that for. They can be anywhere, also in `/tmp`.
pub(crate) fn places(home: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let Some(file) = small(&home.join(".global-cache"), DATABASE) else {
        return Default::default();
    };
    let column = |table: &str| -> Vec<PathBuf> {
        let rows = sqlite::rows(&file, table).unwrap_or_default();
        let path = |row: &Vec<Value>| {
            use std::os::unix::ffi::OsStrExt;
            let bytes = row.get(1)?.bytes()?;
            Some(PathBuf::from(std::ffi::OsStr::from_bytes(bytes)))
                .filter(|path| path.is_absolute())
        };
        rows.iter().filter_map(path).collect()
    };
    let projects = column("workspace");
    let projects = projects
        .iter()
        .filter_map(|file| Some(file.parent()?.to_owned()));
    (column("build_cache_dir"), projects.collect())
}

#[derive(Deserialize)]
struct Installs {
    #[serde(default)]
    installs: BTreeMap<String, Install>,
}

#[derive(Deserialize)]
struct Install {
    #[serde(default)]
    bins: Vec<String>,
}

/// Programs from `cargo install`. The file names only the programs themselves. [`super::programs`] looks inside them.
fn installed(asked: &[Asked], home: &Path) -> Part {
    let mut part = Part::default();
    let file = home.join(".crates2.json");
    let Some(content) = small(&file, DATABASE) else {
        return part;
    };
    let Ok(all) = serde_json::from_slice::<Installs>(&content) else {
        part.gaps
            .push(format!("{} can't be read.", super::words::place(&file)));
        return part;
    };
    for (name, install) in all.installs {
        // `ripgrep 14.1.0 (registry+https://…)`
        let mut words = name.split(' ');
        let (Some(name), Some(version)) = (words.next(), words.next()) else {
            continue;
        };
        for (index, asked) in cargo(asked) {
            if asked.is(name, version) {
                let bin = home
                    .join("bin")
                    .join(install.bins.first().map_or(name, String::as_str));
                part.traces.push(Trace {
                    asked: index,
                    version: version.to_owned(),
                    what: What::Program,
                    project: Some(name.to_owned()),
                    is_there: bin.exists(),
                    from: changed(&bin),
                    place: bin,
                    is_used: true,
                    ..Trace::default()
                });
            }
        }
    }
    part
}

#[cfg(test)]
mod tests {
    use super::super::sqlite::tests::database;
    use super::*;
    use std::fs;

    fn asked(words: &[&str]) -> Vec<Asked> {
        words.iter().map(|word| word.parse().unwrap()).collect()
    }

    #[test]
    fn a_crate_is_in_the_cache_or_only_in_cargos_notes() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let list = "index.crates.io-1949cf8c6b5b557f";
        fs::create_dir_all(home.join("registry/cache").join(list)).unwrap();
        fs::create_dir_all(home.join("registry/src").join(list).join("arrayref-0.3.9")).unwrap();
        for name in [
            "arrayref-0.3.9.crate",
            "arrayref-0.3.10.crate",
            "arrayref-derive-0.3.10.crate",
        ] {
            fs::write(home.join("registry/cache").join(list).join(name), "").unwrap();
        }
        let rows = [
            (1, "arrayref-0.3.10.crate", 5, 1_787_250_000),
            (1, "gone-1.0.0.crate", 5, 1_700_000_000),
        ];
        fs::write(
            home.join(".global-cache"),
            database("registry_crate", &rows),
        )
        .unwrap();

        let part = look(
            &asked(&["arrayref@0.3.10", "gone", "arrayref@9.9.9", "npm:arrayref"]),
            home,
        );
        assert_eq!(part.looked.crates, 3);
        assert_eq!(part.traces.len(), 2);
        let (one, gone) = (&part.traces[0], &part.traces[1]);
        assert_eq!(
            (one.asked, one.what, one.is_there),
            (0, What::Downloaded, true)
        );
        assert!(one.place.ends_with("arrayref-0.3.10.crate"));
        assert_eq!(one.to.unwrap().as_second(), 1_787_250_000);
        assert_eq!(
            (gone.asked, &*gone.version, gone.is_there),
            (1, "1.0.0", false)
        );
        assert_eq!(gone.from.unwrap().as_second(), 1_700_000_000);
    }

    #[test]
    fn an_installed_program_is_found_by_its_name() {
        let home = tempfile::tempdir().unwrap();
        let list = r#"{"installs":{"rip 1.2.3 (registry+https://github.com/rust-lang/crates.io-index)":{"bins":["rp"]}}}"#;
        fs::write(home.path().join(".crates2.json"), list).unwrap();
        let part = look(&asked(&["rip@1.2.3"]), home.path());
        assert_eq!(part.traces[0].place, home.path().join("bin/rp"));
        fs::write(home.path().join(".crates2.json"), "{").unwrap();
        assert_eq!(look(&asked(&["rip@1.2.3"]), home.path()).gaps.len(), 1);
    }
}
