//! Signs that are drawn here and not taken from a font. Lines, blocks and dots, which programs put together to larger
//! drawings, go up to the edges of their cells, so that nothing is open between two of them, whatever the font has. `⎿` and
//! the signs of a player, such as `⏵`, are here because hardly any font has them. Those of a player stand beside words, like
//! letters.

use super::CellSize;

/// How much of each pixel of a cell of this size is covered. `None` for every sign that a font has to have.
pub(super) fn draw(sign: char, size: CellSize) -> Option<Vec<u8>> {
    let (width, height) = (size.wide, size.high);
    let mut mask = Mask {
        width,
        height,
        base: size.base,
        line: size.rule,
        pixels: vec![0; (width.max(0) * height.max(0)) as usize],
    };
    match sign {
        '─'..='╿' => mask.lines(sign),
        '⎯' => mask.lines('─'),
        '▀'..='▟' => mask.block(sign),
        '⎿' => mask.branch(),
        '⏴'..='⏺' => mask.player(sign),
        '\u{2800}'..='\u{28ff}' => mask.dots(sign as u32 - 0x2800),
        '\u{1fb00}'..='\u{1fb3b}' => mask.sextant(sign as u32 - 0x1fb00 + 1),
        '\u{e0b0}'..='\u{e0b3}' => mask.arrow(sign),
        _ => return None,
    }
    Some(mask.pixels)
}

struct Mask {
    width: i32,
    height: i32,
    /// From the top to the line that letters stand on.
    base: i32,
    /// How thick a thin line is.
    line: i32,
    pixels: Vec<u8>,
}

const DOUBLE: u8 = 3;

/// From `─` on: how thick the lines to the left, to the right, up and down are. 1 is thin, 2 thick, 3 double. Those that are
/// drawn in another way have 0000.
const ARMS: [&str; 8] = [
    "1100 2200 0011 0022 0000 0000 0000 0000 0000 0000 0000 0000 0101 0201 0102 0202",
    "1001 2001 1002 2002 0110 0210 0120 0220 1010 2010 1020 2020 0111 0211 0121 0112",
    "0122 0221 0212 0222 1011 2011 1021 1012 1022 2021 2012 2022 1101 2101 1201 2201",
    "1102 2102 1202 2202 1110 2110 1210 2210 1120 2120 1220 2220 1111 2111 1211 2211",
    "1121 1112 1122 2121 1221 2112 1212 2221 2212 2122 1222 2222 0000 0000 0000 0000",
    "3300 0033 0301 0103 0303 3001 1003 3003 0310 0130 0330 3010 1030 3030 0311 0133",
    "0333 3011 1033 3033 3301 1103 3303 3310 1130 3330 3311 1133 3333 0000 0000 0000",
    "0000 0000 0000 0000 1000 0010 0100 0001 2000 0020 0200 0002 1200 0012 2100 0021",
];

fn arms(sign: char) -> [u8; 4] {
    let at = (sign as usize).saturating_sub(0x2500);
    let four = ARMS.get(at / 16).map_or("", |row| row).as_bytes();
    std::array::from_fn(|arm| four.get(at % 16 * 5 + arm).map_or(0, |digit| digit - b'0'))
}

impl Mask {
    fn fill(&mut self, from: (i32, i32), to: (i32, i32), covered: u8) {
        for y in from.1.max(0)..to.1.min(self.height) {
            for x in from.0.max(0)..to.0.min(self.width) {
                let pixel = &mut self.pixels[(y * self.width + x) as usize];
                *pixel = (*pixel).max(covered);
            }
        }
    }

    /// Covers each pixel by how far this says its middle is inside, from 0 to 1.
    fn smooth(&mut self, inside: impl Fn(f32, f32) -> f32) {
        for y in 0..self.height {
            for x in 0..self.width {
                let covered = inside(x as f32 + 0.5, y as f32 + 0.5).clamp(0.0, 1.0);
                let pixel = &mut self.pixels[(y * self.width + x) as usize];
                *pixel = (*pixel).max((covered * 255.0).round() as u8);
            }
        }
    }

    /// Where something as thick as this begins, if it is in the middle.
    fn middle(room: i32, thick: i32) -> i32 {
        (room - thick) / 2
    }

    fn lines(&mut self, sign: char) {
        let heavy = |sign: char| 1 + (sign as i32 & 1);
        match sign {
            '┄' | '┅' => self.dashes(3, heavy(sign), true),
            '┆' | '┇' => self.dashes(3, heavy(sign), false),
            '┈' | '┉' => self.dashes(4, heavy(sign), true),
            '┊' | '┋' => self.dashes(4, heavy(sign), false),
            '╌' | '╍' => self.dashes(2, heavy(sign), true),
            '╎' | '╏' => self.dashes(2, heavy(sign), false),
            '╭' => self.bend(1.0, 1.0),
            '╮' => self.bend(-1.0, 1.0),
            '╯' => self.bend(-1.0, -1.0),
            '╰' => self.bend(1.0, -1.0),
            '╱' => self.slope(true),
            '╲' => self.slope(false),
            '╳' => {
                self.slope(true);
                self.slope(false);
            }
            _ => {
                let [left, right, up, down] = arms(sign);
                self.arm(left, right, [up, down], true, false);
                self.arm(right, left, [up, down], true, true);
                self.arm(up, down, [left, right], false, false);
                self.arm(down, up, [left, right], false, true);
            }
        }
    }

    /// The places of a line of this kind across the middle of `room`: one, or two for a double one.
    fn lanes(&self, kind: u8, room: i32) -> Vec<(i32, i32)> {
        let line = self.line;
        match kind {
            0 => Vec::new(),
            DOUBLE => {
                let from = Mask::middle(room, 3 * line);
                vec![(from, from + line), (from + 2 * line, from + 3 * line)]
            }
            // A thick line has the thin one in it, so that both meet.
            kind => {
                let from = Mask::middle(room, line) - (i32::from(kind) - 1) * line / 2;
                vec![(from, from + i32::from(kind) * line)]
            }
        }
    }

    /// One line from the edge to where it meets the others. `sides` are the lines across it, the upper or left one first.
    /// `from_end` begins at the right or lower edge.
    fn arm(&mut self, kind: u8, opposite: u8, sides: [u8; 2], across: bool, from_end: bool) {
        let (long, wide) = match across {
            true => (self.width, self.height),
            false => (self.height, self.width),
        };
        let lines = self.lanes(sides[0].max(sides[1]), long);
        // Seen from this edge: the near end and the far end of what crosses.
        let seen = |(from, to): (i32, i32)| {
            if from_end {
                (long - to, long - from)
            } else {
                (from, to)
            }
        };
        let near = lines.iter().map(|lane| seen(*lane).1).min();
        let far = lines.iter().map(|lane| seen(*lane).1).max();
        let half = if from_end { long - long / 2 } else { long / 2 };
        let lanes = self.lanes(kind, wide);
        for (at, lane) in lanes.iter().enumerate() {
            let stop = if kind == DOUBLE {
                match (sides[at], sides[1 - at]) {
                    (0, 0) => half,
                    (0, _) if opposite > 0 => half,
                    (0, _) => far.unwrap_or(half),
                    (_, _) => near.unwrap_or(half),
                }
            } else {
                match (sides[0] > 0 && sides[1] > 0, opposite > 0) {
                    (true, _) => near.unwrap_or(half),
                    (false, true) => half,
                    (false, false) => far.unwrap_or(half),
                }
            };
            let (from, to) = if from_end {
                (long - stop, long)
            } else {
                (0, stop)
            };
            match across {
                true => self.fill((from, lane.0), (to, lane.1), 255),
                false => self.fill((lane.0, from), (lane.1, to), 255),
            }
        }
    }

    fn dashes(&mut self, count: i32, kind: i32, across: bool) {
        let (long, wide) = match across {
            true => (self.width, self.height),
            false => (self.height, self.width),
        };
        let lane = self.lanes(kind as u8, wide)[0];
        for at in 0..count {
            let (from, next) = (long * at / count, long * (at + 1) / count);
            let gap = ((next - from) / 3).max(1);
            let (from, to) = (from + gap / 2, next - (gap - gap / 2));
            match across {
                true => self.fill((from, lane.0), (to, lane.1), 255),
                false => self.fill((lane.0, from), (lane.1, to), 255),
            }
        }
    }

    /// A round corner to the right (1) or left (-1), and down (1) or up (-1).
    fn bend(&mut self, right: f32, down: f32) {
        let half = self.line as f32 / 2.0;
        let middle = |room: i32| Mask::middle(room, self.line) as f32 + half;
        let (x, y) = (middle(self.width), middle(self.height));
        let round = (self.width.min(self.height) as f32 / 2.0).floor();
        self.smooth(|px, py| {
            // Seen from the middle of the bend, with both of its ends in front.
            let (along, below) = ((px - x) * right, (py - y) * down);
            let off = if along >= round {
                below.abs()
            } else if below >= round {
                along.abs()
            } else {
                ((round - along).hypot(round - below) - round).abs()
            };
            half + 0.5 - off
        });
    }

    fn slope(&mut self, up: bool) {
        let (width, height) = (self.width as f32, self.height as f32);
        let (half, long) = (self.line as f32 / 2.0, width.hypot(height));
        self.smooth(|x, y| {
            let x = if up { width - x } else { x };
            half + 0.5 - (x * height - y * width).abs() / long
        });
    }

    fn block(&mut self, sign: char) {
        let (width, height) = (self.width, self.height);
        let part = |room: i32, eighths: i32| (room * eighths + 4) / 8;
        let at = sign as i32 - 0x2580;
        match at {
            0 => self.fill((0, 0), (width, height - part(height, 4)), 255),
            1..=8 => self.fill((0, height - part(height, at)), (width, height), 255),
            9..=15 => self.fill((0, 0), (part(width, 16 - at), height), 255),
            16 => self.fill((part(width, 4), 0), (width, height), 255),
            17..=19 => self.fill((0, 0), (width, height), [64, 128, 191][at as usize - 17]),
            20 => self.fill((0, 0), (width, part(height, 1)), 255),
            21 => self.fill((width - part(width, 1), 0), (width, height), 255),
            _ => {
                // Upper left, upper right, lower left, lower right.
                const QUARTERS: [u8; 10] = [4, 8, 1, 13, 9, 7, 11, 2, 6, 14];
                let quarters = QUARTERS[at as usize - 22];
                let (x, y) = (part(width, 4), height - part(height, 4));
                for (bit, from, to) in [
                    (1, (0, 0), (x, y)),
                    (2, (x, 0), (width, y)),
                    (4, (0, y), (x, height)),
                    (8, (x, y), (width, height)),
                ] {
                    if quarters & bit != 0 {
                        self.fill(from, to, 255);
                    }
                }
            }
        }
    }

    /// Braille, which programs draw curves with.
    fn dots(&mut self, bits: u32) {
        const PLACES: [(i32, i32); 8] = [
            (0, 0),
            (0, 1),
            (0, 2),
            (1, 0),
            (1, 1),
            (1, 2),
            (0, 3),
            (1, 3),
        ];
        let size = (self.width / 5).max(self.height / 12).max(1);
        for (bit, (column, row)) in PLACES.iter().enumerate() {
            if bits & (1 << bit) != 0 {
                let x = (self.width * (2 * column + 1) / 2 - size) / 2;
                let y = (self.height * (2 * row + 1) / 4 - size) / 2;
                self.fill((x, y), (x + size, y + size), 255);
            }
        }
    }

    /// Two by three blocks.
    fn sextant(&mut self, at: u32) {
        // The left half and the right half are signs of their own already.
        let bits = at + u32::from(at >= 21) + u32::from(at >= 41);
        for bit in 0..6 {
            if bits & (1 << bit) != 0 {
                let (column, row) = (bit % 2, bit / 2);
                self.fill(
                    (self.width * column / 2, self.height * row / 3),
                    (self.width * (column + 1) / 2, self.height * (row + 1) / 3),
                    255,
                );
            }
        }
    }

    /// Leads down from above to the line that letters stand on, and there to the right.
    fn branch(&mut self) {
        let (from, to) = self.lanes(1, self.width)[0];
        self.fill((from, 0), (to, self.base), 255);
        let below = (from, self.base - self.line);
        self.fill(below, (self.width, self.base), 255);
    }

    /// All of these are equally high, and their middle is that of the letters beside them, a little below that of capitals.
    fn player(&mut self, sign: char) {
        /// Where the middle is, between that of small letters and that of capitals, as a part of the way down to the line that it stands on.
        const MIDDLE: f32 = 0.74;
        // Free at both sides, so that two of them don't touch.
        let free = (self.width / 8).max(1);
        let side = (self.width - 2 * free).max(1).min(self.height);
        let half = side as f32 / 2.0;
        let x = (self.width - side) / 2;
        let y = (self.base as f32 * MIDDLE - half).round() as i32;
        let y = y.clamp(0, self.height - side);
        let (middle_x, middle_y) = (x as f32 + half, y as f32 + half);
        match sign {
            '⏸' => {
                // Two bars and what is between them need three pixels, however narrow the cell is.
                let wide = side.max(3);
                let bar = (wide - wide / 3) / 2;
                let x = (self.width - wide) / 2;
                self.fill((x, y), (x + bar, y + side), 255);
                self.fill((x + wide - bar, y), (x + wide, y + side), 255);
            }
            '⏹' => self.fill((x, y), (x + side, y + side), 255),
            '⏺' => self.smooth(|x, y| half + 0.5 - (x - middle_x).hypot(y - middle_y)),
            _ => self.smooth(|x, y| {
                let (right, down) = (x - middle_x, y - middle_y);
                // How far it is from the middle to where the sign points, and to the side.
                let (ahead, aside) = match sign {
                    '⏴' => (-right, down),
                    '⏵' => (right, down),
                    '⏶' => (-down, right),
                    _ => (down, right),
                };
                let slant = 2.0 / 5.0_f32.sqrt();
                let inside = ((half - ahead) / 2.0 - aside.abs()) * slant;
                (inside + 0.5).min(half + 0.5 - ahead.abs())
            }),
        }
    }

    /// The pointed ends that many prompts have.
    fn arrow(&mut self, sign: char) {
        let (width, height, line) = (self.width as f32, self.height as f32, self.line as f32);
        let (to_right, full) = (sign < '\u{e0b2}', sign as u32 & 1 == 0);
        self.smooth(|x, y| {
            let x = if to_right { x } else { width - x };
            let edge = width * (1.0 - (2.0 * y / height - 1.0).abs());
            let slant = height / 2.0 / (height / 2.0).hypot(width);
            let inside = (edge - x) * slant;
            if full {
                inside + 0.5
            } else {
                line / 2.0 + 0.5 - (inside - line / 2.0).abs()
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(wide: i32, high: i32, rule: i32) -> CellSize {
        CellSize {
            wide,
            high,
            base: high * 4 / 5,
            rule,
            letter: 0.0,
        }
    }

    fn picture(sign: char) -> Vec<String> {
        let size = cell(9, 15, 1);
        let mask = draw(sign, size).unwrap();
        mask.chunks(size.wide as usize)
            .map(|row| {
                row.iter()
                    .map(|covered| if *covered > 127 { '#' } else { '.' })
                    .collect()
            })
            .collect()
    }

    /// Which edges a sign touches, and how often: left, right, top, bottom.
    fn touches(sign: char) -> [usize; 4] {
        let rows = picture(sign);
        let count = |line: String| line.chars().filter(|pixel| *pixel == '#').count();
        let column = |at: usize| rows.iter().map(|row| row.as_bytes()[at] as char).collect();
        [column(0), column(8), rows[0].clone(), rows[14].clone()].map(count)
    }

    #[test]
    fn every_line_goes_to_the_edges_that_its_neighbors_go_on_from() {
        for sign in '─'..='╿' {
            let arms = arms(sign);
            if arms != [0; 4] {
                assert_eq!(
                    touches(sign),
                    arms.map(|arm| [0, 1, 2, 2][usize::from(arm)]),
                    "{sign}"
                );
            }
        }
        for (sign, sides) in [
            ('╭', [0, 1, 0, 1]),
            ('╮', [1, 0, 0, 1]),
            ('╯', [1, 0, 1, 0]),
            ('╰', [0, 1, 1, 0]),
            // Its second line is on the line that letters stand on, so no edge below.
            ('⎿', [0, 1, 1, 0]),
        ] {
            assert_eq!(touches(sign), sides, "{sign}");
        }
    }

    #[test]
    fn double_lines_have_closed_corners_and_an_open_middle() {
        assert_eq!(
            picture('╔')[5..11],
            [
                ".........",
                "...######",
                "...#.....",
                "...#.####",
                "...#.#...",
                "...#.#..."
            ]
        );
        assert_eq!(
            picture('╬')[5..10],
            [
                "...#.#...",
                "####.####",
                ".........",
                "####.####",
                "...#.#..."
            ]
        );
        assert_eq!(
            picture('╤')[6..10],
            ["#########", ".........", "#########", "....#...."]
        );
        assert_eq!(picture('╟')[7], "...#.####");
    }

    #[test]
    fn blocks_fill_what_their_names_say() {
        let covered = |sign| picture(sign).concat().matches('#').count();
        assert_eq!(covered('█'), 9 * 15);
        assert_eq!(covered('▀') + covered('▄'), 9 * 15);
        assert_eq!(covered('▌') + covered('▐'), 9 * 15);
        assert_eq!(covered('▚') + covered('▞'), 9 * 15);
        assert_eq!(covered('▙') + covered('▝'), 9 * 15);
        assert_eq!(covered('\u{28ff}'), 8 * covered('⠁'));
        assert_eq!(draw('░', cell(2, 1, 1)).unwrap(), [64, 64]);
    }

    #[test]
    fn signs_of_a_player_are_one_family_beside_letters() {
        assert_eq!(
            picture('⏵')[5..12],
            [
                ".#.......",
                ".###.....",
                ".#####...",
                ".#######.",
                ".#####...",
                ".###.....",
                ".#......."
            ]
        );
        let back = |row: &String| row.chars().rev().collect::<String>();
        let turned: Vec<_> = picture('⏵').iter().map(back).collect();
        assert_eq!(picture('⏴'), turned);
        let (up, mut down) = (picture('⏶'), picture('⏷'));
        down[5..12].reverse();
        assert_eq!((&up, &up[5][..]), (&down, "....#...."));
        for (wide, high) in [(4, 8), (6, 13), (7, 15), (8, 17), (10, 22), (12, 26)] {
            let size = cell(wide, high, 1);
            // The first and the last row in which something is covered.
            let rows = |mask: &[u8]| {
                let at = |pixel: Option<usize>| pixel.unwrap() as i32 / wide;
                let first = mask.iter().position(|covered| *covered > 0);
                (at(first), at(mask.iter().rposition(|covered| *covered > 0)))
            };
            let (top, bottom) = rows(&draw('⏹', size).unwrap());
            assert!(0 < top && bottom < size.base, "at {wide}");
            for sign in '⏴'..='⏺' {
                let mask = draw(sign, size).unwrap();
                assert_eq!(rows(&mask), (top, bottom), "{sign} at {wide}");
                // So the next one doesn't touch it.
                let mut edge = mask.iter().skip(wide as usize - 1).step_by(wide as usize);
                assert!(edge.all(|covered| *covered == 0), "{sign} at {wide}");
            }
        }
    }

    #[test]
    fn the_bars_of_a_pause_never_close() {
        for wide in 3..40 {
            let mask = draw('⏸', cell(wide, wide * 2, 1)).unwrap();
            let mut rows = mask.chunks(wide as usize);
            let row = rows.find(|row| row.contains(&255)).unwrap();
            let bars = row.split(|covered| *covered == 0);
            let bars: Vec<_> = bars.filter(|bar| !bar.is_empty()).collect();
            assert!(bars.len() == 2 && bars[0] == bars[1], "at {wide}: {row:?}");
        }
    }

    #[test]
    fn a_line_extension_is_drawn_like_a_line() {
        assert_eq!(picture('⎯'), picture('─'));
        assert_eq!(picture('⎿')[11], "....#####");
        assert!(picture('⎿')[12].chars().all(|pixel| pixel == '.'));
    }

    #[test]
    fn letters_are_left_to_the_font() {
        for sign in ['a', '█', '→', '■', '⎾', '⏳', '⏻', '\u{e0a0}'] {
            assert_eq!(draw(sign, cell(9, 15, 1)).is_some(), sign == '█', "{sign}");
        }
    }

    #[test]
    fn no_size_is_too_small() {
        for sign in ('─'..='▟')
            .chain('⏴'..='⏺')
            .chain(['⎿', '⎯'])
            .chain('\u{2800}'..='\u{28ff}')
            .chain('\u{1fb00}'..='\u{1fb3b}')
            .chain('\u{e0b0}'..='\u{e0b3}')
        {
            for (width, height) in [(0, 0), (1, 1), (2, 4), (3, 5), (40, 90), (90, 40)] {
                assert_eq!(
                    draw(sign, cell(width, height, 3)).unwrap().len(),
                    (width * height) as usize
                );
            }
        }
    }
}
