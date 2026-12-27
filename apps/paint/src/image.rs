//! The picture in memory, in tiles that are shared until somebody changes them.
//!
//! So a copy of the picture costs next to nothing. Undo is a list of such copies, a shape that is still being drawn is drawn
//! into one, and the window finds out what has changed by comparing addresses.

use std::sync::Arc;

/// Red, green, blue and opacity. The first three are not multiplied with the last.
pub type Pixel = [u8; 4];

/// A tile is this many pixels wide and high.
pub const SIDE: usize = 64;
const AREA: usize = SIDE * SIDE;

pub type Tile = [Pixel; AREA];

/// No picture is wider or higher.
pub const LONGEST: u32 = 30_000;
/// No picture has more pixels. This many take 320 MB.
pub const MOST: u64 = 80_000_000;

/// Whether Paint can work on a picture of this size.
pub fn is_possible(width: u32, height: u32) -> bool {
    let all = u64::from(width) * u64::from(height);
    all > 0 && all <= MOST && width.max(height) <= LONGEST
}

#[derive(Clone)]
pub struct Image {
    width: i32,
    height: i32,
    /// How many tiles stand beside each other.
    across: usize,
    tiles: Vec<Arc<Tile>>,
}

/// A part of the picture as a list of rows: what is selected, copied, read and written.
#[derive(Clone, PartialEq, Eq)]
pub struct Flat {
    pub width: i32,
    pub height: i32,
    pub pixels: Vec<Pixel>,
}

impl std::fmt::Debug for Flat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} x {}", self.width, self.height)
    }
}

/// The same pictures share all of their tiles.
impl PartialEq for Image {
    fn eq(&self, other: &Image) -> bool {
        (self.width, self.height) == (other.width, other.height)
            && self
                .tiles
                .iter()
                .zip(&other.tiles)
                .all(|(a, b)| Arc::ptr_eq(a, b))
    }
}

impl std::fmt::Debug for Image {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} x {}", self.width, self.height)
    }
}

fn tiles_for(length: i32) -> usize {
    (length.max(1) as usize).div_ceil(SIDE)
}

impl Image {
    /// One color everywhere.
    pub fn plain(width: i32, height: i32, color: Pixel) -> Image {
        let across = tiles_for(width);
        let tile = Arc::new([color; AREA]);
        Image {
            width,
            height,
            across,
            tiles: vec![tile; across * tiles_for(height)],
        }
    }

    pub fn from_flat(flat: &Flat) -> Image {
        let mut image = Image::plain(flat.width, flat.height, [0; 4]);
        image.put(flat, 0, 0);
        image
    }

    pub fn width(&self) -> i32 {
        self.width
    }

    pub fn height(&self) -> i32 {
        self.height
    }

    pub fn has(&self, x: i32, y: i32) -> bool {
        x >= 0 && y >= 0 && x < self.width && y < self.height
    }

    /// The tile that begins at 64 times these numbers.
    pub fn tile(&self, across: usize, down: usize) -> Option<&Arc<Tile>> {
        if across >= self.across {
            return None;
        }
        self.tiles.get(down * self.across + across)
    }

    pub fn get(&self, x: i32, y: i32) -> Option<Pixel> {
        if !self.has(x, y) {
            return None;
        }
        let (x, y) = (x as usize, y as usize);
        let tile = &self.tiles[y / SIDE * self.across + x / SIDE];
        Some(tile[y % SIDE * SIDE + x % SIDE])
    }

    pub fn set(&mut self, x: i32, y: i32, color: Pixel) {
        self.row(y, x, x + 1, |_, part| part.fill(color));
    }

    /// Calls `change` with every piece of a part of a row, and the place where the piece begins. What is outside of the
    /// picture is left out.
    pub fn row(&mut self, y: i32, from: i32, to: i32, mut change: impl FnMut(i32, &mut [Pixel])) {
        let (from, to) = (from.max(0), to.min(self.width));
        if y < 0 || y >= self.height || from >= to {
            return;
        }
        let (tiles, inside) = (y as usize / SIDE * self.across, y as usize % SIDE * SIDE);
        let mut x = from as usize;
        while x < to as usize {
            let (tile, start) = (x / SIDE, x % SIDE);
            let end = SIDE.min(start + to as usize - x);
            let pixels = Arc::make_mut(&mut self.tiles[tiles + tile]);
            change(x as i32, &mut pixels[inside + start..inside + end]);
            x += end - start;
        }
    }

    /// A box in one color.
    pub fn fill(&mut self, x: i32, y: i32, width: i32, height: i32, color: Pixel) {
        for y in y.max(0)..(y + height).min(self.height) {
            self.row(y, x, x + width, |_, part| part.fill(color));
        }
    }

    /// Reads a part of a row. All of it has to be on the picture.
    pub fn read(&self, x: i32, y: i32, into: &mut [Pixel]) {
        let (tiles, inside) = (y as usize / SIDE * self.across, y as usize % SIDE * SIDE);
        let (mut x, mut into) = (x as usize, into);
        while !into.is_empty() {
            let start = x % SIDE;
            let (now, rest) = into.split_at_mut((SIDE - start).min(into.len()));
            let tile = &self.tiles[tiles + x / SIDE];
            now.copy_from_slice(&tile[inside + start..][..now.len()]);
            x += now.len();
            into = rest;
        }
    }

    /// Puts one color into whole tiles, all of which share the same memory.
    pub fn fill_tile(&mut self, across: usize, down: usize, tile: &Arc<Tile>) {
        if across < self.across
            && let Some(own) = self.tiles.get_mut(down * self.across + across)
        {
            *own = tile.clone();
        }
    }

    /// Copies a part. What is outside of the picture is see-through.
    pub fn flat(&self, x: i32, y: i32, width: i32, height: i32) -> Flat {
        let mut pixels = vec![[0; 4]; width.max(0) as usize * height.max(0) as usize];
        if width <= 0 || height <= 0 {
            return Flat {
                width: 0,
                height: 0,
                pixels,
            };
        }
        for (row, into) in pixels.chunks_exact_mut(width as usize).enumerate() {
            let from_y = y + row as i32;
            if from_y < 0 || from_y >= self.height {
                continue;
            }
            let (tiles, inside) = (
                from_y as usize / SIDE * self.across,
                from_y as usize % SIDE * SIDE,
            );
            let (mut at, end) = (x.max(0), (x + width).min(self.width));
            while at < end {
                let start = at as usize % SIDE;
                let count = (SIDE - start).min((end - at) as usize);
                let tile = &self.tiles[tiles + at as usize / SIDE];
                into[(at - x) as usize..][..count]
                    .copy_from_slice(&tile[inside + start..][..count]);
                at += count as i32;
            }
        }
        Flat {
            width,
            height,
            pixels,
        }
    }

    pub fn all(&self) -> Flat {
        self.flat(0, 0, self.width, self.height)
    }

    /// Puts these pixels here, whatever was there.
    pub fn put(&mut self, flat: &Flat, x: i32, y: i32) {
        for row in 0..flat.height {
            let from = &flat.pixels[(row * flat.width) as usize..][..flat.width as usize];
            self.row(y + row, x, x + flat.width, |at, part| {
                part.copy_from_slice(&from[(at - x) as usize..][..part.len()]);
            });
        }
    }

    /// Lays these pixels over what is there. Those of the color `without` are left out.
    pub fn lay(&mut self, flat: &Flat, x: i32, y: i32, without: Option<Pixel>) {
        for row in 0..flat.height {
            let from = &flat.pixels[(row * flat.width) as usize..][..flat.width as usize];
            self.row(y + row, x, x + flat.width, |at, part| {
                let from = &from[(at - x) as usize..][..part.len()];
                if without.is_none() && from.iter().fold(255, |all, pixel| all & pixel[3]) == 255 {
                    part.copy_from_slice(from);
                    return;
                }
                for (own, new) in part.iter_mut().zip(from) {
                    if Some(*new) != without {
                        *own = over(*own, *new, 255);
                    }
                }
            });
        }
    }

    /// The same picture in another size: cut off, or with this color beside it.
    pub fn resized(&self, width: i32, height: i32, color: Pixel) -> Image {
        let mut image = Image::plain(width, height, color);
        if tiles_for(width) == self.across && width >= self.width && height >= self.height {
            // Nothing but new tiles below.
            for (new, old) in image.tiles.iter_mut().zip(&self.tiles) {
                *new = old.clone();
            }
            image.fill(self.width, 0, width - self.width, self.height, color);
            image.fill(0, self.height, width, height - self.height, color);
            return image;
        }
        let kept = self.flat(0, 0, width.min(self.width), height.min(self.height));
        image.put(&kept, 0, 0);
        image
    }

    /// Changes every pixel.
    pub fn each(&mut self, change: impl Fn(&mut Pixel)) {
        for tile in &mut self.tiles {
            Arc::make_mut(tile).iter_mut().for_each(&change);
        }
    }

    /// How many bytes go back to the system when this one goes and `other` stays.
    pub fn own_bytes(&self, other: &Image) -> usize {
        let shared = |at: usize, tile: &Arc<Tile>| {
            other
                .tiles
                .get(at)
                .is_some_and(|theirs| Arc::ptr_eq(tile, theirs))
        };
        let own = self.tiles.iter().enumerate();
        own.filter(|(at, tile)| !shared(*at, tile)).count() * size_of::<Tile>()
    }

    /// Whether any pixel lets something through.
    pub fn is_see_through(&self) -> bool {
        (0..self.height).any(|y| {
            let (tiles, inside) = (y as usize / SIDE * self.across, y as usize % SIDE * SIDE);
            (0..self.across).any(|tile| {
                let count = (self.width as usize - tile * SIDE).min(SIDE);
                let row = &self.tiles[tiles + tile][inside..][..count];
                row.iter().any(|pixel| pixel[3] < 255)
            })
        })
    }
}

impl Flat {
    pub fn get(&self, x: i32, y: i32) -> Option<Pixel> {
        let inside = x >= 0 && y >= 0 && x < self.width && y < self.height;
        inside.then(|| self.pixels[(y * self.width + x) as usize])
    }

    fn made(width: i32, height: i32, from: impl Fn(i32, i32) -> (i32, i32), of: &Flat) -> Flat {
        let mut pixels = Vec::with_capacity(of.pixels.len());
        for y in 0..height {
            pixels.extend((0..width).map(|x| {
                let (x, y) = from(x, y);
                of.pixels[(y * of.width + x) as usize]
            }));
        }
        Flat {
            width,
            height,
            pixels,
        }
    }

    pub fn turned(&self, how: Turn) -> Flat {
        let (width, height) = (self.width, self.height);
        let (right, bottom) = (width - 1, height - 1);
        match how {
            Turn::Across => Flat::made(width, height, |x, y| (right - x, y), self),
            Turn::Down => Flat::made(width, height, |x, y| (x, bottom - y), self),
            Turn::Right => Flat::made(height, width, |x, y| (y, bottom - x), self),
            Turn::Half => Flat::made(width, height, |x, y| (right - x, bottom - y), self),
            Turn::Left => Flat::made(height, width, |x, y| (right - y, x), self),
        }
    }

    /// The same in another size, smooth in both directions.
    pub fn stretched(&self, width: i32, height: i32) -> Flat {
        if (width, height) == (self.width, self.height) {
            return self.clone();
        }
        let columns = shares(self.width, width);
        let rows = shares(self.height, height);
        // First every row of the source gets its new width, a few rows at a time, then they are put together.
        let mut pixels = Vec::with_capacity(width as usize * height as usize);
        let narrow = |y: i32| -> Vec<[f32; 4]> {
            let row = &self.pixels[(y * self.width) as usize..][..self.width as usize];
            let one = |share: &Share| {
                let mut sum = [0.0; 4];
                for (pixel, part) in row[share.from..].iter().zip(&share.parts) {
                    let covered = f32::from(pixel[3]) * part;
                    for (sum, own) in sum.iter_mut().zip(&pixel[..3]) {
                        *sum += f32::from(*own) * covered;
                    }
                    sum[3] += covered;
                }
                sum
            };
            columns.iter().map(one).collect()
        };
        let mut kept: std::collections::VecDeque<(usize, Vec<[f32; 4]>)> = Default::default();
        for share in &rows {
            while kept.front().is_some_and(|(y, _)| *y < share.from) {
                kept.pop_front();
            }
            let mut sums = vec![[0.0f32; 4]; width as usize];
            for (at, part) in share.parts.iter().enumerate() {
                let y = share.from + at;
                if kept.back().is_none_or(|(last, _)| *last < y) {
                    kept.push_back((y, narrow(y as i32)));
                }
                let row = kept.iter().find(|(own, _)| *own == y);
                for (sum, own) in sums.iter_mut().zip(row.iter().flat_map(|(_, row)| row)) {
                    for (sum, own) in sum.iter_mut().zip(own) {
                        *sum += own * part;
                    }
                }
            }
            pixels.extend(sums.iter().map(|sum| {
                let covered = sum[3];
                if covered <= 0.0 {
                    return [0; 4];
                }
                let color = |at: usize| (sum[at] / covered).round().clamp(0.0, 255.0) as u8;
                [
                    color(0),
                    color(1),
                    color(2),
                    covered.round().clamp(0.0, 255.0) as u8,
                ]
            }));
        }
        Flat {
            width,
            height,
            pixels,
        }
    }
}

/// How a picture is turned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Turn {
    /// Left and right change places.
    Across,
    /// Above and below change places.
    Down,
    /// By 90 degrees to the right.
    Right,
    Half,
    /// By 90 degrees to the left.
    Left,
}

/// Which pixels of the source make one of the result, and how much of each.
struct Share {
    from: usize,
    parts: Vec<f32>,
}

fn shares(from: i32, to: i32) -> Vec<Share> {
    let ratio = f64::from(from) / f64::from(to);
    // Smaller: the average of what is below a pixel. Larger: between the two next to it.
    let reach = ratio.max(1.0);
    let one = |at: i32| {
        let middle = (f64::from(at) + 0.5) * ratio;
        let first = ((middle - reach).floor() as i32).max(0);
        let last = ((middle + reach).ceil() as i32).min(from);
        let weight = |x: i32| (1.0 - (f64::from(x) + 0.5 - middle).abs() / reach).max(0.0) as f32;
        let mut parts: Vec<f32> = (first..last).map(weight).collect();
        let sum: f32 = parts.iter().sum();
        parts.iter_mut().for_each(|part| *part /= sum);
        Share {
            from: first as usize,
            parts,
        }
    };
    (0..to).map(one).collect()
}

/// `color` over a pixel, as far as it is `covered`.
pub fn over(below: Pixel, color: Pixel, covered: u8) -> Pixel {
    let part = u32::from(color[3]) * u32::from(covered);
    if part == 255 * 255 {
        return color;
    }
    if part == 0 {
        return below;
    }
    if below[3] == 255 {
        let mix = |own: u8, new: u8| {
            let sum = u32::from(own) * (65025 - part) + u32::from(new) * part;
            ((sum + 32512) / 65025) as u8
        };
        return [
            mix(below[0], color[0]),
            mix(below[1], color[1]),
            mix(below[2], color[2]),
            255,
        ];
    }
    let above = part as f32 / 65025.0;
    let rest = f32::from(below[3]) / 255.0 * (1.0 - above);
    let all = above + rest;
    let mix =
        |own: u8, new: u8| ((f32::from(own) * rest + f32::from(new) * above) / all).round() as u8;
    [
        mix(below[0], color[0]),
        mix(below[1], color[1]),
        mix(below[2], color[2]),
        (all * 255.0).round() as u8,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Pixel = [255, 0, 0, 255];
    const WHITE: Pixel = [255; 4];

    fn numbered(width: i32, height: i32) -> Flat {
        let one = |at: i32| [at as u8, (at >> 8) as u8, 7, 255];
        Flat {
            width,
            height,
            pixels: (0..width * height).map(one).collect(),
        }
    }

    #[test]
    fn what_is_put_in_comes_out_across_all_tiles() {
        let flat = numbered(150, 70);
        let image = Image::from_flat(&flat);
        assert_eq!(image.all(), flat);
        assert_eq!(image.get(149, 69), Some(flat.pixels[150 * 70 - 1]));
        assert_eq!(image.get(150, 0), None);
        let part = image.flat(60, 60, 100, 20);
        assert_eq!(part.get(5, 5), flat.get(65, 65));
        assert_eq!(part.get(95, 5), Some([0; 4]), "outside of the picture");
    }

    #[test]
    fn a_copy_shares_everything_but_what_changes() {
        let before = Image::plain(640, 640, WHITE);
        let mut after = before.clone();
        assert_eq!(after, before);
        after.set(70, 70, RED);
        assert_ne!(after, before);
        assert_eq!(before.get(70, 70), Some(WHITE));
        assert_eq!(after.own_bytes(&before), size_of::<Tile>());
    }

    #[test]
    fn a_larger_picture_keeps_the_old_one_and_shares_it() {
        let flat = numbered(100, 100);
        let image = Image::from_flat(&flat);
        for (width, height) in [(120, 300), (300, 300), (40, 200), (100, 20)] {
            let other = image.resized(width, height, RED);
            for (x, y) in [(0, 0), (39, 19), (99, 99), (110, 5), (5, 199), (100, 100)] {
                let expected = other.has(x, y).then(|| flat.get(x, y).unwrap_or(RED));
                assert_eq!(other.get(x, y), expected, "{x} {y} in {width} x {height}");
            }
        }
    }

    #[test]
    fn turning_four_times_changes_nothing() {
        let flat = numbered(5, 3);
        let right = flat.turned(Turn::Right);
        assert_eq!((right.width, right.height), (3, 5));
        // What was at the bottom left is at the top left.
        assert_eq!(right.get(0, 0), flat.get(0, 2));
        assert_eq!(right.turned(Turn::Left), flat);
        assert_eq!(right.turned(Turn::Right), flat.turned(Turn::Half));
        assert_eq!(flat.turned(Turn::Across).turned(Turn::Across), flat);
        assert_eq!(
            flat.turned(Turn::Across).turned(Turn::Down),
            flat.turned(Turn::Half)
        );
    }

    #[test]
    fn stretching_keeps_colors_and_edges() {
        let plain = Image::plain(30, 20, RED).all();
        for (width, height) in [(60, 40), (7, 5), (30, 5), (45, 20)] {
            let other = plain.stretched(width, height);
            assert_eq!((other.width, other.height), (width, height));
            assert!(other.pixels.iter().all(|pixel| *pixel == RED));
        }
        // Half black, half see-through: the edge isn't darker or lighter.
        let mut half = Image::plain(20, 1, [0; 4]);
        half.fill(0, 0, 10, 1, RED);
        let small = half.all().stretched(10, 1);
        assert!(small.pixels.iter().all(|p| p[3] == 0 || p[..3] == RED[..3]));
    }

    #[test]
    fn a_color_over_another_one() {
        assert_eq!(over(WHITE, RED, 255), RED);
        assert_eq!(over(WHITE, RED, 0), WHITE);
        assert_eq!(over(WHITE, [0, 0, 0, 255], 128), [127, 127, 127, 255]);
        assert_eq!(over([0; 4], RED, 128), [255, 0, 0, 128]);
    }
}
