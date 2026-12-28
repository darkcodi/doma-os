//! The page Displays: screens that are dragged to where they stand, how each of them shows its picture, and night light.
//!
//! Every new layout is on trial first. The compositor shows it at once, counts down and goes back by itself, even if Control Panel
//! has crashed by then. The page only says so, and writes the layout to the profile after the owner has seen it and said yes.

use std::cell::Cell;

use doma_desktop::several::{Several, returns_in};
use doma_profile::{Change, Computers, Display, NightLight, Projection};
use serde::{Deserialize, Serialize};

use super::arrange::{self, Fit, Rect, Towards};
use super::request::{Tickets, plain};
use super::{Failure, Known, Ticket};

pub const PLANE: &str = "settings.displays.plane";
pub const RESOLUTION: &str = "settings.displays.resolution";
pub const RATE: &str = "settings.displays.rate";
pub const SCALE: &str = "settings.displays.scale";
pub const ROTATION: &str = "settings.displays.rotation";
/// What shows on several screens.
pub const PROJECTION: &str = "settings.displays.projection";
pub const TURN_ON: &str = "settings.displays.turn-on";
pub const MAIN: &str = "settings.displays.main";
pub const TURN_OFF: &str = "settings.displays.turn-off";
/// The question whether a new layout stays.
pub const TRIAL: &str = "settings.displays.trial";
pub const CONFIRM: &str = "settings.displays.confirm";
pub const REVERT: &str = "settings.displays.revert";
pub const SAVE: &str = "settings.displays.save";
pub const AGAIN: &str = "settings.displays.try-again";
pub const TROUBLE: &str = "settings.displays.trouble";
pub const NIGHT_LIGHT: &str = "settings.night-light";
/// When night light is on.
pub const HOURS: &str = "settings.night-light.hours";

/// The hours to choose from. A profile can have others, and then those are in the menu too.
const HOURS_OFFERED: [(&str, &str); 4] = [
    ("18:00", "08:00"),
    ("20:00", "07:00"),
    ("21:00", "06:00"),
    ("22:00", "06:00"),
];

/// How long a new layout stays without a yes.
pub const SECONDS: u32 = doma_desktop::several::SECONDS;

/// What the compositor says about the screens.
#[derive(Debug, Clone, PartialEq)]
pub struct Seen {
    pub screens: Vec<Screen>,
    /// The layout is on trial, and this many seconds are left. Not if it is what shows on several screens: the taskbar asks about
    /// that.
    pub trial: Option<u32>,
    /// The same screens with what shows on them, in words.
    pub several: Several,
}

/// A screen that is plugged in.
#[derive(Debug, Clone, PartialEq)]
pub struct Screen {
    pub display: Display,
    /// What is printed on it, such as `Studio 27`.
    pub title: String,
    /// Everything it can do. Empty if nobody knows.
    pub modes: Vec<Mode>,
    /// It shows the same as another one, and is no part of the desktop of its own.
    pub copy: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Mode {
    pub width: u32,
    pub height: u32,
    /// Millihertz.
    pub refresh: u32,
}

/// Something for others to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    /// Show this layout now, and go back in [`SECONDS`].
    Try {
        ticket: Ticket,
        displays: Vec<Display>,
    },
    /// The layout on trial stays.
    Keep(Ticket),
    /// Go back right away.
    GoBack(Ticket),
    /// Write a layout that has been confirmed into the hardware settings of this computer. See [`together`].
    Save {
        ticket: Ticket,
        displays: Vec<Display>,
    },
    /// Show this on the screens that are plugged in. With seconds, it is on trial, and the taskbar asks and writes it down.
    /// Otherwise this page does.
    Project(Projection, Option<u32>),
    /// Call [`Displays::tick`] with this number after a second.
    Tick(u64),
    /// Change the profile.
    Change(Vec<Change>),
}

/// How warm the light is in the evening.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Night {
    Off,
    Warm,
    Warmer,
}

impl Night {
    pub const ALL: [Night; 3] = [Night::Off, Night::Warm, Night::Warmer];

    /// Kelvin. A profile can hold any number in between, and then the nearer of the two is shown.
    const WARM: u32 = 3400;
    const WARMER: u32 = 2700;

    pub fn of(light: &NightLight) -> Night {
        if !light.on {
            Night::Off
        } else if light.warmth * 2 >= Self::WARM + Self::WARMER {
            Night::Warm
        } else {
            Night::Warmer
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Night::Off => "settings.night-light.off",
            Night::Warm => "settings.night-light.warm",
            Night::Warmer => "settings.night-light.warmer",
        }
    }

    pub fn text(self) -> &'static str {
        match self {
            Night::Off => "Off",
            Night::Warm => "Warm",
            Night::Warmer => "Warmer",
        }
    }
}

/// One screen in the picture of the desk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    /// `settings.displays.screen.1`
    pub id: String,
    /// `1`, or `1 | 2` if both show the same.
    pub number: String,
    pub title: String,
    /// It shows the same as the one in front of it, and only its edge can be seen.
    pub behind: bool,
    /// In pixels of the page, from the corner of the plane.
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
    pub on: bool,
    pub selected: bool,
    pub dragged: bool,
}

/// A menu of values for one setting of a screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub id: &'static str,
    /// For whoever can't see the page.
    pub name: &'static str,
    pub options: Vec<String>,
    pub at: usize,
}

/// The box for the selected screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Details {
    pub main: bool,
    /// `1: Studio 27`
    pub title: String,
    pub on: bool,
    pub resolution: Choice,
    pub rate: Choice,
    pub scale: Choice,
    pub rotation: Choice,
    /// Whether **Turn off** is possible: another screen is on.
    pub can_turn_off: bool,
}

/// The window **New display layout**.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Countdown {
    pub text: String,
    /// Seconds, and how many there were at first.
    pub left: u32,
    pub of: u32,
    /// A button was pressed already.
    pub busy: bool,
}

/// Something that went wrong, and whether the layout can be saved once more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trouble {
    pub text: String,
    pub save: bool,
}

/// What stays when Control Panel closes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Saved {
    pub selected: Option<String>,
}

#[derive(Debug)]
struct Drag {
    screen: usize,
    /// The scale of the picture doesn't change under the pointer.
    fit: Fit,
    /// Where the screen was on the page, and how far the pointer has gone since.
    from: (f64, f64),
    by: (f64, f64),
    moved: bool,
}

#[derive(Debug)]
struct Trial {
    left: u32,
    of: u32,
    /// Numbers for ticks, so that one from an earlier countdown isn't counted.
    round: u64,
    /// The button that was pressed: **Keep this layout** is `true`.
    answer: Option<(Ticket, bool)>,
}

#[derive(Debug)]
pub struct Displays {
    known: Known<Seen>,
    picked: Option<String>,
    /// How large the picture of the desk is on the page. Only the view knows, and only while it is made.
    plane: Cell<(f64, f64)>,
    drag: Option<Drag>,
    /// The layout that was asked for and that the compositor hasn't shown yet.
    wanted: Option<(Ticket, Vec<Display>)>,
    trial: Option<Trial>,
    rounds: u64,
    /// Confirmed, but not in the profile yet. Without a ticket, the last attempt failed.
    unsaved: Option<(Option<Ticket>, Vec<Display>)>,
    trouble: Option<String>,
    night: Option<(NightLight, Computers)>,
    tickets: Tickets,
}

impl Displays {
    pub fn new(saved: Saved) -> Self {
        Displays {
            known: Known::NotYet,
            picked: saved.selected,
            plane: Cell::new((466.0, 146.0)),
            drag: None,
            wanted: None,
            trial: None,
            rounds: 0,
            unsaved: None,
            trouble: None,
            night: None,
            tickets: Tickets::default(),
        }
    }

    pub fn save(&self) -> Saved {
        Saved {
            selected: self.picked.clone(),
        }
    }

    // What the person does.

    /// Another page takes its place. The question whether a layout stays has a window of its own, so it goes on.
    pub fn leave(&mut self) {
        self.drag = None;
        if self.unsaved.is_none() {
            self.trouble = None;
        }
    }

    /// Whether an answer about a layout is still to come: from the owner, the compositor or the profile service.
    pub fn is_waiting(&self) -> bool {
        self.trial.is_some() || self.wanted.is_some() || matches!(self.unsaved, Some((Some(_), _)))
    }

    /// **Try again** after the compositor was gone.
    pub fn again(&mut self) {
        self.known = Known::NotYet;
    }

    /// The view says how large the picture of the desk is.
    pub fn set_plane(&self, width: f64, height: f64) {
        self.plane.set((width, height));
    }

    pub fn select(&mut self, screen: usize) {
        if let Some(display) = self.now().get(screen) {
            self.picked = Some(display.name.clone());
        }
    }

    /// A press on a screen. It is selected at once, and can be dragged from now on.
    pub fn grab(&mut self, screen: usize) {
        self.select(screen);
        let now = self.now();
        // Those that show the same have no places of their own.
        if !now.get(screen).is_some_and(|display| display.on) || self.is_twice() {
            return;
        }
        let rects = self.pictured(&now);
        let fit = Fit::new(&rects, self.plane.get().0, self.plane.get().1);
        let (left, top, ..) = fit.on_page(&rects[screen]);
        self.drag = Some(Drag {
            screen,
            fit,
            from: (left.into(), top.into()),
            by: (0.0, 0.0),
            moved: false,
        });
    }

    /// The pointer is this far away from where it was pressed, in pixels of the page.
    pub fn drag_to(&mut self, dx: f64, dy: f64) {
        if let Some(drag) = &mut self.drag {
            drag.by = (dx, dy);
            drag.moved |= !is_still(dx, dy);
        }
    }

    /// `Esc` while dragging.
    pub fn let_go(&mut self) {
        self.drag = None;
    }

    /// The button is released: the screen snaps to the others, and the compositor shows the new layout.
    pub fn drop_here(&mut self) -> Vec<Ask> {
        let Some(drag) = self.drag.take().filter(|drag| drag.moved) else {
            return Vec::new();
        };
        if is_still(drag.by.0, drag.by.1) {
            // Taken back to where it was.
            return Vec::new();
        }
        let mut now = self.now();
        let (rects, which) = standing(&now);
        let Some(moved) = which.iter().position(|&i| i == drag.screen) else {
            return Vec::new();
        };
        // The picture stops at the edge of the plane, but the pointer can go further, and it says where the screen goes.
        let (left, top) = (drag.from.0 + drag.by.0, drag.from.1 + drag.by.1);
        let x = drag.fit.on_desktop(left - drag.fit.x);
        let y = drag.fit.on_desktop(top - drag.fit.y);
        put(&mut now, &which, &arrange::drop_at(&rects, moved, x, y));
        self.propose(now)
    }

    /// An arrow key on the selected screen: it goes to the next side of the others.
    pub fn nudge(&mut self, towards: Towards) -> Vec<Ask> {
        let mut now = self.now();
        let (rects, which) = standing(&now);
        let selected = self.selected();
        let moved = which.iter().position(|&i| Some(i) == selected);
        let Some(places) = moved.and_then(|moved| arrange::step(&rects, moved, towards)) else {
            return Vec::new();
        };
        put(&mut now, &which, &places);
        self.propose(now)
    }

    /// Picks a value from one of the menus: of the selected screen, or of night light.
    pub fn choose(&mut self, id: &str, at: usize) -> Vec<Ask> {
        if id == HOURS {
            return self.set_hours(at);
        }
        if id == PROJECTION {
            return self.project(at);
        }
        let Some(selected) = self.selected() else {
            return Vec::new();
        };
        let mut now = self.now();
        let modes = self.modes(selected);
        let display = &mut now[selected];
        match id {
            RESOLUTION => {
                let Some(&(width, height)) = resolutions(display, &modes).get(at) else {
                    return Vec::new();
                };
                (display.width, display.height) = (width, height);
                let refresh = display.refresh;
                let nearest = modes
                    .iter()
                    .filter(|mode| (mode.width, mode.height) == (width, height))
                    .min_by_key(|mode| mode.refresh.abs_diff(refresh));
                display.refresh = nearest.map_or(refresh, |mode| mode.refresh);
            }
            RATE => {
                let Some(&refresh) = rates(display, &modes).get(at) else {
                    return Vec::new();
                };
                display.refresh = refresh;
            }
            SCALE => {
                let Some(&scale) = scales(display).get(at) else {
                    return Vec::new();
                };
                display.scale = scale;
            }
            ROTATION => {
                let Some(&(rotation, _)) = ROTATIONS.get(at) else {
                    return Vec::new();
                };
                display.rotation = rotation;
            }
            _ => return Vec::new(),
        }
        self.arrange_and_propose(now, selected)
    }

    /// Something else should show on several screens. It counts at once, as with `Super+P`.
    fn project(&mut self, at: usize) -> Vec<Ask> {
        let several = self.known.seen().map(|seen| &seen.several);
        let Some((several, show)) = several.zip(Projection::ALL.get(at)) else {
            return Vec::new();
        };
        if several.is_alone() || several.show() == *show {
            return Vec::new();
        }
        self.trouble = None;
        vec![Ask::Project(
            *show,
            several.goes_dark(*show).then_some(SECONDS),
        )]
    }

    /// Changing where the password appears doesn't change any modes or require a layout trial.
    pub fn make_main(&mut self) -> Vec<Ask> {
        let Some(selected) = self.selected() else {
            return Vec::new();
        };
        let mut now = self.now();
        if !now[selected].on || now[selected].main || self.is_waiting() {
            return Vec::new();
        }
        for (index, screen) in now.iter_mut().enumerate() {
            screen.main = index == selected;
        }
        self.write(now)
    }

    /// Turns the selected screen on or off. One always stays on.
    pub fn turn(&mut self, on: bool) -> Vec<Ask> {
        let Some(selected) = self.selected() else {
            return Vec::new();
        };
        let mut now = self.now();
        let last = !now.iter().enumerate().any(|(i, d)| i != selected && d.on);
        if now[selected].on == on || last && !on {
            return Vec::new();
        }
        if on {
            // To the right of the others, where a new screen would be expected.
            let (rects, _) = standing(&now);
            now[selected].x = rects
                .iter()
                .map(|rect| rect.x + rect.width)
                .max()
                .unwrap_or(0);
            now[selected].y = 0;
        }
        now[selected].on = on;
        let kept = now
            .iter()
            .position(|display| display.on)
            .unwrap_or(selected);
        self.arrange_and_propose(now, kept)
    }

    /// **Keep this layout**.
    pub fn keep(&mut self) -> Vec<Ask> {
        self.answer(true)
    }

    /// **Go back**, `Esc`, or closing the window with the question.
    pub fn go_back(&mut self) -> Vec<Ask> {
        self.answer(false)
    }

    /// Once more, after a confirmed layout couldn't be written.
    pub fn save_again(&mut self) -> Vec<Ask> {
        match self.unsaved.take() {
            Some((None, displays)) => self.write(displays),
            other => {
                self.unsaved = other;
                Vec::new()
            }
        }
    }

    pub fn set_night(&mut self, night: Night) -> Vec<Ask> {
        let Some((light, computers)) = &self.night else {
            return Vec::new();
        };
        if Night::of(light) == night {
            return Vec::new();
        }
        let set = |key: &str, value: serde_json::Value| Change::Set {
            key: key.into(),
            value,
            computers: computers.clone(),
        };
        let mut changes = Vec::new();
        if light.on != (night != Night::Off) {
            changes.push(set("night-light.on", (!light.on).into()));
        }
        // A warmth that was set by hand stays, as long as it is the same choice.
        let lit = NightLight {
            on: true,
            ..light.clone()
        };
        match night {
            Night::Off => {}
            _ if Night::of(&lit) == night => {}
            Night::Warm => changes.push(set("night-light.warmth", Night::WARM.into())),
            Night::Warmer => changes.push(set("night-light.warmth", Night::WARMER.into())),
        }
        vec![Ask::Change(changes)]
    }

    fn set_hours(&mut self, at: usize) -> Vec<Ask> {
        let Some((light, computers)) = &self.night else {
            return Vec::new();
        };
        let Some((from, to)) = hours(light).into_iter().nth(at) else {
            return Vec::new();
        };
        let set = |key: &str, value: &str| Change::Set {
            key: key.into(),
            value: value.into(),
            computers: computers.clone(),
        };
        let mut changes = Vec::new();
        if light.from != from {
            changes.push(set("night-light.from", &from));
        }
        if light.to != to {
            changes.push(set("night-light.to", &to));
        }
        match changes.is_empty() {
            true => Vec::new(),
            false => vec![Ask::Change(changes)],
        }
    }

    // What the system says.

    /// The profile changed, or was read for the first time. The computers are those that a change of night light is for.
    pub fn profile(&mut self, light: NightLight, computers: Computers) {
        self.night = Some((light, computers));
    }

    pub fn seen(&mut self, seen: Seen) -> Vec<Ask> {
        let names = |seen: &Seen| -> Vec<String> {
            seen.screens
                .iter()
                .map(|s| s.display.name.clone())
                .collect()
        };
        if self.known.seen().map(names) != Some(names(&seen)) {
            // One was plugged in or out. What was being done to the others isn't meant for this desk.
            self.drag = None;
            self.wanted = None;
        }
        let trial = seen.trial;
        self.known = Known::Seen(seen);
        match trial {
            Some(left) => {
                let again = self.wanted.take().is_some();
                let answer = self.trial.take().and_then(|trial| trial.answer);
                self.begin(left, answer.filter(|_| !again))
            }
            None => {
                // Over, by itself or because the owner said no. After a yes, the answer is still on its way.
                self.trial
                    .take_if(|trial| !matches!(trial.answer, Some((_, true))));
                Vec::new()
            }
        }
    }

    /// The compositor is gone. It takes the layout on trial with it.
    pub fn gone(&mut self, why: String) {
        self.known = Known::Gone(why);
        self.drag = None;
        self.wanted = None;
        self.trial = None;
    }

    /// One second of a countdown has passed.
    pub fn tick(&mut self, round: u64) -> Vec<Ask> {
        match &mut self.trial {
            Some(trial) if trial.round == round && trial.left > 0 => {
                trial.left -= 1;
                match trial.left {
                    0 => Vec::new(),
                    _ => vec![Ask::Tick(round)],
                }
            }
            _ => Vec::new(),
        }
    }

    pub fn done(&mut self, ticket: Ticket, result: Result<(), Failure>) -> Vec<Ask> {
        if self
            .wanted
            .as_ref()
            .is_some_and(|(waiting, _)| *waiting == ticket)
        {
            return match result {
                Ok(()) if self.trial.is_none() => self.begin(SECONDS, None),
                Ok(()) => Vec::new(),
                Err(failure) => {
                    self.wanted = None;
                    self.trouble = Some(failure.to_string());
                    Vec::new()
                }
            };
        }
        let answered = self.trial.as_ref().and_then(|trial| trial.answer);
        if let Some((waiting, yes)) = answered
            && waiting == ticket
        {
            let displays = self.now();
            self.trial = None;
            self.wanted = None;
            return match (yes, result) {
                (true, Ok(())) => self.write(displays),
                (true, Err(failure)) => {
                    self.trouble = Some(failure.to_string());
                    Vec::new()
                }
                // Whatever went wrong, the previous layout returns when the time is up.
                (false, _) => Vec::new(),
            };
        }
        if let Some((waiting, _)) = &mut self.unsaved
            && *waiting == Some(ticket)
        {
            match result {
                Ok(()) => self.unsaved = None,
                Err(failure) => {
                    *waiting = None;
                    self.trouble = Some(format!(
                        "The new layout is in place, but it isn't saved. {failure}"
                    ));
                }
            }
        }
        Vec::new()
    }

    // What the page shows.

    /// Words in place of the picture, and whether **Try again** makes sense.
    pub fn words(&self) -> Option<(String, bool)> {
        match &self.known {
            Known::NotYet => Some(("Looking for your screens…".into(), false)),
            Known::Gone(why) => Some((why.clone(), true)),
            Known::Seen(seen) if seen.screens.is_empty() => {
                Some(("No screen is connected.".into(), false))
            }
            Known::Seen(_) => None,
        }
    }

    pub fn pictures(&self) -> Vec<Picture> {
        let now = self.now();
        let rects = self.pictured(&now);
        let drag = self.drag.as_ref().filter(|drag| drag.moved);
        let fit = match drag {
            Some(drag) => drag.fit,
            None => Fit::new(&rects, self.plane.get().0, self.plane.get().1),
        };
        let selected = self.selected();
        let mut pictures = Vec::with_capacity(now.len());
        let same = self.same();
        for (i, display) in now.iter().enumerate() {
            let (mut left, mut top, width, height) = fit.on_page(&rects[i]);
            let dragged = drag.filter(|drag| drag.screen == i);
            if let Some(drag) = dragged {
                let place = self.dragged(drag, &rects);
                (left, top) = (place.0.round() as i32, place.1.round() as i32);
            }
            let behind = same.contains(&i) && !display.on;
            let (mut width, mut height) = (width, height);
            if same.len() == now.len() {
                // All in one, so there is nothing to compare its size with, and more room for the words.
                let (wide, high) = self.plane.get();
                let larger = (high * 0.72 / f64::from(height)).min(wide * 0.72 / f64::from(width));
                width = (f64::from(width) * larger).round() as i32;
                height = (f64::from(height) * larger).round() as i32;
                left = ((wide - f64::from(width)) / 2.0).round() as i32;
                top = ((high - f64::from(height)) / 2.0).round() as i32;
            }
            if behind {
                const BESIDE: i32 = 12;
                const ABOVE: i32 = 10;
                (left, top) = (left + BESIDE, top - ABOVE);
            }
            let (number, title) = match same.contains(&i) {
                true => (numbers(&same).join(" | "), "The same picture".into()),
                false if display.main => ((i + 1).to_string(), format!("{} (Main)", self.title(i))),
                false => ((i + 1).to_string(), self.title(i)),
            };
            pictures.push(Picture {
                id: format!("settings.displays.screen.{}", i + 1),
                number,
                title,
                behind,
                left,
                top,
                width,
                height,
                on: display.on,
                selected: selected == Some(i),
                dragged: dragged.is_some(),
            });
        }
        pictures
    }

    pub fn details(&self) -> Option<Details> {
        let selected = self.selected()?;
        let now = self.now();
        let display = &now[selected];
        let modes = self.modes(selected);
        let resolutions = resolutions(display, &modes);
        let rates = rates(display, &modes);
        let scales = scales(display);
        let at = |found: Option<usize>| found.unwrap_or(0);
        Some(Details {
            main: display.main,
            title: match &*numbers(&self.same()) {
                [others @ .., last] if !others.is_empty() => {
                    format!("{} and {last}: the same picture", others.join(", "))
                }
                _ => format!("{}: {}", selected + 1, self.title(selected)),
            },
            on: display.on,
            resolution: Choice {
                id: RESOLUTION,
                name: "Resolution",
                at: at(resolutions
                    .iter()
                    .position(|&size| size == (display.width, display.height))),
                options: resolutions
                    .iter()
                    .map(|(width, height)| format!("{width} × {height}"))
                    .collect(),
            },
            rate: Choice {
                id: RATE,
                name: "Refresh rate",
                at: at(rates.iter().position(|&rate| rate == display.refresh)),
                options: rates.iter().map(|&rate| hertz(rate)).collect(),
            },
            scale: Choice {
                id: SCALE,
                name: "Scale",
                at: at(scales.iter().position(|&scale| scale == display.scale)),
                options: scales
                    .iter()
                    .map(|scale| format!("{}%", (scale * 100.0).round()))
                    .collect(),
            },
            rotation: Choice {
                id: ROTATION,
                name: "Rotation",
                at: at(ROTATIONS
                    .iter()
                    .position(|(degrees, _)| *degrees == display.rotation)),
                options: ROTATIONS
                    .iter()
                    .map(|(_, text)| (*text).to_owned())
                    .collect(),
            },
            can_turn_off: display.on && now.iter().filter(|other| other.on).count() > 1,
        })
    }

    /// The question whether the new layout stays. A window of its own.
    pub fn countdown(&self) -> Option<Countdown> {
        let trial = self.trial.as_ref()?;
        Some(Countdown {
            text: returns_in(trial.left),
            left: trial.left,
            of: trial.of,
            busy: trial.answer.is_some(),
        })
    }

    /// What several screens can show, and what they show now. `None` with a single one.
    pub fn several(&self) -> Option<Choice> {
        let several = &self.known.seen()?.several;
        let count = several.names().len();
        (!several.is_alone()).then(|| Choice {
            id: PROJECTION,
            name: if count > 2 {
                "With several screens"
            } else {
                "With two screens"
            },
            options: Projection::ALL
                .iter()
                .map(|show| several.entry(*show))
                .collect(),
            at: Projection::ALL
                .iter()
                .position(|show| *show == several.show())
                .unwrap_or(0),
        })
    }

    /// Whether they show the same, and have no places of their own.
    pub fn is_twice(&self) -> bool {
        !self.same().is_empty()
    }

    pub fn trouble(&self) -> Option<Trouble> {
        self.trouble.as_ref().map(|text| Trouble {
            text: text.clone(),
            save: matches!(self.unsaved, Some((None, _))),
        })
    }

    /// `None` until the profile has been read.
    pub fn night(&self) -> Option<Night> {
        self.night.as_ref().map(|(light, _)| Night::of(light))
    }

    /// When night light is on: `From 20:00 to 07:00`, and the other hours to choose.
    pub fn night_hours(&self) -> Option<Choice> {
        let (light, _) = self.night.as_ref()?;
        let hours = hours(light);
        let now = |(from, to): &(String, String)| *from == light.from && *to == light.to;
        Some(Choice {
            id: HOURS,
            name: "When",
            at: hours.iter().position(now).unwrap_or(0),
            options: hours
                .iter()
                .map(|(from, to)| format!("From {from} to {to}"))
                .collect(),
        })
    }

    // The rest is for the functions above.

    /// The layout as the page shows it: what was asked for, or what is there.
    fn now(&self) -> Vec<Display> {
        match (&self.wanted, self.known.seen()) {
            (Some((_, wanted)), _) => wanted.clone(),
            (None, Some(seen)) => seen.screens.iter().map(|s| s.display.clone()).collect(),
            (None, None) => Vec::new(),
        }
    }

    fn selected(&self) -> Option<usize> {
        let now = self.now();
        let picked = self.picked.as_ref();
        let picked = now
            .iter()
            .position(|display| Some(&display.name) == picked)
            .or((!now.is_empty()).then_some(0))?;
        // Whatever is set for one of those that show the same is set for the first, and the others follow.
        let same = self.same();
        Some(match same.first() {
            Some(first) if same.contains(&picked) => *first,
            _ => picked,
        })
    }

    /// The screens that show the same, the one that the others follow first. None if each has its own part of the desktop.
    fn same(&self) -> Vec<usize> {
        let screens = self.known.seen().map_or(&[][..], |seen| &seen.screens);
        let copies = (0..screens.len()).filter(|i| screens[*i].copy);
        let first = screens.iter().position(|screen| screen.display.on);
        let copies: Vec<usize> = copies.collect();
        match first {
            Some(first) if !copies.is_empty() => [first].into_iter().chain(copies).collect(),
            _ => Vec::new(),
        }
    }

    /// Every screen, for the picture. One that is off has no place on the desktop, so it stands a little apart. One that shows the
    /// same as another is in the same place.
    fn pictured(&self, displays: &[Display]) -> Vec<Rect> {
        let same = self.same();
        let (on, _) = standing(displays);
        let mut x = on.iter().map(|r| r.x + r.width).max().unwrap_or(0);
        let y = on.iter().map(|r| r.y).min().unwrap_or(0);
        let place = |(i, display): (usize, &Display)| {
            if display.on {
                return rect(display);
            }
            if let Some(first) = same.first().filter(|_| same.contains(&i)) {
                return rect(&displays[*first]);
            }
            const APART: i32 = 240;
            let place = Rect {
                x: x + APART,
                y,
                ..rect(display)
            };
            x = place.x + place.width;
            place
        };
        displays.iter().enumerate().map(place).collect()
    }

    fn title(&self, screen: usize) -> String {
        let seen = self.known.seen();
        seen.and_then(|seen| seen.screens.get(screen))
            .map(|screen| match screen.title.trim() {
                "" => plain(&screen.display.name),
                title => plain(title),
            })
            .unwrap_or_default()
    }

    fn modes(&self, screen: usize) -> Vec<Mode> {
        let seen = self.known.seen();
        seen.and_then(|seen| seen.screens.get(screen))
            .map(|screen| screen.modes.clone())
            .unwrap_or_default()
    }

    /// Where a dragged screen is on the page. It doesn't leave the picture of the desk.
    fn dragged(&self, drag: &Drag, rects: &[Rect]) -> (f64, f64) {
        let (_, _, width, height) = drag.fit.on_page(&rects[drag.screen]);
        let inside = |at: f64, length: i32, room: f64| {
            const EDGE: f64 = 4.0;
            at.min(room - f64::from(length) - EDGE).max(EDGE)
        };
        (
            inside(drag.from.0 + drag.by.0, width, self.plane.get().0),
            inside(drag.from.1 + drag.by.1, height, self.plane.get().1),
        )
    }

    /// One screen has got another size, so the others may have to move.
    fn arrange_and_propose(&mut self, mut displays: Vec<Display>, kept: usize) -> Vec<Ask> {
        let (rects, which) = standing(&displays);
        if let Some(kept) = which.iter().position(|&i| i == kept) {
            put(&mut displays, &which, &arrange::tidy(&rects, kept));
        }
        self.propose(displays)
    }

    fn propose(&mut self, displays: Vec<Display>) -> Vec<Ask> {
        if displays == self.now() {
            return Vec::new();
        }
        self.trouble = None;
        let ticket = self.tickets.next();
        self.wanted = Some((ticket, displays.clone()));
        vec![Ask::Try { ticket, displays }]
    }

    fn begin(&mut self, left: u32, answer: Option<(Ticket, bool)>) -> Vec<Ask> {
        self.rounds += 1;
        self.trial = Some(Trial {
            left,
            of: left.max(SECONDS),
            round: self.rounds,
            answer,
        });
        match left {
            0 => Vec::new(),
            _ => vec![Ask::Tick(self.rounds)],
        }
    }

    fn answer(&mut self, yes: bool) -> Vec<Ask> {
        let ticket = self.tickets.next();
        match &mut self.trial {
            Some(trial) if trial.answer.is_none() => {
                trial.answer = Some((ticket, yes));
                vec![if yes {
                    Ask::Keep(ticket)
                } else {
                    Ask::GoBack(ticket)
                }]
            }
            _ => Vec::new(),
        }
    }

    /// What shows on the screens that are plugged in, if there are several. A new layout can have changed it.
    pub fn projection(&self) -> Option<(Vec<String>, Projection)> {
        let several = &self.known.seen()?.several;
        (!several.is_alone()).then(|| (several.names(), several.show()))
    }

    pub(super) fn write(&mut self, mut displays: Vec<Display>) -> Vec<Ask> {
        // A display that shows the same as another one isn't off, and nobody has said anything new about it.
        displays.retain(|display| {
            let copy = |screen: &Screen| screen.copy && screen.display.name == display.name;
            display.on || !matches!(self.known.seen(), Some(seen) if seen.screens.iter().any(copy))
        });
        let ticket = self.tickets.next();
        self.trouble = None;
        self.unsaved = Some((Some(ticket), displays.clone()));
        vec![Ask::Save { ticket, displays }]
    }
}

/// What to write into the hardware settings: the new layout, and whatever is known about screens that aren't plugged in now,
/// such as the one at work.
pub fn together(saved: &[Display], shown: &[Display]) -> Vec<Display> {
    let away = |display: &&Display| !shown.iter().any(|other| other.name == display.name);
    let others = saved.iter().filter(away);
    let main = shown
        .iter()
        .find(|d| d.main)
        .or_else(|| saved.iter().find(|d| d.main));
    shown
        .iter()
        .chain(others)
        .cloned()
        .map(|mut d| {
            d.main = main.is_some_and(|m| m.name == d.name);
            d
        })
        .collect()
}

const ROTATIONS: [(u16, &str); 4] = [
    (0, "Upright"),
    (90, "Turned right"),
    (180, "Upside down"),
    (270, "Turned left"),
];

/// The hours that are offered, and those that count now.
fn hours(light: &NightLight) -> Vec<(String, String)> {
    let mut hours: Vec<(String, String)> = HOURS_OFFERED
        .iter()
        .map(|(from, to)| ((*from).to_owned(), (*to).to_owned()))
        .collect();
    let now = (light.from.clone(), light.to.clone());
    if !hours.contains(&now) {
        hours.push(now);
        hours.sort();
    }
    hours
}

/// A click isn't quite still either.
fn is_still(dx: f64, dy: f64) -> bool {
    dx.abs() + dy.abs() <= 3.0
}

/// How much of the desktop a screen shows.
fn rect(display: &Display) -> Rect {
    let scale = if display.scale > 0.0 {
        display.scale
    } else {
        1.0
    };
    let logical = |pixels: u32| (f64::from(pixels) / scale).round() as i32;
    let (width, height) = (logical(display.width), logical(display.height));
    match display.rotation % 180 {
        0 => Rect::new(display.x, display.y, width, height),
        _ => Rect::new(display.x, display.y, height, width),
    }
}

/// The screens that are on, and which ones of the list they are.
fn standing(displays: &[Display]) -> (Vec<Rect>, Vec<usize>) {
    let on = displays.iter().enumerate().filter(|(_, d)| d.on);
    on.map(|(i, display)| (rect(display), i)).unzip()
}

fn put(displays: &mut [Display], which: &[usize], rects: &[Rect]) {
    for (&i, rect) in which.iter().zip(rects) {
        (displays[i].x, displays[i].y) = (rect.x, rect.y);
    }
}

/// As people count them.
fn numbers(screens: &[usize]) -> Vec<String> {
    screens.iter().map(|at| (at + 1).to_string()).collect()
}

/// The largest first.
fn resolutions(display: &Display, modes: &[Mode]) -> Vec<(u32, u32)> {
    let mut sizes: Vec<(u32, u32)> = modes.iter().map(|mode| (mode.width, mode.height)).collect();
    sizes.push((display.width, display.height));
    sizes.sort_by_key(|&(width, height)| {
        std::cmp::Reverse((u64::from(width) * u64::from(height), width))
    });
    sizes.dedup();
    sizes
}

/// The rates for the present resolution, the slowest first. Screens often list the same one several times, a hair apart.
fn rates(display: &Display, modes: &[Mode]) -> Vec<u32> {
    let mut rates: Vec<u32> = modes
        .iter()
        .filter(|mode| (mode.width, mode.height) == (display.width, display.height))
        .map(|mode| mode.refresh)
        .collect();
    rates.push(display.refresh);
    rates.sort_unstable();
    let mut different: Vec<u32> = Vec::new();
    for rate in rates {
        match different.last_mut() {
            Some(last) if hertz(*last) == hertz(rate) => {
                if rate == display.refresh {
                    *last = rate;
                }
            }
            _ => different.push(rate),
        }
    }
    different
}

/// `60 Hz`, `59.94 Hz`.
fn hertz(refresh: u32) -> String {
    let hundredths = (f64::from(refresh) / 10.0).round() / 100.0;
    // 143.86 is sold as 144, and 59.99 as 60. 59.94 is a rate of its own, because films need it.
    if (hundredths - hundredths.round()).abs() < 0.055 || hundredths > 61.0 {
        format!("{} Hz", hundredths.round())
    } else {
        format!("{hundredths} Hz")
    }
}

fn scales(display: &Display) -> Vec<f64> {
    let mut scales = vec![1.0, 1.25, 1.5, 2.0];
    if display.width.max(display.height) >= 3840 {
        scales.extend([2.5, 3.0]);
    }
    if !scales.contains(&display.scale) {
        scales.push(display.scale);
        scales.sort_by(f64::total_cmp);
    }
    scales
}
