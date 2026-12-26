//! The controls that only the taskbar has.

use doma_toolkit::*;
use serde_json::json;

/// What a [`Knob`] tells the app when its menu is about to open, so that it can be up to date.
pub const OPENS: &str = "opens";
/// What it tells for the middle button.
pub const SECONDARY: &str = "secondary";

/// A part of the taskbar that opens a menu when it is pressed, or tells the app that it was clicked.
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
    /// Shows that it has the keyboard, however it got it. Usually only `Tab` makes that visible.
    pub by_key: bool,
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
    /// The taskbar ends at the edge of the display, so the ring has to be inside.
    fn has_focus_ring(&self) -> bool {
        false
    }

    fn always_shows_focus(&self) -> bool {
        self.by_key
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
                    open.is_some_and(|open| open == "taskbar.start" || open.starts_with("tray."));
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

/// What a [`Marked`] line tells the app when it gets the keyboard, and when it loses it.
pub const MARKED: &str = "marked";
pub const UNMARKED: &str = "unmarked";
/// What it tells for keys: the line above or below, choosing it, and taking it off the list.
pub const UP: &str = "up";
pub const DOWN: &str = "down";
pub const CHOOSE: &str = "choose";
pub const REMOVE: &str = "remove";

/// A line of a popup that can be chosen. As in a menu, there is one mark for the pointer and the keyboard, and the app has it.
/// So this one shows no ring, and leaves to the app what a key does.
#[derive(Debug, Clone, PartialEq)]
pub struct Marked;

/// Whether the pointer is over it.
#[derive(Default)]
struct Over(bool);

impl Control for Marked {
    fn has_focus_ring(&self) -> bool {
        false
    }

    fn focusable(&self) -> bool {
        true
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        let mut tell = |what: &str| {
            cx.tell(What::Custom(json!(what)));
            true
        };
        match input {
            Input::Focus => tell(MARKED),
            Input::Blur => tell(UNMARKED),
            Input::Key(press) if press.mods.is_none() => match press.key {
                Key::Up => tell(UP),
                Key::Down => tell(DOWN),
                _ if press.repeat => press.uses(),
                Key::Delete => tell(REMOVE),
                _ if press.uses() => tell(CHOOSE),
                _ => false,
            },
            Input::Move { .. } | Input::Leave => {
                let over = matches!(input, Input::Move { .. });
                if std::mem::replace(&mut cx.state::<Over>().0, over) != over {
                    cx.tell(What::Hover(over));
                }
                false
            }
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
                    cx.tell(What::Activate);
                }
                true
            }
            _ => false,
        }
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
