//! Which part of a picture shows, and its pixels at that size.

use doma_toolkit::{Picture, Rect, Size};

/// From this on, each pixel of the picture is a square with sharp edges.
const SQUARES: f64 = 3.0;
/// The steps of the buttons, as in the viewer of Windows XP.
const STEP: f64 = 1.25;
const LEAST: f64 = 0.01;
const MOST: f64 = 32.0;
const BANDS: usize = 4;
/// Fewer pixels than this aren't worth a second thread.
const MANY: usize = 100_000;

/// How somebody looks at a picture.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Sight {
    /// Pixels of the display for one of the picture. `None` shows all of it, and nothing larger than it is.
    pub zoom: Option<f64>,
    /// How far the middle of the picture is from the middle of the window, in pixels of the display.
    pub off: (f64, f64),
    /// Quarter turns to the right.
    pub turns: u8,
}

impl Sight {
    /// All of a picture, turned like this.
    pub fn whole(turns: u8) -> Sight {
        Sight {
            turns,
            ..Sight::default()
        }
    }

    /// The size of a picture as it is turned now.
    pub fn size(&self, own: (u32, u32)) -> (f64, f64) {
        let (width, height) = (f64::from(own.0), f64::from(own.1));
        if self.turns.is_multiple_of(2) {
            (width, height)
        } else {
            (height, width)
        }
    }

    pub fn by(&self, own: (u32, u32), room: Size) -> f64 {
        let (width, height) = self.size(own);
        self.zoom.unwrap_or_else(|| {
            let fits = (f64::from(room.width) / width).min(f64::from(room.height) / height);
            fits.clamp(f64::MIN_POSITIVE, 1.0)
        })
    }

    /// Where the whole picture is, from the corner of the window.
    pub fn place(&self, own: (u32, u32), room: Size) -> Rect {
        let (by, (width, height)) = (self.by(own, room), self.size(own));
        let (width, height) = (
            (width * by).round().max(1.0),
            (height * by).round().max(1.0),
        );
        let x = ((f64::from(room.width) - width) / 2.0 + self.off.0).round();
        let y = ((f64::from(room.height) - height) / 2.0 + self.off.1).round();
        Rect::new(x as i32, y as i32, width as i32, height as i32)
    }

    /// How far it can be moved to each side. Nothing where all of it shows.
    fn way(&self, own: (u32, u32), room: Size) -> (f64, f64) {
        let (by, (width, height)) = (self.by(own, room), self.size(own));
        let most = |long: f64, room: i32| ((long * by - f64::from(room)) / 2.0).max(0.0);
        (most(width, room.width), most(height, room.height))
    }

    /// Whether there is more of it than shows.
    pub fn can_move(&self, own: (u32, u32), room: Size) -> bool {
        self.way(own, room) != (0.0, 0.0)
    }

    pub fn moved(mut self, own: (u32, u32), room: Size, x: f64, y: f64) -> Sight {
        let (across, down) = self.way(own, room);
        self.off = (
            (self.off.0 + x).clamp(-across, across),
            (self.off.1 + y).clamp(-down, down),
        );
        self
    }

    /// Larger or smaller, and what is at this place stays there. It counts from the middle of the window.
    pub fn zoomed(mut self, own: (u32, u32), room: Size, to: f64, at: (f64, f64)) -> Sight {
        let before = self.by(own, room);
        // Never smaller than all of it, unless that is larger than the picture itself.
        let all = Sight::whole(self.turns).by(own, room);
        let to = to.clamp(all.clamp(LEAST, 1.0).min(before), MOST.max(before));
        self.zoom = Some(to);
        let stays = |at: f64, off: f64| at - (at - off) / before * to;
        self.off = (stays(at.0, self.off.0), stays(at.1, self.off.1));
        if to <= all {
            self.zoom = None;
        }
        self.moved(own, room, 0.0, 0.0)
    }

    /// One step of a button. It stops at 100%.
    pub fn stepped(self, own: (u32, u32), room: Size, larger: bool) -> Sight {
        let by = self.by(own, room);
        let to = if larger { by * STEP } else { by / STEP };
        let passes = (by < 0.999 && to > 1.0) || (by > 1.001 && to < 1.0);
        self.zoomed(own, room, if passes { 1.0 } else { to }, (0.0, 0.0))
    }
}

/// A copy of a picture: its size, and its pixels row by row.
#[derive(Clone, Copy)]
pub struct Copy<'a> {
    pub width: u32,
    pub height: u32,
    pub pixels: &'a [[u8; 4]],
}

/// What shows through where a picture is clear: squares of so many pixels in two colors.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Squares {
    pub side: i32,
    pub colors: [[u8; 4]; 2],
}

/// Draws the part of a picture that is in this part of the window. `whole` is where all of it would be, and `turns` how it is
/// turned. The copy should be the smallest one that isn't smaller than that.
pub fn draw(copy: Copy, turns: u8, whole: Rect, part: Rect, behind: Option<Squares>) -> Picture {
    let (width, height) = (part.width.max(0) as usize, part.height.max(0) as usize);
    let pen = Pen::new(copy, turns, whole, part, behind);
    let mut pixels = vec![[0; 4]; width * height];
    if width * height < MANY {
        pen.rows(0, width, &mut pixels);
    } else {
        let rows = height.div_ceil(BANDS);
        std::thread::scope(|scope| {
            let mut bands = pixels.chunks_mut(rows * width).enumerate();
            let own = bands.next();
            for (at, band) in bands {
                let pen = &pen;
                scope.spawn(move || pen.rows(at * rows, width, band));
            }
            if let Some((_, band)) = own {
                pen.rows(0, width, band);
            }
        });
    }
    Picture {
        width: width as u32,
        height: height as u32,
        pixels: pixels.into(),
    }
}

/// Where each pixel of the window comes from, in parts of 65536 of a pixel of the copy.
struct Pen<'a> {
    from: Copy<'a>,
    start: (i64, i64),
    /// One pixel to the right, and one down.
    right: (i64, i64),
    down: (i64, i64),
    /// Each pixel is one of the copy, and nothing between two of them.
    is_sharp: bool,
    part: Rect,
    behind: Option<Squares>,
}

const ONE: f64 = 65536.0;

impl<'a> Pen<'a> {
    fn new(from: Copy<'a>, turns: u8, whole: Rect, part: Rect, behind: Option<Squares>) -> Pen<'a> {
        let (width, height) = (f64::from(from.width), f64::from(from.height));
        let (wide, high) = (
            f64::from(whole.width.max(1)),
            f64::from(whole.height.max(1)),
        );
        // Pixels of the copy for one of the window.
        let (one, other) = match turns % 2 {
            0 => (width / wide, height / high),
            _ => (width / high, height / wide),
        };
        let x = f64::from(part.x - whole.x) + 0.5;
        let y = f64::from(part.y - whole.y) + 0.5;
        let (start, right, down) = match turns % 4 {
            0 => ((x * one, y * other), (one, 0.0), (0.0, other)),
            1 => ((y * one, height - x * other), (0.0, -other), (one, 0.0)),
            2 => (
                (width - x * one, height - y * other),
                (-one, 0.0),
                (0.0, -other),
            ),
            _ => ((width - y * one, x * other), (0.0, other), (-one, 0.0)),
        };
        let is_sharp = one <= 1.0 / SQUARES || (one == 1.0 && other == 1.0);
        // The middle of a pixel is where its color is.
        let half = if is_sharp { 0.0 } else { 0.5 };
        let fixed = |(x, y): (f64, f64)| ((x * ONE).floor() as i64, (y * ONE).floor() as i64);
        Pen {
            from,
            start: fixed((start.0 - half, start.1 - half)),
            right: fixed(right),
            down: fixed(down),
            is_sharp,
            part,
            behind,
        }
    }

    fn rows(&self, first: usize, width: usize, band: &mut [[u8; 4]]) {
        for (row, pixels) in band.chunks_exact_mut(width.max(1)).enumerate() {
            let at = (first + row) as i64;
            let start = (
                self.start.0 + self.down.0 * at,
                self.start.1 + self.down.1 * at,
            );
            match self.is_sharp {
                true => self.sharp(start, pixels),
                false => self.smooth(start, pixels),
            }
            if let Some(behind) = self.behind {
                self.fill(behind, self.part.y + at as i32, pixels);
            }
        }
    }

    /// The nearest pixel.
    fn sharp(&self, (mut x, mut y): (i64, i64), pixels: &mut [[u8; 4]]) {
        let (last_x, last_y) = (
            i64::from(self.from.width) - 1,
            i64::from(self.from.height) - 1,
        );
        let line = self.from.width as usize;
        for pixel in pixels {
            let (u, v) = ((x >> 16).clamp(0, last_x), (y >> 16).clamp(0, last_y));
            *pixel = self.from.pixels[v as usize * line + u as usize];
            x += self.right.0;
            y += self.right.1;
        }
    }

    /// The four pixels around, each by how near it is.
    fn smooth(&self, (mut x, mut y): (i64, i64), pixels: &mut [[u8; 4]]) {
        let line = self.from.width as usize;
        let (last_x, last_y) = (
            i64::from(self.from.width - 1) << 16,
            i64::from(self.from.height - 1) << 16,
        );
        let from = self.from.pixels;
        for pixel in pixels {
            let (u, v) = (x.clamp(0, last_x), y.clamp(0, last_y));
            let at = (v >> 16) as usize * line + (u >> 16) as usize;
            let right = usize::from(u < last_x);
            let below = if v < last_y { line } else { 0 };
            let (across, down) = ((u >> 8 & 255) as u64, (v >> 8 & 255) as u64);
            let above = mix(spread(from[at]), spread(from[at + right]), across);
            let under = mix(
                spread(from[at + below]),
                spread(from[at + below + right]),
                across,
            );
            *pixel = join(mix(above, under, down));
            x += self.right.0;
            y += self.right.1;
        }
    }

    fn fill(&self, behind: Squares, y: i32, pixels: &mut [[u8; 4]]) {
        let row = y.div_euclid(behind.side);
        for (at, pixel) in pixels.iter_mut().enumerate() {
            let through = u16::from(255 - pixel[3]);
            if through > 0 {
                let column = (self.part.x + at as i32).div_euclid(behind.side);
                let color = behind.colors[(row + column).rem_euclid(2) as usize];
                for (part, color) in pixel.iter_mut().zip(color) {
                    *part += ((u16::from(color) * through + 127) / 255) as u8;
                }
            }
        }
    }
}

/// The four parts of a color in one number, each with room above it, so that all of them are worked out at once.
#[inline(always)]
fn spread(color: [u8; 4]) -> u64 {
    let all = u64::from(u32::from_le_bytes(color));
    let two = (all | all << 16) & 0x0000_ffff_0000_ffff;
    (two | two << 8) & 0x00ff_00ff_00ff_00ff
}

#[inline(always)]
fn join(color: u64) -> [u8; 4] {
    let two = (color | color >> 8) & 0x0000_ffff_0000_ffff;
    ((two | two >> 16) as u32).to_le_bytes()
}

/// `by` is between 0 and 255, of 256.
#[inline(always)]
fn mix(one: u64, other: u64, by: u64) -> u64 {
    ((one * (256 - by) + other * by) >> 8) & 0x00ff_00ff_00ff_00ff
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWN: (u32, u32) = (400, 200);
    const ROOM: Size = Size {
        width: 100,
        height: 100,
    };

    #[test]
    fn what_is_under_the_pointer_stays_there() {
        let sight = Sight::default();
        assert_eq!(sight.by(OWN, ROOM), 0.25);
        // 30 to the right of the middle is 120 pixels of the picture.
        let closer = sight.zoomed(OWN, ROOM, 1.0, (30.0, 0.0));
        assert_eq!(closer.off, (-90.0, 0.0));
        assert_eq!(closer.place(OWN, ROOM), Rect::new(-240, -50, 400, 200));
        // Not further than its edge.
        let edge = closer.moved(OWN, ROOM, 500.0, 500.0);
        assert_eq!(
            edge.place(OWN, ROOM).origin(),
            Rect::new(0, 0, 1, 1).origin()
        );
        let back = edge.zoomed(OWN, ROOM, 0.01, (0.0, 0.0));
        assert_eq!(back, Sight::default(), "all of it, in the middle");
        assert!(closer.can_move(OWN, ROOM) && !back.can_move(OWN, ROOM));
    }

    #[test]
    fn steps_stop_at_a_hundred_percent_and_small_pictures_stay_small() {
        let mut sight = Sight::default();
        let mut seen = Vec::new();
        for _ in 0..9 {
            sight = sight.stepped(OWN, ROOM, true);
            seen.push(sight.by(OWN, ROOM));
        }
        assert!(seen.contains(&1.0), "{seen:?}");
        assert_eq!(Sight::default().by((10, 5), ROOM), 1.0);
        assert_eq!(Sight::whole(1).place(OWN, ROOM), Rect::new(25, 0, 50, 100));
    }

    /// Four pixels: a and b above, c and d below.
    const FOUR: [[u8; 4]; 4] = [
        [10, 0, 0, 255],
        [20, 0, 0, 255],
        [30, 0, 0, 255],
        [40, 0, 0, 255],
    ];

    fn turned(turns: u8, side: i32) -> Vec<u8> {
        let copy = Copy {
            width: 2,
            height: 2,
            pixels: &FOUR,
        };
        let all = Rect::new(0, 0, side, side);
        let picture = draw(copy, turns, all, all, None);
        picture.pixels.iter().map(|pixel| pixel[0]).collect()
    }

    #[test]
    fn each_turn_goes_to_the_right() {
        assert_eq!(turned(0, 2), [10, 20, 30, 40]);
        assert_eq!(turned(1, 2), [30, 10, 40, 20]);
        assert_eq!(turned(2, 2), [40, 30, 20, 10]);
        assert_eq!(turned(3, 2), [20, 40, 10, 30]);
        // Close up, every pixel is a square. Before that, there is something between them.
        assert_eq!(turned(0, 8)[..8], [10, 10, 10, 10, 20, 20, 20, 20]);
        let between = turned(0, 4);
        assert!(
            between[0] == 10 && between[3] == 20 && (11..20).contains(&between[1]),
            "{between:?}"
        );
    }

    #[test]
    fn a_part_is_the_same_as_in_the_whole_and_squares_show_through() {
        let pixels: Vec<[u8; 4]> = (0..64 * 64)
            .map(|at| [(at % 64 * 4) as u8, (at / 64 * 4) as u8, 0, 255])
            .collect();
        let copy = Copy {
            width: 64,
            height: 64,
            pixels: &pixels,
        };
        let whole = Rect::new(-20, -30, 91, 91);
        let all = draw(copy, 0, whole, Rect::new(0, 0, 60, 50), None);
        let part = draw(copy, 0, whole, Rect::new(10, 20, 30, 20), None);
        assert_eq!(part.pixel(3, 4), all.pixel(13, 24));
        let clear = Copy {
            width: 1,
            height: 1,
            pixels: &[[0, 0, 0, 0]],
        };
        let squares = Squares {
            side: 2,
            colors: [[255; 4], [200, 200, 200, 255]],
        };
        let four = Rect::new(0, 0, 4, 1);
        let through = draw(clear, 0, four, four, Some(squares));
        assert_eq!(
            through
                .pixels
                .iter()
                .map(|pixel| pixel[0])
                .collect::<Vec<_>>(),
            [255, 255, 200, 200]
        );
    }
}
