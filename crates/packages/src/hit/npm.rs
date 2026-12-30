//! What npm and pnpm have fetched and put into projects, and what pip and uv have.

use super::asked::Asked;
use super::crates::entries;
use super::{Part, Trace, What, changed, small, start};
use crate::Ecosystem;
use jiff::Timestamp;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The list that npm writes for all of `node_modules`.
const LIST: u64 = 64 * 1024 * 1024;

fn of(asked: &[Asked], ecosystem: Ecosystem) -> impl Iterator<Item = (usize, &Asked)> {
    asked
        .iter()
        .enumerate()
        .filter(move |(_, asked)| asked.ecosystem == ecosystem)
}

/// The caches of npm, pnpm and uv in a home folder.
pub(crate) fn caches(asked: &[Asked], home: &Path) -> Part {
    let mut part = Part::default();
    if of(asked, Ecosystem::Npm).next().is_some() {
        npm(asked, &home.join(".npm/_cacache"), &mut part);
        for program in entries(&home.join(".npm/_npx")) {
            part.add(modules(asked, &program.join("node_modules"), None));
        }
        for store in [".local/share/pnpm/store", ".pnpm-store"] {
            pnpm(asked, &home.join(store), &mut part);
        }
    }
    for (index, asked) in of(asked, Ecosystem::PyPi) {
        for list in entries(&home.join(".cache/uv"))
            .iter()
            .filter(|path| super::clean_name(path).starts_with("wheels-"))
        {
            for name in entries(&list.join("pypi"))
                .iter()
                .filter(|path| asked.is_named(&super::clean_name(path)))
            {
                for file in entries(name) {
                    // `2.31.0-py3-none-any.msgpack`
                    let file_name = super::clean_name(&file);
                    let version = file_name.split('-').next().unwrap_or_default();
                    let version = version.trim_end_matches(".msgpack");
                    if asked.versions.have(version) {
                        part.traces.push(fetched(
                            index,
                            version,
                            file.clone(),
                            changed(&file),
                            true,
                        ));
                    }
                }
            }
        }
    }
    part
}

fn fetched(
    asked: usize,
    version: &str,
    place: PathBuf,
    from: Option<Timestamp>,
    is_there: bool,
) -> Trace {
    Trace {
        asked,
        version: version.into(),
        what: What::Downloaded,
        place,
        from,
        is_there,
        ..Trace::default()
    }
}

#[derive(Deserialize)]
struct Cached {
    key: String,
    /// In thousandths of a second.
    #[serde(default)]
    time: i64,
    /// Missing once the content was thrown away.
    integrity: Option<String>,
}

/// npm's cache has a file for each address, with a line for each time that it was fetched: a checksum, a tab, and JSON.
fn npm(asked: &[Asked], cache: &Path, part: &mut Part) {
    let mut found: BTreeMap<(usize, String), Trace> = BTreeMap::new();
    let files = entries(&cache.join("index-v5"));
    let files = files
        .iter()
        .flat_map(|a| entries(a))
        .flat_map(|b| entries(&b));
    for file in files {
        let Some(content) = small(&file, 1 << 24) else {
            continue;
        };
        part.looked.npm += 1;
        for line in String::from_utf8_lossy(&content).lines() {
            let Some(one) = line
                .split_once('\t')
                .and_then(|(_, one)| serde_json::from_str::<Cached>(one).ok())
            else {
                continue;
            };
            for (index, asked) in of(asked, Ecosystem::Npm) {
                let Some(version) = version_in(asked, &one.key) else {
                    continue;
                };
                let time = Timestamp::from_millisecond(one.time)
                    .ok()
                    .filter(|_| one.time > 0);
                let is_there = one.integrity.is_some();
                let key = (index, version.to_owned());
                let trace = found
                    .entry(key)
                    .or_insert_with(|| fetched(index, version, file.clone(), time, is_there));
                trace.from = trace.from.into_iter().chain(time).min();
                trace.is_there |= is_there;
            }
        }
    }
    part.traces.extend(found.into_values());
}

/// `make-fetch-happen:request-cache:https://registry.npmjs.org/@babel/core/-/core-7.0.0.tgz`
fn version_in<'a>(asked: &Asked, address: &'a str) -> Option<&'a str> {
    let (before, file) = address.rsplit_once("/-/")?;
    let short = asked.name.rsplit('/').next()?;
    let version = file
        .strip_suffix(".tgz")?
        .strip_prefix(short)?
        .strip_prefix('-')?;
    let is_it = before
        .strip_suffix(&*asked.name)
        .is_some_and(|rest| rest.ends_with('/'));
    // `core` alone is no part of `@babel/core`.
    let is_scoped = before
        .rsplit('/')
        .nth(1)
        .is_some_and(|word| word.starts_with('@'));
    (is_it && is_scoped == asked.name.starts_with('@') && asked.versions.have(version))
        .then_some(version)
}

#[derive(Deserialize)]
struct Stored {
    name: Option<String>,
    version: Option<String>,
}

/// pnpm's store has a file for each package, and since version 10 its name says which one.
fn pnpm(asked: &[Asked], store: &Path, part: &mut Part) {
    for version_of_store in entries(store) {
        if version_of_store.join("index.db").exists() {
            part.gaps.push(format!(
                "{} is of a kind that Doma can't read yet.",
                super::words::place(&version_of_store)
            ));
        }
        for folder in ["index", "files"] {
            for file in entries(&version_of_store.join(folder))
                .iter()
                .flat_map(|a| entries(a))
            {
                let name = super::clean_name(&file);
                let Some(name) = name.strip_suffix(".json") else {
                    continue;
                };
                part.looked.npm += 1;
                let mut package = None;
                if let Some((_, rest)) = name.split_once('-')
                    && let Some((name, version)) = rest.rsplit_once('@')
                {
                    // Slashes can't be in the name of a file.
                    package = Some((name.replace('+', "/"), version.to_owned()));
                } else if let Some(content) = small(&file, 1 << 26)
                    && let Ok(one) = serde_json::from_slice::<Stored>(&content)
                {
                    package = one.name.zip(one.version);
                }
                let Some((name, version)) = package else {
                    continue;
                };
                for (index, asked) in of(asked, Ecosystem::Npm) {
                    if asked.is(&name, &version) {
                        part.traces.push(fetched(
                            index,
                            &version,
                            file.clone(),
                            changed(&file),
                            true,
                        ));
                    }
                }
            }
        }
    }
}

#[derive(Deserialize)]
struct Installed {
    #[serde(default)]
    packages: BTreeMap<String, Package>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Package {
    name: Option<String>,
    version: Option<String>,
    /// It has a program that npm starts once it has fetched it.
    #[serde(default)]
    has_install_script: bool,
}

/// Packages that are in a project: `node_modules`, or a `site-packages` of Python.
pub(crate) fn modules(asked: &[Asked], folder: &Path, project: Option<String>) -> Part {
    let mut part = Part::default();
    let mut found: BTreeMap<(usize, String), (PathBuf, bool)> = BTreeMap::new();
    let list = folder.join(".package-lock.json");
    if let Some(content) = small(&list, LIST) {
        match serde_json::from_slice::<Installed>(&content) {
            Ok(all) => {
                for (path, one) in all.packages {
                    let name = path.rsplit("node_modules/").next().unwrap_or_default();
                    let name = one.name.as_deref().unwrap_or(name);
                    let Some(version) = one.version else { continue };
                    for (index, asked) in of(asked, Ecosystem::Npm) {
                        if asked.is(name, &version) {
                            let place = folder.parent().unwrap_or(folder).join(&path);
                            let key = (index, version.clone());
                            found.entry(key).or_insert((place, false)).1 |= one.has_install_script;
                        }
                    }
                }
            }
            Err(_) => part
                .gaps
                .push(format!("{} can't be read.", super::words::place(&list))),
        }
    }
    for (index, asked) in of(asked, Ecosystem::Npm) {
        // Whoever else put it there left no list.
        let alone = folder.join(&asked.name);
        if let Some(version) = version_of(&alone.join("package.json"), asked) {
            found.entry((index, version)).or_insert((alone, false));
        }
        // pnpm: `.pnpm/@babel+core@7.0.0(…)/node_modules/@babel/core`
        for place in entries(&folder.join(".pnpm")) {
            let name = super::clean_name(&place);
            let start = format!("{}@", asked.name.replace('/', "+"));
            let Some(rest) = name.strip_prefix(&start) else {
                continue;
            };
            let version = rest.split(['_', '(']).next().unwrap_or_default();
            if asked.versions.have(version) {
                found
                    .entry((index, version.to_owned()))
                    .or_insert((place, false));
            }
        }
    }
    let packages = match folder.ends_with("site-packages") {
        true => vec![folder.to_owned()],
        false => entries(&folder.join("lib"))
            .iter()
            .map(|python| python.join("site-packages"))
            .collect(),
    };
    if of(asked, Ecosystem::PyPi).next().is_some() {
        for one in packages.iter().flat_map(|packages| entries(packages)) {
            // `typing_extensions-4.12.2.dist-info`
            let name = super::clean_name(&one);
            let Some(name) = name.strip_suffix(".dist-info") else {
                continue;
            };
            for (index, asked) in of(asked, Ecosystem::PyPi) {
                if let Some(version) = asked.version_in(name) {
                    found
                        .entry((index, version.to_owned()))
                        .or_insert((one.clone(), false));
                }
            }
        }
    }
    for ((asked, version), (place, ran)) in found {
        part.traces.push(Trace {
            asked,
            version,
            // Whatever is there may run each time that somebody starts the project.
            what: if ran { What::Ran } else { What::Built },
            project: project.clone(),
            from: changed(&place),
            place,
            is_there: true,
            ..Trace::default()
        });
    }
    part
}

fn version_of(file: &Path, asked: &Asked) -> Option<String> {
    let one: Stored = serde_json::from_slice(&start(file, 1 << 20)?).ok()?;
    one.version.filter(|version| asked.versions.have(version))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn put(root: &Path, files: &[(&str, &str)]) {
        for (file, text) in files {
            let file = root.join(file);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        }
    }

    fn asked(words: &[&str]) -> Vec<Asked> {
        words.iter().map(|word| word.parse().unwrap()).collect()
    }

    fn lines(part: &Part) -> Vec<String> {
        let line = |trace: &Trace| format!("{} {} {:?}", trace.asked, trace.version, trace.what);
        part.traces.iter().map(line).collect()
    }

    #[test]
    fn caches_say_what_was_fetched() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let cached = |name: &str, file: &str| {
            let key = format!(
                "make-fetch-happen:request-cache:https://registry.npmjs.org/{name}/-/{file}.tgz"
            );
            format!(
                "\nabc\t{{\"key\":\"{key}\",\"integrity\":\"sha512-x\",\"time\":1787250000000,\"size\":1}}"
            )
        };
        put(
            home,
            &[
                (
                    ".npm/_cacache/index-v5/aa/bb/cc",
                    &cached("left-pad", "left-pad-1.3.0"),
                ),
                (
                    ".npm/_cacache/index-v5/aa/bb/dd",
                    &cached("@babel/core", "core-7.0.0"),
                ),
                (".npm/_cacache/index-v5/aa/bb/ee", "broken\t{"),
                (
                    ".local/share/pnpm/store/v10/index/ab/cdef-left-pad@1.2.0.json",
                    "{}",
                ),
                (
                    ".local/share/pnpm/store/v3/files/ab/cdef.json",
                    r#"{"name":"left-pad","version":"1.1.0"}"#,
                ),
                (
                    ".cache/uv/wheels-v5/pypi/requests/2.31.0-py3-none-any.msgpack",
                    "",
                ),
            ],
        );
        let part = caches(
            &asked(&[
                "npm:left-pad",
                "npm:@babel/core@7.0.0",
                "npm:core",
                "pypi:requests@2.31.0",
            ]),
            home,
        );
        let mut lines = lines(&part);
        lines.sort();
        let all = ["0 1.1.0", "0 1.2.0", "0 1.3.0", "1 7.0.0", "3 2.31.0"]
            .map(|line| format!("{line} Downloaded"));
        assert_eq!(lines, all);
        assert_eq!(part.traces[0].from.unwrap().as_second(), 1_787_250_000);
    }

    #[test]
    fn a_project_has_packages_and_their_scripts_have_run() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let list = r#"{"packages":{"node_modules/left-pad":{"version":"1.3.0"},
            "node_modules/a/node_modules/left-pad":{"version":"1.2.0","hasInstallScript":true}}}"#;
        put(
            home,
            &[
                ("shop/node_modules/.package-lock.json", list),
                (
                    "shop/node_modules/alone/package.json",
                    r#"{"name":"alone","version":"2.0.0"}"#,
                ),
                ("web/node_modules/.pnpm/@babel+core@7.0.0_x/file", ""),
                (
                    "py/.venv/lib/python3.13/site-packages/typing_extensions-4.12.2.dist-info/METADATA",
                    "",
                ),
            ],
        );
        let asked = asked(&[
            "npm:left-pad",
            "npm:alone",
            "npm:@babel/core",
            "pypi:typing-extensions",
        ]);
        let see = |folder: &str| lines(&modules(&asked, &home.join(folder), None));
        assert_eq!(
            see("shop/node_modules"),
            ["0 1.2.0 Ran", "0 1.3.0 Built", "1 2.0.0 Built"]
        );
        assert_eq!(see("web/node_modules"), ["2 7.0.0 Built"]);
        assert_eq!(see("py/.venv"), ["3 4.12.2 Built"]);
        assert_eq!(
            see("py/.venv/lib/python3.13/site-packages"),
            ["3 4.12.2 Built"]
        );
    }
}
