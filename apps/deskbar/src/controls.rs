//! The controls that only the Deskbar has.

use doma_toolkit::*;
use serde_json::json;

/// What a [`Knob`] tells the app when its menu is about to open, so that it can be up to date.
pub const OPENS: &str = "opens";
/// What it tells for the middle button.
pub const SECONDARY: &str = "secondary";

/// A part of the Deskbar that opens a menu when it is pressed, or tells the app that it was clicked.
///
/// With one menu open, the pointer opens the others by moving to them, as in a menu bar.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Knob {
    /// Opens the app's menu for it, this far below, in logical pixels.
    pub menu: Option<f32>,
    /// Tells the app when the wheel turns over it.
    pub wheel: bool,
    /// Tells the app about the middle button.
    pub middle: bool,
}

impl Knob {
    fn open(&self, below: f32, cx: &mut InputCx) {
        let gap = cx.px(below);
        let size = cx.rect().size();
        cx.tell(What::Custom(json!(OPENS)));
        cx.open_own_menu(MenuPlace::Below(Rect::new(
            0,
            0,
            size.width,
            size.height + gap,
        )));
    }
}

impl Control for Knob {
    /// The Deskbar ends at the edge of the display, so the ring has to be inside.
    fn has_focus_ring(&self) -> bool {
        false
    }

    fn draw_over(&self, cx: &mut DrawCx) {
        if cx.mood().shows_focus {
            let inside = cx.rect().inset(cx.px(2.0));
            cx.focus_ring(Part::Focus, inside);
        }
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        let open = cx.menu_open_at().map(str::to_owned);
        let own = open.as_deref() == Some(cx.id());
        match (input, self.menu) {
            (
                Input::Press {
                    button: MouseButton::Left,
                    ..
                },
                Some(below),
            ) => {
                if own {
                    cx.close_menus();
                } else {
                    self.open(below, cx);
                }
                true
            }
            (Input::Move { .. }, Some(below)) => {
                // The menu of a window's line is another kind, and nobody wants it to jump away.
                let other =
                    open.is_some_and(|open| open == "deskbar.menu" || open.starts_with("tray."));
                if !own && other {
                    self.open(below, cx);
                }
                true
            }
            (Input::Key(press), Some(below)) if press.uses() => {
                if !press.repeat {
                    self.open(below, cx);
                }
                true
            }
            (Input::Key(press), None) if press.uses() => {
                if !press.repeat {
                    cx.tell(What::Activate);
                }
                true
            }
            (
                Input::Press {
                    button: MouseButton::Left,
                    ..
                },
                None,
            ) => true,
            (
                Input::Press {
                    button: MouseButton::Middle,
                    ..
                },
                _,
            ) => self.middle,
            // The toolkit opens the menu for this one.
            (
                Input::Press {
                    button: MouseButton::Right,
                    ..
                },
                _,
            ) => {
                cx.tell(What::Custom(json!(OPENS)));
                false
            }
            (Input::Release { button, inside, .. }, menu) => {
                match button {
                    MouseButton::Left if *inside && menu.is_none() => cx.tell(What::Activate),
                    MouseButton::Middle if *inside && self.middle => {
                        cx.tell(What::Custom(json!(SECONDARY)));
                    }
                    _ => {}
                }
                true
            }
            (Input::Wheel { dx, dy, .. }, _) if self.wheel => {
                let scale = cx.scale();
                cx.tell(What::Scroll {
                    dx: *dx as f32 / scale,
                    dy: *dy as f32 / scale,
                });
                true
            }
            _ => false,
        }
    }

    fn focusable(&self) -> bool {
        true
    }
}

/// The triangle that says that there is a menu, in the color of the text beside it.
#[derive(Debug, Clone, PartialEq)]
pub struct Arrow;

impl Control for Arrow {
    fn measure(&self, _: &View, _: Space, cx: &mut MeasureCx) -> Size {
        let (width, height) = cx.glyph_size("down").unwrap_or((8.0, 5.0));
        Size::new(cx.px(width), cx.px(height))
    }

    fn draw(&self, cx: &mut DrawCx) {
        let (color, place) = (cx.ink().faded(0.7), cx.rect());
        cx.sign("down", color, place);
    }
}

/// The frames of a workspace, as small as its place in the pager.
#[derive(Debug, Clone, PartialEq)]
pub struct Frames(pub Vec<crate::model::windows::Frame>);

impl Control for Frames {
    fn draw(&self, cx: &mut DrawCx) {
        let place = cx.rect();
        cx.clip(place);
        for frame in &self.0 {
            let across = |part: f64| (part * f64::from(place.width)).round() as i32;
            let down = |part: f64| (part * f64::from(place.height)).round() as i32;
            // So small that nobody could see it otherwise.
            let least = cx.px(3.0);
            let rect = Rect::new(
                place.x + across(frame.area.x),
                place.y + down(frame.area.y),
                across(frame.area.width).max(least),
                down(frame.area.height).max(least),
            );
            let state = if frame.front {
                State::Selected
            } else {
                State::Rest
            };
            cx.surface_as(Part::WorkspaceWindow, state, rect);
        }
    }
}

/// How far something has got.
#[derive(Debug, Clone, PartialEq)]
pub struct Bar(pub u8);

impl Control for Bar {
    fn surface(&self, _: &View) -> Option<Part> {
        Some(Part::Progress)
    }

    fn draw(&self, cx: &mut DrawCx) {
        let place = cx.inner();
        let width = place.width * i32::from(self.0.min(100)) / 100;
        if width > 0 {
            let done = Rect::new(place.x, place.y, width, place.height);
            cx.surface_as(Part::ProgressBar, State::Rest, done);
        }
    }
}

/// The slider for the volume. Tells the app `What::Change(Value::Number)`, from 0 to 100.
#[derive(Debug, Clone, PartialEq)]
pub struct Slider(pub u8);

impl Slider {
    /// How far a key moves it.
    const STEP: i32 = 5;

    fn tell(&self, value: i32, cx: &mut InputCx) {
        let value = value.clamp(0, 100);
        if value != i32::from(self.0) {
            cx.tell(What::Change(Value::Number(f64::from(value))));
        }
    }

    fn go_to(&self, at: Point, cx: &mut InputCx) {
        let width = cx.rect().width.max(1);
        self.tell((at.x * 100 + width / 2).div_euclid(width), cx);
    }
}

impl Control for Slider {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        Lay {
            height: Some(Len::Px(look.size.slider.height)),
            ..Lay::default()
        }
    }

    fn draw(&self, cx: &mut DrawCx) {
        let sizes = &cx.look.size.slider;
        let (track, top, knob, knob_top, notch) = (
            sizes.track,
            sizes.track_top,
            sizes.knob,
            sizes.knob_top,
            sizes.notch,
        );
        let place = cx.rect();
        let track = Rect::new(place.x, place.y + cx.px(top), place.width, cx.px(track));
        cx.surface_as(Part::Slider, State::Rest, track);
        let at = place.width * i32::from(self.0.min(100)) / 100;
        let line = cx.px(1.0);
        if at > line {
            let color = cx.color(Paint::Select);
            let done = Rect::new(
                track.x + line,
                track.y + line,
                at - line,
                track.height - line * 2,
            );
            cx.fill(done, color);
        }
        let (width, height) = (cx.px(knob[0]), cx.px(knob[1]));
        let knob = Rect::new(
            place.x + at - width / 2,
            place.y + cx.px(knob_top),
            width,
            height,
        );
        cx.surface_as(Part::SliderKnob, State::Rest, knob);
        let (dark, light) = (cx.color(Paint::ShadeDeep), cx.color(Paint::Light));
        let notch = Rect::new(
            knob.x + width / 2 - line,
            knob.y + (height - cx.px(notch)) / 2,
            line,
            cx.px(notch),
        );
        cx.fill(notch, dark);
        cx.fill(notch.translate(line, 0), light);
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        #[derive(Default)]
        struct Held(bool);
        match input {
            Input::Press {
                button: MouseButton::Left,
                at,
                ..
            } => {
                cx.state::<Held>().0 = true;
                self.go_to(*at, cx);
                true
            }
            Input::Move { at } if cx.state::<Held>().0 => {
                self.go_to(*at, cx);
                true
            }
            Input::Release { .. } | Input::Lost => std::mem::take(&mut cx.state::<Held>().0),
            Input::Wheel { dy, .. } => {
                self.tell(i32::from(self.0) - dy.signum() * Slider::STEP, cx);
                true
            }
            Input::Key(press) if press.mods.is_none() => {
                let now = i32::from(self.0);
                let value = match press.key {
                    Key::Left | Key::Down => now - Slider::STEP,
                    Key::Right | Key::Up => now + Slider::STEP,
                    Key::Home => 0,
                    Key::End => 100,
                    _ => return false,
                };
                self.tell(value, cx);
                true
            }
            _ => false,
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    fn actions(&self) -> &'static [&'static str] {
        &["set-value"]
    }

    fn act(&self, action: &str, value: Option<&str>, cx: &mut InputCx) -> Result<(), Refusal> {
        match (action, value.map(str::parse::<i32>)) {
            ("set-value", Some(Ok(value))) => {
                self.tell(value, cx);
                Ok(())
            }
            _ => Err(Refusal::unsupported(action)),
        }
    }
}
