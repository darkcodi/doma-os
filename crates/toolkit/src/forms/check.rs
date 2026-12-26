//! Check boxes, switches and radio buttons: a small mark, and words that belong to it.

use std::rc::Rc;

use accesskit::Role as Kit;

use crate::{
    control::{Control, Input, InputCx},
    controls::{RichText, rich, signs},
    draw::DrawCx,
    event::{Key, MouseButton, Value, What},
    geometry::{Point, Rect},
    look::{Color, Look, Part, State},
    style::{Align, Flow, Lay, Len},
    text::{Overflow, Span, TextSpec},
    view::{Role, View},
};

/// Something that is on or off. Tells the app [`What::Change`] with [`Value::Bool`].
#[derive(Debug, Clone, PartialEq)]
pub struct CheckBox {
    pub kind: CheckKind,
    pub on: bool,
    /// It stands for several things, and is on for some of them. Drawn with a grey tick.
    pub partly: bool,
    /// The radio buttons before and after this one, which the arrow keys go to. Set by [`radios`].
    pub neighbors: Option<(String, String)>,
    /// How the words look, if there is nothing else beside the mark.
    words: Option<Vec<Span>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckKind {
    /// Counts when whatever it is in is confirmed.
    Check,
    /// Counts at once. Looks like a check box.
    Switch,
    /// One of several. A click on the one that is on changes nothing.
    Radio,
    /// Only the box, in a row of a list.
    Tick,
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

/// The box to tick in a row of a list, before the icon: put both into [`named_with`](crate::named_with). `name` is what the
/// row is about.
///
/// A click tells the app `What::Change(Value::Bool(true))` and leaves the keyboard in the list. There, `Space` arrives as
/// [`What::Key`], for the rows that are selected.
#[track_caller]
pub fn tick(id: impl Into<String>, name: impl Into<String>, on: bool) -> View {
    let control = CheckBox {
        kind: CheckKind::Tick,
        on,
        partly: false,
        neighbors: None,
        words: None,
    };
    View::of(id, Kit::CheckBox, control).name(name).checked(on)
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
    boxed(CheckKind::Check, id, name, beside.grow(), on)
}

/// A radio button with something else than words beside it.
#[track_caller]
pub fn radio_with(id: impl Into<String>, name: impl Into<String>, beside: View, on: bool) -> View {
    boxed(CheckKind::Radio, id, name, beside.grow(), on)
}

#[track_caller]
fn worded(kind: CheckKind, id: impl Into<String>, words: RichText, on: bool) -> View {
    // The name is that of the check box. The words beside it aren't a control of their own.
    let spans = words.spans().to_vec();
    let words = rich("", words).wrapped().role(Role::None);
    let mut view = boxed(kind, id, words.name.clone(), words, on);
    if let Some(own) = view
        .control
        .as_ref()
        .and_then(|it| it.as_any().downcast_ref::<CheckBox>())
    {
        let words = Some(spans);
        view.control = Some(Rc::new(CheckBox {
            words,
            ..own.clone()
        }));
    }
    view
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
        CheckKind::Check | CheckKind::Tick => Kit::CheckBox,
        CheckKind::Switch => Kit::Switch,
        CheckKind::Radio => Kit::RadioButton,
    };
    let control = CheckBox {
        kind,
        on,
        partly: false,
        neighbors: None,
        words: None,
    };
    View::of(id, role, control)
        .name(name)
        .checked(on)
        .child(beside)
}

impl View {
    /// A [`check_box`] that stands for several things, and only some of them have it. A click then turns it on for all.
    pub fn partly(mut self, partly: bool) -> View {
        let own = self.control.as_ref().filter(|_| partly);
        if let Some(own) = own.and_then(|own| own.as_any().downcast_ref::<CheckBox>()) {
            let control = CheckBox {
                partly,
                on: false,
                ..own.clone()
            };
            self.control = Some(Rc::new(control));
        }
        self
    }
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
    let mut view = radios(id, name, choices).gap(16.0).align(Align::Center);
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
    /// For a control of your own that draws one, with words beside it that it makes itself.
    pub fn new(kind: CheckKind, on: bool) -> CheckBox {
        CheckBox {
            kind,
            on,
            partly: false,
            neighbors: None,
            words: None,
        }
    }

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
        if self.kind == CheckKind::Tick {
            return Lay {
                width: Some(Len::Px(sizes.size)),
                height: Some(Len::Px(sizes.size)),
                shrink: Some(0.0),
                ..Lay::default()
            };
        }
        let (row, top, mark) = match self.kind {
            CheckKind::Radio => (sizes.row_round, sizes.top, sizes.round),
            _ => (sizes.row, 0.0, sizes.size),
        };
        let px = |length: f32| Some(Len::Px(length));
        Lay {
            flow: Some(Flow::Row),
            align: Some(Align::Start),
            min_height: px(row),
            padding: [px(top), None, None, px(mark + sizes.gap)],
            ..Lay::default()
        }
    }

    fn draw(&self, cx: &mut DrawCx) {
        let sizes = &cx.look.size.check;
        let rect = cx.rect();
        let mood = cx.mood();
        let state = if mood.disabled {
            State::Disabled
        } else if mood.pressed {
            State::Pressed
        } else {
            State::Rest
        };
        if self.kind == CheckKind::Radio {
            let place = Point::new(rect.x, rect.y + cx.px(sizes.top * 2.0));
            draw_round(place, state, self.on, cx);
        } else {
            let size = cx.px(sizes.size);
            let top = match self.kind {
                CheckKind::Tick => 0,
                _ => cx.px(sizes.top),
            };
            let place = Rect::new(rect.x, rect.y + top, size, size);
            let state = if self.partly { State::Disabled } else { state };
            cx.surface_as(Part::Check, state, place);
            if self.on || self.partly {
                let ink = cx.look.surface(Part::Check, state).ink;
                let at = place.origin().offset(cx.px(3.0), cx.px(3.0));
                cx.pixels(signs::TICK, at, ink);
            }
        }
        if mood.shows_focus {
            let mut around = cx.inner();
            if let Some(spans) = self.words.clone() {
                // Only around the words, however wide the whole is.
                let mut spec = TextSpec::new(cx.view().name.as_str(), cx.text_style());
                spec.spans = spans;
                spec.overflow = Overflow::Wrap;
                spec.width = Some(around.width);
                around.width = cx.lay_out_as(&spec).size().width.min(around.width);
            }
            cx.focus_ring(Part::Focus, around.inset_by(-cx.px(2.0), 0, -cx.px(1.0), 0));
        }
    }

    fn has_focus_ring(&self) -> bool {
        false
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
        self.kind != CheckKind::Tick
    }
}

/// A round choice, pixel by pixel.
fn draw_round(at: Point, state: State, on: bool, cx: &mut DrawCx) {
    cx.pixels(signs::ROUND, at, Color::TRANSPARENT);
    if state == State::Pressed {
        let fill = cx.look.surface(Part::Radio, state).fill.at(0.0);
        cx.pixels(signs::ROUND_INSIDE, at, fill);
    }
    if on {
        let ink = cx.look.surface(Part::Radio, state).ink;
        cx.pixels(signs::POINT, at.offset(cx.px(4.0), cx.px(4.0)), ink);
    }
}
