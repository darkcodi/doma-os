//! What the list of versions doesn't say: which one ran until when, and which one the computer didn't start with.
//!
//! NixOS knows a number and a date for each generation. Going back in History, choosing an earlier version in the boot
//! menu, and giving up on one that doesn't start change neither of them. So "the version before this one" and "replaced
//! a week ago" can't be read from the list alone.
//!
//! `versions.json` in the helper's folder. Only programs that hold the lock for changes write it. Without it, or with a
//! damaged one, the numbers and dates of the list have to do.

use crate::change::write_whole;
use crate::error::Result;
use crate::generations::{self, Generation};
use crate::machine::{resolved, text};
use crate::places::Places;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Journal {
    /// The start of the computer in which this was written last, as the kernel names it.
    boot: String,
    /// By the number of the generation.
    versions: BTreeMap<u64, Version>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Version {
    /// Numbers are given again once the newest generations are gone. Then it is another system.
    system: PathBuf,
    /// When it was last seen running.
    #[serde(default)]
    ran: Option<Timestamp>,
    /// The version that ran when this one was made.
    #[serde(default)]
    before: Option<u64>,
    /// It was the one to start with, and the computer runs another one: it failed, or somebody chose in the boot menu.
    #[serde(default)]
    passed_over: bool,
}

impl Journal {
    pub fn read(places: &Places) -> Journal {
        let place = place(places);
        let Some(text) = text(&place) else {
            return Journal::default();
        };
        serde_json::from_str(&text).unwrap_or_else(|error| {
            tracing::warn!("{}: {error}", place.display());
            Journal::default()
        })
    }

    pub fn write(&self, places: &Places) -> Result<()> {
        write_whole(&place(places), self)
    }

    /// Notes what can be seen right now. Has to come before any change to the list.
    ///
    /// `boot` names this start of the computer. The first look after each start is the one that shows whether it began
    /// with the version it should have: until then, nobody has changed which one that is.
    pub fn look(&mut self, places: &Places, all: &[Generation], now: Timestamp, boot: &str) {
        self.versions.retain(|number, version| {
            all.iter()
                .any(|one| one.number == *number && one.system == version.system)
        });
        if let Some(running) = generations::running(places, all, &places.running) {
            self.of(all, running, |version| version.ran = Some(now));
        }
        let Some(booted) = resolved(&places.booted) else {
            return;
        };
        let started = |one: &Generation| resolved(&one.system).as_ref() == Some(&booted);
        if self.boot != boot {
            self.boot = boot.to_owned();
            let default = generations::default(places);
            let wanted = all.iter().find(|one| Some(one.number) == default);
            if let Some(wanted) = wanted.filter(|wanted| !started(wanted)) {
                self.of(all, wanted.number, |version| version.passed_over = true);
            }
        }
        for (number, version) in &mut self.versions {
            if all.iter().any(|one| one.number == *number && started(one)) {
                version.passed_over = false;
            }
        }
    }

    /// Notes a new version, and which one ran when it was made.
    pub fn made(&mut self, all: &[Generation], number: u64, before: Option<u64>) {
        self.of(all, number, |version| version.before = before);
    }

    fn of(&mut self, all: &[Generation], number: u64, change: impl FnOnce(&mut Version)) {
        if let Some(one) = all.iter().find(|one| one.number == number) {
            let version = self.versions.entry(number).or_default();
            version.system = one.system.clone();
            change(version);
        }
    }

    /// Until when a version ran, as far as anybody has seen it running.
    pub fn ran(&self, number: u64) -> Option<Timestamp> {
        self.versions.get(&number)?.ran
    }

    /// The version that ran when this one was made.
    pub fn before(&self, number: u64) -> Option<u64> {
        self.versions.get(&number)?.before
    }

    /// The one that ran until the version `running` took over.
    pub fn left_last(&self, running: Option<u64>) -> Option<u64> {
        self.versions
            .iter()
            .filter(|(number, version)| Some(**number) != running && version.ran.is_some())
            .max_by_key(|(_, version)| version.ran)
            .map(|(number, _)| *number)
    }

    pub fn was_passed_over(&self, number: u64) -> bool {
        self.versions
            .get(&number)
            .is_some_and(|version| version.passed_over)
    }
}

fn place(places: &Places) -> PathBuf {
    places.state.join("versions.json")
}
