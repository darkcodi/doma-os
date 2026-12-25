use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::sync::Arc;

use crate::draw::Drawing;
use crate::{Color, IconRules, Look, LookPlace, Pale, Picture};

/// Draws icons and glyphs, and keeps them for as long as they are in use.
#[derive(Debug)]
pub struct Icons {
    place: LookPlace,
    rules: IconRules,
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
    /// Won't last: it is pale and has a dashed outline.
    pub temporary: bool,
    pub light: Light,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Light {
    #[default]
    Normal,
    /// Selected in a folder. In rows of text, the row shows the selection and the icon stays as it is.
    Selected,
    SelectedOnDesk,
}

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
    pub fn new(look: &Look, place: &LookPlace) -> Icons {
        Icons {
            place: place.clone(),
            rules: look.icon.clone(),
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
        let name = self.rules.same.get(name).map_or(name, String::as_str);
        // Folders and files have a version drawn pixel by pixel. It is only sharp at exactly that size.
        if pixels == 16 {
            let pale = if state.temporary { "-temporary" } else { "" };
            if let Some(svg) = self.place.svg(&format!("icons/16/{name}{pale}")) {
                return self.finish(&svg, None, pixels, state, &self.rules.temporary);
            }
        }
        let special = state
            .temporary
            .then(|| self.place.svg(&format!("icons/{name}-temporary")))
            .flatten();
        let svg = special
            .or_else(|| self.place.svg(&format!("icons/{name}")))
            .ok_or("no such file")?;
        let widths = &self.rules.outline;
        let width = widths
            .iter()
            .find(|w| size <= w.0)
            .or(widths.last())
            .map_or(2.0, |w| w.1);
        let mut style = format!(".outline{{stroke-width:{width}");
        let Pale {
            outline,
            dash: [on, off],
            ..
        } = &self.rules.temporary;
        if state.temporary {
            let _ = write!(style, ";stroke:{outline};stroke-dasharray:{on} {off}");
        }
        style.push('}');
        if state.temporary || size < self.rules.shadow_from {
            style.push_str(".shadow{display:none}");
        }
        if size < self.rules.shadow_from {
            style.push_str(".large{display:none}.small{display:inline}");
        }
        self.finish(&svg, Some(style), pixels, state, &self.rules.temporary)
    }

    fn finish(
        &self,
        svg: &str,
        style: Option<String>,
        pixels: u32,
        state: IconState,
        pale: &Pale,
    ) -> Result<Picture, String> {
        let drawing = Drawing::read(svg, style).map_err(|e| e.to_string())?;
        let scale = pixels as f32 / drawing.size().0;
        let mut picture = drawing
            .draw(pixels, pixels, (scale, scale), (0.0, 0.0))
            .ok_or("it has no size")?;
        if state.temporary {
            picture = picture.map(|p| lit(washed(p, pale.saturation), pale.brightness));
        }
        let light = match state.light {
            Light::Normal => return Ok(picture),
            Light::Selected => self.rules.selected,
            Light::SelectedOnDesk => self.rules.selected_on_desk,
        };
        Ok(picture.map(|p| lit(p, light)))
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
        // Only its shape counts, and the color is exactly the one asked for. The grip has colors of its own.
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

/// Closer to grey, the way CSS defines `saturate()`.
fn washed([r, g, b, a]: [u8; 4], s: f32) -> [u8; 4] {
    let (x, y, z) = (r as f32, g as f32, b as f32);
    let grey = 0.213 * x + 0.715 * y + 0.072 * z;
    let part = |c: f32| (grey + (c - grey) * s).round().clamp(0.0, a as f32) as u8;
    [part(x), part(y), part(z), a]
}

/// Brighter or darker.
fn lit([r, g, b, a]: [u8; 4], by: f32) -> [u8; 4] {
    let part = |c: u8| (c as f32 * by).round().clamp(0.0, a as f32) as u8;
    [part(r), part(g), part(b), a]
}
