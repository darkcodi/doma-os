//! What the windows have in common: the printers, what waits for them, and what is open.

use crate::bring::{End, Stage as Step};
use crate::driver::Need;
use crate::outside::{Here, Known, Outside};
use crate::{add, queue, sheet, view};
use doma_printing::drivers::Driver;
use doma_printing::{Act, Found, Look, Printer, Stage, State, Trouble, address_of, words};
use doma_toolkit::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::Duration;

pub const APP: AppInfo = AppInfo {
    id: "printers",
    name: "Printers",
};

pub enum Msg {
    /// What the profile says. `None` if nobody answers.
    Known(Option<Known>),
    Look(Result<Look, Trouble>),
    Did(Result<(), Trouble>),
    /// The printers that are switched on, as far as they have answered in this turn.
    Found {
        turn: u64,
        list: Vec<Found>,
        over: bool,
    },
    NotFound {
        turn: u64,
        trouble: Trouble,
    },
    /// Time for the next look, if the list still shows.
    LookAgain(u64),
    Added(u64, Result<String, Trouble>),
    /// How far the driver of a printer is.
    Brings {
        turn: u64,
        stage: Step,
        percent: Option<u8>,
    },
    Brought(u64, End),
    AddedWithDriver(u64, Result<String, Trouble>),
    GaveBack(Result<(), String>),
    Said,
    TurnedOn(Result<(), String>),
    Opened(bool),
}

/// Whether there is something to print with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Printing {
    Off,
    /// It is in the profile, and not activated yet.
    Waits,
    On,
}

/// How the printers are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Shape {
    #[default]
    Large,
    Details,
}

/// A window with what waits for a printer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Queue {
    pub id: String,
    /// The number of a document.
    pub chosen: Option<i32>,
    /// The line at the bottom is hidden.
    #[serde(skip)]
    pub short: bool,
}

/// The properties of a printer. What is typed counts when the field is left.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sheet {
    pub id: String,
    pub name: Option<String>,
    pub place: Option<String>,
}

/// **Add Printer**.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Wizard {
    pub page: Page,
    /// Answers of an earlier look, or of a page that somebody has left, don't count.
    pub turn: u64,
    pub found: Vec<Found>,
    /// By its address.
    pub chosen: Option<String>,
    /// Has looked everywhere once.
    pub looked: bool,
    /// The window can be seen, so it is worth looking.
    pub hidden: bool,
    pub typed: String,
    /// CUPS asks the printer with this name what it can do.
    pub asks: Option<String>,
    pub trouble: Option<Trouble>,
    /// The trouble is about the last look for printers, and over with the next one that works.
    pub lost: bool,
    /// The printer that was added, until the last page is done.
    pub added: Option<String>,
    pub name: String,
    pub default: bool,
    pub test: bool,
    /// For a printer that needs a driver.
    pub need: Need,
    /// Its window is closed, and what it has begun goes on.
    pub away: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Page {
    #[default]
    Which,
    Address,
    /// The driver that fits.
    Driver,
    /// The list by maker and model.
    Model,
    NoDriver,
    /// The driver is brought into the system.
    Bringing,
    Ready,
}

/// A message or a question in front of the folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    /// A title and a sentence.
    Say(String, String),
    /// Whether this printer should go, and if it is the last one with its driver, whether that should go, `too`.
    Remove {
        id: String,
        driver: Option<Driver>,
        too: bool,
    },
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
struct Choices {
    shape: Shape,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    status_bars: BTreeMap<String, bool>,
}

impl Choices {
    fn apply(&self, queues: &mut [Queue]) {
        for queue in queues {
            queue.short = self.status_bars.get(&queue.id) == Some(&false);
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    chosen: Option<String>,
    queues: Vec<Queue>,
    sheets: Vec<Sheet>,
    /// The folder itself isn't open, only a window of a printer.
    closed: bool,
}

/// The icon that isn't a printer.
pub const ADD: &str = "add";
/// After a look for printers.
const PAUSE: Duration = Duration::from_secs(4);

pub struct Printers {
    pub(crate) outside: Box<dyn Outside>,
    pub(crate) known: Option<Known>,
    pub(crate) look: Option<Look>,
    pub(crate) trouble: Option<Trouble>,
    pub(crate) shape: Shape,
    status_bars: BTreeMap<String, bool>,
    /// The ID of a printer, or [`ADD`].
    pub(crate) chosen: Option<String>,
    pub(crate) queues: Vec<Queue>,
    pub(crate) sheets: Vec<Sheet>,
    pub(crate) wizard: Option<Wizard>,
    pub(crate) ask: Option<Ask>,
    /// What somebody types into the address bar.
    pub(crate) typed: Option<String>,
    /// The folder isn't open.
    closed: bool,
    pub(crate) turns: u64,
    /// Balloons and drivers that are on their way out. The program stays until they are.
    pub(crate) owes: usize,
}

impl Printers {
    pub fn new(start: Start, cx: &mut Cx<Msg>) -> Printers {
        Printers::with(Here::new(), start, cx)
    }

    /// With another computer, for tests.
    pub fn with(outside: impl Outside, start: Start, cx: &mut Cx<Msg>) -> Printers {
        let mut saved: Saved = start.saved_as();
        let choices: Choices = cx.preferences_as();
        choices.apply(&mut saved.queues);
        let mut app = Printers {
            outside: Box::new(outside),
            known: None,
            look: None,
            trouble: None,
            shape: choices.shape,
            status_bars: choices.status_bars,
            chosen: saved.chosen,
            queues: saved.queues,
            sheets: saved.sheets,
            wizard: None,
            ask: None,
            typed: None,
            closed: saved.closed,
            turns: 0,
            owes: 0,
        };
        app.outside.listen(cx);
        app.begin(cx);
        if start.saved.is_none() || !start.args.is_empty() {
            app.go(&start.args, cx);
        }
        app
    }

    /// Follows the print service, once there is one.
    fn begin(&mut self, cx: &mut Cx<Msg>) {
        if self.outside.is_there() {
            self.outside.follow(self.look.is_none(), cx);
        } else if self.look.is_some() && !self.is_bringing() {
            // Printing was turned off. What was known about printers counts no longer.
            (self.look, self.trouble, self.wizard) = (None, None, None);
            self.queues.clear();
            self.sheets.clear();
        }
    }

    /// A driver gets into the system, and the print service starts again meanwhile.
    fn is_bringing(&self) -> bool {
        let wizard = self.wizard.as_ref();
        wizard.is_some_and(|wizard| wizard.page == Page::Bringing)
    }

    /// `doma:printers/queue/<id>`, `doma:printers/properties/<id>` and `doma:printers/add`. Everything else is the folder.
    fn go(&mut self, files: &[String], cx: &mut Cx<Msg>) {
        let address = files.first().map(String::as_str).unwrap_or_default();
        let place = address.strip_prefix("doma:printers/").unwrap_or_default();
        match place.split_once('/').unwrap_or((place, "")) {
            ("queue", id) if !id.is_empty() => {
                // A window for one printer needs no folder behind it.
                let is_first = self.look.is_none() && self.queues.is_empty();
                self.closed |= is_first && self.outside.is_there();
                self.show_queue(id, cx);
            }
            ("properties", id) if !id.is_empty() => {
                self.closed = false;
                self.show_sheet(id);
            }
            ("add", _) => {
                self.closed = false;
                self.begin_adding(cx);
            }
            _ => self.closed = false,
        }
    }

    pub fn printing(&self) -> Printing {
        match self.known {
            // Somebody can also switch it on with Nix code of their own, without the setting.
            _ if self.outside.is_there() => Printing::On,
            Some(Known { on: true, .. }) => Printing::Waits,
            _ => Printing::Off,
        }
    }

    /// Those that somebody has added. One that an app has found for itself is gone again soon.
    pub(crate) fn printers(&self) -> Vec<&Printer> {
        let all = self.look.iter().flat_map(|look| &look.printers);
        let hidden = self
            .wizard
            .as_ref()
            .and_then(|wizard| wizard.added.as_deref());
        all.filter(|printer| !printer.temporary && Some(printer.id.as_str()) != hidden)
            .collect()
    }

    pub(crate) fn printer(&self, id: &str) -> Option<&Printer> {
        self.look.as_ref()?.printer(id)
    }

    /// The printer that is selected in the folder.
    pub(crate) fn selected(&self) -> Option<&Printer> {
        self.printer(self.chosen.as_deref()?)
    }

    /// The rows of the folder: **Add Printer**, and every printer.
    fn rows(&self) -> Vec<String> {
        let ids = self
            .printers()
            .into_iter()
            .map(|printer| printer.id.clone());
        std::iter::once(ADD.to_owned()).chain(ids).collect()
    }

    pub(crate) fn row(&self) -> Option<usize> {
        let chosen = self.chosen.as_deref()?;
        self.rows().iter().position(|id| id == chosen)
    }

    fn show_queue(&mut self, id: &str, cx: &mut Cx<Msg>) {
        if !self.queues.iter().any(|queue| queue.id == id) {
            self.queues.push(Queue {
                id: id.into(),
                chosen: None,
                short: self.status_bars.get(id) == Some(&false),
            });
        }
        cx.raise(format!("{}{id}", queue::WINDOW));
    }

    fn show_sheet(&mut self, id: &str) {
        if !self.sheets.iter().any(|sheet| sheet.id == id) {
            self.sheets.push(Sheet {
                id: id.into(),
                name: None,
                place: None,
            });
        }
    }

    fn begin_adding(&mut self, cx: &mut Cx<Msg>) {
        if let Some(wizard) = &mut self.wizard {
            // It may still be at work.
            wizard.away = false;
        }
        if self.printing() == Printing::On && self.wizard.is_none() {
            self.wizard = Some(Wizard {
                test: true,
                ..Wizard::default()
            });
            self.search(cx);
        }
    }

    /// Looks for printers, as long as somebody sees the list.
    fn search(&mut self, cx: &mut Cx<Msg>) {
        let Some(wizard) = &mut self.wizard else {
            return;
        };
        if wizard.page == Page::Which && !wizard.hidden && wizard.asks.is_none() {
            self.turns += 1;
            wizard.turn = self.turns;
            self.outside.find(self.turns, cx);
        }
    }

    /// Asks CUPS to add the printer with this address.
    fn add(&mut self, address: String, name: String, place: String, cx: &mut Cx<Msg>) {
        let Some(wizard) = &mut self.wizard else {
            return;
        };
        self.turns += 1;
        wizard.turn = self.turns;
        (wizard.trouble, wizard.lost) = (None, false);
        wizard.asks = Some(name.clone());
        wizard.name = name.clone();
        self.outside.add(self.turns, address, name, place, cx);
    }

    fn next(&mut self, cx: &mut Cx<Msg>) {
        let is_first = self.printers().is_empty();
        let Some(wizard) = &mut self.wizard else {
            return;
        };
        if wizard.asks.is_some() {
            return;
        }
        match wizard.page {
            Page::Which => {
                let chosen = wizard.chosen.clone();
                let mut found = wizard.found.iter();
                let found = found.find(|found| Some(&found.address) == chosen.as_ref());
                let Some(found) = found.cloned() else { return };
                wizard.name.clone_from(&found.name);
                wizard.default = is_first;
                match found.needs_driver {
                    true => (wizard.need, wizard.page) = Need::of(&found),
                    false => self.add(found.address, found.name, found.place, cx),
                }
            }
            Page::Address => {
                let Some(address) = address_of(&wizard.typed) else {
                    wizard.trouble = Some(Trouble::Unreachable);
                    return;
                };
                let host = address.split('/').nth(2).unwrap_or_default().to_owned();
                wizard.default = is_first;
                self.add(address, host, String::new(), cx);
            }
            Page::Ready => self.finish(cx),
            Page::Driver | Page::Model => self.go_on_with_driver(cx),
            Page::NoDriver | Page::Bringing => {}
        }
    }

    /// The last page is done.
    pub(crate) fn finish(&mut self, cx: &mut Cx<Msg>) {
        let Some(wizard) = self.wizard.take() else {
            return;
        };
        let Some(id) = wizard.added else { return };
        let place = self
            .printer(&id)
            .map(|printer| printer.place.clone())
            .unwrap_or_default();
        if let Some(name) = words::name(&wizard.name) {
            let id = id.clone();
            self.act(Act::Describe { id, name, place }, cx);
        }
        if wizard.default {
            self.act(Act::MakeDefault(id.clone()), cx);
        }
        if wizard.test {
            self.act(Act::TestPage(id.clone()), cx);
        }
        self.chosen = Some(id);
    }

    /// Leaves the last page without **Finish**. Then the printer goes, too.
    fn take_back(&mut self, cx: &mut Cx<Msg>) {
        let added = self.wizard.as_mut().and_then(|wizard| wizard.added.take());
        if let Some(id) = added {
            self.discard(id, cx);
        }
    }

    fn add_event(&mut self, event: &Event, cx: &mut Cx<Msg>) {
        if self.driver_event(event, cx) {
            return;
        }
        let Some(wizard) = &mut self.wizard else {
            return;
        };
        match (event.id.as_str(), &event.what) {
            ("", What::Close | What::Cancel) | ("add.cancel", What::Activate) => {
                self.take_back(cx);
                self.stop_bringing(cx);
                self.wizard = None;
            }
            ("add.back", What::Activate) => {
                self.take_back(cx);
                if let Some(wizard) = &mut self.wizard {
                    (wizard.page, wizard.trouble) = (Page::Which, None);
                }
                self.search(cx);
            }
            ("add.next", What::Activate)
            | (add::LIST, What::Open(_))
            | ("add.address" | "add.name", What::Submit) => self.next(cx),
            ("add.by-address", What::Activate) => {
                (wizard.page, wizard.trouble) = (Page::Address, None);
            }
            (add::LIST, What::Select(selection)) => {
                let row = selection.single().and_then(|at| wizard.found.get(at));
                wizard.chosen = row.map(|found| found.address.clone());
            }
            ("add.address", What::Change(Value::Text(text))) => {
                (wizard.typed, wizard.trouble) = (text.clone(), None);
            }
            ("add.name", What::Change(Value::Text(text))) => wizard.name = text.clone(),
            ("add.default", What::Change(Value::Bool(on))) => wizard.default = *on,
            ("add.test", What::Change(Value::Bool(on))) => wizard.test = *on,
            ("", What::Shown(shown)) => {
                let again = wizard.hidden && *shown;
                wizard.hidden = !shown;
                if again {
                    self.search(cx);
                }
            }
            _ => {}
        }
    }

    pub(crate) fn queue(&self, window: &str) -> Option<(&Queue, &Printer)> {
        let id = window.strip_prefix(queue::WINDOW)?;
        let queue = self.queues.iter().find(|queue| queue.id == id)?;
        Some((queue, self.printer(id)?))
    }

    fn queue_event(&mut self, event: &Event, cx: &mut Cx<Msg>) {
        let Some((queue, _)) = self.queue(&event.window) else {
            return;
        };
        let id = queue.id.clone();
        let look = self.look.as_ref();
        let numbers: Vec<i32> = look
            .into_iter()
            .flat_map(|look| look.of(&id))
            .map(|document| document.number)
            .collect();
        let chosen = queue.chosen.filter(|number| numbers.contains(number));
        let act = match (event.id.as_str(), &event.what) {
            ("", What::Close) | ("queue.close", What::Activate) => {
                self.queues.retain(|queue| queue.id != id);
                return;
            }
            (queue::LIST, What::Select(selection)) => {
                let row = selection.single().and_then(|at| numbers.get(at)).copied();
                if let Some(queue) = self.queues.iter_mut().find(|queue| queue.id == id) {
                    queue.chosen = row;
                }
                return;
            }
            ("queue.status-bar", What::Activate) => {
                if let Some(queue) = self.queues.iter_mut().find(|queue| queue.id == id) {
                    queue.short = !queue.short;
                    if doma_profile::printer_id(&id) {
                        self.status_bars.insert(id, !queue.short);
                        cx.preferences_changed();
                    }
                }
                return;
            }
            ("queue.about", What::Activate) => return self.outside.open("about", Vec::new(), cx),
            // Without a document, the tools are for the printer.
            ("queue.pause", What::Activate) => match chosen {
                Some(number) => Act::Hold(number),
                None => Act::Pause(id),
            },
            ("queue.go-on", What::Activate) => match chosen {
                Some(number) => Act::Release(number),
                None => Act::GoOn(id),
            },
            ("queue.again", What::Activate) => match chosen {
                Some(number) => Act::StartAgain(number),
                None => return,
            },
            ("queue.cancel", What::Activate) => match chosen {
                Some(number) => Act::Cancel(number),
                None => return,
            },
            ("queue.cancel-all", What::Activate) => Act::CancelAll(id),
            (name, What::Activate) => {
                let what = name.strip_prefix("queue.printer.").unwrap_or_default();
                return self.do_with(what, &id, cx);
            }
            _ => return,
        };
        self.act(act, cx);
    }

    fn act(&mut self, act: Act, cx: &mut Cx<Msg>) {
        self.owes += 1;
        self.outside.act(act, false, cx);
    }

    fn discard(&mut self, id: String, cx: &mut Cx<Msg>) {
        self.owes += 1;
        self.outside.act(Act::Remove(id), true, cx);
    }

    pub(crate) fn sheet(&self, window: &str) -> Option<(&Sheet, &Printer)> {
        let id = window.strip_prefix(sheet::WINDOW)?;
        let sheet = self.sheets.iter().find(|sheet| sheet.id == id)?;
        Some((sheet, self.printer(id)?))
    }

    /// Writes down what was typed. An empty name isn't one.
    fn describe(&mut self, id: &str, cx: &mut Cx<Msg>) {
        let Some(printer) = self.printer(id).cloned() else {
            return;
        };
        let Some(sheet) = self.sheets.iter_mut().find(|sheet| sheet.id == id) else {
            return;
        };
        let name = sheet.name.take().and_then(|name| words::name(&name));
        let name = name.unwrap_or_else(|| printer.name.clone());
        let place = sheet.place.take().unwrap_or_else(|| printer.place.clone());
        if name != printer.name || place != printer.place {
            // It shows at once, and not only when CUPS says so.
            let look = self.look.iter_mut().flat_map(|look| &mut look.printers);
            for printer in look.filter(|printer| printer.id == id) {
                (printer.name, printer.place) = (name.clone(), place.clone());
            }
            let id = id.to_owned();
            self.act(Act::Describe { id, name, place }, cx);
        }
    }

    fn sheet_event(&mut self, event: &Event, cx: &mut Cx<Msg>) {
        let Some((sheet, printer)) = self.sheet(&event.window) else {
            return;
        };
        let (id, is_default) = (sheet.id.clone(), printer.default);
        let sheet = self.sheets.iter_mut().find(|sheet| sheet.id == id);
        match (event.id.as_str(), &event.what) {
            ("", What::Close | What::Cancel) | ("printer.close", What::Activate) => {
                self.describe(&id, cx);
                self.sheets.retain(|sheet| sheet.id != id);
            }
            ("printer.name", What::Change(Value::Text(text))) => {
                if let Some(sheet) = sheet {
                    sheet.name = Some(text.clone());
                }
            }
            ("printer.place", What::Change(Value::Text(text))) => {
                if let Some(sheet) = sheet {
                    sheet.place = Some(text.clone());
                }
            }
            ("printer.name" | "printer.place", What::Leave | What::Submit) => {
                self.describe(&id, cx);
            }
            ("printer.default", What::Change(Value::Bool(true))) if !is_default => {
                self.do_with("default", &id, cx);
            }
            ("printer.test", What::Activate) => self.do_with("test", &id, cx),
            _ => {}
        }
    }

    /// Something that one can do with a printer, from the menus, the links and its icon.
    fn do_with(&mut self, what: &str, id: &str, cx: &mut Cx<Msg>) {
        if self.printer(id).is_none() {
            return;
        }
        let id = id.to_owned();
        let act = match what {
            "open" => return self.show_queue(&id, cx),
            "properties" => return self.show_sheet(&id),
            "remove" => {
                let driver = self.only_one_with_driver(&id);
                let too = false;
                return self.ask = Some(Ask::Remove { id, driver, too });
            }
            "pause" => Act::Pause(id),
            "go-on" => Act::GoOn(id),
            "default" => Act::MakeDefault(id),
            "test" => Act::TestPage(id),
            _ => return,
        };
        self.act(act, cx);
    }

    fn ask_event(&mut self, event: &Event, cx: &mut Cx<Msg>) {
        let ends = matches!(event.what, What::Activate | What::Close | What::Cancel);
        let is_yes = (event.id.as_str(), &event.what) == ("ask.remove", &What::Activate);
        if let (What::Change(Value::Bool(on)), Some(Ask::Remove { too, .. })) =
            (&event.what, &mut self.ask)
        {
            *too = *on;
        }
        if let (true, Some(Ask::Remove { id, driver, too })) = (is_yes, &self.ask) {
            self.owes += 1;
            self.outside.act(Act::Remove(id.clone()), false, cx);
            if let (Some(driver), true) = (driver, too) {
                self.owes += 1;
                self.outside.give_back(*driver, cx);
            }
        }
        if ends {
            self.ask = None;
        }
    }

    fn main_event(&mut self, event: &Event, cx: &mut Cx<Msg>) {
        match (event.id.as_str(), &event.what) {
            ("", What::Close) | ("printers.close", What::Activate) => self.closed = true,
            (view::LIST, What::Select(selection)) => {
                let rows = self.rows();
                self.chosen = selection.single().and_then(|at| rows.get(at).cloned());
            }
            (view::LIST, What::Open(at)) => match self.rows().get(*at).map(String::as_str) {
                Some(ADD) => self.begin_adding(cx),
                Some(id) => self.show_queue(id, cx),
                None => {}
            },
            (view::LIST, What::Typed(typed)) => {
                let names: Vec<String> = std::iter::once("Add Printer".to_owned())
                    .chain(self.printers().iter().map(|printer| printer.name.clone()))
                    .collect();
                if let Some(at) = typed.find(self.row(), names.len(), |at| &names[at]) {
                    self.chosen = self.rows().get(at).cloned();
                    cx.reveal(view::MAIN, view::LIST, at);
                }
            }
            ("printers.address", What::Change(Value::Text(text))) => {
                self.typed = Some(text.clone());
            }
            ("printers.address", What::Submit) | ("printers.address.go", What::Activate) => {
                let typed = self.typed.take().unwrap_or_default();
                let typed = typed.trim();
                let is_folder = typed.starts_with(['/', '~']);
                if !typed.is_empty() && !typed.eq_ignore_ascii_case(APP.name) {
                    let app = if is_folder { "explorer" } else { "settings" };
                    self.outside.open(app, vec![typed.to_owned()], cx);
                }
            }
            ("printers.add", What::Activate) => self.begin_adding(cx),
            ("printers.on", What::Activate) => self.outside.turn_on(cx),
            ("printers.try-again", What::Activate) => {
                self.trouble = None;
                self.begin(cx);
            }
            ("printers.large" | "printers.details", What::Activate) => {
                self.shape = if event.id == "printers.large" {
                    Shape::Large
                } else {
                    Shape::Details
                };
                cx.preferences_changed();
            }
            ("printers.back" | "printers.up" | "printers.panel", What::Activate) => {
                self.outside.open("settings", Vec::new(), cx);
            }
            ("printers.services", What::Activate) => {
                self.outside
                    .open("services", vec!["doma:services/cups".into()], cx);
            }
            ("printers.changes" | "printers.committed", What::Activate) => {
                self.outside.open("changes", Vec::new(), cx)
            }
            ("printers.events", What::Activate) => self.outside.open("events", Vec::new(), cx),
            ("printers.search", What::Activate) => self.outside.open("search", Vec::new(), cx),
            ("printers.about", What::Activate) => self.outside.open("about", Vec::new(), cx),
            (name, What::Activate) => {
                // The links at the left do the same as the menus.
                let what = name.strip_prefix("printers.do.");
                let what = what.or_else(|| name.strip_prefix("printers.link."));
                let what = what.map(str::to_owned);
                let id = self.selected().map(|printer| printer.id.clone());
                if let (Some(what), Some(id)) = (what, id) {
                    self.do_with(&what, &id, cx);
                }
            }
            _ => {}
        }
    }

    /// What was asked for didn't happen.
    fn refuse(&mut self, trouble: Trouble) {
        let title = "The printer didn't do that".to_owned();
        self.ask = Some(Ask::Say(title, words::trouble(trouble).into()));
    }
}

/// Whether somebody can pause it.
pub(crate) fn goes(printer: &Printer) -> bool {
    printer.state != State::Paused
}

/// Whether a document can be paused, go on, or begin again.
pub(crate) fn can(stage: Stage) -> (bool, bool, bool) {
    let open = stage < Stage::Printed;
    (open && stage != Stage::Held, stage == Stage::Held, open)
}

impl App for Printers {
    type Msg = Msg;
    const PREFERENCES: &'static str = "printers";

    fn preferences(&self) -> serde_json::Value {
        serde_json::json!(Choices {
            shape: self.shape,
            status_bars: self.status_bars.clone()
        })
    }

    fn set_preferences(&mut self, cx: &mut Cx<Msg>) {
        let choices: Choices = cx.preferences_as();
        choices.apply(&mut self.queues);
        self.shape = choices.shape;
        self.status_bars = choices.status_bars;
    }

    fn windows(&self) -> Vec<WindowSpec> {
        let mut windows = Vec::new();
        if !self.closed {
            windows.push(view::spec());
        }
        let parent = if self.closed { "" } else { view::MAIN };
        let queues = self.queues.iter();
        windows.extend(queues.filter_map(|queue| {
            let printer = self.printer(&queue.id)?;
            Some(queue::spec(&queue.id, &printer.name))
        }));
        let sheets = self.sheets.iter();
        windows.extend(sheets.filter_map(|sheet| {
            let printer = self.printer(&sheet.id)?;
            Some(sheet::spec(&sheet.id, &printer.name, parent))
        }));
        if self.wizard.as_ref().is_some_and(|wizard| !wizard.away) {
            windows.push(add::spec(parent));
        }
        match &self.ask {
            Some(Ask::Say(title, _)) => {
                windows.push(WindowSpec::alert(view::ASK, title.as_str(), parent));
            }
            Some(Ask::Remove { .. }) => {
                windows.push(WindowSpec::alert(view::ASK, "Remove Printer", parent));
            }
            None => {}
        }
        windows
    }

    /// CUPS may have to start for a window that is only about one printer.
    fn stays_without_windows(&self) -> bool {
        let starts = self.look.is_none() && self.trouble.is_none() && self.outside.is_there();
        // A driver is still brought, and then the printer is added.
        starts || self.is_bringing() || self.owes > 0
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        match window {
            view::MAIN => view::main(self, cx),
            view::ASK => view::ask(self),
            add::WINDOW => match &self.wizard {
                Some(wizard) => add::view(wizard, self.known.as_ref(), cx),
                None => View::new(),
            },
            _ => match (self.queue(window), self.sheet(window), &self.look) {
                (Some((queue, printer)), _, Some(look)) => queue::view(queue, printer, look, cx),
                (_, Some((sheet, printer)), _) => sheet::view(sheet, printer),
                _ => View::new(),
            },
        }
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        match event.window.as_str() {
            view::MAIN => self.main_event(&event, cx),
            view::ASK => self.ask_event(&event, cx),
            add::WINDOW => self.add_event(&event, cx),
            window if window.starts_with(queue::WINDOW) => self.queue_event(&event, cx),
            _ => self.sheet_event(&event, cx),
        }
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        match message {
            Msg::Known(known) => {
                self.known = known;
                self.begin(cx);
            }
            Msg::Look(Ok(look)) => {
                let is_there = |id: &str| look.printer(id).is_some();
                self.queues.retain(|queue| is_there(&queue.id));
                self.sheets.retain(|sheet| is_there(&sheet.id));
                (self.look, self.trouble) = (Some(look), None);
                // Its printer is gone, and there is nothing else to show.
                self.closed &= !self.queues.is_empty() || !self.sheets.is_empty();
            }
            Msg::Look(Err(trouble)) => {
                self.trouble = Some(trouble);
                self.closed &= self.look.is_some();
            }
            Msg::Did(done) => {
                self.owes = self.owes.saturating_sub(1);
                if let Err(trouble) = done {
                    self.refuse(trouble);
                }
            }
            Msg::Found { turn, list, over } => {
                let known: Vec<String> = self
                    .printers()
                    .iter()
                    .map(|printer| printer.address.clone())
                    .collect();
                let Some(wizard) = self.wizard.as_mut().filter(|wizard| wizard.turn == turn) else {
                    return;
                };
                let new = list
                    .into_iter()
                    .filter(|found| !known.contains(&found.address));
                let mut new: Vec<Found> = new.collect();
                if !over {
                    // Those from the last look stay until this one is over.
                    let old = wizard.found.iter();
                    let old = old.filter(|old| !new.iter().any(|new| new.address == old.address));
                    let old: Vec<Found> = old.cloned().collect();
                    new.extend(old);
                    // In the same order as at the end, or a row would move away under the pointer.
                    new.sort_by_key(Found::order);
                }
                wizard.found = new;
                if std::mem::take(&mut wizard.lost) {
                    wizard.trouble = None;
                }
                if wizard.chosen.is_none() {
                    wizard.chosen = wizard.found.first().map(|found| found.address.clone());
                }
                if over {
                    wizard.looked = true;
                    cx.after(PAUSE, Msg::LookAgain(turn));
                }
            }
            Msg::NotFound { turn, trouble } => {
                if let Some(wizard) = self.wizard.as_mut().filter(|wizard| wizard.turn == turn) {
                    (wizard.trouble, wizard.lost, wizard.looked) = (Some(trouble), true, true);
                    cx.after(PAUSE, Msg::LookAgain(turn));
                }
            }
            Msg::LookAgain(turn) => {
                if self
                    .wizard
                    .as_ref()
                    .is_some_and(|wizard| wizard.turn == turn)
                {
                    self.search(cx);
                }
            }
            Msg::Added(turn, added) => {
                let ours = self.wizard.as_mut().filter(|wizard| wizard.turn == turn);
                match (ours, added) {
                    (Some(wizard), Ok(id)) => {
                        wizard.asks = None;
                        (wizard.page, wizard.added) = (Page::Ready, Some(id));
                    }
                    (Some(wizard), Err(Trouble::NeedsDriver)) => {
                        // It has answered, but it can't say what it is.
                        wizard.asks = None;
                        let mut found = wizard.found.iter();
                        let found =
                            found.find(|found| Some(&found.address) == wizard.chosen.as_ref());
                        (wizard.need, wizard.page) = match (wizard.page, found) {
                            (Page::Which, Some(found)) => Need::of(found),
                            _ => {
                                let address = address_of(&wizard.typed).unwrap_or_default();
                                (Need::at(address), Page::Model)
                            }
                        };
                    }
                    (Some(wizard), Err(trouble)) => {
                        wizard.asks = None;
                        wizard.trouble = Some(trouble);
                        self.search(cx);
                    }
                    // Nobody waits for it any more.
                    (None, Ok(id)) => self.discard(id, cx),
                    (None, Err(_)) => {}
                }
            }
            Msg::Brings {
                turn,
                stage,
                percent,
            } => self.brings(turn, stage, percent),
            Msg::Brought(turn, end) => self.brought(turn, end, cx),
            Msg::AddedWithDriver(turn, added) => {
                let ours = self.wizard.as_ref();
                match (ours.is_some_and(|wizard| wizard.turn == turn), added) {
                    (true, added) => self.added_with_driver(added, cx),
                    (false, Ok(id)) => self.discard(id, cx),
                    (false, Err(_)) => {}
                }
            }
            Msg::GaveBack(Ok(())) | Msg::Said => self.owes = self.owes.saturating_sub(1),
            Msg::GaveBack(Err(why)) => {
                self.owes = self.owes.saturating_sub(1);
                self.ask = Some(Ask::Say("The driver wasn't removed".into(), why));
            }
            Msg::TurnedOn(Ok(())) => self.outside.open("changes", Vec::new(), cx),
            Msg::TurnedOn(Err(why)) => {
                self.ask = Some(Ask::Say("Printing wasn't turned on".into(), why));
            }
            Msg::Opened(true) => {}
            Msg::Opened(false) => {
                self.ask = Some(Ask::Say(
                    "This app can't be opened".into(),
                    "The part of Doma that starts apps doesn't answer. Try it again in a moment."
                        .into(),
                ));
            }
        }
    }

    fn called(&mut self, files: Vec<String>, cx: &mut Cx<Msg>) {
        self.go(&files, cx);
    }

    fn menu(&self, window: &str, id: &str) -> Vec<MenuItem> {
        match (window, id) {
            (view::MAIN, "printers.views") => view::shapes(self),
            (view::MAIN, "printers.address.drop") => view::places(),
            (view::MAIN, _) => view::printer_menu(self),
            _ => match (self.queue(window), &self.look) {
                (Some((queue, _)), Some(look)) => queue::document_menu(queue, look),
                _ => Vec::new(),
            },
        }
    }

    fn row_of(&self, _: &str, list: &str, name: &str) -> Option<usize> {
        if list != view::LIST {
            return None;
        }
        let name = name.strip_prefix("printers.printer.").unwrap_or(name);
        self.rows().iter().position(|id| id == name)
    }

    fn save(&self) -> serde_json::Value {
        let saved = Saved {
            chosen: self.chosen.clone(),
            queues: self.queues.clone(),
            sheets: self.sheets.clone(),
            closed: self.closed,
        };
        serde_json::to_value(saved).unwrap_or_default()
    }
}
