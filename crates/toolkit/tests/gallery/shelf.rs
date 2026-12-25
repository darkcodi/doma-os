//! Lists with groups and columns, an icon view and a tree, as one window. The gallery shows it, and
//! `tests/collections.rs` uses it.

use doma_toolkit::*;

pub const APP: AppInfo = AppInfo {
    id: "shelf",
    name: "Shelf",
};

#[derive(Clone, PartialEq, Debug)]
pub struct Item {
    pub name: String,
    pub folder: bool,
    pub kept: bool,
    pub size: u64,
}

pub struct Shelf {
    /// Kept ones first, each half in the order of the columns.
    pub items: Vec<Item>,
    pub columns: Columns,
    pub selection: Selection,
    pub open: Vec<String>,
    pub node: Selection,
    pub log: Vec<String>,
}

pub enum Msg {}

fn item(name: &str, kept: bool, size: u64) -> Item {
    Item {
        name: name.into(),
        folder: !name.contains('.'),
        kept,
        size,
    }
}

impl Shelf {
    pub fn new(start: Start, _: &mut Cx<Msg>) -> Shelf {
        let saved = start.saved.unwrap_or_default();
        let mut shelf = Shelf {
            items: vec![
                item("Desktop", true, 4),
                item("Documents", true, 31),
                item("Downloads", true, 12),
                item("Music", true, 208),
                item("Pictures", true, 640),
                item("Projects", true, 9),
                item("studio-notes.txt", true, 3),
                item("Builds", false, 5),
                item("Renders", false, 88),
                item("Scratch", false, 7),
                item("shopping.txt", false, 1),
            ],
            columns: Columns::new([
                Column::growing("name", "Name", 130.0),
                Column::new("kept", "After reboot", 118.0).unsorted(),
                Column::new("size", "Size", 78.0).right(),
            ])
            .sorted_by("name")
            .restored(&saved),
            selection: Selection::one(9),
            open: vec!["apps".into()],
            node: Selection::none(),
            log: Vec::new(),
        };
        shelf.sort();
        shelf
    }

    /// A shelf with very many things on it.
    pub fn huge(count: usize) -> Shelf {
        let items = (0..count)
            .map(|at| item(&format!("Item {at:06}"), at < count / 2, at as u64))
            .collect();
        Shelf {
            items,
            columns: Columns::new([
                Column::growing("name", "Name", 130.0),
                Column::new("kept", "After reboot", 118.0).unsorted(),
                Column::new("size", "Size", 78.0).right(),
            ])
            .sorted_by("name"),
            selection: Selection::none(),
            open: Vec::new(),
            node: Selection::none(),
            log: Vec::new(),
        }
    }

    pub fn sort(&mut self) {
        let (by, backwards) = self.columns.sort().unwrap_or(("name", false));
        let by_size = by == "size";
        self.items.sort_by(|a, b| {
            let order = if by_size {
                a.size.cmp(&b.size)
            } else {
                a.name.to_lowercase().cmp(&b.name.to_lowercase())
            };
            let order = if backwards { order.reverse() } else { order };
            b.kept.cmp(&a.kept).then(order)
        });
    }

    fn groups(&self, look: &Look) -> [Group; 2] {
        let kept = self.items.partition_point(|item| item.kept);
        [
            Group::kept(kept, look),
            Group::temporary(
                "Temporary",
                "Gone after the next reboot",
                self.items.len() - kept,
                look,
            ),
        ]
    }

    fn list(&self, cx: &ViewCx) -> View {
        let files = &cx.look().size.files;
        let columns = self.columns.fit(cx, "shelf.list");
        List::new("shelf.list", self.items.len())
            .name("Home")
            .selection(&self.selection)
            .many()
            .typing()
            .carries()
            .accepts(&["text/uri-list"])
            .columns(&columns)
            .groups(self.groups(cx.look()))
            .show(cx, |at| {
                let item = &self.items[at];
                let icon = icon_as(Icon {
                    name: if item.folder { "folder" } else { "text" }.into(),
                    size: cx.look().size.icon_small,
                    temporary: !item.kept,
                    dims: false,
                });
                let peg = if item.kept {
                    Part::PegKept
                } else {
                    Part::PegTemporary
                };
                let words = if item.kept { "Kept" } else { "Temporary" };
                let view = columns
                    .row(
                        cx,
                        [
                            row([icon.rigid(), text(item.name.as_str()).cut_middle().grow()])
                                .gap(files.icon_gap)
                                .paddings(0.0, 8.0, 0.0, 7.0),
                            row([
                                View::new().surface(peg).size(files.peg, files.peg).rigid(),
                                text(words),
                            ])
                            .gap(files.peg_gap),
                            text(format!("{} items", item.size)).soft(),
                        ],
                    )
                    .id(format!("shelf.item.{}", item.name))
                    .role(if item.folder {
                        Role::Folder
                    } else {
                        Role::File
                    })
                    .name(item.name.as_str())
                    .value(if item.kept { "persistent" } else { "temporary" })
                    .with_menu();
                if item.folder {
                    view.takes_drops()
                } else {
                    view
                }
            })
            .surface(Part::Sunk)
    }

    fn icons(&self, cx: &ViewCx) -> View {
        Icons::new("shelf.icons", self.items.len())
            .name("Home")
            .selection(&self.selection)
            .many()
            .typing()
            .groups(self.groups(cx.look()))
            .show(cx, |at| {
                let item = &self.items[at];
                let icon = if item.folder { "folder" } else { "text" };
                icon_cell(icon, &item.name, !item.kept, cx)
                    .id(format!("shelf.icon.{}", item.name))
                    .role(if item.folder {
                        Role::Folder
                    } else {
                        Role::File
                    })
            })
            .surface(Part::Sunk)
    }

    pub fn nodes(&self) -> (Vec<String>, Branches) {
        tree_rows(
            ["apps", "crates", "README.md"].map(String::from),
            |node| {
                let within: &[&str] = match node.as_str() {
                    "apps" => &["apps/files", "apps/settings"],
                    "apps/settings" => &["apps/settings/page.rs"],
                    "crates" => &["crates/look"],
                    _ => return None,
                };
                Some(within.iter().map(|name| name.to_string()).collect())
            },
            |node| self.open.contains(node),
        )
    }

    fn tree(&self, cx: &ViewCx) -> View {
        let (nodes, branches) = self.nodes();
        List::new("shelf.tree", nodes.len())
            .name("Source")
            .selection(&self.node)
            .tree(&branches)
            .show(cx, |at| {
                let node = &nodes[at];
                let name = node.rsplit('/').next().unwrap_or(node);
                let icon_name = if node.contains('.') { "code" } else { "folder" };
                row([icon(icon_name, 16.0), text(name).grow()])
                    .gap(6.0)
                    .id(format!("shelf.node.{node}"))
                    .name(name)
            })
            .surface(Part::Sunk)
    }

    pub fn show(&self, cx: &ViewCx) -> View {
        column([
            self.list(cx),
            row([
                self.icons(cx).share(3.0),
                column([
                    List::new("shelf.titles", 4)
                        .name("Titles")
                        .groups([
                            Group::titled("On this computer", 1).below(4.0),
                            Group::titled("On others", 3),
                        ])
                        .show(cx, |at| {
                            text(format!("Computer {at}")).paddings(0.0, 8.0, 0.0, 16.0)
                        })
                        .surface(Part::Sunk),
                    self.tree(cx),
                ])
                .gap(12.0)
                .share(2.0),
            ])
            .gap(12.0)
            .align(Align::Stretch)
            .grow(),
        ])
        .gap(12.0)
        .padding(12.0)
    }

    pub fn told(&mut self, event: &Event, cx: &mut Cx<impl Send + 'static>) -> bool {
        match (event.id.as_str(), &event.what) {
            ("shelf.list" | "shelf.icons", What::Select(selection)) => {
                self.selection = selection.clone();
            }
            ("shelf.list", What::Columns(columns)) => {
                let resort = columns.sort() != self.columns.sort();
                self.columns = columns.clone();
                if resort {
                    self.selection = Selection::none();
                    self.sort();
                }
            }
            (list @ ("shelf.list" | "shelf.icons"), What::Typed(typed)) => {
                let name = |at: usize| self.items[at].name.as_str();
                if let Some(next) = typed.pick(&self.selection, self.items.len(), name) {
                    cx.reveal(event.window.as_str(), list, next.lead.unwrap_or(0));
                    self.selection = next;
                }
            }
            ("shelf.tree", What::Select(selection)) => self.node = selection.clone(),
            ("shelf.tree", What::Expand { row, open }) => {
                let node = self.nodes().0[*row].clone();
                self.open.retain(|other| *other != node);
                if *open {
                    self.open.push(node);
                }
            }
            (id, what) if id.starts_with("shelf.") => self.log.push(format!("{id} {what:?}")),
            _ => return false,
        }
        true
    }
}

impl App for Shelf {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        vec![WindowSpec::new("shelf", "Shelf", 640.0, 700.0)]
    }

    fn view(&self, _: &str, cx: &ViewCx) -> View {
        self.show(cx)
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        self.told(&event, cx);
    }

    fn message(&mut self, message: Msg, _: &mut Cx<Msg>) {
        match message {}
    }

    fn row_of(&self, _: &str, list: &str, name: &str) -> Option<usize> {
        match list {
            "shelf.tree" => self.nodes().0.iter().position(|node| node == name),
            _ => self.items.iter().position(|item| item.name == name),
        }
    }

    fn save(&self) -> serde_json::Value {
        self.columns.saved()
    }
}
