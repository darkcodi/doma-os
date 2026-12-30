//! What the print window knows, and what a click does.

use crate::choice::{self, Kept, Margins, Memory, PAPERS, Setup};
use crate::view;
use crate::work::{self, Content, Desk, Job};
use doma_pages::{Form, Maker, Page, Start};
use doma_printing::window::{Ask, Content as Wanted};
use doma_printing::{Look, Order, Paper, Printer, Sides, Trouble};
use doma_toolkit::*;
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use tokio::sync::Notify;

pub const APP: AppInfo = AppInfo {
    id: "print",
    name: "Print",
};
/// The window.
pub const MAIN: &str = "print";
/// The one that says what didn't work, after the first one is gone.
pub const TROUBLE: &str = "print.trouble";

pub enum Msg {
    Look(Result<Look, Trouble>),
    Read(Result<Content, String>),
    /// Where pages begin: the turn it was counted in, the new ones, and whether that is all.
    Counted(u64, Vec<Start>, bool),
    Drawn(Wish, Picture),
    /// The window has a name that the dialog for files knows.
    Named(String),
    Chosen(Result<Option<PathBuf>, String>),
    Done(Result<(), String>),
    Quiet,
}

/// Where the pages go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    File,
    /// By its ID.
    Printer(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    All,
    Selected,
    Only,
}

/// The page that should show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wish {
    turn: u64,
    page: usize,
    side: (u32, u32),
    without_colors: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Stage {
    Choosing,
    /// The dialog for files is open.
    Saving,
    /// The window is gone, and the pages are being made and handed over.
    Busy,
    /// What didn't work, and why.
    Failed(String, String),
}

pub struct Print {
    desk: Desk,
    pub(crate) ask: Ask,
    /// `None` until the print service has answered.
    pub(crate) look: Option<Result<Look, Trouble>>,
    /// Whether there is a print service at all.
    pub(crate) is_on: bool,
    pub(crate) target: Option<Target>,
    /// Somebody has chosen the target, and it isn't just what was there.
    has_target: bool,
    /// Says that the printers are worth another look.
    again: Arc<Notify>,
    memory: Memory,
    /// Pending choices count only once somebody chooses Print or a file.
    edits: Kept,
    pub(crate) copies: u32,
    pub(crate) both_sides: bool,
    pub(crate) without_colors: bool,
    pub(crate) which: Which,
    /// Which pages, as somebody has typed it.
    pub(crate) typed: String,
    /// A picture in its own size.
    pub(crate) own_size: bool,
    pub(crate) setup: Setup,
    /// Somebody has chosen the paper, and not the printer.
    has_paper: bool,
    content: Option<Content>,
    /// Counts the ways in which the pages were set up. What was counted or drawn for an earlier one is of no use.
    turn: u64,
    newest: Arc<AtomicU64>,
    /// For which turn the pages below are.
    counted_for: u64,
    starts: Vec<Start>,
    pub(crate) is_counted: bool,
    /// How many pages the whole text has.
    pub(crate) whole: Option<usize>,
    /// The page that shows, from 0 on.
    pub(crate) page: usize,
    maker: Arc<Mutex<Option<Maker>>>,
    shown: Option<(Wish, Arc<Picture>)>,
    is_drawing: bool,
    /// How large the page is in the window, in pixels.
    pub(crate) side: Rc<Cell<(u32, u32)>>,
    pub(crate) stage: Stage,
    /// What to say if the pages don't arrive where they go.
    if_not: String,
}

impl Print {
    pub fn new(ask: Ask, desk: Desk, cx: &mut Cx<Msg>) -> Print {
        let memory: Memory = cx.preferences_as();
        let kept = memory.of(&ask.app);
        let is_text = matches!(ask.what, Wanted::Text { .. });
        let usual = if is_text {
            Margins::Normal
        } else {
            Margins::Narrow
        };
        let (from, what) = (desk.from.clone(), ask.what.clone());
        cx.work(move || Msg::Read(work::read(&what, &from)));
        let again = Arc::new(Notify::new());
        desk.follow(again.clone(), cx);
        Print {
            is_on: desk.cups.is_there(),
            look: None,
            target: None,
            has_target: false,
            again,
            copies: 1,
            both_sides: kept.both_sides.unwrap_or_default(),
            without_colors: false,
            which: Which::All,
            typed: "1".into(),
            own_size: false,
            setup: Setup {
                paper: kept.paper().unwrap_or(desk.paper),
                lies: false,
                margins: kept.margins.unwrap_or(usual),
                head: kept.head.unwrap_or(true),
                foot: kept.foot.unwrap_or(true),
            },
            has_paper: kept.paper().is_some(),
            memory,
            edits: Kept::default(),
            content: None,
            turn: 0,
            newest: Arc::default(),
            counted_for: 0,
            starts: Vec::new(),
            is_counted: false,
            whole: None,
            page: 0,
            maker: Arc::default(),
            shown: None,
            is_drawing: false,
            side: Rc::default(),
            stage: Stage::Choosing,
            if_not: String::new(),
            ask,
            desk,
        }
    }

    pub(crate) fn is_text(&self) -> bool {
        matches!(self.ask.what, Wanted::Text { .. })
    }

    /// What the file is called, as one line.
    pub(crate) fn title(&self) -> String {
        let title = doma_printing::ipp::clean(&self.ask.title);
        if title.is_empty() {
            "Untitled".into()
        } else {
            title
        }
    }

    pub(crate) fn printers(&self) -> &[Printer] {
        match &self.look {
            Some(Ok(look)) => &look.printers,
            _ => &[],
        }
    }

    pub(crate) fn printer(&self) -> Option<&Printer> {
        let Some(Target::Printer(id)) = &self.target else {
            return None;
        };
        self.printers().iter().find(|printer| printer.id == *id)
    }

    /// The paper that can be chosen.
    pub(crate) fn papers(&self) -> Vec<Paper> {
        match self.printer() {
            Some(printer) if !printer.sheets.is_empty() => {
                printer.sheets.iter().map(|(paper, _)| *paper).collect()
            }
            _ => PAPERS.to_vec(),
        }
    }

    pub(crate) fn picture_size(&self) -> Option<(u32, u32)> {
        match &self.content {
            Some(Content::Picture { whole, .. }) => Some((whole.width, whole.height)),
            _ => None,
        }
    }

    pub(crate) fn has_selection(&self) -> bool {
        matches!(&self.content, Some(Content::Text(text)) if text.selected.is_some())
    }

    pub(crate) fn form(&self) -> Form {
        let title = self.is_text().then(|| self.title());
        let even = matches!(self.ask.what, Wanted::Text { even: true, .. });
        self.setup.form(self.printer(), title.as_deref(), even)
    }

    /// Which pages somebody wants, if not all. `Err` if nobody can tell.
    fn wanted(&self) -> Result<Option<Vec<(usize, usize)>>, ()> {
        if !self.is_text() || self.which != Which::Only {
            return Ok(None);
        }
        let pages = choice::pages(&self.typed).ok_or(())?;
        let first = pages.iter().map(|(from, _)| *from).min().unwrap_or(1);
        // Pages behind the end don't matter as long as there is one.
        let is_behind = self.is_counted && first > self.starts.len();
        if is_behind { Err(()) } else { Ok(Some(pages)) }
    }

    pub(crate) fn can_go(&self) -> bool {
        let is_there = match &self.target {
            Some(Target::File) => true,
            Some(Target::Printer(_)) => self.printer().is_some(),
            None => false,
        };
        is_there && self.content.is_some() && self.stage == Stage::Choosing && self.wanted().is_ok()
    }

    /// The next page to look at in this direction.
    pub(crate) fn beside(&self, forward: bool) -> Option<usize> {
        let pages = self.wanted().ok().flatten();
        let is_wanted = |at: &usize| {
            pages
                .as_ref()
                .is_none_or(|pages| choice::has(pages, at + 1))
        };
        match forward {
            true => (self.page + 1..self.starts.len()).find(is_wanted),
            false => (0..self.page).rev().find(is_wanted),
        }
    }

    pub(crate) fn shown(&self) -> Option<Arc<Picture>> {
        Some(self.shown.as_ref()?.1.clone())
    }

    /// How many pages the text or its selection has, as soon as somebody knows.
    pub(crate) fn count(&self) -> Option<usize> {
        self.is_counted.then_some(self.starts.len())
    }

    // --- Pages ------------------------------------------------------------------------------------------------------

    /// The pages are set up in another way.
    fn set_up(&mut self, cx: &mut Cx<Msg>) {
        self.turn += 1;
        self.newest.store(self.turn, Ordering::Relaxed);
        let Some(Content::Text(text)) = self.content.clone() else {
            self.counted_for = self.turn;
            self.show(cx);
            return;
        };
        let (turn, newest) = (self.turn, self.newest.clone());
        let (form, selected) = (self.form(), self.which == Which::Selected);
        cx.work_with(move |sender| {
            let mut maker = match Maker::new() {
                Ok(maker) => maker,
                Err(why) => return sender.send(Msg::Read(Err(why))),
            };
            maker.count(text.part(selected), &form, |new, is_all| {
                let is_wanted = newest.load(Ordering::Relaxed) == turn;
                if is_wanted {
                    sender.send(Msg::Counted(turn, new, is_all));
                }
                is_wanted
            });
        });
    }

    fn counted(&mut self, turn: u64, new: Vec<Start>, is_all: bool) {
        if turn != self.turn {
            return;
        }
        // Until the first new one is there, the pages from before show.
        if self.counted_for != turn {
            self.counted_for = turn;
            self.starts.clear();
        }
        self.starts.extend(new);
        self.is_counted = is_all;
        if is_all {
            self.page = self.page.min(self.starts.len().saturating_sub(1));
        }
        if self.which != Which::Selected {
            self.whole = is_all.then_some(self.starts.len());
        }
    }

    /// Has the page drawn that should show, if it doesn't yet.
    fn show(&mut self, cx: &mut Cx<Msg>) {
        let side = self.side.get();
        let wish = Wish {
            turn: self.counted_for,
            page: self.page,
            side: if side.0 == 0 {
                view::sheet(&self.form(), 1.0)
            } else {
                side
            },
            without_colors: self.without_colors && self.can_do_colors(),
        };
        if self.is_drawing
            || self.counted_for != self.turn
            || self.shown.as_ref().is_some_and(|(shown, _)| *shown == wish)
        {
            return;
        }
        let Some(content) = self.content.clone() else {
            return;
        };
        let start = self.starts.get(self.page).copied();
        if matches!(content, Content::Text(_)) && start.is_none() {
            return;
        }
        self.is_drawing = true;
        let (form, maker) = (self.form(), self.maker.clone());
        let (selected, own) = (self.which == Which::Selected, self.own_size);
        cx.work(move || {
            let page = match content {
                Content::Text(text) => {
                    let mut maker = maker.lock().unwrap_or_else(PoisonError::into_inner);
                    if maker.is_none() {
                        *maker = Maker::new().ok();
                    }
                    let start = start.unwrap_or_default();
                    maker.as_mut().map(|maker| {
                        let text = text.part(selected);
                        maker.page(text, &form, start, wish.page + 1).0
                    })
                }
                Content::Picture { whole, small } => {
                    let place = doma_pages::place(&form, (whole.width, whole.height), own);
                    let picture = Some((small, place));
                    Some(Page {
                        picture,
                        ..Page::empty(&form)
                    })
                }
            };
            let page = page.unwrap_or_else(|| Page::empty(&form));
            let (width, height) = wish.side;
            let drawn = doma_pages::draw(&page, width, height, wish.without_colors);
            Msg::Drawn(wish, drawn)
        });
    }

    pub(crate) fn can_do_colors(&self) -> bool {
        self.printer()
            .is_some_and(|printer| printer.color == Some(true))
    }

    pub(crate) fn can_do_both_sides(&self) -> bool {
        self.is_text()
            && self
                .printer()
                .is_some_and(|printer| printer.both_sides == Some(true))
    }

    /// Somebody wants other pages, so the first of them shows.
    fn look_at_wanted(&mut self) {
        if let Ok(Some(pages)) = self.wanted()
            && !choice::has(&pages, self.page + 1)
        {
            let mut all = 0..self.starts.len();
            self.page = all.find(|at| choice::has(&pages, at + 1)).unwrap_or(0);
        }
    }

    // --- Printers ---------------------------------------------------------------------------------------------------

    fn heard(&mut self, look: Result<Look, Trouble>, cx: &mut Cx<Msg>) {
        self.is_on = self.desk.cups.is_there();
        let (is_first, before) = (self.look.is_none(), self.printer().cloned());
        self.look = Some(look);
        if self.stage != Stage::Choosing {
            return;
        }
        let is_open = match &self.target {
            None => true,
            // There was no printer before.
            Some(Target::File) => !self.has_target && !self.printers().is_empty(),
            Some(Target::Printer(_)) => self.printer().is_none(),
        };
        if is_open {
            // Always the default one, which is the first. What was used last could be in the wrong room.
            let first = self.printers().first().map(|printer| printer.id.clone());
            self.target = Some(first.map_or(Target::File, Target::Printer));
            self.has_target = false;
        }
        let now = self.printer();
        let is_same = |now: &Printer, before: &Printer| {
            now.id == before.id && now.sheets == before.sheets && now.edges == before.edges
        };
        match (&before, now) {
            (Some(before), Some(now)) if is_same(now, before) => {}
            (None, None) if !is_first => {}
            _ => self.fit(cx),
        }
    }

    /// Another printer has other paper and other edges.
    fn fit(&mut self, cx: &mut Cx<Msg>) {
        let papers = self.papers();
        let first = self
            .printers()
            .first()
            .and_then(|printer| printer.usual_paper);
        let usual = match self.printer() {
            Some(printer) => printer.usual_paper,
            // For a file, that of the printer that somebody has.
            None => first,
        };
        if !self.has_paper || !papers.contains(&self.setup.paper) {
            let usual = usual.or(Some(self.desk.paper));
            let usual = usual.filter(|paper| papers.contains(paper));
            self.setup.paper = usual.or(papers.first().copied()).unwrap_or(Paper::A4);
        }
        self.set_up(cx);
    }

    // --- The end ----------------------------------------------------------------------------------------------------

    fn job(&self) -> Option<Job> {
        Some(Job {
            content: self.content.clone()?,
            form: self.form(),
            title: self.title(),
            only_selected: self.which == Which::Selected,
            pages: self.wanted().ok()?,
            own_size: self.own_size,
        })
    }

    fn remember(&mut self, cx: &mut Cx<Msg>) {
        self.memory.keep(&self.ask.app, &self.edits);
        cx.preferences_changed();
    }

    fn go(&mut self, cx: &mut Cx<Msg>) {
        if !self.can_go() {
            return;
        }
        let Some(printer) = self.printer().cloned() else {
            self.stage = Stage::Saving;
            cx.window_handle(MAIN, Msg::Named);
            return;
        };
        let Some(job) = self.job() else { return };
        self.remember(cx);
        let sides = match (printer.both_sides, self.both_sides && self.is_text()) {
            (Some(true), false) => Some(Sides::One),
            (Some(true), true) if self.setup.lies => Some(Sides::ShortEdge),
            (Some(true), true) => Some(Sides::LongEdge),
            _ => None,
        };
        let order = Order {
            title: self.title(),
            copies: self.copies,
            sides,
            without_colors: self.without_colors && self.can_do_colors(),
            sheet: choice::sheet(&printer, self.setup.paper).map(str::to_owned),
            printer: printer.id,
        };
        self.leave(format!("“{}” wasn't printed.", self.title()));
        let cups = self.desk.cups.clone();
        cx.spawn(async move { Msg::Done(work::print(cups, job, order).await) });
    }

    /// The window goes away, and the work goes on. By the time that it fails, its printer may be gone.
    fn leave(&mut self, if_not: String) {
        self.stage = Stage::Busy;
        self.if_not = if_not;
        // Nobody needs to know how many pages there are any more.
        self.newest.store(u64::MAX, Ordering::Relaxed);
        (self.desk.gone)();
    }

    /// Such as `Boat weekend.pdf`.
    fn file_name(&self) -> String {
        let title = self.title();
        let stem = match title.rsplit_once('.') {
            Some((stem, end)) if !stem.is_empty() && end.len() <= 5 && !end.contains(' ') => stem,
            _ => &title,
        };
        format!("{}.pdf", stem.replace('/', "-"))
    }

    fn chosen(&mut self, chosen: Result<Option<PathBuf>, String>, cx: &mut Cx<Msg>) {
        match chosen {
            Ok(Some(file)) => {
                let Some(job) = self.job() else {
                    // The text was counted meanwhile, and has no such page.
                    self.stage = Stage::Choosing;
                    return;
                };
                self.remember(cx);
                self.leave(format!("“{}” wasn't saved.", choice::name_of(&file)));
                cx.work(move || Msg::Done(work::save(&job, &file)));
            }
            Ok(None) => self.stage = Stage::Choosing,
            Err(error) => {
                tracing::warn!("{error}");
                self.fail(
                    "The window for choosing a file didn't open.".into(),
                    "Nothing was saved. Try it again.".into(),
                );
            }
        }
    }

    fn fail(&mut self, what: String, why: String) {
        if self.stage != Stage::Busy {
            (self.desk.gone)();
        }
        self.stage = Stage::Failed(what, why);
    }

    fn close(&mut self, cx: &mut Cx<Msg>) {
        match self.stage {
            Stage::Choosing => {
                (self.desk.gone)();
                cx.quit();
            }
            Stage::Failed(..) => cx.quit(),
            // The dialog comes first.
            Stage::Saving => cx.ring(MAIN),
            Stage::Busy => {}
        }
    }

    fn change(&mut self, id: &str, value: Value, cx: &mut Cx<Msg>) {
        match (id, value) {
            ("print.printer", Value::Choice(at)) => {
                let id = self.printers().get(at).map(|printer| printer.id.clone());
                self.target = Some(id.map_or(Target::File, Target::Printer));
                self.has_target = true;
                return self.fit(cx);
            }
            ("print.copies", Value::Number(copies)) => {
                self.copies = copies.clamp(1.0, 99.0) as u32;
                return;
            }
            ("print.both-sides", Value::Bool(on)) => {
                self.edits.both_sides = Some(on);
                self.both_sides = on;
                return;
            }
            ("print.without-colors", Value::Bool(on)) => self.without_colors = on,
            ("print.pages.all", _) => {
                let was = std::mem::replace(&mut self.which, Which::All);
                if was == Which::Selected {
                    self.set_up(cx);
                }
            }
            ("print.pages.selected", _) => {
                self.which = Which::Selected;
                self.page = 0;
                self.set_up(cx);
            }
            ("print.pages.only", _) => self.want_only(cx),
            ("print.which", Value::Text(typed)) => {
                self.typed = typed;
                self.want_only(cx);
            }
            ("print.size.page" | "print.size.own", _) => {
                self.own_size = id == "print.size.own";
                self.set_up(cx);
            }
            ("print.paper", Value::Choice(at)) => {
                if let Some(paper) = self.papers().get(at) {
                    self.edits.paper = Some(choice::called(*paper).to_owned());
                    (self.setup.paper, self.has_paper) = (*paper, true);
                    self.set_up(cx);
                }
            }
            ("print.portrait" | "print.landscape", _) => {
                self.setup.lies = id == "print.landscape";
                self.set_up(cx);
            }
            ("print.margins", Value::Choice(at)) => {
                self.setup.margins = Margins::ALL.get(at).copied().unwrap_or_default();
                self.edits.margins = Some(self.setup.margins);
                self.set_up(cx);
            }
            ("print.head", Value::Bool(on)) => {
                self.edits.head = Some(on);
                self.setup.head = on;
                self.set_up(cx);
            }
            ("print.foot", Value::Bool(on)) => {
                self.edits.foot = Some(on);
                self.setup.foot = on;
                self.set_up(cx);
            }
            _ => {}
        }
        self.show(cx);
    }

    fn want_only(&mut self, cx: &mut Cx<Msg>) {
        let was = std::mem::replace(&mut self.which, Which::Only);
        if was == Which::Selected {
            self.set_up(cx);
        }
        self.look_at_wanted();
    }
}

impl App for Print {
    type Msg = Msg;
    const PREFERENCES: &'static str = "print";

    fn preferences(&self) -> serde_json::Value {
        serde_json::json!(self.memory)
    }

    fn set_preferences(&mut self, cx: &mut Cx<Msg>) {
        let before = self.memory.of(&self.ask.app);
        self.memory = cx.preferences_as();
        let kept = self.memory.of(&self.ask.app);
        if before == kept || !matches!(self.stage, Stage::Choosing | Stage::Saving) {
            return;
        }
        let kept = kept.with(&self.edits);
        self.has_paper = kept.paper().is_some();
        self.setup.paper = kept.paper().unwrap_or(self.desk.paper);
        self.setup.margins = kept.margins.unwrap_or(if self.is_text() {
            Margins::Normal
        } else {
            Margins::Narrow
        });
        self.both_sides = kept.both_sides.unwrap_or_default();
        self.setup.head = kept.head.unwrap_or(true);
        self.setup.foot = kept.foot.unwrap_or(true);
        self.fit(cx);
    }

    fn windows(&self) -> Vec<WindowSpec> {
        match &self.stage {
            Stage::Choosing | Stage::Saving => vec![view::window(&self.ask.window)],
            Stage::Busy => Vec::new(),
            Stage::Failed(..) => vec![WindowSpec::alert(TROUBLE, "Print", "").icon("print")],
        }
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        match &self.stage {
            Stage::Failed(what, why) if window == TROUBLE => view::trouble(what, why),
            _ => view::main(self, cx),
        }
    }

    fn stays_without_windows(&self) -> bool {
        self.stage == Stage::Busy
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        match (event.id.as_str(), event.what) {
            ("", What::Close) | ("print.cancel" | "print.trouble.close", What::Activate) => {
                return self.close(cx);
            }
            _ if self.stage != Stage::Choosing => return,
            // Printing may have been turned on meanwhile, or a printer was added.
            ("", What::Active(true)) => return self.again.notify_waiters(),
            ("print.go", What::Activate) => return self.go(cx),
            ("print.which", What::Submit) => return self.go(cx),
            ("print.back" | "print.next", What::Activate) => {
                if let Some(page) = self.beside(event.id == "print.next") {
                    self.page = page;
                }
            }
            ("print.add", What::Activate) => {
                let (open, is_on) = (self.desk.open.clone(), self.is_on);
                let none = matches!(&self.look, Some(Ok(look)) if look.printers.is_empty());
                let to = if is_on && none {
                    "doma:printers/add"
                } else {
                    ""
                };
                cx.work(move || {
                    open("printers", to);
                    Msg::Quiet
                });
            }
            (id, What::Change(value)) => return self.change(id, value, cx),
            _ => {}
        }
        self.show(cx);
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        match message {
            Msg::Look(look) => self.heard(look, cx),
            Msg::Read(Ok(content)) => {
                if let Content::Picture { whole, .. } = &content {
                    // One that is wider than high turns the page by itself.
                    self.setup.lies = whole.width > whole.height;
                }
                self.content = Some(content);
                self.set_up(cx);
            }
            Msg::Read(Err(why)) => {
                let what = format!("“{}” can't be printed.", self.title());
                self.fail(what, why);
            }
            Msg::Counted(turn, new, is_all) => {
                self.counted(turn, new, is_all);
                if turn == self.turn {
                    self.look_at_wanted();
                }
            }
            Msg::Drawn(wish, picture) => {
                self.is_drawing = false;
                self.shown = Some((wish, Arc::new(picture)));
            }
            Msg::Named(handle) => {
                let (choose, name) = (self.desk.choose.clone(), self.file_name());
                cx.work(move || Msg::Chosen(choose(name, handle)));
            }
            Msg::Chosen(chosen) => self.chosen(chosen, cx),
            Msg::Done(Ok(())) => cx.quit(),
            Msg::Done(Err(why)) => {
                let what = std::mem::take(&mut self.if_not);
                self.fail(what, why);
            }
            Msg::Quiet => {}
        }
        if matches!(self.stage, Stage::Choosing | Stage::Saving) {
            self.show(cx);
        }
    }
}
