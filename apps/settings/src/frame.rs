//! The pages, each in a window of its own, and the profile they share. Without their pictures.

use crate::desk::{self, Desk};
use crate::page::{AnyMessage, AnyPage, Cx, Page, WINDOW, Wish};
use crate::places;
use crate::service::{Fault, Service};
use crate::words::Clock;
use doma_toolkit::{Event, Kind, View, ViewCx, WindowSpec};
use serde_json::{Map, Value, json};
use std::sync::Arc;
use std::time::Duration;

pub enum Msg {
    Desk(desk::Msg),
    /// For the page with this key.
    Page(&'static str, AnyMessage),
    /// Another app was asked to open something.
    Opened(Result<(), Fault>),
    /// A window has waited long enough for its last changes.
    CloseNow(u64),
}

/// How long a window stays for its last changes. Usually they are written before anybody sees that it waits.
const LAST_CHANGES: Duration = Duration::from_secs(5);

pub struct Frame {
    desk: Desk,
    pages: Vec<Box<dyn AnyPage>>,
    /// The pages with a window. The one that somebody asked for last is at the end.
    shown: Vec<usize>,
    /// Pages whose window should close once the last changes are written.
    closing: Vec<Closing>,
    closings: u64,
    ended: bool,
}

struct Closing {
    page: usize,
    /// How many changes had been refused before.
    refused: u64,
    number: u64,
}

impl Frame {
    pub fn new(service: Arc<dyn Service>, clock: Clock, pages: Vec<Box<dyn AnyPage>>) -> Frame {
        Frame {
            desk: Desk::new(service, clock),
            pages,
            shown: Vec::new(),
            closing: Vec::new(),
            closings: 0,
            ended: false,
        }
    }

    /// Starts from what was saved, with the windows that were open. Asks for the profile, and waits for nothing.
    pub fn start(&mut self, saved: Option<&Value>, cx: &mut Cx<Msg>) {
        let saved = saved.unwrap_or(&Value::Null);
        for page in &mut self.pages {
            if let Some(saved) = saved["pages"].get(page.key()) {
                page.restore(saved);
            }
        }
        cx.within(Msg::Desk, |cx| self.desk.start(cx));
        let shown = saved["shown"].as_array().into_iter().flatten();
        for page in shown.filter_map(Value::as_str) {
            self.show(page, cx);
        }
    }

    /// Goes to each of these addresses, such as `doma:settings/storage/cleared`. What isn't an address of a page is
    /// ignored.
    pub fn open(&mut self, addresses: &[String], cx: &mut Cx<Msg>) {
        for address in addresses {
            if let Some((page, place)) = places::read(address) {
                self.show(&page, cx);
                if let Some(place) = place {
                    self.go_to(&page, &place, cx);
                }
            }
        }
    }

    /// Opens the window of a page, if it isn't open yet. Returns whether there is one with this key.
    pub fn show(&mut self, key: &str, cx: &mut Cx<Msg>) -> bool {
        let Some(at) = self.find(key) else {
            return false;
        };
        // Somebody wants it again.
        self.closing.retain(|closing| closing.page != at);
        let is_new = !self.shown.contains(&at);
        self.shown.retain(|shown| *shown != at);
        self.shown.push(at);
        if is_new {
            self.with(at, cx, |page, desk, cx| page.show(desk, cx));
        }
        true
    }

    /// The window of a page shows this tab now.
    pub fn turned(&mut self, key: &str, tab: usize, cx: &mut Cx<Msg>) {
        if let Some(at) = self.find(key) {
            self.with(at, cx, |page, desk, cx| page.turned(tab, desk, cx));
        }
    }

    /// Gives the keyboard to a place on a page that shows.
    pub fn go_to(&mut self, key: &str, place: &str, cx: &mut Cx<Msg>) {
        let Some(at) = self.find(key) else { return };
        let mut found = None;
        self.with(at, cx, |page, desk, cx| found = page.go_to(place, desk, cx));
        if let Some(id) = found {
            cx.focus_in(self.pages[at].key(), id);
        }
    }

    fn find(&self, key: &str) -> Option<usize> {
        self.pages.iter().position(|page| page.key() == key)
    }

    /// The keys of the pages that show. The one that somebody asked for last is at the end.
    pub fn shown(&self) -> impl DoubleEndedIterator<Item = &'static str> + '_ {
        self.shown.iter().map(|at| self.pages[*at].key())
    }

    pub fn keys(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.pages.iter().map(|page| page.key())
    }

    /// The page with this key.
    pub fn page_named(&self, key: &str) -> Option<&dyn AnyPage> {
        self.find(key).map(|at| &*self.pages[at])
    }

    /// The page that a window belongs to: its own, or another one that the page has opened.
    pub fn page_in(&self, window: &str) -> Option<&dyn AnyPage> {
        self.page_named(window.split('.').next()?)
    }

    pub fn desk(&self) -> &Desk {
        &self.desk
    }

    /// Does something with the profile itself: answer its question, or try again.
    pub fn with_desk(&mut self, cx: &mut Cx<Msg>, run: impl FnOnce(&mut Desk, &mut Cx<desk::Msg>)) {
        cx.within(Msg::Desk, |cx| run(&mut self.desk, cx));
        self.tell_pages(cx);
    }

    /// Opens another app, or shows it.
    pub fn open_app(&mut self, app: &str, files: Vec<String>, cx: &mut Cx<Msg>) {
        let answer = self.desk.service().open(app.to_owned(), files);
        cx.ask(async move { Msg::Opened(answer.await) });
    }

    /// A page by its type, wherever it is in the list.
    pub fn page<P: Page>(&self) -> Option<&P> {
        self.pages
            .iter()
            .find_map(|page| page.as_any().downcast_ref())
    }

    /// Does something on a page, such as what a click asks for.
    pub fn on<P: Page>(
        &mut self,
        cx: &mut Cx<Msg>,
        run: impl FnOnce(&mut P, &Desk, &mut Cx<P::Msg>),
    ) {
        let found = self.pages.iter().position(|page| page.as_any().is::<P>());
        if let Some(at) = found {
            self.with(at, cx, |page, desk, cx| {
                if let Some(page) = page.as_any_mut().downcast_mut::<P>() {
                    cx.within(
                        |message| Box::new(message) as AnyMessage,
                        |cx| run(page, desk, cx),
                    );
                }
            });
        }
    }

    fn with(
        &mut self,
        at: usize,
        cx: &mut Cx<Msg>,
        run: impl FnOnce(&mut dyn AnyPage, &Desk, &mut Cx<AnyMessage>),
    ) {
        let page = &mut self.pages[at];
        let key = page.key();
        let mut inner = Cx::new(cx.sender());
        inner.within(
            move |message| Msg::Page(key, message),
            |cx| run(&mut **page, &self.desk, cx),
        );
        self.carry_out(at, inner.into_wishes(), cx);
    }

    /// Does what concerns the profile or another app, and passes on the rest.
    fn carry_out(&mut self, at: usize, wishes: Vec<Wish<Msg>>, cx: &mut Cx<Msg>) {
        let mut applied = false;
        let own = self.pages[at].key();
        let real = |window: String| if window == WINDOW { own.into() } else { window };
        for wish in wishes {
            match wish {
                Wish::Apply(changes, tell) => {
                    applied = true;
                    cx.within(Msg::Desk, |cx| self.desk.apply_in(own, changes, tell, cx));
                }
                Wish::Open { app, files } => {
                    let answer = self.desk.service().open(app, files);
                    cx.ask(async move { Msg::Opened(answer.await) });
                }
                Wish::Report(fault) => self.desk.report(fault),
                Wish::Go(address) => self.open(&[address], cx),
                Wish::Focus { window, id } => cx.focus_in(real(window), id),
                Wish::Menu { window, id } => cx.wish(Wish::Menu {
                    window: real(window),
                    id,
                }),
                Wish::Reveal { window, list, row } => cx.wish(Wish::Reveal {
                    window: real(window),
                    list,
                    row,
                }),
                other => cx.wish(other),
            }
        }
        // The page sees its own click in the profile right away.
        if applied {
            self.tell_pages(cx);
        }
    }

    /// Tells the pages that show that the profile is different.
    fn tell_pages(&mut self, cx: &mut Cx<Msg>) {
        for at in self.shown.clone() {
            self.with(at, cx, tell);
        }
    }

    /// The windows that pages have open besides their own.
    pub fn windows(&self) -> Vec<WindowSpec> {
        let mut all = Vec::new();
        for at in &self.shown {
            let page = &self.pages[*at];
            all.extend(page.windows(&self.desk).into_iter().map(|mut spec| {
                if let Kind::Dialog { parent } | Kind::Popup { parent, .. } = &mut spec.kind
                    && parent == WINDOW
                {
                    *parent = page.key().into();
                }
                spec
            }));
        }
        all
    }

    /// What a window shows that a page has opened.
    pub fn window_view(&self, window: &str, cx: &ViewCx) -> View {
        match self.page_in(window) {
            Some(page) => page.window_view(window, &self.desk, cx),
            None => View::new(),
        }
    }

    /// A control was used: one of a page, or one in a window that it has opened.
    pub fn event(&mut self, event: &Event, cx: &mut Cx<Msg>) {
        let key = event.window.split('.').next().unwrap_or_default();
        if let Some(at) = self.find(key) {
            self.with(at, cx, |page, desk, cx| page.event(event, desk, cx));
        }
        self.hide_empty();
    }

    pub fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        if self.ended {
            return;
        }
        match message {
            Msg::Desk(message) => {
                if cx.within(Msg::Desk, |cx| self.desk.message(message, cx)) {
                    self.tell_pages(cx);
                }
            }
            Msg::Page(key, message) => {
                if let Some(at) = self.find(key) {
                    self.with(at, cx, |page, desk, cx| page.message(message, desk, cx));
                }
            }
            Msg::Opened(Ok(())) => {}
            Msg::Opened(Err(fault)) => self.desk.report(fault),
            Msg::CloseNow(number) => {
                let late = self.closing.iter().find(|one| one.number == number);
                if let Some(page) = late.map(|one| one.page) {
                    self.hide(page);
                }
            }
        }
        self.close_if_done();
        self.hide_empty();
    }

    /// A page without a window of its own is over with the last of its others.
    fn hide_empty(&mut self) {
        let empty = |at: &usize| {
            let page = &self.pages[*at];
            !page.has_window() && page.windows(&self.desk).is_empty()
        };
        let over: Vec<usize> = self.shown.iter().copied().filter(empty).collect();
        over.into_iter().for_each(|at| self.hide(at));
    }

    /// The person wants the window of a page closed. What was typed is saved first, and what was clicked is written, so the
    /// window can stay for a moment. It stays open if that doesn't work, or if there is a question to answer. Asked a second
    /// time, it closes whatever happens. [`Frame::shown`] says when it has.
    pub fn close_wanted(&mut self, key: &str, cx: &mut Cx<Msg>) {
        let Some(at) = self.find(key).filter(|at| self.shown.contains(at)) else {
            return;
        };
        if self.closing.iter().any(|closing| closing.page == at) {
            return self.hide(at);
        }
        if self.pages[at].waits_for_answer() {
            return;
        }
        let refused = self.desk.refusals();
        self.with(at, cx, |page, desk, cx| page.leave(desk, cx));
        if self.desk.keep_first().is_some() {
            return;
        }
        self.closings += 1;
        self.closing.push(Closing {
            page: at,
            refused,
            number: self.closings,
        });
        cx.after(LAST_CHANGES, Msg::CloseNow(self.closings));
        self.close_if_done();
    }

    fn close_if_done(&mut self) {
        if self.closing.is_empty() || self.desk.is_busy() {
            return;
        }
        let refused = self.desk.refusals();
        for closing in std::mem::take(&mut self.closing) {
            // Otherwise the window says what didn't work.
            if closing.refused == refused {
                self.hide(closing.page);
            }
        }
    }

    /// The window of a page closes. Nothing goes on out of sight.
    fn hide(&mut self, at: usize) {
        self.desk.service().closed_page(self.pages[at].key());
        self.closing.retain(|closing| closing.page != at);
        self.shown.retain(|shown| *shown != at);
        self.pages[at].hide();
        // It was about something on this page.
        if self.desk.setup().is_some() {
            self.desk.dismiss_trouble();
        }
    }

    /// The last window has closed.
    pub fn end(&mut self) {
        for at in std::mem::take(&mut self.shown) {
            self.pages[at].hide();
        }
        self.desk.stop();
        self.ended = true;
    }

    pub fn save(&self) -> Value {
        let pages: Map<String, Value> = self
            .pages
            .iter()
            .map(|page| (page.key().to_owned(), page.save()))
            .filter(|(_, saved)| !saved.is_null())
            .collect();
        let shown: Vec<&str> = self.shown().collect();
        json!({ "shown": shown, "pages": pages })
    }
}

fn tell(page: &mut dyn AnyPage, desk: &Desk, cx: &mut Cx<AnyMessage>) {
    page.desk_changed(desk, cx)
}
