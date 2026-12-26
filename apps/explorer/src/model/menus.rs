//! What is in the menus, and when.

use super::*;

/// One line of a menu.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Item {
    /// Empty for a line between groups.
    pub id: String,
    pub text: String,
    pub keys: &'static str,
    pub off: bool,
    /// Has room for a tick, and whether there is one.
    pub ticked: Option<bool>,
}

impl Item {
    pub(super) fn new(id: &str, text: impl Into<String>, keys: &'static str) -> Self {
        Item {
            id: id.into(),
            text: text.into(),
            keys,
            off: false,
            ticked: None,
        }
    }

    pub(super) fn line() -> Self {
        Item::default()
    }

    pub fn is_line(&self) -> bool {
        self.id.is_empty()
    }

    pub(super) fn only_if(mut self, on: bool) -> Self {
        self.off = !on;
        self
    }

    pub(super) fn tick(mut self, ticked: bool) -> Self {
        self.ticked = Some(ticked);
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Menu {
    pub id: &'static str,
    pub title: &'static str,
    pub items: Vec<Item>,
}

impl Explorer {
    /// The menus of a folder's window, without **Window**, which every window of Doma has.
    pub fn menus(&self, folder: &Folder) -> Vec<Menu> {
        let some = !folder.chosen().is_empty();
        let mut file = vec![
            Item::new("explorer.new-folder", "New folder", "Alt+N"),
            Item::new("explorer.open", "Open", "Alt+O").only_if(some),
            Item::new("explorer.open-above", "Open the folder above", "Alt+Up")
                .only_if(folder.path.parent().is_some()),
            Item::line(),
        ];
        file.extend(self.file_items(folder));
        file.push(Item::line());
        for drive in &self.drives {
            file.push(Item::new(
                &format!("explorer.drive.{}", drive.id),
                format!("Open {}", drive.title()),
                "",
            ));
        }
        file.push(Item::new("explorer.trash", "Trash", ""));
        file.push(Item::new("explorer.cleared-away", "Cleared away…", ""));
        for drive in self.drives.iter().filter(|drive| drive.mounted.is_some()) {
            file.push(Item::new(
                &format!("explorer.eject.{}", drive.id),
                format!("Eject {}", drive.title()),
                "",
            ));
        }
        file.push(Item::line());
        file.push(Item::new("explorer.close", "Close", "Alt+W"));
        vec![
            Menu {
                id: "explorer.menu.file",
                title: "File",
                items: file,
            },
            Menu {
                id: "explorer.menu.edit",
                title: "Edit",
                items: vec![
                    Item::new("explorer.cut", "Cut", "Alt+X").only_if(some),
                    Item::new("explorer.copy", "Copy", "Alt+C").only_if(some),
                    Item::new("explorer.paste", "Paste", "Alt+V").only_if(self.can_paste()),
                    Item::line(),
                    Item::new("explorer.select-all", "Select all", "Alt+A")
                        .only_if(folder.count() > 0),
                ],
            },
            Menu {
                id: "explorer.menu.view",
                title: "View",
                items: vec![
                    Item::new("explorer.view-list", "List", "").tick(!folder.look.icons),
                    Item::new("explorer.view-icons", "Icons", "").tick(folder.look.icons),
                    Item::line(),
                    Item::new("explorer.clean-up", "Clean up", "")
                        .only_if(folder.look.icons && !folder.look.places.is_empty()),
                    Item::new("explorer.hidden-files", "Hidden files", "Alt+H")
                        .tick(folder.look.hidden),
                ],
            },
        ]
    }

    fn file_items(&self, folder: &Folder) -> Vec<Item> {
        let chosen = folder.chosen().len();
        vec![
            Item::new("explorer.rename", "Rename…", "Alt+R").only_if(chosen == 1),
            Item::new("explorer.duplicate", "Duplicate", "Alt+D").only_if(chosen > 0),
            Item::new("explorer.move-to-trash", "Move to Trash", "Alt+T").only_if(chosen > 0),
            Item::new("explorer.properties", "Properties…", "Alt+I"),
        ]
    }

    /// The menu on what is selected.
    pub fn context_menu(&self, folder: &Folder) -> Vec<Item> {
        let chosen = folder.chosen();
        let mut items = vec![
            Item::new("explorer.open", "Open", "Alt+O"),
            Item::new("explorer.open-in-terminal", "Open in Terminal", ""),
        ];
        let states: Vec<(Lasting, Repo)> = chosen
            .iter()
            .map(|entry| folder.state_of(&entry.name))
            .collect();
        // Outside the home folder, the profile has no say.
        if states
            .iter()
            .all(|(lasting, _)| *lasting != Lasting::Elsewhere)
        {
            items.push(Item::line());
            items.push(self.keep_item(folder, &states));
            let known = states
                .iter()
                .all(|(lasting, _)| *lasting != Lasting::Unknown);
            let included = !states.is_empty() && states.iter().all(|(_, repo)| repo.is_in());
            let encrypted =
                !states.is_empty() && states.iter().all(|(_, repo)| *repo == Repo::Encrypted);
            items.push(
                Item::new("explorer.include-in-repo", "Include in repository", "")
                    .tick(included)
                    .only_if(known),
            );
            items.push(
                Item::new("explorer.encrypted", "Encrypted", "")
                    .tick(encrypted)
                    .only_if(known),
            );
            items.push(
                Item::new("explorer.earlier-versions", "Earlier versions…", "")
                    .only_if(chosen.len() == 1 && included),
            );
        }
        items.push(Item::line());
        items.extend(self.file_items(folder));
        items
    }

    /// **Keep after restart**, **Stop keeping**, or the reason why there is nothing to choose.
    fn keep_item(&self, folder: &Folder, states: &[(Lasting, Repo)]) -> Item {
        let short: Vec<String> = folder
            .chosen()
            .iter()
            .filter_map(|entry| self.home.short(&folder.path.join(&entry.name)))
            .collect();
        if !short.is_empty() && short.iter().all(|short| self.keeping.contains_key(short)) {
            let started = short
                .iter()
                .any(|short| self.keeping[short].phase != Phase::Kept);
            return Item::new("explorer.stop-copying", "Leave it temporary after all", "")
                .only_if(started);
        }
        if states.iter().any(|(lasting, _)| lasting.is_temporary()) {
            return Item::new("explorer.keep-after-restart", "Keep after restart", "");
        }
        let has_rule = |short: &String| {
            self.rules
                .as_ref()
                .is_some_and(|rules| rules.has_rule(short))
        };
        if short.iter().any(has_rule) {
            return Item::new("explorer.stop-keeping", "Stop keeping", "");
        }
        let words = match states {
            [(lasting @ Lasting::With(_), _)] => lasting.words(),
            [(Lasting::InRepo, _)] => "Kept, because it is in your repo".into(),
            [(Lasting::Kept, _)] => "Kept, because Doma lives here".into(),
            [(Lasting::Unknown, _)] => "Keep after restart".into(),
            _ => "Kept".into(),
        };
        Item::new("explorer.kept-with", words, "").only_if(false)
    }

    /// The menu on the ground of a folder's window.
    pub fn ground_menu(&self, folder: &Folder) -> Vec<Item> {
        vec![
            Item::new("explorer.new-folder", "New folder", "Alt+N"),
            Item::new("explorer.paste", "Paste", "Alt+V").only_if(self.can_paste()),
            Item::new("explorer.select-all", "Select all", "Alt+A").only_if(folder.count() > 0),
            Item::line(),
            Item::new("explorer.open-in-terminal", "Open in Terminal", ""),
            Item::new("explorer.properties", "Properties…", "Alt+I"),
        ]
    }
}
