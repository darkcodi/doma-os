//! One tab as a picture.

use std::sync::Arc;

use doma_look::{Color, Fill, Look, Part, Picture, Sides, State, Surface, Type};
use doma_toolkit::{Op, Point, Rect, Size, TextSpec, px, surface};

use super::{
    pen::Pen,
    row::{Knob, Place},
};

/// Everything that the picture of a tab depends on.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Shape {
    pub title: Arc<str>,
    pub width: i32,
    /// How wide the title may be, if it doesn't fit.
    pub cut: Option<i32>,
    pub front: bool,
    pub active: bool,
    /// A window is held over these tabs.
    pub target: bool,
    /// Everything in the window will be cleared.
    pub temporary: bool,
    pub zoom: bool,
    /// The button under the pointer, and whether it is held down.
    pub hot: Option<(Knob, bool)>,
}

impl Shape {
    fn surface<'a>(&self, look: &'a Look) -> std::borrow::Cow<'a, Surface> {
        let part = match (self.front, self.active) {
            _ if self.target => Part::TabTarget,
            (true, true) => Part::TabFront,
            (true, false) => Part::Tab,
            (false, true) => Part::TabBehindFront,
            (false, false) => Part::TabBehind,
        };
        let surface = look.surface(part, State::Rest);
        if !self.target {
            return std::borrow::Cow::Borrowed(surface);
        }
        // Below, a tab in front opens into its frame, and one behind it ends at the line of the frame.
        let mut surface = surface.clone();
        surface.border.bottom = match (self.front, &surface.fill) {
            (true, Fill::Solid(color)) => Some(*color),
            _ => surface.border.top,
        };
        std::borrow::Cow::Owned(surface)
    }

    /// How far the picture reaches out of the tab on all sides.
    pub fn margin(&self, look: &Look, scale: f32) -> i32 {
        let rings = &self.surface(look).ring;
        let widest = |most: i32, ring: &doma_look::Ring| most.max(px(ring.width + ring.gap, scale));
        rings.iter().fold(0, widest)
    }

    /// `size` is the tab itself in pixels.
    pub fn draw(
        &self,
        place: &Place,
        size: Size,
        look: &Look,
        scale: f32,
        pen: &mut Pen,
    ) -> Vec<Op> {
        let margin = self.margin(look, scale);
        let tab = Rect::from_size(size).translate(margin, margin);
        let ground = self.surface(look);
        let mut ops = Vec::new();
        surface(&ground, tab, scale, &mut ops);
        let line = px(look.size.window.border, scale);
        if self.temporary && self.front {
            // Inside the lines that make the tab stand out, and down to the frame.
            let hatched = tab.inset_by(2 * line, 2 * line, 2 * line, line);
            let hatching = look.surface(Part::TabTemporary, State::Rest);
            surface(hatching, hatched, scale, &mut ops);
        }

        let mut spec = TextSpec::new(self.title.clone(), Type::Tab);
        // The design rounds before it is scaled. Half a pixel goes down and to the right.
        let pixel = |logical: f32| ((logical + 0.5).floor() * scale).round() as i32;
        if let Some(width) = self.cut {
            spec = spec.within(pixel(width as f32 - 1.0));
        }
        let text = pen.text(&spec, look, scale);
        let style = look.text(Type::Tab);
        // The line of the text, and in it the letters, stand where a browser puts them.
        let first = text
            .parley()
            .lines()
            .next()
            .and_then(|line| line.runs().next());
        let stands = first.map(|run| {
            let (metrics, size) = (run.font_metrics(), style.size * scale);
            style.baseline(metrics.ascent / size, metrics.descent / size, scale) as i32
        });
        let baseline = stands.unwrap_or_default() - text.baseline();
        ops.push(Op::Text {
            text,
            at: Point::new(
                tab.x + pixel(place.title.0 as f32),
                tab.y + pixel(place.middle(style.line, look)) + baseline,
            ),
            ink: ground.ink,
            tones: Vec::new(),
        });

        for knob in [Knob::Close, Knob::Zoom] {
            let Some((x, y, width, height)) = place.knob(knob, look) else {
                continue;
            };
            let state = match self.hot {
                Some((hot, down)) if hot == knob => {
                    if down {
                        State::Pressed
                    } else {
                        State::Hover
                    }
                }
                _ => State::Rest,
            };
            let part = if self.front && self.active && !self.target {
                Part::TabBoxFront
            } else {
                Part::TabBox
            };
            let look_of_box = look.surface(part, state);
            let size = Size::new(px(width, scale), px(height, scale));
            let ops_of_box = match knob {
                Knob::Close => close(look_of_box, size, scale),
                Knob::Zoom => zoom(look_of_box, size, look, scale),
            };
            // Drawn by itself first: behind the front tab, the whole button is a little see-through.
            let picture: Arc<Picture> = Arc::new(pen.draw(size, ops_of_box));
            let corner = Point::new(tab.x + pixel(x), tab.y + pixel(y));
            ops.push(Op::Picture {
                picture,
                rect: Rect::from_size(size).translate(corner.x, corner.y),
                opacity: if self.front {
                    1.0
                } else {
                    look.size.tab.box_behind
                },
            });
        }
        ops
    }
}

fn close(look: &Surface, size: Size, scale: f32) -> Vec<Op> {
    let mut ops = Vec::new();
    surface(look, Rect::from_size(size), scale, &mut ops);
    ops
}

/// Two small windows, one over the other. They are too small for a light line inside.
fn zoom(look_of_box: &Surface, size: Size, look: &Look, scale: f32) -> Vec<Op> {
    let mut plain = look_of_box.clone();
    plain.inner = Sides::all(Color::TRANSPARENT);
    let sized = |[width, height]: [f32; 2]| Size::new(px(width, scale), px(height, scale));
    let (back, front) = (
        sized(look.size.tab.zoom_back),
        sized(look.size.tab.zoom_front),
    );
    let at_the_end = Point::new(size.width - back.width, size.height - back.height);
    let mut ops = Vec::new();
    let behind = Rect::from_size(back).translate(at_the_end.x, at_the_end.y);
    surface(&plain, behind, scale, &mut ops);
    surface(&plain, Rect::from_size(front), scale, &mut ops);
    ops
}

/// The dots of the resize corner on the striped frame of a preview: white, as the ones on grey would vanish there.
pub(super) fn brighter(mut picture: Picture) -> Picture {
    for pixel in picture.pixels.iter_mut() {
        let alpha = pixel[3];
        for part in &mut pixel[..3] {
            *part = part.saturating_mul(3).min(alpha);
        }
    }
    picture
}
