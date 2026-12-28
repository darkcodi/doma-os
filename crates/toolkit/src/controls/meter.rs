//! How loud it is right now: a row of small lights, green, then yellow, then red.

use std::rc::Rc;

use accesskit::Role as Kit;

use crate::{
    control::Control,
    draw::DrawCx,
    geometry::Rect,
    look::{Look, Paint, Part, State},
    style::{Lay, Len},
    view::View,
};

#[derive(Debug, Clone, PartialEq)]
struct Meter {
    share: f32,
    upright: bool,
}

/// A value from 0 to 1 that changes all the time. It is as long as its room.
///
/// ```
/// doma_toolkit::meter("level", "Level", 0.6);
/// ```
#[track_caller]
pub fn meter(id: impl Into<String>, name: impl Into<String>, share: f32) -> View {
    let share = share.clamp(0.0, 1.0);
    let meter = Meter {
        share,
        upright: false,
    };
    View::of(id, Kit::Meter, meter)
        .name(name)
        .value(format!("{:.0}%", share * 100.0))
}

/// The same from the bottom to the top.
#[track_caller]
pub fn meter_upright(id: impl Into<String>, name: impl Into<String>, share: f32) -> View {
    let mut view = meter(id, name, share);
    let share = share.clamp(0.0, 1.0);
    view.control = Some(Rc::new(Meter {
        share,
        upright: true,
    }));
    view
}

impl Control for Meter {
    fn lay(&self, _: &View, look: &Look) -> Lay {
        let [across, upright] = look.size.meter.thick;
        match self.upright {
            true => Lay {
                width: Some(Len::Px(upright)),
                shrink: Some(0.0),
                ..Lay::default()
            },
            false => Lay {
                height: Some(Len::Px(across)),
                ..Lay::default()
            },
        }
    }

    fn draw(&self, cx: &mut DrawCx) {
        let rect = cx.rect();
        cx.surface_as(Part::Tray, State::Rest, rect);
        let ground = rect.inset(cx.px(1.0));
        cx.fill(ground, cx.color(Paint::GraphGround));
        let inside = ground.inset(cx.px(1.0));
        let sizes = &cx.look.size.meter;
        let (light, gap) = (cx.px(sizes.light), cx.px(sizes.gap));
        let long = if self.upright {
            inside.height
        } else {
            inside.width
        };
        let count = ((long + gap) / (light + gap)).max(1);
        for at in 0..count {
            let part = (at as f32 + 0.5) / count as f32;
            let paint = match part {
                part if part > self.share => Paint::GraphGrid,
                part if part > sizes.too_loud => Paint::OnDarkBrightRed,
                part if part > sizes.loud => Paint::OnDarkBrightYellow,
                _ => Paint::GraphLine,
            };
            // Whatever is left over goes between them, so that they end where the room does.
            let from = (long + gap) * at / count;
            let place = if self.upright {
                Rect::new(
                    inside.x,
                    inside.bottom() - from - light,
                    inside.width,
                    light,
                )
            } else {
                Rect::new(inside.x + from, inside.y, light, inside.height)
            };
            cx.fill(place, cx.color(paint));
        }
    }
}
