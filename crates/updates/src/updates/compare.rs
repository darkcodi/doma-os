//! What an update changes, as lines for the owner.

use super::fixes::Fixes;
use super::news::News;
use super::parts::{Inside, PARTS, Part};
use crate::Catalog;
use doma_bus::types::Update;
use std::collections::BTreeSet;

/// How the new versions are known.
pub(super) enum New<'a> {
    /// There is a list of everything.
    Listed(&'a Catalog),
    /// People wrote what they changed.
    Said(&'a News),
}

/// Two versions of the package set, and what is installed.
pub(super) struct Sides<'a> {
    /// `None` if nobody knows what was in the earlier one. Then the running system says it.
    pub old: Option<&'a Catalog>,
    pub new: New<'a>,
    /// The apps of all computers, by their names in nixpkgs.
    pub apps: &'a [String],
    pub running: &'a Inside,
    pub fixes: &'a Fixes,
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
        match (&self.new, self.old) {
            (New::Listed(catalog), _) => catalog.title(name),
            (New::Said(_), Some(catalog)) => catalog.title(name),
            (New::Said(_), None) => doma_profile::app_title(name),
        }
    }

    /// The version that something has now, if it had this one before.
    fn after(&self, name: &str, before: &str) -> Option<String> {
        match &self.new {
            New::Listed(catalog) => catalog.version(name).map(str::to_owned),
            New::Said(news) => Some(news.after(name, before).to_owned()),
        }
    }

    /// Whether something has this version now.
    fn is_now(&self, name: &str, version: &str) -> bool {
        match &self.new {
            New::Listed(catalog) => catalog.version(name) == Some(version),
            New::Said(news) => news.leads_to(name, version),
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
        let from = match self.old {
            Some(old) => old.version(name)?,
            None => self.running.version(package)?,
        };
        let to = &self.after(name, from)?;
        let fix = self.fixes.of(name, to).or_else(|| {
            // Chrome is Chromium with the maker's name on it, and gets the same fixes under the same number.
            let same = name == "google-chrome" && self.is_now("chromium", to) && from != to;
            self.fixes.of("chromium", to).filter(|_| same)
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
