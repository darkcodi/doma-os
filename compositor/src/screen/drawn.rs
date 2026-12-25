//! When each window last looked different, and how often each program has drawn.
//!
//! Smithay counts the pictures of every surface. Here the counts of a window are added up once per turn of the loop, and
//! compared with the last time.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Mutex,
};

use smithay::{
    backend::renderer::utils::{CommitCounter, RendererSurfaceStateUserData},
    desktop::{PopupManager, utils::with_surfaces_surface_tree},
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Rectangle},
};

/// How many pictures of a surface have been counted already. Goes with the surface.
struct Counted(Mutex<CommitCounter>);

#[derive(Debug, Default)]
struct Entry {
    place: Rectangle<i32, Logical>,
    /// The frame it last changed in.
    at: u64,
    /// It has changed since, and no frame shows that yet.
    ahead: bool,
}

#[derive(Debug, Default)]
pub(super) struct Drawn {
    windows: BTreeMap<u64, Entry>,
    /// Pictures of each process, since the screen started.
    programs: BTreeMap<u32, u64>,
}

/// A window, as far as this module cares.
pub(super) struct Drawing {
    pub id: u64,
    pub pid: Option<u32>,
    pub surface: WlSurface,
    pub place: Rectangle<i32, Logical>,
}

impl Drawn {
    /// Counts what is new. `shown` says that everything that has changed is on the displays, up to `frame`. Returns the
    /// processes that have drawn.
    pub fn count(&mut self, windows: &[Drawing], frame: u64, shown: bool) -> BTreeSet<u32> {
        let mut drew = BTreeSet::new();
        for window in windows {
            let new = new_pictures(&window.surface);
            if new > 0
                && let Some(pid) = window.pid
            {
                *self.programs.entry(pid).or_default() += new;
                drew.insert(pid);
            }
            let entry = self.windows.entry(window.id).or_default();
            if new > 0 || entry.place != window.place {
                entry.place = window.place;
                entry.ahead = true;
            }
            if shown && std::mem::take(&mut entry.ahead) {
                entry.at = frame;
            }
        }
        if self.windows.len() > windows.len() {
            self.windows
                .retain(|id, _| windows.iter().any(|window| window.id == *id));
        }
        drew
    }

    /// The frame in which a window last changed, or the next one if it is about to.
    pub fn at(&self, window: u64, frame: u64) -> u64 {
        match self.windows.get(&window) {
            Some(entry) if entry.ahead => frame + 1,
            Some(entry) => entry.at,
            None => 0,
        }
    }

    pub fn frames_of(&self, pid: u32) -> u64 {
        self.programs.get(&pid).copied().unwrap_or(0)
    }

    /// Forgets processes that have gone.
    pub fn keep(&mut self, running: &BTreeSet<i32>) {
        self.programs
            .retain(|pid, _| running.contains(&pid.cast_signed()));
    }
}

/// Pictures of a window and its menus that haven't been counted.
fn new_pictures(root: &WlSurface) -> u64 {
    let mut new = 0;
    let mut count = |data: &smithay::wayland::compositor::SurfaceData| {
        let Some(state) = data.data_map.get::<RendererSurfaceStateUserData>() else {
            return;
        };
        let Ok(now) = state.lock().map(|state| state.current_commit()) else {
            return;
        };
        data.data_map
            .insert_if_missing_threadsafe(|| Counted(Mutex::new(CommitCounter::default())));
        if let Some(counted) = data.data_map.get::<Counted>()
            && let Ok(mut counted) = counted.0.lock()
        {
            // A counter that began anew has at least one.
            new += now.distance(Some(*counted)).unwrap_or(1) as u64;
            *counted = now;
        }
    };
    for (popup, _) in PopupManager::popups_for_surface(root) {
        with_surfaces_surface_tree(popup.wl_surface(), |_, data| count(data));
    }
    with_surfaces_surface_tree(root, |_, data| count(data));
    new
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_nobody_knows_has_never_drawn() {
        let mut drawn = Drawn::default();
        assert_eq!(drawn.at(7, 41), 0);
        drawn.windows.insert(
            7,
            Entry {
                at: 12,
                ..Entry::default()
            },
        );
        assert_eq!(drawn.at(7, 41), 12);
        drawn.windows.get_mut(&7).unwrap().ahead = true;
        assert_eq!(drawn.at(7, 41), 42, "with the next frame");
        assert!(drawn.count(&[], 41, true).is_empty());
        assert_eq!(drawn.at(7, 41), 0, "it is gone");
    }
}
