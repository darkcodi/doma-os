//! The letters of a PDF: each drawing is in the file once, and beside it stands what it says.
//!
//! PDF calls such fonts "Type 3". They take the outline of any font, so a page needs no font of the printer or of whoever opens
//! the file. A font has room for 255 letters, and the next ones are in another.

use crate::{Letter, Run};
use skrifa::{
    FontRef, GlyphId, MetadataProvider,
    instance::{LocationRef, Size},
    outline::{DrawSettings, OutlinePen},
};
use std::collections::HashMap;
use std::fmt::Write;
use vello_cpu::{
    Glyph, PixmapMut, RasterizerSettings, RenderContext, Resources, TargetInit, kurbo::Affine,
};

/// Letters in a font.
const MOST: usize = 255;
/// How large a letter that has colors of its own is drawn, in pixels.
const COLORED: f32 = 128.0;

/// A font of the file, with its fonts and which one of its letters.
type Drawing = (u64, u32, Vec<i16>, u32);

/// A letter in a font of the PDF.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Known {
    pub font: usize,
    pub code: u8,
    /// How far the next one is, in thousandths of its size.
    pub wide: f32,
}

/// What the file has to have for a letter.
pub(crate) enum Drawn {
    /// Commands of PDF.
    Outline { path: String, frame: [f32; 4] },
    /// Pixels, not multiplied with their opacity, and where they are: left, bottom, width and height in thousandths.
    Colors {
        side: (u32, u32),
        pixels: Vec<[u8; 4]>,
        place: [f32; 4],
    },
}

/// A letter that is new, with the number of its drawing.
pub(crate) struct Fresh {
    pub drawing: usize,
    pub drawn: Drawn,
    pub wide: f32,
}

#[derive(Default)]
pub(crate) struct Font {
    /// For each letter from 1 on: its drawing, how wide it is, and what it says.
    pub letters: Vec<(usize, f32, String)>,
}

#[derive(Default)]
pub(crate) struct Letters {
    pub fonts: Vec<Font>,
    known: HashMap<(usize, String), Known>,
    drawings: HashMap<Drawing, (usize, f32)>,
}

impl Letters {
    /// The letter in the PDF, and its drawing if the file doesn't have it yet.
    pub fn get(&mut self, run: &Run, letter: &Letter) -> (Known, Option<Fresh>) {
        let key = (
            run.font.data.id(),
            run.font.index,
            run.coords.clone(),
            letter.glyph,
        );
        let mut fresh = None;
        let (drawing, wide) = match self.drawings.get(&key) {
            Some(known) => *known,
            None => {
                let drawing = self.drawings.len();
                let (drawn, wide) = draw(run, letter.glyph);
                fresh = Some(Fresh {
                    drawing,
                    drawn,
                    wide,
                });
                self.drawings.insert(key, (drawing, wide));
                (drawing, wide)
            }
        };
        let said = run.text.get(letter.said.clone()).unwrap_or_default();
        // A tab is only air on paper.
        let said = said.replace('\t', " ");
        let known = self.known.entry((drawing, said)).or_insert_with_key(|key| {
            if self
                .fonts
                .last()
                .is_none_or(|font| font.letters.len() >= MOST)
            {
                self.fonts.push(Font::default());
            }
            let at = self.fonts.len() - 1;
            let letters = &mut self.fonts[at].letters;
            letters.push((drawing, wide, key.1.clone()));
            Known {
                font: at,
                code: letters.len() as u8,
                wide,
            }
        });
        (*known, fresh)
    }
}

/// The outline of a letter as commands, in thousandths of its size.
struct Path {
    by: f32,
    out: String,
    at: (f32, f32),
    frame: [f32; 4],
}

impl Path {
    fn point(&mut self, x: f32, y: f32) -> (f32, f32) {
        let (x, y) = (x * self.by, y * self.by);
        let [left, low, right, high] = &mut self.frame;
        (*left, *low) = (left.min(x), low.min(y));
        (*right, *high) = (right.max(x), high.max(y));
        (x, y)
    }

    fn put(&mut self, points: &[(f32, f32)], command: char) {
        for (x, y) in points {
            let _ = write!(self.out, "{} {} ", short(*x), short(*y));
        }
        self.out.push(command);
        self.out.push('\n');
    }
}

impl OutlinePen for Path {
    fn move_to(&mut self, x: f32, y: f32) {
        self.at = self.point(x, y);
        self.put(&[self.at], 'm');
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.at = self.point(x, y);
        self.put(&[self.at], 'l');
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        // PDF only has curves with two points beside them.
        let (from, by, to) = (self.at, self.point(cx, cy), self.point(x, y));
        let two = |end: (f32, f32)| {
            let part = |end: f32, by: f32| end + (by - end) * 2.0 / 3.0;
            (part(end.0, by.0), part(end.1, by.1))
        };
        self.at = to;
        self.put(&[two(from), two(to), to], 'c');
    }

    fn curve_to(&mut self, ax: f32, ay: f32, bx: f32, by: f32, x: f32, y: f32) {
        let (a, b, to) = (self.point(ax, ay), self.point(bx, by), self.point(x, y));
        self.at = to;
        self.put(&[a, b, to], 'c');
    }

    fn close(&mut self) {
        self.out.push_str("h\n");
    }
}

/// A number with no more digits than anybody sees.
pub(crate) fn short(number: f32) -> String {
    let mut text = format!("{number:.2}");
    let end = text.trim_end_matches('0').trim_end_matches('.').len();
    text.truncate(end);
    if text == "-0" { "0".into() } else { text }
}

fn draw(run: &Run, glyph: u32) -> (Drawn, f32) {
    let nothing = || Drawn::Outline {
        path: String::new(),
        frame: [0.0; 4],
    };
    let Ok(font) = FontRef::from_index(run.font.data.as_ref(), run.font.index) else {
        return (nothing(), 0.0);
    };
    let coords = LocationRef::new(bytemuck::cast_slice(&run.coords));
    let id = GlyphId::new(glyph);
    let em = f32::from(font.metrics(Size::unscaled(), coords).units_per_em.max(1));
    let by = 1000.0 / em;
    let wide = font
        .glyph_metrics(Size::unscaled(), coords)
        .advance_width(id);
    let wide = wide.unwrap_or(0.0) * by;
    if font.color_glyphs().get(id).is_none()
        && let Some(outline) = font.outline_glyphs().get(id)
    {
        let mut path = Path {
            by,
            out: String::new(),
            at: (0.0, 0.0),
            frame: [f32::MAX, f32::MAX, f32::MIN, f32::MIN],
        };
        let how = DrawSettings::unhinted(Size::unscaled(), coords);
        if outline.draw(how, &mut path).is_ok() && !path.out.is_empty() {
            let (path, frame) = (path.out, path.frame);
            return (Drawn::Outline { path, frame }, wide);
        }
    }
    (colored(run, glyph).unwrap_or_else(nothing), wide)
}

/// A picture of a letter such as an emoji. `None` if there is nothing to see, as with a space.
fn colored(run: &Run, glyph: u32) -> Option<Drawn> {
    let around = (COLORED * 0.5) as i32;
    let side = COLORED as i32 * 2;
    let mut room = vec![[0u8; 4]; (side * side) as usize];
    let mut context = RenderContext::new(side as u16, side as u16);
    let mut resources = Resources::new();
    context.set_transform(Affine::IDENTITY);
    let base = side - around;
    let one = Glyph {
        id: glyph,
        x: around as f32,
        y: base as f32,
    };
    let drawn = context
        .glyph_run(&mut resources, &run.font)
        .font_size(COLORED)
        .hint(false)
        .normalized_coords(bytemuck::cast_slice(&run.coords))
        .fill_glyphs(std::iter::once(one));
    drawn.ok()?;
    context.flush();
    let target = PixmapMut::new(side as u16, side as u16, room.as_flattened_mut())?;
    let onto = RasterizerSettings {
        target_init: TargetInit::SrcOver,
        ..RasterizerSettings::default()
    };
    context.render_with(target, &mut resources, onto);
    let seen = |x: i32, y: i32| room[(y * side + x) as usize][3] > 0;
    let top = (0..side).find(|y| (0..side).any(|x| seen(x, *y)))?;
    let bottom = (0..side).rev().find(|y| (0..side).any(|x| seen(x, *y)))? + 1;
    let left = (0..side).find(|x| (top..bottom).any(|y| seen(*x, y)))?;
    let right = (0..side)
        .rev()
        .find(|x| (top..bottom).any(|y| seen(*x, y)))?
        + 1;
    let pixels = (top..bottom).flat_map(|y| (left..right).map(move |x| (x, y)));
    let pixels = pixels.map(|(x, y)| {
        let [red, green, blue, opacity] = room[(y * side + x) as usize];
        let whole = |part: u8| (u32::from(part) * 255 / u32::from(opacity.max(1))).min(255) as u8;
        [whole(red), whole(green), whole(blue), opacity]
    });
    let thousandths = |pixels: i32| pixels as f32 * 1000.0 / COLORED;
    Some(Drawn::Colors {
        side: ((right - left) as u32, (bottom - top) as u32),
        pixels: pixels.collect(),
        place: [
            thousandths(left - around),
            thousandths(base - bottom),
            thousandths(right - left),
            thousandths(bottom - top),
        ],
    })
}
