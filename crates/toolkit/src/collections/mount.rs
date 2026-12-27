//! The view "Thumbnails": each picture in a frame of the same size, with its name below.

use std::sync::Arc;

use accesskit::Role as Kit;

use crate::{
    app::ViewCx,
    control::{Control, MeasureCx, Space},
    controls::{Icon, paragraph, whole_in},
    draw::DrawCx,
    geometry::{Rect, Size},
    look::{IconState, Light, Look, Part, Picture},
    style::{Align, Lay},
    view::{View, column},
};

/// The frame around a small picture, or around the icon of what isn't one.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Mount {
    picture: Option<Arc<Picture>>,
    icon: Icon,
    link: bool,
}

/// An item of [`IconView::Thumbnails`](crate::IconView): a picture that is no larger than
/// `cx.look().size.cells.thumbnail`, in a frame, with the name below it. Without a picture, there is the icon. A `link` has a
/// small arrow.
#[track_caller]
pub fn thumbnail_cell(
    picture: Option<Arc<Picture>>,
    icon: Icon,
    link: bool,
    name: &str,
    cx: &ViewCx,
) -> View {
    let label = paragraph(name)
        .in_two_lines()
        .role(crate::Role::None)
        .text_center()
        .surface(Part::IconLabel)
        .paddings(0.0, 3.0, 1.0, 3.0)
        .max_width(cx.look().size.cells.mount);
    cell(picture, icon, link, label, cx).name(name)
}

/// The same while its name is changed: a [`rename_field`](crate::rename_field) stands where the name was.
#[track_caller]
pub fn renamed_thumbnail(
    picture: Option<Arc<Picture>>,
    icon: Icon,
    link: bool,
    field: View,
    cx: &ViewCx,
) -> View {
    let field = super::rename::in_middle(field).max_width(cx.look().size.cells.mounted[0]);
    cell(picture, icon, link, field, cx)
}

fn cell(picture: Option<Arc<Picture>>, icon: Icon, link: bool, below: View, cx: &ViewCx) -> View {
    let sizes = &cx.look().size.cells;
    let mount = View::of(
        "",
        crate::view::Role::None,
        Mount {
            picture,
            icon,
            link,
        },
    );
    column([mount, below])
        .align(Align::Center)
        .gap(sizes.icon_gap)
        .paddings(sizes.top, 0.0, 0.0, 0.0)
}

impl Control for Mount {
    fn lay(&self, _: &View, _: &Look) -> Lay {
        Lay {
            shrink: Some(0.0),
            ..Lay::default()
        }
    }

    fn measure(&self, _: &View, _: Space, cx: &mut MeasureCx) -> Size {
        let side = cx.px(cx.look.size.cells.mount);
        Size::new(side, side)
    }

    fn draw(&self, cx: &mut DrawCx) {
        let place = cx.inner();
        cx.surface(Part::Thumbnail, place);
        let most = cx.px(cx.look.size.cells.thumbnail);
        let middle = place.centered(Size::new(most, most));
        match &self.picture {
            Some(picture) => {
                let own = Size::new(picture.width as i32, picture.height as i32);
                // Its pixels are those of the display, unless the scale has just changed.
                let shown = match own.width <= most && own.height <= most {
                    true => middle.centered(own),
                    false => whole_in(picture, middle),
                };
                cx.picture(picture.clone(), shown);
            }
            None => {
                let is_front = cx.mood().selected && cx.mood().active;
                let state = IconState {
                    temporary: false,
                    light: if is_front {
                        Light::Selected
                    } else {
                        Light::Normal
                    },
                };
                cx.icon(&self.icon.name, self.icon.size, state, middle);
            }
        }
        let small = cx.look.size.icon;
        let side = cx.px(small);
        let line = cx.px(2.0);
        let corner = Rect::new(place.x + line, place.bottom() - side - line, side, side);
        if self.icon.temporary {
            cx.icon("badge-clock", small, IconState::default(), corner);
        }
        if self.link {
            let arrow = match self.icon.temporary {
                true => "badge-link-beside",
                false => "badge-link",
            };
            cx.icon(arrow, small, IconState::default(), corner);
        }
    }

    fn describe(&self, node: &mut accesskit::Node) {
        if self.picture.is_some() {
            node.set_role(Kit::Image);
        }
    }
}
