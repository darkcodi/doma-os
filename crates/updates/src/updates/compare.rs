//! What an update changes, as lines for the owner.

use super::news::News;
use super::parts::{Inside, PARTS, Part};
use crate::Catalog;
use doma_bus::types::Update;
use std::collections::BTreeSet;

/// Two versions of the package set, and what is installed.
pub(super) struct Sides<'a> {
    /// `None` if nobody knows what was in the earlier one. Then the running system says it.
    pub old: Option<&'a Catalog>,
    /// Everything that is in the later one. `None` if nobody has downloaded that. Then it is known what people wrote.
    pub new: Option<&'a Catalog>,
    pub news: &'a News,
    /// The apps of all computers, by their names in nixpkgs.
    pub apps: &'a [String],
    pub running: &'a Inside,
}

/// Apps that let strangers' content in. Their makers publish every known hole they close together with a new main
/// version, so that one always is a security fix, even if the message in nixpkgs says nothing.
const FACING_STRANGERS: [&str; 10] = [
    "firefox",
    "firefox-esr",
    "librewolf",
    "thunderbird",
    "chromium",
    "ungoogled-chromium",
    "google-chrome",
    "brave",
    "microsoft-edge",
    "vivaldi",
];

fn main_version(version: &str) -> &str {
    version.split('.').next().unwrap_or(version)
}

impl Sides<'_> {
    /// Newer versions of what is installed. Nothing in here is tested yet.
    pub fn list(&self) -> Vec<Update> {
        let mut list: Vec<Update> = Vec::new();
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        for app in self.apps {
            if seen.insert(app) {
                list.extend(self.line(app, app, &self.title(app)));
            }
        }
        for part in PARTS {
            let Some(name) = self.installed(part) else {
                continue;
            };
            if seen.insert(name) {
                list.extend(self.line(name, part.package, part.title));
            }
        }
        // Everything else in the system only counts if it closes a hole.
        let others: Vec<&str> = self
            .news
            .fixes
            .names()
            .filter(|name| self.running.has(name) && !seen.contains(name))
            .filter(|name| !PARTS.iter().any(|part| part.package == *name))
            .collect();
        for name in others {
            list.extend(self.line(name, name, &self.title(name)));
        }
        list
    }

    fn title(&self, name: &str) -> String {
        match self.new.or(self.old) {
            Some(catalog) => catalog.title(name),
            None => doma_profile::app_title(name),
        }
    }

    /// The version that something had before. `name` is the one in nixpkgs, `package` the one in the store.
    fn before(&self, name: &str, package: &str) -> Option<&str> {
        if let Some(old) = self.old {
            return old.version(name);
        }
        // The store can have several, and pieces of one that look like others: `foot-1.28.0-themes`. If people wrote what
        // comes after one of them, that is the one.
        let mut all = self.running.versions(package);
        all.find(|version| self.news.after(name, version) != *version)
            .or(self.running.version(package))
    }

    /// The version that something has now, if it had this one before.
    fn after<'b>(&'b self, name: &str, before: &'b str) -> Option<&'b str> {
        match self.new {
            Some(new) => new.version(name),
            None => Some(self.news.after(name, before)),
        }
    }

    /// Whether something has this version now.
    fn is_now(&self, name: &str, version: &str) -> bool {
        match self.new {
            Some(new) => new.version(name) == Some(version),
            None => self.news.leads_to(name, version),
        }
    }

    /// Which of a part's names in nixpkgs is the one that runs.
    fn installed(&self, part: &Part) -> Option<&'static str> {
        if !self.running.has(part.package) {
            return None;
        }
        let runs = |name: &&&str| {
            let version = self.old.and_then(|old| old.version(name));
            version.is_some_and(|version| self.running.has_version(part.package, version))
        };
        let name = part.names.iter().find(runs).or(part.names.first())?;
        Some(name)
    }

    /// `name` is the one in nixpkgs, `package` the one in the store.
    fn line(&self, name: &str, package: &str, title: &str) -> Option<Update> {
        let from = self.before(name, package)?;
        // The store writes some versions in another way than nixpkgs, so by themselves the two can't be compared.
        let only_seen = self.old.is_none() && !self.news.is_empty();
        let to = match only_seen && self.news.after(name, from) == from {
            true => from,
            false => self.after(name, from)?,
        };
        let fix = self.news.fixes.of(name, to).or_else(|| {
            // Chrome is Chromium with the maker's name on it, and gets the same fixes under the same number.
            let same = name == "google-chrome" && self.is_now("chromium", to) && from != to;
            self.news.fixes.of("chromium", to).filter(|_| same)
        });
        if from == to && fix.is_none() {
            return None;
        }
        let known = FACING_STRANGERS.contains(&name) && main_version(from) != main_version(to);
        Some(Update {
            name: name.into(),
            title: title.into(),
            from: from.into(),
            to: to.into(),
            security: fix.is_some() || known,
            tested: false,
            elsewhere: false,
            download: None,
            text: match fix {
                Some(fix) => Some(fix.text()),
                None if known => Some("Comes with security fixes.".into()),
                None => None,
            },
        })
    }
}

/// Security fixes first. Everything else stays in the order it came in.
pub(super) fn arrange(list: &mut [Update]) {
    list.sort_by_key(|update| !update.security);
}
