//! A knob on a line, for a number that doesn't have to be exact.

use std::{ops::RangeInclusive, rc::Rc};

use accesskit::Role as Kit;

use crate::{
    control::{Control, Input, InputCx, MeasureCx, Refusal, Space},
    draw::{DrawCx, Op, surface},
    event::{Key, MouseButton, Value, What},
    geometry::{Rect, Size},
    look::{Look, Paint, Part, State},
    style::{Lay, Len},
    view::View,
};

/// Tells the app [`What::Change`] with [`Value::Number`] while it moves, and [`What::Submit`] when it is let go.
#[derive(Debug, Clone, PartialEq)]
pub struct Slider {
    pub value: f64,
    pub from: f64,
    pub to: f64,
    /// Only multiples of this, counted from the start. 0 allows everything.
    pub step: f64,
}

/// A number between two others.
///
/// ```
/// use doma_toolkit::slider;
/// slider("tray.volume", "Volume", 0.4, 0.0..=1.0).value("40 %");
/// slider("settings.pointer.speed", "Speed", 3.0, 1.0..=9.0).steps(1.0);
/// ```
///
/// While it moves, `What::Change(Value::Number(…))` comes with every step. Do then what costs little, such as setting
/// the volume. `What::Submit` comes once at the end, for what costs more, such as writing a setting.
#[track_caller]
pub fn slider(
    id: impl Into<String>,
    name: impl Into<String>,
    value: f64,
    range: RangeInclusive<f64>,
) -> View {
    let (from, to) = (*range.start(), *range.end());
    let value = if value.is_finite() {
        value.clamp(from, to.max(from))
    } else {
        from
    };
    let shown = (value * 100.0).round() / 100.0;
    let control = Slider {
        value,
        from,
        to,
        step: 0.0,
    };
    View::of(id, Kit::Slider, control)
        .name(name)
        .value(shown.to_string())
}

impl View {
    /// A slider only stops at multiples of this.
    pub fn steps(mut self, step: f64) -> View {
        let own = self
            .control
            .as_ref()
            .and_then(|control| control.as_any().downcast_ref::<Slider>());
        if let Some(own) = own {
            self.control = Some(Rc::new(Slider {
                step,
                ..own.clone()
            }));
        }
        self
    }
}

/// Where the knob was taken, from its middle.
#[derive(Default)]
struct Pull(Option<i32>);

impl Slider {
    fn part(&self) -> f64 {
        let whole = self.to - self.from;
        if whole > 0.0 {
            (self.value - self.from) / whole
        } else {
            0.0
        }
    }

    fn on_step(&self, value: f64) -> f64 {
        let value = if self.step > 0.0 {
            self.from + ((value - self.from) / self.step).round() * self.step
        } else {
            value
        };
        value.clamp(self.from, self.to.max(self.from))
    }

    fn knob(&self, rect: Rect, look: &Look, px: impl Fn(f32) -> i32) -> Rect {
        let sizes = &look.size.slider;
        let size = Size::new(px(sizes.knob[0]), px(sizes.knob[1]));
        let middle = (f64::from(rect.width) * self.part()).round() as i32;
        Rect::new(
            rect.x + middle - size.width / 2,
            rect.y + px(sizes.knob_top),
            size.width,
            size.height,
        )
    }

    /// True if that is another value.
    fn set(&self, value: f64, cx: &mut InputCx) -> bool {
        let value = self.on_step(value);
        let other = value != self.value;
        if other {
            cx.tell(What::Change(Value::Number(value)));
        }
        other
    }

    fn pull_to(&self, x: i32, cx: &mut InputCx) {
        let width = f64::from(cx.rect().width.max(1));
        self.set(self.from + (self.to - self.from) * f64::from(x) / width, cx);
    }

    fn key_step(&self) -> f64 {
        if self.step > 0.0 {
            self.step
        } else {
            (self.to - self.from) / 20.0
        }
    }
}

impl Control for Slider {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        Lay {
            height: Some(Len::Px(look.size.slider.height)),
            min_width: Some(Len::Px(look.size.slider.knob[0] * 4.0)),
            ..Lay::default()
        }
    }

    fn measure(&self, _: &View, _: Space, cx: &mut MeasureCx) -> Size {
        // As wide as a button with a few words, if nobody says more.
        let look = cx.look;
        Size::new(
            cx.px(look.size.settings.label),
            cx.px(look.size.slider.height),
        )
    }

    fn draw(&self, cx: &mut DrawCx) {
        let look = cx.look;
        let sizes = &look.size.slider;
        let scale = cx.scale();
        let rect = cx.rect();
        let line = cx.px(1.0);
        let state = if cx.mood().disabled {
            State::Disabled
        } else {
            State::Rest
        };
        let track = Rect::new(
            rect.x,
            rect.y + cx.px(sizes.track_top),
            rect.width,
            // The design counts what is inside its border.
            cx.px(sizes.track) + 2 * line,
        );
        cx.surface_as(Part::Slider, state, track);
        if state != State::Disabled {
            let inside = track.inset(line);
            let done = (f64::from(inside.width) * self.part()).round() as i32;
            if let doma_look::Fill::Solid(color) = look.surface(Part::Slider, State::Selected).fill
            {
                cx.fill(Rect::new(inside.x, inside.y, done, inside.height), color);
            }
        }
        let knob = self.knob(rect, look, |px| cx.px(px));
        let mut ops: Vec<Op> = Vec::new();
        surface(look.surface(Part::SliderKnob, state), knob, scale, &mut ops);
        for op in ops {
            cx.push(op);
        }
        let notch = cx.px(sizes.notch);
        // A dark and a light line, together in the middle of the knob.
        let both = knob.centered(Size::new(2 * line, notch));
        let mark = Rect::new(both.x, both.y, line, notch);
        cx.fill(mark, cx.color(Paint::ShadeDeep));
        cx.fill(mark.translate(line, 0), cx.color(Paint::Doc));
        if cx.mood().shows_focus {
            cx.focus_ring(Part::Focus, knob);
        }
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        match input {
            Input::Press {
                button: MouseButton::Left,
                at,
                ..
            } => {
                let place = Rect::from_size(cx.rect().size());
                let knob = self.knob(place, cx.look(), |px| cx.px(px));
                // Taking the knob beside its middle doesn't move it.
                let off = if knob.contains(*at) {
                    at.x - (knob.x + knob.width / 2)
                } else {
                    0
                };
                cx.state::<Pull>().0 = Some(off);
                if off == 0 {
                    self.pull_to(at.x, cx);
                }
                true
            }
            Input::Move { at } => {
                if let Some(off) = cx.state::<Pull>().0 {
                    self.pull_to(at.x - off, cx);
                }
                true
            }
            Input::Release { .. } | Input::Lost => {
                if cx.state::<Pull>().0.take().is_some() {
                    cx.tell(What::Submit);
                }
                true
            }
            Input::Key(press) if press.mods.is_none() => {
                let step = self.key_step();
                let far = step.max((self.to - self.from) / 5.0);
                let to = match press.key {
                    Key::Left | Key::Down => self.value - step,
                    Key::Right | Key::Up => self.value + step,
                    Key::PageDown => self.value - far,
                    Key::PageUp => self.value + far,
                    Key::Home => self.from,
                    Key::End => self.to,
                    _ => return false,
                };
                if self.set(to, cx) {
                    cx.tell(What::Submit);
                }
                true
            }
            _ => false,
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    fn has_focus_ring(&self) -> bool {
        false
    }

    fn actions(&self) -> &'static [&'static str] {
        &["set-value"]
    }

    fn act(&self, action: &str, value: Option<&str>, cx: &mut InputCx) -> Result<(), Refusal> {
        if action != "set-value" {
            return Err(Refusal::unsupported(action));
        }
        let number = value.and_then(|value| value.trim().parse::<f64>().ok());
        let Some(number) = number.filter(|number| number.is_finite()) else {
            return Err(Refusal::new(
                "invalid",
                format!("\"{}\" needs a number.", cx.id()),
            ));
        };
        if self.set(number, cx) {
            cx.tell(What::Submit);
        }
        Ok(())
    }

    fn describe(&self, node: &mut accesskit::Node) {
        node.set_numeric_value(self.value);
        node.set_min_numeric_value(self.from);
        node.set_max_numeric_value(self.to);
        node.set_numeric_value_step(self.key_step());
    }
}
