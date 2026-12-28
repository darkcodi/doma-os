//! The pages of **Add Printer** for a printer that needs a driver: the one that fits, the list by maker and model behind
//! **Choose…**, what goes on while it is brought into the system, and that there is none.
//!
//! What a page decides is in here. `add` shows these pages with its own, and `bring` does the work outside.

use crate::app::{Msg, Page, Printers, Wizard};
use crate::bring::{End, Stage, Waiting, key_of};
use crate::outside::Known;
use doma_printing::drivers::{self, Driver, Fits, Model, Needs};
use doma_printing::{Found, Trouble, words};
use doma_toolkit::*;

pub const MAKERS: &str = "add.makers";
pub const MODELS: &str = "add.models";

/// What is known about the printer that needs a driver.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Need {
    pub address: String,
    pub place: String,
    /// What it calls itself. Empty if it only has an address.
    pub title: String,
    /// The model by its own words, or the one that was chosen.
    pub model: Option<&'static Model>,
    /// What is selected in the list.
    pub maker: &'static str,
    pub picked: Option<&'static Model>,
    /// The model comes from the list, and not from the printer.
    pub chosen: bool,
    /// The page from which the list was opened.
    pub from: Page,
    pub stage: Stage,
    pub percent: Option<u8>,
    /// The driver got into the profile here, so **Cancel** takes it out again.
    pub brought: Option<Driver>,
    /// Why it didn't work.
    pub trouble: Option<String>,
}

impl Need {
    /// For a printer in the list of those that are switched on.
    pub fn of(found: &Found) -> (Need, Page) {
        let mut need = Need {
            address: found.address.clone(),
            place: found.place.clone(),
            title: found.name.clone(),
            ..Need::default()
        };
        let page = match drivers::fits(found) {
            Fits::One(model) => {
                need.model = Some(model);
                need.look_at(model);
                page_for(model)
            }
            // Only somebody who sees the printer can say which one it is.
            Fits::Several(models) => {
                need.maker = models.first().map_or("", |model| model.maker);
                Page::Model
            }
            Fits::Nobody => Page::NoDriver,
        };
        need.from = Page::Which;
        (need, page)
    }

    /// For one at an address that somebody has typed. Nothing is known about it.
    pub fn at(address: String) -> Need {
        Need {
            address,
            from: Page::Address,
            ..Need::default()
        }
    }

    fn look_at(&mut self, model: &'static Model) {
        (self.maker, self.picked) = (model.maker, Some(model));
    }

    /// What people call it.
    pub fn name(&self) -> String {
        match (&self.model, self.title.is_empty()) {
            (Some(model), _) => model.title(),
            (None, false) => self.title.clone(),
            (None, true) => "This printer".into(),
        }
    }
}

fn page_for(model: &Model) -> Page {
    match model.driver() {
        Some(_) => Page::Driver,
        None => Page::NoDriver,
    }
}

/// Whether the running system has this driver.
fn is_there(known: Option<&Known>, driver: Driver) -> bool {
    known.is_some_and(|known| {
        let key = key_of(driver);
        known.drivers.contains(&driver) && !known.waits.iter().any(|waits| waits.key == key)
    })
}

/// Whether something has to be named before the driver is installed, for which the page with the list has no room.
fn has_more_to_say(known: Option<&Known>, driver: Driver) -> bool {
    !is_there(known, driver) && others(known, driver).next().is_some()
}

/// What else would be activated, such as another driver.
fn others(known: Option<&Known>, driver: Driver) -> impl Iterator<Item = &Waiting> {
    let waits = known.into_iter().flat_map(|known| &known.waits);
    waits.filter(move |waits| waits.key != key_of(driver))
}

// What the pages do.

impl Printers {
    /// **Next** and **Install**, on the pages about drivers.
    pub(crate) fn go_on_with_driver(&mut self, cx: &mut Cx<Msg>) {
        let Some(wizard) = &mut self.wizard else {
            return;
        };
        let need = &mut wizard.need;
        let from_list = wizard.page == Page::Model;
        if from_list {
            (need.model, need.chosen) = (need.picked, true);
        }
        let Some(driver) = need.model.and_then(Model::driver) else {
            return;
        };
        if from_list && has_more_to_say(self.known.as_ref(), driver) {
            wizard.page = Page::Driver;
            return;
        }
        (need.trouble, need.percent) = (None, None);
        wizard.page = Page::Bringing;
        self.turns += 1;
        wizard.turn = self.turns;
        if is_there(self.known.as_ref(), driver) {
            self.add_with_driver(cx);
            return;
        }
        need.stage = Stage::Download;
        let known = self.known.as_ref();
        if !known.is_some_and(|known| known.drivers.contains(&driver)) {
            need.brought = Some(driver);
        }
        let agreed = others(known, driver)
            .map(|other| other.key.clone())
            .collect();
        self.outside.bring(self.turns, driver, agreed, cx);
    }

    fn add_with_driver(&mut self, cx: &mut Cx<Msg>) {
        let Some(wizard) = &mut self.wizard else {
            return;
        };
        let need = &mut wizard.need;
        need.stage = Stage::Add;
        let Some(description) = need.model.and_then(Model::description) else {
            return;
        };
        let (address, name, place) = (need.address.clone(), need.name(), need.place.clone());
        wizard.name.clone_from(&name);
        self.outside
            .add_with_driver(wizard.turn, address, name, place, description, cx);
    }

    pub(crate) fn brings(&mut self, turn: u64, stage: Stage, percent: Option<u8>) {
        if let Some(wizard) = self.wizard.as_mut().filter(|wizard| wizard.turn == turn) {
            (wizard.need.stage, wizard.need.percent) = (stage, percent);
        }
    }

    pub(crate) fn brought(&mut self, turn: u64, end: End, cx: &mut Cx<Msg>) {
        let ours = self.wizard.as_mut().filter(|wizard| wizard.turn == turn);
        let Some(wizard) = ours else { return };
        let why = match end {
            End::Ready => return self.add_with_driver(cx),
            End::Failed(why) => why,
            // The page names what it is.
            End::Others => {
                "Something new waits in Your changes, and it would be activated, too.".to_owned()
            }
        };
        wizard.need.trouble = Some(why);
        self.did_not_work(cx);
    }

    /// Back to the page with the driver, or a balloon if nobody sees that page.
    fn did_not_work(&mut self, cx: &mut Cx<Msg>) {
        let Some(wizard) = &mut self.wizard else {
            return;
        };
        wizard.page = Page::Driver;
        if wizard.away {
            let title = format!("{} wasn't added", wizard.need.name());
            let text = wizard.need.trouble.clone().unwrap_or_default();
            let address = "doma:printers/add";
            self.owes += 1;
            self.outside.say(title, text, address.into(), cx);
        }
    }

    /// CUPS has the printer, or not.
    pub(crate) fn added_with_driver(&mut self, added: Result<String, Trouble>, cx: &mut Cx<Msg>) {
        let is_first = self.printers().is_empty();
        let Some(wizard) = &mut self.wizard else {
            return;
        };
        let id = match added {
            Ok(id) => id,
            Err(trouble) => {
                wizard.need.trouble = Some(words::trouble(trouble).into());
                return self.did_not_work(cx);
            }
        };
        (wizard.page, wizard.default) = (Page::Ready, is_first);
        wizard.added = Some(id.clone());
        if wizard.away {
            // Nobody is there to say something else, and a page that nobody expects would be odd.
            wizard.test = false;
            let title = format!("{} is ready", wizard.name);
            let text = "Firefox and your other apps can print on it at once. Click here to print a test page.";
            self.finish(cx);
            let address = format!("doma:printers/properties/{id}");
            self.owes += 1;
            self.outside.say(title, text.into(), address, cx);
        }
    }

    /// **Cancel**: what was begun is stopped, and the driver leaves the profile again, unless it was in there before.
    pub(crate) fn stop_bringing(&mut self, cx: &mut Cx<Msg>) {
        let Some(wizard) = &mut self.wizard else {
            return;
        };
        let brought = wizard.need.brought.take();
        if brought.is_some() || wizard.page == Page::Bringing {
            self.owes += 1;
            self.outside.stop(brought, cx);
        }
    }

    /// The driver of this printer, if no other one prints with it.
    pub(crate) fn only_one_with_driver(&self, id: &str) -> Option<Driver> {
        let driver = drivers::of_printer(self.printer(id)?)?;
        let known = self.known.as_ref()?;
        let mut others = self.printers().into_iter().filter(|other| other.id != id);
        let is_alone = !others.any(|other| drivers::of_printer(other) == Some(driver));
        (is_alone && known.drivers.contains(&driver)).then_some(driver)
    }

    /// Clicks on the pages about drivers. Returns whether it was one.
    pub(crate) fn driver_event(&mut self, event: &Event, cx: &mut Cx<Msg>) -> bool {
        let Some(wizard) = &mut self.wizard else {
            return false;
        };
        let (page, need) = (wizard.page, &mut wizard.need);
        let models = drivers::of_maker(need.maker);
        match (event.id.as_str(), &event.what) {
            // It goes on without its window.
            ("", What::Close) if page == Page::Bringing => wizard.away = true,
            ("add.choose", What::Activate) => {
                if let Some(model) = need.model {
                    need.look_at(model);
                }
                need.from = page;
                wizard.page = Page::Model;
                if let (Some(row), false) = (row_of_maker(need.maker), need.maker.is_empty()) {
                    cx.reveal(crate::add::WINDOW, MAKERS, row);
                }
                if let Some(row) = row_of_model(need) {
                    cx.reveal(crate::add::WINDOW, MODELS, row);
                }
            }
            ("add.back", What::Activate) if page == Page::Model && need.from != Page::Which => {
                (wizard.page, wizard.trouble) = (need.from, None);
            }
            (MAKERS, What::Select(selection)) => {
                let makers = drivers::makers();
                let maker = selection.single().and_then(|at| makers.get(at).copied());
                if let Some(maker) = maker.filter(|maker| *maker != need.maker) {
                    (need.maker, need.picked) = (maker, None);
                }
            }
            (MODELS, What::Select(selection)) => {
                need.picked = selection.single().and_then(|at| models.get(at));
            }
            (MODELS, What::Open(_)) => self.go_on_with_driver(cx),
            (MAKERS, What::Typed(typed)) => {
                let makers = drivers::makers();
                let row = row_of_maker(need.maker);
                if let Some(at) = typed.find(row, makers.len(), |at| makers[at]) {
                    (need.maker, need.picked) = (makers[at], None);
                    cx.reveal(crate::add::WINDOW, MAKERS, at);
                }
            }
            (MODELS, What::Typed(typed)) => {
                if let Some(at) = typed.find(row_of_model(need), models.len(), |at| models[at].name)
                {
                    need.picked = models.get(at);
                    cx.reveal(crate::add::WINDOW, MODELS, at);
                }
            }
            _ => return false,
        }
        true
    }
}

fn row_of_maker(maker: &str) -> Option<usize> {
    drivers::makers().iter().position(|one| *one == maker)
}

fn row_of_model(need: &Need) -> Option<usize> {
    let picked = need.picked?;
    let mut models = drivers::of_maker(need.maker).iter();
    models.position(|model| model == picked)
}

// How they look.

/// The three parts of a page: its white strip, what is on it, and its buttons.
pub fn view(add: &Wizard, known: Option<&Known>, cx: &ViewCx) -> View {
    let need = &add.need;
    let foot = |back, next: &str, can| wizard_buttons("add", back, next, can);
    let page = |title: &str, more: &str| banner("print", title, more);
    match add.page {
        Page::Model => {
            let driver = need.picked.and_then(Model::driver);
            let next = driver
                .is_some_and(|driver| is_there(known, driver) || has_more_to_say(known, driver));
            wizard(
                page(
                    "Which model is it?",
                    "Choose who made it, and then the printer.",
                ),
                list(need, cx),
                foot(true, install(next), driver.is_some()),
            )
        }
        Page::Bringing => wizard(
            page(
                &format!("Adding {}", need.name()),
                "You can go on working meanwhile.",
            ),
            going(need),
            foot(false, "Next >", false),
        ),
        Page::NoDriver => {
            let [back, _, cancel] = foot(true, "Next >", false);
            let title = match need.model.map(|model| model.needs) {
                Some(Needs::NotFree | Needs::MakersFile) => "There is no free driver",
                _ => "There is no driver for it in Doma yet",
            };
            wizard(
                page(title, "Doma can't add this printer."),
                none(need),
                [back, cancel],
            )
        }
        _ => {
            let driver = need.model.and_then(Model::driver);
            let next = driver.is_some_and(|driver| is_there(known, driver));
            wizard(
                page(
                    "This printer needs a driver",
                    "Newer ones print without one.",
                ),
                fits(need, known),
                foot(true, install(next), driver.is_some()),
            )
        }
    }
}

fn install(is_there: bool) -> &'static str {
    match is_there {
        true => "Next >",
        false => "Install",
    }
}

fn other_model() -> View {
    row([
        text("Is it another model?"),
        button("add.choose", "Choose…").rigid(),
    ])
    .gap(10.0)
    .align(Align::Center)
}

/// What **Install** does, with what else it activates.
fn does(known: Option<&Known>, driver: Driver) -> View {
    /// More of them don't fit.
    const NAMED: usize = 2;
    let all: Vec<&str> = others(known, driver)
        .map(|other| other.text.as_str())
        .collect();
    let more = match all.as_slice() {
        [] => {
            return paragraph(
                "Doma downloads and activates it. It is then a part of your profile, like an app.",
            );
        }
        [one] => (*one).to_owned(),
        [one, two] => format!("{one} and {two}"),
        [some @ .., _] => format!(
            "{} and {} more",
            some[..NAMED].join(", "),
            all.len() - NAMED
        ),
    };
    let words =
        format!("Doma downloads and activates it, and also what waits in Your changes: {more}.");
    paragraph(words).id("add.also")
}

fn fits(need: &Need, known: Option<&Known>) -> View {
    let Some((model, driver)) = need.model.and_then(|model| Some((model, model.driver()?))) else {
        return View::new();
    };
    let is_there = is_there(known, driver);
    let says = match need.chosen {
        true => format!("This driver fits {}:", model.title()),
        false => format!(
            "{} has said what it is. This driver fits it:",
            model.title()
        ),
    };
    let about = column([
        text(driver.title()).strong(),
        text(driver.about()),
        text(match is_there {
            true => "It is in your system already",
            false => driver.download(),
        })
        .soft(),
    ])
    .gap(2.0);
    let card = row([icon("print", 32.0), about])
        .gap(12.0)
        .align(Align::Center)
        .padding(10.0)
        .surface(Part::Sunk);
    let mut all = vec![paragraph(says).id("add.driver"), card];
    match &need.trouble {
        Some(why) => all.push(
            label("add.trouble", why.as_str())
                .wrapped()
                .ink(Paint::Warn),
        ),
        None if is_there => {}
        None => all.push(does(known, driver)),
    }
    if need.trouble.is_some() && has_more_to_say(known, driver) {
        all.push(does(known, driver));
    }
    all.extend([spacer(), other_model()]);
    column(all).gap(10.0)
}

fn list(need: &Need, cx: &ViewCx) -> View {
    let sizes = &cx.look().size.printers;
    let makers = drivers::makers();
    let columns =
        Columns::new([Column::growing("maker", "Maker", 60.0).unsorted()]).fit(cx, MAKERS);
    let left = List::new(MAKERS, makers.len())
        .name("Maker")
        .columns(&columns)
        .selection(&Selection::maybe(row_of_maker(need.maker)))
        .typing()
        .show(cx, |at| {
            let cells = [item_name(makers[at])];
            let row = columns.row(cx, cells).id(format!("add.maker.{at}"));
            row.role(Kit::ListItem).name(makers[at])
        })
        .surface(Part::Sunk)
        .first_focus()
        .bar_when_needed()
        .grow();
    let models = drivers::of_maker(need.maker);
    let chosen = row_of_model(need);
    let columns =
        Columns::new([Column::growing("model", "Printer", 100.0).unsorted()]).fit(cx, MODELS);
    let right = List::new(MODELS, models.len())
        .name("Printer")
        .columns(&columns)
        .selection(&Selection::maybe(chosen))
        .typing()
        .show(cx, |at| {
            let model = &models[at];
            let name = item_name(model.name);
            let is_grey = model.driver().is_none() && chosen != Some(at);
            let name = if is_grey { name.soft() } else { name };
            let cells = [row([icon("print", 16.0), name]).gap(3.0)];
            let row = columns.row(cx, cells).id(format!("add.model.{at}"));
            row.role(Kit::ListItem).name(model.name)
        })
        .surface(Part::Sunk)
        .bar_when_needed()
        .grow();
    let lists = row([column([left]).width(sizes.makers).rigid(), right])
        .gap(8.0)
        .align(Align::Stretch)
        .height(sizes.models);
    let mut all = vec![lists];
    all.extend(need.picked.map(about_picked));
    column(all).gap(8.0)
}

/// The line below the list.
fn about_picked(model: &'static Model) -> View {
    let words = match model.needs {
        Needs::Driver(driver, _) => {
            return row([
                text("Driver:"),
                text(driver.title()).strong(),
                label("add.picked", driver.download()).soft(),
            ])
            .gap(6.0);
        }
        Needs::NotYet => "There is no driver for this one in Doma yet.".to_owned(),
        Needs::NotFree => "There is no free driver for this one.".to_owned(),
        Needs::MakersFile => format!(
            "There is no free driver for this one. It needs a file that only {} may hand out.",
            model.maker
        ),
    };
    row([icon("info", 16.0), paragraph(words).id("add.picked").grow()])
        .gap(8.0)
        .align(Align::Start)
}

fn going(need: &Need) -> View {
    let driver = need.model.and_then(Model::driver);
    let title = driver.map_or("", Driver::title);
    let step = |stage: Stage, words: &str| {
        let sign = match need.stage.cmp(&stage) {
            std::cmp::Ordering::Greater => tick(),
            std::cmp::Ordering::Equal => glyph("right"),
            std::cmp::Ordering::Less => View::new(),
        };
        let sign = row([sign]).width(16.0).justify(Justify::Center);
        let words = text(words);
        let words = if need.stage == stage {
            words.strong()
        } else {
            words
        };
        row([sign.align(Align::Center).rigid(), words])
            .gap(8.0)
            .align(Align::Center)
            .height(22.0)
    };
    let (says, start, share) = match need.stage {
        Stage::Download => (format!("Downloading {title}"), 0.0, 0.45),
        Stage::Activate => (format!("Activating {title}"), 0.45, 0.45),
        Stage::Add => ("Adding the printer".to_owned(), 0.92, 0.0),
    };
    let done = start + share * f64::from(need.percent.unwrap_or(20).min(100)) / 100.0;
    column([
        step(Stage::Download, "Download the driver"),
        step(Stage::Activate, "Activate it"),
        step(Stage::Add, "Add the printer"),
        gap(6.0),
        progress("add.progress", says.as_str(), done),
        label("add.going", says).soft(),
        spacer(),
        paragraph("Then you give the printer a name and can print a test page.").soft(),
    ])
    .gap(2.0)
}

/// The black one of the default printer. It is in the corner of its icon, so that icon is larger than what is seen of it.
fn tick() -> View {
    stack([icon("badge-default", 25.0).at(0.0, 0.0)]).size(14.0, 14.0)
}

fn none(need: &Need) -> View {
    let name = need.name();
    let why = match need.model {
        Some(model) if model.needs == Needs::MakersFile => format!(
            "{name} needs a file from {maker} each time it is switched on, and only {maker} may hand that out.",
            maker = model.maker
        ),
        Some(model) if model.needs == Needs::NotFree => format!(
            "{name} prints only with a driver from {}, and that one isn't free.",
            model.maker
        ),
        _ => format!("{name} can't print without one, and none of those that Doma has fits it."),
    };
    column([
        row([icon("info", 32.0), paragraph(why).id("add.driver").grow()])
            .gap(12.0)
            .align(Align::Start),
        paragraph(
            "You can still save what you want to print as PDF, and print that on another computer.",
        ),
        paragraph("A printer with AirPrint, Mopria or IPP Everywhere on its box needs no driver."),
        spacer(),
        other_model(),
    ])
    .gap(10.0)
}
