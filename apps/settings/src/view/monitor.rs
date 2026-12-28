//! A small monitor with a picture on its glass, as in the Display Properties of Windows 2000.

use doma_toolkit::{Align, Control, DrawCx, Kit, Len, Paint, Part, Rect, State, View, stack};
use std::rc::Rc;

/// The case around the glass, the part below it, and what it stands on.
const CASE: f32 = 10.0;
const CHIN: f32 = 18.0;
const FOOT: f32 = 13.0;

fn drawn(control: impl Control) -> View {
    View {
        control: Some(Rc::new(control)),
        ..View::new()
    }
}

/// A monitor that shows these, one over the other. `size` is that of the glass, which cuts off the rest.
pub fn monitor(id: &str, name: &str, shown: Vec<View>, [width, height]: [f32; 2]) -> View {
    let glass = stack(shown)
        .surface(Part::Preview)
        .clip()
        .size(width, height);
    drawn(Monitor)
        .child(glass.margins(CASE, CASE, 0.0, CASE).rigid())
        .size(width + 2.0 * CASE, height + CASE + CHIN + FOOT)
        .align_self(Align::Center)
        .rigid()
        .id(id)
        .role(Kit::Image)
        .name(name)
}

/// The taskbar at the bottom of a small desktop.
pub fn taskbar() -> View {
    drawn(SmallTaskbar)
        .height(6.0)
        .pinned(0.0, Len::Auto, 0.0, 0.0)
}

/// The case and the foot.
#[derive(Debug, PartialEq)]
struct Monitor;

impl Control for Monitor {
    fn draw(&self, cx: &mut DrawCx) {
        let (rect, line) = (cx.rect(), cx.px(1.0));
        let (foot, case) = (cx.px(FOOT), cx.px(CASE));
        let body = Rect::new(rect.x, rect.y, rect.width, rect.height - foot);
        let middle = rect.x + rect.width / 2;
        // From the back to the front: the plate, the neck, the case, and the edge of the glass.
        let (wide, high) = (cx.px(84.0), cx.px(7.0));
        let plate = Rect::new(middle - wide / 2, rect.bottom() - high, wide, high);
        cx.surface_as(Part::Button, State::Rest, plate);
        let neck = Rect::new(
            middle - cx.px(18.0),
            body.bottom() - line,
            cx.px(36.0),
            foot - high + 2 * line,
        );
        let (face, shadow) = (cx.color(Paint::Face), cx.color(Paint::Shadow));
        cx.fill(neck, shadow);
        cx.fill(neck.inset_by(line, 0, 3 * line, 0), face);
        cx.surface_as(Part::Button, State::Rest, body);
        let glass = Rect::from_edges(
            body.x + case - 2 * line,
            body.y + case - 2 * line,
            body.right() - case + 2 * line,
            body.bottom() - cx.px(CHIN) + 2 * line,
        );
        cx.surface_as(Part::Sunk, State::Rest, glass);
        // The button that switches it on, and its light.
        let button = Rect::new(
            body.right() - case - cx.px(8.0),
            body.bottom() - cx.px(11.0),
            cx.px(8.0),
            cx.px(5.0),
        );
        cx.surface_as(Part::Button, State::Rest, button);
        let light = Rect::new(button.x - cx.px(7.0), button.y + line, 3 * line, 2 * line);
        let yes = cx.color(Paint::Yes);
        cx.fill(light, yes);
    }
}

/// The bar at the bottom of the small screen, too small for more than its button and its signs.
#[derive(Debug, PartialEq)]
struct SmallTaskbar;

impl Control for SmallTaskbar {
    fn draw(&self, cx: &mut DrawCx) {
        let (rect, line) = (cx.rect(), cx.px(1.0));
        let (face, light, shadow) = (
            cx.color(Paint::Face),
            cx.color(Paint::Light),
            cx.color(Paint::Shadow),
        );
        cx.fill(rect, face);
        cx.fill(Rect::new(rect.x, rect.y, rect.width, line), light);
        let button = Rect::new(rect.x + line, rect.y + 2 * line, 11 * line, 3 * line);
        cx.fill(button, shadow);
        cx.fill(Rect::new(button.x, button.y, 10 * line, 2 * line), light);
        cx.fill(
            Rect::new(button.x + line, button.y + line, 9 * line, line),
            face,
        );
        let signs = Rect::new(
            rect.right() - 16 * line,
            rect.y + 2 * line,
            15 * line,
            3 * line,
        );
        cx.fill(signs, shadow);
        cx.fill(signs.inset_by(line, line, 0, 0), light);
        cx.fill(signs.inset_by(line, line, line, line), face);
    }
}
