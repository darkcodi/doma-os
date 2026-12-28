//! Doma's pointers, pixel by pixel: white with a dark line around it, all in the same hand.
//!
//! They are drawn for a scale of 1. Larger ones follow the same steps with finer ones, so that slants stay smooth and straight
//! lines sharp. The compositor shows them. The program of this crate makes a theme of them, for apps that load the pictures
//! themselves.

pub use cursor_icon::CursorIcon;

/// `#` is dark, `w` is white, and everything else is clear.
type Rows = &'static [&'static str];

const ARROW: Rows = &[
    "#..........",
    "##.........",
    "#w#........",
    "#ww#.......",
    "#www#......",
    "#wwww#.....",
    "#wwwww#....",
    "#wwwwww#...",
    "#wwwwwww#..",
    "#wwwwwwww#.",
    "#wwwww#####",
    "#ww#ww#....",
    "#w#.#ww#...",
    "##..#ww#...",
    "#....#ww#..",
    ".....#ww#..",
    "......#ww#.",
    "......#ww#.",
    ".......##..",
];

const SIDEWAYS: Rows = &[
    "....#...........#....",
    "...##...........##...",
    "..#w#...........#w#..",
    ".#ww#############ww#.",
    "#wwwwwwwwwwwwwwwwwww#",
    ".#ww#############ww#.",
    "..#w#...........#w#..",
    "...##...........##...",
    "....#...........#....",
];

/// From the upper left to the lower right.
const SLANTED: Rows = &[
    "########.......",
    "#wwwwww#.......",
    "#wwwww#........",
    "#wwww#.........",
    "#wwwww#........",
    "#ww#www#.......",
    "#w#.#www#....##",
    "##...#www#...##",
    "##....#www#.#w#",
    ".......#www#ww#",
    "........#wwwww#",
    ".........#wwww#",
    "........#wwwww#",
    ".......#wwwwww#",
    ".......########",
];

const ALL_WAYS: Rows = &[
    "..........#..........",
    ".........#w#.........",
    "........#www#........",
    ".......#wwwww#.......",
    ".......###w###.......",
    ".........#w#.........",
    ".........#w#.........",
    "...##....#w#....##...",
    "..#w#....#w#....#w#..",
    ".#ww######w######ww#.",
    "#wwwwwwwwwwwwwwwwwww#",
    ".#ww######w######ww#.",
    "..#w#....#w#....#w#..",
    "...##....#w#....##...",
    ".........#w#.........",
    ".........#w#.........",
    ".......###w###.......",
    ".......#wwwww#.......",
    "........#www#........",
    ".........#w#.........",
    "..........#..........",
];

/// Dark with a white line, because it is too thin for anything else.
const BEAM: Rows = &[
    "wwwwwwwww",
    "w###w###w",
    "wwww#wwww",
    "...w#w...",
    "...w#w...",
    "...w#w...",
    "...w#w...",
    "...w#w...",
    "...w#w...",
    "...w#w...",
    "...w#w...",
    "...w#w...",
    "...w#w...",
    "...w#w...",
    "...w#w...",
    "wwww#wwww",
    "w###w###w",
    "wwwwwwwww",
];

const CROSS: Rows = &[
    ".......www.......",
    ".......w#w.......",
    ".......w#w.......",
    ".......w#w.......",
    ".......w#w.......",
    ".......w#w.......",
    ".......w#w.......",
    "wwwwwwww#wwwwwwww",
    "w###############w",
    "wwwwwwww#wwwwwwww",
    ".......w#w.......",
    ".......w#w.......",
    ".......w#w.......",
    ".......w#w.......",
    ".......w#w.......",
    ".......w#w.......",
    ".......www.......",
];

/// Its finger points at a link.
const HAND: Rows = &[
    ".....##..........",
    "....#ww#.........",
    "....#ww#.........",
    "....#ww#.........",
    "....#ww#.........",
    "....#ww###.......",
    "....#ww#ww###....",
    "....#ww#ww#ww##..",
    "....#ww#ww#ww#w#.",
    ".##.#ww#ww#ww#ww#",
    "#ww##wwwwwwww#ww#",
    "#www#wwwwwwwwwww#",
    ".#ww#wwwwwwwwwww#",
    "..#w#wwwwwwwwwww#",
    "..#wwwwwwwwwwwww#",
    "...#wwwwwwwwwwww#",
    "...#wwwwwwwwwww#.",
    "....#wwwwwwwwww#.",
    "....#wwwwwwwwww#.",
    ".....#wwwwwwww#..",
    ".....#wwwwwwww#..",
    ".....##########..",
];

/// Something here can be taken along.
const OPEN: Rows = &[
    ".......##.......",
    "...##.#ww###....",
    "..#ww##ww#ww#...",
    "..#ww##ww#ww#.#.",
    "...#ww#ww#ww##w#",
    "...#ww#ww#ww#ww#",
    ".##.#wwwwwww#ww#",
    "#ww##wwwwwwwwww#",
    "#wwwwwwwwwwwwww#",
    ".#wwwwwwwwwwwww#",
    "..#wwwwwwwwwwww#",
    "..#wwwwwwwwwww#.",
    "...#wwwwwwwwww#.",
    "....#wwwwwwwww#.",
    ".....#wwwwwww#..",
    ".....#########..",
];

const CLOSED: Rows = &[
    "...##.##.##....",
    "..#ww#ww#ww##..",
    "..#ww#ww#ww#w#.",
    "...#wwwwwwwwww#",
    "..##wwwwwwwwww#",
    ".#w#wwwwwwwwww#",
    ".#wwwwwwwwwwww#",
    "..#wwwwwwwwww#.",
    "...#wwwwwwwww#.",
    "....#wwwwwww#..",
    "....#wwwwwww#..",
    "....#########..",
];

const HOURGLASS: Rows = &[
    "#############",
    "#wwwwwwwwwww#",
    "#############",
    ".#wwwwwwwww#.",
    ".#wwwwwwwww#.",
    ".#wwwwwwwww#.",
    ".#ww#w#w#ww#.",
    ".#www#w#www#.",
    "..#www#www#..",
    "...#wwwww#...",
    "....#w#w#....",
    "....#w#w#....",
    "...#wwwww#...",
    "..#www#www#..",
    ".#wwwwwwwww#.",
    ".#wwww#wwww#.",
    ".#www#w#www#.",
    ".#ww#w#w#ww#.",
    ".#w#w#w#w#w#.",
    "#############",
    "#wwwwwwwwwww#",
    "#############",
];

const NO: Rows = &[
    ".....#######.....",
    "...##wwwwwww##...",
    "..#wwwwwwwwwww#..",
    ".#wwww#####wwww#.",
    ".#wwwww#...##ww#.",
    "#ww##www#....#ww#",
    "#ww#.#www#...#ww#",
    "#ww#..#www#..#ww#",
    "#ww#...#www#.#ww#",
    "#ww#....#www##ww#",
    "#ww#.....#wwwwww#",
    "#ww#......#wwwww#",
    ".#ww##.....#www#.",
    ".#wwww#####wwww#.",
    "..#wwwwwwwwwww#..",
    "...##wwwwwww##...",
    ".....#######.....",
];

/// What stands beside the arrow, and where.
const SMALL_HOURGLASS: Rows = &[
    "#########",
    ".#wwwww#.",
    ".#w#w#w#.",
    "..#w#w#..",
    "...#w#...",
    "..#www#..",
    ".#ww#ww#.",
    ".#w#w#w#.",
    "#########",
];
const PLUS: Rows = &[
    "#########",
    "#wwwwwww#",
    "#www#www#",
    "#www#www#",
    "#w#####w#",
    "#www#www#",
    "#www#www#",
    "#wwwwwww#",
    "#########",
];
const LINK: Rows = &[
    "#########",
    "#wwwwwww#",
    "#ww####w#",
    "#www###w#",
    "#ww####w#",
    "#w###w#w#",
    "#w##www##",
    "#wwwwwww#",
    "#########",
];
const QUESTION: Rows = &[
    ".wwwwwww.",
    "ww#####ww",
    "w##www##w",
    "wwwww##ww",
    "..ww##ww.",
    "..w##ww..",
    "..wwww...",
    "..w##w...",
    "..wwww...",
];

/// The size that the pointers are drawn for, as themes for pointers count it.
pub const SIZE: u32 = 24;

/// How often a pointer of this size, in pixels of the display, has the pixels of its drawing. From twice on, only as a whole: then
/// all of its lines are equally wide and sharp, also on a display with a scale of 1.25 or 1.5.
pub fn factor(size: f64) -> f64 {
    let factor = size.clamp(8.0, 256.0) / f64::from(SIZE);
    match factor < 2.0 {
        true => factor,
        false => factor.round(),
    }
}

/// How often the rings around the pointer come closer, before they are gone.
pub const STEPS: u32 = 12;

/// Three rings that close in on the pointer, to show where it is: white with a dark line on both sides, without soft edges. How
/// large a picture is, and its pixels as in [`Art::pixels`]. The pointer is in its middle.
pub fn rings(step: u32, scale: f64) -> (usize, Vec<(u8, u8)>) {
    const FIRST: f64 = 104.0;
    const APART: f64 = 24.0;
    const NEAREST: f64 = 8.0;
    let line = scale.round().max(1.0);
    let radius = FIRST - (FIRST - NEAREST) * f64::from(step.min(STEPS - 1)) / f64::from(STEPS - 1);
    let radii: Vec<f64> = (0..3)
        .map(|ring| radius - APART * f64::from(ring))
        .filter(|radius| *radius >= NEAREST)
        .map(|radius| (radius * scale).round())
        .collect();
    let half = (radius * scale).round() + 2.0 * line;
    let side = 2 * half as usize;
    let pixel = |at: usize| {
        let away = |at: usize| at as f64 + 0.5 - half;
        let way = away(at % side).hypot(away(at / side));
        let near = radii.iter().map(|radius| (way - radius).abs());
        match near.fold(f64::MAX, f64::min) {
            near if near < line => (255, 255),
            near if near < 2.0 * line => (0, 255),
            _ => (0, 0),
        }
    };
    (side, (0..side * side).map(pixel).collect())
}

/// One pointer: its letters, row by row, and the pixel that points.
pub struct Art {
    width: usize,
    letters: Vec<u8>,
    pub tip: (usize, usize),
}

/// The pointer for an icon, for a scale of 1.
pub fn of(icon: CursorIcon) -> Art {
    let middle = |rows: Rows| Art::new(rows, (rows[0].len() / 2, rows.len() / 2));
    let arrow = || Art::new(ARROW, (0, 0));
    match icon {
        CursorIcon::EwResize
        | CursorIcon::EResize
        | CursorIcon::WResize
        | CursorIcon::ColResize => middle(SIDEWAYS),
        CursorIcon::NsResize
        | CursorIcon::NResize
        | CursorIcon::SResize
        | CursorIcon::RowResize => middle(SIDEWAYS).turned(),
        CursorIcon::NwseResize | CursorIcon::NwResize | CursorIcon::SeResize => middle(SLANTED),
        CursorIcon::NeswResize | CursorIcon::NeResize | CursorIcon::SwResize => {
            middle(SLANTED).mirrored()
        }
        CursorIcon::Move | CursorIcon::AllScroll | CursorIcon::AllResize => middle(ALL_WAYS),
        CursorIcon::Text => middle(BEAM),
        CursorIcon::VerticalText => middle(BEAM).turned(),
        CursorIcon::Crosshair | CursorIcon::Cell => middle(CROSS),
        CursorIcon::Pointer => Art::new(HAND, (5, 0)),
        CursorIcon::Grab => middle(OPEN),
        CursorIcon::Grabbing => middle(CLOSED),
        CursorIcon::Wait => middle(HOURGLASS),
        CursorIcon::NotAllowed | CursorIcon::NoDrop => middle(NO),
        CursorIcon::Progress => arrow().with(SMALL_HOURGLASS, (12, 12)),
        CursorIcon::Copy | CursorIcon::DndAsk => arrow().with(PLUS, (11, 12)),
        CursorIcon::Alias => arrow().with(LINK, (11, 12)),
        CursorIcon::Help => arrow().with(QUESTION, (11, 1)),
        _ => arrow(),
    }
}

impl Art {
    fn new(rows: Rows, tip: (usize, usize)) -> Art {
        Art {
            width: rows[0].len(),
            letters: rows.concat().into_bytes(),
            tip,
        }
    }

    pub fn size(&self) -> (usize, usize) {
        (self.width, self.letters.len() / self.width)
    }

    /// The pixel that points, at `factor` times the size: the middle of what has become of it. That of an arrow stays its corner.
    pub fn tip_at(&self, factor: f64) -> (usize, usize) {
        let large = |at: usize| ((at as f64 + 0.5) * factor) as usize;
        match self.tip {
            (0, 0) => (0, 0),
            (x, y) => (large(x), large(y)),
        }
    }

    /// Beyond the edge, everything is clear.
    fn at(&self, x: isize, y: isize) -> u8 {
        let (width, height) = self.size();
        let inside = (0..width as isize).contains(&x) && (0..height as isize).contains(&y);
        match inside {
            true => self.letters[y as usize * width + x as usize],
            false => b'.',
        }
    }

    fn made(size: (usize, usize), tip: (usize, usize), at: impl Fn(usize, usize) -> u8) -> Art {
        let (width, height) = size;
        Art {
            width,
            letters: (0..width * height)
                .map(|place| at(place % width, place / width))
                .collect(),
            tip,
        }
    }

    /// Down instead of to the right.
    fn turned(&self) -> Art {
        let (width, height) = self.size();
        let at = |x, y| self.at(y as isize, x as isize);
        Art::made((height, width), (self.tip.1, self.tip.0), at)
    }

    fn mirrored(&self) -> Art {
        let (width, height) = self.size();
        let at = |x: usize, y| self.at((width - 1 - x) as isize, y as isize);
        Art::made((width, height), (width - 1 - self.tip.0, self.tip.1), at)
    }

    /// With a sign whose corner is here.
    fn with(&self, sign: Rows, corner: (usize, usize)) -> Art {
        let sign = Art::new(sign, (0, 0));
        let (width, height) = self.size();
        let (across, down) = sign.size();
        let size = (width.max(corner.0 + across), height.max(corner.1 + down));
        Art::made(size, self.tip, |x, y| {
            let (x, y) = (x as isize, y as isize);
            match sign.at(x - corner.0 as isize, y - corner.1 as isize) {
                b'.' => self.at(x, y),
                letter => letter,
            }
        })
    }

    /// Twice as large, with steps half as high along slants. This is the rule known as Scale2x.
    fn doubled(&self) -> Art {
        let (width, height) = self.size();
        let tip = (self.tip.0 * 2, self.tip.1 * 2);
        Art::made((width * 2, height * 2), tip, |x, y| {
            let at = |dx, dy| self.at((x / 2) as isize + dx, (y / 2) as isize + dy);
            // The two sides this quarter lies at, and the ones across from them.
            let side = |odd: usize| if odd % 2 == 1 { 1 } else { -1 };
            let (dx, dy) = (side(x), side(y));
            let (beside, above) = (at(dx, 0), at(0, dy));
            if beside == above && beside != at(-dx, 0) && above != at(0, -dy) {
                beside
            } else {
                at(0, 0)
            }
        })
    }

    /// The pixels at `factor` times the size, each with how white and how opaque it is.
    pub fn pixels(&self, factor: f64) -> (usize, usize, Vec<(u8, u8)>) {
        let mut large = Art::made(self.size(), self.tip, |x, y| {
            self.at(x as isize, y as isize)
        });
        let mut times = 1.0;
        // One step finer than it is shown, unless that is exact already.
        while times < factor || times < 4.0 * factor && factor.fract() != 0.0 {
            large = large.doubled();
            times *= 2.0;
        }
        let by = times / factor;
        let (width, height) = self.size();
        let whole = |size: usize| ((size as f64 * factor).ceil() as usize).max(1);
        let (width, height) = (whole(width), whole(height));
        let mut pixels = Vec::with_capacity(width * height);
        for y in 0..height {
            for x in 0..width {
                pixels.push(large.average((x as f64 * by, y as f64 * by), by));
            }
        }
        (width, height, pixels)
    }

    /// How white and how opaque a square of this size is on average.
    fn average(&self, (x, y): (f64, f64), size: f64) -> (u8, u8) {
        let part = |from: f64, at: isize| {
            let at = at as f64;
            ((at + 1.0).min(from + size) - at.max(from)).max(0.0)
        };
        let (mut white, mut opaque) = (0.0, 0.0);
        for row in y as isize..(y + size).ceil() as isize {
            for column in x as isize..(x + size).ceil() as isize {
                let covers = part(x, column) * part(y, row);
                match self.at(column, row) {
                    b'w' => (white, opaque) = (white + covers, opaque + covers),
                    b'#' => opaque += covers,
                    _ => {}
                }
            }
        }
        // Lines between two pixels would be pale. This way they stay dark, and slants are still smooth.
        let clear = |part: f64| ((part / (size * size) - 0.5) * 1.6 + 0.5).clamp(0.0, 1.0);
        let (white, opaque) = (clear(white), clear(opaque));
        let byte = |part: f64| (part * 255.0).round() as u8;
        (byte(white.min(opaque)), byte(opaque))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Rows; 15] = [
        ARROW,
        SIDEWAYS,
        SLANTED,
        ALL_WAYS,
        BEAM,
        CROSS,
        HAND,
        OPEN,
        CLOSED,
        HOURGLASS,
        NO,
        SMALL_HOURGLASS,
        PLUS,
        LINK,
        QUESTION,
    ];

    #[test]
    fn every_row_is_as_long_as_the_others() {
        for rows in ALL {
            assert!(
                rows.iter().all(|row| row.len() == rows[0].len()),
                "{rows:?}"
            );
        }
    }

    #[test]
    fn at_twice_the_size_nothing_is_between_black_white_and_clear() {
        let art = of(CursorIcon::Default);
        for factor in [1.0, 2.0, 4.0] {
            let (_, _, pixels) = art.pixels(factor);
            let sharp =
                |(white, opaque): &(u8, u8)| [0, 255].contains(white) && [0, 255].contains(opaque);
            assert!(pixels.iter().all(sharp), "at {factor}");
        }
        assert!(
            art.pixels(1.5)
                .2
                .iter()
                .any(|(_, opaque)| ![0, 255].contains(opaque))
        );
    }

    #[test]
    fn large_ones_are_whole_multiples_on_every_display() {
        for (size, scale, wanted) in [
            (24.0, 1.0, 1.0),
            (24.0, 1.5, 1.5),
            (48.0, 1.0, 2.0),
            (48.0, 1.5, 3.0),
            (72.0, 1.0, 3.0),
            (72.0, 1.25, 4.0),
            (72.0, 1.5, 5.0),
            (72.0, 2.0, 6.0),
        ] {
            assert_eq!(factor(size * scale), wanted, "{size} at {scale}");
        }
    }

    #[test]
    fn rings_come_closer_until_one_is_left_around_the_pointer() {
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let sides: Vec<usize> = (0..STEPS).map(|step| rings(step, scale).0).collect();
            assert!(sides.is_sorted_by(|before, after| before > after));
            for step in 0..STEPS {
                let (side, pixels) = rings(step, scale);
                assert_eq!(pixels.len(), side * side);
                let middle = pixels[side / 2 * side + side / 2];
                assert_eq!(middle, (0, 0), "nothing covers the pointer");
                let top = &pixels[side / 2..][..1];
                assert_eq!(top, [(0, 255)], "the first ring touches the edge");
            }
        }
    }

    /// For somebody who wants to see them: all of them on a light and a dark ground, at every scale.
    #[test]
    fn a_picture_of_all_of_them() {
        let Some(folder) = std::env::var_os("DOMA_PICTURES") else {
            return;
        };
        let all = [
            CursorIcon::Default,
            CursorIcon::EwResize,
            CursorIcon::NsResize,
            CursorIcon::NwseResize,
            CursorIcon::NeswResize,
            CursorIcon::Move,
            CursorIcon::Text,
            CursorIcon::Pointer,
            CursorIcon::Grab,
            CursorIcon::Grabbing,
            CursorIcon::Wait,
            CursorIcon::Progress,
            CursorIcon::Crosshair,
            CursorIcon::NotAllowed,
            CursorIcon::Copy,
            CursorIcon::Alias,
            CursorIcon::Help,
        ];
        let mut sheet = image::RgbImage::from_fn(all.len() as u32 * 60, 220, |x, _| {
            let dark = [0, 0x24, 0x6a];
            image::Rgb(if x / 30 % 2 == 0 {
                [0xd4, 0xd0, 0xc8]
            } else {
                dark
            })
        });
        for (row, factor) in [(4, 1.0), (30, 1.25), (62, 1.5), (102, 2.0), (150, 3.0)] {
            for (column, icon) in all.into_iter().enumerate() {
                let (width, _, pixels) = of(icon).pixels(factor);
                for (at, (white, opaque)) in pixels.into_iter().enumerate() {
                    let x = (column * 60 + 6 + at % width) as u32;
                    let y = (row + at / width) as u32;
                    if y < 220 && x < sheet.width() {
                        let under = sheet.get_pixel_mut(x, y);
                        for part in &mut under.0 {
                            let left = u32::from(*part) * u32::from(255 - opaque) / 255;
                            *part = (left + u32::from(white)).min(255) as u8;
                        }
                    }
                }
            }
        }
        let file = std::path::Path::new(&folder).join("pointers.png");
        sheet.save(file).expect("a folder for the pictures");
    }
}
