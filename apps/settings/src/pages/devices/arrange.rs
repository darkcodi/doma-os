//! Where screens stand: every screen touches another one along an edge, and none covers another. The pointer could otherwise
//! get lost between two of them, or part of the desktop would be there twice.
//!
//! All numbers are the desktop's own pixels, after scale and rotation.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    pub fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Rect {
            x,
            y,
            width: width.max(1),
            height: height.max(1),
        }
    }

    fn right(&self) -> i32 {
        self.x + self.width
    }

    fn bottom(&self) -> i32 {
        self.y + self.height
    }

    fn at(self, x: i32, y: i32) -> Self {
        Rect { x, y, ..self }
    }

    pub fn overlaps(&self, other: &Rect) -> bool {
        self.x < other.right()
            && other.x < self.right()
            && self.y < other.bottom()
            && other.y < self.bottom()
    }

    /// Whether the pointer can go from one to the other: they share a piece of an edge, not only a corner.
    pub fn touches(&self, other: &Rect) -> bool {
        let shares = |a: i32, a_end: i32, b: i32, b_end: i32| a.max(b) < a_end.min(b_end);
        let side = self.right() == other.x || other.right() == self.x;
        let level = self.bottom() == other.y || other.bottom() == self.y;
        side && shares(self.y, self.bottom(), other.y, other.bottom())
            || level && shares(self.x, self.right(), other.x, other.right())
    }
}

/// Edges and middles that are this close to a neighbour's end up exactly level with it.
const CLOSE: i32 = 100;

/// How much of an edge two screens share at least, so that the pointer finds the way.
const SHARED: i32 = 120;

/// A direction, for the arrow keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Towards {
    Left,
    Right,
    Up,
    Down,
}

/// Puts one screen where it was dropped, or as near as possible, and closes gaps that it left behind.
pub fn drop_at(screens: &[Rect], moved: usize, x: i32, y: i32) -> Vec<Rect> {
    let Some(dropped) = screens.get(moved).map(|rect| rect.at(x, y)) else {
        return screens.to_vec();
    };
    let mut result = screens.to_vec();
    result[moved] = dropped;
    let others: Vec<usize> = (0..screens.len()).filter(|&i| i != moved).collect();
    let mut placed = Vec::new();
    // The others stay together around the first one, and then the moved one joins them.
    for i in nearest_first(&result, &others) {
        let rect = join(result[i], &placed, 0);
        result[i] = rect;
        placed.push(rect);
    }
    result[moved] = join(dropped, &placed, CLOSE);
    from_zero(result)
}

/// Closes gaps and separates screens that cover each other, after the one at `kept` has got another size.
pub fn tidy(screens: &[Rect], kept: usize) -> Vec<Rect> {
    if kept >= screens.len() {
        return screens.to_vec();
    }
    let mut result = screens.to_vec();
    let mut order = vec![kept];
    order.extend((0..screens.len()).filter(|&i| i != kept));
    let mut placed = Vec::new();
    for i in nearest_first(&result, &order) {
        result[i] = join(result[i], &placed, 0);
        placed.push(result[i]);
    }
    from_zero(result)
}

/// The next place for a screen in one direction, for moving it with the arrow keys: level with the screens beside it, or on
/// their other side. `None` if there is none.
pub fn step(screens: &[Rect], moved: usize, towards: Towards) -> Option<Vec<Rect>> {
    let from = *screens.get(moved)?;
    let others: Vec<Rect> = (0..screens.len())
        .filter(|&i| i != moved)
        .map(|i| screens[i])
        .collect();
    let ahead = |place: &Rect| -> Option<i64> {
        let (dx, dy) = (
            i64::from(place.x) - i64::from(from.x),
            i64::from(place.y) - i64::from(from.y),
        );
        let beyond = others.iter().any(|other| match towards {
            Towards::Left => place.right() == other.x,
            Towards::Right => place.x == other.right(),
            Towards::Up => place.bottom() == other.y,
            Towards::Down => place.y == other.bottom(),
        });
        let (ahead, aside) = match towards {
            Towards::Left => (-dx, dy.abs()),
            Towards::Right => (dx, dy.abs()),
            Towards::Up => (-dy, dx.abs()),
            Towards::Down => (dy, dx.abs()),
        };
        (ahead > 0 && (beyond || aside == 0)).then_some(ahead + aside)
    };
    let (_, best) = level_places(from, &others)
        .into_iter()
        .filter_map(|place| Some((ahead(&place)?, place)))
        .min_by_key(|(distance, _)| *distance)?;
    let result = drop_at(screens, moved, best.x, best.y);
    (result != from_zero(screens.to_vec())).then_some(result)
}

/// The first one, then always the one that is nearest to those before it.
fn nearest_first(screens: &[Rect], which: &[usize]) -> Vec<usize> {
    let mut left = which.to_vec();
    let mut order: Vec<usize> = Vec::with_capacity(left.len());
    while !left.is_empty() {
        let next = left
            .iter()
            .enumerate()
            .min_by_key(|(place, i)| {
                let near = order
                    .iter()
                    .map(|&j| apart(&screens[**i], &screens[j]))
                    .min();
                (near.unwrap_or(0), *place)
            })
            .map_or(0, |(place, _)| place);
        order.push(left.remove(next));
    }
    order
}

/// How far apart two screens are. 0 if they touch or cover each other.
fn apart(a: &Rect, b: &Rect) -> i64 {
    let gap = |a: i32, a_end: i32, b: i32, b_end: i32| i64::from((b - a_end).max(a - b_end).max(0));
    gap(a.x, a.right(), b.x, b.right()) + gap(a.y, a.bottom(), b.y, b.bottom())
}

/// The nearest place where a screen touches one of the others and covers none.
fn join(rect: Rect, others: &[Rect], close: i32) -> Rect {
    if others.is_empty() {
        return rect;
    }
    let mut places = Vec::new();
    for other in others {
        let (low, high) = span(rect.height, other.y, other.height);
        let y = rect.y.clamp(low, high);
        for x in [other.x - rect.width, other.right()] {
            places.push(rect.at(x, y));
            // Another screen may be in the way there. Right above or below it is room again.
            for third in others {
                places.push(rect.at(x, third.y - rect.height));
                places.push(rect.at(x, third.bottom()));
            }
        }
        let (low, high) = span(rect.width, other.x, other.width);
        let x = rect.x.clamp(low, high);
        for y in [other.y - rect.height, other.bottom()] {
            places.push(rect.at(x, y));
            for third in others {
                places.push(rect.at(third.x - rect.width, y));
                places.push(rect.at(third.right(), y));
            }
        }
    }
    let distance = |place: &Rect| {
        let (dx, dy) = (i64::from(place.x - rect.x), i64::from(place.y - rect.y));
        dx * dx + dy * dy
    };
    let fits = |place: &Rect| {
        !others.iter().any(|other| place.overlaps(other))
            && others.iter().any(|other| place.touches(other))
    };
    let nearest = places
        .into_iter()
        .filter(fits)
        .min_by_key(|place| distance(place));
    let Some(nearest) = nearest else {
        // Beside the outermost one there is always room.
        let last = others.iter().max_by_key(|other| other.right());
        return last.map_or(rect, |last| rect.at(last.right(), last.y));
    };
    let level = level_places(nearest, others)
        .into_iter()
        .filter(|place| {
            (place.x - nearest.x).abs() <= close && (place.y - nearest.y).abs() <= close
        })
        // Along the edge it has found, not around a corner.
        .filter(|place| place.x == nearest.x || place.y == nearest.y)
        .min_by_key(|place| {
            (i64::from(place.x - nearest.x)).abs() + i64::from(place.y - nearest.y).abs()
        });
    match level {
        Some(level) if close > 0 => level,
        _ => nearest,
    }
}

/// How far a screen of this length can slide along an edge and still share a piece of it.
fn span(length: i32, start: i32, other: i32) -> (i32, i32) {
    let shared = SHARED.min(length).min(other);
    (start - length + shared, start + other - shared)
}

/// All places beside another screen where edges or middles are level.
fn level_places(rect: Rect, others: &[Rect]) -> Vec<Rect> {
    let mut places = Vec::new();
    for other in others {
        for x in [other.x - rect.width, other.right()] {
            for y in [
                other.y,
                other.y + (other.height - rect.height) / 2,
                other.bottom() - rect.height,
            ] {
                places.push(rect.at(x, y));
            }
        }
        for y in [other.y - rect.height, other.bottom()] {
            for x in [
                other.x,
                other.x + (other.width - rect.width) / 2,
                other.right() - rect.width,
            ] {
                places.push(rect.at(x, y));
            }
        }
    }
    places.retain(|place| !others.iter().any(|other| place.overlaps(other)));
    places
}

/// The desktop begins at 0, 0.
fn from_zero(mut screens: Vec<Rect>) -> Vec<Rect> {
    let x = screens.iter().map(|rect| rect.x).min().unwrap_or(0);
    let y = screens.iter().map(|rect| rect.y).min().unwrap_or(0);
    for rect in &mut screens {
        rect.x -= x;
        rect.y -= y;
    }
    screens
}

/// How the desktop fits into the picture on the page.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fit {
    /// Pixels on the page for each pixel of the desktop.
    pub factor: f64,
    /// Where 0, 0 of the desktop is on the page.
    pub x: f64,
    pub y: f64,
}

/// A screen of 2560 × 1440 is as large as in the mock, 160 pixels wide.
const LARGEST: f64 = 160.0 / 2560.0;
/// There has to be room around the screens, to drag one of them elsewhere.
const ROOM: f64 = 20.0;

impl Fit {
    pub fn new(screens: &[Rect], width: f64, height: f64) -> Fit {
        let left = screens.iter().map(|r| r.x).min().unwrap_or(0);
        let top = screens.iter().map(|r| r.y).min().unwrap_or(0);
        let right = screens.iter().map(Rect::right).max().unwrap_or(1);
        let bottom = screens.iter().map(Rect::bottom).max().unwrap_or(1);
        let (wide, high) = (
            f64::from(right - left).max(1.0),
            f64::from(bottom - top).max(1.0),
        );
        let factor = LARGEST
            .min((width - 2.0 * ROOM).max(1.0) / wide)
            .min((height - 2.0 * ROOM).max(1.0) / high);
        Fit {
            factor,
            x: (width - wide * factor) / 2.0 - f64::from(left) * factor,
            y: (height - high * factor) / 2.0 - f64::from(top) * factor,
        }
    }

    /// Left, top, width and height on the page, in whole pixels. Screens that touch on the desktop touch here as well.
    pub fn on_page(&self, rect: &Rect) -> (i32, i32, i32, i32) {
        let x = |x: i32| (self.x + f64::from(x) * self.factor).round() as i32;
        let y = |y: i32| (self.y + f64::from(y) * self.factor).round() as i32;
        let (left, top) = (x(rect.x), y(rect.y));
        (left, top, x(rect.right()) - left, y(rect.bottom()) - top)
    }

    /// A distance on the page, in pixels of the desktop.
    pub fn on_desktop(&self, pixels: f64) -> i32 {
        (pixels / self.factor).round() as i32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn studio() -> Vec<Rect> {
        vec![
            Rect::new(0, 0, 2560, 1440),
            Rect::new(2560, 140, 1920, 1200),
        ]
    }

    fn check(screens: &[Rect]) {
        for (i, a) in screens.iter().enumerate() {
            for b in &screens[i + 1..] {
                assert!(!a.overlaps(b), "{screens:?}");
            }
        }
        // All of them can be reached from the first one.
        let mut reached = vec![0];
        for _ in screens {
            for i in 0..screens.len() {
                let near = reached.iter().any(|&j| screens[i].touches(&screens[j]));
                if near && !reached.contains(&i) {
                    reached.push(i);
                }
            }
        }
        assert_eq!(reached.len(), screens.len(), "{screens:?}");
        assert_eq!(screens.iter().map(|r| r.x).min(), Some(0));
        assert_eq!(screens.iter().map(|r| r.y).min(), Some(0));
    }

    #[test]
    fn a_screen_goes_to_the_other_side() {
        let moved = drop_at(&studio(), 0, 3900, 200);
        assert_eq!(
            moved,
            [Rect::new(1920, 0, 2560, 1440), Rect::new(0, 0, 1920, 1200)]
        );
        check(&moved);
    }

    #[test]
    fn a_screen_goes_above_and_below() {
        let above = drop_at(&studio(), 1, 500, -1100);
        assert_eq!(above[1].bottom(), above[0].y);
        check(&above);
        let below = drop_at(&studio(), 1, 350, 1500);
        // Its middle was close to the middle of the other one.
        assert_eq!(
            below,
            [
                Rect::new(0, 0, 2560, 1440),
                Rect::new(320, 1440, 1920, 1200)
            ]
        );
    }

    #[test]
    fn edges_that_are_close_become_level() {
        let screens = drop_at(&studio(), 1, 2570, 60);
        assert_eq!(screens[1], Rect::new(2560, 0, 1920, 1200));
        // And they don't have to be.
        let screens = drop_at(&studio(), 1, 2570, 500);
        assert_eq!(screens[1], Rect::new(2560, 500, 1920, 1200));
    }

    #[test]
    fn taking_the_middle_one_away_leaves_no_gap() {
        let row = [
            Rect::new(0, 0, 1920, 1080),
            Rect::new(1920, 0, 1920, 1080),
            Rect::new(3840, 0, 1920, 1080),
        ];
        let moved = drop_at(&row, 1, 6000, 0);
        check(&moved);
        assert_eq!(moved[2].x, 1920);
        assert_eq!(moved[1].x, 3840);
    }

    #[test]
    fn dropped_on_top_of_another_it_goes_beside_it() {
        for (x, y) in [(0, 0), (100, 100), (2000, 700), (2560, 140), (1280, -100)] {
            check(&drop_at(&studio(), 1, x, y));
            check(&drop_at(&studio(), 0, x, y));
        }
    }

    #[test]
    fn a_new_size_leaves_no_gap_and_no_overlap() {
        let mut smaller = studio();
        smaller[0].width = 2048;
        smaller[0].height = 1152;
        let tidied = tidy(&smaller, 0);
        assert_eq!(tidied[1], Rect::new(2048, 140, 1920, 1200));
        check(&tidied);
        let mut larger = studio();
        larger[0].width = 3840;
        larger[0].height = 2160;
        assert_eq!(tidy(&larger, 0)[1], Rect::new(3840, 140, 1920, 1200));
        // One screen alone has nothing to touch.
        assert_eq!(tidy(&studio()[1..], 0), [Rect::new(0, 0, 1920, 1200)]);
    }

    #[test]
    fn arrow_keys_reach_every_side() {
        let right = step(&studio(), 0, Towards::Right).expect("a place");
        assert!(right[0].x >= 1920, "{right:?}");
        check(&right);
        // First level with the lower edge of the other one, then above it, and there it ends.
        let level = step(&studio(), 0, Towards::Up).expect("a place");
        assert_eq!(level[0].bottom(), level[1].bottom());
        let up = step(&level, 0, Towards::Up).expect("a place");
        assert_eq!(up[0].bottom(), up[1].y);
        check(&up);
        assert_eq!(step(&up, 0, Towards::Up), None);
        let down = step(&up, 0, Towards::Down).expect("a place");
        assert_eq!(down[0].y, down[1].bottom());
        check(&down);
        // Along an edge, it stops where it is level with the other one.
        let along = step(&studio(), 1, Towards::Up).expect("a place");
        assert_eq!(along[1], Rect::new(2560, 120, 1920, 1200));
        assert_eq!(step(&studio()[..1], 0, Towards::Left), None);
    }

    #[test]
    fn any_mess_becomes_a_desktop() {
        // A fixed sequence that looks random. The same in every run.
        let mut seed = 7u32;
        let mut next = |limit: i32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            ((seed >> 16) % limit as u32) as i32
        };
        for _ in 0..2000 {
            let screens: Vec<Rect> = (0..2 + next(4))
                .map(|_| {
                    let (x, y) = (next(9000) - 4500, next(9000) - 4500);
                    Rect::new(x, y, 600 + next(4000), 400 + next(2500))
                })
                .collect();
            let which = next(screens.len() as i32) as usize;
            check(&tidy(&screens, which));
            check(&drop_at(
                &screens,
                which,
                next(9000) - 4500,
                next(9000) - 4500,
            ));
        }
    }

    #[test]
    fn the_picture_is_as_large_as_in_the_mock() {
        let fit = Fit::new(&studio(), 462.0, 142.0);
        let (first, second) = (fit.on_page(&studio()[0]), fit.on_page(&studio()[1]));
        assert_eq!(first, (91, 26, 160, 90), "93 and 28 with the edge");
        assert_eq!(second.2, 120);
        assert_eq!(first.0 + first.2, second.0, "they touch");
        // One that is very wide still leaves room.
        let wide = [Rect::new(0, 0, 15360, 2160)];
        let (x, _, width, _) = Fit::new(&wide, 464.0, 205.0).on_page(&wide[0]);
        assert_eq!((x, width), (20, 424));
    }
}
