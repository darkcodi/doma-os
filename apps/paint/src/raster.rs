//! Which pixels a shape covers, and how much of each.
//!
//! The exact area that a shape has in each pixel, added up along each row. Only pixels at an edge cost something, so an
//! ellipse around a whole photo is as quick as one around a button.

use kurbo::{BezPath, PathEl, Point};

/// Curves are drawn as straight lines that are never further away than this, in pixels.
const FLAT: f64 = 0.02;

struct Cell {
    x: i32,
    /// How much further down than up the edge goes in this row.
    cover: f32,
    /// How much of that is to the left of the pixel's right side.
    area: f32,
}

/// Calls `each` with a row, the beginning and the end of a part of it, and how much of these pixels is covered. The parts
/// come from the top to the bottom and from left to right, and nothing outside of this size.
pub fn cover(path: &BezPath, (width, height): (i32, i32), mut each: impl FnMut(i32, i32, i32, u8)) {
    use kurbo::Shape;
    let around = path.bounding_box();
    let top = (around.y0.floor().max(0.0)) as i32;
    let bottom = (around.y1.ceil().min(f64::from(height))) as i32;
    if top >= bottom || around.x0 >= f64::from(width) || around.x1 <= 0.0 {
        return;
    }
    let mut rows: Vec<Vec<Cell>> = Vec::new();
    rows.resize_with((bottom - top) as usize, Vec::new);
    let (mut start, mut last) = (Point::ZERO, Point::ZERO);
    let mut edge = |from: Point, to: Point| add(from, to, (width, top, bottom), &mut rows);
    kurbo::flatten(path, FLAT, |element| match element {
        PathEl::MoveTo(to) => {
            edge(last, start);
            (start, last) = (to, to);
        }
        PathEl::LineTo(to) => {
            edge(last, to);
            last = to;
        }
        PathEl::ClosePath => {
            edge(last, start);
            last = start;
        }
        // There are no curves left.
        PathEl::QuadTo(..) | PathEl::CurveTo(..) => {}
    });
    edge(last, start);
    for (y, cells) in (top..).zip(&mut rows) {
        cells.sort_unstable_by_key(|cell| cell.x);
        let mut sum = 0.0;
        let mut at = 0;
        while at < cells.len() {
            let x = cells[at].x;
            let (mut cover, mut area) = (0.0, 0.0);
            while let Some(cell) = cells.get(at).filter(|cell| cell.x == x) {
                cover += cell.cover;
                area += cell.area;
                at += 1;
            }
            let here = part(sum + area);
            if here > 0 && x < width {
                each(y, x, x + 1, here);
            }
            sum += cover;
            let next = cells.get(at).map_or(width, |cell| cell.x).min(width);
            let rest = part(sum);
            if rest > 0 && x + 1 < next {
                each(y, x + 1, next, rest);
            }
        }
    }
}

fn part(sum: f32) -> u8 {
    (sum.abs().min(1.0) * 255.0).round() as u8
}

/// One straight edge.
fn add(from: Point, to: Point, (width, top, bottom): (i32, i32, i32), rows: &mut [Vec<Cell>]) {
    if from.y == to.y {
        return;
    }
    let down = to.y > from.y;
    let sign = if down { 1.0 } else { -1.0 };
    let (above, below) = if down { (from, to) } else { (to, from) };
    let slope = (below.x - above.x) / (below.y - above.y);
    let first = above.y.max(f64::from(top));
    let last = below.y.min(f64::from(bottom));
    let mut y = first.floor() as i32;
    let mut start = first;
    while start < last {
        let end = last.min(f64::from(y + 1));
        let at = |y: f64| above.x + (y - above.y) * slope;
        let row = &mut rows[(y - top) as usize];
        piece(at(start), at(end), sign * (end - start), width, row);
        y += 1;
        start = end;
    }
}

/// The piece of an edge in one row, from one x to another.
fn piece(a: f64, b: f64, cover: f64, width: i32, row: &mut Vec<Cell>) {
    let (left, right) = if a <= b { (a, b) } else { (b, a) };
    let mut push = |x: i32, cover: f64, middle: f64| {
        row.push(Cell {
            x,
            cover: cover as f32,
            area: (cover * (1.0 - middle)) as f32,
        });
    };
    let limit = f64::from(width);
    if left >= limit {
        return;
    }
    let length = right - left;
    // What is left of the picture covers all of its rows.
    let outside = right.min(0.0) - left;
    if right <= 0.0 {
        push(0, cover, 0.0);
        return;
    }
    if outside > 0.0 {
        push(0, cover * outside / length, 0.0);
    }
    let (from, to) = (left.max(0.0), right.min(limit));
    let mut x = from.floor() as i32;
    if length < 1e-9 || to <= f64::from(x + 1) {
        if x < width {
            let share = if length < 1e-9 {
                1.0
            } else {
                (to - from) / length
            };
            push(x, cover * share, (from + to) / 2.0 - f64::from(x));
        }
        return;
    }
    let mut start = from;
    while start < to {
        let end = to.min(f64::from(x + 1));
        let middle = (start + end) / 2.0 - f64::from(x);
        push(x, cover * (end - start) / length, middle);
        x += 1;
        start = end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::{Circle, Rect, Shape};

    fn drawn(path: &BezPath, size: (i32, i32)) -> Vec<Vec<u8>> {
        let mut rows = vec![vec![0; size.0 as usize]; size.1 as usize];
        cover(path, size, |y, from, to, covered| {
            for x in from..to {
                assert_eq!(rows[y as usize][x as usize], 0, "each pixel comes once");
                rows[y as usize][x as usize] = covered;
            }
        });
        rows
    }

    #[test]
    fn a_box_on_whole_pixels_is_sharp() {
        let rows = drawn(&Rect::new(1.0, 1.0, 3.0, 2.0).to_path(0.1), (4, 3));
        assert_eq!(rows, [[0; 4], [0, 255, 255, 0], [0; 4]]);
    }

    #[test]
    fn a_part_of_a_pixel_is_a_part_of_the_color() {
        let rows = drawn(&Rect::new(0.5, 0.0, 2.25, 1.5).to_path(0.1), (4, 2));
        assert_eq!(rows, [[128, 255, 64, 0], [64, 128, 32, 0]]);
    }

    #[test]
    fn a_circle_has_the_area_of_a_circle_wherever_it_is() {
        for middle in [(20.0, 20.0), (20.3, 19.6)] {
            let rows = drawn(&Circle::new(middle, 15.0).to_path(0.01), (40, 40));
            let sum: f64 = rows
                .iter()
                .flatten()
                .map(|part| f64::from(*part) / 255.0)
                .sum();
            assert!((sum - std::f64::consts::PI * 225.0).abs() < 2.0, "{sum}");
        }
    }

    #[test]
    fn what_reaches_out_of_the_picture_is_cut_off_there() {
        let whole = drawn(&Circle::new((30.0, 30.0), 25.5).to_path(0.01), (60, 60));
        let moved = Circle::new((10.0, 12.0), 25.5).to_path(0.01);
        let part = drawn(&moved, (30, 35));
        for (y, row) in part.iter().enumerate() {
            assert_eq!(row[..], whole[y + 18][20..50], "row {y}");
        }
    }

    #[test]
    fn a_hole_stays_empty() {
        let mut ring = Rect::new(0.0, 0.0, 5.0, 5.0).to_path(0.1);
        ring.extend(
            Rect::new(1.0, 1.0, 4.0, 4.0)
                .to_path(0.1)
                .reverse_subpaths(),
        );
        let rows = drawn(&ring, (5, 5));
        assert_eq!(rows[0], [255; 5]);
        assert_eq!(rows[2], [255, 0, 0, 0, 255]);
    }
}
