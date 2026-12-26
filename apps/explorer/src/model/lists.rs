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
    fn show_list(&mut self, key: &str, what: Show, ask: Ask) {
        self.ask(ask);
        if self.window(key).is_some() {
            self.raise = Some(key.to_owned());
        } else {
            self.windows.push(Window {
                key: key.into(),
                parent: None,
                what,
            });
        }
    }

    pub fn show_trash(&mut self) {
        // What is known already shows at once.
        let list = TrashList {
            items: self.trash.clone().map(Ok),
            ..TrashList::default()
        };
        self.show_list("trash", Show::Trash(list), Ask::Trash);
    }

    pub fn show_cleared(&mut self) {
        self.show_list(
            "cleared",
            Show::Cleared(ClearedList::default()),
            Ask::Cleared,
        );
    }

    /// How many days cleared files stay, as the profile says.
    pub fn cleared_days(&self) -> u32 {
        self.rules.as_ref().map_or(7, |rules| rules.cleared_days)
    }

    fn trash_list(&mut self) -> Option<&mut TrashList> {
        self.windows
            .iter_mut()
            .find_map(|window| match &mut window.what {
                Show::Trash(list) => Some(list),
                _ => None,
            })
    }

    fn cleared_list(&mut self) -> Option<&mut ClearedList> {
        self.windows
            .iter_mut()
            .find_map(|window| match &mut window.what {
                Show::Cleared(list) => Some(list),
                _ => None,
            })
    }

    pub(super) fn has_read_trash(&mut self, result: Result<Vec<Trashed>, String>) {
        self.trash = result.as_ref().ok().cloned();
        let Some(list) = self.trash_list() else {
            return;
        };
        // The same things stay selected, although their rows have moved.
        let chosen: Vec<_> = list
            .chosen()
            .into_iter()
            .map(|item| (item.trash, item.file))
            .collect();
        list.busy = false;
        list.selected = match &result {
            Ok(items) => (0..items.len())
                .filter(|at| chosen.contains(&(items[*at].trash.clone(), items[*at].file.clone())))
                .collect(),
            Err(_) => BTreeSet::new(),
        };
        list.items = Some(result.map_err(|why| sentence(&why)));
    }

    /// Whether something is in the Trash, for its icon on the desktop.
    pub fn has_trash(&self) -> bool {
        self.trash.as_ref().is_some_and(|trash| !trash.is_empty())
    }

    pub(super) fn click_trash(&mut self, key: &str, id: &str) {
        let Some(list) = self.trash_list() else {
            return;
        };
        match id {
            "trash.put-back" => {
                let chosen = list.chosen();
                if !chosen.is_empty() && !list.busy {
                    list.busy = true;
                    self.ask(Ask::PutBack(chosen));
                }
            }
            "trash.empty" => {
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
            "trash.close" => self.close(key),
            _ => {}
        }
    }

    pub(super) fn erase(&mut self, items: Vec<Trashed>) {
        if let Some(list) = self.trash_list() {
            list.busy = true;
        }
        self.ask(Ask::Erase(items));
    }

    pub(super) fn has_put_back(&mut self, results: Vec<(Trashed, Result<PathBuf, String>)>) {
        self.ask(Ask::Trash);
        let mut back = Vec::new();
        for (item, result) in results {
            match result {
                Ok(path) => {
                    if let Some(rules) = &item.rules {
                        self.rules_come_back(rules, &path);
                    }
                    back.push(path);
                }
                Err(why) => {
                    let name = name_of(&item.from);
                    self.sorry(
                        "Trash",
                        format!("{name} is still in the Trash."),
                        &sentence(&why),
                    );
                }
            }
        }
        self.all_appear(&back);
    }

    pub(super) fn has_cleared(&mut self, result: Result<Vec<Cleared>, String>) {
        let Some(list) = self.cleared_list() else {
            return;
        };
        let chosen: Vec<String> = list
            .chosen()
            .into_iter()
            .map(|item| item.id.clone())
            .collect();
        list.busy = false;
        let result = result.map(|mut items| {
            // What goes first is at the top.
            items.sort_by(|a, b| {
                a.until
                    .cmp(&b.until)
                    .then_with(|| natural(&a.path, &b.path))
            });
            items
        });
        list.selected = match &result {
            Ok(items) => (0..items.len())
                .filter(|at| chosen.contains(&items[*at].id))
                .collect(),
            Err(_) => BTreeSet::new(),
        };
        list.items = Some(result.map_err(|why| sentence(&why)));
    }

    pub(super) fn click_cleared(&mut self, key: &str, id: &str) {
        let Some(list) = self.cleared_list() else {
            return;
        };
        let chosen: Vec<Cleared> = list.chosen().into_iter().cloned().collect();
        let ids: Vec<String> = chosen.iter().map(|item| item.id.clone()).collect();
        match id {
            "cleared.restore" if !ids.is_empty() && !list.busy => {
                list.busy = true;
                self.ask(Ask::BringBackCleared(ids));
            }
            "cleared.erase" if !ids.is_empty() && !list.busy => {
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
            "cleared.settings" => self.ask(Ask::Settings("storage".into())),
            "cleared.close" => self.close(key),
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
        self.all_appear(&back);
    }
}
