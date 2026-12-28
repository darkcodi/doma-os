//! The drawings of Mouse Properties, from `assets/mouse`.
//!
//! A part of a drawing that doesn't always show stands between a comment with its name and `<!--end-->`.

use doma_toolkit::{Control, DrawCx, Picture, Size, View};
use std::rc::Rc;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drawing {
    /// With the button in blue that chooses.
    Mouse {
        left_handed: bool,
    },
    File,
    Houses {
        lit: bool,
    },
    Pointer,
    /// A pointer in a hurry.
    Fast,
    /// With the corner that is the right button, if it is one.
    Touchpad {
        corner: bool,
    },
    /// With the middle button in blue, if it scrolls.
    TrackPoint {
        middle: bool,
    },
}

impl Drawing {
    fn svg(self) -> String {
        let (all, shown) = match self {
            Drawing::Mouse { left_handed: false } => {
                (include_str!("../../../assets/mouse/mouse.svg"), "left")
            }
            Drawing::Mouse { left_handed: true } => {
                (include_str!("../../../assets/mouse/mouse.svg"), "right")
            }
            Drawing::File => (include_str!("../../../assets/mouse/file.svg"), ""),
            Drawing::Houses { lit } => (
                include_str!("../../../assets/mouse/houses.svg"),
                if lit { "lights" } else { "" },
            ),
            Drawing::Pointer => (include_str!("../../../assets/mouse/pointer.svg"), ""),
            Drawing::Fast => (include_str!("../../../assets/mouse/fast.svg"), ""),
            Drawing::Touchpad { corner } => (
                include_str!("../../../assets/mouse/touchpad.svg"),
                if corner { "corner" } else { "" },
            ),
            Drawing::TrackPoint { middle } => (
                include_str!("../../../assets/mouse/trackpoint.svg"),
                if middle { "middle" } else { "" },
            ),
        };
        with(all, shown)
    }
}

/// The drawing with this one of the parts that don't always show.
fn with(all: &str, shown: &str) -> String {
    let mut svg = String::with_capacity(all.len());
    let mut rest = all;
    while let Some((before, from)) = rest.split_once("<!--") {
        svg.push_str(before);
        let Some((name, from)) = from.split_once("-->") else {
            break;
        };
        let (part, after) = from.split_once("<!--end-->").unwrap_or((from, ""));
        if name == shown {
            svg.push_str(part);
        }
        rest = after;
    }
    svg.push_str(rest);
    svg
}

/// The picture, as long as its size stays the same.
#[derive(Default)]
struct Kept(Option<(Drawing, Size, Arc<Picture>)>);

impl Control for Drawing {
    fn draw(&self, cx: &mut DrawCx) {
        let place = cx.rect();
        let size = place.size();
        let kept = cx.state::<Kept>().0.take();
        let kept = kept.filter(|(drawing, at, _)| (*drawing, *at) == (*self, size));
        let picture = kept.map(|(.., picture)| picture).or_else(|| {
            Picture::from_svg(
                &self.svg(),
                size.width.max(1) as u32,
                size.height.max(1) as u32,
            )
            .map(Arc::new)
        });
        if let Some(picture) = picture {
            cx.state::<Kept>().0 = Some((*self, size, picture.clone()));
            cx.picture(picture, place);
        }
    }
}

/// What it shows is also said in words beside it.
pub fn drawn(drawing: Drawing, width: f32, height: f32) -> View {
    View {
        control: Some(Rc::new(drawing)),
        ..View::new()
    }
    .size(width, height)
    .rigid()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_drawing_can_be_drawn_and_its_parts_make_a_difference() {
        let size = |drawing: Drawing| Picture::from_svg(&drawing.svg(), 64, 64).expect("a picture");
        size(Drawing::File);
        size(Drawing::Pointer);
        size(Drawing::Fast);
        for [one, other] in [
            [true, false].map(|left_handed| Drawing::Mouse { left_handed }),
            [true, false].map(|lit| Drawing::Houses { lit }),
            [true, false].map(|corner| Drawing::Touchpad { corner }),
            [true, false].map(|middle| Drawing::TrackPoint { middle }),
        ] {
            assert_ne!(size(one).pixels, size(other).pixels, "{one:?}");
            assert!(!one.svg().contains("<!--"));
        }
    }
}
