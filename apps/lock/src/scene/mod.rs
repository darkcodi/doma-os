//! What covers every display while nobody is there.
//!
//! | Module | What it draws |
//! | --- | --- |
//! | `street` | The street at night, which every profile begins with. Everybody is at home except you |
//! | `village` | The village from above, in the light of the real hour |
//! | `harbor` | The lighthouse. Its beam goes on by one step each minute |
//! | `pen` | Shapes, lights and skies, for all of them |
//! | `sun` | When the sun rises here today |
//!
//! [`paint`] makes a whole picture and takes its time, so it belongs into a thread, see [`crate::behind`]. [`draw`] is for a small
//! one inside of a window. **Every picture only depends on the clock and on what is typed,** so nothing here has to remember
//! anything, and nothing moves in between two minutes.

mod harbor;
mod pen;
mod street;
mod sun;
mod village;

use crate::behind::Shown;
use crate::clock::Clock;
use doma_look::Color;
use doma_profile::Scene;
use doma_toolkit::{Control, DrawCx, Kit, Paint, Picture, Point, Rect, TextSpec, Type, View};
pub(crate) use pen::Dice;
use std::cell::RefCell;
use std::sync::Arc;

/// Your three houses have so many windows, and each letter of the password lights two of them.
pub const YOUR_WINDOWS: usize = 8;

/// What a picture depends on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Moment {
    /// 21.78 is 21:47.
    pub hour: f64,
    /// How many windows of the others have a light, from 0 to 1.
    pub awake: f64,
    /// The minute of the day by which a window goes on or off that has nothing to do with `awake`. `None` leaves them alone.
    pub minute: Option<u16>,
    /// When the sun rises and sets here today, as `hour`.
    pub sun: (f64, f64),
    pub winter: bool,
    /// By how many pixels everything has moved aside.
    pub aside: u16,
    /// Somebody is there: the lamp over the door of your house in the middle.
    pub back: bool,
    /// How many of the [`YOUR_WINDOWS`] have a light.
    pub lit: usize,
}

impl Moment {
    /// This time of the day, and nobody is at home in your houses.
    pub fn at(clock: &Clock) -> Moment {
        let hour = f64::from(clock.minutes) / 60.0;
        let place = sun::Place::of(clock);
        Moment {
            hour,
            awake: awake(hour),
            minute: Some(clock.minutes),
            sun: place.sun(clock.day),
            winter: place.is_winter(clock.day),
            aside: aside(clock.minutes),
            back: false,
            lit: 0,
        }
    }

    /// Somebody is in front of the dialog and has typed so many letters. **After four of them nothing more happens,** so that
    /// nobody across the room learns how long a password is.
    pub fn with_letters(self, letters: usize) -> Moment {
        Moment {
            back: true,
            lit: letters.saturating_mul(2).min(YOUR_WINDOWS),
            ..self
        }
    }

    /// Whether there is light behind the window with this number, of those that aren't yours. Each has its own evening. And every
    /// minute, one of them lights up or goes dark for no reason that anybody could see from outside.
    fn is_lit(&self, window: u64, street: u64) -> bool {
        let mut dice = Dice(window * street);
        dice.roll();
        let usual = dice.roll() < self.awake;
        let is_other = self.minute.is_some_and(|minute| {
            // One begins with every even minute and lasts for five, so another one ends with every odd one.
            let begin = u64::from(minute & !1);
            let running = [0, 2, 4].map(|ago| begin.checked_sub(ago));
            let lasts = running.into_iter().flatten();
            lasts
                .filter(|begin| u64::from(minute) < begin + 5)
                .any(|begin| (Dice(begin + 1).roll() * WINDOWS) as u64 + 1 == window)
        });
        usual != is_other
    }

    /// The middle of the picture. In a high one there is only room for a part of it, and `yours`, how far your houses are from the
    /// middle, comes into view.
    fn middle(&self, w: f64, pixel: f64, yours: f64) -> f64 {
        let narrow = ((WIDE_ENOUGH - w) / (WIDE_ENOUGH - 420.0)).clamp(0.0, 1.0);
        w / 2.0 + f64::from(self.aside) * pixel - yours * narrow
    }
}

/// About as many windows as a street has.
const WINDOWS: f64 = 190.0;
/// A picture is 720 high. From this width on, everything has its place.
const WIDE_ENOUGH: f64 = 900.0;

/// So many times as wide as high. Nobody has such a display, and what isn't there anyway shouldn't take minutes.
const WIDEST: u32 = 8;

/// How many people have a light on. In the evening most, at three in the morning hardly any.
fn awake(hour: f64) -> f64 {
    const DAY: [(f64, f64); 11] = [
        (0.0, 0.28),
        (3.25, 0.05),
        (4.5, 0.06),
        (6.83, 0.62),
        (8.0, 0.75),
        (10.0, 0.56),
        (15.0, 0.56),
        (19.08, 0.86),
        (20.5, 0.78),
        (22.17, 0.55),
        (24.0, 0.28),
    ];
    let next = DAY.iter().position(|(at, _)| *at > hour).unwrap_or(10);
    let ((a, from), (b, to)) = (DAY[next - 1], DAY[next]);
    from + (to - from) * (hour - a) / (b - a)
}

/// The whole picture goes one pixel to the side each minute, for an hour, and then back. No bright edge stays in one place for long,
/// and nobody notices.
pub fn aside(minutes: u16) -> u16 {
    let minute = minutes % 120;
    minute.min(120 - minute)
}

/// Whether this is a drawing of Doma, or a color or a photo.
pub fn is_drawn(shows: Scene) -> bool {
    matches!(
        shows,
        Scene::DomaStreet | Scene::Village | Scene::Lighthouse
    )
}

/// Whether the time stands at the top. It is where the picture has the least to show.
pub fn has_time_above(shows: Scene) -> bool {
    !matches!(shows, Scene::Village | Scene::Lighthouse)
}

/// A drawing of Doma for a display of this size, or `None` for the others. Takes a tenth of a second or more.
pub fn paint(shows: Scene, width: u32, height: u32, now: &Moment) -> Option<Picture> {
    let whole = Rect::new(0, 0, width as i32, height as i32);
    drawing(shows, width, height, now)?.part(whole)
}

/// Where your houses are, with everything their light falls on. Only this part differs between two [`Moment`]s with other letters.
pub fn yours(shows: Scene, width: u32, height: u32, now: &Moment) -> Option<Rect> {
    let (w, pixel) = units(width, height);
    let (x, y, wide, high) = match shows {
        Scene::DomaStreet => street::yours(w, pixel, now),
        Scene::Village => village::yours(w, pixel, now),
        Scene::Lighthouse => harbor::yours(w, pixel, now),
        _ => return None,
    };
    let px = |at: f64| (at / pixel).round() as i32;
    let part = Rect::from_edges(px(x), px(y), px(x + wide), px(y + high));
    Some(part.intersect(Rect::new(0, 0, width as i32, height as i32)))
}

/// The same as [`paint`], but only this part of it.
pub fn paint_part(
    shows: Scene,
    width: u32,
    height: u32,
    now: &Moment,
    part: Rect,
) -> Option<Picture> {
    drawing(shows, width, height, now)?.part(part)
}

/// How wide the picture is if it is 720 high, and how large a pixel is in that measure.
fn units(width: u32, height: u32) -> (f64, f64) {
    let pixel = 720.0 / f64::from(height.max(1));
    (f64::from(width) * pixel, pixel)
}

fn drawing(shows: Scene, width: u32, height: u32, now: &Moment) -> Option<pen::Svg> {
    if width > WIDEST * height {
        return None;
    }
    let (w, pixel) = units(width, height);
    Some(match shows {
        Scene::DomaStreet => street::draw(w, pixel, now),
        Scene::Village => village::draw(w, pixel, now),
        Scene::Lighthouse => harbor::draw(w, pixel, now),
        Scene::None | Scene::Photos | Scene::Blue => return None,
    })
}

/// A whole display: the picture, or plain blue where there is none, and the time in a corner if `clock` says it.
pub fn cover(id: String, shows: Scene, shown: Option<Shown>, clock: Option<&Clock>) -> View {
    let time = clock.map(|clock| clock.time.clone()).unwrap_or_default();
    // What can be seen now, for whoever can't see it.
    let what = shown.as_ref().map_or(Scene::Blue, |_| shows);
    let cover = Cover {
        shows,
        shown,
        clock: clock.cloned(),
    };
    View::of(id, Kit::Image, cover)
        .name(time)
        .value(what.title())
        .pinned(0, 0, 0, 0)
}

#[derive(Debug, PartialEq)]
struct Cover {
    shows: Scene,
    shown: Option<Shown>,
    clock: Option<Clock>,
}

impl Control for Cover {
    fn draw(&self, cx: &mut DrawCx) {
        let room = cx.rect();
        let desk = cx.color(Paint::Desk);
        match &self.shown {
            Some(shown) => {
                cx.picture(shown.picture.clone(), room);
                if let Some((part, lights)) = &shown.lights {
                    cx.picture(lights.clone(), part.translate(room.x, room.y));
                }
            }
            None => cx.fill(room, desk),
        }
        if let Some(clock) = &self.clock {
            self.time(clock, cx);
        }
    }
}

impl Cover {
    /// The time and the day, large enough to read from a chair.
    fn time(&self, clock: &Clock, cx: &mut DrawCx) {
        let room = cx.rect();
        let time = cx.lay_out_as(&TextSpec::new(clock.time.as_str(), Type::Banner));
        let date = cx.lay_out_as(&TextSpec::new(clock.date.as_str(), Type::StripeVersion));
        let left = room.x + cx.px(34.0) + i32::from(aside(clock.minutes));
        let picture = self.shown.as_ref().map(|shown| &shown.picture);
        // Without a picture, the time is where that of the first one is.
        let line = match picture.is_none() || has_time_above(self.shows) {
            true => room.y + cx.px(24.0) + time.size().height,
            false => room.bottom() - cx.px(30.0) - date.size().height,
        };
        let is_bright = picture.is_none_or(|picture| {
            let [r, g, b, _] = picture.pixel(
                40.min(picture.width - 1),
                picture.height.saturating_sub(40).min(picture.height - 1),
            );
            u32::from(r) + u32::from(g) + u32::from(b) > 260
        });
        let is_photo = picture.is_some() && !is_drawn(self.shows);
        // White by day. At night less is enough, and easier on the display.
        let (first, second) = match is_bright || is_photo {
            true => (light(255, 255, 255), light(236, 244, 252)),
            false => (light(222, 232, 248), light(178, 200, 234)),
        };
        for (text, at, ink) in [
            (&time, Point::new(left, line - time.size().height), first),
            (&date, Point::new(left + cx.px(1.0), line), second),
        ] {
            if is_photo {
                // Nobody knows how bright a photo is there.
                let by = cx.px(1.0).max(1);
                let shadow = Color {
                    a: 170,
                    ..light(0, 0, 0)
                };
                cx.text_in(text, Point::new(at.x + by, at.y + by), shadow);
            }
            cx.text_in(text, at, ink);
        }
    }
}

/// The time belongs to the drawing it stands in, and so do its colors.
const fn light(r: u8, g: u8, b: u8) -> Color {
    Color { r, g, b, a: 255 }
}

thread_local! {
    /// The last small picture. The window around it is drawn again and again.
    static SMALL: RefCell<Option<(Scene, Clock, Arc<Picture>)>> = const { RefCell::new(None) };
}

/// Draws the picture small, into `cx.rect()`, at this time of the day: for the monitor in Display Properties. Without the time in
/// the corner, which nobody could read there. Photos aren't drawn here, they need [`crate::photos`] and a thread. What isn't drawn
/// is plain blue.
pub fn draw(cx: &mut DrawCx, shows: Scene, clock: &Clock) {
    let room = cx.rect();
    let (width, height) = (room.width.max(1) as u32, room.height.max(1) as u32);
    let known = SMALL.with_borrow(|small| {
        let (what, when, picture) = small.as_ref()?;
        let is_it =
            *what == shows && when == clock && (picture.width, picture.height) == (width, height);
        is_it.then(|| picture.clone())
    });
    let picture = known.or_else(|| {
        let moment = Moment {
            aside: 0,
            ..Moment::at(clock)
        };
        let picture = Arc::new(paint(shows, width, height, &moment)?);
        SMALL.set(Some((shows, clock.clone(), picture.clone())));
        Some(picture)
    });
    match picture {
        Some(picture) => cx.picture(picture, room),
        None => cx.fill(room, cx.color(Paint::Desk)),
    }
}

#[cfg(test)]
mod tests;
