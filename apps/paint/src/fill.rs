//! The paint bucket.

use crate::image::{Flat, Image, Pixel};

/// Fills everything of one color that hangs together with this place.
///
/// Only exactly the same color counts, as it always did. But the edges of what Paint and other programs draw are smooth, and
/// would stay behind as a pale rim. So a pixel at the edge that is a mix of the old color and the one behind it becomes the same
/// mix with the new color.
pub fn fill(image: &mut Image, x: i32, y: i32, color: Pixel) {
    let Some(old) = image.get(x, y).filter(|old| *old != color) else {
        return;
    };
    let flat = image.all();
    let (rows, inside) = same_color(&flat, x, y, old);
    let mut rim = Vec::new();
    for (y, from, to) in &rows {
        for (x, y) in beside(*y, *from, *to) {
            if let Some(mixed) = edge(&flat, &inside, (x, y), (old, color)) {
                rim.push((x, y, mixed));
            }
        }
    }
    for (y, from, to) in rows {
        image.fill(from, y, to - from, 1, color);
    }
    for (x, y, mixed) in rim {
        image.set(x, y, mixed);
    }
}

/// Everything around a part of a row, up to two pixels away.
fn beside(y: i32, from: i32, to: i32) -> impl Iterator<Item = (i32, i32)> {
    let rows = [-2, -1, 1, 2].into_iter();
    let above_and_below = rows.flat_map(move |down| (from - 1..=to).map(move |x| (x, y + down)));
    above_and_below.chain([from - 2, from - 1, to, to + 1].map(|x| (x, y)))
}

type Inside = Vec<bool>;

/// The pixels of this color that can be reached from here, as parts of rows.
fn same_color(flat: &Flat, x: i32, y: i32, old: Pixel) -> (Vec<(i32, i32, i32)>, Inside) {
    let (width, height) = (flat.width, flat.height);
    let mut inside = vec![false; flat.pixels.len()];
    let mut rows = Vec::new();
    let mut open = vec![(x, y)];
    while let Some((x, y)) = open.pop() {
        let row = (y * width) as usize;
        let is_open = |x: i32, inside: &Inside| {
            let at = row + x as usize;
            flat.pixels[at] == old && !inside[at]
        };
        if !is_open(x, &inside) {
            continue;
        }
        let (mut from, mut to) = (x, x + 1);
        while from > 0 && is_open(from - 1, &inside) {
            from -= 1;
        }
        while to < width && is_open(to, &inside) {
            to += 1;
        }
        inside[row + from as usize..row + to as usize].fill(true);
        rows.push((y, from, to));
        for next in [y - 1, y + 1] {
            if next < 0 || next >= height {
                continue;
            }
            let row = (next * width) as usize;
            let mut before = false;
            for x in from..to {
                let at = row + x as usize;
                let is_open = flat.pixels[at] == old && !inside[at];
                if is_open && !before {
                    open.push((x, next));
                }
                before = is_open;
            }
        }
    }
    (rows, inside)
}

/// What a pixel at the edge becomes, if it is a mix of the old color and what is behind it.
fn edge(
    flat: &Flat,
    inside: &Inside,
    (x, y): (i32, i32),
    (old, new): (Pixel, Pixel),
) -> Option<Pixel> {
    let own = flat.get(x, y)?;
    let is_inside = |x: i32, y: i32| {
        let there = x >= 0 && y >= 0 && x < flat.width && y < flat.height;
        there && inside[(y * flat.width + x) as usize]
    };
    if is_inside(x, y) || own == old {
        return None;
    }
    let mut best: Option<(i32, f32, Pixel)> = None;
    for (dx, dy) in [
        (1, 0),
        (-1, 0),
        (0, 1),
        (0, -1),
        (1, 1),
        (-1, -1),
        (1, -1),
        (-1, 1),
    ] {
        // From the filled side over this pixel to the other side.
        if !is_inside(x - dx, y - dy) && !is_inside(x - 2 * dx, y - 2 * dy) {
            continue;
        }
        for far in 1..=2 {
            let Some(behind) = flat.get(x + dx * far, y + dy * far) else {
                continue;
            };
            let Some(part) = share(old, behind, own) else {
                continue;
            };
            let length = distance(old, behind);
            if best.is_none_or(|(most, ..)| length > most) {
                best = Some((length, part, behind));
            }
        }
    }
    let (_, part, behind) = best?;
    let mix = |at: usize| {
        let (new, behind) = (f32::from(new[at]), f32::from(behind[at]));
        (new + (behind - new) * part).round() as u8
    };
    Some([mix(0), mix(1), mix(2), mix(3)])
}

fn distance(a: Pixel, b: Pixel) -> i32 {
    let one = |at: usize| (i32::from(a[at]) - i32::from(b[at])).pow(2);
    (0..4).map(one).sum()
}

/// How far `own` is on the way from `old` to `behind`, if it is on that way at all.
fn share(old: Pixel, behind: Pixel, own: Pixel) -> Option<f32> {
    let way =
        |to: Pixel| std::array::from_fn::<f32, 4, _>(|at| f32::from(to[at]) - f32::from(old[at]));
    let (all, here) = (way(behind), way(own));
    let length: f32 = all.iter().map(|part| part * part).sum();
    if length < 100.0 {
        return None;
    }
    let part = all
        .iter()
        .zip(here)
        .map(|(all, here)| all * here)
        .sum::<f32>()
        / length;
    let is_mix = all
        .iter()
        .zip(here)
        .all(|(all, here)| (all * part - here).abs() <= 6.0);
    (is_mix && part > 0.0 && part < 1.0).then_some(part)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shapes::{Filling, Form};
    use kurbo::Point;

    const RED: Pixel = [255, 0, 0, 255];
    const BLUE: Pixel = [0, 0, 255, 255];
    const BLACK: Pixel = [0, 0, 0, 255];
    const WHITE: Pixel = [255; 4];

    #[test]
    fn it_fills_up_to_another_color_and_not_around_corners() {
        let mut image = Image::plain(9, 9, WHITE);
        image.fill(2, 2, 5, 5, BLACK);
        image.fill(3, 3, 3, 3, WHITE);
        // Open only at a corner, which is no way out.
        image.set(6, 6, WHITE);
        fill(&mut image, 4, 4, RED);
        let red = image.all().pixels.iter().filter(|p| **p == RED).count();
        assert_eq!(red, 9);
        fill(&mut image, 0, 0, BLUE);
        assert_eq!(image.get(6, 6), Some(BLUE));
        assert_eq!(image.get(4, 4), Some(RED));
        assert_eq!(image.get(2, 2), Some(BLACK));
    }

    #[test]
    fn it_reaches_every_corner_of_a_maze() {
        let mut image = Image::plain(130, 130, WHITE);
        for at in 0..32 {
            let gap = if at % 2 == 0 { 0 } else { 1 };
            image.fill(gap, at * 4 + 2, 129, 1, BLACK);
        }
        fill(&mut image, 0, 0, RED);
        assert!(!image.all().pixels.contains(&WHITE));
    }

    #[test]
    fn no_pale_rim_is_left_in_a_smooth_circle() {
        let mut image = Image::plain(60, 60, WHITE);
        let circle = Form::Ellipse(Point::new(5.0, 5.0), Point::new(54.0, 50.0));
        circle.draw(4.0, Filling::Outline, BLACK, WHITE, &mut image);
        let rim = image
            .all()
            .pixels
            .iter()
            .filter(|p| **p != WHITE && **p != BLACK)
            .count();
        assert!(rim > 50);
        fill(&mut image, 30, 30, RED);
        // Inside of the circle, everything is now between red and black.
        for x in 8..50 {
            let [_, g, b, _] = image.get(x, 27).unwrap();
            assert!(g < 8 && b < 8, "{x} is {:?}", image.get(x, 27));
        }
        for at in 12..44 {
            let [_, g, b, _] = image.get(at, at).unwrap();
            assert!(g < 8 && b < 8, "{at} is {:?}", image.get(at, at));
        }
        assert_eq!(image.get(0, 0), Some(WHITE));
    }

    #[test]
    fn the_same_color_changes_nothing() {
        let before = Image::plain(100, 100, RED);
        let mut image = before.clone();
        fill(&mut image, 5, 5, RED);
        fill(&mut image, 500, 5, BLUE);
        assert_eq!(image, before);
    }
}
