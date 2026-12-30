//! What Cargo has built: the folders that it calls `target`.
//!
//! They say more than a lock file. A version there was compiled on this computer, and its build script has run.

use super::asked::Asked;
use super::crates::entries;
use super::{Part, Trace, What, changed, clean_name, start};
use crate::Ecosystem;
use jiff::Timestamp;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// `target/.doma/tools/x86_64-unknown-linux-gnu/release` is the deepest.
const DEEPEST: usize = 4;
/// Folders in there with thousands of files that say nothing about versions.
const NOTHING: [&str; 6] = ["incremental", "examples", "doc", "package", "tmp", "deps"];

/// How Cargo used a package.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Use {
    Library,
    /// The compiler starts it: a build script, or a macro.
    Runs,
}

/// Everything about one version in a build folder.
struct Seen {
    first: Option<Timestamp>,
    last: Option<Timestamp>,
    how: Use,
}

/// Looks into one folder with what Cargo built.
pub(crate) fn look(asked: &[Asked], root: &Path, project: Option<String>, is_closed: bool) -> Part {
    let mut part = Part::default();
    let mut seen: BTreeMap<(usize, String), Seen> = BTreeMap::new();
    let mut unclear = false;
    for folder in profiles(root) {
        part.looked.builds = 1;
        for (index, asked) in asked.iter().enumerate() {
            if asked.ecosystem != Ecosystem::CratesIo {
                continue;
            }
            for unit in units(&folder, asked) {
                let Some(version) = &unit.version else {
                    unclear = true;
                    continue;
                };
                if !asked.versions.have(version) {
                    continue;
                }
                let one = seen.entry((index, version.clone())).or_insert(Seen {
                    first: unit.time,
                    last: unit.time,
                    how: unit.how,
                });
                one.first = one.first.into_iter().chain(unit.time).min();
                one.last = one.last.max(unit.time);
                one.how = one.how.max(unit.how);
            }
        }
    }
    if unclear {
        let place = super::words::place(root);
        let names: Vec<&str> = asked.iter().map(|asked| asked.name.as_str()).collect();
        part.gaps.push(format!(
            "{} was built in {place}, but nothing there says which version.",
            names.join(" or ")
        ));
    }
    for ((asked, version), seen) in seen {
        part.traces.push(Trace {
            asked,
            version,
            what: if seen.how == Use::Runs {
                What::Ran
            } else {
                What::Built
            },
            project: project.clone(),
            place: root.to_owned(),
            from: seen.first,
            to: seen.last,
            is_there: true,
            is_closed,
            by: super::who::of_folder(root).map(str::to_owned),
            ..Trace::default()
        });
    }
    part
}

/// `debug`, `release` and the like, also those for another kind of computer.
fn profiles(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut next = vec![(root.to_owned(), 0)];
    while let Some((folder, depth)) = next.pop() {
        let inside = entries(&folder);
        let has = |name: &str| {
            inside
                .iter()
                .any(|path| path.ends_with(name) && path.is_dir())
        };
        if has(".fingerprint") || has("build") || has("deps") {
            found.push(folder);
        } else if depth < DEEPEST {
            let is_worth = |path: &PathBuf| {
                let name = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or_default();
                !NOTHING.contains(&name)
                    && path.symlink_metadata().is_ok_and(|known| known.is_dir())
            };
            next.extend(
                inside
                    .into_iter()
                    .filter(is_worth)
                    .map(|path| (path, depth + 1)),
            );
        }
    }
    found
}

struct Unit {
    version: Option<String>,
    time: Option<Timestamp>,
    how: Use,
}

/// What was compiled of this package. Cargo has kept it in two ways, and both can be on a disk.
fn units(profile: &Path, asked: &Asked) -> Vec<Unit> {
    let mut units = Vec::new();
    let name = |path: &Path| {
        path.file_name()
            .and_then(|name| name.to_str())
            .map(str::to_owned)
    };
    for path in entries(&profile.join("build")) {
        let Some(name) = name(&path) else { continue };
        if asked.is_named(&name) {
            // Since 2026: `build/arrayref/fc640f076a3aa688/out/arrayref-fc640f076a3aa688.d`
            units.extend(
                entries(&path)
                    .iter()
                    .filter_map(|unit| of(&entries(&unit.join("out")), asked)),
            );
        } else if name
            .rsplit_once('-')
            .is_some_and(|(name, _)| asked.is_named(name))
        {
            // Before: `build/libc-0123456789abcdef/build_script_build-0123456789abcdef.d`, and libraries in `deps`.
            units.extend(of(&entries(&path), asked));
        }
    }
    let mut files: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
    for path in entries(&profile.join("deps")) {
        let Some(name) = name(&path) else { continue };
        let stem = name.split('.').next().unwrap_or_default();
        let stem = stem
            .strip_prefix("lib")
            .filter(|stem| !asked.is_named(stem))
            .unwrap_or(stem);
        // The library can have another name than its package. Then only `.fingerprint` has the right one.
        if let Some((library, hash)) = stem.rsplit_once('-')
            && asked.is_named(library)
        {
            files.entry(hash.to_owned()).or_default().push(path);
        }
    }
    for path in entries(&profile.join(".fingerprint")) {
        let Some(name) = name(&path) else { continue };
        let Some((package, hash)) = name.rsplit_once('-') else {
            continue;
        };
        if asked.is_named(package) && !files.contains_key(hash) {
            let ending = format!("-{hash}.");
            let is_it = |path: &PathBuf| clean_name(path).contains(&ending);
            let found = entries(&profile.join("deps"))
                .into_iter()
                .filter(is_it)
                .collect();
            files.insert(hash.to_owned(), found);
        }
    }
    units.extend(files.values().filter_map(|files| of(files, asked)));
    units
}

/// The compiler lists the sources that it has read in a file that ends in `.d`, and their folder has the version.
fn of(files: &[PathBuf], asked: &Asked) -> Option<Unit> {
    let ends = |path: &&PathBuf, with: &str| path.extension().is_some_and(|end| end == with);
    let list = files.iter().find(|path| ends(path, "d"))?;
    let text = start(list, 64 * 1024)?;
    let text = String::from_utf8_lossy(&text);
    let is_border = |c: char| c == '/' || c.is_whitespace();
    let any = Asked {
        versions: super::asked::Versions::Any,
        ..asked.clone()
    };
    let version = text
        .split(is_border)
        .find_map(|part| any.version_in(part))
        .map(str::to_owned);
    let is_script = files
        .iter()
        .any(|path| clean_name(path).starts_with("build_script_"));
    let is_macro = files.iter().any(|path| ends(&path, "so"));
    // A project of the owner with the same name has its sources in a folder without a version. Only what comes from a list or was
    // copied from one counts here.
    let is_foreign = ["/registry/src/", "/vendor", "-vendor", "/nix/store/"];
    if version.is_none() && !is_foreign.iter().any(|part| text.contains(part)) {
        return None;
    }
    Some(Unit {
        version,
        time: changed(list),
        how: if is_script || is_macro {
            Use::Runs
        } else {
            Use::Library
        },
    })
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

    fn seen(root: &Path, asked: &str) -> Vec<String> {
        let part = look(&[asked.parse().unwrap()], root, None, false);
        let line = |trace: &Trace| format!("{} {:?}", trace.version, trace.what);
        let mut lines: Vec<_> = part.traces.iter().map(line).collect();
        lines.extend(part.gaps);
        lines
    }

    #[test]
    fn both_layouts_say_what_was_built_and_what_ran() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let sources = |package: &str, file: &str| {
            format!("/target/x.d: /cargo/registry/src/index-1/{package}/{file}\n")
        };
        put(
            root,
            &[
                (
                    "debug/build/arrayref/aa/out/arrayref-aa.d",
                    &sources("arrayref-0.3.10", "src/lib.rs"),
                ),
                (
                    "debug/build/proc-macro2/bb/out/build_script_build.d",
                    &sources("proc-macro2-1.0.107", "build.rs"),
                ),
                (
                    "debug/build/proc-macro2/cc/out/proc_macro2-cc.d",
                    &sources("proc-macro2-1.0.106", "src/lib.rs"),
                ),
                (
                    ".doma/0f/release/build/arrayref/dd/out/arrayref-dd.d",
                    &sources("arrayref-0.3.9", "src/lib.rs"),
                ),
                (
                    "x86_64-unknown-linux-gnu/release/deps/arrayref-ee.d",
                    &sources("arrayref-0.3.8", "src/lib.rs"),
                ),
                (
                    "x86_64-unknown-linux-gnu/release/deps/libserde_derive-ff.so",
                    "",
                ),
                (
                    "x86_64-unknown-linux-gnu/release/deps/serde_derive-ff.d",
                    &sources("serde_derive-1.0.0", "src/lib.rs"),
                ),
                (
                    "x86_64-unknown-linux-gnu/release/deps/other_name-99.d",
                    &sources("odd-package-2.0.0", "src/lib.rs"),
                ),
                (
                    "x86_64-unknown-linux-gnu/release/.fingerprint/odd-package-99/invoked.timestamp",
                    "",
                ),
                (
                    "x86_64-unknown-linux-gnu/release/build/libc-77/build_script_build-77.d",
                    &sources("libc-0.2.1", "build.rs"),
                ),
            ],
        );
        assert_eq!(
            seen(root, "arrayref"),
            ["0.3.10 Built", "0.3.8 Built", "0.3.9 Built"]
        );
        assert_eq!(seen(root, "arrayref@0.3.10"), ["0.3.10 Built"]);
        assert_eq!(seen(root, "proc_macro2"), ["1.0.106 Built", "1.0.107 Ran"]);
        assert_eq!(seen(root, "serde_derive"), ["1.0.0 Ran"]);
        assert_eq!(seen(root, "odd_package"), ["2.0.0 Built"]);
        assert_eq!(seen(root, "libc"), ["0.2.1 Ran"]);
        assert!(seen(root, "npm:arrayref").is_empty());
    }

    #[test]
    fn a_version_that_nothing_names_is_said_and_an_own_project_is_not() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        put(
            root,
            &[
                (
                    "debug/build/arrayref/aa/out/arrayref-aa.d",
                    "x.d: /home/sam/shop/vendor/arrayref/src/lib.rs",
                ),
                ("debug/build/shop/bb/out/shop-bb.d", "x.d: src/main.rs"),
            ],
        );
        let lines = seen(root, "arrayref@0.3.10");
        assert_eq!(lines.len(), 1);
        assert!(
            lines[0].contains("nothing there says which version"),
            "{lines:?}"
        );
        assert!(seen(root, "shop").is_empty());
    }
}
