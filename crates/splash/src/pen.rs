//! Draws one picture. Everything is in the pixels of the design, and lands on whole pixels of the display.

use std::fmt::Write;
use std::path::Path;

use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg;

use crate::Result;
use crate::assets::Assets;
use crate::letters::Run;

pub struct Pen<'a> {
    assets: &'a Assets,
    scale: f64,
    width: i32,
    height: i32,
    /// A fine line.
    line: i32,
    /// The picture so far, as the inside of an SVG.
    svg: String,
    fades: usize,
}

#[derive(Clone, Copy)]
pub struct Style {
    pub size: u32,
    pub bold: bool,
}

pub const PLAIN: Style = Style {
    size: 12,
    bold: false,
};
pub const BOLD: Style = Style {
    size: 12,
    bold: true,
};

/// Which way a [`Pen::fade`] goes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Way {
    Right,
    Down,
}

impl<'a> Pen<'a> {
    pub fn new(assets: &'a Assets, (width, height): (i32, i32), scale: f64) -> Pen<'a> {
        let px = |length: i32| (f64::from(length) * scale + 0.5) as i32;
        Pen {
            assets,
            scale,
            width: px(width),
            height: px(height),
            line: px(1).max(1),
            svg: String::new(),
            fades: 0,
        }
    }

    fn px(&self, length: impl Into<f64>) -> i32 {
        (length.into() * self.scale + 0.5) as i32
    }

    fn add(&mut self, part: std::fmt::Arguments) {
        self.svg.write_fmt(part).expect("a string takes everything");
    }

    /// In pixels of the display: left, top, right, bottom.
    fn exactly(&mut self, [left, top, right, bottom]: [i32; 4], color: &str) {
        let (width, height) = (right - left, bottom - top);
        self.add(format_args!(
            r#"<rect x="{left}" y="{top}" width="{width}" height="{height}" fill="{color}" shape-rendering="crispEdges"/>"#
        ));
    }

    fn edges(&self, [x, y, width, height]: [f64; 4]) -> [i32; 4] {
        [
            self.px(x),
            self.px(y),
            self.px(x + width),
            self.px(y + height),
        ]
    }

    /// `area` is x, y, width and height.
    pub fn fill(&mut self, area: [i32; 4], color: &str) {
        self.exactly(self.edges(area.map(f64::from)), color);
    }

    /// Lines around a box, from the outer one to the inner one: the color at the top and left, then the other one.
    pub fn edge(&mut self, area: [i32; 4], lines: [(&str, &str); 2]) {
        self.edge_at(self.edges(area.map(f64::from)), lines);
    }

    fn edge_at(
        &mut self,
        [mut left, mut top, mut right, mut bottom]: [i32; 4],
        lines: [(&str, &str); 2],
    ) {
        let line = self.line;
        for (lit, dark) in lines {
            self.exactly([left, top, right, top + line], lit);
            self.exactly([left, top, left + line, bottom], lit);
            self.exactly([left, bottom - line, right, bottom], dark);
            self.exactly([right - line, top, right, bottom], dark);
            (left, top, right, bottom) = (left + line, top + line, right - line, bottom - line);
        }
    }

    pub fn fade(&mut self, area: [i32; 4], colors: &[&str], way: Way) {
        self.fade_at(self.edges(area.map(f64::from)), colors, way);
    }

    fn fade_at(&mut self, edges: [i32; 4], colors: &[&str], way: Way) {
        let name = format!("f{}", self.fades);
        self.fades += 1;
        let direction = if way == Way::Down {
            r#"x1="0" y1="0" x2="0" y2="1""#
        } else {
            ""
        };
        self.add(format_args!(r#"<linearGradient id="{name}" {direction}>"#));
        for (i, color) in colors.iter().enumerate() {
            let offset = i as f64 / (colors.len() - 1) as f64;
            self.add(format_args!(
                r#"<stop offset="{offset}" stop-color="{color}"/>"#
            ));
        }
        self.add(format_args!("</linearGradient>"));
        self.exactly(edges, &format!("url(#{name})"));
    }

    /// The whole picture as a window with a banner. The line below that is there, but no title and no banner.
    pub fn dialog(&mut self) {
        let look = self.assets;
        let color = |name| look.color(name);
        let width = f64::from(self.width) / self.scale;
        let height = f64::from(self.height) / self.scale;
        let whole = self.edges([0.0, 0.0, width, height]);
        self.exactly(whole, color("face"));
        self.edge_at(
            whole,
            [
                (color("face"), color("dark")),
                (color("light"), color("shadow")),
            ],
        );
        let title = self.edges([4.0, 4.0, width - 8.0, 18.0]);
        self.fade_at(title, &[color("title-from"), color("title-to")], Way::Right);
        self.exactly(self.edges([4.0, 118.0, width - 8.0, 1.0]), color("shadow"));
    }

    /// A drawing with a grid of its own, such as an icon, in a square of this width.
    pub fn put(&mut self, (x, y, width): (i32, i32, i32), drawing: &str, grid: u32) {
        let (x, y, width) = (self.px(x), self.px(y), self.px(width));
        self.add(format_args!(
            r#"<svg x="{x}" y="{y}" width="{width}" height="{width}" viewBox="0 0 {grid} {grid}">{drawing}</svg>"#
        ));
    }

    pub fn shape(&mut self, drawing: &str) {
        let scale = self.scale;
        self.add(format_args!(
            r#"<g transform="scale({scale})">{drawing}</g>"#
        ));
    }

    /// `line` is what the letters stand on. Small ones are pixel by pixel as the font has them, if the display allows it.
    pub fn text(&mut self, x: i32, line: i32, text: &str, color: &str, style: Style) {
        let letters = self.assets.letters(style.bold);
        if self.scale.fract() == 0.0 && letters.has(style.size) {
            let (mut path, mut x, zoom) = (String::new(), x, self.scale as i32);
            for character in text.chars() {
                let letter = letters.letter(character, style.size);
                for Run {
                    x: left,
                    y: top,
                    length,
                } in letter.runs
                {
                    let (left, top, length) =
                        ((x + left) * zoom, (line + top) * zoom, length * zoom);
                    write!(path, "M{left} {top}h{length}v{zoom}h-{length}z")
                        .expect("a string takes everything");
                }
                x += letter.advance;
            }
            self.add(format_args!(
                r#"<path fill="{color}" shape-rendering="crispEdges" d="{path}"/>"#
            ));
            return;
        }
        let size = (f64::from(style.size) * self.scale) as f32;
        let path = letters.outline(text, size, (self.px(x), self.px(line)));
        self.add(format_args!(r#"<path fill="{color}" d="{path}"/>"#));
    }

    pub fn picture(self) -> Result<Pixmap> {
        let (width, height, inside) = (self.width, self.height, self.svg);
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width}" height="{height}">{inside}</svg>"#
        );
        let tree =
            usvg::Tree::from_str(&svg, &usvg::Options::default(), &usvg::Resolvers::default())?;
        let mut picture =
            Pixmap::new(width as u32, height as u32).ok_or("a picture without pixels")?;
        resvg::render(&tree, Transform::default(), &mut picture.as_mut());
        Ok(picture)
    }

    /// As a PNG file.
    pub fn save(self, to: &Path) -> Result {
        let picture = self.picture()?;
        if let Some(folder) = to.parent() {
            std::fs::create_dir_all(folder)?;
        }
        std::fs::write(to, picture.encode_png()?)?;
        Ok(())
    }
}
