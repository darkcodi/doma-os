//! A frozen display while selecting, or a picture with marks in the editor. The pointer
//! stays relative to the display where the drag started, even when it leaves that display.
use crate::{capture::bounds, marks::Mark};
use doma_toolkit::*;
use serde_json::json;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub struct Board {
    pub picture: Arc<Picture>,
    pub marks: Vec<Arc<Mark>>,
    pub selection: Option<(Rect, Rect)>,
    pub actual: bool,
}

pub fn fit(room: Rect, whole: Rect, actual: bool) -> (Rect, f64) {
    let scale = if actual {
        1.
    } else {
        (f64::from(room.width) / f64::from(whole.width))
            .min(f64::from(room.height) / f64::from(whole.height))
            .min(1.)
    };
    let length = |n| (f64::from(n) * scale).round().max(1.) as i32;
    (
        room.centered(Size::new(length(whole.width), length(whole.height))),
        scale,
    )
}

impl Control for Board {
    fn draw(&self, c: &mut DrawCx) {
        let room = c.rect();
        if let Some((part, selection)) = self.selection {
            c.picture(self.picture.clone(), room);
            selection_marks(c, part, selection);
        } else {
            c.fill(room, c.color(Paint::Doc));
            let (picture, scale) = fit(room, bounds(&self.picture), self.actual);
            c.clip(room.intersect(picture));
            c.picture(self.picture.clone(), picture);
            for mark in &self.marks {
                mark.draw(picture.origin(), scale, |op| c.push(op));
            }
        }
    }
    fn interactive(&self) -> bool {
        true
    }
    fn cursor(&self) -> Cursor {
        Cursor::Cross
    }
    fn input(&self, i: &Input, c: &mut InputCx) -> bool {
        let (phase, at) = match i {
            Input::Press {
                button: MouseButton::Left,
                at,
                ..
            } => {
                *c.state::<bool>() = true;
                ("start", at)
            }
            Input::Move { at } if *c.state::<bool>() => ("move", at),
            Input::Release {
                button: MouseButton::Left,
                at,
                ..
            } if *c.state::<bool>() => {
                *c.state::<bool>() = false;
                ("end", at)
            }
            Input::Lost => {
                *c.state::<bool>() = false;
                return false;
            }
            _ => return false,
        };
        let room = Rect::from_size(c.rect().size());
        let (p, radius) = if let Some((part, _)) = self.selection {
            let project = |n: i32, larger: i32, smaller: i32| {
                (f64::from(n) * f64::from(larger) / f64::from(smaller.max(1))).round() as i32
            };
            (
                part.origin().offset(
                    project(at.x, part.width, room.width),
                    project(at.y, part.height, room.height),
                ),
                project(c.px(6.), part.width, room.width).max(2),
            )
        } else {
            let whole = bounds(&self.picture);
            let (picture, scale) = fit(room, whole, self.actual);
            if phase == "start" && !picture.contains(*at) {
                *c.state::<bool>() = false;
                return false;
            }
            let back = |n: i32, limit: i32| ((f64::from(n) / scale) as i32).clamp(0, limit - 1);
            (
                Point::new(
                    back(at.x - picture.x, whole.width),
                    back(at.y - picture.y, whole.height),
                ),
                0,
            )
        };
        c.tell(What::Custom(json!([phase, p.x, p.y, radius])));
        true
    }
}

fn selection_marks(c: &mut DrawCx, part: Rect, selection: Rect) {
    let r = c.rect();
    let x = |n| {
        r.x + (f64::from(n - part.x) * f64::from(r.width) / f64::from(part.width)).round() as i32
    };
    let y = |n| {
        r.y + (f64::from(n - part.y) * f64::from(r.height) / f64::from(part.height)).round() as i32
    };
    let box_ = Rect::from_edges(
        x(selection.x),
        y(selection.y),
        x(selection.right()),
        y(selection.bottom()),
    );
    let dark = c.color(Paint::Ink).faded(0.48);
    let chosen = box_.intersect(r);
    if chosen.is_empty() {
        c.fill(r, dark);
    } else {
        for shade in [
            Rect::from_edges(r.x, r.y, r.right(), chosen.y),
            Rect::from_edges(r.x, chosen.bottom(), r.right(), r.bottom()),
            Rect::from_edges(r.x, chosen.y, chosen.x, chosen.bottom()),
            Rect::from_edges(chosen.right(), chosen.y, r.right(), chosen.bottom()),
        ] {
            if !shade.is_empty() {
                c.fill(shade, dark);
            }
        }
        let color = c.color(Paint::Select);
        let w = c.px(2.);
        c.push(Op::Outline {
            rect: box_.inset(-w),
            width: w,
            radius: 0.,
            color,
        });
        let d = c.px(4.);
        for (i, xx) in [box_.x, box_.x + box_.width / 2, box_.right()]
            .into_iter()
            .enumerate()
        {
            for (j, yy) in [box_.y, box_.y + box_.height / 2, box_.bottom()]
                .into_iter()
                .enumerate()
            {
                if i == 1 && j == 1 {
                    continue;
                }
                let square = Rect::new(xx - d, yy - d, 2 * d, 2 * d);
                c.fill(square, color);
                c.fill(square.inset(w), c.color(Paint::Doc));
            }
        }
    }
    let note = if selection.is_empty() {
        "Drag to select an area.   Esc to cancel.".into()
    } else {
        format!(
            "{} × {} pixels     Drag an edge to adjust.   Enter to capture.   Esc to cancel.",
            selection.width, selection.height
        )
    };
    let gap = c.px(9.);
    let label = c.lay_out_as(&TextSpec::new(note, Type::Body).wrapped((r.width - 2 * gap).max(1)));
    let size = label.size();
    let height = size.height + 2 * gap;
    let left = box_
        .x
        .clamp(r.x, (r.right() - size.width - 2 * gap).max(r.x));
    let top = if !chosen.is_empty() && chosen.bottom() + gap + height < r.bottom() {
        chosen.bottom() + gap
    } else {
        (chosen.y - gap - height).max(r.y + gap)
    };
    let panel = Rect::new(left, top, size.width + 2 * gap, height);
    c.surface(Part::Window, panel);
    c.text(&label, panel.origin().offset(gap, gap));
}

/// For an edge, keep both ends of the perpendicular axis. For a corner, only its opposite stays fixed.
#[derive(Clone, Copy, Debug)]
pub struct Drag {
    x: Option<i32>,
    y: Option<i32>,
    before: Rect,
}
impl Drag {
    pub fn start(p: Point, r: Rect, radius: i32) -> Self {
        let anchor = |n: i32, a: i32, b: i32| {
            if (n - a).abs() <= radius {
                Some(b)
            } else if (n - b).abs() <= radius {
                Some(a)
            } else {
                None
            }
        };
        let (x, y) = (anchor(p.x, r.x, r.right()), anchor(p.y, r.y, r.bottom()));
        if !r.is_empty() && r.inset(-radius).contains(p) && (x.is_some() || y.is_some()) {
            Self { x, y, before: r }
        } else {
            Self {
                x: Some(p.x),
                y: Some(p.y),
                before: r,
            }
        }
    }
    pub fn to(self, p: Point, whole: Rect) -> Rect {
        let mut r = self.before;
        if let Some(x) = self.x {
            r.x = x.min(p.x);
            r.width = (p.x - x).abs();
        }
        if let Some(y) = self.y {
            r.y = y.min(p.y);
            r.height = (p.y - y).abs();
        }
        r.intersect(whole)
    }
}
