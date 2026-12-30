//! What the Doma build server has built, by its own reports. They name each package with its version, and say in which worktree.

use super::asked::{Asked, clean};
use super::crates::entries;
use super::{Part, Trace, What, contains, small};
use crate::Ecosystem;
use jiff::Timestamp;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The largest of a build of all of Doma has 2 MB.
const REPORT: u64 = 64 * 1024 * 1024;

/// The part of `Record` in services/build-server that counts here. Older and newer reports can have less.
#[derive(Deserialize, Default)]
#[serde(default)]
struct Record {
    project: String,
    branch: String,
    args: Vec<String>,
    started_ms: i64,
    elapsed_ms: i64,
    /// Whoever started it, such as Codex. Reports before Doma 0.3.0 don't have it.
    by: String,
    folder: PathBuf,
    report: Option<Report>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Report {
    units: Vec<Unit>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Unit {
    package: String,
    kind: String,
    /// It was there already.
    fresh: bool,
}

/// `registry+https://…#arrayref@0.3.10`, or only `…/arrayref#0.3.10` if the address ends with the name.
fn name_of(package: &str) -> Option<(&str, &str)> {
    let (address, what) = package.rsplit_once('#')?;
    what.split_once('@')
        .or_else(|| Some((address.rsplit('/').next()?, what)))
}

pub(crate) fn look(asked: &[Asked], history: &Path) -> Part {
    let mut part = Part::default();
    let mut found: BTreeMap<(usize, String, String, String), Trace> = BTreeMap::new();
    let files = entries(history).into_iter();
    let files: Vec<_> = files
        .filter(|path| path.extension().is_some_and(|end| end == "json"))
        .collect();
    let is_mine = |asked: &&Asked| asked.ecosystem == Ecosystem::CratesIo;
    if !asked.iter().any(|asked| is_mine(&asked)) {
        return part;
    }
    for file in files {
        let Some(content) = small(&file, REPORT) else {
            continue;
        };
        part.looked.reports += 1;
        let mine = asked.iter().filter(is_mine);
        if !mine
            .clone()
            .any(|asked| contains(&content, asked.needle().as_bytes()))
        {
            continue;
        }
        let Ok(record) = serde_json::from_slice::<Record>(&content) else {
            part.gaps
                .push("A report of the build server can't be read.".into());
            continue;
        };
        // For each package, whether its own code ran.
        let mut built: BTreeMap<(usize, &str), bool> = BTreeMap::new();
        let units = record
            .report
            .as_ref()
            .map_or(&[][..], |report| &report.units);
        for unit in units.iter().filter(|unit| !unit.fresh) {
            let Some((name, version)) = name_of(&unit.package) else {
                continue;
            };
            for (index, asked) in asked.iter().enumerate().filter(|(_, asked)| is_mine(asked)) {
                if asked.is(name, version) {
                    let ran = matches!(&*unit.kind, "custom-build" | "proc-macro");
                    *built.entry((index, version)).or_default() |= ran;
                }
            }
        }
        for ((index, version), ran) in built {
            let from = Timestamp::from_millisecond(record.started_ms).ok();
            let ends = record.started_ms.saturating_add(record.elapsed_ms.max(0));
            let to = Timestamp::from_millisecond(ends).ok();
            let worktree = clean(&record.project);
            let by = match &*record.by {
                "" => super::who::of_folder(&record.folder)
                    .unwrap_or_default()
                    .to_owned(),
                by => clean(by),
            };
            let key = (index, version.to_owned(), worktree.clone(), by.clone());
            let trace = found.entry(key).or_insert_with(|| Trace {
                asked: index,
                version: version.to_owned(),
                what: What::Built,
                place: file.clone(),
                from,
                to,
                is_closed: true,
                by: Some(by).filter(|by| !by.is_empty()),
                worktree: Some(worktree),
                branch: Some(clean(&record.branch)).filter(|branch| !branch.is_empty()),
                ..Trace::default()
            });
            trace.times += 1;
            trace.from = trace.from.into_iter().chain(from).min();
            trace.to = trace.to.max(to);
            if ran {
                trace.what = What::Ran;
            }
            // `cargo run` builds behind the wall, and then starts the program outside of it.
            trace.is_closed &= record
                .args
                .first()
                .is_none_or(|word| !matches!(&**word, "run" | "r"));
        }
    }
    part.traces.extend(found.into_values());
    part
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn a_report_says_who_built_what_and_where() {
        let folder = tempfile::tempdir().unwrap();
        let put = |name: &str, text: &str| fs::write(folder.path().join(name), text).unwrap();
        let unit = |name: &str, kind: &str, fresh: bool| {
            let list = "registry+https://github.com/rust-lang/crates.io-index";
            format!(r#"{{"package":"{list}#{name}","kind":"{kind}","fresh":{fresh}}}"#)
        };
        let report = |start: i64, args: &str, by: &str, units: &[String]| {
            let units = units.join(",");
            format!(
                r#"{{"project":"fix-icons","started_ms":{start},"elapsed_ms":2000,"args":["{args}"],"by":"{by}","report":{{"units":[{units}]}}}}"#
            )
        };
        put(
            "1.json",
            &report(
                1000,
                "build",
                "Codex",
                &[unit("arrayref@0.3.10", "lib", false)],
            ),
        );
        put(
            "2.json",
            &report(
                9000,
                "test",
                "Codex",
                &[unit("arrayref@0.3.10", "custom-build", false)],
            ),
        );
        put(
            "3.json",
            &report(
                5000,
                "test",
                "Codex",
                &[unit("arrayref@0.3.10", "lib", true)],
            ),
        );
        put(
            "4.json",
            &report(7000, "run", "", &[unit("arrayref@0.3.10", "lib", false)]),
        );
        put("5.json", "{ arrayref");
        put("6.json", r#"{"project":"old"}"#);
        put("1.log", "arrayref 0.3.10");
        let asked: Vec<Asked> = vec!["arrayref@0.3.10".parse().unwrap()];
        let part = look(&asked, folder.path());
        assert_eq!(
            (part.looked.reports, part.gaps.len(), part.traces.len()),
            (6, 1, 2)
        );
        let (nobody, codex) = (&part.traces[0], &part.traces[1]);
        assert_eq!(
            (codex.times, codex.what, codex.is_closed),
            (2, What::Ran, true)
        );
        assert_eq!(
            (codex.by.as_deref(), codex.worktree.as_deref()),
            (Some("Codex"), Some("fix-icons"))
        );
        assert_eq!(codex.from.unwrap().as_millisecond(), 1000);
        assert_eq!(codex.to.unwrap().as_millisecond(), 11000);
        assert_eq!((nobody.by.as_deref(), nobody.is_closed), (None, false));
        assert_eq!(
            name_of("path+file:///home/sam/shop#0.1.0"),
            Some(("shop", "0.1.0"))
        );
    }
}
