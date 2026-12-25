//! How a notification looks: one of BeOS's alerts, small, without a tab, beside the Deskbar.

use crate::markup::Span;
use crate::model::{Notice, Urgency};
use doma_toolkit::*;
use std::cell::Cell;
use std::fmt;
use std::rc::Rc;
use std::sync::Arc;

/// In logical pixels. There is nothing like it in the design, so these follow the alert and the menus.
const WIDTH: f32 = 300.0;
const STRIP: f32 = 24.0;
const ICON_LEFT: f32 = 8.0;
const ICON_TOP: f32 = 10.0;
const TEXT_LEFT: f32 = 26.0;
/// Between two of them, and to the edge of the display.
pub const GAP: f32 = 8.0;
/// Longer text has a button that shows all of it.
const MOST_LINES: f32 = 5.0;
/// All of it takes at most this part of the display, and scrolls beyond that.
const MOST_OPEN: f32 = 0.6;

pub fn width() -> Extent {
    Extent::FitHeight(WIDTH)
}

/// How much of a text shows.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Fold {
    /// How high the whole text is, once that is known.
    pub height: Option<f32>,
    /// The owner wants to read all of it.
    pub open: bool,
}

impl Fold {
    /// There is more than what shows at first.
    pub fn is_long(self, look: &Look) -> bool {
        self.height.is_some_and(|height| height > most(look) + 1.0)
    }
}

/// How high a text can be before some of it is left out.
fn most(look: &Look) -> f32 {
    look.text(Type::Body).line * MOST_LINES
}

/// Tells how high something became: a notification, because the next one goes below it, or its text.
#[derive(Clone)]
pub struct Height(Rc<dyn Fn(f32)>, Rc<Cell<f32>>);

impl Height {
    pub fn new(tell: impl Fn(f32) + 'static) -> Height {
        Height(Rc::new(tell), Rc::default())
    }
}

impl fmt::Debug for Height {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Height({})", self.1.get())
    }
}

impl PartialEq for Height {
    /// It looks the same whoever listens.
    fn eq(&self, _: &Height) -> bool {
        true
    }
}

impl Control for Height {
    fn draw(&self, cx: &mut DrawCx) {
        let height = cx.rect().height as f32 / cx.scale();
        if self.1.replace(height) != height {
            (self.0)(height);
        }
    }
}

/// `picture` is the one of the notification, once it is ready.
pub fn notice(
    notice: &Notice,
    picture: Option<Arc<Picture>>,
    look_icon: &str,
    height: Height,
    text_height: Height,
    fold: Fold,
    cx: &ViewCx,
) -> View {
    let look = cx.look();
    let size = look.size.icon;
    let drawing = match picture {
        Some(picture) => image(picture, Fit::Whole).size(size, size),
        None => icon(look_icon, size),
    };
    let strip = stack([drawing.at(ICON_LEFT, ICON_TOP)])
        .surface(Part::AlertStrip)
        .width(STRIP)
        .rigid();

    let close = row([View::new()
        .surface(Part::TabBox)
        .size(look.size.tab.close, look.size.tab.close)])
    .justify(Justify::Center)
    .size(19.0, 19.0)
    .rigid()
    .id(format!("notifications.close.{}", notice.id))
    .role(Kit::Button)
    .name("Close")
    .clickable();
    let first = row([text(notice.app.as_str()).small().soft().grow(), close]).height(16.0);
    let title = text(notice.title.as_str()).wrapped().strong();
    let title = match notice.urgency {
        Urgency::Critical => title.ink(Paint::No),
        _ => title,
    };
    let mut lines = vec![first, title];
    if !notice.text.is_empty() {
        let measured = View::of("", Role::None, text_height).pinned(0.0, 0.0, 0.0, 0.0);
        let text = column([measured, words(&notice.text)]).rigid();
        let room = (cx.display_size().1 * MOST_OPEN).max(most(look));
        let text = match fold {
            Fold {
                open: true,
                height: Some(height),
            } if height > room => {
                scroll(format!("notifications.text.{}", notice.id), text).height(room)
            }
            Fold { open: true, .. } => text,
            _ => column([text]).max_height(most(look)).clip(),
        };
        lines.push(text.margins(2.0, 0.0, 0.0, 0.0));
    }
    let more = (fold.is_long(look) && !fold.open)
        .then(|| button(format!("notifications.more.{}", notice.id), "Show all").compact());
    if more.is_some() || !notice.buttons.is_empty() {
        let own = notice.buttons.iter().map(|choice| {
            let id = format!("notifications.action.{}.{}", notice.id, choice.key);
            button(id, choice.text.as_str()).compact()
        });
        let buttons = more.into_iter().chain(own);
        lines.push(
            row(buttons)
                .wrap()
                .gap(look.size.button.between)
                .line_gap(6.0)
                .justify(Justify::End)
                .margins(8.0, 0.0, 0.0, 0.0),
        );
    }
    let body = column(lines).paddings(6.0, 10.0, 10.0, TEXT_LEFT).grow();
    // Below everything else, so that it takes no clicks, and as large as the box with its border.
    let border = -look.size.window.border;
    let measured = View::of("", Role::None, height).pinned(border, border, border, border);
    row([measured, strip, body])
        .align(Align::Stretch)
        .min_height(size + ICON_TOP * 2.0)
        .surface(Part::FrameFront)
        .id(format!("notifications.item.{}", notice.id))
        .role(Kit::Alert)
        .name(notice.title.as_str())
        .value(match notice.urgency {
            Urgency::Low => "low",
            Urgency::Normal => "normal",
            Urgency::Critical => "critical",
        })
        .clickable()
        .with_hover()
}

fn words(spans: &[Span]) -> View {
    let mut words = RichText::new();
    for span in spans {
        let style = span.bold.then_some(Type::Strong);
        words = words.piece(&span.text, style, None, span.underlined);
    }
    rich("", words).wrapped()
}
