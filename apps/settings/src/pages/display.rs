//! Display Properties: the wallpaper, the screen saver, the night light and the screens, as the tabs of one window.
//!
//! Each tab belongs to a page that knows nothing of the others. The first and the last were pages with windows of their own, and
//! [`crate::places`] leads from their addresses to the tabs.

use super::appearance::{self, Appearance, Gallery};
use super::devices::displays_page::{self, DisplaysPage};
use super::devices::system::System;
use super::devices::view::displays::LAYOUT;
use super::saver::{self, Saver};
use crate::desk::Desk;
use crate::folders::Folders;
use crate::page::{Cx, Page};
use crate::view::appearance::CHOOSER;
use crate::view::{appearance::desktop_now, saver::view as saver_view};
use doma_toolkit::{Event, MenuItem, View, ViewCx, WindowSpec};
use serde_json::{Value, json};
use std::cell::Cell;
use std::sync::Arc;

pub const KEY: &str = "display";

const TABS: &[&str] = &["Background", "Screen saver", "Night light", "Settings"];
const BACKGROUND: usize = 0;
const SAVER: usize = 1;
const NIGHT_LIGHT: usize = 2;
const SETTINGS: usize = 3;

/// The tabs of the page about the screens.
const SCREENS: usize = 0;
const NIGHT: usize = 1;

pub enum Msg {
    Background(appearance::Msg),
    Saver(saver::Msg),
    Screens(displays_page::Msg),
}

pub struct Display {
    background: Appearance,
    saver: Saver,
    screens: DisplaysPage,
    /// The tab that was drawn last. What is clicked is on it.
    front: Cell<usize>,
}

/// Which of the pages something is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Background,
    Saver,
    Screens,
}

impl Display {
    pub fn new(folders: Folders, gallery: Arc<dyn Gallery>, system: Arc<dyn System>) -> Display {
        Display {
            background: Appearance::new(folders.clone(), gallery.clone()),
            saver: Saver::new(folders, gallery, system.clone()),
            screens: DisplaysPage::new(system),
            front: Cell::new(BACKGROUND),
        }
    }

    fn on_tab(tab: usize) -> Part {
        match tab {
            SAVER => Part::Saver,
            NIGHT_LIGHT | SETTINGS => Part::Screens,
            _ => Part::Background,
        }
    }

    /// By the window, and in this one by the control. A field also says that the keyboard has left it when its tab is gone.
    fn part_of(&self, window: &str, id: &str) -> Part {
        if window == CHOOSER {
            return Part::Background;
        }
        if window == LAYOUT {
            return Part::Screens;
        }
        if window != KEY || id.starts_with("settings.screen-saver.") {
            return Part::Saver;
        }
        Display::on_tab(self.front.get())
    }
}

/// What an older Doma has saved, as this one saves it: the wallpaper and the screens had windows of their own. Without this,
/// those would be gone after an update.
pub fn brought_along(saved: &Value) -> Value {
    let mut saved = saved.clone();
    let pages = &saved["pages"];
    if pages.get(KEY).is_some() {
        return saved;
    }
    let own = json!({ "appearance": pages["appearance"], "displays": pages["displays"] });
    let night = saved["window"]["tabs"]["displays"] == 1;
    let (mut shown, mut front) = (Vec::new(), None);
    for page in saved["shown"].as_array().into_iter().flatten() {
        let tab = match page.as_str() {
            Some("appearance") => BACKGROUND,
            Some("displays") if night => NIGHT_LIGHT,
            Some("displays") => SETTINGS,
            _ => {
                shown.push(page.clone());
                continue;
            }
        };
        // Of two windows, the tab of the one that was in front.
        front = Some(tab);
        shown.retain(|page| page != KEY);
        shown.push(KEY.into());
    }
    saved["pages"][KEY] = own;
    if let Some(tab) = front {
        saved["shown"] = shown.into();
        saved["window"]["tabs"][KEY] = tab.into();
    }
    saved
}

/// Does the same with all three pages.
macro_rules! each {
    ($self:ident, $cx:ident, |$page:ident, $inner:ident| $run:expr) => {{
        let $page = &mut $self.background;
        $cx.within(Msg::Background, |$inner| $run);
        let $page = &mut $self.saver;
        $cx.within(Msg::Saver, |$inner| $run);
        let $page = &mut $self.screens;
        $cx.within(Msg::Screens, |$inner| $run);
    }};
}

impl Page for Display {
    type Msg = Msg;

    fn key(&self) -> &'static str {
        KEY
    }

    fn show(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        each!(self, cx, |page, cx| page.show(desk, cx));
    }

    fn leave(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        each!(self, cx, |page, cx| page.leave(desk, cx));
    }

    fn hide(&mut self) {
        self.background.hide();
        self.saver.hide();
        self.screens.hide();
    }

    fn desk_changed(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        each!(self, cx, |page, cx| page.desk_changed(desk, cx));
    }

    fn message(&mut self, message: Msg, desk: &Desk, cx: &mut Cx<Msg>) {
        match message {
            Msg::Background(message) => {
                let page = &mut self.background;
                cx.within(Msg::Background, |cx| page.message(message, desk, cx));
            }
            Msg::Saver(message) => {
                let page = &mut self.saver;
                cx.within(Msg::Saver, |cx| page.message(message, desk, cx));
            }
            Msg::Screens(message) => {
                let page = &mut self.screens;
                cx.within(Msg::Screens, |cx| page.message(message, desk, cx));
            }
        }
    }

    fn go_to(&mut self, place: &str, desk: &Desk, cx: &mut Cx<Msg>) -> Option<String> {
        match Display::on_tab(self.tab_of(place, desk)) {
            Part::Background => {
                let page = &mut self.background;
                cx.within(Msg::Background, |cx| page.go_to(place, desk, cx))
            }
            Part::Saver => {
                let page = &mut self.saver;
                cx.within(Msg::Saver, |cx| page.go_to(place, desk, cx))
            }
            Part::Screens => {
                let page = &mut self.screens;
                cx.within(Msg::Screens, |cx| page.go_to(place, desk, cx))
            }
        }
    }

    fn save(&self) -> Value {
        json!({
            "appearance": self.background.save(),
            "screen-saver": self.saver.save(),
            "displays": self.screens.save(),
        })
    }

    fn restore(&mut self, saved: &Value) {
        self.background.restore(&saved["appearance"]);
        self.saver.restore(&saved["screen-saver"]);
        self.screens.restore(&saved["displays"]);
    }

    fn takes_back(&self, id: &str, desk: &Desk) -> bool {
        self.saver.takes_back(id, desk)
    }

    fn tabs(&self, _: &Desk) -> &'static [&'static str] {
        TABS
    }

    fn tab_of(&self, place: &str, _: &Desk) -> usize {
        match place.split('.').next().unwrap_or_default() {
            "screen-saver" | "wait" | "password" => SAVER,
            "night-light" => NIGHT_LIGHT,
            "settings" | "resolution" | "rate" | "scale" | "rotation" => SETTINGS,
            _ => BACKGROUND,
        }
    }

    fn view_of(&self, tab: usize, desk: &Desk, cx: &ViewCx) -> View {
        self.front.set(tab);
        match tab {
            SAVER => saver_view(
                &self.saver,
                |size| desktop_now(&self.background, desk, size),
                desk,
                cx,
            ),
            NIGHT_LIGHT => self.screens.view_of(NIGHT, desk, cx),
            SETTINGS => self.screens.view_of(SCREENS, desk, cx),
            _ => self.background.view(desk, cx),
        }
    }

    fn event(&mut self, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) {
        match self.part_of(&event.window, &event.id) {
            Part::Background => {
                let page = &mut self.background;
                cx.within(Msg::Background, |cx| page.event(event, desk, cx));
            }
            Part::Saver => {
                let page = &mut self.saver;
                cx.within(Msg::Saver, |cx| page.event(event, desk, cx));
            }
            Part::Screens => {
                let page = &mut self.screens;
                cx.within(Msg::Screens, |cx| page.event(event, desk, cx));
            }
        }
    }

    fn menu(&self, id: &str, desk: &Desk) -> Vec<MenuItem> {
        self.screens.menu(id, desk)
    }

    fn windows(&self, desk: &Desk) -> Vec<WindowSpec> {
        let mut windows = self.background.windows(desk);
        windows.extend(self.saver.windows(desk));
        windows.extend(self.screens.windows(desk));
        windows
    }

    fn waits_for_answer(&self) -> bool {
        self.screens.waits_for_answer()
    }

    fn window_view(&self, window: &str, desk: &Desk, cx: &ViewCx) -> View {
        match self.part_of(window, "") {
            Part::Background => self.background.window_view(window, desk, cx),
            Part::Saver => self.saver.window_view(window, desk, cx),
            Part::Screens => self.screens.window_view(window, desk, cx),
        }
    }

    fn row_of(&self, list: &str, name: &str, desk: &Desk) -> Option<usize> {
        self.background.row_of(list, name, desk)
    }
}

#[cfg(test)]
mod tests;
