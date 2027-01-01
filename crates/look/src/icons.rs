use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::draw::Drawing;
use crate::{Color, Look, LookPlace, Picture};

/// Draws icons and glyphs, and keeps them for as long as they are in use.
#[derive(Debug)]
pub struct Icons {
    place: LookPlace,
    kept: HashMap<Key, Arc<Picture>>,
    /// What was in use before the last tidying up. It goes unless somebody asks for it again.
    older: HashMap<Key, Arc<Picture>>,
    /// Pixels in `kept`.
    pixels: usize,
    missed: HashSet<String>,
}

/// What is special about an icon right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub struct IconState {
    /// It is erased at the next restart: a small clock at the lower left says so.
    pub temporary: bool,
    pub light: Light,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Light {
    #[default]
    Normal,
    /// Selected in a folder: tinted navy.
    Selected,
    /// On the navy of a selection, where blue can't be seen: what is blue becomes white.
    OnSelection,
    /// Can't be used now: only the dark parts, grey, with a white copy to the lower right.
    Off,
}

/// Other names for icons. Programs ask for what they mean, and here it says which drawing that is.
const SAME: &[(&str, &str)] = &[
    ("about", "doma"),
    ("camera", "obs"),
    ("cleared", "trash"),
    ("disk", "storage"),
    ("drive", "storage"),
    ("firefox-aurora", "firefox"),
    ("firefox-beta", "firefox"),
    ("firefox-developer-edition", "firefox"),
    ("firefox-devedition", "firefox"),
    ("firefox-esr", "firefox"),
    ("firefox-nightly", "firefox"),
    ("gamepad", "steam"),
    ("network", "computers"),
    ("package", "archive"),
    ("printer", "print"),
    ("program", "app"),
    ("region", "internet"),
    ("security", "shield-on"),
    ("sound", "speaker"),
    ("table", "sheet"),
    ("tray-icons", "settings"),
    ("users", "person"),
    ("volume", "speaker"),
    ("warn", "warning"),
    ("welcome", "doma"),
    ("window", "app"),
];

/// The names of all icons that stand for a thing, such as an app or a kind of file. Each has a large and a small drawing.
pub fn icon_names() -> impl Iterator<Item = &'static str> {
    let names = crate::place::names_in(SETS[LARGE].folder);
    let others = SAME.iter().map(|(other, _)| *other);
    names.chain(others).filter(|name| *name != BADGE)
}

/// The names of the icons that are only small, for tool bars and the tray.
pub fn tool_icon_names() -> impl Iterator<Item = &'static str> {
    let large: HashSet<&str> = crate::place::names_in(SETS[LARGE].folder).collect();
    crate::place::names_in(SETS[SMALL].folder).filter(move |name| !large.contains(name))
}

/// Drawings made for one size.
struct Set {
    folder: &'static str,
    /// For icons from this size on, in logical pixels.
    from: f32,
}

/// The large and the small icons, and between and above them the logo, which has more in it the larger it is. The largest is the
/// computer with the logo on its screen, for System Properties.
const SETS: [Set; 6] = [
    Set {
        folder: "icons/112",
        from: 112.0,
    },
    Set {
        folder: "icons/64",
        from: 64.0,
    },
    Set {
        folder: "icons/48",
        from: 48.0,
    },
    Set {
        folder: "icons/32",
        from: 32.0,
    },
    Set {
        folder: "icons/24",
        from: 20.0,
    },
    Set {
        folder: "icons/16",
        from: 0.0,
    },
];
const LARGE: usize = 3;
const SMALL: usize = 5;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Key {
    name: String,
    /// Bits of the size and the scale.
    size: [u32; 2],
    how: How,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum How {
    Icon(IconState),
    Glyph(Color),
}

/// Room for all icons of a busy desktop at twice the size. More than that is tidied up.
const PIXELS_KEPT: usize = 512 * 1024;

impl Icons {
    pub fn new(_: &Look, place: &LookPlace) -> Icons {
        Icons {
            place: place.clone(),
            kept: HashMap::new(),
            older: HashMap::new(),
            pixels: 0,
            missed: HashSet::new(),
        }
    }

    /// An icon, `size` logical pixels wide and high. A name nobody knows gets the icon for unknown files.
    pub fn icon(&mut self, name: &str, size: f32, scale: f32, state: IconState) -> Arc<Picture> {
        self.get(name, size, scale, How::Icon(state))
    }

    /// A glyph in one color, `width` logical pixels wide. Its height follows from its shape.
    pub fn glyph(&mut self, name: &str, width: f32, scale: f32, color: Color) -> Arc<Picture> {
        self.get(name, width, scale, How::Glyph(color))
    }

    /// The width and height a glyph was drawn for, in logical pixels.
    pub fn glyph_size(&self, name: &str) -> Option<(f32, f32)> {
        let svg = self.place.svg(&format!("glyphs/{name}"))?;
        Drawing::read(&svg, None).ok().map(|d| d.size())
    }

    fn get(&mut self, name: &str, size: f32, scale: f32, how: How) -> Arc<Picture> {
        let key = Key {
            name: name.to_owned(),
            size: [size.to_bits(), scale.to_bits()],
            how,
        };
        if let Some(picture) = self.kept.get(&key) {
            return picture.clone();
        }
        let picture = self
            .older
            .remove(&key)
            .unwrap_or_else(|| Arc::new(self.draw(name, size, scale, how)));
        if self.pixels + picture.pixels.len() > PIXELS_KEPT {
            self.older = std::mem::take(&mut self.kept);
            self.pixels = 0;
        }
        self.pixels += picture.pixels.len();
        self.kept.insert(key, picture.clone());
        picture
    }

    fn draw(&mut self, name: &str, size: f32, scale: f32, how: How) -> Picture {
        let pixels = (size * scale).round().clamp(1.0, 4096.0) as u32;
        let drawn = match how {
            How::Icon(state) => self.draw_icon(name, size, pixels, state),
            How::Glyph(color) => self.draw_glyph(name, size * scale, color),
        };
        drawn.unwrap_or_else(|problem| {
            if self.missed.insert(name.to_owned()) {
                tracing::warn!("there is no drawing \"{name}\": {problem}");
            }
            match how {
                How::Icon(state) if name != UNKNOWN => {
                    self.draw(UNKNOWN, size, scale, How::Icon(state))
                }
                _ => Picture {
                    width: pixels,
                    height: pixels,
                    pixels: vec![[0; 4]; (pixels * pixels) as usize].into(),
                },
            }
        })
    }

    fn draw_icon(
        &self,
        name: &str,
        size: f32,
        pixels: u32,
        state: IconState,
    ) -> Result<Picture, String> {
        let other = SAME.iter().find(|(other, _)| *other == name);
        let name = other.map_or(name, |(_, name)| name);
        let mut picture = self.set_drawing(name, size, pixels)?;
        if state.light == Light::Selected {
            picture = picture.map(tinted);
        }
        if state.light == Light::OnSelection {
            picture = picture.map(without_blue);
        }
        if state.temporary {
            picture = over(picture, &self.set_drawing(BADGE, size, pixels)?);
        }
        if state.light == Light::Off {
            picture = embossed(&picture, (pixels as f32 / size).round().max(1.0) as u32);
        }
        Ok(picture)
    }

    /// The drawing that was made for this size, or else the closest one there is.
    fn set_drawing(&self, name: &str, size: f32, pixels: u32) -> Result<Picture, String> {
        let first = SETS.iter().position(|set| size >= set.from);
        let (set, svg) = first
            .into_iter()
            .chain([LARGE, SMALL])
            .find_map(|set| {
                Some((
                    set,
                    self.place.svg(&format!("{}/{name}", SETS[set].folder))?,
                ))
            })
            .ok_or("no such file")?;
        let drawing = Drawing::read(&svg, None).map_err(|e| e.to_string())?;
        let (width, _) = drawing.size();
        // A small icon is made of pixels. Drawn at another size, each of them stays an even square.
        let across = if set == SMALL { width as u32 } else { pixels };
        let scale = across as f32 / width;
        let picture = drawing
            .draw(across, across, (scale, scale), (0.0, 0.0))
            .ok_or("it has no size")?;
        Ok(if across == pixels {
            picture
        } else {
            stretched(&picture, pixels)
        })
    }

    fn draw_glyph(&self, name: &str, width: f32, color: Color) -> Result<Picture, String> {
        let svg = self
            .place
            .svg(&format!("glyphs/{name}"))
            .ok_or("no such file")?;
        let drawing = Drawing::read(&svg, None).map_err(|e| e.to_string())?;
        let (w, h) = drawing.size();
        let whole = |size: f32| size.round().clamp(1.0, 4096.0) as u32;
        let (across, down) = (whole(width), whole(width * h / w));
        let scale = (across as f32 / w, down as f32 / h);
        let picture = drawing
            .draw(across, down, scale, (0.0, 0.0))
            .ok_or("it has no size")?;
        // Only its shape counts, and the color is exactly the one asked for. Some have colors of their own.
        if !svg.contains("currentColor") {
            return Ok(picture);
        }
        Ok(picture.map(|p| {
            let a = (p[3] as u32 * color.a as u32 + 127) / 255;
            Color {
                a: a as u8,
                ..color
            }
            .premultiplied()
        }))
    }
}

/// The icon for a file nobody knows anything about.
const UNKNOWN: &str = "file";

/// The small clock on what is erased at the next restart.
const BADGE: &str = "badge-clock";

/// Dark becomes navy, light a clear blue, and a little of the own color stays.
fn tinted([r, g, b, a]: [u8; 4]) -> [u8; 4] {
    let part = |[x, y, z, more]: [f32; 4]| {
        let color = x * r as f32 + y * g as f32 + z * b as f32 + more * a as f32;
        color.round().clamp(0.0, a as f32) as u8
    };
    [
        part([0.222, 0.200, 0.039, 0.039]),
        part([0.098, 0.312, 0.037, 0.141]),
        part([0.070, 0.137, 0.147, 0.416]),
        a,
    ]
}

/// Blue becomes white, and all else stays what it is.
fn without_blue([r, g, b, a]: [u8; 4]) -> [u8; 4] {
    let is_blue = f32::from(b) > 1.25 * f32::from(r) && b > g;
    if is_blue { [a; 4] } else { [r, g, b, a] }
}

/// The dark parts in grey, with a white copy one logical pixel to the lower right.
fn embossed(picture: &Picture, by: u32) -> Picture {
    let dark = |x: u32, y: u32| {
        let [r, g, b, a] = picture.pixel(x, y).map(|part| part as f32 / 255.0);
        let whole = a.max(1.0 / 255.0);
        (2.5 - (1.1 * r + 1.6 * g + 0.5 * b) / whole).clamp(0.0, 1.0) * a
    };
    let mut pixels = Vec::with_capacity(picture.pixels.len());
    for y in 0..picture.height {
        for x in 0..picture.width {
            let light = if x >= by && y >= by {
                dark(x - by, y - by)
            } else {
                0.0
            };
            let grey = dark(x, y);
            let color = (grey * 128.0 + light * 255.0 * (1.0 - grey)).round() as u8;
            let opacity = ((grey + light * (1.0 - grey)) * 255.0).round() as u8;
            pixels.push([
                color.min(opacity),
                color.min(opacity),
                color.min(opacity),
                opacity,
            ]);
        }
    }
    Picture {
        pixels: pixels.into(),
        ..*picture
    }
}

/// One picture with another of the same size on top.
fn over(mut below: Picture, above: &Picture) -> Picture {
    for (pixel, top) in below.pixels.iter_mut().zip(above.pixels.iter()) {
        let rest = 255 - top[3] as u32;
        *pixel = std::array::from_fn(|i| top[i] + ((pixel[i] as u32 * rest + 127) / 255) as u8);
    }
    below
}

/// Every new pixel gets as much of each old one as it covers. At a whole-numbered scale that only makes them larger.
fn stretched(picture: &Picture, size: u32) -> Picture {
    let step = picture.width as f32 / size as f32;
    // Which old pixels a new one covers, and how much of itself lies on each.
    let covers = |at: u32| {
        let (from, to) = (at as f32 * step, (at + 1) as f32 * step);
        let last = (to.ceil() as u32).min(picture.width);
        (from as u32..last).filter_map(move |old| {
            let part = (to.min(old as f32 + 1.0) - from.max(old as f32)) / step;
            (part > 0.001).then_some((old, part))
        })
    };
    let mut pixels = Vec::with_capacity((size * size) as usize);
    for y in 0..size {
        for x in 0..size {
            let mut sum = [0.0; 4];
            for (row, down) in covers(y) {
                for (column, across) in covers(x) {
                    let pixel = picture.pixel(column, row);
                    (0..4).for_each(|i| sum[i] += pixel[i] as f32 * down * across);
                }
            }
            pixels.push(sum.map(|part| part.round() as u8));
        }
    }
    Picture {
        width: size,
        height: size,
        pixels: pixels.into(),
    }
}
