//! What has changed in nixpkgs, by what the people who changed it wrote.
//!
//! nixpkgs describes each change in one line: `curl: 8.17.0 -> 8.18.0`. All the lines of a week are some hundred kilobytes,
//! and the list of everything that is in a version is eleven megabytes. So a check reads the lines, and only somebody who
//! wants the new versions gets the list. A few things have no line of their own. They show once the list is there.

use super::fixes::{Fixes, change_of, names_of};
use super::world::Commit;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// The changes from one commit of nixpkgs to another.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub(super) struct Read {
    pub from: String,
    pub to: String,
    /// When `to` was made, in seconds since 1970.
    pub time: Option<i64>,
    /// All of them were read. If they are too many, only the time was asked for.
    pub whole: bool,
    pub news: News,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub(super) struct News {
    pub fixes: Fixes,
    /// By the name of the package: which version came after which.
    steps: BTreeMap<String, BTreeMap<String, String>>,
}

impl News {
    pub fn read(commits: &[Commit]) -> News {
        let mut news = News::default();
        news.add(commits);
        news
    }

    /// Goes on with what was written after that.
    pub fn add(&mut self, commits: &[Commit]) {
        // Of a merge, the changes it brings are listed as well.
        let messages = commits.iter().filter(|commit| !commit.is_merge);
        let messages = messages.map(|commit| commit.message.as_str());
        self.fixes.add(messages.clone());
        for message in messages {
            let Some((names, from, to)) = step(message) else {
                continue;
            };
            for name in names {
                let steps = self.steps.entry(name).or_default();
                steps.insert(from.to_owned(), to.to_owned());
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// The version that a package has now, if it had this one before. The same one if nobody wrote about it.
    pub fn after<'a>(&'a self, name: &str, version: &'a str) -> &'a str {
        let name = name.rsplit('.').next().unwrap_or(name);
        let own = stem(name);
        let is_it = |other: &str| {
            other == name
                || stem(other) == own
                // `linux` 6.18.70 is `linux_6_18`.
                || other.strip_prefix(name).is_some_and(|rest| {
                    rest.strip_prefix('_')
                        .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
                })
        };
        // Everything that can be it begins with the same letters.
        let some = self.steps.range(own.to_owned()..);
        let some = some.take_while(|(other, _)| other.starts_with(own));
        let steps: Vec<_> = some.filter(|(other, _)| is_it(other)).collect();
        let (mut version, mut seen) = (version, BTreeSet::new());
        while seen.insert(version)
            && let Some(next) = steps.iter().find_map(|(_, steps)| steps.get(version))
        {
            version = next;
        }
        version
    }

    /// Whether somebody wrote that a package has this version now.
    pub fn leads_to(&self, name: &str, version: &str) -> bool {
        let steps = self.steps.get(name);
        steps.is_some_and(|steps| steps.values().any(|to| to == version))
    }
}

/// The name without what only says which flavor or series it is: `thunderbird-latest` and `firefox-esr-153` are what is
/// installed as `thunderbird` and `firefox-esr`. The version before has to fit, too, so nothing is mixed up.
fn stem(name: &str) -> &str {
    let mut name = name;
    loop {
        let shorter = ["-unwrapped", "-latest", "-gtk", "-qt"]
            .iter()
            .find_map(|end| name.strip_suffix(end))
            .or_else(|| {
                let (rest, last) = name.rsplit_once('-')?;
                let number = !last.is_empty() && last.bytes().all(|b| b.is_ascii_digit());
                number.then_some(rest)
            });
        match shorter.filter(|shorter| !shorter.is_empty()) {
            Some(shorter) => name = shorter,
            None => return name,
        }
    }
}

/// `curl: 8.17.0 -> 8.18.0`, for one or more packages.
fn step(message: &str) -> Option<(Vec<String>, &str, &str)> {
    let (names, change) = change_of(message)?;
    let (from, to) = ["->", "→"]
        .iter()
        .find_map(|arrow| change.split_once(arrow))?;
    let from = from.split_whitespace().last()?;
    let to = to.split_whitespace().next()?.trim_end_matches([',', ';']);
    let is_version = |text: &str| {
        text.len() <= 60
            && text.starts_with(|c: char| c.is_ascii_alphanumeric())
            && text.contains(|c: char| c.is_ascii_digit())
    };
    let names = names_of(names);
    (is_version(from) && is_version(to) && from != to && !names.is_empty())
        .then_some((names, from, to))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn news(messages: &[&str]) -> News {
        let commit = |message: &&str| Commit {
            message: message.to_string(),
            ..Commit::default()
        };
        News::read(&messages.iter().map(commit).collect::<Vec<_>>())
    }

    /// Messages from nixpkgs, as they are.
    #[test]
    fn versions_are_followed_step_by_step() {
        let news = news(&[
            "linux_6_18: 6.18.69 -> 6.18.70",
            "linux_6_18: 6.18.68 -> 6.18.69",
            "linux_6_12: 6.12.121 -> 6.12.122",
            "thunderbird-latest-unwrapped: 161.0 -> 162.0",
            "thunderbird-153-unwrapped: 153.7.0esr -> 153.9.0esr",
            "firefox-esr-153-unwrapped: 153.8.0esr -> 153.9.0esr",
            "transmission_4: 4.1.4 -> 4.1.5",
            "syncthingtray: 2.1.7 → 2.1.10 (#602766)",
            "chromium,chromedriver: 159.0.8154.107 -> 159.0.8154.112\n\nMore",
            "[Backport release-26.11] docker: 29.10.1 -> 29.10.2",
            "Revert \"gimp: 3.0 -> 3.2\"",
            "around: 1 -> 2",
            "around: 2 -> 1",
            "nixos/foo: 1 -> 2",
            "hello: init at 2.12",
            ": 1 -> 2",
            "x: -> ",
        ]);
        assert_eq!(news.after("linux", "6.18.68"), "6.18.70");
        assert_eq!(news.after("linux", "6.12.121"), "6.12.122");
        assert_eq!(news.after("linux", "7.3.9"), "7.3.9");
        assert_eq!(news.after("thunderbird", "161.0"), "162.0");
        assert_eq!(news.after("firefox-esr", "153.8.0esr"), "153.9.0esr");
        assert_eq!(news.after("transmission_4-gtk", "4.1.4"), "4.1.5");
        assert_eq!(
            news.after("chromedriver", "159.0.8154.107"),
            "159.0.8154.112"
        );
        assert_eq!(news.after("docker", "29.10.1"), "29.10.2");
        assert_eq!(news.after("syncthing", "2.1.7"), "2.1.7", "another app");
        assert_eq!(news.after("gimp", "3.0"), "3.0");
        assert_eq!(news.after("around", "1"), "1");
        assert!(news.leads_to("chromium", "159.0.8154.112"));
    }
}
