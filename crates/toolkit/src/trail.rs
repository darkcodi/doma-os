//! A picture that only ever gets more: whatever is stamped onto it stays, such as the cards that leave a trail after a won
//! game of Solitaire.
//!
//! Each stamp is painted once, and only its place is shown anew. So the thousandth one costs as little as the first.

use std::{
    fmt,
    sync::{Arc, PoisonError, RwLock, RwLockReadGuard},
};

use crate::{
    geometry::{Point, Rect, Size},
    look::Picture,
};

/// Keep it in the [state](crate::InputCx::state) of a control, and draw it with [`DrawCx::trail`](crate::DrawCx::trail). A
/// copy of it shares the pixels, and remembers how many stamps it knows of.
#[derive(Clone)]
pub struct Trail {
    size: Size,
    stamps: usize,
    kept: Arc<RwLock<Kept>>,
}

pub(crate) struct Kept {
    /// Row by row, with the opacity multiplied in.
    pub pixels: Vec<[u8; 4]>,
    places: Vec<Rect>,
}

impl Trail {
    /// An empty one in physical pixels.
    pub fn new(size: Size) -> Trail {
        let count = size.width.max(0) as usize * size.height.max(0) as usize;
        Trail {
            size,
            stamps: 0,
            kept: Arc::new(RwLock::new(Kept {
                pixels: vec![[0; 4]; count],
                places: Vec::new(),
            })),
        }
    }

    pub fn size(&self) -> Size {
        self.size
    }

    /// How many times something was stamped onto it.
    pub fn stamps(&self) -> usize {
        self.stamps
    }

    /// Puts a picture on top of everything that is there, with its corner here. What sticks out is cut off.
    pub fn stamp(&mut self, picture: &Picture, at: Point) {
        let whole = Rect::new(at.x, at.y, picture.width as i32, picture.height as i32);
        let place = whole.intersect(Rect::from_size(self.size));
        if place.is_empty() {
            return;
        }
        let mut kept = self.kept.write().unwrap_or_else(PoisonError::into_inner);
        for y in place.y..place.bottom() {
            let to = (y * self.size.width + place.x) as usize;
            let from = ((y - at.y) * whole.width + place.x - at.x) as usize;
            let count = place.width as usize;
            let row = &mut kept.pixels[to..to + count];
            crate::paint::blend(row.as_flattened_mut(), &picture.pixels[from..from + count]);
        }
        kept.places.push(place);
        self.stamps = kept.places.len();
    }

    pub(crate) fn read(&self) -> RwLockReadGuard<'_, Kept> {
        self.kept.read().unwrap_or_else(PoisonError::into_inner)
    }

    /// Where something was stamped since this older copy was made. `None` if it is of another trail.
    pub(crate) fn since(&self, older: &Trail) -> Option<Vec<Rect>> {
        Arc::ptr_eq(&self.kept, &older.kept).then(|| {
            let places = &self.read().places;
            places[older.stamps.min(self.stamps)..self.stamps].to_vec()
        })
    }
}

impl PartialEq for Trail {
    fn eq(&self, other: &Trail) -> bool {
        Arc::ptr_eq(&self.kept, &other.kept) && self.stamps == other.stamps
    }
}

impl fmt::Debug for Trail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Size { width, height } = self.size;
        write!(f, "Trail({width} × {height}, {} stamps)", self.stamps)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        draw::{Drawn, Op, difference},
        geometry::Region,
        look::Color,
        paint::{Canvas, Painter},
    };

    fn plain(color: Color, side: u32) -> Picture {
        Picture {
            width: side,
            height: side,
            pixels: vec![color.premultiplied(); (side * side) as usize].into(),
        }
    }

    fn drawn(trail: &Trail) -> Vec<Drawn> {
        let place = Rect::new(10, 20, trail.size.width, trail.size.height);
        vec![Drawn {
            key: 1,
            clip: place,
            ops: vec![Op::Trail {
                trail: trail.clone(),
                at: place.origin(),
            }],
        }]
    }

    #[test]
    fn a_stamp_stays_and_only_the_new_one_is_drawn() {
        let red = Color::new(200, 0, 0, 255);
        let mut trail = Trail::new(Size::new(100, 100));
        trail.stamp(&plain(red, 10), Point::new(0, 0));
        let before = drawn(&trail);
        assert!(difference(&before, &before).is_empty());
        // Half of it is outside.
        trail.stamp(&plain(Color::new(0, 0, 200, 255), 10), Point::new(5, 95));
        let after = drawn(&trail);
        let different = difference(&before, &after);
        assert_eq!(different.rects(), &[Rect::new(15, 115, 10, 5)]);

        let size = Size::new(120, 130);
        let mut pixels = vec![0; (size.width * size.height * 4) as usize];
        let mut canvas = Canvas {
            pixels: &mut pixels,
            size,
        };
        let all = Region::of(Rect::from_size(size));
        Painter::repeatable().paint(&after, &all, &mut canvas, true);
        let pixel = |x: usize, y: usize| &pixels[(y * 120 + x) * 4..][..4];
        assert_eq!(pixel(10, 20), [200, 0, 0, 255]);
        assert_eq!(pixel(20, 20), [0; 4]);
        assert_eq!(pixel(15, 119), [0, 0, 200, 255]);
        assert_eq!(pixel(15, 120), [0; 4]);
    }

    #[test]
    fn another_trail_is_drawn_whole() {
        let (one, other) = (Trail::new(Size::new(9, 9)), Trail::new(Size::new(9, 9)));
        assert_ne!(one, other);
        let different = difference(&drawn(&one), &drawn(&other));
        assert_eq!(different.rects(), &[Rect::new(10, 20, 9, 9)]);
    }
}
