//! What two fingers push goes on for a moment after they are lifted, and slows down until it stands.
//!
//! Each picture moves it to where it is by then, so it is as smooth as the display. While it is too slow for a new
//! picture each time, an alarm waits for the next whole pixel. Once it stands, nothing wakes up any more.

use std::time::{Duration, Instant};

use super::{Alarm, Host, Mark, WinId};
use crate::control::Input;

/// In this many seconds it slows down to about a third. Apps made with GTK take as long.
const SLOWS: f64 = 0.25;
/// Only how the fingers moved at the end counts, in milliseconds.
const LATELY: u32 = 100;
/// Whoever rests this long before lifting them wants it to stand.
const RESTED: u32 = 60;
/// Logical pixels per second: less than this was no push, more is a mistake of the device, and below the last one it
/// stands.
const LEAST: f64 = 100.0;
const MOST: f64 = 6000.0;
const STANDS: f64 = 20.0;
/// When to look again if a picture should have come and didn't, because what moved looks the same as before.
const LOOK_AGAIN: Duration = Duration::from_millis(40);
/// The same for what moves by itself and has not yet got to its next place, because the display is faster than it is.
const SOON: Duration = Duration::from_millis(4);

/// Two fingers on the touchpad.
#[derive(Debug, Default)]
pub(crate) struct Fingers {
    /// What they scrolled last.
    pub key: Option<u64>,
    /// When and how far, in logical pixels.
    way: Vec<(u32, f64, f64)>,
}

impl Fingers {
    fn moved(&mut self, dx: f64, dy: f64, time: u32) {
        self.way
            .retain(|(then, ..)| time.wrapping_sub(*then) <= LATELY);
        self.way.push((time, dx, dy));
    }

    /// Logical pixels per second at the end. `used` says what each movement did to what was scrolled.
    fn speed(&self, lifted: u32, used: impl Fn(f64, f64) -> (f64, f64)) -> Option<(f64, f64)> {
        let (last, ..) = self.way.last()?;
        // Two fingers rarely leave at the same moment, and nothing is said about the one that is left. So this time doesn't
        // make them slower, unless it is long.
        if lifted.wrapping_sub(*last) > RESTED {
            return None;
        }
        let (first, ..) = self.way.first()?;
        // What the first one says happened before it.
        let ways = self.way.iter().skip(1).map(|(_, dx, dy)| used(*dx, *dy));
        let (x, y) = ways.fold((0.0, 0.0), |all, way| (all.0 + way.0, all.1 + way.1));
        let seconds = f64::from(last.wrapping_sub(*first)) / 1000.0;
        (seconds > 0.0).then_some((x / seconds, y / seconds))
    }
}

/// Something that goes on by itself.
#[derive(Debug)]
pub(crate) struct Glide {
    key: u64,
    /// At the beginning, in logical pixels per second.
    speed: (f64, f64),
    since: Instant,
    /// How far it has gone, in logical pixels, but always whole physical ones.
    done: (f64, f64),
}

impl Glide {
    /// How far one of its two ways leads until then.
    fn far(speed: f64, seconds: f64) -> f64 {
        speed * SLOWS * (1.0 - (-seconds / SLOWS).exp())
    }

    /// When it will be this far on that way, in seconds. Never, if it stands before.
    fn when(speed: f64, far: f64) -> Option<f64> {
        let part = far / (speed * SLOWS);
        (part < 1.0).then(|| -SLOWS * (1.0 - part).ln())
    }

    fn stands(&self, seconds: f64) -> bool {
        self.speed.0.hypot(self.speed.1) * (-seconds / SLOWS).exp() < STANDS
    }

    /// When its place is another whole pixel than now, in seconds.
    fn next(&self, scale: f64) -> Option<f64> {
        let ways = [(self.speed.0, self.done.0), (self.speed.1, self.done.1)];
        ways.into_iter()
            .filter(|(speed, _)| *speed != 0.0)
            .filter_map(|(speed, done)| Glide::when(speed, done + 0.5f64.copysign(speed) / scale))
            .reduce(f64::min)
    }
}

impl Host {
    /// These controls want to be asked before the next picture.
    pub(super) fn goes_on(&mut self, at: usize, mut keys: Vec<u64>) {
        keys.dedup();
        let since = (!keys.is_empty()).then(|| self.clock.now());
        let win = &mut self.wins[at];
        (win.again, win.again_since) = (keys, since);
        if since.is_some() {
            // Where nothing looks different yet, the display asks for no picture.
            let wait = match win.damage.is_empty() {
                true => SOON,
                false => LOOK_AGAIN,
            };
            let id = win.id;
            self.alarm(wait, Alarm::Again(id));
        }
    }

    /// Tells the controls that move by themselves how much time has passed. This is done once for each picture.
    pub(super) fn go_on(&mut self, at: usize) {
        let win = &mut self.wins[at];
        let Some(since) = win.again_since else { return };
        let passed = self.clock.now().saturating_duration_since(since);
        if passed.is_zero() {
            return;
        }
        let id = win.id;
        win.again_since = None;
        for key in std::mem::take(&mut win.again) {
            if let Some(win) = self.at(id)
                && let Some(element) = self.wins[win].element(key)
            {
                self.dispatch_one(win, element, &Input::Again(passed));
            }
            if let Some(win) = self.at(id) {
                self.wins[win].needs(Mark::Paint);
            }
        }
    }

    /// Two fingers moved on the touchpad, in logical pixels. The time is in milliseconds, from any beginning.
    pub fn fingers_moved(&mut self, id: WinId, dx: f64, dy: f64, time: u32) {
        self.stop_gliding(id);
        let Some(at) = self.at(id) else { return };
        self.wins[at]
            .fingers
            .get_or_insert_with(Fingers::default)
            .moved(dx, dy, time);
        self.scroll(id, dx, dy);
    }

    /// The two fingers are gone, and what they pushed goes on.
    pub fn fingers_lifted(&mut self, id: WinId, time: u32) {
        let Some(at) = self.at(id) else { return };
        let Some(fingers) = self.wins[at].fingers.take() else {
            return;
        };
        // In a menu, another line would come under the pointer with every picture.
        if self.menu_depth(id).is_some() {
            return;
        }
        let Some(key) = fingers.key else { return };
        let win = &self.wins[at];
        let scroll = win
            .element(key)
            .and_then(|element| win.elements[element].view.scroll);
        let Some(scroll) = scroll else { return };
        let speed = fingers.speed(time, |x, y| match (scroll.across, scroll.down) {
            (true, true) => (x, y),
            (false, _) => (0.0, y),
            // As with a wheel, there is only one way to go.
            (true, false) => (if x == 0.0 { y } else { x }, 0.0),
        });
        let Some(speed) = speed else { return };
        let fast = speed.0.hypot(speed.1);
        if fast < LEAST {
            return;
        }
        let part = (MOST / fast).min(1.0);
        self.wins[at].glide = Some(Glide {
            key,
            speed: (speed.0 * part, speed.1 * part),
            since: self.clock.now(),
            done: (0.0, 0.0),
        });
        self.glide_on(at);
    }

    /// Somebody touched something, so what glides stands where it was seen last.
    pub fn stop_gliding(&mut self, id: WinId) {
        if let Some(at) = self.at(id) {
            self.wins[at].glide = None;
        }
        self.alarms.retain(|(_, alarm)| *alarm != Alarm::Glide(id));
    }

    /// Moves what glides to where it is by now. This is done once for each picture.
    pub(super) fn glide_on(&mut self, at: usize) {
        let now = self.clock.now();
        let win = &mut self.wins[at];
        // Whatever else scrolls takes its place, so it is put back below.
        let Some(mut glide) = win.glide.take() else {
            return;
        };
        let (id, scale) = (win.id, f64::from(win.scale));
        let Some(element) = win.element(glide.key) else {
            return;
        };
        let Some(scrolled) = win.elements[element].scroll else {
            return;
        };
        let seconds = now.saturating_duration_since(glide.since).as_secs_f64();
        let step = |speed: f64, done: &mut f64| {
            if speed == 0.0 {
                return 0;
            }
            let step = ((Glide::far(speed, seconds) - *done) * scale).round();
            *done += step / scale;
            step as i32
        };
        let x = step(glide.speed.0, &mut glide.done.0);
        let y = step(glide.speed.1, &mut glide.done.1);
        // One way may be at its end while the other one goes on.
        let most = scrolled.most();
        let to = |from: i32, step: i32, most: i32, speed: &mut f64| {
            let to = (from + step).clamp(0, most);
            if step != 0 && to == from {
                *speed = 0.0;
            }
            to
        };
        let x = to(scrolled.at.x, x, most.x, &mut glide.speed.0);
        let y = to(scrolled.at.y, y, most.y, &mut glide.speed.1);
        let moved = self.scroll_to(at, element, x, y);
        if glide.stands(seconds) {
            return;
        }
        let Some(next) = glide.next(scale) else {
            return;
        };
        // Rounding can say that it isn't quite there when it should be.
        let next = Duration::from_secs_f64((next - seconds).max(0.001));
        // The display asks for the next picture by itself.
        let wait = if moved { next.max(LOOK_AGAIN) } else { next };
        self.alarm(wait, Alarm::Glide(id));
        self.wins[at].glide = Some(glide);
    }
}
