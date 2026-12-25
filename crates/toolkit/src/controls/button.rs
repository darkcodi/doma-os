//! Buttons.

use accesskit::Role as Kit;

use crate::{
    control::{Control, Input, InputCx, MeasureCx, Space, click},
    draw::DrawCx,
    event::What,
    geometry::{Point, Rect, Size},
    look::{IconState, Look, Part},
    style::{Lay, Len},
    text::TextSpec,
    view::View,
};

/// Does something when it is used, and tells the app [`What::Activate`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Button {
    /// The name of an icon before the words.
    pub icon: Option<String>,
    /// As narrow as its words.
    pub small: bool,
}

#[track_caller]
pub fn button(id: impl Into<String>, text: impl Into<String>) -> View {
    View::of(id, Kit::Button, Button::default()).name(text)
}

/// A button with an icon before its words. Its name is still read out if the words are empty and a tooltip is there.
#[track_caller]
pub fn icon_button(
    id: impl Into<String>,
    icon: impl Into<String>,
    text: impl Into<String>,
) -> View {
    View::of(
        id,
        Kit::Button,
        Button {
            icon: Some(icon.into()),
            ..Button::default()
        },
    )
    .name(text)
}

impl View {
    /// A button only as wide as its words.
    pub fn compact(mut self) -> View {
        let own = self
            .control
            .as_ref()
            .and_then(|control| control.as_any().downcast_ref::<Button>());
        if let Some(own) = own {
            self.control = Some(std::rc::Rc::new(Button {
                small: true,
                ..own.clone()
            }));
        }
        self
    }
}

impl Control for Button {
    fn lay(&self, view: &View, look: &Look) -> Lay {
        let sizes = &look.size.button;
        let padding = if self.small {
            sizes.padding_small
        } else {
            sizes.padding
        };
        let side = |px: f32| Some(Len::Px(px));
        // The ring around the default button needs room beside it.
        let margin = if view.is_default {
            sizes.default_side
        } else {
            0.0
        };
        Lay {
            height: side(look.size.control),
            min_width: side(if self.small { 0.0 } else { sizes.min_width }),
            padding: [side(0.0), side(padding), side(0.0), side(padding)],
            margin: [side(0.0), side(margin), side(0.0), side(margin)],
            shrink: Some(0.0),
            ..Lay::default()
        }
    }

    fn surface(&self, view: &View) -> Option<Part> {
        Some(if view.is_default {
            Part::ButtonDefault
        } else {
            Part::Button
        })
    }

    fn measure(&self, view: &View, _: Space, cx: &mut MeasureCx) -> Size {
        let words = cx.text(&TextSpec::new(view.name.as_str(), cx.text_style()));
        let icon = self.icon.as_ref().map_or(0, |_| {
            let gap = if view.name.is_empty() {
                0
            } else {
                cx.px(cx.look.size.button.gap)
            };
            cx.px(cx.look.size.icon_small) + gap
        });
        Size::new(words.size().width + icon, words.size().height)
    }

    fn draw(&self, cx: &mut DrawCx) {
        let place = cx.inner();
        let spec = TextSpec::new(cx.view().name.as_str(), cx.text_style()).within(place.width);
        let words = cx.lay_out_as(&spec);
        let icon = cx.px(cx.look.size.icon_small);
        let gap = cx.px(cx.look.size.button.gap);
        let wide = match (&self.icon, words.size().width) {
            (None, words) => words,
            (Some(_), 0) => icon,
            (Some(_), words) => icon + gap + words,
        };
        let mut x = place.x + (place.width - wide).div_euclid(2);
        if let Some(name) = &self.icon {
            let at = Rect::new(x, place.y, icon, place.height);
            cx.icon(name, cx.look.size.icon_small, IconState::default(), at);
            x += icon + gap;
        }
        let y = place.y + (place.height - words.size().height).div_euclid(2);
        cx.text(&words, Point::new(x, y));
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        click(input, cx, |cx| cx.tell(What::Activate))
    }

    fn focusable(&self) -> bool {
        true
    }
}
