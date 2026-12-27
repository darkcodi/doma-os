//! **Changes here count**: for all my computers, or only on this one. The same on every page that has the choice.

use crate::desk::{Desk, Reach};
use crate::page::Cx;
use doma_profile::{Change, Computers};

/// What a page changes, as a section of the profile: `appearance.wallpaper`, `services`, `shortcut`.
#[derive(Debug, Clone)]
pub struct Scope {
    keys: Vec<&'static str>,
    /// The page has many settings, and each of them can be only here.
    many: bool,
    /// The owner wants the next changes only here.
    here: bool,
}

impl Scope {
    /// For a page with one setting. If this computer has a value of its own for it, the page says so, and a change is for
    /// that.
    pub fn of_one(key: &'static str) -> Scope {
        Scope::of_these(&[key])
    }

    /// The same for a few settings that belong together: all of them are only here, or none.
    pub fn of_these(keys: &[&'static str]) -> Scope {
        Scope {
            keys: keys.to_vec(),
            many: false,
            here: false,
        }
    }

    /// For a page with many settings. The choice is about the next changes, and starts with all computers whenever Control Panel
    /// opens: one shortcut that is only here says nothing about the next one. Each setting that is only here says so itself.
    pub fn of_many(section: &'static str) -> Scope {
        Scope {
            keys: vec![section],
            many: true,
            here: false,
        }
    }

    /// What this computer has for itself.
    fn own<'a>(&'a self, desk: &'a Desk) -> impl Iterator<Item = &'a str> {
        self.keys.iter().flat_map(|key| desk.own_below(key))
    }

    /// Whether there is a choice. With a single computer, there is none.
    pub fn shows(&self, desk: &Desk) -> bool {
        desk.several()
    }

    /// Which computers a change counts for.
    pub fn reach(&self, desk: &Desk) -> Reach {
        if desk.several() && (self.here || !self.many && self.own(desk).next().is_some()) {
            Reach::Here
        } else {
            Reach::All
        }
    }

    pub fn computers(&self, desk: &Desk) -> Computers {
        desk.reach(self.reach(desk))
    }

    /// Whether **Same as the others** has something to take back.
    pub fn is_different(&self, desk: &Desk) -> bool {
        desk.several() && (self.here || self.own(desk).next().is_some())
    }

    /// **Only on this computer**, from the next change on.
    pub fn only_here(&mut self) {
        self.here = true;
    }

    /// **For all my computers**, from the next change on. What is only here stays so.
    pub fn next_for_all(&mut self) {
        self.here = false;
    }

    /// **For all my computers**, on a page with one setting. `all` turns the value that this computer has for itself into
    /// the one that all have.
    pub fn for_all<M: Send + 'static>(
        &mut self,
        desk: &Desk,
        cx: &mut Cx<M>,
        all: impl Fn(&str) -> Option<Change>,
    ) {
        self.here = false;
        let here = desk.reach(Reach::Here);
        let mut changes = Vec::new();
        for key in self.own(desk) {
            if let Some(for_all) = all(key) {
                changes.push(Change::Unset {
                    key: key.to_owned(),
                    computers: here.clone(),
                });
                changes.push(for_all);
            }
        }
        cx.apply(changes);
    }

    /// **Same as the others**: this computer gives up what it has for itself.
    pub fn same_as_others<M: Send + 'static>(&mut self, desk: &Desk, cx: &mut Cx<M>) {
        self.here = false;
        let here = desk.reach(Reach::Here);
        let changes = self.own(desk).map(|key| Change::Unset {
            key: key.to_owned(),
            computers: here.clone(),
        });
        cx.apply(changes.collect());
    }

    /// The window of the page closes.
    pub fn close(&mut self) {
        if self.many {
            self.here = false;
        }
    }

    pub fn save(&self) -> bool {
        self.here
    }

    pub fn restore(&mut self, here: bool) {
        self.here = here;
    }
}
