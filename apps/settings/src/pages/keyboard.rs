//! Keyboard Properties, after Windows 2000: how held keys repeat, the layouts and what changes over between them, and what is
//! plugged in to type on.
//!
//! All of it is in the profile and counts at once. Only the passphrase of the disk is typed before anybody has read a profile,
//! so the first layout has to become a part of the system for that.

use super::devices::system::System;
use crate::desk::{Desk, Reach};
use crate::page::{Cx, Page, Watch};
use crate::service::Fault;
use crate::view;
use doma_hardware::devices::Device;
use doma_layouts::{Chooser, Keys, Layout, List};
use doma_platform::keyboard_light::{KeyboardLight, Light};
use doma_profile::{CapsLock, Change, NextLayout, next_layout_is_taken};
use doma_toolkit::{Event, View, ViewCx, WindowSpec};
use serde::Serialize;
use serde_json::json;
use std::sync::Arc;

pub const SPEED_TAB: usize = 0;
pub const LAYOUTS_TAB: usize = 1;
pub const HARDWARE_TAB: usize = 2;

/// The window for one more layout.
pub const ADD: &str = "keyboard.add";
/// xkb has no room for more.
pub const MOST_LAYOUTS: usize = 4;

/// The places of the slider that says when a held key begins to repeat, in milliseconds, from long to short.
const DELAYS: [u32; 11] = [1000, 900, 800, 700, 600, 500, 400, 350, 300, 250, 200];
/// How often it does then in a second, from slow to fast.
const RATES: [u32; 11] = [2, 4, 7, 10, 14, 18, 24, 30, 36, 43, 50];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slider {
    After,
    Rate,
}

impl Slider {
    fn values(self) -> &'static [u32] {
        match self {
            Slider::After => &DELAYS,
            Slider::Rate => &RATES,
        }
    }

    fn key(self) -> &'static str {
        match self {
            Slider::After => "keyboard.repeat-after",
            Slider::Rate => "keyboard.repeats-per-second",
        }
    }
}

pub enum Msg {
    List(List),
    /// The light of the keys, if they have one.
    Light(Result<Arc<dyn KeyboardLight>, Fault>),
    Shines(Option<Light>),
    Lit(Result<(), Fault>),
    Devices(Vec<Device>),
}

pub struct Keyboard {
    system: Arc<dyn System>,
    names: Option<List>,
    light: Option<Arc<dyn KeyboardLight>>,
    shines: Option<Light>,
    pub devices: Vec<Device>,
    pub device: usize,
    /// The row in the list of layouts.
    pub row: usize,
    pub add: Option<Chooser>,
    /// What was typed to try the keys.
    pub tried: String,
    /// A slider that somebody holds, and where.
    moves: Option<(Slider, usize)>,
    watch: Option<Watch>,
}

impl Keyboard {
    pub fn new(system: Arc<dyn System>) -> Keyboard {
        Keyboard {
            system,
            names: None,
            light: None,
            shines: None,
            devices: Vec::new(),
            device: 0,
            row: 0,
            add: None,
            tried: String::new(),
            moves: None,
            watch: None,
        }
    }

    // Held keys.

    /// Where the slider is, and the value there.
    pub fn slider(&self, slider: Slider, desk: &Desk) -> Option<(usize, u32)> {
        let keys = desk.setup()?.keyboard;
        let value = match slider {
            Slider::After => keys.repeat_after,
            Slider::Rate => keys.repeats_per_second,
        };
        let held = self.moves.filter(|(held, _)| *held == slider);
        let places = slider.values().iter().enumerate();
        // Somebody may have written another value into the profile. It stays until the slider moves.
        let near = || places.min_by_key(|(_, one)| one.abs_diff(value));
        match held {
            Some((_, at)) => Some((at, slider.values()[at])),
            None => near().map(|(at, _)| (at, value)),
        }
    }

    pub fn slide(&mut self, slider: Slider, to: f64) {
        let last = slider.values().len() - 1;
        self.moves = Some((slider, to.round().clamp(0.0, last as f64) as usize));
    }

    pub fn let_go(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        let Some((slider, at)) = self.moves else {
            return;
        };
        let before = {
            self.moves = None;
            self.slider(slider, desk)
        };
        if before.is_some_and(|(before, _)| before != at) {
            self.set(slider.key(), slider.values()[at], desk, cx);
        }
    }

    // The light of the keys.

    /// The levels to choose from, with their names. None without a light.
    pub fn lights(&self) -> Vec<(&'static str, u32)> {
        let Some(light) = self.shines else {
            return Vec::new();
        };
        let third = |thirds: u32| (light.most * thirds).div_ceil(3);
        match light.most {
            1 => vec![("Off", 0), ("On", 1)],
            2 => vec![("Off", 0), ("Dim", 1), ("Bright", 2)],
            most => vec![
                ("Off", 0),
                ("Dim", third(1)),
                ("Medium", third(2)),
                ("Bright", most),
            ],
        }
    }

    /// Which of them is closest to how it is.
    pub fn light(&self) -> Option<usize> {
        let level = self.shines?.level;
        let lights = self.lights().into_iter().enumerate();
        let near = lights.min_by_key(|(_, (_, one))| one.abs_diff(level));
        near.map(|(at, _)| at)
    }

    pub fn set_light(&mut self, at: usize, cx: &mut Cx<Msg>) {
        let level = self.lights().get(at).map(|(_, level)| *level);
        if let (Some(level), Some(light)) = (level, self.light.clone()) {
            if let Some(shines) = &mut self.shines {
                shines.level = level;
            }
            cx.ask(async move {
                let done = light.set(level).await;
                Msg::Lit(done.map_err(|error| Fault::new(error.to_string())))
            });
        }
    }

    // The layouts.

    pub fn layouts(&self, desk: &Desk) -> Vec<Layout> {
        let setup = desk.setup();
        setup.map_or_else(Vec::new, |setup| Layout::read_all(&setup.system.keyboard))
    }

    /// `None` until the names are known.
    pub fn name(&self, layout: &Layout) -> Option<String> {
        self.names.as_ref().map(|names| names.name(layout))
    }

    /// The first layout, if it has no Latin letters.
    pub fn first_without_latin(&self, desk: &Desk) -> Option<String> {
        let first = self.layouts(desk).into_iter().next()?;
        let keys = Keys::of(&first)?;
        (!keys.has_latin()).then(|| self.name(&first)).flatten()
    }

    /// None of them has Latin letters. The compositor adds the American one then, because a password couldn't be typed otherwise.
    pub fn has_no_latin(&self, desk: &Desk) -> bool {
        let layouts = self.layouts(desk);
        let lacks = |layout: &Layout| Keys::of(layout).is_some_and(|keys| !keys.has_latin());
        !layouts.is_empty() && layouts.iter().all(lacks)
    }

    pub fn chosen(&self, desk: &Desk) -> Option<usize> {
        let count = self.layouts(desk).len();
        (count > 0).then(|| self.row.min(count - 1))
    }

    fn write(&self, layouts: &[Layout], desk: &Desk, cx: &mut Cx<Msg>) {
        self.set("system.keyboard", Layout::write_all(layouts), desk, cx);
    }

    pub fn remove(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        let mut layouts = self.layouts(desk);
        if let Some(at) = self.chosen(desk).filter(|_| layouts.len() > 1) {
            layouts.remove(at);
            self.row = at.min(layouts.len() - 1);
            self.write(&layouts, desk, cx);
        }
    }

    pub fn make_first(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        let mut layouts = self.layouts(desk);
        if let Some(at) = self.chosen(desk).filter(|at| *at > 0) {
            let layout = layouts.remove(at);
            layouts.insert(0, layout);
            self.row = 0;
            self.write(&layouts, desk, cx);
        }
    }

    pub fn can_add(&self, desk: &Desk) -> bool {
        self.names.is_some() && (1..MOST_LAYOUTS).contains(&self.layouts(desk).len())
    }

    pub fn ask_for_layout(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        let layouts = self.layouts(desk);
        if let (Some(names), Some(first), true) = (&self.names, layouts.first(), self.can_add(desk))
        {
            let chooser = Chooser::new("settings.keyboard.add", names.clone(), first);
            cx.focus_in(ADD, chooser.words_id());
            self.add = Some(chooser);
        }
    }

    /// The layout in the window, if it isn't there yet.
    pub fn new_layout(&self, desk: &Desk) -> Option<Layout> {
        let chosen = self.add.as_ref()?.chosen()?;
        (!self.layouts(desk).contains(chosen)).then(|| chosen.clone())
    }

    pub fn add_layout(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        if let Some(layout) = self.new_layout(desk) {
            let mut layouts = self.layouts(desk);
            layouts.push(layout);
            self.row = layouts.len() - 1;
            self.write(&layouts, desk, cx);
            self.add = None;
        }
    }

    // What changes over, and Caps Lock.

    /// The key does this, whatever the profile says about it otherwise.
    pub fn caps_lock_changes_over(&self, desk: &Desk) -> bool {
        let next = desk.setup().map(|setup| setup.keyboard.next_layout);
        next == Some(NextLayout::CapsLock) && self.layouts(desk).len() > 1
    }

    /// The keys that should change over, if a shortcut of the owner has them.
    pub fn taken(&self, desk: &Desk) -> Option<&'static str> {
        let setup = desk.setup()?;
        let next = setup.keyboard.next_layout;
        next_layout_is_taken(next, &setup.shortcuts).then(|| next.title())
    }

    pub fn set_next(&self, next: NextLayout, desk: &Desk, cx: &mut Cx<Msg>) {
        self.set("keyboard.next-layout", next, desk, cx);
    }

    pub fn set_caps_lock(&self, caps_lock: CapsLock, desk: &Desk, cx: &mut Cx<Msg>) {
        self.set("keyboard.caps-lock", caps_lock, desk, cx);
    }

    /// For all computers, unless this one has a value of its own.
    pub fn set(&self, key: &str, value: impl Serialize, desk: &Desk, cx: &mut Cx<Msg>) {
        let reach = match desk.is_own(key) {
            true => Reach::Here,
            false => Reach::All,
        };
        cx.apply(vec![Change::Set {
            key: key.into(),
            value: json!(value),
            computers: desk.reach(reach),
        }]);
    }
}

impl Page for Keyboard {
    type Msg = Msg;

    fn key(&self) -> &'static str {
        "keyboard"
    }

    fn show(&mut self, _desk: &Desk, cx: &mut Cx<Msg>) {
        if self.names.is_none() {
            cx.block(|| Msg::List(List::read()));
        }
        let light = self.system.keyboard_light();
        cx.ask(async { Msg::Light(light.await) });
        let devices = self.system.keyboards();
        cx.ask(async { Msg::Devices(devices.await.unwrap_or_default()) });
    }

    fn hide(&mut self) {
        (self.watch, self.light, self.shines) = (None, None, None);
        (self.add, self.moves) = (None, None);
        self.tried.clear();
    }

    fn message(&mut self, message: Msg, _desk: &Desk, cx: &mut Cx<Msg>) {
        match message {
            Msg::List(names) => self.names = Some(names),
            Msg::Light(Ok(light)) => {
                let mut state = light.state();
                self.shines = *state.borrow();
                self.watch = Some(cx.watch(|tell| async move {
                    while state.changed().await.is_ok() {
                        let now = *state.borrow_and_update();
                        tell.send(Msg::Shines(now));
                    }
                }));
                self.light = Some(light);
            }
            // Then there is nothing about it here.
            Msg::Light(Err(_)) | Msg::Lit(Ok(())) => {}
            Msg::Shines(shines) => self.shines = shines,
            Msg::Lit(Err(fault)) => {
                self.shines = self
                    .light
                    .as_ref()
                    .and_then(|light| *light.state().borrow());
                cx.report(fault);
            }
            Msg::Devices(devices) => self.devices = devices,
        }
    }

    fn go_to(&mut self, place: &str, _desk: &Desk, _cx: &mut Cx<Msg>) -> Option<String> {
        view::keyboard::control(place)
    }

    fn takes_back(&self, id: &str, _desk: &Desk) -> bool {
        id == view::keyboard::TRY && !self.tried.is_empty()
    }

    fn tabs(&self, _desk: &Desk) -> &'static [&'static str] {
        &["Speed", "Layouts", "Hardware"]
    }

    fn tab_of(&self, place: &str, _desk: &Desk) -> usize {
        match place {
            "layouts" | "add" | "next-layout" | "show-layout" | "caps-lock" => LAYOUTS_TAB,
            "hardware" => HARDWARE_TAB,
            _ => SPEED_TAB,
        }
    }

    fn view_of(&self, tab: usize, desk: &Desk, cx: &ViewCx) -> View {
        view::keyboard::view(self, tab, desk, cx)
    }

    fn event(&mut self, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) {
        view::keyboard::event(self, event, desk, cx);
    }

    fn windows(&self, _desk: &Desk) -> Vec<WindowSpec> {
        self.add
            .iter()
            .map(|_| view::keyboard::add_window())
            .collect()
    }

    fn window_view(&self, _window: &str, desk: &Desk, cx: &ViewCx) -> View {
        view::keyboard::add_view(self, desk, cx)
    }

    fn row_of(&self, _list: &str, name: &str, _desk: &Desk) -> Option<usize> {
        self.add.as_ref()?.row_named(name)
    }
}
