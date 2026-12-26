//! What is in the title of a window, and where: the icon, the words and the buttons.

use doma_look::Picture;
use doma_toolkit::{Op, Point, Rect, Size, TextSpec, px};
use std::sync::Arc;

use super::{Inks, pen::Pen, signs};
use crate::wm;

/// The title itself, and the line of the frame below it.
pub(super) const TITLE: i32 = 18;
pub(super) const BELOW: i32 = 1;
/// The icon, and the room before and after it.
const ICON: i32 = 16;
const ICON_TOP: i32 = 1;
const BEFORE: i32 = 2;
const AFTER: i32 = 3;
/// Without an icon, the words begin here.
const WORDS: i32 = 4;
/// From the top of the title to the line on which the letters stand.
const BASELINE: i32 = 13;
/// A button, and the room above it, beside it and before the one that closes.
const BUTTON: (i32, i32) = (16, 14);
const EDGE: i32 = 2;
/// Between the words and the buttons.
const FREE: i32 = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Button {
    Minimize,
    /// Goes back again when the window is maximized.
    Maximize,
    Close,
}

/// Which buttons a window has, and what they can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Buttons {
    /// A dialog can only be closed.
    pub dialog: bool,
    pub maximized: bool,
    /// Its size is always the same, so maximizing is off.
    pub fixed: bool,
}

impl Buttons {
    /// The buttons from left to right, and how far the left edge of each is from the right end of the title.
    pub fn all(self) -> &'static [(Button, i32)] {
        const CLOSE: i32 = EDGE + BUTTON.0;
        const MAXIMIZE: i32 = CLOSE + EDGE + BUTTON.0;
        const ALL: [(Button, i32); 3] = [
            (Button::Minimize, MAXIMIZE + BUTTON.0),
            (Button::Maximize, MAXIMIZE),
            (Button::Close, CLOSE),
        ];
        if self.dialog { &ALL[2..] } else { &ALL }
    }

    /// How much of the right end of the title they take.
    pub fn width(self) -> i32 {
        self.all()[0].1
    }

    pub fn is_off(self, button: Button) -> bool {
        button == Button::Maximize && self.fixed
    }

    /// Where a button is in a title of this width.
    pub fn area(self, button: Button, width: i32) -> Option<wm::Rect> {
        let (_, from_right) = self.all().iter().find(|(other, _)| *other == button)?;
        Some(wm::Rect::new(width - from_right, EDGE, BUTTON.0, BUTTON.1))
    }

    /// The button at a place in a title of this width.
    pub fn at(self, width: i32, at: wm::Point) -> Option<Button> {
        let all = self.all().iter().map(|(button, _)| *button);
        all.into_iter().find(|button| {
            let area = self.area(*button, width);
            area.is_some_and(|area| area.contains(at))
        })
    }

    /// All of them on a clear ground, as wide as [`Buttons::width`] and as high as the title.
    pub fn draw(self, pressed: Option<Button>, inks: &Inks, scale: f32) -> (Size, Vec<Op>) {
        let whole = self.width();
        let edge = |logical: i32| (logical as f32 * scale).round() as i32;
        let mut ops = Vec::new();
        for (button, from_right) in self.all() {
            let left = whole - from_right;
            let area = Rect::from_edges(
                edge(left),
                edge(EDGE),
                edge(left + BUTTON.0),
                edge(EDGE + BUTTON.1),
            );
            let down = pressed == Some(*button);
            let line = px(1.0, scale);
            inks.button(area, line, down, &mut ops);
            let sign = match button {
                Button::Minimize => signs::MINIMIZE,
                Button::Maximize if self.maximized => signs::RESTORE,
                Button::Maximize => signs::MAXIMIZE,
                Button::Close => signs::CLOSE,
            };
            let moved = |by: i32| (area.x + by, area.y + by);
            if self.is_off(*button) {
                sign.draw(moved(line), scale, inks.light, &mut ops);
                sign.draw(moved(0), scale, inks.shadow, &mut ops);
            } else {
                let by = if down { line } else { 0 };
                sign.draw(moved(by), scale, inks.sign, &mut ops);
            }
        }
        (Size::new(edge(whole), edge(TITLE)), ops)
    }
}

/// Where the icon is in a title.
pub(super) fn icon_area() -> wm::Rect {
    wm::Rect::new(BEFORE, ICON_TOP, ICON, ICON)
}

/// What the words and the ground of a title depend on.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Title {
    pub text: Arc<str>,
    pub icon: Option<Arc<Picture>>,
    pub front: bool,
    pub preview: bool,
    /// In logical pixels.
    pub width: i32,
    pub buttons: i32,
}

/// The size of an icon on a screen of this scale.
pub(super) fn icon_size(scale: f32) -> i32 {
    px(ICON as f32, scale)
}

impl Title {
    /// The whole title without its buttons, and the line below it. `width` is in pixels of the screen.
    pub fn draw(&self, width: i32, inks: &Inks, scale: f32, pen: &mut Pen) -> Vec<Op> {
        let edge = |logical: i32| (logical as f32 * scale).round() as i32;
        let height = px(TITLE as f32, scale);
        let (ground, ink) = inks.title(self.front, self.preview);
        let mut ops = vec![
            Op::Shade {
                rect: Rect::new(0, 0, width, height),
                fill: ground,
            },
            Op::Fill {
                rect: Rect::new(0, height, width, px(BELOW as f32, scale)),
                color: inks.face,
            },
        ];
        let end = width - edge(self.buttons + FREE);
        let mut start = edge(WORDS);
        if let Some(icon) = &self.icon {
            let size = icon_size(scale);
            let left = edge(BEFORE);
            if left + size <= end + edge(FREE) {
                ops.push(Op::Picture {
                    picture: icon.clone(),
                    rect: Rect::new(left, (height - size) / 2, size, size),
                    opacity: 1.0,
                });
            }
            start = edge(BEFORE + ICON + AFTER);
        }
        if end > start {
            let words = TextSpec::new(self.text.clone(), inks.words(self.front));
            let text = pen.text(&words.within(end - start), scale);
            ops.push(Op::Text {
                at: Point::new(start, edge(BASELINE) - text.baseline()),
                text,
                ink,
                tones: Vec::new(),
            });
        }
        ops
    }
}

