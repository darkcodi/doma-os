//! What one sees when nobody is there, on a line of time: one strip for plugged in, and one for on battery. Its steps are about
//! as wide as each other, whether they take 5 minutes or 15. It shows the order.

use crate::desk::Desk;
use crate::pages::saver::Saver;
use crate::pages::saver::times::{Seen, Times, short};
use doma_toolkit::{
    Color, Control, DrawCx, Kit, MeasureCx, Paint, Part, Point, Rect, Size, Space, State, TextSpec,
    Type, View,
};

const LINE: &str = "settings.screen-saver.line";

/// The words before the strips, a strip, and the space between two.
const WORDS: f32 = 64.0;
const STRIP: f32 = 19.0;
const GAP: f32 = 3.0;
/// The key with its words above the strips, and the minutes below them.
const ABOVE: f32 = 18.0;
const BELOW: f32 = 18.0;
/// The first and the last step need less room than the others, because no line with a key crosses them. With many steps, each of
/// them needs all it can get.
const SHORTER: f32 = 0.8;
const MANY: usize = 6;

const NEEDED: &str = "Password needed from here on";
const NEEDED_ON_BATTERY: &str = "On battery, password needed";
const NEEDED_PLUGGED_IN: &str = "Plugged in, password needed";
const NOT_NEEDED: &str = "No password is needed, not even after sleep";

fn words(seen: Seen) -> [&'static str; 2] {
    match seen {
        Seen::Desktop => ["Desktop", "Desktop"],
        Seen::Saver => ["Screen saver", "Saver"],
        Seen::SignIn => ["Sign-in", "Sign-in"],
        Seen::Off => ["Display off", "Off"],
        Seen::Asleep => ["Asleep", "Asleep"],
    }
}

fn colors(seen: Seen) -> (Paint, Paint) {
    match seen {
        Seen::Desktop | Seen::SignIn => (Paint::Desk, Paint::InkDesk),
        Seen::Saver => (Paint::Select, Paint::SelectInk),
        Seen::Off => (Paint::GraphGround, Paint::Light),
        Seen::Asleep => (Paint::Shadow, Paint::Light),
    }
}

/// The names of the strips. A computer without a battery has only one, and no word about batteries.
fn names(times: &[Times]) -> &'static [&'static str] {
    match times.len() {
        2 => &["Plugged in", "On battery"],
        _ => &[""],
    }
}

#[derive(Debug, PartialEq)]
struct Line {
    strips: Vec<Strip>,
    /// The minutes at which something happens in any of them, and 0.
    stops: Vec<u32>,
}

#[derive(Debug, PartialEq)]
struct Strip {
    name: &'static str,
    seen: Vec<(u32, Seen)>,
    locks: Option<u32>,
}

pub fn view(page: &Saver, desk: &Desk) -> View {
    let times = page.times(desk);
    let after_sleep = times.iter().any(|times| times.password.is_some());
    let strips: Vec<Strip> = names(&times)
        .iter()
        .zip(&times)
        .map(|(name, times)| Strip {
            name,
            seen: times.seen(),
            locks: times.locks(after_sleep),
        })
        .collect();
    let of = |strip: &Strip| {
        let seen = strip.seen.iter().map(|(at, _)| *at);
        seen.chain(strip.locks).collect::<Vec<_>>()
    };
    let mut stops: Vec<u32> = strips.iter().flat_map(of).collect();
    stops.sort_unstable();
    stops.dedup();
    let value: Vec<String> = strips.iter().map(in_words).collect();
    let line = Line { strips, stops };
    View::of(LINE, Kit::Image, line)
        .name("When nobody is there")
        .value(value.join(" "))
}

/// The same for whoever doesn't see it: `Plugged in: Desktop, 5 min Screen saver, 10 min password.`
fn in_words(strip: &Strip) -> String {
    let mut moments: Vec<(u32, &str)> = strip
        .seen
        .iter()
        .map(|(at, seen)| (*at, words(*seen)[0]))
        .collect();
    // What asks for it has said so.
    let locks = strip.locks.map(|at| (at, "password needed"));
    moments.extend(locks);
    moments.sort_by_key(|(at, _)| *at);
    let moments = moments.iter().map(|(at, what)| match at {
        0 => what.to_string(),
        at => format!("{} {what}", short(*at)),
    });
    let moments = moments.collect::<Vec<_>>().join(", ");
    let moments = match strip.locks {
        Some(_) => moments,
        None => format!("{moments}, no password needed"),
    };
    match strip.name {
        "" => format!("{moments}."),
        name => format!("{name}: {moments}."),
    }
}

/// Says that nobody ever sees the screen saver, because the display is off or the computer sleeps before it comes.
pub fn too_late(page: &Saver, desk: &Desk) -> Option<String> {
    let times = page.times(desk);
    let hidden: Vec<bool> = times.iter().map(Times::hides_picture).collect();
    let late = "the screen saver comes too late.";
    match hidden.as_slice() {
        [true] | [true, true] => Some("The screen saver comes too late.".into()),
        [true, false] => Some(format!("Plugged in, {late}")),
        [false, true] => Some(format!("On battery, {late}")),
        _ => None,
    }
}

/// Says that the password is turned off for one of the two. Only the profile can say that, and here one tick counts for both.
pub fn only_after_sleep(page: &Saver, desk: &Desk) -> Option<String> {
    let needed: Vec<bool> = (page.times(desk).iter())
        .map(|times| times.password.is_some())
        .collect();
    let after = "a password is only needed after sleep.";
    match needed.as_slice() {
        [false, true] => Some(format!("Plugged in, {after}")),
        [true, false] => Some(format!("On battery, {after}")),
        _ => None,
    }
}

/// A word on a strip, drawn once everything below it is there.
struct Said {
    text: doma_toolkit::TextLayout,
    at: Point,
    ink: Color,
    /// What hides the line with the key, if the word stands on it.
    below: Option<(Rect, Color)>,
}

impl Line {
    /// Where each stop is, between the left and the right end.
    fn places(&self, left: i32, right: i32) -> Vec<i32> {
        let first = if self.stops.len() > MANY {
            1.0
        } else {
            SHORTER
        };
        let steps = (self.stops.len() as f32 - 2.0 + 2.0 * first).max(1.0);
        let whole = (right - left) as f32;
        let before = |at: usize| match at {
            0 => 0.0,
            at => at as f32 - 1.0 + first,
        };
        let stops = 0..self.stops.len();
        stops
            .map(|at| left + (whole * before(at) / steps).round() as i32)
            .collect()
    }
}

impl Control for Line {
    fn measure(&self, _: &View, space: Space, cx: &mut MeasureCx) -> Size {
        let strips = self.strips.len().max(1) as f32;
        let height = ABOVE + strips * STRIP + (strips - 1.0) * GAP + BELOW;
        let width = space.width.limit().unwrap_or_else(|| cx.px(400.0));
        Size::new(width, cx.px(height))
    }

    fn draw(&self, cx: &mut DrawCx) {
        let (rect, line) = (cx.rect(), cx.px(1.0));
        if self.strips.is_empty() {
            return;
        }
        let named = self.strips.iter().any(|strip| !strip.name.is_empty());
        let left = rect.x + if named { cx.px(WORDS) } else { 0 };
        let places = self.places(left, rect.right());
        let x_of = |minute: u32| {
            let at = self.stops.iter().position(|stop| *stop == minute);
            places[at.unwrap_or_default()]
        };
        let ink = cx.color(Paint::Ink);
        let mark = cx.color(Paint::Version);
        let top = rect.y + cx.px(ABOVE);
        // The key stands above the first strip that asks for a password. Its line never crosses one that asks for none.
        let key = self.strips.iter().find_map(|strip| strip.locks);
        let first = self.strips[0].locks;
        let mut above = first.map(|at| (x_of(at), rect.y + cx.px(8.0)));
        let mut y = top;
        for strip in &self.strips {
            let place = Rect::new(left, y, rect.right() - left, cx.px(STRIP));
            let name = cx.lay_out_as(&TextSpec::new(strip.name, Type::Control));
            let at = cx.middle(place, &name);
            cx.text_in(&name, Point::new(rect.x, at), ink);
            let locks = strip.locks.map(x_of);
            self.strip(strip, place, locks, &x_of, cx);
            // From the key down to the first strip that has it. The next ones have the line, too, if it is at the same place.
            if let (Some((x, from)), Some(own)) = (above, locks)
                && x == own
            {
                cx.fill(Rect::from_edges(x, from, x + line, place.y), mark);
            }
            above = locks.map(|x| (x, place.bottom()));
            y = place.bottom() + cx.px(GAP);
        }
        let bottom = y - cx.px(GAP);
        self.minutes(&places, left, bottom, cx);
        self.key(key.map(x_of), left, cx);
    }
}

impl Line {
    fn strip(
        &self,
        strip: &Strip,
        place: Rect,
        locks: Option<i32>,
        x_of: &impl Fn(u32) -> i32,
        cx: &mut DrawCx,
    ) {
        let line = cx.px(1.0);
        cx.surface_as(Part::Sunk, State::Rest, place);
        let inner = place.inset(2 * line);
        let light = cx.color(Paint::Light);
        let mut said: Vec<Said> = Vec::new();
        for (number, (from, seen)) in strip.seen.iter().enumerate() {
            let start = if number == 0 { inner.x } else { x_of(*from) };
            let next = strip.seen.get(number + 1).map(|(at, _)| x_of(*at));
            let end = next.unwrap_or(inner.right());
            let part = Rect::from_edges(start, inner.y, end, inner.bottom());
            if part.is_empty() {
                continue;
            }
            let (ground, ink) = colors(*seen);
            let (ground, ink) = (cx.color(ground), cx.color(ink));
            cx.fill(part, ground);
            if number > 0 {
                cx.fill(Rect::new(part.x, part.y, line, part.height), light);
            }
            // The words stand beside the line with the key if there is room, before it or after it. Otherwise they stand on it.
            let rooms = match locks.filter(|x| *x > part.x && *x < part.right()) {
                Some(x) => vec![
                    Rect::from_edges(part.x, part.y, x, part.bottom()),
                    Rect::from_edges(x + line, part.y, part.right(), part.bottom()),
                    part,
                ],
                None => vec![part],
            };
            let found = words(*seen).into_iter().find_map(|words| {
                let text = cx.lay_out_as(&TextSpec::new(words, Type::Control));
                let wide = text.size().width;
                let room = rooms.iter().find(|room| wide + 2 * line <= room.width)?;
                let x = room.x + (room.width - wide + line) / 2;
                let at = Point::new(x, cx.middle(*room, &text));
                let below = Rect::new(x - line, room.y, wide + 2 * line, room.height);
                let below = (rooms.len() > 1 && *room == part).then_some((below, ground));
                Some(Said {
                    text,
                    at,
                    ink,
                    below,
                })
            });
            said.extend(found);
        }
        if let Some(x) = locks {
            let mark = cx.color(Paint::Version);
            cx.fill(Rect::new(x, place.y, line, place.height), mark);
        }
        for one in said {
            if let Some((place, ground)) = one.below {
                cx.fill(place, ground);
            }
            cx.text_in(&one.text, one.at, one.ink);
        }
    }

    /// The minutes, each below its place.
    fn minutes(&self, places: &[i32], left: i32, bottom: i32, cx: &mut DrawCx) {
        let (rect, line) = (cx.rect(), cx.px(1.0));
        let ink = cx.color(Paint::Ink);
        let mut free = left;
        for (stop, x) in self.stops.iter().zip(places) {
            cx.fill(Rect::new(*x, bottom + line, line, cx.px(3.0)), ink);
            let words = match stop {
                0 => "Now".to_owned(),
                stop => short(*stop),
            };
            let words = cx.lay_out_as(&TextSpec::new(words, Type::Control));
            let wide = words.size().width;
            let at = (x - wide / 2).min(rect.right() - wide).max(free);
            cx.text_in(&words, Point::new(at, bottom + cx.px(3.0)), ink);
            free = at + wide + cx.px(4.0);
        }
    }

    /// The key at this place, or that no password is needed.
    fn key(&self, x: Option<i32>, left: i32, cx: &mut DrawCx) {
        let rect = cx.rect();
        let ink = cx.color(Paint::Ink);
        let needed: Vec<bool> = (self.strips.iter())
            .map(|strip| strip.locks.is_some())
            .collect();
        let words = match needed.as_slice() {
            [true, false] => NEEDED_PLUGGED_IN,
            [false, true] => NEEDED_ON_BATTERY,
            _ if x.is_some() => NEEDED,
            _ => NOT_NEEDED,
        };
        let words = cx.lay_out_as(&TextSpec::new(words, Type::Control));
        let wide = words.size().width;
        let sign = cx.px(16.0);
        let Some(x) = x else {
            let row = Rect::new(left, rect.y, wide, sign);
            let y = cx.middle(row, &words);
            return cx.text_in(&words, Point::new(left, y), ink);
        };
        let sign = Rect::new(x - sign / 2, rect.y, sign, sign);
        cx.icon("key", 16.0, Default::default(), sign);
        let after = sign.right() + cx.px(3.0);
        let at = if after + wide <= rect.right() {
            after
        } else {
            sign.x - cx.px(3.0) - wide
        };
        let y = cx.middle(sign, &words);
        cx.text_in(&words, Point::new(at, y), ink);
    }
}
