//! What is in the title of a window, and where: the icon, the words and the buttons.

use doma_look::{Paint, Part, Picture, State};
use doma_toolkit::{Op, Point, Rect, Size, TextSpec, px, surface};
use std::sync::Arc;

use super::{
    pen::Pen,
    signs,
    style::{Sizes, Style},
};
use crate::wm;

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
    pub fn all(self, size: &Sizes) -> impl Iterator<Item = (Button, i32)> + use<> {
        let close = size.button_right + size.button.0;
        let maximize = close + size.button_gap + size.button.0;
        let all = [
            (Button::Minimize, maximize + size.button.0),
            (Button::Maximize, maximize),
            (Button::Close, close),
        ];
        all.into_iter().skip(if self.dialog { 2 } else { 0 })
    }

    /// How much of the right end of the title they take.
    pub fn width(self, size: &Sizes) -> i32 {
        self.all(size).map(|(_, left)| left).max().unwrap_or(0)
    }

    pub fn is_off(self, button: Button) -> bool {
        button == Button::Maximize && self.fixed
    }

    /// Where a button is in a title of this width.
    pub fn area(self, button: Button, width: i32, size: &Sizes) -> Option<wm::Rect> {
        let (_, from_right) = self.all(size).find(|(other, _)| *other == button)?;
        let (across, down) = size.button;
        let left = width - from_right;
        Some(wm::Rect::new(left, size.button_top, across, down))
    }

    /// The button at a place in a title of this width.
    pub fn at(self, width: i32, at: wm::Point, size: &Sizes) -> Option<Button> {
        let mut all = self.all(size).map(|(button, _)| button);
        all.find(|button| {
            let area = self.area(*button, width, size);
            area.is_some_and(|area| area.contains(at))
        })
    }

    /// All of them on a clear ground, as wide as [`Buttons::width`] and as high as the title.
    pub fn draw(self, pressed: Option<Button>, style: &Style, scale: f32) -> (Size, Vec<Op>) {
        let size = &style.size;
        let whole = self.width(size);
        let edge = |logical: i32| (logical as f32 * scale).round() as i32;
        let mut ops = Vec::new();
        for (button, from_right) in self.all(size) {
            let left = whole - from_right;
            let area = Rect::from_edges(
                edge(left),
                edge(size.button_top),
                edge(left + size.button.0),
                edge(size.button_top + size.button.1),
            );
            let down = pressed == Some(button);
            let line = px(1.0, scale);
            let state = if down { State::Pressed } else { State::Rest };
            let ground = style.look.surface(Part::TitleButton, state);
            surface(ground, area, scale, &mut ops);
            let sign = match button {
                Button::Minimize => signs::MINIMIZE,
                Button::Maximize if self.maximized => signs::RESTORE,
                Button::Maximize => signs::MAXIMIZE,
                Button::Close => signs::CLOSE,
            };
            let moved = |by: i32| (area.x + by, area.y + by);
            if self.is_off(button) {
                sign.draw(moved(line), scale, style.color(Paint::Light), &mut ops);
                sign.draw(moved(0), scale, style.color(Paint::InkOff), &mut ops);
            } else {
                let by = if down { line } else { 0 };
                sign.draw(moved(by), scale, style.color(Paint::Mark), &mut ops);
            }
        }
        (Size::new(edge(whole), edge(size.title)), ops)
    }
}

/// Where the icon is in a title.
pub(super) fn icon_area(size: &Sizes) -> wm::Rect {
    let icon = size.icon;
    wm::Rect::new(size.left, (size.title - icon) / 2, icon, icon)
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

impl Title {
    /// The whole title without its buttons, and the line below it. `width` is in pixels of the screen.
    pub fn draw(&self, width: i32, style: &Style, scale: f32, pen: &mut Pen) -> Vec<Op> {
        let size = &style.size;
        let edge = |logical: i32| (logical as f32 * scale).round() as i32;
        let height = px(size.title as f32, scale);
        let ground = style.title(self.front, self.preview);
        let mut ops = Vec::new();
        surface(ground, Rect::new(0, 0, width, height), scale, &mut ops);
        ops.push(Op::Fill {
            rect: Rect::new(0, height, width, px(size.below as f32, scale)),
            color: style.color(Paint::Face),
        });
        let end = width - edge(self.buttons + size.free);
        // Without an icon, the words have as much room again before them.
        let mut start = edge(2 * size.left);
        if let Some(icon) = &self.icon {
            let (side, left) = (icon.width as i32, edge(size.left));
            if left + side <= end + edge(size.free) {
                ops.push(Op::Picture {
                    picture: icon.clone(),
                    rect: Rect::new(left, (height - side) / 2, side, side),
                    opacity: 1.0,
                });
            }
            start = edge(size.left + size.icon + size.gap);
        }
        if end > start {
            let words = TextSpec::new(self.text.clone(), ground.text);
            let text = pen.text(&words.within(end - start), scale);
            ops.push(Op::Text {
                at: Point::new(start, (height - text.size().height).div_euclid(2)),
                text,
                ink: ground.ink,
                tones: Vec::new(),
            });
        }
        ops
    }
}
