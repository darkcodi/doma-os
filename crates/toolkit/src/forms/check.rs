//! Check boxes, switches and radio buttons: a small mark, and words that belong to it.

use std::rc::Rc;

use accesskit::Role as Kit;
use doma_look::{Color, Fill};
use vello_cpu::kurbo::{Arc, BezPath, Circle, Point as Exact, Shape};

use crate::{
    control::{Control, Input, InputCx},
    controls::{RichText, rich},
    draw::DrawCx,
    event::{Key, MouseButton, Value, What},
    geometry::{Rect, Size},
    look::{Look, Part, State},
    style::{Align, Flow, Lay, Len},
    view::{Role, View},
};

/// Something that is on or off. Tells the app [`What::Change`] with [`Value::Bool`].
#[derive(Debug, Clone, PartialEq)]
pub struct CheckBox {
    pub kind: CheckKind,
    pub on: bool,
    /// The radio buttons before and after this one, which the arrow keys go to. Set by [`radios`].
    pub neighbors: Option<(String, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckKind {
    /// Counts when whatever it is in is confirmed.
    Check,
    /// Counts at once. Looks like a check box.
    Switch,
    /// One of several. A click on the one that is on changes nothing.
    Radio,
}

/// A box to tick.
///
/// ```
/// use doma_toolkit::{RichText, check_box};
/// check_box("install.desktop", RichText::new().plain("desktop").soft("  This one"), true);
/// check_box("settings.computers.get", "Get changes by itself", false).disabled(true);
/// ```
///
/// A click or `Space` tells the app `What::Change(Value::Bool(true))`, and `false` the next time.
#[track_caller]
pub fn check_box(id: impl Into<String>, words: impl Into<RichText>, on: bool) -> View {
    worded(CheckKind::Check, id, words.into(), on)
}

/// Turns something on that works at once, such as Wi-Fi. Looks like a check box, and is called a switch.
#[track_caller]
pub fn switch(id: impl Into<String>, words: impl Into<RichText>, on: bool) -> View {
    worded(CheckKind::Switch, id, words.into(), on)
}

/// One of several choices that all show. Put them into [`radios`], so that the arrow keys work.
///
/// Tells the app `What::Change(Value::Bool(true))` if it wasn't on.
#[track_caller]
pub fn radio(id: impl Into<String>, words: impl Into<RichText>, on: bool) -> View {
    worded(CheckKind::Radio, id, words.into(), on)
}

/// A check box with something else than words beside it. `name` is what it is called.
#[track_caller]
pub fn check_box_with(
    id: impl Into<String>,
    name: impl Into<String>,
    beside: View,
    on: bool,
) -> View {
    boxed(CheckKind::Check, id, name, beside, on)
}

/// A radio button with something else than words beside it.
#[track_caller]
pub fn radio_with(id: impl Into<String>, name: impl Into<String>, beside: View, on: bool) -> View {
    boxed(CheckKind::Radio, id, name, beside, on)
}

#[track_caller]
fn worded(kind: CheckKind, id: impl Into<String>, words: RichText, on: bool) -> View {
    // The name is that of the check box. The words beside it aren't a control of their own.
    let words = rich("", words).wrapped().role(Role::None);
    boxed(kind, id, words.name.clone(), words, on)
}

#[track_caller]
fn boxed(
    kind: CheckKind,
    id: impl Into<String>,
    name: impl Into<String>,
    beside: View,
    on: bool,
) -> View {
    let role = match kind {
        CheckKind::Check => Kit::CheckBox,
        CheckKind::Switch => Kit::Switch,
        CheckKind::Radio => Kit::RadioButton,
    };
    let control = CheckBox {
        kind,
        on,
        neighbors: None,
    };
    View::of(id, role, control)
        .name(name)
        .checked(on)
        .child(beside.grow())
}

/// Radio buttons that belong together, below each other. They can be inside of other boxes, such as with an
/// explanation below each. `name` is what they are called together.
///
/// ```
/// use doma_toolkit::{radio, radios};
/// let warm = "warm";
/// radios("settings.night-light", "Night light", ["off", "warm", "warmer"].map(|light| {
///     radio(format!("settings.night-light.{light}"), light, light == warm)
/// }));
/// ```
#[track_caller]
pub fn radios(
    id: impl Into<String>,
    name: impl Into<String>,
    choices: impl IntoIterator<Item = View>,
) -> View {
    let mut choices: Vec<View> = choices.into_iter().collect();
    let mut ids = Vec::new();
    for choice in &choices {
        collect(choice, &mut ids);
    }
    for choice in &mut choices {
        connect(choice, &ids);
    }
    crate::column(choices)
        .id(id)
        .name(name)
        .role(Kit::RadioGroup)
}

/// The same side by side.
#[track_caller]
pub fn radios_across(
    id: impl Into<String>,
    name: impl Into<String>,
    choices: impl IntoIterator<Item = View>,
) -> View {
    let mut view = radios(id, name, choices).gap(20.0).align(Align::Center);
    view.lay.flow = Some(Flow::Row);
    for choice in &mut view.children {
        choice.lay.shrink = Some(0.0);
    }
    view
}

fn own(view: &View) -> Option<&CheckBox> {
    let control = view.control.as_ref()?.as_any().downcast_ref::<CheckBox>()?;
    (control.kind == CheckKind::Radio).then_some(control)
}

fn collect(view: &View, ids: &mut Vec<String>) {
    if own(view).is_some() && !view.disabled {
        ids.push(view.id.clone());
    }
    for child in &view.children {
        collect(child, ids);
    }
}

fn connect(view: &mut View, ids: &[String]) {
    if let Some(own) = own(view)
        && let Some(at) = ids.iter().position(|id| *id == view.id)
    {
        let count = ids.len();
        let neighbors = (
            ids[(at + count - 1) % count].clone(),
            ids[(at + 1) % count].clone(),
        );
        view.control = Some(Rc::new(CheckBox {
            neighbors: Some(neighbors),
            ..own.clone()
        }));
    }
    for child in &mut view.children {
        connect(child, ids);
    }
}

impl CheckBox {
    fn used(&self, cx: &mut InputCx) {
        match self.kind {
            CheckKind::Radio if self.on => {}
            CheckKind::Radio => cx.tell(What::Change(Value::Bool(true))),
            _ => cx.tell(What::Change(Value::Bool(!self.on))),
        }
    }

    /// An arrow key chooses the neighbor and goes there.
    fn go(&self, key: Key, cx: &mut InputCx) -> bool {
        let Some((before, after)) = &self.neighbors else {
            return false;
        };
        let next = match key {
            Key::Up | Key::Left => before,
            Key::Down | Key::Right => after,
            _ => return false,
        };
        if next != cx.id() {
            cx.focus_on(next.clone());
            cx.tell_for(next.clone(), What::Change(Value::Bool(true)));
        }
        true
    }
}

impl Control for CheckBox {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        let sizes = &look.size.check;
        Lay {
            flow: Some(Flow::Row),
            align: Some(Align::Center),
            min_height: Some(Len::Px(sizes.row)),
            padding: [None, None, None, Some(Len::Px(sizes.size + sizes.gap))],
            ..Lay::default()
        }
    }

    fn draw(&self, cx: &mut DrawCx) {
        let rect = cx.rect();
        let size = cx.px(cx.look.size.check.size);
        let top = rect.y + (rect.height - size + 1).div_euclid(2);
        let place = Rect::new(rect.x, top, size, size);
        let state = if cx.mood().disabled {
            State::Disabled
        } else {
            State::Rest
        };
        if self.kind == CheckKind::Radio {
            draw_radio(place, state, self.on, cx);
            return;
        }
        cx.surface_as(Part::Check, state, place);
        if self.on {
            let ink = cx.look.surface(Part::Check, state).ink;
            cx.sign("cross", ink, place);
        }
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        match input {
            Input::Press {
                button: MouseButton::Left,
                ..
            } => true,
            Input::Release {
                button: MouseButton::Left,
                inside,
                ..
            } => {
                if *inside {
                    self.used(cx);
                }
                true
            }
            // `Return` goes on to the default button of the dialog it is in.
            Input::Key(press) if press.is(Key::Char(' ')) => {
                if !press.repeat {
                    self.used(cx);
                }
                true
            }
            Input::Key(press) if press.mods.is_none() => self.go(press.key, cx),
            _ => false,
        }
    }

    fn focusable(&self) -> bool {
        true
    }
}

/// A radio button is the check box as a circle: a line around it, a ground, and a shadow in the upper left of it.
fn draw_radio(place: Rect, state: State, on: bool, cx: &mut DrawCx) {
    let look = cx.look;
    let surface = look.surface(Part::Radio, state);
    let line = f64::from(cx.px(1.0));
    let center = Exact::new(
        f64::from(place.x) + f64::from(place.width) / 2.0,
        f64::from(place.y) + f64::from(place.height) / 2.0,
    );
    let round = |radius: f64| Circle::new(center, radius).to_path(0.05);
    let radius = f64::from(place.width) / 2.0;
    if let Some(edge) = surface.border.top {
        cx.shape(round(radius), edge);
    }
    let ground = match &surface.fill {
        Fill::Solid(color) => *color,
        _ => Color::new(255, 255, 255, 255),
    };
    let inside = radius - line;
    match surface.inner.top {
        Some(shade) => {
            cx.shape(round(inside), shade);
            cx.shape(lens(center, inside, line), ground);
        }
        None => cx.shape(round(inside), ground),
    }
    if on {
        let dot = cx.px(look.size.check.dot);
        let dot = place.centered(Size::new(dot, dot));
        cx.shape(round(f64::from(dot.width) / 2.0), surface.ink);
    }
}

/// What a circle has in common with the same circle, moved down and right by `by`.
fn lens(center: Exact, radius: f64, by: f64) -> BezPath {
    let half = by * std::f64::consts::SQRT_2 / 2.0;
    let angle = (half / radius).clamp(-1.0, 1.0).acos();
    let toward = std::f64::consts::FRAC_PI_4;
    let radii = (radius, radius);
    let first = Arc::new(center, radii, toward - angle, angle * 2.0, 0.0);
    let moved = Exact::new(center.x + by, center.y + by);
    let opposite = toward + std::f64::consts::PI;
    let second = Arc::new(moved, radii, opposite - angle, angle * 2.0, 0.0);
    let mut path = first.to_path(0.05);
    path.extend(second.append_iter(0.05));
    path.close_path();
    path
}
