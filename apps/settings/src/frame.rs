//! The window without its picture: the list of pages, the one that is open, and the profile they share.

use crate::desk::{self, Desk};
use crate::page::{AnyMessage, AnyPage, Cx, Page, WINDOW, Wish};
use crate::places;
use crate::service::{Fault, Service};
use crate::words::Clock;
use doma_toolkit::{Event, View, ViewCx, WindowSpec};
use serde_json::{Map, Value, json};
use std::sync::Arc;
use std::time::Duration;

pub enum Msg {
    Desk(desk::Msg),
    /// For the page with this key.
    Page(&'static str, AnyMessage),
    /// Another app was asked to open something.
    Opened(Result<(), Fault>),
    /// The window has waited long enough for its last changes.
    CloseNow,
}

/// How long the window stays for its last changes. Usually they are written before anybody sees that it waits.
const LAST_CHANGES: Duration = Duration::from_secs(5);

pub struct Frame {
    desk: Desk,
    pages: Vec<Box<dyn AnyPage>>,
    at: usize,
    /// The window should close once its last changes are written. How many had been refused before.
    closing: Option<u64>,
    closed: bool,
}

impl Frame {
    /// `pages` in the order of the list. There has to be at least one.
    pub fn new(service: Arc<dyn Service>, clock: Clock, pages: Vec<Box<dyn AnyPage>>) -> Frame {
        assert!(!pages.is_empty(), "Settings needs a page");
        Frame {
            desk: Desk::new(service, clock),
            pages,
            at: 0,
            closing: None,
            closed: false,
        }
    }

    /// Starts from what was saved, and goes to the place that somebody asked for. Asks for the profile, and shows the
    /// page without waiting for it.
    pub fn start(&mut self, saved: Option<&Value>, args: &[String], cx: &mut Cx<Msg>) {
        if let Some(saved) = saved {
            self.desk.expect(&saved["computers"]);
            for page in &mut self.pages {
                if let Some(saved) = saved.get("pages").and_then(|pages| pages.get(page.key())) {
                    page.restore(saved);
                }
            }
            let open = saved.get("page").and_then(Value::as_str);
            if let Some(at) = open.and_then(|open| self.find(open)) {
                self.at = at;
            }
        }
        cx.within(Msg::Desk, |cx| self.desk.start(cx));
        self.with_page(cx, |page, desk, cx| page.show(desk, cx));
        self.open(args, cx);
    }

    /// Goes to each of these addresses, such as `doma:settings/storage/cleared`. The last one wins. What isn't an
    /// address of Settings is ignored.
    pub fn open(&mut self, addresses: &[String], cx: &mut Cx<Msg>) {
        for address in addresses {
            if let Some((page, place)) = places::read(address) {
                self.go_to(&page, place.as_deref(), cx);
            }
        }
    }

    fn go_to(&mut self, page: &str, place: Option<&str>, cx: &mut Cx<Msg>) {
        if !self.turn_to(page, cx) {
            return;
        }
        // Not where it was the last time: that may be something that this page doesn't have now.
        let Some(place) = place else {
            return cx.focus("settings.pages");
        };
        let mut found = None;
        self.with_page(cx, |page, desk, cx| found = page.go_to(place, desk, cx));
        if let Some(id) = found {
            cx.focus(id);
        }
    }

    /// Turns to a page. Returns whether there is one with this key.
    pub fn turn_to(&mut self, key: &str, cx: &mut Cx<Msg>) -> bool {
        let Some(at) = self.find(key) else {
            return false;
        };
        if at != self.at {
            self.with_page(cx, |page, desk, cx| page.leave(desk, cx));
            self.pages[self.at].hide();
            self.at = at;
            // It was about something on the other page.
            if self.desk.setup().is_some() {
                self.desk.dismiss_trouble();
            }
            self.with_page(cx, |page, desk, cx| page.show(desk, cx));
        }
        true
    }

    fn find(&self, key: &str) -> Option<usize> {
        self.pages.iter().position(|page| page.key() == key)
    }

    /// The key of the page in view.
    pub fn current(&self) -> &'static str {
        self.pages[self.at].key()
    }

    pub fn current_page(&self) -> &dyn AnyPage {
        &*self.pages[self.at]
    }

    pub fn keys(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.pages.iter().map(|page| page.key())
    }

    pub fn desk(&self) -> &Desk {
        &self.desk
    }

    /// Does something with the profile itself: answer its question, or try again.
    pub fn with_desk(&mut self, cx: &mut Cx<Msg>, run: impl FnOnce(&mut Desk, &mut Cx<desk::Msg>)) {
        cx.within(Msg::Desk, |cx| run(&mut self.desk, cx));
        self.tell_page(cx);
    }

    /// Opens another app, or shows it.
    pub fn open_app(&mut self, app: &str, cx: &mut Cx<Msg>) {
        let answer = self.desk.service().open(app.to_owned(), Vec::new());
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

    /// Does something on the page in view.
    pub fn with_page(
        &mut self,
        cx: &mut Cx<Msg>,
        run: impl FnOnce(&mut dyn AnyPage, &Desk, &mut Cx<AnyMessage>),
    ) {
        self.with(self.at, cx, run)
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
        self.carry_out(inner.into_wishes(), cx);
    }

    /// Does what concerns the profile or another app, and passes on the rest.
    fn carry_out(&mut self, wishes: Vec<Wish<Msg>>, cx: &mut Cx<Msg>) {
        let mut applied = false;
        for wish in wishes {
            match wish {
                Wish::Apply(changes, tell) => {
                    applied = true;
                    cx.within(Msg::Desk, |cx| self.desk.apply(changes, tell, cx));
                }
                Wish::Open { app, files } => {
                    let answer = self.desk.service().open(app, files);
                    cx.ask(async move { Msg::Opened(answer.await) });
                }
                Wish::Report(fault) => self.desk.report(fault),
                other => cx.wish(other),
            }
        }
        // The page sees its own click in the profile right away.
        if applied {
            self.tell_page(cx);
        }
    }

    /// Tells the page in view that the profile is different.
    fn tell_page(&mut self, cx: &mut Cx<Msg>) {
        self.with_page(cx, tell);
    }

    /// The windows that pages have open besides the one of Settings.
    pub fn windows(&self) -> Vec<WindowSpec> {
        let open = |at: &usize| *at == self.at || self.pages[*at].keeps_windows();
        (0..self.pages.len())
            .filter(open)
            .flat_map(|at| self.pages[at].windows(&self.desk))
            .collect()
    }

    /// The page that a window belongs to, by the beginning of its key.
    fn owner(&self, window: &str) -> usize {
        let key = window.split('.').next().unwrap_or_default();
        self.find(key).unwrap_or(self.at)
    }

    pub fn window_view(&self, window: &str, cx: &ViewCx) -> View {
        self.pages[self.owner(window)].window_view(window, &self.desk, cx)
    }

    /// A control was used: one of the page in view, or one in a window that belongs to a page.
    pub fn event(&mut self, event: &Event, cx: &mut Cx<Msg>) {
        let at = match event.window.as_str() {
            WINDOW => self.at,
            window => self.owner(window),
        };
        self.with(at, cx, |page, desk, cx| page.event(event, desk, cx));
    }

    pub fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        if self.closed {
            return;
        }
        match message {
            Msg::Desk(message) => {
                if cx.within(Msg::Desk, |cx| self.desk.message(message, cx)) {
                    self.tell_page(cx);
                }
            }
            Msg::Page(key, message) => {
                if let Some(at) = self.find(key) {
                    self.with(at, cx, |page, desk, cx| page.message(message, desk, cx));
                }
            }
            Msg::Opened(Ok(())) => {}
            Msg::Opened(Err(fault)) => self.desk.report(fault),
            Msg::CloseNow => {
                if self.closing.is_some() {
                    self.close();
                }
            }
        }
        self.close_if_done();
    }

    /// The person wants the window closed. What was typed is saved first, and what was clicked is written, so the window can
    /// stay for a moment. It stays open if that doesn't work, or if there is a question to answer. Asked a second time, it
    /// closes whatever happens. [`Frame::is_closed`] says when it has.
    pub fn close_wanted(&mut self, cx: &mut Cx<Msg>) {
        if self.closing.is_some() {
            return self.close();
        }
        let refused = self.desk.refusals();
        self.with_page(cx, |page, desk, cx| page.leave(desk, cx));
        if self.desk.keep_first().is_some() {
            return;
        }
        self.closing = Some(refused);
        cx.after(LAST_CHANGES, Msg::CloseNow);
        self.close_if_done();
    }

    fn close_if_done(&mut self) {
        if let Some(refused) = self.closing
            && !self.closed
            && !self.desk.is_busy()
        {
            match self.desk.refusals() == refused {
                true => self.close(),
                // The window says what didn't work.
                false => self.closing = None,
            }
        }
    }

    pub fn is_closed(&self) -> bool {
        self.closed
    }

    /// The window closes. Nothing goes on out of sight.
    pub fn close(&mut self) {
        self.pages[self.at].hide();
        for page in &mut self.pages {
            page.close();
        }
        self.desk.stop();
        self.closed = true;
    }

    pub fn save(&self) -> Value {
        let pages: Map<String, Value> = self
            .pages
            .iter()
            .map(|page| (page.key().to_owned(), page.save()))
            .filter(|(_, saved)| !saved.is_null())
            .collect();
        json!({ "page": self.current(), "pages": pages, "computers": self.desk.known_computers() })
    }
}

fn tell(page: &mut dyn AnyPage, desk: &Desk, cx: &mut Cx<AnyMessage>) {
    page.desk_changed(desk, cx)
}
