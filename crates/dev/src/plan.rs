//! Which tests a change needs, and why (docs/TESTING.md, "What a check runs").
//!
//! 1. The tests that failed last time
//! 2. Tests of everything that uses the changed code
//! 3. More, if a lock file or a shared contract changed
//! 4. The full suite, if something changed that isn't on the map

use crate::error::{Error, Result, did_you_mean, listed};
use crate::map::{EVERY, MAP, Map, case_in};
use crate::packages::{Packages, changed_locks};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Plan {
    /// The full suite.
    pub everything: bool,
    /// All tests of these packages.
    pub packages: BTreeSet<String>,
    /// Some tests of other packages, as nextest filters.
    pub tests: BTreeMap<String, BTreeSet<String>>,
    pub cases: BTreeSet<String>,
    /// These failed last time and go first. By name, as nextest reports them.
    pub first: Vec<String>,
    /// Only colors, fonts or spacing changed, and a running program can load them again.
    pub reload: bool,
    /// One sentence for each reason.
    pub why: Vec<String>,
}

/// A case as far as picking tests goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Case {
    pub(crate) name: String,
    pub(crate) fixture: Option<String>,
}

pub(crate) struct Change<'a> {
    /// Why everything has to run, whatever changed. The beginning of a sentence.
    pub(crate) everything: Option<&'a str>,
    /// Changed files, relative to the source.
    pub(crate) files: &'a [String],
    pub(crate) packages: &'a Packages,
    pub(crate) map: &'a Map,
    pub(crate) cases: &'a [Case],
    /// `Cargo.lock` before and after.
    pub(crate) locks: (Option<String>, Option<String>),
    /// The case this task is about. It always runs.
    pub(crate) case: Option<&'a str>,
    /// Tests and cases that failed last time.
    pub(crate) failed: &'a [String],
}

/// Files that everything is built with.
fn is_for_everything(path: &str) -> bool {
    matches!(
        path,
        "Cargo.toml" | "rust-toolchain.toml" | "rust-toolchain" | MAP
    ) || path.starts_with(".cargo/")
}

pub(crate) fn plan(change: &Change) -> Result<Plan> {
    check_names(change)?;
    let mut plan = Plan::default();
    let mut unknown: Vec<String> = change.everything.map(Into::into).into_iter().collect();
    let mut by_package: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    // The same reason is said once, with all its files.
    let mut by_entry: BTreeMap<usize, Vec<&str>> = BTreeMap::new();
    plan.reload = !change.files.is_empty();

    for path in change.files {
        let path = path.as_str();
        let entries = change
            .map
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.covers(path));
        let mut known = false;
        let mut compiled = true;
        let mut reload = false;
        for (at, entry) in entries {
            known = true;
            compiled &= entry.compiled;
            reload |= entry.reload;
            by_entry.entry(at).or_default().push(path);
        }
        plan.reload &= reload && !compiled;
        if is_for_everything(path) {
            unknown.push(format!("{path} changed, and everything depends on it"));
        } else if path == "Cargo.lock" {
            let old = change.locks.0.as_deref().unwrap_or_default();
            let new = change.locks.1.as_deref().unwrap_or_default();
            match changed_locks(old, new) {
                Some(changed) => {
                    let users = change.packages.using(&changed);
                    let names: Vec<_> = changed
                        .iter()
                        .map(|(name, version)| format!("{name} {version}"))
                        .collect();
                    if !users.is_empty() {
                        let users: Vec<_> = users.iter().collect();
                        plan.why.push(format!(
                            "Cargo.lock changed ({}): tests of {}, which use that",
                            short(&names),
                            listed(&users)
                        ));
                    }
                    plan.packages.extend(users);
                }
                None => unknown.push("Cargo.lock changed and can't be compared".into()),
            }
        } else if let Some(name) = change.map.case_name(path) {
            // One that was deleted has nothing to run.
            if change.cases.iter().any(|case| case.name == name) {
                plan.why.push(format!("The case {name} changed"));
                plan.cases.insert(name);
            }
        } else if let Some(fixture) = fixture(change.map, path) {
            let users = change
                .cases
                .iter()
                .filter(|case| case.fixture.as_deref() == Some(fixture));
            let users: Vec<_> = users.map(|case| case.name.clone()).collect();
            if !users.is_empty() {
                plan.why
                    .push(format!("The fixture {fixture} changed: {}", listed(&users)));
                plan.cases.extend(users);
            }
        } else if let Some(package) = change.packages.owner(path).filter(|_| compiled) {
            by_package.entry(&package.name).or_default().push(path);
        } else if !known {
            unknown.push(format!("{path} changed and isn't on the map"));
        }
    }

    for (at, files) in by_entry {
        let entry = &change.map.entries[at];
        let files = short(&files);
        if entry.is_empty() {
            plan.why.push(format!(
                "{files} changed ({}): nothing to run for that",
                entry.why
            ));
            continue;
        }
        let packages = change
            .packages
            .affected(entry.packages.iter().map(String::as_str));
        let cases: BTreeSet<_> = named_cases(change, &entry.cases).collect();
        let mut runs: Vec<String> = Vec::new();
        if !packages.is_empty() {
            runs.push(format!(
                "tests of {}",
                listed(&packages.iter().collect::<Vec<_>>())
            ));
        }
        if !entry.tests.is_empty() {
            runs.push(format!(
                "some tests of {}",
                listed(&entry.tests.keys().collect::<Vec<_>>())
            ));
        }
        if !cases.is_empty() {
            runs.push(format!(
                "the cases {}",
                listed(&cases.iter().collect::<Vec<_>>())
            ));
        }
        plan.why.push(format!(
            "{files} changed ({}): {}",
            entry.why,
            listed(&runs)
        ));
        plan.packages.extend(packages);
        plan.cases.extend(cases);
        for (package, filter) in &entry.tests {
            plan.tests
                .entry(package.clone())
                .or_default()
                .insert(filter.clone());
        }
    }
    for (package, files) in by_package {
        let affected = change.packages.affected([package]);
        let users: Vec<_> = affected.iter().filter(|name| *name != package).collect();
        let users = match users.as_slice() {
            [] => String::new(),
            users => format!(" and of {}, which use it", listed(users)),
        };
        plan.why.push(format!(
            "{} changed: tests of {package}{users}",
            short(&files)
        ));
        plan.packages.extend(affected);
    }

    if !unknown.is_empty() {
        plan.everything = true;
        plan.reload = false;
        plan.why = unknown
            .into_iter()
            .map(|why| format!("{why}: the full suite"))
            .collect();
        plan.packages = change.packages.iter().map(|p| p.name.clone()).collect();
        plan.tests.clear();
        plan.cases = change.cases.iter().map(|case| case.name.clone()).collect();
    }
    plan.tests
        .retain(|package, _| !plan.packages.contains(package));

    let mut unlisted = Vec::new();
    for case in change
        .cases
        .iter()
        .filter(|case| !plan.cases.contains(&case.name))
        .collect::<Vec<_>>()
    {
        match change.map.used_by_case(&case.name) {
            Some(uses) => {
                let affected: Vec<_> = uses
                    .into_iter()
                    .filter(|package| plan.packages.contains(*package))
                    .collect();
                if !affected.is_empty() {
                    plan.why
                        .push(format!("The case {} uses {}", case.name, listed(&affected)));
                    plan.cases.insert(case.name.clone());
                }
            }
            None if !plan.packages.is_empty() => {
                unlisted.push(case.name.clone());
                plan.cases.insert(case.name.clone());
            }
            None => {}
        }
    }
    if !unlisted.is_empty() {
        plan.why.push(format!(
            "{MAP} doesn't say which packages these cases use: {}",
            listed(&unlisted)
        ));
    }

    if let Some(case) = change.case {
        let cases: Vec<_> = named_cases(change, &[case.to_string()]).collect();
        if cases.is_empty() {
            return Err(Error::NotFound(format!(
                "The case {case} of this task isn't there any more. Bring it back, or start a task with another case."
            )));
        }
        if cases.iter().any(|case| !plan.cases.contains(case)) {
            plan.why.push(format!("This task is about {case}"));
            plan.cases.extend(cases);
        }
    }
    for name in change.failed {
        // A test looks like `package::binary$name`, a case like `explorer.persistence`.
        let there = match name.split_once("::") {
            Some((package, _)) => change.packages.get(package).is_some(),
            None => change.cases.iter().any(|case| case.name == *name),
        };
        if there {
            plan.first.push(name.clone());
        }
    }
    if !plan.first.is_empty() {
        plan.why.insert(
            0,
            format!(
                "Failed last time, so it runs first: {}",
                listed(&plan.first)
            ),
        );
    }
    if change.files.is_empty() && !plan.everything {
        plan.why
            .push("Nothing has changed since the last commit that passed".into());
    }
    Ok(plan)
}

impl Plan {
    /// Only this case, for the baseline.
    pub(crate) fn one_case(cases: BTreeSet<String>) -> Plan {
        Plan {
            cases,
            ..Plan::default()
        }
    }

    /// Two plans with the same key run the same tests. What goes first makes no difference.
    pub(crate) fn key(&self) -> String {
        let what = (&self.everything, &self.packages, &self.tests, &self.cases);
        crate::hash(&[&serde_json::to_vec(&what).unwrap_or_default()])
    }

    /// For `cargo nextest run`: packages to build, and a filter if not all of their tests run.
    pub(crate) fn nextest(&self) -> Option<(Vec<String>, Option<String>)> {
        if self.everything {
            return Some((vec!["--workspace".into()], None));
        }
        let packages: BTreeSet<&String> = self.packages.iter().chain(self.tests.keys()).collect();
        if packages.is_empty() {
            return None;
        }
        let args = packages
            .into_iter()
            .flat_map(|package| ["--package".into(), package.clone()])
            .collect();
        if self.tests.is_empty() {
            return Some((args, None));
        }
        let whole = self
            .packages
            .iter()
            .map(|package| format!("package(={package})"));
        let parts = self.tests.iter().map(|(package, filters)| {
            let filters: Vec<_> = filters.iter().map(|filter| format!("({filter})")).collect();
            format!("(package(={package}) & ({}))", filters.join(" | "))
        });
        Some((
            args,
            Some(whole.chain(parts).collect::<Vec<_>>().join(" | ")),
        ))
    }

    /// The same for the tests that failed last time.
    pub(crate) fn nextest_first(&self) -> Option<(Vec<String>, String)> {
        one_by_one(&self.first)
    }
}

/// Exactly these tests, named as nextest reports them: `package::binary$module::test`.
pub(crate) fn one_by_one(names: &[String]) -> Option<(Vec<String>, String)> {
    let mut packages = BTreeSet::new();
    let mut tests = Vec::new();
    for name in names {
        if let Some((package, rest)) = name.split_once("::")
            && let Some((_, test)) = rest.split_once('$')
        {
            packages.insert(package);
            tests.push(format!("(package(={package}) & test(={test}))"));
        }
    }
    let args = packages
        .into_iter()
        .flat_map(|package| ["--package".into(), package.into()])
        .collect();
    (!tests.is_empty()).then(|| (args, tests.join(" | ")))
}

fn fixture<'a>(map: &Map, path: &'a str) -> Option<&'a str> {
    let rest = path
        .strip_prefix(map.cases.fixtures.trim_end_matches('/'))?
        .strip_prefix('/')?;
    rest.split('/').next()
}

fn named_cases<'a>(change: &'a Change, names: &'a [String]) -> impl Iterator<Item = String> + 'a {
    let cases = change
        .cases
        .iter()
        .filter(|case| names.iter().any(|name| case_in(&case.name, name)));
    cases.map(|case| case.name.clone())
}

/// A name in the map that stands for nothing would quietly leave a gap.
fn check_names(change: &Change) -> Result<()> {
    let packages = change.map.uses.values().flatten();
    let packages = packages.chain(
        change
            .map
            .entries
            .iter()
            .flat_map(|e| e.packages.iter().chain(e.tests.keys())),
    );
    for name in packages {
        if change.packages.get(name).is_none() {
            let known = change.packages.iter().map(|p| p.name.as_str());
            return Err(Error::refused(format!(
                "{MAP} names the package {name}, which isn't there.{}",
                did_you_mean(name, known)
            )));
        }
    }
    let cases = change
        .map
        .uses
        .keys()
        .filter(|name| *name != EVERY)
        .chain(change.map.entries.iter().flat_map(|e| &e.cases));
    for name in cases {
        if !change.cases.iter().any(|case| case_in(&case.name, name)) {
            let known = change.cases.iter().map(|c| c.name.as_str());
            return Err(Error::refused(format!(
                "{MAP} names the case {name}, which isn't there.{}",
                did_you_mean(name, known)
            )));
        }
    }
    Ok(())
}

/// The first few, and how many more there are.
fn short<S: AsRef<str>>(names: &[S]) -> String {
    match names {
        [a, b, c, rest @ ..] if !rest.is_empty() => {
            format!(
                "{}, {}, {} and {} more",
                a.as_ref(),
                b.as_ref(),
                c.as_ref(),
                rest.len()
            )
        }
        names => listed(names),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packages::tests::sample;

    const SAMPLE_MAP: &str = r#"
        schema = 1
        [uses]
        explorer = ["c"]
        [[map]]
        files = ["crates/b/look/**"]
        why = "colors"
        compiled = false
        reload = true
        cases = ["explorer"]
        [[map]]
        files = ["crates/a/schema.json"]
        why = "the schema"
        packages = ["d"]
        [[map]]
        files = ["nix/**"]
        why = "modules"
        tests = { b = "test(nix)" }
        [[map]]
        files = ["docs/**"]
        why = "text for people"
    "#;

    fn cases() -> Vec<Case> {
        [
            ("explorer.persistence", Some("temporary-home")),
            ("explorer.open", None),
            ("greeter.sign-in", None),
        ]
        .map(|(name, fixture)| Case {
            name: name.into(),
            fixture: fixture.map(Into::into),
        })
        .into()
    }

    fn plan_for(files: &[&str]) -> Plan {
        plan_with(files, &Map::read(SAMPLE_MAP).unwrap(), &[]).unwrap()
    }

    fn plan_with(files: &[&str], map: &Map, failed: &[String]) -> Result<Plan> {
        let files: Vec<_> = files.iter().map(|f| f.to_string()).collect();
        plan(&Change {
            everything: None,
            files: &files,
            packages: &sample(),
            map,
            cases: &cases(),
            locks: (
                Some("[[package]]\nname = \"serde\"\nversion = \"0.0.9\"\n".into()),
                Some("[[package]]\nname = \"serde\"\nversion = \"0.1.0\"\n".into()),
            ),
            case: None,
            failed,
        })
    }

    fn set(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn code_runs_the_tests_of_all_its_users() {
        let plan = plan_for(&["crates/a/src/lib.rs"]);
        assert_eq!(plan.packages, set(&["a", "b", "c"]));
        // `greeter.sign-in` isn't in `uses`, so nobody knows that it isn't affected.
        assert_eq!(
            plan.cases,
            set(&["explorer.open", "explorer.persistence", "greeter.sign-in"])
        );
        assert!(!plan.everything && !plan.reload);
        assert!(
            plan.why[0].contains("tests of a and of b and c, which use it"),
            "{:?}",
            plan.why
        );
        assert_eq!(plan_for(&["crates/d/src/lib.rs"]).packages, set(&["d"]));
    }

    #[test]
    fn a_color_compiles_nothing() {
        let plan = plan_for(&["crates/b/look/colors.toml"]);
        assert!(plan.reload && plan.packages.is_empty() && plan.nextest().is_none());
        assert_eq!(plan.cases, set(&["explorer.open", "explorer.persistence"]));
        // Together with code it is an ordinary change.
        let plan = plan_for(&["crates/b/look/colors.toml", "crates/b/src/lib.rs"]);
        assert!(!plan.reload);
        assert_eq!(plan.packages, set(&["b", "c"]));
    }

    #[test]
    fn what_cargo_cannot_see_is_on_the_map() {
        // The file is in `a`, so Cargo's view counts, and `d` is added by the map.
        assert_eq!(
            plan_for(&["crates/a/schema.json"]).packages,
            set(&["a", "b", "c", "d"])
        );
        let plan = plan_for(&["nix/module.nix"]);
        assert_eq!(plan.packages, set(&[]));
        let (args, filter) = plan.nextest().unwrap();
        assert_eq!(args, ["--package", "b"]);
        assert_eq!(filter.as_deref(), Some("(package(=b) & ((test(nix))))"));
        let plan = plan_for(&["docs/x.md"]);
        assert!(plan.nextest().is_none() && plan.cases.is_empty());
        assert!(plan.why[0].contains("nothing to run"));
    }

    #[test]
    fn anything_unknown_runs_everything() {
        for path in [
            "assets/new.svg",
            "Cargo.toml",
            "tests/map.toml",
            "rust-toolchain.toml",
            "flake.lock",
        ] {
            let plan = plan_for(&[path, "docs/x.md"]);
            assert!(plan.everything, "{path}");
            assert_eq!(plan.cases.len(), 3);
            assert_eq!(plan.nextest(), Some((vec!["--workspace".into()], None)));
        }
    }

    #[test]
    fn locks_cases_and_fixtures_reach_their_users() {
        assert_eq!(plan_for(&["Cargo.lock"]).packages, set(&["d"]));
        assert_eq!(
            plan_for(&["tests/cases/explorer/open.toml"]).cases,
            set(&["explorer.open"])
        );
        let plan = plan_for(&["tests/fixtures/temporary-home/home/notes.txt"]);
        assert_eq!(plan.cases, set(&["explorer.persistence"]));
        assert_eq!(
            plan_for(&["tests/cases/explorer/deleted.toml"]).cases,
            set(&[])
        );
    }

    #[test]
    fn what_failed_goes_first_and_changes_no_key() {
        let map = Map::read(SAMPLE_MAP).unwrap();
        let failed = [
            "a::a$tests::x".to_string(),
            "greeter.sign-in".into(),
            "gone::gone$y".into(),
            "gone.case".into(),
        ];
        let plan = plan_with(&["crates/d/src/lib.rs"], &map, &failed).unwrap();
        assert_eq!(plan.first, failed[..2]);
        assert!(plan.why[0].starts_with("Failed last time"));
        let (args, filter) = plan.nextest_first().unwrap();
        assert_eq!(args, ["--package", "a"]);
        assert_eq!(filter, "(package(=a) & test(=tests::x))");
    }

    #[test]
    fn a_map_with_gaps_is_refused() {
        for (text, says) in [
            ("schema = 1\n[uses]\nfiles = [\"cc\"]", "package cc"),
            ("schema = 1\n[uses]\n\"*\" = [\"cc\"]", "package cc"),
            ("schema = 1\n[uses]\nfile = [\"c\"]", "case file"),
        ] {
            let error = plan_with(&["docs/x"], &Map::read(text).unwrap(), &[])
                .unwrap_err()
                .to_string();
            assert!(error.contains(says), "{error}");
        }
    }
}
