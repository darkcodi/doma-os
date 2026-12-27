//! What follows the pointer: the pencil, the brush, the eraser and the spray can.

use std::{collections::HashMap, ops::Range, sync::Arc};

use kurbo::{BezPath, Point, Shape, Vec2};

use crate::{
    image::{Image, Pixel, SIDE, over},
    raster::cover,
};

/// What touches the paper.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tip {
    /// One pixel, with hard edges.
    Pencil,
    Round,
    Square,
    /// A broad pen, held like this: `/`.
    Slash,
    /// And like this: `\`.
    Backslash,
}

/// A line that grows with each movement of the pointer.
///
/// How much of a pixel is covered is kept beside the picture. So a line that crosses itself is as smooth there as elsewhere, and
/// one that is drawn slowly is no thicker than a quick one.
pub struct Stroke {
    tip: Tip,
    size: f64,
    color: Pixel,
    /// The picture without this line.
    before: Image,
    covered: HashMap<(i32, i32), Box<[u8; SIDE * SIDE]>>,
    /// The last places of the pointer, at most three.
    way: Vec<Point>,
    /// Where the last piece began.
    last: Option<Point>,
}

impl Stroke {
    /// Begins a line, and makes its first dot.
    pub fn new(tip: Tip, size: f64, color: Pixel, at: Point, image: &mut Image) -> Stroke {
        let mut stroke = Stroke {
            tip,
            size,
            color,
            before: image.clone(),
            covered: HashMap::new(),
            way: vec![at],
            last: None,
        };
        stroke.sweep(at, at, image);
        stroke
    }

    /// The pointer went on. What is between the last two places comes with [`finish`](Stroke::finish), because only the next
    /// one says how the line bends.
    pub fn go(&mut self, to: Point, image: &mut Image) {
        if self.way.last() == Some(&to) {
            return;
        }
        self.way.push(to);
        if let [.., a, b, c] = self.way[..] {
            let before = self.way.len().checked_sub(4).map_or(a, |at| self.way[at]);
            self.bend(before, a, b, c, image);
        }
        if self.way.len() > 3 {
            self.way.remove(0);
        }
    }

    /// Draws the end, up to where the pointer is.
    pub fn finish(&mut self, image: &mut Image) {
        if let [.., a, b] = self.way[..] {
            let before = self.way.len().checked_sub(3).map_or(a, |at| self.way[at]);
            self.bend(before, a, b, b, image);
        }
    }

    /// The same without changing this one, for a line that isn't finished.
    pub fn with_end(&self, image: &Image) -> Image {
        let mut image = image.clone();
        if let [.., a, b] = self.way[..] {
            let mut end = Stroke {
                before: self.before.clone(),
                covered: HashMap::new(),
                way: Vec::new(),
                ..*self
            };
            // Only the tiles that the end touches have to know what is covered already.
            let reach = self.size + (b - a).hypot() + 2.0;
            let near = |from: i32, at: f64| {
                let from = f64::from(from * SIDE as i32);
                at > from - reach && at < from + SIDE as f64 + reach
            };
            for (place, tile) in &self.covered {
                if near(place.0, a.x) && near(place.1, a.y) {
                    end.covered.insert(*place, tile.clone());
                }
            }
            let before = self.way.len().checked_sub(3).map_or(a, |at| self.way[at]);
            end.bend(before, a, b, b, &mut image);
        }
        image
    }

    /// From `a` to `b`, on a curve through all four places, so that a quick circle is round although the mouse has said only a
    /// few times where it was.
    fn bend(&mut self, before: Point, a: Point, b: Point, after: Point, image: &mut Image) {
        let length = (b - a).hypot();
        let steps = if length < 6.0 {
            1
        } else {
            ((length / 3.0) as usize).clamp(2, 64)
        };
        // Bends that would overshoot, because the places are unevenly far apart, are held back.
        let limit = |way: Vec2| {
            let far = way.hypot();
            if far > length {
                way * (length / far)
            } else {
                way
            }
        };
        let out = limit((b - before) / 2.0);
        let into = limit((after - a) / 2.0);
        let mut last = a;
        for step in 1..=steps {
            let t = step as f64 / steps as f64;
            let (two, three) = (t * t, t * t * t);
            let next = (a.to_vec2() * (2.0 * three - 3.0 * two + 1.0)
                + out * (three - 2.0 * two + t)
                + b.to_vec2() * (-2.0 * three + 3.0 * two)
                + into * (three - two))
                .to_point();
            self.sweep(last, next, image);
            last = next;
        }
    }

    /// Moves the tip in a straight line.
    fn sweep(&mut self, from: Point, to: Point, image: &mut Image) {
        match self.tip {
            Tip::Pencil => {
                for (x, y) in steps(from, to) {
                    image.set(x, y, self.color);
                }
            }
            Tip::Round => self.sweep_round(from, to, image),
            tip => {
                // Two pieces that only touch would leave a notch between them, so each begins where the last one did.
                let last = self.last.filter(|last| {
                    let (before, now) = (from - *last, to - from);
                    before.dot(now) > 0.97 * before.hypot() * now.hypot()
                });
                self.last = Some(from);
                let path = trace(tip, self.size, last.into_iter().chain([from, to]));
                let size = (image.width(), image.height());
                cover(&path, size, |y, start, end, part| {
                    self.touch(image, y, start..end, |_| part);
                });
            }
        }
    }

    /// Each pixel is covered by how near its middle is to the way. Unlike areas, that has no seams between two pieces.
    fn sweep_round(&mut self, from: Point, to: Point, image: &mut Image) {
        let reach = self.size / 2.0 + 0.5;
        let way = to - from;
        let length = way.hypot2();
        let (width, height) = (f64::from(image.width()), f64::from(image.height()));
        let part = |a: f64, b: f64, limit: f64| {
            let start = (a.min(b) - reach).floor().max(0.0);
            start as i32..(a.max(b) + reach).ceil().clamp(0.0, limit) as i32
        };
        for y in part(from.y, to.y, height) {
            self.touch(image, y, part(from.x, to.x, width), |x| {
                let at = Point::new(f64::from(x) + 0.5, f64::from(y) + 0.5) - from;
                let along = if length > 0.0 {
                    (at.dot(way) / length).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                ((reach - (at - way * along).hypot()).clamp(0.0, 1.0) * 255.0).round() as u8
            });
        }
    }

    /// Covers these pixels of a row at least as much as `part` says.
    fn touch(&mut self, image: &mut Image, y: i32, row: Range<i32>, part: impl Fn(i32) -> u8) {
        const LONG: i32 = SIDE as i32;
        let (color, mut x) = (self.color, row.start);
        while x < row.end {
            let place = (x / LONG, y / LONG);
            let stop = row.end.min((place.0 + 1) * LONG);
            let first = (y % LONG * LONG - place.0 * LONG) as isize;
            let at = |x: i32| (first + x as isize) as usize;
            let mask = self.covered.entry(place);
            let mask = mask.or_insert_with(|| Box::new([0; SIDE * SIDE]));
            let more = |x: &i32| part(*x) > mask[at(*x)];
            if let (Some(from), Some(last)) = ((x..stop).find(more), (x..stop).rev().find(more)) {
                let below = self.before.tile(place.0 as usize, place.1 as usize);
                image.row(y, from, last + 1, |from, pixels| {
                    for (x, pixel) in (from..).zip(pixels) {
                        let part = part(x);
                        if part > mask[at(x)] {
                            mask[at(x)] = part;
                            *pixel = below.map_or(color, |tile| over(tile[at(x)], color, part));
                        }
                    }
                });
            }
            x = stop;
        }
    }
}

/// All pixels between two places, each of them once.
pub fn steps(from: Point, to: Point) -> impl Iterator<Item = (i32, i32)> {
    let whole = |at: Point| (at.x.floor() as i32, at.y.floor() as i32);
    let (from, to) = (whole(from), whole(to));
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let count = dx.abs().max(dy.abs());
    (0..=count).map(move |step| {
        let part = |length: i32| {
            let all = i64::from(length) * 2 * i64::from(step) + i64::from(count);
            all.div_euclid(2 * i64::from(count.max(1))) as i32
        };
        (from.0 + part(dx), from.1 + part(dy))
    })
}

/// The shape of a tip at a place. Squares stand on whole pixels, so that they are sharp.
pub fn outline(tip: Tip, size: f64, at: Point) -> Vec<Point> {
    let half = size / 2.0;
    match tip {
        Tip::Pencil | Tip::Square => {
            // The pointer is in the middle of a pixel. A quarter more, so that the smallest error can't move an edge.
            let start = |at: f64| (at - half + 0.25).floor();
            let (x, y) = (start(at.x), start(at.y));
            vec![
                Point::new(x, y),
                Point::new(x + size, y),
                Point::new(x + size, y + size),
                Point::new(x, y + size),
            ]
        }
        Tip::Round => {
            let corners = ((half * 3.0) as usize).clamp(12, 96);
            let one =
                |at: usize| Vec2::from_angle(std::f64::consts::TAU * at as f64 / corners as f64);
            (0..corners).map(|corner| at + one(corner) * half).collect()
        }
        Tip::Slash | Tip::Backslash => {
            let sign = if tip == Tip::Slash { -1.0 } else { 1.0 };
            let long = Vec2::new(half, half * sign);
            let thin = Vec2::new(0.6, -0.6 * sign);
            vec![
                at - long - thin,
                at - long + thin,
                at + long + thin,
                at + long - thin,
            ]
        }
    }
}

/// Everything that a tip touches on its way.
fn trace(tip: Tip, size: f64, way: impl Iterator<Item = Point>) -> BezPath {
    let all = around(way.flat_map(|at| outline(tip, size, at)).collect());
    let mut path = BezPath::new();
    for (at, corner) in all.into_iter().enumerate() {
        match at {
            0 => path.move_to(corner),
            _ => path.line_to(corner),
        }
    }
    path.close_path();
    debug_assert!(path.bounding_box().is_finite());
    path
}

/// The rubber band around these places.
fn around(mut all: Vec<Point>) -> Vec<Point> {
    all.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    let mut band: Vec<Point> = Vec::with_capacity(all.len());
    for back in [false, true] {
        let least = band.len() + 1;
        let mut add = |next: Point| {
            while band.len() > least
                && (band[band.len() - 1] - band[band.len() - 2]).cross(next - band[band.len() - 1])
                    <= 0.0
            {
                band.pop();
            }
            band.push(next);
        };
        if back {
            all.iter().rev().skip(1).for_each(|at| add(*at));
        } else {
            all.iter().for_each(|at| add(*at));
        }
    }
    band.pop();
    band
}

/// The spray can. It goes on as long as the button is held, also if the pointer stands still.
pub struct Spray {
    size: f64,
    color: Pixel,
    seed: u64,
}

impl Spray {
    pub fn new(size: f64, color: Pixel, seed: u64) -> Spray {
        Spray {
            size,
            color,
            seed: seed | 1,
        }
    }

    fn next(&mut self) -> f64 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        (self.seed >> 11) as f64 / (1u64 << 53) as f64
    }

    /// Dots between two places, as many as fall there on the way.
    pub fn puff(&mut self, from: Point, to: Point, image: &mut Image) {
        let length = (to - from).hypot();
        let puffs = (length / (self.size / 3.0)).ceil().max(1.0);
        // Large cans have larger dots, so that they can be seen in a large picture.
        let dot = ((self.size / 24.0).round() as i32).max(1);
        let dots = (self.size * 0.7).clamp(8.0, 40.0) as i32;
        for puff in 1..=puffs as i32 {
            let middle = from.lerp(to, f64::from(puff) / puffs);
            for _ in 0..dots {
                // Evenly over the whole circle.
                let far = self.next().sqrt() * self.size / 2.0;
                let way = Vec2::from_angle(self.next() * std::f64::consts::TAU);
                let at = middle + way * far;
                image.fill(
                    at.x.floor() as i32,
                    at.y.floor() as i32,
                    dot,
                    dot,
                    self.color,
                );
            }
        }
    }
}

/// Tiles of two pictures that aren't the same.
pub fn differing(a: &Image, b: &Image) -> usize {
    let (across, down) = (
        a.width() as usize / SIDE + 1,
        a.height() as usize / SIDE + 1,
    );
    let all = (0..down).flat_map(|y| (0..across).map(move |x| (x, y)));
    all.filter(|(x, y)| match (a.tile(*x, *y), b.tile(*x, *y)) {
        (Some(a), Some(b)) => !Arc::ptr_eq(a, b),
        _ => false,
    })
    .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Pixel = [255, 0, 0, 255];
    const WHITE: Pixel = [255; 4];

    fn paper(side: i32) -> Image {
        Image::plain(side, side, WHITE)
    }

    fn at(x: f64, y: f64) -> Point {
        Point::new(x, y)
    }

    fn red(image: &Image) -> Vec<(i32, i32)> {
        let all = (0..image.height()).flat_map(|y| (0..image.width()).map(move |x| (x, y)));
        all.filter(|(x, y)| image.get(*x, *y) == Some(RED))
            .collect()
    }

    #[test]
    fn the_pencil_draws_pixels_without_holes_or_soft_edges() {
        let mut image = paper(8);
        let mut stroke = Stroke::new(Tip::Pencil, 1.0, RED, at(1.5, 1.5), &mut image);
        stroke.go(at(5.2, 3.9), &mut image);
        stroke.finish(&mut image);
        assert_eq!(red(&image), [(1, 1), (2, 2), (3, 2), (4, 3), (5, 3)]);
        assert!(image.all().pixels.iter().all(|p| [RED, WHITE].contains(p)));
    }

    #[test]
    fn a_line_over_itself_is_no_darker_than_once() {
        let line = |ways: usize| {
            let mut image = paper(40);
            let mut stroke = Stroke::new(Tip::Round, 5.0, RED, at(5.0, 20.3), &mut image);
            for way in 0..ways {
                stroke.go(at(if way % 2 == 0 { 35.0 } else { 5.0 }, 20.3), &mut image);
            }
            stroke.finish(&mut image);
            image.flat(10, 0, 20, 40)
        };
        assert_eq!(line(1), line(4));
    }

    #[test]
    fn a_quick_circle_is_round() {
        // Twelve places are all that a touchpad may say about it.
        let place = |hour: i32| {
            at(100.0, 100.0)
                + Vec2::from_angle(std::f64::consts::TAU * f64::from(hour) / 12.0) * 80.0
        };
        let mut image = paper(200);
        let mut stroke = Stroke::new(Tip::Round, 3.0, RED, place(0), &mut image);
        (1..=12).for_each(|hour| stroke.go(place(hour), &mut image));
        stroke.finish(&mut image);
        for (x, y) in red(&image) {
            let far = (at(f64::from(x) + 0.5, f64::from(y) + 0.5) - at(100.0, 100.0)).hypot();
            // Straight lines between them would come as near as 77.3 less the width.
            assert!(
                (77.0..82.0).contains(&far),
                "{x} {y} is {far} from the middle"
            );
        }
    }

    #[test]
    fn the_end_shows_before_it_is_there() {
        let mut image = paper(80);
        let mut stroke = Stroke::new(Tip::Round, 6.0, RED, at(10.0, 10.0), &mut image);
        stroke.go(at(60.0, 10.0), &mut image);
        assert_ne!(image.get(58, 10), Some(RED));
        let shown = stroke.with_end(&image);
        assert_eq!(shown.get(58, 10), Some(RED));
        stroke.finish(&mut image);
        assert_eq!(shown.all(), image.all());
    }

    #[test]
    fn a_square_is_sharp_and_as_large_as_it_says() {
        let mut image = paper(20);
        Stroke::new(Tip::Square, 6.0, RED, at(10.4, 10.4), &mut image);
        assert_eq!(red(&image).len(), 36);
    }

    #[test]
    fn spraying_stays_in_the_circle_and_gets_denser() {
        let mut image = paper(100);
        let mut can = Spray::new(30.0, RED, 7);
        can.puff(at(50.0, 50.0), at(50.0, 50.0), &mut image);
        let first = red(&image).len();
        assert!(first > 3);
        (0..20).for_each(|_| can.puff(at(50.0, 50.0), at(50.0, 50.0), &mut image));
        assert!(red(&image).len() > first * 5);
        for (x, y) in red(&image) {
            let far = (at(f64::from(x), f64::from(y)) - at(50.0, 50.0)).hypot();
            assert!(far <= 17.0);
        }
    }

    #[test]
    fn only_what_a_line_touches_is_copied() {
        let before = paper(1000);
        let mut image = before.clone();
        let mut stroke = Stroke::new(Tip::Round, 8.0, RED, at(100.0, 100.0), &mut image);
        stroke.go(at(140.0, 100.0), &mut image);
        stroke.finish(&mut image);
        assert!(differing(&image, &before) <= 6);
    }
}
