//! Resolve required binary packages, never the publisher's setup instructions.
//! The two Debian archives supply dependencies first. Only the publisher of
//! the requested app may fill a gap, never another enabled repository.

use crate::packages::{Archive, Package, compare};
use crate::sources::ARCH;
use anyhow::{Result, bail, ensure};
use std::collections::{HashMap, HashSet};

fn requirement(text: &str) -> (&str, &str, &str) {
    let text = text.trim();
    let (name, constraint) = text.split_once('(').unwrap_or((text, ""));
    let (op, version) = if constraint.is_empty() {
        ("", "")
    } else if let Some(inner) = constraint.strip_suffix(')') {
        inner.trim().split_once(' ').unwrap_or(("?", ""))
    } else {
        ("?", "")
    };
    let name = name.trim();
    let name = match name.split_once(':') {
        Some((plain, ARCH | "native" | "any")) => plain,
        _ => name,
    };
    (name, op, version.trim())
}

fn satisfies(version: &str, op: &str, required: &str) -> bool {
    if op.is_empty() {
        return true;
    }
    if version.is_empty() || required.is_empty() {
        return false;
    }
    let order = compare(version, required);
    match op {
        ">=" => order.is_ge(),
        ">>" => order.is_gt(),
        "=" => order.is_eq(),
        "<<" => order.is_lt(),
        "<=" => order.is_le(),
        _ => false,
    }
}

struct Choices<'a> {
    list: &'a Archive,
    providers: HashMap<&'a str, Vec<(&'a Package, &'a str)>>,
}

impl<'a> Choices<'a> {
    fn new(list: &'a Archive) -> Self {
        let mut choices = Self {
            list,
            providers: HashMap::new(),
        };
        for package in list.values().filter(|p| !p.provides.is_empty()) {
            for item in package.provides.split(',') {
                let (name, op, version) = requirement(item);
                if matches!(op, "" | "=") {
                    choices
                        .providers
                        .entry(name)
                        .or_default()
                        .push((package, version));
                }
            }
        }
        choices
    }

    fn pick(&self, item: &str) -> Option<&'a Package> {
        let (name, op, required) = requirement(item);
        if let Some(package) = self.list.get(name)
            && satisfies(&package.version, op, required)
        {
            return Some(package);
        }
        self.providers
            .get(name)?
            .iter()
            .find_map(|&(package, version)| satisfies(version, op, required).then_some(package))
    }
}

pub(crate) fn plan<'a>(
    root: &'a Package,
    debian: &'a Archive,
    publisher: &'a Archive,
) -> Result<Vec<&'a Package>> {
    let archives = [Choices::new(debian), Choices::new(publisher)];
    let mut files = vec![root];
    let mut seen = HashSet::from([&root.name]);
    let mut at = 0;
    let mut size = root.size;
    while let Some(package) = files.get(at).copied() {
        at += 1;
        for group in package
            .depends
            .split(',')
            .filter(|item| !item.trim().is_empty())
        {
            let choices = archives
                .iter()
                .flat_map(|archive| group.split('|').filter_map(|item| archive.pick(item)));
            let mut first = None;
            let mut already = false;
            for choice in choices {
                if seen.contains(&choice.name) {
                    ensure!(
                        files
                            .iter()
                            .any(|f| f.name == choice.name && f.sha256 == choice.sha256),
                        "Two versions of {} are needed.",
                        choice.name
                    );
                    already = true;
                    break;
                }
                first.get_or_insert(choice);
            }
            if already {
                continue;
            }
            let Some(choice) = first else {
                bail!(
                    "{} needs {}, which couldn't be found.",
                    package.name,
                    group.trim().chars().take(160).collect::<String>()
                );
            };
            size += choice.size;
            ensure!(
                files.len() < 2048 && size <= 8 << 30,
                "This app needs too many files to download."
            );
            seen.insert(&choice.name);
            files.push(choice);
        }
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn package(name: &str, depends: &str) -> Package {
        Package {
            name: name.into(),
            depends: depends.into(),
            version: "3".into(),
            sha256: name.into(),
            ..Package::default()
        }
    }

    #[test]
    fn resolves_versions_alternatives_virtual_names_cycles_and_trust_boundaries() {
        let mut lib = package("library64", "second");
        lib.provides = "library (= 2.5), other".into();
        let debian = Archive::from([
            (lib.name.clone(), lib),
            ("second".into(), package("second", "library")),
        ]);
        let publisher = Archive::from([
            ("second".into(), package("second", "unknown")),
            ("own".into(), package("own", "second")),
        ]);
        let app = package("editor", "absent | library:any (>= 2.4), other, own");
        let files = plan(&app, &debian, &publisher).unwrap();
        assert_eq!(
            files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(),
            ["editor", "library64", "own", "second"]
        );
        for dependency in [
            "library (>> 2.5)",
            "other (= 3)",
            "absent",
            "second:riscv64",
            "second (?? 4)",
        ] {
            assert!(plan(&package("app", dependency), &debian, &publisher).is_err());
        }
    }
}
