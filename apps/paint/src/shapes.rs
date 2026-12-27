//! Shapes that are pulled open: lines, curves, boxes, ellipses and polygons.
//!
//! Their edges are smooth, except where they lie on whole pixels anyway.

use std::{cell::RefCell, sync::Arc};

use kurbo::{Affine, BezPath, Cap, Ellipse, Join, Point, Rect, RoundedRect, Shape, StrokeOpts};

use crate::{
    image::{Image, Pixel, SIDE, Tile, over},
    raster::cover,
};

/// What is drawn of a shape.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, Default, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum Filling {
    #[default]
    Outline,
    /// A line in the one color around the other.
    Both,
    /// Without a line.
    Solid,
}

/// Something that is on its way into the picture.
#[derive(Debug, Clone, PartialEq)]
pub enum Form {
    Line(Point, Point),
    Curve([Point; 4]),
    Box(Point, Point),
    Rounded(Point, Point),
    Ellipse(Point, Point),
    /// A line through these places, or closed.
    Polygon(Vec<Point>, bool),
}

/// The middle of the pixel at a place.
fn middle(at: Point) -> Point {
    Point::new(at.x.floor() + 0.5, at.y.floor() + 0.5)
}

/// From the first to the last pixel of a shape, with its line around it. The line goes through the pixels that were pointed at.
fn whole(a: Point, b: Point, line: f64) -> Rect {
    let before = ((line - 1.0) / 2.0).floor();
    let start = Point::new(a.x.min(b.x).floor(), a.y.min(b.y).floor());
    let end = Point::new(a.x.max(b.x).floor() + 1.0, a.y.max(b.y).floor() + 1.0);
    let after = line - 1.0 - before;
    Rect::new(
        start.x - before,
        start.y - before,
        end.x + after,
        end.y + after,
    )
}

/// How much a corner is rounded.
fn bend(outside: Rect, line: f64) -> f64 {
    let short = outside.width().min(outside.height());
    (short / 4.0).clamp(0.0, 16.0).max(line).min(short / 2.0)
}

fn paint(path: &BezPath, color: Pixel, image: &mut Image) {
    let size = (image.width(), image.height());
    let solid = color[3] == 255;
    let long = SIDE as i32;
    let mut parts = Vec::new();
    // For each row of tiles, from where to where every one of its rows is covered.
    let mut inside: Vec<(i32, i32, i32)> = vec![(0, i32::MAX, 0); tiles(size.1)];
    cover(path, size, |y, from, to, part| {
        parts.push((y, from, to, part));
        if part == 255 && solid && to - from >= long {
            let (count, start, end) = &mut inside[(y / long) as usize];
            (*count, *start, *end) = match *count {
                0 => (1, from, to),
                count => (count + 1, from.max(*start), to.min(*end)),
            };
        }
    });
    // Whole tiles in the middle share one, and nobody has to write or to draw them again while the shape grows.
    let mut whole = vec![0..0; inside.len()];
    for (down, (count, start, end)) in inside.into_iter().enumerate() {
        let tiles = (start as usize).div_ceil(SIDE)..end as usize / SIDE;
        if count == long && !tiles.is_empty() {
            let one = one_color(color);
            tiles
                .clone()
                .for_each(|across| image.fill_tile(across, down, &one));
            whole[down] = tiles.start as i32 * long..tiles.end as i32 * long;
        }
    }
    for (y, from, to, part) in parts {
        let done = &whole[(y / long) as usize];
        for (from, to) in [
            (from, to.min(done.start.max(from))),
            (from.max(done.end), to),
        ] {
            image.row(y, from, to, |_, pixels| {
                if part == 255 && solid {
                    pixels.fill(color);
                } else {
                    pixels
                        .iter_mut()
                        .for_each(|own| *own = over(*own, color, part));
                }
            });
        }
    }
}

fn tiles(length: i32) -> usize {
    (length.max(1) as usize).div_ceil(SIDE)
}

/// A tile of one color. The last one is kept, so that it has the same address in the next frame.
fn one_color(color: Pixel) -> Arc<Tile> {
    thread_local!(static LAST: RefCell<Option<Arc<Tile>>> = const { RefCell::new(None) });
    LAST.with_borrow_mut(|last| {
        let same = last.as_ref().filter(|tile| tile[0] == color);
        let tile = same
            .cloned()
            .unwrap_or_else(|| Arc::new([color; SIDE * SIDE]));
        *last = Some(tile.clone());
        tile
    })
}

fn along(path: &BezPath, line: f64, color: Pixel, image: &mut Image) {
    // The ends of a thin line would only be a pale pixel each.
    let cap = if line < 3.0 { Cap::Square } else { Cap::Round };
    let style = kurbo::Stroke::new(line)
        .with_caps(cap)
        .with_join(Join::Round);
    let wide = kurbo::stroke(
        path.elements().iter().copied(),
        &style,
        &StrokeOpts::default(),
        0.05,
    );
    paint(&wide, color, image);
}

impl Form {
    /// Draws it, with a line as wide as this. `other` is inside of it.
    pub fn draw(&self, line: f64, filling: Filling, color: Pixel, other: Pixel, image: &mut Image) {
        let closed = |outer: BezPath, inner: BezPath, image: &mut Image| match filling {
            Filling::Solid => paint(&outer, color, image),
            _ => {
                if filling == Filling::Both {
                    // Below the line as well, so that nothing shines through between the two.
                    let middle = outer.bounding_box().center().to_vec2();
                    let less = 1.0 - 1.0 / outer.bounding_box().width().max(4.0);
                    let below = Affine::translate(middle)
                        * Affine::scale(less)
                        * Affine::translate(-middle);
                    paint(&(below * outer.clone()), other, image);
                }
                let mut ring = outer;
                ring.extend(inner.reverse_subpaths());
                paint(&ring, color, image);
            }
        };
        match self {
            Form::Line(a, b) => {
                let (a, b) = (middle(*a), middle(*b));
                let mut path = BezPath::new();
                // A line of an even width lies between two rows of pixels.
                let even = line as i64 % 2 == 0;
                let off = |same: bool| if even && same { 0.5 } else { 0.0 };
                let shift = kurbo::Vec2::new(off(a.x == b.x), off(a.y == b.y));
                path.move_to(a + shift);
                path.line_to(b + shift);
                along(&path, line, color, image);
            }
            Form::Curve([a, c, d, b]) => {
                let mut path = BezPath::new();
                path.move_to(middle(*a));
                path.curve_to(*c, *d, middle(*b));
                along(&path, line, color, image);
            }
            Form::Box(a, b) => {
                let outer = whole(*a, *b, line);
                let inner = outer.inset(-line.min(outer.width() / 2.0).min(outer.height() / 2.0));
                if filling == Filling::Both {
                    paint(&outer.to_path(0.1), other, image);
                }
                match filling {
                    Filling::Solid => paint(&outer.to_path(0.1), color, image),
                    _ => {
                        let mut ring = outer.to_path(0.1);
                        ring.extend(inner.to_path(0.1).reverse_subpaths());
                        paint(&ring, color, image);
                    }
                }
            }
            Form::Rounded(a, b) => {
                let outer = whole(*a, *b, line);
                let bend = bend(outer, line);
                let line = line.min(outer.width() / 2.0).min(outer.height() / 2.0);
                let inner = RoundedRect::from_rect(outer.inset(-line), (bend - line).max(0.0));
                let outer = RoundedRect::from_rect(outer, bend);
                closed(outer.to_path(0.02), inner.to_path(0.02), image);
            }
            Form::Ellipse(a, b) => {
                let outer = whole(*a, *b, line);
                let line = line.min(outer.width() / 2.0).min(outer.height() / 2.0);
                let inner = Ellipse::from_rect(outer.inset(-line));
                closed(
                    Ellipse::from_rect(outer).to_path(0.02),
                    inner.to_path(0.02),
                    image,
                );
            }
            Form::Polygon(corners, is_closed) => {
                let mut path = BezPath::new();
                for (at, corner) in corners.iter().enumerate() {
                    match at {
                        0 => path.move_to(middle(*corner)),
                        _ => path.line_to(middle(*corner)),
                    }
                }
                if *is_closed {
                    path.close_path();
                    match filling {
                        Filling::Outline => {}
                        Filling::Both => paint(&path, other, image),
                        Filling::Solid => {
                            paint(&path, color, image);
                            along(&path, 1.0, color, image);
                            return;
                        }
                    }
                }
                along(&path, line, color, image);
            }
        }
    }
}

/// Where the other corner is while `Shift` is held: as far across as down, for circles and squares.
pub fn even(from: Point, to: Point) -> Point {
    let way = to - from;
    let long = way.x.abs().max(way.y.abs());
    let along = |way: f64| if way < 0.0 { -long } else { long };
    Point::new(from.x + along(way.x), from.y + along(way.y))
}

/// And where a line ends then: across, down, or halfway between the two.
pub fn aligned(from: Point, to: Point) -> Point {
    let way = to - from;
    let (x, y) = (way.x.abs(), way.y.abs());
    if x > y * 2.4 {
        Point::new(to.x, from.y)
    } else if y > x * 2.4 {
        Point::new(from.x, to.y)
    } else {
        even(from, to)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Pixel = [255, 0, 0, 255];
    const BLUE: Pixel = [0, 0, 255, 255];
    const WHITE: Pixel = [255; 4];

    fn at(x: f64, y: f64) -> Point {
        Point::new(x, y)
    }

    /// `#` is the line, `+` what is in it, `.` the paper and `~` something between them.
    fn drawn(form: Form, line: f64, filling: Filling, side: i32) -> Vec<String> {
        let mut image = Image::plain(side, side, WHITE);
        form.draw(line, filling, RED, BLUE, &mut image);
        let sign = |x, y| match image.get(x, y) {
            Some(RED) => '#',
            Some(BLUE) => '+',
            Some(WHITE) => '.',
            _ => '~',
        };
        (0..side)
            .map(|y| (0..side).map(|x| sign(x, y)).collect())
            .collect()
    }

    #[test]
    fn a_box_goes_from_pixel_to_pixel() {
        let form = || Form::Box(at(4.9, 3.0), at(1.0, 1.2));
        assert_eq!(
            drawn(form(), 1.0, Filling::Outline, 6),
            ["......", ".####.", ".#..#.", ".####.", "......", "......"]
        );
        assert_eq!(
            drawn(form(), 1.0, Filling::Both, 6),
            ["......", ".####.", ".#++#.", ".####.", "......", "......"]
        );
        assert_eq!(drawn(form(), 1.0, Filling::Solid, 6)[2], ".####.");
        assert_eq!(
            drawn(form(), 2.0, Filling::Outline, 6),
            ["......", ".#####", ".#####", ".#####", ".#####", "......"]
        );
    }

    #[test]
    fn straight_lines_are_sharp_at_every_width() {
        for line in [1.0, 2.0, 3.0, 4.0, 5.0] {
            let rows = drawn(
                Form::Line(at(10.0, 15.0), at(20.0, 15.0)),
                line,
                Filling::Outline,
                30,
            );
            let middle: String = rows.iter().map(|row| row.as_bytes()[15] as char).collect();
            assert_eq!(middle.matches('#').count(), line as usize, "{line}");
            assert!(!middle.contains('~'), "{line}: {middle}");
        }
        assert_eq!(
            drawn(
                Form::Line(at(1.0, 1.0), at(3.0, 1.0)),
                1.0,
                Filling::Outline,
                5
            )[1],
            ".###."
        );
    }

    #[test]
    fn an_ellipse_is_as_large_as_its_box_and_open_inside() {
        let rows = drawn(
            Form::Ellipse(at(2.0, 5.0), at(37.0, 34.0)),
            3.0,
            Filling::Outline,
            40,
        );
        // The first pixel is a little less than covered, because the edge bends away from it.
        for end in [
            rows[20][..5].to_owned(),
            rows[20][35..].chars().rev().collect(),
        ] {
            assert!([".###.", ".~##~"].contains(&&*end), "{}", rows[20]);
        }
        assert_eq!(rows[20].as_bytes()[20], b'.');
        assert!(rows[3].bytes().all(|pixel| pixel == b'.'));
        let filled = drawn(
            Form::Ellipse(at(2.0, 5.0), at(37.0, 34.0)),
            3.0,
            Filling::Both,
            40,
        );
        assert_eq!(filled[20].as_bytes()[20], b'+');
        assert!(
            !filled
                .iter()
                .any(|row| row.contains("#.") && row.contains(".+"))
        );
    }

    #[test]
    fn a_click_without_a_pull_is_a_dot() {
        for form in [
            Form::Box(at(3.0, 3.0), at(3.0, 3.0)),
            Form::Line(at(3.0, 3.0), at(3.0, 3.0)),
        ] {
            assert_eq!(drawn(form, 1.0, Filling::Outline, 7)[3], "...#...");
        }
    }

    #[test]
    fn shift_makes_things_even() {
        assert_eq!(even(at(5.0, 5.0), at(15.0, 8.0)), at(15.0, 15.0));
        assert_eq!(even(at(5.0, 5.0), at(4.0, -5.0)), at(-5.0, -5.0));
        assert_eq!(aligned(at(0.0, 0.0), at(20.0, 3.0)), at(20.0, 0.0));
        assert_eq!(aligned(at(0.0, 0.0), at(-1.0, 9.0)), at(0.0, 9.0));
        assert_eq!(aligned(at(0.0, 0.0), at(9.0, -8.0)), at(9.0, -9.0));
    }

    #[test]
    fn a_polygon_closes_itself() {
        let corners = vec![at(2.0, 2.0), at(17.0, 2.0), at(2.0, 17.0)];
        let open = drawn(
            Form::Polygon(corners.clone(), false),
            1.0,
            Filling::Both,
            20,
        );
        assert_eq!(open[8].as_bytes()[2], b'.');
        let closed = drawn(Form::Polygon(corners, true), 1.0, Filling::Both, 20);
        assert_eq!(
            (closed[8].as_bytes()[2], closed[5].as_bytes()[5]),
            (b'#', b'+')
        );
    }
}
