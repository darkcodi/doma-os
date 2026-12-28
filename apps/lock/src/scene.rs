//! The picture that covers every display while nobody is there.
//!
//! **[`draw`] is the only place that knows what it looks like.** It gets a display and the time of day, and is asked again once a
//! minute, and not at all while the displays are off. The rest of Doma only decides when the picture comes and goes. What it
//! shows until the owner has chosen one: the blue of the desktop, and what time it is.

use crate::clock::Clock;
use crate::cover::Words;
use doma_profile::Scene;
use doma_toolkit::{Control, DrawCx, Kit, Paint, Point, TextSpec, Type, View};

/// The picture, as large as the display.
pub fn scene(words: Words, shows: Scene, clock: &Clock) -> View {
    let picture = Picture {
        shows,
        clock: clock.clone(),
    };
    View::of(words.id("picture"), Kit::Image, picture)
        .name(clock.time.as_str())
        .pinned(0, 0, 0, 0)
}

#[derive(Debug, PartialEq)]
struct Picture {
    shows: Scene,
    clock: Clock,
}

impl Control for Picture {
    fn draw(&self, cx: &mut DrawCx) {
        draw(cx, self.shows, &self.clock);
    }
}

/// Draws the picture for a display of the size `cx.rect()`, at this time. `clock.minutes` says how late it is. So far, every
/// scene is the blue of the desktop, and what time it is.
pub fn draw(cx: &mut DrawCx, _shows: Scene, clock: &Clock) {
    let room = cx.rect();
    let (ground, ink) = (cx.color(Paint::Desk), cx.color(Paint::InkDesk));
    cx.fill(room, ground);
    let time = cx.lay_out_as(&TextSpec::new(clock.time.as_str(), Type::Heading));
    let date = cx.lay_out_as(&TextSpec::new(clock.date.as_str(), Type::Control));
    let height = time.size().height + date.size().height;
    let top = room.y + (room.height - height) / 2;
    let middle = |width: i32| room.x + (room.width - width) / 2;
    cx.text_in(&time, Point::new(middle(time.size().width), top), ink);
    let below = top + time.size().height;
    cx.text_in(&date, Point::new(middle(date.size().width), below), ink);
}
