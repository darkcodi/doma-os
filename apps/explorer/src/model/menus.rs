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
    /// One of several: a dot instead of the tick.
    pub one_of: bool,
    /// What a double-click does.
    pub bold: bool,
    pub icon: Option<&'static str>,
    /// Instead of that, the icon of an app.
    pub app: Option<AppIcon>,
    /// Another menu beside it.
    pub inside: Vec<Item>,
}

impl Item {
    pub(super) fn new(id: impl Into<String>, text: impl Into<String>, keys: &'static str) -> Self {
        Item {
            id: id.into(),
            text: text.into(),
            keys,
            ..Item::default()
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

    fn dot(mut self, chosen: bool) -> Self {
        (self.ticked, self.one_of) = (Some(chosen), true);
        self
    }

    pub(super) fn bold(mut self) -> Self {
        self.bold = true;
        self
    }

    pub(super) fn with_icon(mut self, icon: &'static str) -> Self {
        self.icon = Some(icon);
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
    /// The menus of a window with a place, without **Help**, which every window of Doma has.
    pub fn menus(&self, key: &str) -> Vec<Menu> {
        let folder = self.folder(key);
        let some = folder.is_some_and(|folder| !folder.chosen().is_empty());
        let place = self.place(key);
        let mut file = Vec::new();
        match folder {
            Some(folder) => {
                file.push(Item::new("explorer.new-folder", "New folder", "Alt+N"));
                file.push(Item::new("explorer.new-file", "New text file", ""));
                file.push(Item::line());
                file.extend(match some {
                    true => with_keys(self.context_menu(key, folder)),
                    false => vec![
                        Item::new("explorer.open", "Open", "Alt+O").only_if(false),
                        Item::new("explorer.open-in-new-window", "Open in new window", ""),
                        Item::new("explorer.open-in-terminal", "Open in Terminal", ""),
                        Item::line(),
                        Item::new("explorer.properties", "Properties", "Alt+Return"),
                    ],
                });
            }
            None => file.extend(with_keys(self.place_menu(key))),
        }
        file.push(Item::line());
        file.push(Item::new("explorer.close", "Close", "Alt+W"));

        let edit = vec![
            self.undo_item("Alt+Z"),
            Item::line(),
            Item::new("explorer.cut", "Cut", "Alt+X").only_if(some),
            Item::new("explorer.copy", "Copy", "Alt+C").only_if(some),
            Item::new("explorer.paste", "Paste", "Alt+V")
                .only_if(self.can_paste() && folder.is_some()),
            Item::line(),
            Item::new("explorer.copy-to-folder", "Copy to…", "").only_if(some),
            Item::new("explorer.move-to-folder", "Move to…", "").only_if(some),
            Item::line(),
            Item::new("explorer.select-all", "Select all", "Alt+A")
                .only_if(folder.is_some_and(|folder| folder.count() > 0)),
        ];

        let frame = self.frame(key);
        let mut view = Vec::new();
        if let Some(folder) = folder {
            view = self.views(folder);
            view.push(Item::line());
            view.push(Item {
                inside: sorts(folder),
                ..Item::new("explorer.sort", "Sort by", "")
            });
            view.push(
                Item::new("explorer.clean-up", "Clean up", "").only_if(
                    folder.look.view == View::LargeIcons && !folder.look.places.is_empty(),
                ),
            );
            view.push(
                Item::new("explorer.hidden-files", "Hidden files", "Alt+H")
                    .tick(folder.look.hidden),
            );
            view.push(Item::line());
        }
        view.extend([
            Item::new("explorer.view.folders", "Folders", "")
                .tick(frame.tree && frame.search.is_none()),
            Item {
                inside: vec![
                    Item::new("explorer.go.back", "Back", "Alt+Left")
                        .only_if(!frame.back.is_empty()),
                    Item::new("explorer.go.forward", "Forward", "Alt+Right")
                        .only_if(!frame.forward.is_empty()),
                    Item::new("explorer.go.up", "Up", "Alt+Up").only_if(
                        place
                            .as_ref()
                            .is_some_and(|place| self.above(place).is_some()),
                    ),
                    Item::line(),
                    Item::new("explorer.go.home", "Home", "Alt+Home"),
                    Item::new("explorer.trash", "Trash", ""),
                ],
                ..Item::new("explorer.go", "Go to", "")
            },
        ]);
        if folder.is_some() {
            view.push(Item::new("explorer.try-again", "Refresh", "F5"));
        }

        let mut tools = vec![
            Item::new("explorer.go.search", "Search…", "Alt+F"),
            Item::new("explorer.cleared-away", "Cleared away…", ""),
        ];
        let ejects = self.ejects();
        if !ejects.is_empty() {
            tools.push(Item::line());
            tools.extend(ejects);
        }
        tools.push(Item::line());
        tools.push(Item::new("explorer.storage", "Storage…", ""));
        let menu = |id, title, items| Menu { id, title, items };
        vec![
            menu("explorer.menu.file", "File", file),
            menu("explorer.menu.edit", "Edit", edit),
            menu("explorer.menu.view", "View", view),
            menu("explorer.menu.tools", "Tools", tools),
        ]
    }

    fn ejects(&self) -> Vec<Item> {
        let open = self.drives.iter().filter(|drive| drive.mounted.is_some());
        open.map(|drive| {
            Item::new(
                format!("explorer.eject.{}", drive.id),
                format!("Eject {}", drive.title()),
                "",
            )
        })
        .collect()
    }

    /// The five ways to show a folder, also behind the last tool.
    pub fn views(&self, folder: &Folder) -> Vec<Item> {
        let one = |id: &str, text: &str, view| {
            Item::new(format!("explorer.view.{id}"), text, "").dot(folder.look.view == view)
        };
        vec![
            one("thumbnails", "Thumbnails", View::Thumbnails),
            one("large-icons", "Large icons", View::LargeIcons),
            one("small-icons", "Small icons", View::SmallIcons),
            one("list", "List", View::List),
            one("details", "Details", View::Details),
        ]
    }

    /// The menu of the arrow beside **Back**: the way the window came.
    pub fn way_back(&self, key: &str) -> Vec<Item> {
        let steps = self.frame(key).behind().take(12).enumerate();
        steps
            .map(|(at, step)| {
                Item::new(
                    format!("explorer.back.{}", at + 1),
                    self.name_of_place(&step.place),
                    "",
                )
            })
            .collect()
    }

    /// The menu of the arrow in the address.
    pub fn addresses(&self, key: &str) -> Vec<Item> {
        let places = self.places_to_go(key).into_iter();
        places
            .map(|place| {
                let name = match &place {
                    Place::Folder(folder) if self.above(&place) != Some(Place::Computer) => {
                        crate::home::shown(folder.as_os_str())
                    }
                    place => self.name_of_place(place),
                };
                Item::new(
                    format!("explorer.to.{}", self.key_of_place(&place)),
                    name,
                    "",
                )
                .with_icon(self.icon_of_place(&place))
            })
            .collect()
    }

    /// The menu on what is selected.
    pub fn context_menu(&self, key: &str, folder: &Folder) -> Vec<Item> {
        let chosen = folder.chosen();
        let mut items = vec![Item::new("explorer.open", "Open", "").bold()];
        items.extend(self.open_with_item(key));
        if folder.finding.is_some() {
            items.push(Item::new("explorer.open-its-folder", "Open its folder", ""));
        }
        if chosen.iter().any(|entry| entry.folder) {
            items.push(Item::new(
                "explorer.open-in-new-window",
                "Open in new window",
                "",
            ));
        }
        items.push(Item::new(
            "explorer.open-in-terminal",
            "Open in Terminal",
            "",
        ));
        items.extend(self.extract_items(key));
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
        if let Some(send) = self.send_item(&chosen) {
            items.extend([Item::line(), send]);
        }
        items.extend([
            Item::line(),
            Item::new("explorer.cut", "Cut", ""),
            Item::new("explorer.copy", "Copy", ""),
        ]);
        // Into the folder it is about.
        items.extend([
            Item::line(),
            Item::new("explorer.rename", "Rename", ""),
            Item::new("explorer.duplicate", "Duplicate", ""),
            Item::new("explorer.compress", "Compress", ""),
            Item::new("explorer.move-to-trash", "Move to Trash", ""),
            Item::line(),
            Item::new("explorer.properties", "Properties", ""),
        ]);
        items
    }

    /// **Keep after restart**, with a tick if that is so. Off if something above or the repository keeps it.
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
        let keep = Item::new("explorer.keep-after-restart", "Keep after restart", "");
        if states.iter().any(|(lasting, _)| lasting.is_temporary()) {
            return keep.tick(false);
        }
        let known = states
            .iter()
            .all(|(lasting, _)| *lasting != Lasting::Unknown);
        // What is in the repository is always kept, whatever the tick says.
        let included = states.iter().all(|(_, repo)| repo.is_in());
        keep.tick(known)
            .only_if(self.has_own_rule(&short) && !included)
    }

    fn has_own_rule(&self, short: &[String]) -> bool {
        let rules = self.rules.as_ref();
        rules.is_some_and(|rules| short.iter().any(|short| rules.has_rule(short)))
    }

    /// Keeps what is selected if something of it is temporary, and else stops keeping it.
    pub(super) fn switch_keep(&mut self, key: &str) {
        let temporary = self.folder(key).is_some_and(|folder| {
            let mut chosen = folder.chosen().into_iter();
            chosen.any(|entry| folder.state_of(&entry.name).0.is_temporary())
        });
        match temporary {
            true => self.keep(key),
            false => self.stop_keeping(key),
        }
    }

    /// The menu beside the files of a folder.
    pub fn ground_menu(&self, folder: &Folder) -> Vec<Item> {
        vec![
            Item {
                inside: self.views(folder),
                ..Item::new("explorer.view", "View", "")
            },
            Item {
                inside: sorts(folder),
                ..Item::new("explorer.sort", "Sort by", "")
            },
            Item::new("explorer.try-again", "Refresh", ""),
            Item::line(),
            Item::new("explorer.paste", "Paste", "").only_if(self.can_paste()),
            self.undo_item(""),
            Item::line(),
            Item::new("explorer.new-folder", "New folder", ""),
            Item::new("explorer.new-file", "New text file", ""),
            Item::new("explorer.open-in-terminal", "Open in Terminal", ""),
            Item::line(),
            Item::new("explorer.properties", "Properties", ""),
        ]
    }

    /// The menu on a folder in the tree, which the window went to with the same click.
    pub fn tree_menu(&self, key: &str) -> Vec<Item> {
        let Some(folder) = self.folder(key) else {
            return self.place_menu(key);
        };
        let mut items = vec![
            Item::new("explorer.open-in-new-window", "Open in new window", ""),
            Item::new("explorer.open-in-terminal", "Open in Terminal", ""),
            Item::line(),
            Item::new("explorer.new-folder", "New folder", ""),
            Item::new("explorer.paste", "Paste", "").only_if(self.can_paste()),
        ];
        let here = |drive: &&Drive| drive.mounted.as_ref() == Some(&folder.path);
        if let Some(drive) = self.drives.iter().find(here) {
            items.push(Item::line());
            items.push(Item::new(
                format!("explorer.eject.{}", drive.id),
                "Eject",
                "",
            ));
        }
        items.push(Item::line());
        items.push(Item::new("explorer.properties", "Properties", ""));
        items
    }

    /// The menu in the computer, in the Trash, and in what was cleared away.
    pub fn place_menu(&self, key: &str) -> Vec<Item> {
        match self.window(key).map(|window| &window.what) {
            Some(Show::Computer(selected)) => {
                let all = self.in_computer();
                let chosen = selected.iter().find_map(|row| all.get(*row));
                let mut items = vec![
                    Item::new("explorer.open", "Open", "")
                        .bold()
                        .only_if(chosen.is_some()),
                    Item::new("explorer.open-in-new-window", "Open in new window", "")
                        .only_if(!matches!(chosen, Some(Node::Drive(_)))),
                ];
                let here = |drive: &&Drive| {
                    let place = drive
                        .mounted
                        .clone()
                        .map(|at| Node::Place(Place::Folder(at)));
                    place.is_some() && place.as_ref() == chosen
                };
                if let Some(drive) = self.drives.iter().find(here) {
                    items.push(Item::line());
                    items.push(Item::new(
                        format!("explorer.eject.{}", drive.id),
                        "Eject",
                        "",
                    ));
                }
                if chosen == Some(&Node::Place(Place::Trash)) {
                    items.push(Item::line());
                    items.push(
                        Item::new("trash.empty-all", "Empty the Trash", "")
                            .only_if(self.has_trash()),
                    );
                }
                items.push(Item::line());
                items.push(Item::new("explorer.properties", "Properties", ""));
                items
            }
            Some(Show::Trash(list)) => vec![
                Item::new("trash.put-back-chosen", "Put back", "")
                    .bold()
                    .only_if(!list.selected.is_empty() && !list.busy),
                Item::line(),
                Item::new("trash.empty-all", "Empty the Trash", "")
                    .only_if(list.count() > 0 && !list.busy),
                Item::line(),
                Item::new("explorer.properties", "Properties", ""),
            ],
            Some(Show::Cleared(list)) => {
                let some = !list.selected.is_empty() && !list.busy;
                vec![
                    Item::new("cleared.restore-chosen", "Bring back", "")
                        .bold()
                        .only_if(some),
                    Item::new("cleared.erase-chosen", "Erase now", "").only_if(some),
                    Item::line(),
                    Item::new("cleared.how-long", "How long they stay…", ""),
                ]
            }
            _ => Vec::new(),
        }
    }
}

fn sorts(folder: &Folder) -> Vec<Item> {
    let one = |id: &str, text: &str, sort| {
        Item::new(format!("explorer.sort.{id}"), text, "").dot(folder.look.sort == sort)
    };
    vec![
        one("name", "Name", Sort::Name),
        one("size", "Size", Sort::Size),
        one("type", "Type", Sort::Type),
        one("changed", "Changed", Sort::Changed),
        one("after-restart", "After restart", Sort::AfterRestart),
        one("repository", "Repository", Sort::Repository),
    ]
}

/// The same items in the menu bar, where they have their keys and nothing is bold.
fn with_keys(items: Vec<Item>) -> Vec<Item> {
    let keys = |id: &str| match id {
        "explorer.open" => "Alt+O",
        "explorer.rename" => "F2",
        "explorer.duplicate" => "Alt+D",
        "explorer.move-to-trash" => "Alt+T",
        "explorer.properties" => "Alt+Return",
        _ => "",
    };
    let with = |item: Item| Item {
        keys: keys(&item.id),
        bold: false,
        ..item
    };
    items
        .into_iter()
        // They are in the menu Edit.
        .scan(false, |edits, item| {
            let edit = item.id == "explorer.cut" || item.id == "explorer.copy";
            let skip = edit || *edits && item.is_line();
            *edits = edit;
            Some((!skip).then_some(item))
        })
        .flatten()
        .map(with)
        .collect()
}
