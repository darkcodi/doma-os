//! What stands beside the items of a folder: words about them, or the tree of folders. And links.

use std::rc::Rc;

use accesskit::Role as Kit;

use super::{icon, paragraph, signs, text};
use crate::{
    control::{Control, Cursor, Input, InputCx, MeasureCx, Space, click},
    draw::DrawCx,
    event::What,
    geometry::{Point, Rect, Size},
    look::{Look, Paint, Part, State, Type},
    style::{Align, Flow, Lay, Len},
    text::{Overflow, TextSpec},
    view::View,
};

/// The pane at the left of Explorer: an icon of 32 and a heading on a pale blue sky, then what you have to say about the
/// folder or the selection, and at the bottom links to other places.
///
/// ```
/// use doma_toolkit::{link, paragraph, side_pane, text};
/// side_pane("explorer.pane", "home", "Home", [
///     text("Scratch").strong(),
///     paragraph("Folder, 7 items"),
///     link("explorer.pane.keep", "Keep after restart"),
/// ], [
///     link("explorer.also.downloads", "Downloads"),
///     link("explorer.also.trash", "Trash"),
/// ]);
/// ```
#[track_caller]
pub fn side_pane(
    id: impl Into<String>,
    picture: impl Into<String>,
    heading: impl Into<String>,
    about: impl IntoIterator<Item = View>,
    also: impl IntoIterator<Item = View>,
) -> View {
    let heading = heading.into();
    let mut also: Vec<View> = also.into_iter().collect();
    if !also.is_empty() {
        also.insert(0, text("See also").strong().margins(0.0, 0.0, 1.0, 0.0));
    }
    let top = crate::column([
        icon(picture, 32.0).align_self(Align::Start),
        text(heading.as_str())
            .text(Type::Heading)
            .role(Kit::Heading)
            .margins(4.0, 8.0, 5.0, 0.0),
    ]);
    let about = crate::column(about).grow();
    let also = crate::column(also).align(Align::Start).rigid();
    let mut view = View::of(id, Kit::Pane, SidePane).name(heading);
    view.children = vec![
        top.paddings(10.0, 0.0, 0.0, 10.0).rigid(),
        View {
            control: Some(Rc::new(PaneRule)),
            ..View::new()
        },
        about.paddings(9.0, 3.0, 6.0, 11.0),
        also.paddings(0.0, 3.0, 0.0, 11.0),
    ];
    view
}

/// The tree of folders at the left of Explorer, below its small heading with an x, which is `<id>.close`.
///
/// ```
/// # use doma_toolkit::*;
/// # fn view(tree: View) -> View {
/// folder_pane("explorer.folders", "Folders", tree)
/// # }
/// ```
#[track_caller]
pub fn folder_pane(id: impl Into<String>, heading: impl Into<String>, tree: View) -> View {
    let (id, heading) = (id.into(), heading.into());
    let shut = View::of(format!("{id}.close"), Kit::Button, Shut)
        .name("Close")
        .tooltip("Close");
    let cap = crate::row([text(heading.as_str()).grow(), shut])
        .surface(Part::PaneCap)
        .paddings(0.0, 2.0, 0.0, 6.0)
        .height(19.0)
        .rigid();
    let mut view = crate::column([cap, tree.grow()])
        .id(id)
        .role(Kit::Pane)
        .name(heading);
    view.control = Some(Rc::new(FolderPane));
    view
}

/// Words that lead somewhere: blue and underlined. Tells the app [`What::Activate`].
///
/// ```
/// use doma_toolkit::link;
/// link("explorer.also.downloads", "Downloads");
/// ```
#[track_caller]
pub fn link(id: impl Into<String>, words: impl Into<String>) -> View {
    View::of(id, Kit::Link, Link).name(words)
}

/// One or several lines of an explanation, in dark grey, as below a check box.
#[track_caller]
pub fn note(words: impl Into<String>) -> View {
    paragraph(words).soft().text(Type::Note)
}

#[derive(Debug, PartialEq)]
struct SidePane;

impl Control for SidePane {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        Lay {
            flow: Some(Flow::Column),
            align: Some(Align::Stretch),
            width: Some(Len::Px(look.size.pane.width)),
            padding: [None, None, Some(Len::Px(8.0)), None],
            shrink: Some(0.0),
            clip: true,
            ..Lay::default()
        }
    }

    fn surface(&self, _: &View) -> Option<Part> {
        Some(Part::Pane)
    }

    fn draw(&self, cx: &mut DrawCx) {
        let sizes = &cx.look.size.pane;
        let rect = cx.rect();
        let sky = cx.px(sizes.sky).min(rect.height);
        let place = Rect::new(rect.x, rect.y, rect.width, sky);
        cx.surface_as(Part::PaneTop, State::Rest, place);
        let place = Rect::from_edges(
            rect.x + cx.px(sizes.fade),
            rect.y,
            rect.right(),
            place.bottom(),
        );
        cx.surface_as(Part::PaneSide, State::Rest, place);
    }
}

/// The line below the heading, which fades out to the right.
#[derive(Debug, PartialEq)]
struct PaneRule;

impl Control for PaneRule {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        Lay {
            height: Some(Len::Px(look.size.pane.rule)),
            shrink: Some(0.0),
            ..Lay::default()
        }
    }

    fn surface(&self, _: &View) -> Option<Part> {
        Some(Part::PaneRule)
    }
}

#[derive(Debug, PartialEq)]
struct FolderPane;

impl Control for FolderPane {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        Lay {
            width: Some(Len::Px(look.size.pane.folders)),
            shrink: Some(0.0),
            ..Lay::default()
        }
    }

    fn surface(&self, _: &View) -> Option<Part> {
        Some(Part::Pane)
    }
}

/// The x of a pane.
#[derive(Debug, PartialEq)]
struct Shut;

impl Control for Shut {
    fn lay(&self, _: &View, _: &Look) -> Lay {
        Lay {
            width: Some(Len::Px(16.0)),
            height: Some(Len::Px(14.0)),
            shrink: Some(0.0),
            ..Lay::default()
        }
    }

    fn surface(&self, _: &View) -> Option<Part> {
        Some(Part::Quick)
    }

    fn draw(&self, cx: &mut DrawCx) {
        let (rect, ink) = (cx.rect(), cx.ink());
        let at = Point::new(rect.x + cx.px(5.0), rect.y + cx.px(4.0));
        cx.pixels(signs::SHUT, at, ink);
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        click(input, cx, |cx| cx.tell(What::Activate))
    }

    fn interactive(&self) -> bool {
        true
    }
}

/// Made with [`link`].
#[derive(Debug, Clone, PartialEq)]
pub struct Link;

impl Link {
    fn spec(view: &View, style: Type) -> TextSpec {
        let mut spec = TextSpec::new(view.name.as_str(), style);
        spec.overflow = Overflow::Ellipsis;
        spec.spans = vec![crate::Span {
            range: 0..view.name.len(),
            style: None,
            ink: Some(Paint::Link),
            underline: true,
        }];
        spec
    }
}

impl Control for Link {
    fn lay(&self, _: &View, _: &Look) -> Lay {
        Lay {
            min_width: Some(Len::Px(0.0)),
            align_self: Some(Align::Start),
            ..Lay::default()
        }
    }

    fn measure(&self, view: &View, _: Space, cx: &mut MeasureCx) -> Size {
        let spec = Link::spec(view, cx.text_style());
        cx.text(&spec).size()
    }

    fn baseline(&self, view: &View, cx: &mut MeasureCx) -> Option<i32> {
        let spec = Link::spec(view, cx.text_style());
        Some(cx.text(&spec).baseline())
    }

    fn draw(&self, cx: &mut DrawCx) {
        let place = cx.inner();
        let spec = Link::spec(cx.view(), cx.text_style()).within(place.width);
        let words = cx.lay_out_as(&spec);
        let y = place.y + (place.height - words.size().height).div_euclid(2);
        cx.text(&words, Point::new(place.x, y));
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        click(input, cx, |cx| cx.tell(What::Activate))
    }

    fn focusable(&self) -> bool {
        true
    }

    fn focus_by_click(&self) -> bool {
        false
    }

    fn cursor(&self) -> Cursor {
        Cursor::Pointer
    }
}
