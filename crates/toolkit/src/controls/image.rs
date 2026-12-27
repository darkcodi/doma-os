//! Icons, glyphs and pictures.

use std::sync::Arc;

use accesskit::Role as Kit;

use crate::{
    control::{Control, MeasureCx, Space},
    draw::DrawCx,
    geometry::{Rect, Size},
    look::{Color, IconState, Light, Look, Paint, Picture},
    style::Lay,
    view::View,
};

/// An icon of the look, by name.
#[derive(Debug, Clone, PartialEq)]
pub struct Icon {
    pub name: String,
    /// In logical pixels.
    pub size: f32,
    /// It is erased at the next restart: a small clock at the lower left says so.
    pub temporary: bool,
    /// Gets darker while it is selected, as in icon views. In lists the row shows the selection.
    pub dims: bool,
}

/// An icon, such as `icon("folder", 16.0)`.
#[track_caller]
pub fn icon(name: impl Into<String>, size: f32) -> View {
    icon_as(Icon {
        name: name.into(),
        size,
        temporary: false,
        dims: false,
    })
}

#[track_caller]
pub fn icon_as(icon: Icon) -> View {
    View::of("", crate::view::Role::None, icon)
}

/// The icon of a link: like that of what it leads to, with a small arrow at the lower left. If the clock is there, the arrow
/// is at the lower right.
#[track_caller]
pub fn link_icon(icon: Icon) -> View {
    let mut arrow = link_arrow(icon.size, icon.temporary);
    if icon.temporary && icon.dims && icon.size <= 16.0 {
        // As far down as the clock.
        arrow = arrow.at(0.0, 1.0);
    }
    crate::stack([icon_as(icon), arrow]).rigid()
}

/// The arrow alone, to lie on a picture of this size in a [`stack`](crate::stack).
#[track_caller]
pub fn link_arrow(size: f32, beside_clock: bool) -> View {
    let name = match beside_clock {
        true => "badge-link-beside",
        false => "badge-link",
    };
    icon(name, size).at(0.0, 0.0)
}

fn rigid() -> Lay {
    Lay {
        shrink: Some(0.0),
        ..Lay::default()
    }
}

impl Control for Icon {
    fn lay(&self, _: &View, _: &Look) -> Lay {
        rigid()
    }

    fn measure(&self, _: &View, _: Space, cx: &mut MeasureCx) -> Size {
        Size::new(cx.px(self.size), cx.px(self.size))
    }

    fn draw(&self, cx: &mut DrawCx) {
        let state = IconState {
            temporary: self.temporary,
            light: if self.dims && cx.mood().selected && cx.mood().active {
                Light::Selected
            } else {
                Light::Normal
            },
        };
        let place = cx.inner();
        // On small icons of items the clock hangs one pixel below.
        let below = self.temporary && self.dims && self.size <= cx.look.size.icon_small;
        if below && !cx.mood().disabled {
            let icon = IconState {
                temporary: false,
                ..state
            };
            cx.icon(&self.name, self.size, icon, place);
            let line = cx.px(1.0);
            let clock = place.translate(0, line);
            cx.icon("badge-clock", self.size, IconState::default(), clock);
        } else {
            cx.icon(&self.name, self.size, state, place);
        }
    }
}

/// A small drawing in one color.
#[derive(Debug, Clone, PartialEq)]
pub struct Glyph {
    pub name: String,
    /// In logical pixels. `None` takes the size it was drawn for.
    pub width: Option<f32>,
    /// `None` takes the color of text.
    pub paint: Option<Paint>,
    /// Paler, because the thing it stands for is off.
    pub off: bool,
}

/// A drawing in the color of text, at the size it was made for, such as `glyph("check")`.
#[track_caller]
pub fn glyph(name: impl Into<String>) -> View {
    View::of(
        "",
        crate::view::Role::None,
        Glyph {
            name: name.into(),
            width: None,
            paint: None,
            off: false,
        },
    )
}

impl Control for Glyph {
    fn lay(&self, _: &View, _: &Look) -> Lay {
        rigid()
    }

    fn measure(&self, _: &View, _: Space, cx: &mut MeasureCx) -> Size {
        let (width, height) = cx.glyph_size(&self.name).unwrap_or((14.0, 14.0));
        let wide = self.width.unwrap_or(width);
        Size::new(cx.px(wide), cx.px(height * wide / width.max(1.0)))
    }

    fn draw(&self, cx: &mut DrawCx) {
        let own = cx.glyph_size(&self.name).map_or(14.0, |(width, _)| width);
        let mut color = self.paint.map_or(cx.ink(), |paint| cx.color(paint));
        if self.off {
            color = cx.color(crate::look::Paint::InkOff);
        }
        let place = cx.inner();
        cx.glyph(&self.name, self.width.unwrap_or(own), color, place);
    }
}

/// How a picture fills its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Fit {
    /// All of it shows, with room beside it if need be.
    #[default]
    Whole,
    /// No room stays free, and what is too much is cut off.
    Fill,
    /// Pulled into shape.
    Stretch,
}

/// A picture, such as a thumbnail. Load it beside the interface, with [`Cx::work`](crate::Cx::work).
#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    pub picture: Arc<Picture>,
    pub fit: Fit,
}

#[track_caller]
pub fn image(picture: Arc<Picture>, fit: Fit) -> View {
    let mut view = View::of("", Kit::Image, Image { picture, fit });
    view.lay.clip = fit == Fit::Fill;
    view
}

impl Control for Image {
    fn measure(&self, _: &View, space: Space, _: &mut MeasureCx) -> Size {
        let own = Size::new(self.picture.width as i32, self.picture.height as i32);
        match space.width.limit() {
            Some(width) if width > 0 && own.width > width => Size::new(
                width,
                (i64::from(own.height) * i64::from(width) / i64::from(own.width.max(1))) as i32,
            ),
            _ => own,
        }
    }

    fn draw(&self, cx: &mut DrawCx) {
        let place = cx.inner();
        let own = (self.picture.width as f32, self.picture.height as f32);
        if place.is_empty() || own.0 < 1.0 || own.1 < 1.0 {
            return;
        }
        let rect = match self.fit {
            Fit::Whole => whole_in(&self.picture, place),
            Fit::Fill => {
                let by = (place.width as f32 / own.0).max(place.height as f32 / own.1);
                place.centered(Size::new(
                    (own.0 * by).round() as i32,
                    (own.1 * by).round() as i32,
                ))
            }
            Fit::Stretch => place,
        };
        cx.clip(place);
        cx.picture(self.picture.clone(), rect);
    }
}

/// The place of a picture that shows as a whole, in the middle of another place.
pub(crate) fn whole_in(picture: &Picture, place: Rect) -> Rect {
    let own = (picture.width.max(1) as f32, picture.height.max(1) as f32);
    let by = (place.width as f32 / own.0).min(place.height as f32 / own.1);
    place.centered(Size::new(
        (own.0 * by).round().max(1.0) as i32,
        (own.1 * by).round().max(1.0) as i32,
    ))
}

/// One color as a picture, for tests and examples.
impl Image {
    pub fn plain(color: Color, width: u32, height: u32) -> Arc<Picture> {
        Arc::new(Picture {
            width,
            height,
            pixels: vec![color.premultiplied(); (width * height) as usize].into(),
        })
    }
}
