//! The order in the profile includes apps that only another computer has.

use super::{
    Act, Order, Sent, Taskbar, Ticket,
    apps::{App, Catalog},
};
use doma_profile::{Change, Computers};
use serde_json::json;
use std::collections::{BTreeSet, VecDeque};

/// Do not build a replacement list from startup defaults or from a write that has not finished.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Edits {
    pub loaded: bool,
    pub writing: Option<(Ticket, Vec<String>)>,
    pub queue: VecDeque<Act>,
}

impl Taskbar {
    pub(super) fn next_pin_edit(&mut self) -> Vec<Sent> {
        while self.pin_edits.loaded && self.pin_edits.writing.is_none() {
            let Some(edit) = self.pin_edits.queue.pop_front() else {
                break;
            };
            let sent = match edit {
                Act::Pin(id, add) => self.pin(id, add),
                Act::MovePin(id, to) => self.move_pin(&id, to),
                _ => unreachable!("only pin actions are queued"),
            };
            if !sent.is_empty() {
                return sent;
            }
        }
        Vec::new()
    }

    fn pin_ids(&self) -> Vec<String> {
        let mut seen = BTreeSet::new();
        match &self.pins {
            Some(ids) => ids.iter().filter(|id| seen.insert(*id)).cloned().collect(),
            None => self.apps.quick().into_iter().map(|app| app.id).collect(),
        }
    }

    pub(super) fn is_pinned(&self, id: &str) -> bool {
        self.pins.as_ref().map_or_else(
            || self.apps.quick().iter().any(|app| app.id == id),
            |pins| pins.iter().any(|pin| pin == id),
        )
    }

    /// A window class may identify a desktop file. Save the file ID, never the class or a title.
    pub(super) fn pinnable_window(&self, window: u64) -> Option<String> {
        let app = self.apps.find(&self.windows.get(window)?.app)?;
        self.launcher(&app.id).map(|app| app.id)
    }

    /// The properties of the app that a window says it belongs to, or its program in Explorer. With its process, whoever answers looks
    /// whether that is true.
    pub(super) fn about_window(
        &mut self,
        window: u64,
        process: Option<u32>,
        explorer: bool,
    ) -> Vec<Sent> {
        let Some(window) = self.windows.get(window) else {
            return Vec::new();
        };
        let known = self.apps.find(&window.app).map(|app| app.id);
        let app = known.unwrap_or_else(|| window.app.clone());
        if explorer {
            return self.one(Order::ShowProgram { app, process });
        }
        let page = super::menu::app_page(&app);
        self.act(Act::Settings(match process {
            Some(process) => format!("{page}?process={process}"),
            None => page,
        }))
    }

    fn launcher(&self, id: &str) -> Option<App> {
        Catalog::own_apps()
            .find(|app| app.id == id)
            .or_else(|| self.apps.installed().find(|app| app.id == id).cloned())
    }

    pub fn quick(&self) -> Vec<App> {
        if self.pins.is_none() {
            return self.apps.quick();
        }
        self.pin_ids()
            .iter()
            .filter_map(|id| self.launcher(id))
            .collect()
    }

    fn pin(&mut self, id: String, pin: bool) -> Vec<Sent> {
        if self.is_pinned(&id) == pin || self.launcher(&id).is_none() {
            return Vec::new();
        }
        let mut ids = self.pin_ids();
        if pin {
            ids.push(id);
        } else {
            ids.retain(|other| *other != id);
        }
        self.save_pins(ids)
    }

    /// The target is a position among the visible apps. Leave the others in the profile.
    fn move_pin(&mut self, id: &str, to: usize) -> Vec<Sent> {
        let apps = self.quick();
        let Some(target) = apps.get(to).filter(|app| app.id != id) else {
            return Vec::new();
        };
        let mut ids = self.pin_ids();
        let Some(from) = ids.iter().position(|other| other == id) else {
            return Vec::new();
        };
        let Some(to) = ids.iter().position(|other| *other == target.id) else {
            return Vec::new();
        };
        let moved = ids.remove(from);
        ids.insert(to, moved);
        self.save_pins(ids)
    }

    fn save_pins(&mut self, pins: Vec<String>) -> Vec<Sent> {
        let sent = self.send(Order::Apply(vec![Change::Set {
            key: "taskbar".into(),
            value: json!({"pins":pins}),
            computers: Computers::All,
        }]));
        self.pin_edits.writing = Some((sent.ticket, pins));
        vec![sent]
    }
}
