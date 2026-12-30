//! What the window knows and does.

use crate::outside::{Here, Outside, Report};
use crate::view;
use doma_known_holes::{Item, words};
use doma_lookout::balloon::clean;
use doma_lookout::{holes::Places, unescape};
use doma_toolkit::*;

pub const APP: AppInfo = AppInfo {
    id: "known-holes",
    name: "Known holes",
};

pub enum Msg {
    Report(Box<Result<Report, String>>),
    Ignored(Result<(), String>),
    /// Whether the daily look is on.
    Daily(bool),
    /// Something else is done, or this wasn't.
    Done(&'static str, Result<(), String>),
}

pub struct KnownHoles {
    outside: Box<dyn Outside>,
    /// `None` until the first one is there.
    pub(crate) report: Option<Report>,
    /// Somebody has clicked **Look now**.
    pub(crate) is_looking: bool,
    /// `None` until the profile has said it.
    pub(crate) daily: Option<bool>,
    pub(crate) shows_ignored: bool,
    pub(crate) columns: Columns,
    /// The IDs of the chosen one.
    chosen: Vec<String>,
    /// What an address has asked for.
    wanted: Option<String>,
    pub(crate) trouble: Option<(String, String)>,
}

impl KnownHoles {
    pub fn new(start: Start, cx: &mut Cx<Msg>) -> KnownHoles {
        match Places::from_environment() {
            Ok(places) => KnownHoles::with(Here(places), start, cx),
            Err(why) => {
                tracing::error!("{why}");
                std::process::exit(1)
            }
        }
    }

    /// With another computer, for tests.
    pub fn with(outside: impl Outside, start: Start, cx: &mut Cx<Msg>) -> KnownHoles {
        let mut app = KnownHoles {
            outside: Box::new(outside),
            report: None,
            is_looking: false,
            daily: None,
            shows_ignored: false,
            columns: view::columns(),
            chosen: Vec::new(),
            wanted: None,
            trouble: None,
        };
        app.go_to(&start.args);
        app.outside.follow(cx);
        app.outside.read(cx);
        app
    }

    /// `doma:known-holes/` with the ID of a hole behind it, as the balloon has it.
    fn go_to(&mut self, args: &[String]) {
        let place = args
            .iter()
            .find_map(|word| word.strip_prefix("doma:known-holes/"));
        self.wanted = place.map(unescape).filter(|id| !id.is_empty());
    }

    fn arrive(&mut self) {
        let has = |id: &str| {
            let mut rows = self.rows().map(|(item, _)| item);
            Some(
                rows.find(|item| item.ids().any(|one| one == id))?
                    .ids()
                    .collect(),
            )
        };
        if let Some(chosen) = self.wanted.as_deref().and_then(has) {
            self.chosen = chosen;
            self.wanted = None;
        } else if self.chosen().is_none() {
            let first = self.rows().next();
            self.chosen = first
                .map(|(item, _)| item.ids().collect())
                .unwrap_or_default();
        }
    }

    /// What is in the list, and whether it is ignored.
    pub(crate) fn rows(&self) -> impl Iterator<Item = (&Item, bool)> {
        let found = self.report.iter().map(|report| &report.found);
        let holes = found.clone().flat_map(|found| found.holes());
        let ignored = found
            .filter(|_| self.shows_ignored)
            .flat_map(|found| &found.ignored);
        let holes = holes.map(|item| (item, false));
        holes.chain(ignored.map(|item| (item, true)))
    }

    pub(crate) fn chosen_at(&self) -> Option<usize> {
        self.rows()
            .position(|(item, _)| item.ids().any(|id| self.chosen.contains(&id)))
    }

    pub(crate) fn chosen(&self) -> Option<(&Item, bool)> {
        self.rows().nth(self.chosen_at()?)
    }

    fn act(&mut self, id: &str, cx: &mut Cx<Msg>) {
        let Some((item, is_ignored)) = self.chosen() else {
            return;
        };
        match id {
            "holes.page" => {
                let page = item.first().page();
                self.outside.page(page, cx);
            }
            "holes.copy" => cx.copy(words::agent(std::slice::from_ref(item), clean)),
            "holes.ignore" => {
                let ids = item.ids().collect();
                self.outside.ignore(ids, !is_ignored, cx);
            }
            _ => {}
        }
    }
}

impl App for KnownHoles {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        let mut all = vec![view::spec()];
        if self.trouble.is_some() {
            all.push(WindowSpec::alert(view::TROUBLE, APP.name, view::MAIN));
        }
        all
    }

    /// The lock files are read in a few hundredths of a second.
    fn not_yet(&self, window: &str) -> bool {
        window == view::MAIN && self.report.is_none()
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        if window == view::MAIN {
            return view::main(self, cx);
        }
        let (what, why) = self.trouble.clone().unwrap_or_default();
        let ok = button("trouble.ok", "OK").on_return().on_escape();
        alert("trouble", "warning", what, why, [ok])
    }

    fn menu(&self, _: &str, _: &str) -> Vec<MenuItem> {
        view::row_menu(self)
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        if event.window == view::TROUBLE {
            if matches!(event.what, What::Activate | What::Close | What::Cancel) {
                self.trouble = None;
            }
            return;
        }
        match (event.id.as_str(), event.what) {
            ("", What::Close | What::Cancel) | ("holes.close", What::Activate) => cx.quit(),
            // An agent may have repaired something meanwhile.
            ("", What::Active(true)) if self.report.is_some() && !self.is_looking => {
                self.outside.read(cx);
            }
            (view::LIST, What::Select(chosen)) => {
                let item = chosen.lead.and_then(|at| self.rows().nth(at));
                self.chosen = item
                    .map(|(item, _)| item.ids().collect())
                    .unwrap_or_default();
            }
            (view::LIST, What::Columns(columns)) => self.columns = columns,
            (view::LIST, What::Open(_)) => self.act("holes.page", cx),
            ("holes.ignored", What::Change(Value::Bool(on))) => {
                self.shows_ignored = on;
                self.arrive();
            }
            ("holes.daily", What::Change(Value::Bool(on))) => {
                self.daily = Some(on);
                self.outside.set_daily(on, cx);
            }
            ("holes.now", What::Activate) if !self.is_looking => {
                self.is_looking = true;
                self.outside.look(cx);
            }
            (id, What::Activate) => self.act(id, cx),
            _ => {}
        }
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        match message {
            Msg::Report(report) => {
                self.is_looking = false;
                match *report {
                    Ok(mut report) => {
                        if let Some(why) = report.trouble.take() {
                            let what = "There is no newer list of holes.".to_owned();
                            self.trouble = Some((what, format!("{why}.")));
                        }
                        self.report = Some(report);
                    }
                    Err(why) => {
                        self.report.get_or_insert_default();
                        self.trouble = Some(("The projects can't be compared.".into(), why));
                    }
                }
                self.arrive();
            }
            Msg::Ignored(done) => {
                if let Err(why) = done {
                    self.trouble = Some(("This can't be ignored.".into(), why));
                }
                self.outside.read(cx);
            }
            Msg::Daily(on) => self.daily = Some(on),
            Msg::Done(what, done) => {
                if let Err(why) = done {
                    self.trouble = Some((what.into(), why));
                }
            }
        }
    }

    fn called(&mut self, words: Vec<String>, cx: &mut Cx<Msg>) {
        self.go_to(&words);
        self.outside.read(cx);
    }
}
