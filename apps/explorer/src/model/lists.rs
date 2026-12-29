//! The windows **Trash** and **Cleared away**.

use super::*;
use crate::words;
use doma_bus::types::Cleared;

/// What the Trash window shows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TrashList {
    /// `None` until it has been read.
    pub items: Option<Result<Vec<Trashed>, String>>,
    /// Rows.
    pub selected: BTreeSet<usize>,
    /// Something in it is being put back or erased.
    pub busy: bool,
}

/// Temporary files of earlier boots.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClearedList {
    pub items: Option<Result<Vec<Cleared>, String>>,
    pub selected: BTreeSet<usize>,
    pub busy: bool,
}

impl TrashList {
    pub fn count(&self) -> usize {
        self.items
            .as_ref()
            .and_then(|items| items.as_ref().ok())
            .map_or(0, Vec::len)
    }

    fn chosen(&self) -> Vec<Trashed> {
        let Some(Ok(items)) = &self.items else {
            return Vec::new();
        };
        self.selected
            .iter()
            .filter_map(|at| items.get(*at).cloned())
            .collect()
    }
}

impl ClearedList {
    fn chosen(&self) -> Vec<&Cleared> {
        let Some(Ok(items)) = &self.items else {
            return Vec::new();
        };
        self.selected
            .iter()
            .filter_map(|at| items.get(*at))
            .collect()
    }
}

impl Explorer {
    pub fn show_trash(&mut self) {
        self.open_place(Place::Trash);
    }

    /// Asks whether everything in the Trash may go for good.
    pub fn empty_trash(&mut self) {
        self.show_trash();
        let trash = |window: &&Window| matches!(window.what, Show::Trash(_));
        if let Some(key) = self.windows.iter().rev().find(trash).map(|w| w.key.clone()) {
            self.click(&key, "trash.empty");
        }
    }

    pub fn show_cleared(&mut self) {
        self.open_place(Place::Cleared);
    }

    /// How many days cleared files stay, as the profile says.
    pub fn cleared_days(&self) -> u32 {
        self.rules.as_ref().map_or(7, |rules| rules.cleared_days)
    }

    fn trash_lists(&mut self) -> impl Iterator<Item = &mut TrashList> {
        self.windows
            .iter_mut()
            .filter_map(|window| match &mut window.what {
                Show::Trash(list) => Some(list),
                _ => None,
            })
    }

    fn cleared_lists(&mut self) -> impl Iterator<Item = &mut ClearedList> {
        self.windows
            .iter_mut()
            .filter_map(|window| match &mut window.what {
                Show::Cleared(list) => Some(list),
                _ => None,
            })
    }

    pub(super) fn has_read_trash(&mut self, result: Result<Vec<Trashed>, String>) {
        if result.as_ref().is_ok_and(|items| {
            items
                .iter()
                .any(|item| !item.folder && crate::kinds::is_3mf(&item.from))
        }) {
            self.look_for_model_icon();
        }
        self.trash = result.as_ref().ok().cloned();
        let result = result.map_err(|why| sentence(&why));
        for list in self.trash_lists() {
            // The same things stay selected, although their rows have moved.
            let chosen: Vec<_> = list
                .chosen()
                .into_iter()
                .map(|item| (item.trash, item.file))
                .collect();
            let is_chosen =
                |item: &Trashed| chosen.contains(&(item.trash.clone(), item.file.clone()));
            list.busy = false;
            list.selected = match &result {
                Ok(items) => (0..items.len())
                    .filter(|at| is_chosen(&items[*at]))
                    .collect(),
                Err(_) => BTreeSet::new(),
            };
            list.items = Some(result.clone());
        }
    }

    /// Whether something is in the Trash, for its icon on the desktop.
    pub fn has_trash(&self) -> bool {
        self.trash.as_ref().is_some_and(|trash| !trash.is_empty())
    }

    pub fn trash_count(&self) -> usize {
        self.trash.as_ref().map_or(0, Vec::len)
    }

    pub(super) fn click_trash(&mut self, key: &str, id: &str) {
        if self.click_frame(key, id) {
            return;
        }
        let Some(Show::Trash(list)) = self.window_mut(key).map(|window| &mut window.what) else {
            return;
        };
        match id {
            "trash.put-back" | "trash.put-back-chosen" | "explorer.open" => {
                let chosen = list.chosen();
                if !chosen.is_empty() && !list.busy {
                    list.busy = true;
                    self.ask(Ask::PutBack(chosen));
                }
            }
            "explorer.properties" => self.show_properties_of_trash(Some(key)),
            "trash.empty" | "trash.empty-all" => {
                let Some(Ok(items)) = list.items.clone().filter(|_| list.count() > 0) else {
                    return;
                };
                let these = match items.len() {
                    1 => "this item".into(),
                    count => format!("these {}", words::items(count as u64)),
                };
                self.alert(
                    Some(key),
                    Alert {
                        title: "Empty the Trash".into(),
                        icon: "trash-full",
                        text: format!("Erase {these} for good?"),
                        more: String::new(),
                        buttons: vec![
                            AlertButton::main("Cancel", Then::Nothing),
                            AlertButton::plain("Erase", Then::Erase(items)),
                        ],
                    },
                );
            }
            _ => {}
        }
    }

    pub(super) fn erase(&mut self, items: Vec<Trashed>) {
        self.trash_lists().for_each(|list| list.busy = true);
        self.ask(Ask::Erase(items));
    }

    pub(super) fn has_put_back(&mut self, results: Vec<(Trashed, Result<PathBuf, String>)>) {
        self.ask(Ask::Trash);
        let undone = self.was_undo_of_trash(results.iter().map(|(item, _)| item));
        let mut back = Vec::new();
        let (mut names, mut reasons) = (Vec::new(), Vec::new());
        for (item, result) in results {
            match result {
                Ok(path) => {
                    if let Some(rules) = &item.rules {
                        self.rules_come_back(rules, &path);
                    }
                    back.push(path);
                }
                Err(why) => {
                    names.push(name_of(&item.from));
                    let why = sentence(&why);
                    if !reasons.contains(&why) {
                        reasons.push(why);
                    }
                }
            }
        }
        if !names.is_empty() {
            let title = if undone { "Undo delete" } else { "Trash" };
            let text = format!("{} didn't come back.", words::names(&names));
            self.sorry(title, text, &reasons.join("\n"));
        }
        self.all_appear(&back);
        if !undone {
            self.did(undo::Done::PutBack(back));
        }
    }

    pub(super) fn has_cleared(&mut self, result: Result<Vec<Cleared>, String>) {
        if result.as_ref().is_ok_and(|items| {
            items
                .iter()
                .any(|item| !item.folder && crate::kinds::is_3mf(Path::new(&item.path)))
        }) {
            self.look_for_model_icon();
        }
        let result = result.map(|mut items| {
            // What goes first is at the top.
            items.sort_by(|a, b| {
                a.until
                    .cmp(&b.until)
                    .then_with(|| natural(&a.path, &b.path))
            });
            items
        });
        let result = result.map_err(|why| sentence(&why));
        for list in self.cleared_lists() {
            let chosen = list.chosen().into_iter();
            let chosen: Vec<String> = chosen.map(|item| item.id.clone()).collect();
            list.busy = false;
            list.selected = match &result {
                Ok(items) => (0..items.len())
                    .filter(|at| chosen.contains(&items[*at].id))
                    .collect(),
                Err(_) => BTreeSet::new(),
            };
            list.items = Some(result.clone());
        }
    }

    pub(super) fn click_cleared(&mut self, key: &str, id: &str) {
        if self.click_frame(key, id) {
            return;
        }
        let Some(Show::Cleared(list)) = self.window_mut(key).map(|window| &mut window.what) else {
            return;
        };
        let chosen: Vec<Cleared> = list.chosen().into_iter().cloned().collect();
        let ids: Vec<String> = chosen.iter().map(|item| item.id.clone()).collect();
        match id {
            "cleared.restore" | "cleared.restore-chosen" | "explorer.open"
                if !ids.is_empty() && !list.busy =>
            {
                list.busy = true;
                self.ask(Ask::BringBackCleared(ids));
            }
            "cleared.erase" | "cleared.erase-chosen" if !ids.is_empty() && !list.busy => {
                let names: Vec<String> = chosen
                    .iter()
                    .map(|item| keep::short_name(&item.path))
                    .collect();
                self.alert(
                    Some(key),
                    Alert {
                        title: "Erase now".into(),
                        icon: "trash",
                        text: format!("Erase {} for good?", words::names(&names)),
                        more: String::new(),
                        buttons: vec![
                            AlertButton::main("Cancel", Then::Nothing),
                            AlertButton::plain("Erase", Then::EraseCleared(ids)),
                        ],
                    },
                );
            }
            "cleared.settings" | "cleared.how-long" => self.ask(Ask::Settings("storage".into())),
            _ => {}
        }
    }

    pub(super) fn has_brought_back_cleared(&mut self, results: Vec<Result<String, String>>) {
        self.ask(Ask::Cleared);
        let mut back = Vec::new();
        for result in results {
            match result {
                Ok(path) => back.extend(self.home.long(&path)),
                Err(why) => self.sorry(
                    "Cleared away",
                    "Not everything could be brought back.".into(),
                    &sentence(&why),
                ),
            }
        }
        if !back.is_empty() {
            self.did(undo::Done::Final(undo::BRINGING_BACK));
        }
        self.all_appear(&back);
    }
}
