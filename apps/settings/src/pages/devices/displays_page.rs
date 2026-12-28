//! Displays, connected to the compositor and the profile.

use std::sync::Arc;
use std::time::Duration;

use doma_profile::{Change, Computers};
use doma_toolkit::{Event, MenuItem, View, ViewCx, WindowSpec};
use serde_json::Value;

use super::displays::{self, Ask, Displays, Seen, together};
use super::screens::Screens;
use super::system::System;
use super::{Failure, Known, Ticket, view};
use crate::desk::{Desk, Reach};
use crate::page::{Cx, Page, Watch};
use crate::pages::scope::Scope;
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
    /// For night light. The displays themselves always belong to this computer.
    pub scope: Scope,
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
            scope: Scope::of_one("night-light"),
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
        self.rest();
    }

    /// Out of sight, nobody follows the screens, except while a layout is on trial.
    fn rest(&mut self) {
        if !self.visible && !self.model.is_waiting() {
            self.watch = None;
            self.screens = None;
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
            (Ask::Project(show, seconds), Some(screens)) => {
                screens.project(show, seconds);
                let computer = desk.here().map(str::to_owned);
                if let (None, Some(computer), Some((displays, _))) =
                    (seconds, computer, self.model.projection())
                {
                    cx.apply(vec![Change::SetProjection {
                        computer,
                        displays,
                        show,
                    }]);
                }
            }
            (Ask::Save { ticket, displays }, _) => {
                let saved = self.system.saved_displays();
                let projection = self.model.projection();
                let service = desk.service().clone();
                let here = desk.here().map(str::to_owned);
                cx.ask(async move {
                    // Whoever is quick has said yes before the names of the computers have arrived.
                    let computer = match here {
                        Some(here) => here,
                        None => match service.status().await.map(|status| status.computer) {
                            Ok(Some(here)) => here,
                            Ok(None) => return answer(ticket, Err(Fault::gone())),
                            Err(fault) => return answer(ticket, Err(fault)),
                        },
                    };
                    let saved = match saved.await {
                        Ok(saved) => saved,
                        Err(fault) => return answer(ticket, Err(fault)),
                    };
                    let displays = together(&saved, &displays);
                    let mut changes = Vec::new();
                    // Otherwise what was chosen before would turn a display on again.
                    changes.extend(projection.map(|(displays, show)| Change::SetProjection {
                        computer: computer.clone(),
                        displays,
                        show,
                    }));
                    changes.push(Change::SetDisplays { computer, displays });
                    answer(ticket, service.apply(changes).await.map(|_| ()))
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
            (Ask::Try { .. } | Ask::Keep(_) | Ask::GoBack(_) | Ask::Project(..), None) => {}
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
        let Some(setup) = desk.setup() else { return };
        self.model
            .profile(setup.night_light.clone(), self.scope.computers(desk));
    }

    /// Which computers night light is set for.
    pub fn choose_reach(&mut self, reach: Reach, desk: &Desk, cx: &mut Cx<Msg>) {
        if reach != self.scope.reach(desk) {
            match reach {
                Reach::Here => self.scope.only_here(),
                Reach::All => {
                    let light = desk.setup().map(|setup| &setup.night_light);
                    let light = serde_json::to_value(light).unwrap_or_default();
                    self.scope.for_all(desk, cx, |key| {
                        let value = light.get(key.strip_prefix("night-light.")?)?;
                        Some(Change::Set {
                            key: key.to_owned(),
                            value: value.clone(),
                            computers: Computers::All,
                        })
                    });
                }
            }
        }
        self.read(desk);
    }

    /// Night light is as on the other computers again.
    pub fn same_as_others(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        self.scope.same_as_others(desk, cx);
        self.read(desk);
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
        self.model.leave();
        self.rest();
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
        ["projection", "resolution", "rate", "scale", "rotation"]
            .contains(&place)
            .then(|| format!("settings.displays.{place}"))
    }

    fn tabs(&self, _: &Desk) -> &'static [&'static str] {
        &["Screens", "Night light"]
    }

    fn tab_of(&self, place: &str, _: &Desk) -> usize {
        usize::from(place.starts_with("night-light"))
    }

    fn view_of(&self, tab: usize, desk: &Desk, cx: &ViewCx) -> View {
        view::displays::view(self, tab, desk, cx)
    }

    fn event(&mut self, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) {
        view::displays::event(self, event, desk, cx);
    }

    fn menu(&self, id: &str, _: &Desk) -> Vec<MenuItem> {
        view::displays::menu_of(self, id)
    }

    fn windows(&self, _: &Desk) -> Vec<WindowSpec> {
        view::displays::windows(self)
    }

    /// Without an answer, nobody knows whether the layout stays.
    fn waits_for_answer(&self) -> bool {
        self.model.countdown().is_some()
    }

    fn window_view(&self, _: &str, _: &Desk, _: &ViewCx) -> View {
        view::displays::window_view(self)
    }

    fn save(&self) -> Value {
        let mut saved = serde_json::to_value(self.model.save()).unwrap_or_default();
        saved["night-light-only-here"] = self.scope.save().into();
        saved
    }

    fn restore(&mut self, saved: &Value) {
        self.scope.restore(saved["night-light-only-here"] == true);
        if let Ok(saved) = serde_json::from_value(saved.clone()) {
            self.model = Displays::new(saved);
        }
    }
}
