//! The window of Settings, with the toolkit: the list of pages on the left, and the one that is open beside it.

use crate::desk::Desk;
use crate::frame::{Frame, Msg};
use crate::page::{self, AnyPage, WINDOW, Wish};
use crate::places;
use crate::service::{FaultKind, Service};
use crate::view::parts;
use crate::words::Clock;
use doma_toolkit::{
    Align, App, AppInfo, Choice, Cx, Event, Look, MenuItem, Mods, Start, View, ViewCx, What,
    WindowSpec, alert, button, pages, row,
};
use std::sync::Arc;

pub const APP: AppInfo = AppInfo {
    id: "settings",
    name: "Settings",
};

/// The question that comes before a change while an earlier version is in place.
const KEEP_FIRST: &str = "keep-first";

pub struct Settings {
    frame: Frame,
}

impl Settings {
    pub fn new(
        service: Arc<dyn Service>,
        clock: Clock,
        pages: Vec<Box<dyn AnyPage>>,
        start: Start,
        cx: &mut Cx<Msg>,
    ) -> Settings {
        let mut settings = Settings {
            frame: Frame::new(service, clock, pages),
        };
        settings.act(cx, |frame, cx| {
            frame.start(start.saved.as_ref(), &start.args, cx)
        });
        settings
    }

    pub fn frame(&self) -> &Frame {
        &self.frame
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
                Wish::Menu(id) => cx.open_menu(WINDOW, id),
                // The frame does these itself.
                Wish::Apply(..) | Wish::Open { .. } | Wish::Report(_) => {}
            }
        }
    }

    fn close(&mut self, cx: &mut Cx<Msg>) {
        self.frame.close();
        cx.quit();
    }

    fn pages(&self, cx: &ViewCx) -> View {
        let keys: Vec<&str> = self.frame.keys().collect();
        let open = keys.iter().position(|key| *key == self.frame.current());
        let choices = keys.iter().map(|key| {
            Choice::new(places::page_name(key).unwrap_or(key))
                .id(format!("settings.page.{key}"))
                .icon(*key)
        });
        pages("settings.pages", "Pages", open.unwrap_or(0), choices, cx)
    }

    fn main(&self, cx: &ViewCx) -> View {
        // Lists count their rows in physical pixels, and the toolkit makes a view again at another scale only if it asked
        // for the size. Without this, a click after moving to a sharper display hits the wrong row.
        let _ = cx.window_size();
        let sizes = &cx.look().size.settings;
        let desk = self.frame.desk();
        let mut page = self.frame.current_page().view(desk, cx);
        page.children.extend(trouble(desk));
        let page = page
            .paddings(
                sizes.padding[0],
                sizes.padding[1],
                sizes.padding[0],
                sizes.padding[1],
            )
            .gap(sizes.gap)
            .grow();
        row([self.pages(cx), page]).align(Align::Stretch).grow()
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
                button("settings.keep-first.cancel", "Cancel")
                    .on_escape()
                    .disabled(question.busy),
                button("settings.keep-first.keep", "Keep this version")
                    .on_return()
                    .disabled(question.busy),
            ],
        )
    }
}

/// The line that says what didn't work.
fn trouble(desk: &Desk) -> Option<View> {
    let trouble = desk.trouble()?;
    let again = trouble.kind == FaultKind::Gone || desk.setup().is_none();
    let again = again.then(|| button("settings.try-again", "Try again"));
    let line = row([parts::warning("settings.trouble", &trouble.text).grow()]
        .into_iter()
        .chain(again))
    .gap(9.0)
    .rigid();
    Some(line)
}

impl App for Settings {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        let size = Look::built_in().size.open.settings;
        let main = WindowSpec::framed(WINDOW, "Settings", size).min_size(560.0, 420.0);
        let desk = self.frame.desk();
        let question = desk
            .keep_first()
            .map(|_| WindowSpec::alert(KEEP_FIRST, "Keep this version?", WINDOW));
        std::iter::once(main)
            .chain(self.frame.windows())
            .chain(question)
            .collect()
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        match window {
            WINDOW => self.main(cx),
            KEEP_FIRST => self.keep_first(),
            window => self.frame.window_view(window, cx),
        }
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        match (event.id.as_str(), &event.what) {
            ("", What::Close) if event.window == WINDOW => self.close(cx),
            ("", What::Key(press))
                if press.mods == Mods::ALT
                    && press.latin == Some('w')
                    && event.window == WINDOW =>
            {
                self.close(cx)
            }
            ("settings.pages", What::Select(selection)) => {
                let key = selection.single().and_then(|at| self.frame.keys().nth(at));
                if let Some(key) = key {
                    self.act(cx, |frame, cx| {
                        frame.turn_to(key, cx);
                    });
                }
            }
            // `Return` in the list goes on to the page.
            ("settings.pages", What::Open(_)) => {}
            ("settings.try-again", What::Activate) => {
                self.act(cx, |frame, cx| {
                    frame.with_desk(cx, |desk, cx| desk.retry(cx))
                });
            }
            ("settings.keep-first.keep", What::Activate) => {
                self.act(cx, |frame, cx| {
                    frame.with_desk(cx, |desk, cx| desk.keep_version(cx))
                });
            }
            ("settings.keep-first.cancel", What::Activate) => self.stay(cx),
            ("", What::Close) if event.window == KEEP_FIRST => self.stay(cx),
            _ => self.act(cx, |frame, cx| frame.event(&event, cx)),
        }
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        self.act(cx, |frame, cx| frame.message(message, cx));
    }

    /// Search found a place in Settings while the window is open already.
    fn called(&mut self, addresses: Vec<String>, cx: &mut Cx<Msg>) {
        self.act(cx, |frame, cx| frame.open(&addresses, cx));
    }

    fn menu(&self, _window: &str, id: &str) -> Vec<MenuItem> {
        self.frame.current_page().menu(id, self.frame.desk())
    }

    fn row_of(&self, _window: &str, list: &str, name: &str) -> Option<usize> {
        if list == "settings.pages" {
            return self
                .frame
                .keys()
                .position(|key| places::page_name(key) == Some(name));
        }
        let page = self.frame.current_page();
        page.row_of(list, name, self.frame.desk())
    }

    fn save(&self) -> serde_json::Value {
        self.frame.save()
    }
}

impl Settings {
    fn stay(&mut self, cx: &mut Cx<Msg>) {
        self.act(cx, |frame, cx| {
            frame.with_desk(cx, |desk, _| desk.stay_on_visit())
        });
    }
}
