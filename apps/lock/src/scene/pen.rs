//! Draws a scene: its shapes as an SVG, and skies and lights by hand, because an SVG has only eight bits for a color. The picture is
//! 720 units high, and as wide as the display is in that measure.

#![expect(
    clippy::too_many_arguments,
    reason = "a shape has a place, a size and a color"
)]

use doma_look::Picture;
use doma_toolkit::Rect;
use std::collections::HashMap;
use std::f64::consts::PI;
use std::fmt::Write;
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Ink(pub f64, pub f64, pub f64);

pub(super) const fn ink(rgb: u32) -> Ink {
    Ink(
        ((rgb >> 16) & 255) as f64,
        ((rgb >> 8) & 255) as f64,
        (rgb & 255) as f64,
    )
}

impl Ink {
    pub fn to(self, other: Ink, part: f64) -> Ink {
        let mix = |a: f64, b: f64| a + (b - a) * part;
        Ink(
            mix(self.0, other.0),
            mix(self.1, other.1),
            mix(self.2, other.2),
        )
    }
    pub fn times(self, by: Ink) -> Ink {
        Ink(
            self.0 * by.0 / 255.0,
            self.1 * by.1 / 255.0,
            self.2 * by.2 / 255.0,
        )
    }
    pub fn lit(self, by: f64) -> Ink {
        Ink(
            (self.0 * by).min(255.0),
            (self.1 * by).min(255.0),
            (self.2 * by).min(255.0),
        )
    }
    pub fn css(self) -> String {
        let b = |v: f64| v.round().clamp(0.0, 255.0) as u8;
        format!("#{:02x}{:02x}{:02x}", b(self.0), b(self.1), b(self.2))
    }
}

/// The same numbers every time.
pub(crate) struct Dice(pub u64);
impl Dice {
    pub fn roll(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }
    pub fn within(&mut self, from: f64, to: f64) -> f64 {
        from + (to - from) * self.roll()
    }
}

pub(super) type P = (f64, f64);

/// From this height to that one, with these colors on the way.
type Band = (f64, f64, Vec<(f64, Ink)>);

/// Light that is laid over everything, exact and without rings.
pub(super) enum Shine {
    Glow {
        x: f64,
        y: f64,
        r: f64,
        color: Ink,
        a: f64,
    },
    /// From a point into a direction, `wide` for each unit of its length. `fades` says how strong it is so far away.
    Beam {
        from: P,
        to: P,
        wide: f64,
        color: Ink,
        fades: Box<dyn Fn(f64) -> f64>,
    },
}

pub(super) struct Svg {
    pub w: f64,
    /// How large a pixel is.
    pixel: f64,
    /// Skies and waters: from where, to where, and their colors.
    bands: Vec<Band>,
    under: Vec<Shine>,
    over: Vec<Shine>,
    /// Glows that are used again and again, and their names.
    known: HashMap<String, String>,
    defs: String,
    body: String,
    n: usize,
}

impl Svg {
    pub fn new(w: f64, pixel: f64) -> Svg {
        Svg {
            w,
            pixel,
            bands: vec![],
            under: vec![],
            over: vec![],
            known: Default::default(),
            defs: String::new(),
            body: String::new(),
            n: 0,
        }
    }
    /// This part of it, in pixels.
    fn finish(&self, part: Rect) -> String {
        let units = |pixels: i32| f64::from(pixels) * self.pixel;
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{}" height="{}" viewBox="{} {} {} {}"><defs>{}</defs>{}</svg>"#,
            part.width,
            part.height,
            units(part.x),
            units(part.y),
            units(part.width),
            units(part.height),
            self.defs,
            self.body
        )
    }
    pub fn raw(&mut self, text: &str) {
        self.body.push_str(text);
    }
    fn name(&mut self) -> String {
        self.n += 1;
        format!("g{}", self.n)
    }
    /// A fade over the whole of what it fills. `to` is its direction in that box.
    pub fn fade(&mut self, to: P, stops: &[(f64, Ink, f64)]) -> String {
        let name = self.name();
        let _ = write!(
            self.defs,
            r#"<linearGradient id="{name}" x1="0" y1="0" x2="{}" y2="{}">"#,
            to.0, to.1
        );
        self.stops(stops);
        self.defs.push_str("</linearGradient>");
        format!("url(#{name})")
    }
    /// A fade between two points of the picture.
    pub fn fade_at(&mut self, a: P, b: P, stops: &[(f64, Ink, f64)]) -> String {
        let name = self.name();
        let _ = write!(
            self.defs,
            r#"<linearGradient id="{name}" gradientUnits="userSpaceOnUse" x1="{:.2}" y1="{:.2}" x2="{:.2}" y2="{:.2}">"#,
            a.0, a.1, b.0, b.1
        );
        self.stops(stops);
        self.defs.push_str("</linearGradient>");
        format!("url(#{name})")
    }
    pub fn radial(&mut self, stops: &[(f64, Ink, f64)]) -> String {
        let name = self.name();
        let _ = write!(self.defs, r#"<radialGradient id="{name}">"#);
        self.stops(stops);
        self.defs.push_str("</radialGradient>");
        format!("url(#{name})")
    }
    fn stops(&mut self, stops: &[(f64, Ink, f64)]) {
        for (at, color, a) in stops {
            let _ = write!(
                self.defs,
                r#"<stop offset="{at}" stop-color="{}" stop-opacity="{a}"/>"#,
                color.css()
            );
        }
    }
    pub fn rect(&mut self, x: f64, y: f64, w: f64, h: f64, fill: &str, a: f64) {
        let _ = write!(
            self.body,
            r#"<rect x="{x:.2}" y="{y:.2}" width="{w:.2}" height="{h:.2}" fill="{fill}"{}/>"#,
            opacity(a)
        );
    }
    pub fn round(&mut self, x: f64, y: f64, w: f64, h: f64, r: f64, fill: &str, a: f64) {
        let _ = write!(
            self.body,
            r#"<rect x="{x:.2}" y="{y:.2}" width="{w:.2}" height="{h:.2}" rx="{r:.2}" fill="{fill}"{}/>"#,
            opacity(a)
        );
    }
    pub fn poly(&mut self, points: &[P], fill: &str, a: f64) {
        self.body.push_str("<path d=\"");
        for (n, (x, y)) in points.iter().enumerate() {
            let _ = write!(self.body, "{}{x:.2} {y:.2}", if n == 0 { 'M' } else { 'L' });
        }
        let _ = write!(self.body, r#"Z" fill="{fill}"{}/>"#, opacity(a));
    }
    pub fn line(&mut self, points: &[P], width: f64, color: &str, a: f64) {
        self.body.push_str("<path d=\"");
        for (n, (x, y)) in points.iter().enumerate() {
            let _ = write!(self.body, "{}{x:.2} {y:.2}", if n == 0 { 'M' } else { 'L' });
        }
        let _ = write!(
            self.body,
            r#"" fill="none" stroke="{color}" stroke-width="{width}" stroke-linejoin="round" stroke-linecap="round"{}/>"#,
            opacity(a)
        );
    }
    pub fn path(&mut self, d: &str, fill: &str, a: f64) {
        let _ = write!(self.body, r#"<path d="{d}" fill="{fill}"{}/>"#, opacity(a));
    }
    pub fn oval(&mut self, x: f64, y: f64, rx: f64, ry: f64, fill: &str, a: f64) {
        let _ = write!(
            self.body,
            r#"<ellipse cx="{x:.2}" cy="{y:.2}" rx="{rx:.2}" ry="{ry:.2}" fill="{fill}"{}/>"#,
            opacity(a)
        );
    }
    pub fn dot(&mut self, x: f64, y: f64, r: f64, fill: &str, a: f64) {
        self.oval(x, y, r, r, fill, a);
    }
}

fn opacity(a: f64) -> String {
    if a >= 1.0 {
        String::new()
    } else {
        format!(r#" opacity="{a:.3}""#)
    }
}

// ---------------------------------------------------------------- the night of the start of the computer

pub(super) const LAMP: Ink = ink(0xffdf70);
pub(super) const DUSK: Ink = Ink(12.0, 22.0, 48.0);

/// What the night makes of a color: it takes most of it away, and what is left is a little blue.
pub(super) fn night(color: Ink) -> Ink {
    let c = color.to(DUSK, 0.62);
    Ink(c.0 * 0.90, c.1 * 0.97, c.2 * 1.18)
}

pub(super) fn night_sky(s: &mut Svg, down: f64) {
    s.band(
        0.0,
        down,
        &[
            (0.0, ink(0x040917)),
            (0.45, ink(0x0a1a44)),
            (0.85, ink(0x1d3f7c)),
            (1.0, ink(0x355c98)),
        ],
    );
}

pub(super) fn stars(
    s: &mut Svg,
    seed: u64,
    count: usize,
    down: f64,
    turn: f64,
    moon: (f64, f64, f64),
    aside: f64,
) {
    let mut dice = Dice(seed);
    let w = s.w;
    for n in 0..count {
        let (x, y) = (dice.roll() * (w + 200.0), dice.roll().powf(1.4) * down);
        let x = (x + turn).rem_euclid(w + 200.0) - 100.0;
        if x < 230.0 + aside && y < 104.0 && moon.2 > 0.0 {
            continue;
        } // The time stands there.
        if (x - moon.0).hypot(y - moon.1) < moon.2 {
            continue;
        }
        let pale = 1.0 - (y / down).powi(2) * 0.8;
        let color = [ink(0xffffff), ink(0x8fb4e8), ink(0xc9d8f2)][n % 3].css();
        let size = [0.7, 0.8, 0.7, 1.05][n % 4];
        s.dot(x, y, size, &color, pale);
        if n % 13 == 0 {
            for (a, b) in [(4.2, 0.45), (0.45, 4.2)] {
                s.rect(
                    x - a / 2.0 - 0.2,
                    y - b / 2.0,
                    a + 0.4,
                    b,
                    &ink(0x8fb4e8).css(),
                    0.55 * pale,
                );
            }
        }
    }
}

/// The crescent of the start of the computer. `r` is its radius.
pub(super) fn moon(s: &mut Svg, x: f64, y: f64, r: f64) {
    s.under.push(Shine::Glow {
        x: x - r * 0.3,
        y,
        r: r * 7.5,
        color: ink(0x86aee8),
        a: 0.34,
    });
    let k = r / 12.0;
    s.raw(&format!(
        r##"<g transform="translate({x:.2} {y:.2}) scale({k:.3}) translate(-350 -25)"><path d="M349 13a12 12 0 1 0 9 19a10 10 0 0 1-9-19z" fill="#fff3b0"/></g>"##
    ));
}

/// Where the moon stands: `t` goes from 0, at its rise at the left, to 1.
pub(super) fn moon_path(w: f64, t: f64) -> P {
    (w * (0.10 + 0.80 * t), 330.0 - 235.0 * (PI * t).sin())
}

pub(super) fn glow(s: &mut Svg, x: f64, y: f64, r: f64, color: Ink, a: f64) {
    s.over.push(Shine::Glow { x, y, r, color, a });
}

/// The same, where things that come later can stand in front of it.
pub(super) fn spot(s: &mut Svg, x: f64, y: f64, r: f64, color: Ink, a: f64) {
    let key = format!("{color:?}{a}");
    let fill = match s.known.get(&key) {
        Some(known) => known.clone(),
        None => {
            let made = s.radial(&[
                (0.0, color, a),
                (0.25, color, a * 0.45),
                (0.6, color, a * 0.1),
                (1.0, color, 0.0),
            ]);
            s.known.insert(key, made.clone());
            made
        }
    };
    s.dot(x, y, r, &fill, 1.0);
}

/// Light on water or on wet stones: dashes that get wider and paler on their way down.
pub(super) fn shimmer(
    s: &mut Svg,
    seed: u64,
    x: f64,
    wide: f64,
    from: f64,
    to: f64,
    step: f64,
    color: Ink,
    a: f64,
) {
    let mut dice = Dice(seed);
    let css = color.css();
    let mut y = from;
    while y < to {
        let t = (y - from) / (to - from);
        let width = wide * (0.5 + 0.9 * dice.roll()) * (1.0 + t * 0.9);
        let off = dice.within(-0.35, 0.35) * wide * (1.0 + t);
        s.round(
            x - width / 2.0 + off,
            y,
            width,
            step * 0.42,
            step * 0.2,
            &css,
            a * (1.0 - t).powf(1.1),
        );
        y += step * (1.0 + t * 0.5);
    }
}

impl Svg {
    /// A sky or water from this height to that one.
    pub fn band(&mut self, from: f64, to: f64, colors: &[(f64, Ink)]) {
        self.bands.push((from, to, colors.to_vec()));
    }

    pub fn beam(
        &mut self,
        from: P,
        to: P,
        wide: f64,
        color: Ink,
        fades: impl Fn(f64) -> f64 + 'static,
    ) {
        self.over.push(Shine::Beam {
            from,
            to,
            wide,
            color,
            fades: Box::new(fades),
        });
    }

    /// This part of the picture, in pixels. Skies and lights are worked out finer than a display can show them, and what is lost on
    /// the way to eight bits is spread over the pixels, so that nobody sees bands or rings. A pixel is the same in every part that
    /// it is in.
    pub fn part(self, part: Rect) -> Option<Picture> {
        if part.width <= 0 || part.height <= 0 {
            return None;
        }
        let (width, height) = (part.width as usize, part.height as usize);
        let mut light = Light {
            pixels: vec![[0.0; 3]; width * height],
            part,
            pixel: self.pixel,
        };
        for (from, to, colors) in &self.bands {
            light.band(*from, *to, colors);
        }
        for shine in &self.under {
            light.add(shine);
        }
        let drawn = Picture::from_svg(&self.finish(part), part.width as u32, part.height as u32)?;
        for (below, above) in light.pixels.iter_mut().zip(drawn.pixels.iter()) {
            let rest = 1.0 - f32::from(above[3]) / 255.0;
            for n in 0..3 {
                below[n] = below[n] * rest + f32::from(above[n]);
            }
        }
        for shine in &self.over {
            light.add(shine);
        }
        let pixels: Vec<[u8; 4]> = light
            .pixels
            .chunks_exact(width)
            .zip(part.y..)
            .flat_map(|(row, y)| {
                row.iter()
                    .zip(part.x..)
                    .map(move |(color, x)| spread(color, x as f32, y as f32))
            })
            .collect();
        Some(Picture {
            width: part.width as u32,
            height: part.height as u32,
            pixels: pixels.into(),
        })
    }
}

/// Eight bits for each color. What is between two of them becomes a pattern without a pattern.
fn spread(color: &[f32; 3], x: f32, y: f32) -> [u8; 4] {
    let noise =
        |x: f32, y: f32| (52.982_918 * (0.067_110_56 * x + 0.005_837_15 * y).fract()).fract();
    let one = |n: usize| {
        let at = n as f32;
        // Too bright becomes as bright as it gets.
        (color[n] + noise(x + 37.0 * at, y + 17.0 * at)) as u8
    };
    [one(0), one(1), one(2), 255]
}

/// Colors before they are pixels, for a part of the picture.
struct Light {
    pixels: Vec<[f32; 3]>,
    part: Rect,
    pixel: f64,
}

impl Light {
    /// The rows or columns from one place in the picture to another, as they are counted in this part.
    fn range(&self, from: f64, to: f64, begin: i32, long: i32) -> Range<usize> {
        let at = |place: f64| {
            let place = (place / self.pixel) as i32 - begin;
            place.clamp(0, long) as usize
        };
        at(from.max(0.0))..at(to + self.pixel)
    }

    /// Where the middle of this row or column is in the picture.
    fn middle(&self, at: usize, begin: i32) -> f64 {
        (at as f64 + f64::from(begin) + 0.5) * self.pixel
    }

    fn band(&mut self, from: f64, to: f64, colors: &[(f64, Ink)]) {
        let width = self.part.width as usize;
        for row in self.range(from, to, self.part.y, self.part.height) {
            let t = (self.middle(row, self.part.y) - from) / (to - from);
            let n = colors.iter().rposition(|color| color.0 <= t).unwrap_or(0);
            let n = n.min(colors.len() - 2);
            let ((a, first), (b, second)) = (colors[n], colors[n + 1]);
            let color = first.to(second, ((t - a) / (b - a)).clamp(0.0, 1.0));
            let color = [color.0 as f32, color.1 as f32, color.2 as f32];
            self.pixels[row * width..(row + 1) * width].fill(color);
        }
    }

    fn add(&mut self, shine: &Shine) {
        match shine {
            Shine::Glow { x, y, r, color, a } => {
                let columns = self.range(x - r, x + r, self.part.x, self.part.width);
                for row in self.range(y - r, y + r, self.part.y, self.part.height) {
                    let down = (self.middle(row, self.part.y) - y).powi(2);
                    for column in columns.clone() {
                        let across = self.middle(column, self.part.x) - x;
                        let far = (across * across + down) / (r * r);
                        if far < 1.0 {
                            let near = 1.0 - far.sqrt();
                            self.mix(column, row, color, a * near * near * near);
                        }
                    }
                }
            }
            Shine::Beam {
                from,
                to,
                wide,
                color,
                fades,
            } => {
                let long = to.0.hypot(to.1);
                let (dx, dy) = (to.0 / long, to.1 / long);
                for row in 0..self.part.height as usize {
                    let b = self.middle(row, self.part.y) - from.1;
                    for column in 0..self.part.width as usize {
                        let a = self.middle(column, self.part.x) - from.0;
                        let along = a * dx + b * dy;
                        if along < -2.0 {
                            continue;
                        }
                        let across = (a * -dy + b * dx) / (2.6 + wide * along.max(0.0));
                        if across.abs() < 2.6 {
                            // A bright middle in a wide, soft beam.
                            let across = across * across;
                            let soft = 0.62 * (-across * 1.1).exp() + 0.38 * (-across * 7.0).exp();
                            self.mix(column, row, color, soft * fades(along.max(0.0)));
                        }
                    }
                }
            }
        }
    }

    fn mix(&mut self, column: usize, row: usize, color: &Ink, a: f64) {
        let pixel = &mut self.pixels[row * self.part.width as usize + column];
        let a = a as f32;
        for (is, light) in pixel.iter_mut().zip([color.0, color.1, color.2]) {
            *is += (light as f32 - *is) * a;
        }
    }
}
