//! The binary control file and Debian version order, including epochs, revisions and tildes.
//! See https://www.debian.org/doc/debian-policy/ch-controlfields.html#version

use crate::sources::{ARCH, Repo};
use crate::{App, digest, part};
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};

fn numbers(s: &[u8]) -> (&[u8], &[u8]) {
    let digits = s.iter().take_while(|b| b.is_ascii_digit()).count();
    let zeros = s[..digits].iter().take_while(|b| **b == b'0').count();
    (&s[zeros..digits], &s[digits..])
}

fn compare_part(mut left: &[u8], mut right: &[u8]) -> Ordering {
    let rank = |s: &[u8]| -> i32 {
        match s.first() {
            Some(b'~') => -1,
            None | Some(b'0'..=b'9') => 0,
            Some(c) if c.is_ascii_alphabetic() => *c as i32,
            Some(c) => *c as i32 + 256,
        }
    };
    while !left.is_empty() || !right.is_empty() {
        let l = rank(left);
        let r = rank(right);
        if l != r {
            return l.cmp(&r);
        }
        if l == 0 {
            let (a, rest) = numbers(left);
            let (b, other) = numbers(right);
            let order = a.len().cmp(&b.len()).then_with(|| a.cmp(b));
            if order != Ordering::Equal {
                return order;
            }
            (left, right) = (rest, other);
        } else {
            left = &left[1..];
            right = &right[1..];
        }
    }
    Ordering::Equal
}

pub(crate) fn compare(a: &str, b: &str) -> Ordering {
    fn split(s: &str) -> [&[u8]; 3] {
        let (epoch, rest) = s.split_once(':').unwrap_or(("0", s));
        let (version, revision) = rest.rsplit_once('-').unwrap_or((rest, "0"));
        [epoch.as_bytes(), version.as_bytes(), revision.as_bytes()]
    }
    split(a)
        .into_iter()
        .zip(split(b))
        .map(|(a, b)| compare_part(a, b))
        .find(|order| *order != Ordering::Equal)
        .unwrap_or(Ordering::Equal)
}

/// True if `a` is a newer Debian version than `b`.
pub fn newer(a: &str, b: &str) -> bool {
    compare(a, b).is_gt()
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Package {
    pub name: String,
    pub version: String,
    pub summary: String,
    pub website: String,
    pub size: u64,
    pub sha256: String,
    pub url: String,
    pub depends: String,
    pub provides: String,
}

pub(crate) type Archive = BTreeMap<String, Package>;

fn filename(path: &str) -> bool {
    path.ends_with(".deb")
        && path.len() <= 2048
        && path.split('/').all(|word| {
            !word.is_empty()
                && !word.starts_with('.')
                && word
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_.-+~:".contains(&c))
        })
}

fn package(repo: &Repo, paragraph: &str) -> Option<Package> {
    if paragraph.len() > (256 << 10) {
        return None;
    }
    let mut app = Package::default();
    let mut continuation: Option<&mut String> = None;
    let mut arch = "";
    let mut file = "";
    for line in paragraph.lines() {
        if line.starts_with([' ', '\t']) {
            if let Some(field) = &mut continuation {
                let value: &mut String = field;
                value.push(' ');
                value.push_str(line.trim());
            }
            continue;
        }
        continuation = None;
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match key {
            "Package" => app.name = value.to_owned(),
            "Version" => app.version = value.to_owned(),
            "Architecture" => arch = value,
            "Description" => {
                app.summary = value
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(480)
                    .collect()
            }
            "Homepage" if value.starts_with("https://") && value.len() <= 2048 => {
                app.website = value.to_owned()
            }
            "Size" => app.size = value.parse().ok()?,
            "SHA256" => app.sha256 = value.to_ascii_lowercase(),
            "Filename" => file = value.strip_prefix("./").unwrap_or(value),
            "Pre-Depends" | "Depends" => {
                if !app.depends.is_empty() {
                    app.depends.push(',');
                }
                app.depends.push_str(value);
                continuation = Some(&mut app.depends);
            }
            "Provides" => {
                app.provides = value.to_owned();
                continuation = Some(&mut app.provides);
            }
            _ => {}
        }
    }
    if !part(&app.name)
        || app.name.starts_with('-')
        || app.version.is_empty()
        || app.version.len() > 256
        || !app
            .version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".+:~-".contains(&b))
        || !matches!(arch, ARCH | "all")
        || !filename(file)
        || !digest(&app.sha256)
        || !(1..=8 << 30).contains(&app.size)
    {
        return None;
    }
    app.url = format!("{}{file}", repo.base);
    Some(app)
}

pub(crate) fn include(list: &mut Archive, repo: &Repo, text: &str) {
    let normalized;
    let text = if text.contains('\r') {
        normalized = text.replace("\r\n", "\n");
        &normalized
    } else {
        text
    };
    for item in text.split("\n\n").filter_map(|p| package(repo, p)) {
        if list
            .get(&item.name)
            .is_none_or(|old| newer(&item.version, &old.version))
        {
            list.insert(item.name.clone(), item);
        }
    }
}

/// The main archive also has libraries and development files. Debian's signed AppStream
/// list says which packages have windows, and what their names are on the desktop.
pub(crate) fn desktop_names(text: &str) -> HashMap<&str, &str> {
    text.split("\n---\n")
        .filter_map(|entry| {
            let field = |prefix: &str| entry.lines().find_map(|l| l.strip_prefix(prefix));
            if field("Type: ")? != "desktop-application" {
                return None;
            }
            let package = field("Package: ")?;
            let name = entry
                .split_once("\nName:\n")
                .and_then(|(_, names)| {
                    names
                        .lines()
                        .take_while(|line| line.starts_with(' '))
                        .find_map(|l| l.strip_prefix("  C: "))
                })
                .map(|s| s.trim_matches(['\'', '"']))
                .filter(|s| !s.is_empty() && s.len() <= 200)
                .unwrap_or(package);
            Some((package, name))
        })
        .collect()
}

impl Package {
    pub(crate) fn app(&self, repo: &Repo, desktop: Option<&str>) -> App {
        let title = if let Some(name) = desktop {
            name.to_owned()
        } else {
            self.name
                .split('-')
                .filter_map(|word| {
                    let (first, end) = word.split_at_checked(1)?;
                    Some(format!("{}{end}", first.to_ascii_uppercase()))
                })
                .collect::<Vec<_>>()
                .join(" ")
        };
        App {
            id: repo.app_id(&self.name),
            package: self.name.clone(),
            title,
            summary: self.summary.clone(),
            version: self.version.clone(),
            source: repo.label.clone(),
            website: self.website.clone(),
            size: self.size,
            unfree: repo.unfree,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_order_is_debians_including_epochs_and_backports() {
        for (new, old) in [
            ("1:0.1", "99"),
            ("0.10", "0.9"),
            ("1~rc2", "1~rc1"),
            ("1", "1~rc1"),
            ("1.0-3+b4", "1.0-3+b3"),
            ("2.0-1", "2.0-1~bpo13"),
            ("1+foo", "1foo"),
            ("2", "1.0+git"),
        ] {
            assert!(newer(new, old), "{new} {old}");
            assert!(!newer(old, new));
        }
        assert!(!newer("0:1.00-0", "1.0"));
    }

    #[test]
    fn index_keeps_the_latest_local_packages_and_safe_filenames() {
        let record = format!(
            "Package: some-app\nArchitecture: all\nVersion: 10\nFilename: pool/a+b_1~0.deb\nSize: 24\nSHA256: {}\nDepends: a,\n b\nPre-Depends: c\nDescription: Preview\n line two\n",
            "ab".repeat(32)
        );
        let repo = Repo::debian();
        let mut list = Archive::new();
        include(
            &mut list,
            &repo,
            &format!("{record}\n{}", record.replace("Version: 10", "Version: 9")),
        );
        let one = &list["some-app"];
        assert_eq!(one.version, "10");
        assert_eq!(one.depends, "a, b,c");
        assert_eq!(one.summary, "Preview");
        for bad in [
            record.replace("all", "sparc64"),
            record.replace("pool", "../bad"),
            record.replace("pool", "https://bad"),
            record.replace("pool", "%2e%2e"),
            record.replace("SHA256", "MD5sum"),
        ] {
            assert!(package(&repo, &bad).is_none());
        }
        let names = desktop_names(
            "---\nType: desktop-application\nPackage: some-app\nName:\n  fr: Test\n  C: Preview\n---\nType: addon\nPackage: add-on\n",
        );
        assert_eq!(names.get("some-app"), Some(&"Preview"));
        assert_eq!(names.len(), 1);
    }
}
