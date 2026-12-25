//! **Changes here count**: for all my computers, or only on this one. The same on every page that has the choice.

use crate::desk::{Desk, Reach};
use crate::page::Cx;
use doma_profile::{Change, Computers};

/// What a page changes, as a section of the profile: `appearance.wallpaper`, `services`, `shortcut`.
#[derive(Debug, Clone)]
pub struct Scope {
    keys: &'static str,
    /// The owner wants the next changes only here. Afterwards the profile itself says so.
    here: bool,
}

impl Scope {
    pub fn new(keys: &'static str) -> Scope {
        Scope { keys, here: false }
    }

    /// Whether there is a choice. With a single computer, there is none.
    pub fn shows(&self, desk: &Desk) -> bool {
        desk.several()
    }

    /// Which computers a change counts for. If this computer has a value of its own already, a change is for that.
    pub fn reach(&self, desk: &Desk) -> Reach {
        if desk.several() && (self.here || desk.is_own(self.keys)) {
            Reach::Here
        } else {
            Reach::All
        }
    }

    pub fn computers(&self, desk: &Desk) -> Computers {
        desk.reach(self.reach(desk))
    }

    /// **Only on this computer**, from the next change on.
    pub fn only_here(&mut self) {
        self.here = true;
    }

    /// **For all my computers**. `all` turns a setting that this computer has for itself, such as `services.printing`,
    /// into the one that all have.
    pub fn for_all<M: Send + 'static>(
        &mut self,
        desk: &Desk,
        cx: &mut Cx<M>,
        all: impl Fn(&str) -> Option<Change>,
    ) {
        self.here = false;
        let here = desk.reach(Reach::Here);
        let mut changes = Vec::new();
        for key in desk.own_below(self.keys) {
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
        let changes = desk.own_below(self.keys).map(|key| Change::Unset {
            key: key.to_owned(),
            computers: here.clone(),
        });
        cx.apply(changes.collect());
    }

    pub fn save(&self) -> bool {
        self.here
    }

    pub fn restore(&mut self, here: bool) {
        self.here = here;
    }
}
