//! Words.

use std::sync::Arc;

use accesskit::Role as Kit;

use crate::{
    control::{Control, MeasureCx, Room, Space},
    draw::DrawCx,
    geometry::{Point, Rect, Size},
    look::{Look, Paint, Type},
    style::{Lay, Len},
    text::{Overflow, Span, TextAlign, TextLayout, TextSpec},
    view::View,
};

/// Shows the name of its view.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Label {
    pub overflow: Overflow,
    pub align: TextAlign,
    pub spans: Vec<Span>,
}

/// One line of text. It ends in an ellipsis if there isn't enough room.
#[track_caller]
pub fn label(id: impl Into<String>, text: impl Into<String>) -> View {
    View::of(id, Kit::Label, Label::default()).name(text)
}

/// One line of text that no test and no person has to find.
#[track_caller]
pub fn text(text: impl Into<String>) -> View {
    label("", text)
}

/// Text that goes on in the next line.
#[track_caller]
pub fn paragraph(text: impl Into<String>) -> View {
    View::of(
        "",
        Kit::Label,
        Label {
            overflow: Overflow::Wrap,
            ..Label::default()
        },
    )
    .name(text)
}

/// Text whose parts look different.
///
/// ```
/// use doma_toolkit::{RichText, rich};
/// let found = rich("", RichText::new().strong("Bl").plain("ender").soft("  Projects"));
/// assert_eq!(found.name, "Blender  Projects");
/// ```
#[track_caller]
pub fn rich(id: impl Into<String>, text: RichText) -> View {
    View::of(
        id,
        Kit::Label,
        Label {
            spans: text.spans,
            ..Label::default()
        },
    )
    .name(text.text)
}

/// Pieces of text, put together one after the other.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RichText {
    text: String,
    spans: Vec<Span>,
}

impl RichText {
    pub fn new() -> RichText {
        RichText::default()
    }

    /// What looks different, and where.
    pub(crate) fn spans(&self) -> &[Span] {
        &self.spans
    }

    pub fn plain(mut self, text: &str) -> RichText {
        self.text.push_str(text);
        self
    }

    pub fn strong(self, text: &str) -> RichText {
        self.piece(text, Some(Type::Strong), None, false)
    }

    pub fn soft(self, text: &str) -> RichText {
        self.piece(text, None, Some(Paint::InkSoft), false)
    }

    pub fn link(self, text: &str) -> RichText {
        self.piece(text, None, Some(Paint::Select), true)
    }

    pub fn styled(self, text: &str, style: Type) -> RichText {
        self.piece(text, Some(style), None, false)
    }

    pub fn inked(self, text: &str, ink: Paint) -> RichText {
        self.piece(text, None, Some(ink), false)
    }

    pub fn piece(
        mut self,
        text: &str,
        style: Option<Type>,
        ink: Option<Paint>,
        underline: bool,
    ) -> RichText {
        let start = self.text.len();
        self.text.push_str(text);
        self.spans.push(Span {
            range: start..self.text.len(),
            style,
            ink,
            underline,
        });
        self
    }
}

impl View {
    /// Changes how a label breaks, aligns or shortens its text. Does nothing to other controls.
    fn label_with(mut self, change: impl FnOnce(&mut Label)) -> View {
        let own = self
            .control
            .as_ref()
            .and_then(|control| control.as_any().downcast_ref::<Label>());
        if let Some(own) = own {
            let mut label = own.clone();
            change(&mut label);
            self.control = Some(std::rc::Rc::new(label));
        }
        self
    }

    /// The text of a label sits at the right.
    pub fn text_right(self) -> View {
        self.label_with(|label| label.align = TextAlign::End)
    }

    /// The text of a label sits in the middle.
    pub fn text_center(self) -> View {
        self.label_with(|label| label.align = TextAlign::Center)
    }

    /// If there isn't enough room, the middle is left out and not the end. For file names.
    pub fn cut_middle(self) -> View {
        self.label_with(|label| label.overflow = Overflow::Middle)
    }

    /// The names in here ([`named`](crate::named)) lose their end and not their middle: for sentences, not for files.
    pub fn cut_end(mut self) -> View {
        self.each_name(&mut |name| {
            let own = std::mem::replace(name, View::new());
            *name = own.label_with(|label| label.overflow = Overflow::Ellipsis);
        });
        self
    }

    /// The text of a label goes on in the next line, and so do long lines of a [`long_text`](crate::long_text).
    pub fn wrapped(self) -> View {
        self.label_with(|label| label.overflow = Overflow::Wrap)
            .wrap_area(true)
    }
}

impl View {
    /// The text of a label goes on in a second line, but not in a third.
    pub(crate) fn in_two_lines(self) -> View {
        self.label_with(|label| label.overflow = Overflow::Two)
    }
}

impl Label {
    fn spec(&self, view: &View, style: Type, width: Option<i32>) -> TextSpec {
        TextSpec {
            text: Arc::from(view.name.as_str()),
            style,
            spans: self.spans.clone(),
            overflow: self.overflow,
            align: self.align,
            width,
        }
    }

    fn laid_out(&self, view: &View, width: Option<i32>, cx: &mut MeasureCx) -> TextLayout {
        let style = cx.text_style();
        cx.text(&self.spec(view, style, width))
    }
}

impl Control for Label {
    fn lay(&self, _: &View, _: &Look) -> Lay {
        Lay {
            // A line can be shortened, so it never holds a window open.
            min_width: Some(Len::Px(0.0)),
            shrink: Some(if self.overflow == Overflow::Clip {
                0.0
            } else {
                1.0
            }),
            ..Lay::default()
        }
    }

    fn measure(&self, view: &View, space: Space, cx: &mut MeasureCx) -> Size {
        let width = match (self.overflow, space.width) {
            (Overflow::Wrap | Overflow::Two, Room::Least) => Some(0),
            (Overflow::Wrap | Overflow::Two, room) => room.limit(),
            // One line is as wide as it wants to be. What doesn't fit is cut when it is drawn.
            _ => None,
        };
        self.laid_out(view, width, cx).size()
    }

    fn baseline(&self, view: &View, cx: &mut MeasureCx) -> Option<i32> {
        Some(self.laid_out(view, None, cx).baseline())
    }

    fn draw(&self, cx: &mut DrawCx) {
        let place = cx.inner();
        let spec = self.spec(cx.view(), cx.text_style(), Some(place.width));
        let text = cx.lay_out_as(&spec);
        let mut at = placed(&text, place, self.align, self.overflow);
        // The names in a list are higher than their box. Where a pixel of the design is no whole number of pixels, half
        // of one more upwards would put them above the words of the other columns.
        let over = text.size().height - place.height;
        if over > 0 && over % 2 == 1 && cx.scale().fract() != 0.0 {
            at.y += 1;
        }
        cx.text(&text, at);
    }
}

fn placed(text: &TextLayout, place: Rect, align: TextAlign, overflow: Overflow) -> Point {
    let size = text.size();
    let y = place.y + (place.height - size.height).div_euclid(2);
    // Parley has placed the lines of a paragraph already.
    let room = place.width - size.width;
    let x = match align {
        TextAlign::Start => 0,
        _ if overflow.wraps() => 0,
        TextAlign::Center => (room + 1).div_euclid(2),
        TextAlign::End => room,
    };
    Point::new(place.x + x.max(0), y)
}
