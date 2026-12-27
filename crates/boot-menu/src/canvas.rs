//! Draws into memory. Places are in the pixels of the design, and land on whole pixels of the display, as in `doma-splash`.

use crate::colors::*;
use crate::letters::Font;
use crate::menu::Sentence;
use crate::pictures::Picture;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

/// What is drawn with, in the size of the display.
pub struct Kit {
    pub hundredths: u32,
    pub fonts: [Font; 2],
    pub banner: Picture,
}

impl Kit {
    pub fn new(hundredths: u32) -> Kit {
        Kit {
            hundredths,
            fonts: crate::pictures::letters(),
            banner: crate::pictures::banner(hundredths),
        }
    }

    pub fn px(&self, length: i32) -> i32 {
        (length * self.hundredths as i32 + 50).div_euclid(100)
    }

    /// Shortens a text to so many pixels of the design, with dots at its end.
    pub fn cut(&self, text: &str, width: i32) -> String {
        let fits = |text: &str| self.fonts[0].width(text, 12, self.hundredths) <= self.px(width);
        if fits(text) {
            return text.into();
        }
        let mut short: String = text.into();
        while short.pop().is_some() {
            let cut = alloc::format!("{}…", short.trim_end());
            if fits(&cut) {
                return cut;
            }
        }
        short
    }

    /// A sentence that fits, however long the name in it is.
    pub fn sentence(&self, Sentence { name, rest }: &Sentence, width: i32) -> String {
        let around = self.fonts[0].width(&alloc::format!("“”{rest}"), 12, self.hundredths);
        let room = width - around * 100 / self.hundredths as i32 - 2;
        alloc::format!("“{}”{rest}", self.cut(name, room))
    }
}

pub struct Canvas<'a> {
    pub kit: &'a Kit,
    /// In pixels of the display.
    pub width: i32,
    pub height: i32,
    pub pixels: Vec<u32>,
}

/// Places are x, y, width and height.
pub type Area = [i32; 4];

impl<'a> Canvas<'a> {
    pub fn new(kit: &'a Kit, (width, height): (i32, i32), ground: u32) -> Canvas<'a> {
        Canvas {
            kit,
            width,
            height,
            pixels: vec![ground; (width * height) as usize],
        }
    }

    fn edges(&self, [x, y, width, height]: Area) -> [i32; 4] {
        [x, y, x + width, y + height].map(|place| self.kit.px(place))
    }

    fn exactly(&mut self, [left, top, right, bottom]: [i32; 4], color: u32) {
        let (left, right) = (left.clamp(0, self.width), right.clamp(0, self.width));
        for y in top.max(0)..bottom.min(self.height) {
            let row = (y * self.width) as usize;
            self.pixels[row + left as usize..row + right.max(left) as usize].fill(color);
        }
    }

    pub fn fill(&mut self, area: Area, color: u32) {
        self.exactly(self.edges(area), color);
    }

    /// Lines around a box, from the outer one to the inner one: the color at the top and left, then the other one.
    pub fn edge(&mut self, area: Area, lines: &[(u32, u32)]) {
        let line = self.kit.px(1).max(1);
        let [mut left, mut top, mut right, mut bottom] = self.edges(area);
        for (lit, dark) in lines {
            self.exactly([left, top, right, top + line], *lit);
            self.exactly([left, top, left + line, bottom], *lit);
            self.exactly([left, bottom - line, right, bottom], *dark);
            self.exactly([right - line, top, right, bottom], *dark);
            (left, top, right, bottom) = (left + line, top + line, right - line, bottom - line);
        }
    }

    /// From one color at the left to another one at the right.
    pub fn fade(&mut self, area: Area, from: u32, to: u32) {
        let [left, top, right, bottom] = self.edges(area);
        for x in left..right {
            let much = (2 * (x - left) + 1) * 128 / (right - left);
            self.exactly([x, top, x + 1, bottom], mixed(from, to, much as u32));
        }
    }

    pub fn put(&mut self, x: i32, y: i32, picture: &Picture) {
        let (left, top) = (self.kit.px(x), self.kit.px(y));
        for y in 0..picture.height.min(self.height - top) {
            let width = picture.width.min(self.width - left).max(0) as usize;
            let from = &picture.pixels[(y * picture.width) as usize..][..width];
            let to = ((top + y) * self.width + left) as usize;
            self.pixels[to..to + width].copy_from_slice(from);
        }
    }

    /// `line` is what the letters stand on.
    pub fn text(&mut self, x: i32, line: i32, text: &str, color: u32) {
        self.letters(self.kit.px(x), line, text, color, 12, false);
    }

    pub fn bold(&mut self, x: i32, line: i32, text: &str, color: u32, size: u32) {
        self.letters(self.kit.px(x), line, text, color, size, true);
    }

    fn letters(&mut self, left: i32, line: i32, text: &str, color: u32, size: u32, bold: bool) {
        let kit = self.kit;
        let drawn = kit.fonts[usize::from(bold)].draw(text, size, kit.hundredths);
        let (left, top) = (left - 1, kit.px(line) - drawn.line);
        for y in 0..drawn.height {
            for x in 0..drawn.width {
                let much = drawn.pixels[(y * drawn.width + x) as usize];
                let (x, y) = (left + x, top + y);
                if much > 0 && (0..self.width).contains(&x) && (0..self.height).contains(&y) {
                    let pixel = &mut self.pixels[(y * self.width + x) as usize];
                    *pixel = mixed(*pixel, color, u32::from(much) + u32::from(much >> 7));
                }
            }
        }
    }

    /// The width of a plain text, in pixels of the display.
    fn long(&self, text: &str) -> i32 {
        self.kit.fonts[0].width(text, 12, self.kit.hundredths)
    }

    // --- What Doma's windows are made of

    /// A raised window with its title.
    pub fn window(&mut self, area: Area, title: &str) {
        let [x, y, width, _] = area;
        self.fill(area, FACE);
        self.edge(area, &[(FACE, DARK), (LIGHT, SHADOW)]);
        self.fade([x + 4, y + 4, width - 8, 18], TITLE_FROM, TITLE_TO);
        self.bold(x + 8, y + 17, title, TITLE_INK, 12);
    }

    /// Where a list is.
    pub fn sunk(&mut self, area: Area) {
        self.fill(area, DOC);
        self.edge(area, &[(SHADOW, LIGHT), (DARK, FACE)]);
    }

    /// The head of a column.
    pub fn head(&mut self, area: Area, text: &str) {
        self.fill(area, FACE);
        self.edge(area, &[(LIGHT, DARK)]);
        self.text(area[0] + 6, area[1] + 13, text, INK);
    }

    /// A line across: dark, and light below.
    pub fn groove(&mut self, x: i32, y: i32, width: i32) {
        self.fill([x, y, width, 1], SHADOW);
        self.fill([x, y + 1, width, 1], LIGHT);
    }

    /// The letter after `&` has a line below it, and pressing it does the same as a click.
    pub fn button(&mut self, area: Area, label: &str, first: bool, focus: bool) {
        self.fill(area, FACE);
        if first {
            self.edge(area, &[(INK, INK), (LIGHT, DARK), (FACE, SHADOW)]);
        } else {
            self.edge(area, &[(LIGHT, DARK), (FACE, SHADOW)]);
        }
        let (before, after) = label.split_once('&').unwrap_or((label, ""));
        let text = alloc::format!("{before}{after}");
        let [left, _, right, _] = self.edges(area);
        let left = left + (right - left - self.long(&text)) / 2;
        let line = area[1] + 15;
        self.letters(left, line, &text, INK, 12, false);
        if let Some(letter) = after.chars().next() {
            let from = left + self.long(before);
            let to = from + self.long(letter.encode_utf8(&mut [0; 4]));
            let (top, high) = (self.kit.px(line + 1), self.kit.px(1).max(1));
            self.exactly([from, top, to, top + high], INK);
        }
        if focus {
            self.dots([area[0] + 4, area[1] + 4, area[2] - 8, area[3] - 8], INK);
        }
    }

    /// Two colors, pixel by pixel.
    pub fn checker(&mut self, area: Area, one: u32, other: u32) {
        let line = self.kit.px(1).max(1);
        let [left, top, right, bottom] = self.edges(area);
        for (row, y) in (top..bottom).step_by(line as usize).enumerate() {
            for (column, x) in (left..right).step_by(line as usize).enumerate() {
                let color = if (row + column) % 2 == 0 { one } else { other };
                self.exactly([x, y, (x + line).min(right), (y + line).min(bottom)], color);
            }
        }
    }

    /// A line of dots around what the keyboard acts on.
    pub fn dots(&mut self, area: Area, color: u32) {
        let line = self.kit.px(1).max(1);
        let [left, top, right, bottom] = self.edges(area);
        for x in (left..right).step_by(2 * line as usize) {
            self.exactly([x, top, (x + line).min(right), top + line], color);
            self.exactly([x, bottom - line, (x + line).min(right), bottom], color);
        }
        for y in (top..bottom).step_by(2 * line as usize) {
            self.exactly([left, y, left + line, (y + line).min(bottom)], color);
            self.exactly([right - line, y, right, (y + line).min(bottom)], color);
        }
    }
}

/// `much` of 256 parts are the second color.
fn mixed(one: u32, other: u32, much: u32) -> u32 {
    let part = |shift: u32| {
        let (one, other) = (one >> shift & 255, other >> shift & 255);
        ((one * (256 - much) + other * much + 128) >> 8) << shift
    };
    part(16) | part(8) | part(0)
}
