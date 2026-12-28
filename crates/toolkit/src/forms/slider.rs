//! A knob on a line, for a number that doesn't have to be exact.

use std::{ops::RangeInclusive, rc::Rc};

use accesskit::Role as Kit;

use crate::{
    control::{Control, Input, InputCx, MeasureCx, Refusal, Space},
    draw::DrawCx,
    event::{Key, MouseButton, Value, What},
    geometry::{Point, Rect, Size},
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
    /// It stands on its lower end, with small lines beside it.
    pub upright: bool,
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
        upright: false,
    };
    View::of(id, Kit::Slider, control)
        .name(name)
        .value(shown.to_string())
}

impl View {
    /// A slider only stops at multiples of this.
    pub fn steps(self, step: f64) -> View {
        self.slides(|own| Slider { step, ..own })
    }

    /// A slider that stands: the least is at the bottom. It is as high as somebody says.
    pub fn upright(self) -> View {
        self.slides(|own| Slider {
            upright: true,
            ..own
        })
    }

    fn slides(mut self, change: impl FnOnce(Slider) -> Slider) -> View {
        let own = self
            .control
            .as_ref()
            .and_then(|control| control.as_any().downcast_ref::<Slider>());
        if let Some(own) = own.cloned() {
            self.control = Some(Rc::new(change(own)));
        }
        self
    }
}

/// Where the knob was taken, from its middle.
#[derive(Default)]
struct Pull(Option<Point>);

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
        if self.upright {
            // It lies on its side, and stays between the ends.
            let room = f64::from(rect.height - size.width);
            let above = (room * (1.0 - self.part())).round() as i32;
            let left = rect.x + (rect.width - size.height) / 2;
            return Rect::new(left, rect.y + above, size.height, size.width);
        }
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

    /// Moves the middle of the knob here.
    fn pull_to(&self, at: Point, cx: &mut InputCx) {
        let part = match self.upright {
            true => {
                let knob = cx.px(cx.look().size.slider.knob[0]);
                let room = (cx.rect().height - knob).max(1);
                1.0 - f64::from(at.y - knob / 2) / f64::from(room)
            }
            false => f64::from(at.x) / f64::from(cx.rect().width.max(1)),
        };
        self.set(self.from + (self.to - self.from) * part, cx);
    }

    /// Lines beside the way of the middle of the knob. Those at its ends are longer.
    fn marks(&self, cx: &mut DrawCx) {
        let sizes = &cx.look.size.slider;
        let rect = cx.rect();
        let (knob, thick) = (cx.px(sizes.knob[0]), cx.px(1.0));
        let (middle, beside) = (rect.x + rect.width / 2, cx.px(sizes.mark_beside));
        let color = cx.color(Paint::Shadow);
        let last = sizes.marks as i32 - 1;
        for at in 0..=last {
            let y = rect.y + knob / 2 + (rect.height - knob) * at / last.max(1);
            let long = cx.px(sizes.mark[usize::from(at % last.max(1) != 0)]);
            for x in [middle - beside - long, middle + beside] {
                cx.fill(Rect::new(x, y, long, thick), color);
            }
        }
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
        if self.upright {
            let [width, height] = look.size.slider.upright;
            return Lay {
                width: Some(Len::Px(width)),
                height: Some(Len::Px(height)),
                shrink: Some(0.0),
                ..Lay::default()
            };
        }
        Lay {
            height: Some(Len::Px(look.size.slider.height)),
            min_width: Some(Len::Px(look.size.slider.knob[0] * 4.0)),
            ..Lay::default()
        }
    }

    fn measure(&self, _: &View, _: Space, cx: &mut MeasureCx) -> Size {
        // As wide as a button with a few words, if nobody says more.
        let look = cx.look;
        if self.upright {
            let [width, height] = look.size.slider.upright;
            return Size::new(cx.px(width), cx.px(height));
        }
        Size::new(
            cx.px(look.size.settings.label),
            cx.px(look.size.slider.height),
        )
    }

    fn draw(&self, cx: &mut DrawCx) {
        let look = cx.look;
        let sizes = &look.size.slider;
        let rect = cx.rect();
        let state = if cx.mood().disabled {
            State::Disabled
        } else {
            State::Rest
        };
        let thick = cx.px(sizes.track);
        let track = match self.upright {
            true => {
                let left = rect.x + (rect.width - thick) / 2;
                Rect::new(left, rect.y, thick, rect.height)
            }
            false => {
                let above = rect.y + cx.px(sizes.track_top);
                Rect::new(rect.x, above, rect.width, thick)
            }
        };
        if self.upright {
            self.marks(cx);
        }
        cx.surface_as(Part::Slider, state, track);
        let knob = self.knob(rect, look, |px| cx.px(px));
        cx.surface_as(Part::SliderKnob, state, knob);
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
                let middle = Point::new(knob.x + knob.width / 2, knob.y + knob.height / 2);
                let off = match knob.contains(*at) {
                    true => at.offset(-middle.x, -middle.y),
                    false => Point::default(),
                };
                cx.state::<Pull>().0 = Some(off);
                let moves = if self.upright { off.y } else { off.x } == 0;
                if moves {
                    self.pull_to(*at, cx);
                }
                true
            }
            Input::Move { at } => {
                if let Some(off) = cx.state::<Pull>().0 {
                    self.pull_to(at.offset(-off.x, -off.y), cx);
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
