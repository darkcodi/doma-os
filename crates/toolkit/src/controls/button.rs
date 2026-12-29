//! Buttons.

use accesskit::Role as Kit;

use crate::{
    control::{Control, Input, InputCx, MeasureCx, MenuPlace, Refusal, Space, click},
    controls::signs,
    draw::DrawCx,
    event::{Key, MouseButton, What},
    geometry::{Point, Rect, Size},
    look::{IconState, Look, Part, State},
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

/// A raised button with an arrow to the right. The face sends
/// [`What::Activate`]. The arrow and the Down key open [`App::menu`](crate::App::menu)
/// for the same ID. Both parts share one stop in the tab order.
#[track_caller]
pub fn split_button(id: impl Into<String>, text: impl Into<String>) -> View {
    View::of(id, Kit::Button, SplitButton).name(text)
}

#[derive(Debug, PartialEq)]
struct SplitButton;

impl SplitButton {
    fn open(cx: &mut InputCx) {
        cx.open_own_menu(MenuPlace::Below(Rect::from_size(cx.rect().size())));
    }
}

impl Control for SplitButton {
    fn lay(&self, view: &View, look: &Look) -> Lay {
        let mut lay = Button::default().lay(view, look);
        let arrow = look.size.scroll.width;
        lay.min_width = Some(Len::Px(look.size.button.min_width + arrow));
        lay.padding[1] = Some(Len::Px(look.size.button.padding + arrow));
        lay
    }

    fn surface(&self, view: &View) -> Option<Part> {
        Button::default().surface(view)
    }

    fn measure(&self, view: &View, space: Space, cx: &mut MeasureCx) -> Size {
        Button::default().measure(view, space, cx)
    }

    fn draw(&self, cx: &mut DrawCx) {
        let rect = cx.rect();
        let split = rect.right() - cx.px(cx.look.size.scroll.width);
        let face = Rect::from_edges(rect.x, rect.y, split, rect.bottom());
        let arrow = Rect::from_edges(split, rect.y, rect.right(), rect.bottom());
        // Two edges keep the division visible even when the pointer leaves.
        cx.surface(Part::Button, face);
        Button::default().draw(cx);
        let state = if cx.mood().disabled {
            State::Disabled
        } else {
            State::Rest
        };
        cx.surface_as(Part::Button, state, arrow);
        let (w, h) = signs::size(signs::DROP);
        let place = arrow.centered(Size::new(cx.px(w), cx.px(h)));
        cx.pixels(signs::DROP, place.origin(), cx.ink());
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        let split = cx.rect().width - cx.px(cx.look().size.scroll.width);
        match input {
            Input::Press {
                button: MouseButton::Left,
                at,
                ..
            } if at.x >= split => {
                if cx.menu_open_at() == Some(cx.id()) {
                    cx.close_menus();
                } else {
                    Self::open(cx);
                }
                true
            }
            Input::Release { at, .. } if at.x >= split => true,
            Input::Key(press) if press.is(Key::Down) => {
                Self::open(cx);
                true
            }
            _ => click(input, cx, |cx| cx.tell(What::Activate)),
        }
    }

    fn focusable(&self) -> bool {
        true
    }

    fn describe(&self, node: &mut accesskit::Node) {
        node.set_has_popup(accesskit::HasPopup::Menu);
    }

    fn actions(&self) -> &'static [&'static str] {
        &["show-menu"]
    }

    fn act(&self, action: &str, _: Option<&str>, cx: &mut InputCx) -> Result<(), Refusal> {
        if action != "show-menu" {
            return Err(Refusal::unsupported(action));
        }
        Self::open(cx);
        Ok(())
    }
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
    fn lay(&self, _: &View, look: &Look) -> Lay {
        let sizes = &look.size.button;
        let padding = sizes.padding;
        let side = |px: f32| Some(Len::Px(px));
        Lay {
            height: side(look.size.control),
            min_width: side(if self.small { 0.0 } else { sizes.min_width }),
            padding: [side(0.0), side(padding), side(0.0), side(padding)],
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
        let mut place = cx.inner();
        if cx.mood().pressed {
            let down = cx.px(1.0);
            place = place.translate(down, down);
        }
        let spec = TextSpec::new(cx.view().name.as_str(), cx.text_style()).within(place.width);
        let words = cx.lay_out_as(&spec);
        let icon = cx.px(cx.look.size.icon_small);
        let gap = cx.px(cx.look.size.button.gap);
        let wide = match (&self.icon, words.size().width) {
            (None, words) => words,
            (Some(_), 0) => icon,
            (Some(_), words) => icon + gap + words,
        };
        let mut x = place.centered(Size::new(wide, 0)).x;
        if let Some(name) = &self.icon {
            let at = Rect::new(x, place.y, icon, place.height);
            cx.icon(name, cx.look.size.icon_small, IconState::default(), at);
            x += icon + gap;
        }
        let y = cx.middle(place, &words);
        cx.text(&words, Point::new(x, y));
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        click(input, cx, |cx| cx.tell(What::Activate))
    }

    fn focusable(&self) -> bool {
        true
    }
}
