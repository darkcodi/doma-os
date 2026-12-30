//! Control Panel with the toolkit: the window with the icons, and each page in a window of its own.

use crate::frame::{Frame, Msg};
use crate::page::{self, AnyPage, Wish};
use crate::pages::display;
use crate::pages::power::Power;
use crate::pages::users::{
    Users,
    recovery::{RECOVERY, Step},
};
use crate::panel::{self, ITEMS, Opens, State, Typed, Where};
use crate::places;
use crate::service::Service;
use crate::view::panel::{ADDRESS, FOUND, LIST, SHEET, WORDS};
use crate::view::{panel as shown, parts};
use crate::words::Clock;
use doma_desktop::{ToCompositor, Topic};
use doma_toolkit::{
    App, AppInfo, Cx, Event, Key, KeyPress, Look, MenuItem, Mods, Start, Value, View, ViewCx, What,
    WindowSpec, alert, button,
};
use std::sync::Arc;

pub const APP: AppInfo = AppInfo {
    // As in every address, and as profiles and pins know it.
    id: "settings",
    name: panel::HOME,
};

/// The window with the icons. The window of a page has the key of the page.
pub const MAIN: &str = "main";
/// The question that comes before a change while an earlier version is in place.
const KEEP_FIRST: &str = "keep-first";

#[derive(Default, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(default, rename_all = "kebab-case")]
struct Choices {
    shape: panel::Shape,
    show_each_battery: Option<bool>,
}

pub struct ControlPanel {
    frame: Frame,
    state: State,
}

impl ControlPanel {
    pub fn new(
        service: Arc<dyn Service>,
        clock: Clock,
        pages: Vec<Box<dyn AnyPage>>,
        start: Start,
        cx: &mut Cx<Msg>,
    ) -> ControlPanel {
        cx.desktop(ToCompositor::Watch {
            what: vec![Topic::Lock],
        });
        let saved = start.saved.as_ref().map(display::brought_along);
        let saved = saved.as_ref();
        let mut app = ControlPanel {
            frame: Frame::new(service, clock, pages),
            state: State::restored(saved).unwrap_or_default(),
        };
        app.set_preferences(cx);
        app.act(cx, |frame, cx| frame.start(saved, cx));
        let shown: Vec<_> = app.frame.shown().collect();
        for page in shown {
            app.turned(page, cx);
        }
        // It was stopped with its windows open, and goes on with them.
        let again = app.state.open || app.frame.shown().next().is_some();
        if !again || !start.args.is_empty() {
            app.open(&start.args, cx);
        }
        app
    }

    pub fn frame(&self) -> &Frame {
        &self.frame
    }

    fn choices(&self) -> Choices {
        Choices {
            shape: self.state.shape,
            show_each_battery: self.frame.page::<Power>().map(|page| page.each),
        }
    }

    /// Does something, and hands on what it leads to.
    fn act(&mut self, cx: &mut Cx<Msg>, run: impl FnOnce(&mut Frame, &mut page::Cx<Msg>)) {
        let sender = cx.sender();
        let mut inner = page::Cx::new(page::Sender::new(move |message| sender.send(message)));
        run(&mut self.frame, &mut inner);
        for wish in inner.into_wishes() {
            match wish {
                Wish::Ask(answer) => cx.spawn(answer),
                Wish::Watch(work) => cx.listen(|_| work),
                Wish::Block(work) => cx.work(work),
                Wish::After(time, message) => cx.after(time, message),
                Wish::Copy(text) => cx.copy(text),
                Wish::Focus { window, id } => cx.focus(window, id),
                Wish::Raise(window) => cx.raise(window),
                Wish::Menu { window, id } => cx.open_menu(window, id),
                Wish::Reveal { window, list, row } => cx.reveal(window, list, row),
                // The frame does these itself.
                Wish::Apply(..) | Wish::Open { .. } | Wish::Go(_) | Wish::Report(_) => {}
            }
        }
    }

    /// The names of the tabs that each open page has now.
    fn tabs(&self) -> Vec<(&'static str, &'static [&'static str])> {
        let desk = self.frame.desk();
        let pages = self
            .frame
            .shown()
            .filter_map(|key| self.frame.page_named(key));
        pages.map(|page| (page.key(), page.tabs(desk))).collect()
    }

    /// Something was plugged in or out, and a page has more tabs or fewer. The one in front stays there if there still is one.
    fn keep_tabs(&mut self, before: Vec<(&'static str, &'static [&'static str])>) {
        for (key, before) in before {
            let page = self.frame.page_named(key);
            let Some(now) = page.map(|page| page.tabs(self.frame.desk())) else {
                continue;
            };
            if now != before {
                let front = before.get(self.state.tab(key).min(before.len() - 1));
                let at = now.iter().position(|name| Some(name) == front);
                self.state.tabs.insert(key.to_owned(), at.unwrap_or(0));
            }
        }
    }

    /// Forgets the tabs of windows that have closed, and ends with the last one.
    fn after(&mut self, cx: &mut Cx<Msg>) {
        let frame = &self.frame;
        let tabs = &mut self.state.tabs;
        tabs.retain(|page, _| frame.shown().any(|shown| shown == page));
        if !self.state.open && self.frame.shown().next().is_none() {
            self.frame.end();
            cx.quit();
        }
    }

    /// Somebody asks for these places, or for Control Panel itself. Whoever asks for a page gets only that.
    fn open(&mut self, addresses: &[String], cx: &mut Cx<Msg>) {
        let places: Vec<_> = addresses.iter().filter_map(|a| places::read(a)).collect();
        if places.is_empty() {
            self.state.open = true;
            cx.raise(MAIN);
        }
        for (page, place) in places {
            self.open_page(&page, place.as_deref(), cx);
        }
    }

    /// Tells a page which of its tabs shows.
    fn turned(&mut self, page: &str, cx: &mut Cx<Msg>) {
        let tab = self.state.tab(page);
        self.act(cx, |frame, cx| frame.turned(page, tab, cx));
    }

    fn open_page(&mut self, page: &str, place: Option<&str>, cx: &mut Cx<Msg>) {
        let Some(shown) = self.frame.page_named(page) else {
            return;
        };
        if let Some(place) = place {
            let tab = shown.tab_of(place, self.frame.desk());
            self.state.tabs.insert(page.to_owned(), tab);
        }
        self.state.selected = panel::item_of(page).map(|item| item.key.to_owned());
        self.act(cx, |frame, cx| {
            if frame.show(page, cx)
                && let Some(place) = place
            {
                frame.go_to(page, place, cx);
            }
        });
        self.turned(page, cx);
        // The others bring one of their windows to the front.
        if self
            .frame
            .page_named(page)
            .is_some_and(|page| page.has_window())
        {
            cx.raise(page);
        }
    }

    fn follow(&mut self, opens: Opens, cx: &mut Cx<Msg>) {
        match opens {
            Opens::Page(page) => self.open_page(page, None, cx),
            Opens::Place(page, place) => self.open_page(page, Some(place), cx),
            Opens::App(app) => self.act(cx, |frame, cx| frame.open_app(app, Vec::new(), cx)),
            Opens::AppAt(app, address) => self.act(cx, |frame, cx| {
                frame.open_app(app, vec![address.into()], cx)
            }),
        }
    }

    fn close(&mut self, window: &str, cx: &mut Cx<Msg>) {
        if window == MAIN {
            self.state.open = false;
        } else {
            self.act(cx, |frame, cx| frame.close_wanted(window, cx));
        }
    }

    /// The window shows something else now, or was asked to.
    fn arrived(&mut self, cx: &mut Cx<Msg>) {
        match self.state.at {
            Where::Home => cx.focus(MAIN, LIST),
            Where::Search => cx.focus(MAIN, WORDS),
        }
    }

    fn go(&mut self, to: Where, cx: &mut Cx<Msg>) {
        self.state.go(to);
        self.arrived(cx);
    }

    fn go_back(&mut self, cx: &mut Cx<Msg>) {
        if self.state.go_back() {
            self.arrived(cx);
        }
    }

    fn go_up(&mut self, cx: &mut Cx<Msg>) {
        if self.state.at != Where::Home {
            self.go(Where::Home, cx);
        }
    }

    fn open_selected(&mut self, cx: &mut Cx<Msg>) {
        if let Some(item) = self.state.chosen() {
            self.follow(item.opens, cx);
        }
    }

    fn open_hit(&mut self, at: usize, cx: &mut Cx<Msg>) {
        if let Some(hit) = self.state.hits().get(at) {
            self.follow(hit.opens, cx);
        }
    }

    fn show_as(&mut self, view: &str, cx: &mut Cx<Msg>) {
        if let Some((shape, ..)) = panel::Shape::ALL.into_iter().find(|(_, id, _)| *id == view) {
            self.state.shape = shape;
            self.arrived(cx);
            if let Some(at) = self.state.row() {
                cx.reveal(MAIN, LIST, at);
            }
        }
    }

    fn search_for(&mut self, words: String) {
        self.state.words = words;
        self.state.hit = (!self.state.hits().is_empty()).then_some(0);
    }

    fn go_to_typed(&mut self, cx: &mut Cx<Msg>) {
        let address = self.state.address();
        self.state.typed = None;
        match panel::typed(&address) {
            Typed::To(place) => self.go(place, cx),
            Typed::Opens(opens) => self.follow(opens, cx),
            Typed::Address(page, place) => self.open_page(&page, place.as_deref(), cx),
            Typed::Folder(folder) => {
                self.act(cx, |frame, cx| {
                    frame.open_app("explorer", vec![folder], cx);
                });
            }
            Typed::Words(words) => {
                self.search_for(words);
                self.go(Where::Search, cx);
            }
        }
    }

    /// Something in the window with the icons.
    fn main_event(&mut self, event: &Event, cx: &mut Cx<Msg>) {
        match (event.id.as_str(), &event.what) {
            ("", What::Close) | ("settings.close", What::Activate) => self.close(MAIN, cx),
            ("", What::Key(press)) => self.key(press, cx),
            (LIST, What::Select(selection)) => {
                let item = selection.single().and_then(|at| self.state.items().get(at));
                self.state.selected = item.map(|item| item.key.to_owned());
            }
            (LIST, What::Typed(typed)) => {
                let items = self.state.items();
                let found = typed.find(self.state.row(), items.len(), |at| items[at].name);
                if let Some(at) = found {
                    self.state.selected = Some(items[at].key.to_owned());
                    cx.reveal(MAIN, LIST, at);
                }
            }
            (LIST, What::Open(at)) => {
                if let Some(item) = self.state.items().get(*at) {
                    self.follow(item.opens, cx);
                }
            }
            ("settings.open", What::Activate) => self.open_selected(cx),
            (FOUND, What::Select(selection)) => self.state.hit = selection.single(),
            (FOUND, What::Open(at)) => self.open_hit(*at, cx),
            (WORDS, What::Change(Value::Text(words))) => {
                self.search_for(words.clone());
            }
            (WORDS, What::Submit) => {
                if let Some(at) = self.state.hit {
                    self.open_hit(at, cx);
                }
            }
            (WORDS, What::Cancel) | ("settings.search.close", What::Activate) => self.go_back(cx),
            ("settings.search" | "settings.go.search", What::Activate) => {
                match self.state.at == Where::Search {
                    true => self.go_back(cx),
                    false => self.go(Where::Search, cx),
                }
            }
            ("settings.back" | "settings.go.back", What::Activate) => self.go_back(cx),
            ("settings.forward" | "settings.go.forward", What::Activate) => {
                if self.state.go_forward() {
                    self.arrived(cx);
                }
            }
            ("settings.up" | "settings.go.up", What::Activate) => self.go_up(cx),
            ("settings.go.home", What::Activate) => self.go(Where::Home, cx),
            (ADDRESS, What::Change(Value::Text(typed))) => {
                self.state.typed = Some(typed.clone());
            }
            (ADDRESS, What::Submit) | ("settings.address.go", What::Activate) => {
                self.go_to_typed(cx);
            }
            (ADDRESS, What::Complete(id)) => {
                let item = ITEMS.iter().find(|item| item.id() == *id);
                self.state.typed = item.map(|item| item.name.to_owned());
            }
            (ADDRESS, What::Cancel) => {
                self.state.typed = None;
                self.arrived(cx);
            }
            (id, What::Activate) => {
                if let Some(view) = id.strip_prefix("settings.view.") {
                    self.show_as(view, cx);
                } else if let Some(opens) = shown::leads_to(id) {
                    self.state.typed = None;
                    self.follow(opens, cx);
                }
            }
            _ => {}
        }
    }

    fn key(&mut self, press: &KeyPress, cx: &mut Cx<Msg>) {
        let plain = press.mods.is_none();
        match press.key {
            Key::Backspace if plain => match self.state.back.is_empty() {
                true => self.go_up(cx),
                false => self.go_back(cx),
            },
            Key::F(3) if plain => self.go(Where::Search, cx),
            Key::Char('f') if press.mods == Mods::CTRL => self.go(Where::Search, cx),
            Key::F(4) if plain => cx.focus(MAIN, ADDRESS),
            Key::Char('l') if press.mods == Mods::CTRL => cx.focus(MAIN, ADDRESS),
            _ => {}
        }
    }

    /// Something around a page in its window. Returns whether it was that, and not the page itself.
    fn sheet_event(&mut self, event: &Event, cx: &mut Cx<Msg>) -> bool {
        match (event.id.as_str(), &event.what) {
            ("", What::Close | What::Cancel) | ("settings.sheet.close", What::Activate) => {
                self.close(&event.window, cx);
            }
            (field, What::Cancel) => {
                let page = self.frame.page_named(&event.window);
                if page.is_some_and(|page| page.takes_back(field, self.frame.desk())) {
                    return false;
                }
                self.close(&event.window, cx);
            }
            ("", What::Key(press)) if press.mods == Mods::ALT && press.latin == Some('w') => {
                self.close(&event.window, cx);
            }
            (SHEET, What::Change(Value::Choice(tab))) => {
                self.state.tabs.insert(event.window.clone(), *tab);
                self.turned(&event.window, cx);
            }
            _ => return false,
        }
        true
    }

    /// The question before a change during a visit. Returns whether it was about that.
    fn question_event(&mut self, event: &Event, cx: &mut Cx<Msg>) -> bool {
        match (event.id.as_str(), &event.what) {
            ("settings.keep-first.keep", What::Activate) => {
                self.act(cx, |frame, cx| {
                    frame.with_desk(cx, |desk, cx| desk.keep_version(cx))
                });
            }
            ("settings.keep-first.cancel", What::Activate) | ("", What::Close) => {
                self.act(cx, |frame, cx| {
                    frame.with_desk(cx, |desk, _| desk.stay_on_visit())
                });
            }
            _ => return false,
        }
        true
    }

    fn keep_first(&self) -> View {
        let Some(question) = self.frame.desk().keep_first() else {
            return View::new();
        };
        let more = "To change something here, keep this version first. It becomes the current one, and the newer versions stay in History.";
        alert(
            "settings.keep-first",
            "history",
            format!(
                "You are looking at an earlier version, “{}”.",
                question.version
            ),
            more,
            [
                button("settings.keep-first.keep", "Keep this version")
                    .on_return()
                    .disabled(question.busy),
                button("settings.keep-first.cancel", "Cancel")
                    .on_escape()
                    .disabled(question.busy),
            ],
        )
    }

    /// The window of a page: as wide as it says in the look, and higher only if there is more to say than usual.
    fn sheet(&self, page: &'static str) -> WindowSpec {
        let (width, _) = shown::sheet_size(page, Look::built_in());
        let item = panel::item_of(page);
        let name = item.map(|item| item.name).or(places::page_name(page));
        // Volume Control has no icon in Control Panel.
        let icon = item.map_or("speaker", |item| item.icon);
        WindowSpec::dialog(page, name.unwrap_or(page), "", width).icon(icon)
    }
}

impl App for ControlPanel {
    type Msg = Msg;
    const PREFERENCES: &'static str = "settings";

    fn preferences(&self) -> serde_json::Value {
        serde_json::json!(self.choices())
    }

    fn set_preferences(&mut self, cx: &mut Cx<Msg>) {
        let choices: Choices = cx.preferences_as();
        self.state.shape = choices.shape;
        self.act(cx, |frame, cx| {
            frame.on::<Power>(cx, |page, _, _| {
                page.each = choices.show_each_battery.unwrap_or(true);
            });
        });
    }

    fn windows(&self) -> Vec<WindowSpec> {
        let look = Look::built_in();
        let main = self.state.open.then(|| {
            let [width, height] = look.size.open.control_panel;
            let [least_width, least_height] = look.size.panel.least;
            WindowSpec::new(MAIN, panel::HOME, width, height)
                .min_size(least_width, least_height)
                .icon("settings")
        });
        let has_one = |page: &&str| {
            let page = self.frame.page_named(page);
            page.is_some_and(|page| page.has_window())
        };
        let sheets = self
            .frame
            .shown()
            .filter(has_one)
            .map(|page| self.sheet(page));
        let mut windows: Vec<WindowSpec> = main.into_iter().chain(sheets).collect();
        let question = self.frame.desk().keep_first().map(|_| {
            // It belongs to the window with the click.
            let asked = windows.iter().find(|window| window.key == self.state.front);
            let parent = asked.or(windows.last()).map_or("", |window| &window.key);
            WindowSpec::alert(KEEP_FIRST, "Keep this version?", parent)
        });
        windows.extend(self.frame.windows());
        windows.extend(question);
        windows
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        let desk = self.frame.desk();
        match window {
            MAIN => shown::main(&self.state, desk, cx),
            KEEP_FIRST => self.keep_first(),
            window => match self.frame.page_named(window) {
                Some(page) => shown::sheet(self.state.tab(window), page, desk, cx),
                None => self.frame.window_view(window, cx),
            },
        }
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        let before = self.choices();
        let is_sheet = self.frame.page_named(&event.window).is_some();
        if is_sheet || event.window == MAIN {
            self.state.front = event.window.clone();
        }
        match (event.id.as_str(), &event.what) {
            (crate::view::recovery::COPY, What::Activate) if event.window == RECOVERY => {
                if let Some(Step::Words { words }) = self
                    .frame
                    .page::<Users>()
                    .and_then(|page| page.recovery.step())
                {
                    cx.copy_private(words);
                }
            }
            (parts::CHANGES, What::Activate) => self.follow(Opens::App("changes"), cx),
            ("settings.about", What::Activate) => self.follow(Opens::App("about"), cx),
            (parts::TRY_AGAIN, What::Activate) => {
                self.act(cx, |frame, cx| {
                    frame.with_desk(cx, |desk, cx| desk.retry(cx))
                });
            }
            _ if event.window == MAIN => self.main_event(&event, cx),
            _ if event.window == KEEP_FIRST && self.question_event(&event, cx) => {}
            _ if is_sheet && self.sheet_event(&event, cx) => {}
            _ => self.act(cx, |frame, cx| frame.event(&event, cx)),
        }
        if self.choices() != before {
            cx.preferences_changed();
        }
        self.after(cx);
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        let tabs = self.tabs();
        self.act(cx, |frame, cx| frame.message(message, cx));
        self.keep_tabs(tabs);
        self.after(cx);
    }

    /// Search found a place in here while a window is open already.
    fn called(&mut self, addresses: Vec<String>, cx: &mut Cx<Msg>) {
        self.open(&addresses, cx);
    }

    fn menu(&self, window: &str, id: &str) -> Vec<MenuItem> {
        if window == MAIN {
            return shown::menu(&self.state, id);
        }
        let page = self.frame.page_in(window);
        page.map_or_else(Vec::new, |page| page.menu(id, self.frame.desk()))
    }

    fn row_of(&self, window: &str, list: &str, name: &str) -> Option<usize> {
        if window == MAIN {
            let has_it = list == LIST;
            return self
                .state
                .items()
                .iter()
                .position(|item| item.name == name)
                .filter(|_| has_it);
        }
        let page = self.frame.page_in(window)?;
        page.row_of(list, name, self.frame.desk())
    }

    fn save(&self) -> serde_json::Value {
        let mut saved = self.frame.save();
        if self.state.open || self.frame.shown().next().is_some() {
            saved["window"] = serde_json::to_value(&self.state).unwrap_or_default();
        }
        saved
    }
}
