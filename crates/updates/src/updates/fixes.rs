//! Which packages got a security fix, by what the people who made the change wrote about it.
//!
//! nixpkgs describes each change in one line that begins with the package: `curl: 8.17.0 -> 8.18.0`. A change that closes a
//! security hole names it, by its number in one of the public lists.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// The security fixes of one package.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fix {
    /// The holes that are closed, by their numbers.
    pub holes: BTreeSet<String>,
}

impl Fix {
    /// What it means, in plain words.
    pub fn text(&self) -> String {
        match self.holes.len() {
            0 => "Comes with security fixes.".into(),
            1 => "Closes a known security hole.".into(),
            n => format!("Closes {n} known security holes."),
        }
    }
}

/// Fixes by the name of the package, as the messages write it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fixes(BTreeMap<String, Fix>);

impl Fixes {
    /// Reads the messages of all commits between two versions of nixpkgs.
    pub fn read<'a>(messages: impl IntoIterator<Item = &'a str>) -> Fixes {
        let mut fixes = Fixes::default();
        fixes.add(messages);
        fixes
    }

    pub(super) fn add<'a>(&mut self, messages: impl IntoIterator<Item = &'a str>) {
        for message in messages {
            let Some((names, holes)) = fix(message) else {
                continue;
            };
            for name in names {
                self.0.entry(name).or_default().holes.extend(holes.clone());
            }
        }
    }

    /// The fix for a package, by its name in nixpkgs and the version it has afterwards. `openssl` 3.5.9 also is
    /// `openssl_3_5`, and `linux` 6.18.70 is `linux_6_18`.
    pub fn of(&self, name: &str, version: &str) -> Option<Fix> {
        let name = name.rsplit('.').next().unwrap_or(name);
        let mut found: Option<Fix> = None;
        let mut take = |fix: &Fix| {
            let all = found.get_or_insert_default();
            all.holes.extend(fix.holes.iter().cloned());
        };
        if let Some(fix) = self.0.get(name) {
            take(fix);
        }
        let version = version.replace('.', "_");
        for (other, fix) in self.0.range(format!("{name}_")..) {
            let Some(series) = other
                .strip_prefix(name)
                .and_then(|rest| rest.strip_prefix('_'))
            else {
                break;
            };
            let same = version.strip_prefix(series);
            if same.is_some_and(|rest| rest.is_empty() || rest.starts_with('_')) {
                take(fix);
            }
        }
        found
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(String::as_str)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// What stands before and after the colon of a message, if it is about a package.
pub(super) fn change_of(message: &str) -> Option<(&str, &str)> {
    let subject = message.lines().next()?.trim();
    // `[Backport release-26.11] curl: …`
    let subject = match subject.strip_prefix('[') {
        Some(rest) => rest.split_once(']')?.1.trim_start(),
        None => subject,
    };
    let (names, change) = subject.split_once(':')?;
    let is_package = !names.starts_with("Revert") && !names.contains("nixos/");
    is_package.then_some((names, change.trim()))
}

/// The names of the packages in front of the colon.
pub(super) fn names_of(names: &str) -> Vec<String> {
    spelled_out(names)
        .iter()
        .map(|name| name.trim().rsplit('.').next().unwrap_or_default())
        .map(|name| name.strip_suffix("-unwrapped").unwrap_or(name).to_owned())
        .filter(|name| !name.is_empty() && !name.contains([' ', '/']))
        .collect()
}

/// The packages and holes of one message, if it is about a fix.
fn fix(message: &str) -> Option<(Vec<String>, BTreeSet<String>)> {
    let (names, change) = change_of(message)?;
    let change = change.to_ascii_lowercase();
    // Saying that a hole is there doesn't close it, and neither does cleaning up after a fix.
    let other = ["known", "insecure", "obsolete", "revert"];
    if other.iter().any(|word| change.contains(word))
        || ["remove", "drop"]
            .iter()
            .any(|word| change.starts_with(word))
    {
        return None;
    }
    let holes = holes(message);
    let lower = message.to_ascii_lowercase();
    let said = [
        "security fix",
        "security release",
        "security update",
        "security/advisories",
        "vulnerabilit",
    ];
    if holes.is_empty() && !said.iter().any(|words| lower.contains(words)) {
        return None;
    }
    let names = names_of(names);
    (!names.is_empty()).then_some((names, holes))
}

/// `CVE-2026-1234` and `GHSA-xxxx-xxxx-xxxx`.
fn holes(message: &str) -> BTreeSet<String> {
    let words = message.split(|c: char| !c.is_ascii_alphanumeric() && c != '-');
    let is_hole = |word: &&str| {
        let mut parts = word.split('-');
        let digits = |part: Option<&str>, least: usize| {
            part.is_some_and(|p| p.len() >= least && p.bytes().all(|b| b.is_ascii_digit()))
        };
        match parts.next().map(str::to_ascii_uppercase).as_deref() {
            Some("CVE") => digits(parts.next(), 4) && digits(parts.next(), 4),
            Some("GHSA") => parts.clone().count() == 3 && parts.all(|part| part.len() == 4),
            _ => false,
        }
    };
    let mut found: BTreeSet<String> = BTreeSet::new();
    for word in words.filter(is_hole) {
        // `CVE-2026-152809` is also a part of `CVE-2026-152809-2.patch`.
        let word: Vec<&str> = word.split('-').take(4).collect();
        let parts = if word[0].eq_ignore_ascii_case("cve") {
            3
        } else {
            4
        };
        found.insert(word[..parts].join("-").to_ascii_uppercase());
    }
    // The same hole can be in both lists, and the message names it twice. Then the first list counts.
    if found.iter().any(|hole| hole.starts_with("CVE")) {
        found.retain(|hole| hole.starts_with("CVE"));
    }
    found
}

/// `chromium,chromedriver` and `corretto{11,17}` as single names.
fn spelled_out(names: &str) -> Vec<String> {
    let mut depth = 0;
    let between = |c: char| {
        match c {
            '{' => depth += 1,
            '}' => depth -= 1,
            _ => {}
        }
        c == ',' && depth == 0
    };
    let parts: Vec<&str> = names.split(between).take(100).collect();
    let mut all = Vec::new();
    for part in parts {
        let braces = part
            .split_once('{')
            .and_then(|(before, rest)| Some((before, rest.split_once('}')?)));
        match braces {
            Some((before, (choices, after))) => {
                all.extend(
                    choices
                        .split(',')
                        .map(|choice| format!("{before}{}{after}", choice.trim())),
                );
            }
            None => all.push(part.to_owned()),
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(messages: &[&str]) -> Fixes {
        Fixes::read(messages.iter().copied())
    }

    fn holes_of(fixes: &Fixes, name: &str, version: &str) -> Option<usize> {
        fixes.of(name, version).map(|fix| fix.holes.len())
    }

    /// Messages from nixpkgs, as they are.
    #[test]
    fn a_fix_is_recognized_however_it_is_written() {
        let fixes = read(&[
            "wpa_supplicant: add patches for CVE-2026-151535\n\nhttps://tracker.security.nixos.org/issues/NIXPKGS-2026-3990",
            "pretix: 2026.10.1 -> 2026.10.2\n\nFixes: CVE-2026-154258, CVE-2026-154256, CVE-2026-154257, CVE-2026-154259",
            "neovim-unwrapped: apply CVE-2026-152809.patch",
            "chromium,chromedriver: 159.0.8154.107 -> 159.0.8154.112\n\nThis update includes 2 security fixes.\n\nCVEs:\nCVE-2026-155242 CVE-2026-155243",
            "corretto{11,17,21,25}: update for CVE-2026-114938",
            "umami: patch for GHSA-vhf9-rcmp-v5fc/CVE-2026-138445",
            "[Backport release-26.11] python3Packages.django_6_0: 6.0.10 -> 6.0.11\n\nCVE-2026-1111",
            "openssl_4_1: 4.1.0 -> 4.1.1\n\ncve-2026-2222",
            "linux_6_18: 6.18.69 -> 6.18.70\n\nCVE-2026-3333",
            "gdm: 51.0 -> 51.2\n\nThis is a security release.",
        ]);
        assert_eq!(holes_of(&fixes, "wpa_supplicant", "2.12"), Some(1));
        assert_eq!(holes_of(&fixes, "pretix", "2026.10.2"), Some(4));
        assert_eq!(holes_of(&fixes, "neovim", "0.12"), Some(1));
        assert_eq!(holes_of(&fixes, "chromium", "159"), Some(2));
        assert_eq!(holes_of(&fixes, "chromedriver", "159"), Some(2));
        assert_eq!(holes_of(&fixes, "corretto21", "21"), Some(1));
        assert_eq!(holes_of(&fixes, "umami", "3"), Some(1));
        assert_eq!(
            holes_of(&fixes, "python313Packages.django_6_0", "6.0.11"),
            Some(1)
        );
        assert_eq!(holes_of(&fixes, "openssl", "4.1.1"), Some(1));
        assert_eq!(holes_of(&fixes, "openssl", "3.5.9"), None, "another series");
        assert_eq!(holes_of(&fixes, "linux", "6.18.70"), Some(1));
        assert_eq!(holes_of(&fixes, "linux", "6.1.8"), None);
        assert_eq!(holes_of(&fixes, "linux", "7.4"), None);
        assert_eq!(holes_of(&fixes, "gdm", "51.2"), Some(0));
        assert_eq!(
            fixes.of("gdm", "51.2").unwrap().text(),
            "Comes with security fixes."
        );
        assert_eq!(
            fixes.of("neovim", "1").unwrap().text(),
            "Closes a known security hole."
        );
        assert_eq!(
            fixes.of("pretix", "1").unwrap().text(),
            "Closes 4 known security holes."
        );
    }

    #[test]
    fn a_warning_is_no_fix() {
        let fixes = read(&[
            "koito: add known vulnerability CVE-2026-72591",
            "dgraph: mark as insecure per CVE-2026-142181",
            "rider: add CVE-2026-114938 to knownVulnerabilities",
            "linux-pam: remove obsolete patch for CVE-2025-6020",
            "nixos/security.wrappers: deny more env vars, CVE-2026-1234",
            "Revert \"curl: fix CVE-2026-1234\"",
            "zlib: drop patch for CVE-2026-9999",
            "firefox: 162.0.1 -> 162.0.2",
            "Merge staging-next into release-26.11",
            "",
            ":",
            "[",
            "CVE-2026-1234",
            "{: CVE-2026-1234",
            "a}{b: CVE-2026-1234",
        ]);
        for name in [
            "koito",
            "dgraph",
            "rider",
            "linux-pam",
            "curl",
            "zlib",
            "firefox",
        ] {
            assert_eq!(fixes.of(name, "1"), None, "{name}");
        }
        assert_eq!(
            holes("CVE-26-1 CVE-2026- GHSA-a CVE-2026-12x4 cve").len(),
            0
        );
        assert_eq!(holes("fix-CVE-2026-1234").len(), 0);
    }
}
