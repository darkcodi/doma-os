//! What somebody sees of each window, for the watcher: it lets apps go first that show something, and the one in front before all
//! others. See "Who goes first" in `docs/ARCHITECTURE.md`.
//!
//! Hidden is what is minimized, what others cover completely, and everything while the screen is locked or the displays are off.
//! When in doubt, a window counts as seen: one with a transparent ground hides nothing.

use std::collections::{BTreeMap, BTreeSet};

use doma_desktop::{Seen, Sight, ToProgram, Topic};
use smithay::{
    backend::renderer::utils::with_renderer_surface_state,
    desktop::utils::bbox_from_surface_tree,
    utils::{Logical, Rectangle},
};

use crate::{displays, scene::Item, state::State, wm::WindowId};

type Area = Rectangle<i32, Logical>;

#[derive(Debug, Default)]
pub struct Sights {
    /// What the watcher knows.
    told: Vec<Seen>,
    /// Something may be different from that.
    news: bool,
    were_off: bool,
    /// Who does the work for a window: by its process and its key.
    runs: BTreeMap<(u32, String), u32>,
}

impl State {
    /// Something has moved, appeared or gone.
    pub(crate) fn sights_may_differ(&mut self) {
        self.desktop.sights.news = true;
    }

    pub(super) fn runs(&mut self, pid: u32, window: String, runs: Option<u32>) {
        let all = &mut self.desktop.sights.runs;
        match runs {
            Some(runs) => all.insert((pid, window), runs),
            None => all.remove(&(pid, window)),
        };
        self.sights_may_differ();
    }

    /// Part of the end of every turn.
    pub(super) fn tell_sights(&mut self) {
        let are_off = self.displays_are_off();
        let sights = &mut self.desktop.sights;
        sights.news |= std::mem::replace(&mut sights.were_off, are_off) != are_off;
        // During a drag, a window could cover another one at every step.
        if !sights.news || self.windows.wm.dragging().is_some() {
            return;
        }
        self.desktop.sights.news = false;
        if self.desktop.lines.is_watched(Topic::Seen) {
            let list = self.describe_sights();
            if self.desktop.sights.told != list {
                self.desktop.sights.told.clone_from(&list);
                self.desktop
                    .lines
                    .tell(Topic::Seen, &ToProgram::Seen { list });
            }
        }
    }

    /// For somebody who starts to watch.
    pub(super) fn first_sights(&mut self) -> ToProgram {
        let list = self.describe_sights();
        self.desktop.sights.told.clone_from(&list);
        ToProgram::Seen { list }
    }

    fn describe_sights(&mut self) -> Vec<Seen> {
        let windows: Vec<_> = self.windows.wm.windows().collect();
        let sights = &mut self.desktop.sights;
        let pids: BTreeSet<u32> = windows.iter().filter_map(|info| info.pid).collect();
        sights.runs.retain(|(pid, _), _| pids.contains(pid));
        let seen = match self.displays_are_off() {
            true => BTreeSet::new(),
            false => self.seen_windows(),
        };
        let runs = &self.desktop.sights.runs;
        let of = |info: &crate::wm::Info| {
            let key = (info.pid?, info.key.as_ref()?.to_string());
            runs.get(&key).copied()
        };
        let all = windows.iter().map(|info| Seen {
            app: info.app.to_string(),
            pid: info.pid,
            sight: match seen.contains(&info.id) {
                true if info.active => Sight::Front,
                true => Sight::Part,
                false => Sight::Hidden,
            },
            runs: of(info),
        });
        all.collect()
    }

    /// Windows of which at least a part isn't covered, or that have something open. Behind a lock screen, [`State::pile`] has
    /// none.
    fn seen_windows(&self) -> BTreeSet<WindowId> {
        let pile = self.pile();
        let mut seen = BTreeSet::new();
        for output in self.displays.outputs() {
            let display = displays::geometry(output);
            let mut covered: Vec<Area> = Vec::new();
            for piece in &pile {
                let item = &*piece.item;
                if let Item::Window(shown) = item {
                    let whole = match &piece.popup {
                        Some((popup, at)) => bbox_from_surface_tree(popup.wl_surface(), *at),
                        None => shown.fullscreen.unwrap_or(shown.whole),
                    };
                    if let Some(part) = whole.intersection(display) {
                        let left = covered.iter().copied();
                        let left = Rectangle::subtract_rects_many_in_place(vec![part], left);
                        if left.iter().any(|left| !left.is_empty()) {
                            seen.insert(shown.id);
                        }
                    }
                }
                // A menu is small and hides hardly anything.
                if piece.popup.is_some() {
                    continue;
                }
                let hides = hides(item).into_iter();
                covered.extend(hides.filter_map(|area| area.intersection(display)));
            }
        }
        seen
    }
}

/// Where nothing shows through.
fn hides(item: &Item) -> Vec<Area> {
    let (whole, content) = match item {
        Item::Window(shown) => match shown.fullscreen {
            // What its picture leaves free is black.
            Some(display) => return vec![display],
            None => (shown.whole, shown.content),
        },
        Item::Layer { area, .. } => (*area, *area),
        Item::Cover { .. } | Item::Dragged { .. } => return Vec::new(),
    };
    // The frame around it.
    let mut all = Rectangle::subtract_rects_many_in_place(vec![whole], [content]);
    if let Some((surface, corner)) = item.root() {
        let own = with_renderer_surface_state(&surface, |state| {
            state.opaque_regions().map(<[Area]>::to_vec)
        });
        let own = own.flatten().into_iter().flatten();
        all.extend(own.filter_map(|mut area| {
            area.loc += corner;
            area.intersection(content)
        }));
    }
    all
}
