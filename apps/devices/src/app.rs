//! What the windows of Device Manager have in common: which devices there are, and what is open.

use crate::outside::{Here, Outside};
use crate::{sheet, view, words};
use doma_hardware::devices::{Device, Devices, Group};
use doma_toolkit::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const APP: AppInfo = AppInfo {
    id: "devices",
    name: "Device Manager",
};

pub enum Msg {
    /// The devices that are there. `true` if that is everything, and `false` if some answers are still to come.
    Found(Box<Devices>, bool),
    /// One came or went.
    Changed,
    /// Another app was asked to open. If that went wrong, this is why.
    Opened(Option<&'static str>),
}

/// How the tree is put together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum By {
    #[default]
    Sort,
    /// Each device below the one that it is plugged into.
    Connection,
}

/// A row of the tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    Computer,
    Group(Group),
    Device(String),
}

/// Properties of one device, in a window of their own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sheet {
    pub id: String,
    pub tab: usize,
    /// What is copied has serial numbers and addresses in it.
    pub private: bool,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Preferences {
    by: By,
}

/// Which parts of this computer were open before a restart.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    turned: BTreeSet<String>,
    chosen: Option<String>,
    sheets: Vec<Sheet>,
}

pub struct DeviceManager {
    outside: Box<dyn Outside>,
    pub(crate) found: Option<Devices>,
    looking: bool,
    /// Something changed while it was looking.
    again: bool,
    pub(crate) by: By,
    /// The rows that aren't as they are by themselves. Groups are closed, except those with a problem in them. The computer is
    /// open, and so is every device with others below it.
    turned: BTreeSet<String>,
    /// The name of the row, as in its ID.
    pub(crate) chosen: Option<String>,
    pub(crate) sheets: Vec<Sheet>,
    pub(crate) trouble: Option<&'static str>,
}

impl DeviceManager {
    pub fn new(start: Start, cx: &mut Cx<Msg>) -> DeviceManager {
        DeviceManager::with(Here::new(), start, cx)
    }

    /// With another computer, for tests.
    pub fn with(outside: impl Outside, start: Start, cx: &mut Cx<Msg>) -> DeviceManager {
        let saved: Saved = start.saved_as();
        let mut app = DeviceManager {
            outside: Box::new(outside),
            found: None,
            looking: false,
            again: false,
            by: cx.preferences_as::<Preferences>().by,
            turned: saved.turned,
            chosen: saved.chosen,
            sheets: saved.sheets,
            trouble: None,
        };
        app.outside.listen(cx);
        app.look(cx);
        app
    }

    fn look(&mut self, cx: &mut Cx<Msg>) {
        self.again = self.looking;
        if !self.looking {
            self.looking = true;
            self.outside.look(cx);
        }
    }

    /// The rows of the tree, from top to bottom.
    pub(crate) fn rows(&self) -> (Vec<Node>, Branches) {
        let Some(found) = &self.found else {
            return Default::default();
        };
        let below = |above: Option<&str>| -> Vec<Node> {
            let within = found.below(above);
            within
                .map(|device| Node::Device(device.id.clone()))
                .collect()
        };
        tree_rows(
            [Node::Computer],
            |node| match (node, self.by) {
                (Node::Computer, By::Sort) => {
                    let mut groups: Vec<Group> =
                        found.all.iter().map(|device| device.group).collect();
                    groups.dedup();
                    Some(groups.into_iter().map(Node::Group).collect())
                }
                (Node::Computer, By::Connection) => Some(below(None)),
                (Node::Group(group), _) => {
                    let within = found.all.iter().filter(|device| device.group == *group);
                    Some(
                        within
                            .map(|device| Node::Device(device.id.clone()))
                            .collect(),
                    )
                }
                (Node::Device(_), By::Sort) => None,
                (Node::Device(id), By::Connection) => {
                    Some(below(Some(id))).filter(|all| !all.is_empty())
                }
            },
            |node| self.is_open(node),
        )
    }

    fn is_open(&self, node: &Node) -> bool {
        let by_itself = match node {
            Node::Computer | Node::Device(_) => true,
            Node::Group(group) => {
                let mut problems = self.found.iter().flat_map(Devices::problems);
                problems.any(|device| device.group == *group)
            }
        };
        by_itself != self.turned.contains(&key(node))
    }

    fn turn(&mut self, node: &Node, open: bool) {
        if self.is_open(node) != open {
            let key = key(node);
            if !self.turned.remove(&key) {
                self.turned.insert(key);
            }
        }
    }

    /// The device that is selected in the tree.
    pub(crate) fn device(&self) -> Option<&Device> {
        let found = self.found.as_ref()?;
        found.get(self.chosen.as_deref()?.strip_prefix("device.")?)
    }

    fn show(&mut self, id: String) {
        if !self.sheets.iter().any(|sheet| sheet.id == id) {
            self.sheets.push(Sheet {
                id,
                tab: 0,
                private: false,
            });
        }
    }

    pub(crate) fn sheet(&self, window: &str) -> Option<(&Sheet, &Devices, &Device)> {
        let id = window.strip_prefix(sheet::WINDOW)?;
        let sheet = self.sheets.iter().find(|sheet| sheet.id == id)?;
        let found = self.found.as_ref()?;
        Some((sheet, found, found.get(id)?))
    }

    fn sheet_event(&mut self, event: &Event, cx: &mut Cx<Msg>) {
        let Some((sheet, found, device)) = self.sheet(&event.window) else {
            return;
        };
        let id = sheet.id.clone();
        let text = words::text(found, device, sheet.private);
        let step = words::step(device);
        let sheet = self.sheets.iter_mut().find(|sheet| sheet.id == id);
        match (event.id.as_str(), &event.what) {
            ("", What::Close | What::Cancel) | ("device.close", What::Activate) => {
                self.sheets.retain(|sheet| sheet.id != id);
            }
            ("device", What::Change(Value::Choice(tab))) => {
                if let Some(sheet) = sheet {
                    sheet.tab = *tab;
                }
            }
            ("device.private", What::Change(Value::Bool(on))) => {
                if let Some(sheet) = sheet {
                    sheet.private = *on;
                }
            }
            ("device.copy", What::Activate) => cx.copy(text),
            ("device.step", What::Activate) => self.go(step, cx),
            ("device.updates", What::Activate) => self.outside.open("updates", &[], cx),
            _ => {}
        }
    }

    fn go(&mut self, step: Option<words::Step>, cx: &mut Cx<Msg>) {
        if let Some(step) = step {
            self.outside.open(step.app, step.what, cx);
        }
    }
}

/// How a row is called in IDs and in what is saved.
pub(crate) fn key(node: &Node) -> String {
    match node {
        Node::Computer => "device.computer".into(),
        Node::Group(group) => format!("group.{}", format!("{group:?}").to_lowercase()),
        Node::Device(id) => format!("device.{id}"),
    }
}

impl App for DeviceManager {
    type Msg = Msg;
    const PREFERENCES: &'static str = APP.id;

    fn preferences(&self) -> serde_json::Value {
        serde_json::json!({ "by": self.by })
    }

    fn set_preferences(&mut self, cx: &mut Cx<Msg>) {
        self.by = cx.preferences_as::<Preferences>().by;
    }

    fn windows(&self) -> Vec<WindowSpec> {
        let mut windows = vec![view::spec()];
        let sheets = self.sheets.iter();
        windows.extend(sheets.filter_map(|sheet| {
            let device = self.found.as_ref()?.get(&sheet.id)?;
            Some(sheet::spec(&sheet.id, &words::name(device)))
        }));
        if self.trouble.is_some() {
            windows.push(WindowSpec::alert(view::TROUBLE, APP.name, view::MAIN));
        }
        windows
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        match (window, self.sheet(window)) {
            (view::MAIN, _) => view::main(self, cx),
            (view::TROUBLE, _) => alert(
                "alert",
                "warning",
                "This app can't be opened",
                self.trouble.unwrap_or_default(),
                [button("alert.ok", "OK").on_return().on_escape()],
            ),
            (_, Some((sheet, found, device))) => sheet::view(sheet, found, device, cx),
            _ => View::new(),
        }
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        if event.window == view::TROUBLE {
            if matches!(event.what, What::Activate | What::Close | What::Cancel) {
                self.trouble = None;
            }
            return;
        }
        if event.window != view::MAIN {
            return self.sheet_event(&event, cx);
        }
        match (event.id.as_str(), &event.what) {
            ("", What::Close) | ("devices.close", What::Activate) => cx.quit(),
            (view::LIST, What::Select(selection)) => {
                let row = selection
                    .single()
                    .and_then(|row| self.rows().0.get(row).map(key));
                self.chosen = row;
            }
            (view::LIST, What::Expand { row, open }) => {
                if let Some(node) = self.rows().0.get(*row) {
                    self.turn(node, *open);
                }
            }
            (view::LIST, What::Open(row)) => match self.rows().0.get(*row).cloned() {
                Some(Node::Device(id)) => self.show(id),
                Some(node) => {
                    let open = !self.is_open(&node);
                    self.turn(&node, open);
                }
                None => {}
            },
            (view::LIST, What::Typed(typed)) => {
                let rows = self.rows().0;
                let names: Vec<String> = rows.iter().map(|node| view::name(self, node)).collect();
                let now = rows.iter().position(|node| Some(key(node)) == self.chosen);
                let found =
                    typed.pick(&Selection::maybe(now), names.len(), |at| names[at].as_str());
                if let Some(row) = found.and_then(|found| found.single()) {
                    self.chosen = rows.get(row).map(key);
                    cx.reveal(view::MAIN, view::LIST, row);
                }
            }
            ("devices.properties", What::Activate) => {
                if let Some(id) = self.device().map(|device| device.id.clone()) {
                    self.show(id);
                }
            }
            ("devices.copy", What::Activate) => {
                if let (Some(found), Some(device)) = (&self.found, self.device()) {
                    cx.copy(words::text(found, device, false));
                }
            }
            ("devices.copy-all", What::Activate) => {
                if let Some(found) = &self.found {
                    cx.copy(words::list(found));
                }
            }
            ("devices.scan", What::Activate) => self.look(cx),
            ("devices.by-sort", What::Activate) => {
                self.by = By::Sort;
                cx.preferences_changed();
            }
            ("devices.by-connection", What::Activate) => {
                self.by = By::Connection;
                cx.preferences_changed();
            }
            ("devices.about", What::Activate) => self.outside.open("about", &[], cx),
            _ => {}
        }
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        match message {
            Msg::Found(found, is_all) => {
                self.found = Some(*found);
                if is_all {
                    self.looking = false;
                    let found = self.found.as_ref();
                    self.sheets
                        .retain(|sheet| found.is_some_and(|found| found.get(&sheet.id).is_some()));
                    if self.again {
                        self.look(cx);
                    }
                }
            }
            Msg::Changed => self.look(cx),
            Msg::Opened(trouble) => self.trouble = trouble,
        }
    }

    fn menu(&self, _: &str, _: &str) -> Vec<MenuItem> {
        view::row_menu(self)
    }

    fn row_of(&self, _: &str, list: &str, name: &str) -> Option<usize> {
        let name = name.strip_prefix("devices.").unwrap_or(name);
        let rows = (list == view::LIST).then(|| self.rows().0)?;
        rows.iter()
            .position(|node| key(node) == name || view::name(self, node) == name)
    }

    fn save(&self) -> serde_json::Value {
        let saved = Saved {
            turned: self.turned.clone(),
            chosen: self.chosen.clone(),
            sheets: self.sheets.clone(),
        };
        serde_json::to_value(saved).unwrap_or_default()
    }
}
