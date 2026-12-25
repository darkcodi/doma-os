//! Displays, connected to the compositor and the profile.

use std::sync::Arc;
use std::time::Duration;

use doma_profile::Change;
use serde_json::Value;

use super::displays::{self, Ask, Displays, Seen, together};
use super::screens::Screens;
use super::system::System;
use super::{Failure, Known, Ticket};
use crate::desk::{Desk, Reach};
use crate::page::{Cx, Page, Watch};
use crate::service::Fault;

pub enum Msg {
    /// The compositor can be asked from now on.
    Ready(Result<Arc<dyn Screens>, Fault>),
    Seen(Known<Seen>),
    Done(Ticket, Result<(), Failure>),
    Tick(u64),
}

pub struct DisplaysPage {
    pub model: Displays,
    system: Arc<dyn System>,
    screens: Option<Arc<dyn Screens>>,
    starting: bool,
    visible: bool,
    watch: Option<Watch>,
}

impl DisplaysPage {
    pub fn new(system: Arc<dyn System>) -> DisplaysPage {
        DisplaysPage {
            model: Displays::new(displays::Saved::default()),
            system,
            screens: None,
            starting: false,
            visible: false,
            watch: None,
        }
    }

    /// Does something on the page, such as `page.act(desk, cx, Displays::keep)`.
    pub fn act(
        &mut self,
        desk: &Desk,
        cx: &mut Cx<Msg>,
        run: impl FnOnce(&mut Displays) -> Vec<Ask>,
    ) {
        for ask in run(&mut self.model) {
            self.carry_out(ask, desk, cx);
        }
    }

    /// **Try again** after the compositor was gone.
    pub fn again(&mut self, cx: &mut Cx<Msg>) {
        self.model.again();
        self.screens = None;
        self.start(cx);
    }

    fn carry_out(&mut self, ask: Ask, desk: &Desk, cx: &mut Cx<Msg>) {
        let answer = |ticket: Ticket, result: Result<(), Fault>| {
            Msg::Done(ticket, result.map_err(|fault| Failure::Said(fault.text)))
        };
        match (ask, &self.screens) {
            (Ask::Tick(round), _) => cx.after(Duration::from_secs(1), Msg::Tick(round)),
            (Ask::Change(changes), _) => cx.apply(changes),
            (Ask::Save { ticket, displays }, _) => {
                let saved = self.system.saved_displays();
                let service = desk.service().clone();
                let here = desk.here().map(str::to_owned);
                cx.ask(async move {
                    let Some(computer) = here else {
                        return answer(ticket, Err(Fault::gone()));
                    };
                    let saved = match saved.await {
                        Ok(saved) => saved,
                        Err(fault) => return answer(ticket, Err(fault)),
                    };
                    let displays = together(&saved, &displays);
                    let change = Change::SetDisplays { computer, displays };
                    answer(ticket, service.apply(vec![change]).await.map(|_| ()))
                });
            }
            (Ask::Try { ticket, displays }, Some(screens)) => {
                let done = screens.try_layout(displays);
                cx.ask(async move { answer(ticket, done.await) });
            }
            (Ask::Keep(ticket), Some(screens)) => {
                let done = screens.keep();
                cx.ask(async move { answer(ticket, done.await) });
            }
            (Ask::GoBack(ticket), Some(screens)) => {
                let done = screens.go_back();
                cx.ask(async move { answer(ticket, done.await) });
            }
            // Without a connection there is no picture to change.
            (Ask::Try { .. } | Ask::Keep(_) | Ask::GoBack(_), None) => {}
        }
    }

    fn start(&mut self, cx: &mut Cx<Msg>) {
        if !std::mem::replace(&mut self.starting, true) {
            let screens = self.system.screens();
            cx.ask(async move { Msg::Ready(screens.await) });
        }
    }

    fn follow(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        let Some(screens) = &self.screens else {
            return self.start(cx);
        };
        let mut state = screens.state();
        let now = state.borrow_and_update().clone();
        self.watch = Some(cx.watch(|tell| async move {
            while state.changed().await.is_ok() {
                let now = state.borrow_and_update().clone();
                tell.send(Msg::Seen(now));
            }
        }));
        self.take(now, desk, cx);
    }

    fn take(&mut self, now: Known<Seen>, desk: &Desk, cx: &mut Cx<Msg>) {
        match now {
            Known::NotYet => {}
            Known::Gone(why) => {
                self.screens = None;
                self.watch = None;
                self.model.gone(why);
            }
            Known::Seen(seen) => self.act(desk, cx, |displays| displays.seen(seen)),
        }
    }

    fn read(&mut self, desk: &Desk) {
        if let Some(setup) = desk.setup() {
            let own = desk.is_own("night-light");
            let reach = desk.reach(if own { Reach::Here } else { Reach::All });
            self.model.profile(setup.night_light.clone(), reach);
        }
    }
}

impl Page for DisplaysPage {
    type Msg = Msg;

    fn key(&self) -> &'static str {
        "displays"
    }

    fn show(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        self.visible = true;
        self.read(desk);
        self.follow(desk, cx);
    }

    fn hide(&mut self) {
        self.visible = false;
        self.watch = None;
        // The next time, the compositor says anew how many seconds are left.
        self.screens = None;
        self.model.leave();
    }

    fn desk_changed(&mut self, desk: &Desk, _: &mut Cx<Msg>) {
        self.read(desk);
    }

    fn message(&mut self, message: Msg, desk: &Desk, cx: &mut Cx<Msg>) {
        match message {
            Msg::Ready(ready) => {
                self.starting = false;
                match ready {
                    Ok(_) if !self.visible => {}
                    Ok(screens) => {
                        self.screens = Some(screens);
                        self.follow(desk, cx);
                    }
                    Err(fault) => self.model.gone(fault.text),
                }
            }
            Msg::Seen(now) => self.take(now, desk, cx),
            Msg::Done(ticket, result) => {
                self.act(desk, cx, |displays| displays.done(ticket, result));
            }
            Msg::Tick(round) => self.act(desk, cx, |displays| displays.tick(round)),
        }
    }

    fn go_to(&mut self, place: &str, _: &Desk, _: &mut Cx<Msg>) -> Option<String> {
        if place == "night-light" || place.starts_with("night-light.") {
            // The one that is chosen has the focus of its group.
            let night = self.model.night().unwrap_or(displays::Night::Off);
            return Some(night.id().into());
        }
        ["resolution", "rate", "scale", "rotation"]
            .contains(&place)
            .then(|| format!("settings.displays.{place}"))
    }

    fn save(&self) -> Value {
        serde_json::to_value(self.model.save()).unwrap_or_default()
    }

    fn restore(&mut self, saved: &Value) {
        if let Ok(saved) = serde_json::from_value(saved.clone()) {
            self.model = Displays::new(saved);
        }
    }
}
