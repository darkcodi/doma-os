//! The controls that only the taskbar has.

use doma_toolkit::*;
use kurbo::{RoundedRect, Shape};
use serde_json::json;
use std::cell::Cell;
use std::fmt;
use std::rc::Rc;
use std::sync::Arc;

/// The hammer, bell and Telegram stay level with the other signs. Their counts grow to the right.
#[derive(Debug, PartialEq)]
pub struct NumberedIcon {
    pub muted: bool,
    pub icon: String,
    pub number: String,
}

impl NumberedIcon {
    pub(crate) fn width(digits: usize, cx: &ViewCx) -> f32 {
        let sizes = &cx.look().size.taskbar;
        // Allow half a line per digit, with round ends even for a single digit.
        let line = cx.look().text(Type::Unread).line;
        let badge = (digits as f32 * line / 2.0 + 2.0 * sizes.badge_padding).max(line);
        cx.look().size.icon_small + badge + sizes.tray_gap / 2.0
    }

    pub fn view(self, cx: &ViewCx) -> (View, f32) {
        let sizes = &cx.look().size.taskbar;
        let width = Self::width(self.number.len(), cx);
        let drawing = View::of("", Role::None, self)
            .size(width, sizes.button)
            .rigid();
        (drawing, width)
    }
}

impl Control for NumberedIcon {
    fn draw(&self, cx: &mut DrawCx) {
        let area = cx.rect();
        let sizes = &cx.look.size.taskbar;
        let icon = cx.look.size.icon_small;
        let side = cx.px(icon);
        let top = middle(area.height, side, cx.scale());
        let place = Rect::new(area.x + cx.px(sizes.tray_gap), area.y + top, side, side);
        cx.icon(&self.icon, icon, Default::default(), place);
        let text = cx.lay_out_as(&TextSpec::new(self.number.as_str(), Type::Unread));
        let height = cx.px(cx.look.text(Type::Unread).line);
        let width = (text.size().width + 2 * cx.px(sizes.badge_padding)).max(height);
        let left = (place.right() - cx.px(sizes.tray_gap)).min(area.right() - width);
        let badge = Rect::new(
            left,
            area.bottom() - cx.px(sizes.badge_bottom) - height,
            width,
            height,
        );
        let shape = RoundedRect::new(
            badge.x.into(),
            badge.y.into(),
            badge.right().into(),
            badge.bottom().into(),
            f64::from(height) / 2.0,
        );
        let fill = if self.muted || self.number == "0" {
            Paint::Dark
        } else {
            Paint::Unread
        };
        cx.shape(shape.to_path(0.1), cx.color(fill));
        let at = Point::new(badge.centered(text.size()).x, cx.middle(badge, &text));
        cx.text_in(&text, at, cx.color(Paint::Light));
    }
}

/// What a [`Knob`] tells the app when its menu is about to open, so that it can be up to date.
pub const OPENS: &str = "opens";
/// What it tells when its menu has closed, before a line that was chosen in it.
pub const CLOSED: &str = "closed";
/// What it tells for the middle button, and for the right one where the app does something of its own.
pub const SECONDARY: &str = "secondary";
pub const RIGHT: &str = "right";
/// Position among the shortcuts on this display, and the two possible edges for the insertion mark.
#[derive(Debug, Clone, PartialEq)]
pub struct Pin {
    pub index: usize,
    pub shown: usize,
    pub mark: Option<usize>,
}

#[derive(Default)]
struct Hold {
    at: Option<Point>,
    dragging: bool,
}

impl Pin {
    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        let area = cx.rect();
        let threshold = cx.px(cx.look().size.taskbar.button_gap);
        let hold = cx.state::<Hold>();
        match *input {
            Input::Press {
                button: MouseButton::Left,
                at,
                ..
            } => {
                *hold = Hold {
                    at: Some(at),
                    dragging: false,
                };
                true
            }
            Input::Lost => {
                *hold = Hold::default();
                cx.tell(What::Custom(json!({"insertion":null})));
                true
            }
            Input::Move { at }
            | Input::Release {
                button: MouseButton::Left,
                at,
                ..
            } => {
                let Some(start) = hold.at else { return false };
                let done = matches!(input, Input::Release { .. });
                hold.dragging |= (start.x - at.x).abs().max((start.y - at.y).abs()) > threshold;
                let dragging = hold.dragging;
                if done {
                    *hold = Hold::default();
                }
                if !dragging {
                    return !done;
                }
                let x = self.index as i32 * area.width + at.x;
                let inside = (0..area.height).contains(&at.y)
                    && (0..=self.shown as i32 * area.width).contains(&x);
                let edge = inside.then(|| ((x + area.width / 2) / area.width.max(1)) as usize);
                cx.tell(What::Custom(
                    json!({"insertion":edge, "release":done, "from":self.index}),
                ));
                true
            }
            _ => false,
        }
    }

    fn draw(&self, cx: &mut DrawCx) {
        let Some(edge) = self.mark else { return };
        let rect = cx.rect();
        let width = cx.px(2.);
        let x = if self.index == edge {
            rect.x
        } else if self.index + 1 == edge && edge == self.shown {
            rect.right() - width
        } else {
            return;
        };
        cx.fill(
            Rect::new(x, rect.y, width, rect.height),
            cx.color(Paint::Ink),
        );
    }
}

/// A part of the taskbar that opens a menu when it is pressed, or tells the app that it was clicked.
///
/// With one menu of the tray open, the pointer opens the others by moving to them, as in a menu bar.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Knob {
    /// Opens the app's menu for it, this far above, in logical pixels.
    pub menu: Option<f32>,
    /// Tells the app when the wheel turns over it.
    pub wheel: bool,
    /// Tells the app about the middle button.
    pub middle: bool,
    /// Tells the app about the right button. Otherwise that one opens the menu.
    pub right: bool,
    /// Behind the tray arrow, the arrow keys move from one sign to another.
    pub behind_arrow: bool,
    pub pin: Option<Pin>,
    /// Shows that it has the keyboard, however it got it. Usually only `Tab` makes that visible.
    pub by_key: bool,
    pub face: Option<Face>,
}

/// What is on a button: an icon and words, which move by a pixel while it is down.
#[derive(Debug, Clone, PartialEq)]
pub struct Face {
    pub icon: Drawing,
    pub words: String,
}

/// An icon of the look, or the picture of an app.
#[derive(Debug, Clone, PartialEq)]
pub enum Drawing {
    Icon(String),
    Picture(Arc<Picture>),
}

impl Knob {
    fn open(&self, above: f32, cx: &mut InputCx) {
        let gap = cx.px(above);
        let size = cx.rect().size();
        cx.tell(What::Custom(json!(OPENS)));
        // Below the bar the display ends, so it opens above.
        cx.open_own_menu(MenuPlace::Below(Rect::new(
            0,
            -gap,
            size.width,
            size.height + gap,
        )));
    }
}

impl Face {
    /// The words, from `left` on.
    fn draw(&self, left: f32, right: f32, cx: &mut DrawCx) {
        let down = cx.mood().pressed || cx.mood().selected;
        let by = if down { cx.px(1.0) } else { 0 };
        let rect = cx.rect().translate(by, by);
        let side = cx.look.size.taskbar.icon;
        let (gap, padding) = (cx.look.size.taskbar.start_gap, cx.px(left));
        let place = Rect::new(rect.x + padding, rect.y, cx.px(side), rect.height);
        match &self.icon {
            Drawing::Icon(name) => cx.icon(name, side, IconState::default(), place),
            Drawing::Picture(picture) => {
                let (wide, high) = (picture.width.max(1) as f32, picture.height.max(1) as f32);
                let by = cx.px(side) as f32 / wide.max(high);
                let size = Size::new((wide * by).round() as i32, (high * by).round() as i32);
                cx.picture(picture.clone(), place.centered(size));
            }
        }
        let x = place.right() + cx.px(gap);
        let mut spec = TextSpec::new(self.words.as_str(), cx.text_style());
        spec.overflow = Overflow::Ellipsis;
        let room = cx.rect().right() - cx.px(right) - (x - by);
        let words = cx.lay_out_as(&spec.within(room));
        if words.is_cut() && words.letters() < 4 {
            return;
        }
        let y = cx.middle(rect, &words);
        cx.text(&words, Point::new(x, y));
    }
}

impl Control for Knob {
    fn measure(&self, _: &View, _: Space, cx: &mut MeasureCx) -> Size {
        let Some(face) = &self.face else {
            return Size::ZERO;
        };
        let sizes = &cx.look.size.taskbar;
        // One after the other, as they are drawn. Rounded together, a pixel can be missing, and the words are cut off.
        let [left, right] = sizes.start_padding;
        let around: i32 = [left, sizes.icon, sizes.start_gap, right]
            .into_iter()
            .map(|part| cx.px(part))
            .sum();
        let words = cx.text(&TextSpec::new(face.words.as_str(), cx.text_style()));
        let words = words.size();
        Size::new(around + words.width, words.height)
    }

    /// The taskbar ends at the edge of the display, so the ring has to be inside.
    fn has_focus_ring(&self) -> bool {
        false
    }

    fn always_shows_focus(&self) -> bool {
        self.by_key
    }

    fn draw(&self, cx: &mut DrawCx) {
        if let Some(face) = &self.face {
            let [left, right] = cx.look.size.taskbar.start_padding;
            face.draw(left, right, cx);
        }
    }

    fn draw_over(&self, cx: &mut DrawCx) {
        if let Some(pin) = &self.pin {
            pin.draw(cx);
        }
        if cx.mood().shows_focus {
            let inside = cx.rect().inset(cx.px(3.0));
            cx.focus_ring(Part::Focus, inside);
        }
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        if self.pin.as_ref().is_some_and(|pin| pin.input(input, cx)) {
            return true;
        }
        let open = cx.menu_open_at().map(str::to_owned);
        let own = open.as_deref() == Some(cx.id());
        match (input, self.menu) {
            (
                Input::Press {
                    button: MouseButton::Left,
                    ..
                },
                Some(above),
            ) => {
                if own {
                    cx.close_menus();
                } else {
                    self.open(above, cx);
                }
                true
            }
            (Input::Move { .. }, Some(above)) => {
                let other = open.is_some_and(|open| open.starts_with("tray."));
                if !own && other && cx.id().starts_with("tray.") {
                    self.open(above, cx);
                }
                true
            }
            (Input::MenuClosed, _) => {
                cx.tell(What::Custom(json!(CLOSED)));
                true
            }
            (Input::Key(press), _)
                if self.behind_arrow
                    && press.mods.is_none()
                    && matches!(press.key, Key::Left | Key::Right | Key::Up | Key::Down) =>
            {
                cx.tell(What::Key(press.clone()));
                true
            }
            (Input::Key(press), Some(above)) if press.uses() => {
                if !press.repeat {
                    self.open(above, cx);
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
            (
                Input::Press {
                    button: MouseButton::Right,
                    ..
                },
                _,
            ) if self.right => {
                cx.tell(What::Custom(json!(RIGHT)));
                true
            }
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

/// The x that closes something, in the color of the text beside it.
#[derive(Debug, Clone, PartialEq)]
pub struct Cross;

impl Control for Cross {
    fn draw(&self, cx: &mut DrawCx) {
        let (place, ink) = (cx.rect(), cx.ink());
        cx.small_cross(place, ink);
    }
}

/// A sign of the design in the color of the text beside it: a tick or a dot.
#[derive(Debug, Clone, PartialEq)]
pub struct Mark(pub signs::Sign);

impl Control for Mark {
    fn measure(&self, _: &View, _: Space, cx: &mut MeasureCx) -> Size {
        let (width, height) = signs::size(self.0);
        Size::new(cx.px(width), cx.px(height))
    }

    fn draw(&self, cx: &mut DrawCx) {
        let (at, ink) = (cx.inner().origin(), cx.ink());
        cx.pixels(self.0, at, ink);
    }
}

/// How far something is, over the lower edge of a sign.
#[derive(Debug, Clone, PartialEq)]
pub struct Progress(pub u8);

impl Control for Progress {
    fn draw(&self, cx: &mut DrawCx) {
        let (rect, one) = (cx.rect(), cx.px(1.0));
        let (dark, free, done) = (
            cx.color(Paint::Dark),
            cx.color(Paint::Light),
            cx.color(Paint::Select),
        );
        let inside = rect.inset(one);
        let wide = (inside.width * i32::from(self.0.min(100)) + 50) / 100;
        cx.fill(rect, dark);
        cx.fill(inside, free);
        cx.fill(Rect::new(inside.x, inside.y, wide, inside.height), done);
    }
}

/// Tells how far the middle of a sign is from the right edge of the bar, so that a balloon can point there.
#[derive(Clone)]
pub struct Place {
    tell: Rc<dyn Fn(f32)>,
    told: Rc<Cell<f32>>,
    /// How wide the bar is.
    width: f32,
}

impl Place {
    pub fn new(tell: impl Fn(f32) + 'static) -> Place {
        Place {
            tell: Rc::new(tell),
            told: Rc::default(),
            width: 0.0,
        }
    }

    /// For a bar of this width.
    pub fn within(&self, width: f32) -> Place {
        Place {
            width,
            ..self.clone()
        }
    }
}

impl fmt::Debug for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Place({})", self.told.get())
    }
}

impl PartialEq for Place {
    fn eq(&self, other: &Place) -> bool {
        self.width == other.width
    }
}

impl Control for Place {
    fn draw(&self, cx: &mut DrawCx) {
        let rect = cx.rect();
        let middle = (rect.x as f32 + rect.width as f32 / 2.0) / cx.scale();
        let from_right = self.width - middle;
        if self.told.replace(from_right) != from_right {
            (self.tell)(from_right);
        }
    }
}
