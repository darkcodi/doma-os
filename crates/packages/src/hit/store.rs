//! The Nix store: sources that something was built from, finished programs, and Doma itself.
//!
//! Most of it is read from names. Only programs are opened, and only the list of crates in them is read.

use super::asked::Asked;
use super::crates::entries;
use super::programs;
use super::{Part, Trace, What, clean_name, created, small};
use crate::{Ecosystem, Kind};
use jiff::Timestamp;
use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// Sources of one package, as the different ways to build Rust programs with Nix call them:
/// `crate-arrayref-0.3.10.tar.gz`, `arrayref-0.3.10` and `cargo-package-arrayref-0.3.10`.
fn source_of<'a>(asked: &Asked, name: &'a str) -> Option<&'a str> {
    let name = name
        .strip_prefix("crate-")
        .or_else(|| name.strip_prefix("cargo-package-"))
        .unwrap_or(name);
    let endings = [".tar.gz", ".crate", ".tgz"];
    let name = endings
        .iter()
        .find_map(|end| name.strip_suffix(end))
        .unwrap_or(name);
    asked.version_in(name)
}

/// Folders with the sources of all crates of a program. The crates are in there, or one folder deeper.
fn is_collection(name: &str) -> bool {
    let name = name.trim_end_matches("-staging");
    [
        "cargo-vendor-dir",
        "-vendor",
        "vendor-cargo-deps",
        "cargo-deps",
    ]
    .iter()
    .any(|end| name.ends_with(end))
}

/// What the store has under the names of packages.
pub(crate) fn sources(asked: &[Asked], store: &Path) -> Part {
    let mut part = Part::default();
    let mut found: BTreeMap<(usize, String), Vec<PathBuf>> = BTreeMap::new();
    let mut look = |name: &str, place: &Path| {
        for (index, asked) in asked.iter().enumerate() {
            // Python packages have names such as `python3.13-requests-2.31.0`.
            let name = match asked.ecosystem {
                Ecosystem::PyPi => name
                    .strip_prefix("python3")
                    .and_then(|name| name.split_once('-'))
                    .map_or(name, |(_, name)| name),
                _ => name,
            };
            if let Some(version) = source_of(asked, name) {
                found
                    .entry((index, version.to_owned()))
                    .or_default()
                    .push(place.to_owned());
            }
        }
    };
    for path in entries(store) {
        let file = clean_name(&path);
        // The hash has 32 letters. A recipe says nothing about whether its result was ever here.
        let Some((_, name)) = file
            .split_once('-')
            .filter(|(hash, name)| hash.len() == 32 && !name.ends_with(".drv"))
        else {
            continue;
        };
        part.looked.store += 1;
        look(name, &path);
        if is_collection(name) {
            for inside in entries(&path) {
                let name = clean_name(&inside);
                look(&name, &path);
                // `source-registry-0`, or the hash of a list.
                if name.starts_with("source-")
                    || (name.len() == 64 && name.bytes().all(|b| b.is_ascii_hexdigit()))
                {
                    for one in entries(&inside) {
                        look(&clean_name(&one), &path);
                    }
                }
            }
        }
    }
    for ((asked, version), places) in found {
        let from = places.iter().filter_map(|place| created(place)).min();
        part.traces.push(Trace {
            asked,
            version,
            what: What::Downloaded,
            place: places[0].clone(),
            from,
            is_there: true,
            is_store: true,
            ..Trace::default()
        });
    }
    part
}

/// Finished programs in these folders, and in the Nix store if there is one, that have a crate inside of them.
pub(crate) fn finished(asked: &[Asked], store: &Path, folders: &[PathBuf], proc: &Path) -> Part {
    let mut part = Part::default();
    if !asked
        .iter()
        .any(|asked| asked.ecosystem == Ecosystem::CratesIo)
    {
        return part;
    }
    // Programs that somebody can start by their name, as the files that they are.
    let mut near = BTreeSet::new();
    for folder in folders {
        near.extend(
            entries(folder)
                .iter()
                .filter_map(|path| path.canonicalize().ok()),
        );
    }
    let running = programs::running(proc);
    let mut all: BTreeSet<PathBuf> = near.iter().chain(running.keys()).cloned().collect();
    for one in entries(store) {
        all.extend(entries(&one.join("bin")).into_iter().filter(|path| {
            path.symlink_metadata()
                .is_ok_and(|known| known.is_file() && known.size() > 4096)
        }));
    }
    let all: Vec<PathBuf> = all.into_iter().collect();
    let workers = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(16);
    let part_size = all.len().div_ceil(workers).max(1);
    let answers: Vec<(PathBuf, BTreeSet<(usize, String)>)> = std::thread::scope(|scope| {
        let one = |part| {
            scope.spawn(move || {
                let part: &[PathBuf] = part;
                let look =
                    |program: &PathBuf| Some((program.clone(), programs::look(asked, program)?));
                part.iter().filter_map(look).collect::<Vec<_>>()
            })
        };
        let started: Vec<_> = all.chunks(part_size).map(one).collect();
        started
            .into_iter()
            .flat_map(|one| one.join().unwrap_or_default())
            .collect()
    });
    part.looked.programs = answers.len();
    let home = |program: &Path| of_store(store, program).unwrap_or_else(|| program.to_owned());
    let near: BTreeSet<PathBuf> = near.iter().map(|program| home(program)).collect();
    let mut runs: BTreeMap<PathBuf, bool> = BTreeMap::new();
    for (program, is_root) in &running {
        *runs.entry(home(program)).or_default() |= *is_root;
    }
    // A program can have several files with the same crate in them.
    let mut seen: BTreeMap<(usize, String, PathBuf), &PathBuf> = BTreeMap::new();
    for (program, found) in &answers {
        for (index, version) in found {
            seen.entry((*index, version.clone(), home(program)))
                .or_insert(program);
        }
    }
    for ((asked, version, whole), program) in seen {
        part.traces.push(Trace {
            asked,
            version,
            what: What::Program,
            project: Some(name_of(store, &whole)),
            place: program.clone(),
            from: created(&whole),
            is_there: true,
            is_used: near.contains(&whole),
            is_running: runs.contains_key(&whole),
            is_root: runs.get(&whole) == Some(&true),
            is_store: whole.starts_with(store),
            ..Trace::default()
        });
    }
    part
}

/// `/nix/store/…-ripgrep-15.1.0` for a program in there.
fn of_store(store: &Path, program: &Path) -> Option<PathBuf> {
    let first = program.strip_prefix(store).ok()?.components().next()?;
    Some(store.join(first))
}

/// `ripgrep`
fn name_of(store: &Path, whole: &Path) -> String {
    let file = clean_name(whole);
    let name = match whole.strip_prefix(store) {
        Ok(_) => file.split_once('-').map_or(&*file, |(_, name)| name),
        Err(_) => &file,
    };
    let mut borders = name.match_indices('-').map(|(at, _)| at);
    let end = borders.find(|at| name[at + 1..].starts_with(|c: char| c.is_ascii_digit()));
    super::asked::clean(&name[..end.unwrap_or(name.len())])
}

/// Doma itself: each version of the system has the lock file that its programs were built with, at `doma/Cargo.lock`.
pub(crate) fn doma(asked: &[Asked], systems: &Path) -> Part {
    let mut part = Part::default();
    let mut all: Vec<(u64, PathBuf, Option<Timestamp>)> = entries(systems)
        .into_iter()
        .filter_map(|link| {
            let name = clean_name(&link);
            let number = name
                .strip_prefix("system-")?
                .strip_suffix("-link")?
                .parse()
                .ok()?;
            // The link is made when the computer switches to that version.
            let made = link
                .symlink_metadata()
                .ok()
                .and_then(|known| known.modified().ok());
            Some((
                number,
                link,
                made.and_then(|time| Timestamp::try_from(time).ok()),
            ))
        })
        .collect();
    all.sort();
    let now = systems
        .join("system")
        .read_link()
        .ok()
        .map(|link| clean_name(&link));
    let mut read = BTreeMap::new();
    let mut silent = false;
    type Spans<'a> =
        BTreeMap<(usize, String), (Option<Timestamp>, Option<Timestamp>, &'a Path, bool)>;
    let mut found: Spans = BTreeMap::new();
    for (at, (_, link, made)) in all.iter().enumerate() {
        let file = link.join("doma/Cargo.lock");
        let Some(real) = file.canonicalize().ok() else {
            silent = true;
            continue;
        };
        // Many versions of a system have the same Doma.
        let named = read.entry(real.clone()).or_insert_with(|| {
            let content = small(&real, Kind::MOST as u64)?;
            super::history::named(asked, Kind::Cargo, &content).ok()
        });
        let Some(named) = named else {
            silent = true;
            continue;
        };
        part.looked.systems += 1;
        let until = all.get(at + 1).and_then(|next| next.2);
        let is_now = now.as_ref() == Some(&clean_name(link));
        for one in named.iter() {
            let span = found
                .entry(one.clone())
                .or_insert((*made, until, link, false));
            span.1 = until;
            span.2 = link;
            span.3 |= is_now;
        }
    }
    if silent {
        part.unknown
            .push("Versions of Doma before 0.3.0 don't say what is in them.".into());
    }
    for ((asked, version), (from, to, link, is_now)) in found {
        part.traces.push(Trace {
            asked,
            version,
            what: What::Program,
            project: Some("Doma".into()),
            place: link.join("doma/Cargo.lock"),
            from,
            to: to.filter(|_| !is_now),
            is_there: true,
            is_used: is_now,
            is_running: is_now,
            is_store: true,
            is_doma: true,
            // Some of its programs do.
            is_root: is_now,
            ..Trace::default()
        });
    }
    part
}

#[cfg(test)]
mod tests {
    use super::super::programs::tests::program;
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;

    const HASH: &str = "0ai2sjvz9zf7zjjiispwp6f32ps5x7pm";

    fn asked(words: &[&str]) -> Vec<Asked> {
        words.iter().map(|word| word.parse().unwrap()).collect()
    }

    #[test]
    fn names_in_the_store_say_what_was_built_from() {
        let store = tempfile::tempdir().unwrap();
        let store = store.path();
        for folder in [
            "arrayref-0.3.8",
            "arrayref-0.3.7.drv",
            "crate-arrayref-0.3.6.tar.gz",
            "tool-1.0.0-vendor/source-registry-0/arrayref-0.3.10",
            "cargo-vendor-dir/arrayref-0.3.9",
            "python3.13-requests-2.31.0",
            "arrayref-tools-1.0.0",
        ] {
            fs::create_dir_all(store.join(format!("{HASH}-{folder}"))).unwrap();
        }
        let part = sources(&asked(&["arrayref", "pypi:requests"]), store);
        let mut seen: Vec<_> = part
            .traces
            .iter()
            .map(|trace| trace.version.as_str())
            .collect();
        seen.sort();
        assert_eq!(seen, ["0.3.10", "0.3.6", "0.3.8", "0.3.9", "2.31.0"]);
        assert!(part.traces.iter().all(|trace| trace.from.is_some()));
    }

    #[test]
    fn a_program_is_in_use_or_only_lies_there() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path();
        let (store, path, proc) = (
            folder.join("store"),
            folder.join("path"),
            folder.join("proc"),
        );
        for name in ["ripgrep-15.1.0", "old-tool-1.0.0", "server-2.0.0"] {
            let bin = store.join(format!("{HASH}-{name}/bin"));
            fs::create_dir_all(&bin).unwrap();
            let mut file = program(&[("arrayref", "0.3.10")]);
            file.resize(5000, 0);
            fs::write(bin.join("it"), file).unwrap();
        }
        fs::create_dir_all(&path).unwrap();
        symlink(
            store.join(format!("{HASH}-ripgrep-15.1.0/bin/it")),
            path.join("rg"),
        )
        .unwrap();
        fs::create_dir_all(proc.join("4711")).unwrap();
        fs::create_dir_all(proc.join("self")).unwrap();
        symlink(
            store.join(format!("{HASH}-server-2.0.0/bin/it")),
            proc.join("4711/exe"),
        )
        .unwrap();
        fs::write(proc.join("4711/status"), "Name:\tit\nUid:\t1000\t0\t0\t0\n").unwrap();
        let part = finished(&asked(&["arrayref@0.3.10"]), &store, &[path], &proc);
        let line = |trace: &Trace| {
            (
                trace.project.clone().unwrap(),
                trace.is_used,
                trace.is_running,
                trace.is_root,
            )
        };
        let mut seen: Vec<_> = part.traces.iter().map(line).collect();
        seen.sort();
        let all = [
            ("old-tool", false, false, false),
            ("ripgrep", true, false, false),
            ("server", false, true, true),
        ];
        assert_eq!(
            seen,
            all.map(|(name, used, runs, root)| (name.to_owned(), used, runs, root))
        );
    }

    #[test]
    fn doma_itself_is_looked_at_in_each_version_of_the_system() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path();
        for (number, version) in [(9, None), (10, Some("0.3.10")), (11, Some("0.3.9"))] {
            let system = folder.join(format!("made/{number}/doma"));
            fs::create_dir_all(&system).unwrap();
            if let Some(version) = version {
                let lock = format!("[[package]]\nname = \"arrayref\"\nversion = \"{version}\"\n");
                fs::write(system.join("Cargo.lock"), lock).unwrap();
            }
            symlink(
                system.parent().unwrap(),
                folder.join(format!("system-{number}-link")),
            )
            .unwrap();
        }
        symlink("system-11-link", folder.join("system")).unwrap();
        let part = doma(&asked(&["arrayref@0.3.10", "arrayref@0.3.9"]), folder);
        assert_eq!((part.looked.systems, part.unknown.len()), (2, 1));
        let (old, now) = (&part.traces[0], &part.traces[1]);
        assert!(!old.is_running && old.from.is_some() && old.to.is_some());
        assert!(now.is_running && now.to.is_none());
    }
}
