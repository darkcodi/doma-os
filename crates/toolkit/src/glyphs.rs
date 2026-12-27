//! Letters that were drawn once and are copied from then on. A window full of text has thousands of letters and only
//! a few dozen different ones.

use std::collections::HashMap;

use parley::{GlyphRun, PositionedLayoutItem};
use skrifa::FontRef;
use vello_cpu::{
    Glyph, PixmapMut, RasterizerSettings, RenderContext, ResetOptions, Resources, TargetInit,
    color::{AlphaColor, Srgb},
    kurbo::Affine,
    peniko::FontData,
};

use crate::{
    geometry::{Point, Rect},
    look::{Color, Paint},
    paint::{Band, for_rows, over},
    strikes,
    text::{Ink, TextLayout},
};

/// Where letters don't stand on whole pixels, one is drawn for each quarter.
const PARTS: f32 = 4.0;
/// Enough for several sizes and writings. More than that starts anew.
const MOST: usize = 8192;
/// Without smoothing, a pixel is set if more than this is covered, of 255.
const MOSTLY: u8 = 115;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Key {
    font: (u64, u32),
    size: u32,
    glyph: u32,
    part: u8,
    /// How many pixels a pixel of a pixel letter is wide. 0 for smooth letters.
    times: u8,
}

/// One letter, with its place from where it stands on the line.
pub(crate) struct Letter {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
    pub pixels: Pixels,
}

pub(crate) enum Pixels {
    /// How much of each pixel is covered.
    Mask(Vec<u8>),
    /// A letter with colors of its own, such as an emoji.
    Colors(Vec<[u8; 4]>),
}

#[derive(Default)]
pub(crate) struct Letters {
    known: HashMap<Key, Option<Letter>>,
    room: Vec<u8>,
}

/// Vello, for letters that nobody has drawn yet.
pub(crate) struct Pen<'a> {
    pub context: &'a mut RenderContext,
    pub resources: &'a mut Resources,
}

impl Letters {
    /// How many letters are kept.
    pub fn kept(&self) -> usize {
        self.known.len()
    }

    /// Calls this for every letter of a line that has a drawing, with the place of its pixels.
    fn each(
        &mut self,
        glyphs: &GlyphRun<'_, Ink>,
        text: &TextLayout,
        at: Point,
        pen: &mut Pen,
        mut work: impl FnMut(&Letter, Rect),
    ) {
        let run = glyphs.run();
        let font = run.font();
        let coords: &[i16] = bytemuck::cast_slice(run.normalized_coords());
        for glyph in glyphs.positioned_glyphs() {
            let x = if text.snaps() {
                glyph.x.round()
            } else {
                (glyph.x * PARTS).round() / PARTS
            };
            let whole = x.floor();
            let key = Key {
                font: (font.data.id(), font.index),
                size: run.font_size().to_bits(),
                glyph: glyph.id,
                part: ((x - whole) * PARTS) as u8,
                times: text.times(),
            };
            let letter = self
                .known
                .entry(key)
                .or_insert_with(|| draw_letter(font, &key, coords, &mut self.room, pen));
            if let Some(letter) = letter {
                let place = Rect::new(
                    at.x + whole as i32 + letter.left,
                    // Halves would go up in one picture and down in the next.
                    at.y + glyph.y.round() as i32 + letter.top,
                    letter.width,
                    letter.height,
                );
                work(letter, place);
            }
        }
    }

    /// The pixels that the letters of each line touch, counted from the top left corner of the text. A line without any
    /// letter is empty.
    pub fn touched(&mut self, text: &TextLayout, pen: &mut Pen) -> Vec<Rect> {
        let at = Point::new(0, text.lower());
        let mut lines = Vec::new();
        for line in text.parley().lines() {
            let mut all = Rect::EMPTY;
            for item in line.items() {
                if let PositionedLayoutItem::GlyphRun(glyphs) = item {
                    self.each(&glyphs, text, at, pen, |_, place| all = all.union(place));
                }
            }
            lines.push(all);
        }
        lines
    }

    pub fn draw(
        &mut self,
        text: &TextLayout,
        at: Point,
        (ink, tones): (Color, &[(Paint, Color)]),
        clip: Rect,
        canvas: &mut Band,
        pen: &mut Pen,
    ) {
        if self.known.len() > MOST {
            self.known.clear();
        }
        let at = at.offset(0, text.lower());
        for line in text.parley().lines() {
            for item in line.items() {
                let PositionedLayoutItem::GlyphRun(glyphs) = item else {
                    continue;
                };
                let color = glyphs
                    .style()
                    .brush
                    .and_then(|own| tones.iter().find(|(paint, _)| *paint == own))
                    .map_or(ink, |(_, color)| *color);
                self.each(&glyphs, text, at, pen, |letter, place| {
                    letter.copy(place, color, clip, canvas);
                });
                if glyphs.style().underline.is_some() {
                    let metrics = glyphs.run().font_metrics();
                    // As many whole pixels of its letters below them and thick as at a scale of 100%.
                    let times = i32::from(text.times().max(1));
                    let whole = |length: f32| (length / times as f32).round() as i32;
                    let y = at.y + glyphs.baseline().round() as i32
                        - whole(metrics.underline_offset) * times;
                    let line = Rect::from_edges(
                        at.x + glyphs.offset().round() as i32,
                        y,
                        at.x + (glyphs.offset() + glyphs.advance()).round() as i32,
                        y + whole(metrics.underline_size).max(1) * times,
                    );
                    let color = color.premultiplied();
                    for_rows(canvas, line.intersect(clip), |_, row| {
                        for pixel in row.as_chunks_mut::<4>().0 {
                            over(pixel, color);
                        }
                    });
                }
            }
        }
    }
}

impl Letter {
    /// Each pixel becomes this many in both directions.
    fn larger(self, times: i32) -> Letter {
        let Pixels::Mask(mask) = &self.pixels else {
            return self;
        };
        if times == 1 {
            return self;
        }
        let (rows, each) = (mask.chunks(self.width as usize), times as usize);
        let mask = rows
            .flat_map(|row| std::iter::repeat_n(row, each))
            .flatten()
            .flat_map(|covered| std::iter::repeat_n(*covered, each))
            .collect();
        Letter {
            left: self.left * times,
            top: self.top * times,
            width: self.width * times,
            height: self.height * times,
            pixels: Pixels::Mask(mask),
        }
    }

    fn copy(&self, place: Rect, color: Color, clip: Rect, canvas: &mut Band) {
        let part = place.intersect(clip);
        if part.is_empty() {
            return;
        }
        let from = |y: i32| ((y - place.y) * place.width + part.x - place.x) as usize;
        let count = part.width as usize;
        match &self.pixels {
            Pixels::Mask(mask) => {
                let full = color.premultiplied();
                for_rows(canvas, part, |y, row| {
                    let covered = &mask[from(y)..from(y) + count];
                    for (pixel, covered) in row.as_chunks_mut::<4>().0.iter_mut().zip(covered) {
                        match covered {
                            0 => {}
                            255 => over(pixel, full),
                            covered => over(pixel, full.map(|part| scale(part, *covered))),
                        }
                    }
                });
            }
            Pixels::Colors(colors) => for_rows(canvas, part, |y, row| {
                let line = &colors[from(y)..from(y) + count];
                for (pixel, color) in row.as_chunks_mut::<4>().0.iter_mut().zip(line) {
                    over(pixel, *color);
                }
            }),
        }
    }
}

fn scale(part: u8, by: u8) -> u8 {
    let product = u32::from(part) * u32::from(by) + 128;
    ((product + (product >> 8)) >> 8) as u8
}

/// `None` for letters without a drawing, such as the space.
fn draw_letter(
    font: &FontData,
    key: &Key,
    coords: &[i16],
    room: &mut Vec<u8>,
    pen: &mut Pen,
) -> Option<Letter> {
    let size = f32::from_bits(key.size);
    let times = i32::from(key.times.max(1));
    let small = size / times as f32;
    let file = FontRef::from_index(font.data.as_ref(), font.index).ok()?;
    let strike = (key.times > 0)
        .then(|| strikes::find(&file, small))
        .flatten();
    let Some(strike) = strike else {
        return smooth_letter(font, key, size, coords, room, pen);
    };
    let letter = match strikes::letter(&strike, key.glyph) {
        Some(drawn) => drawn?,
        // Nobody has drawn it in pixels, such as those with an accent of Czech. A smooth one would look gray in a word.
        None => {
            let mut letter = smooth_letter(font, key, small, coords, room, pen)?;
            if let Pixels::Mask(mask) = &mut letter.pixels {
                for covered in mask {
                    *covered = if *covered > MOSTLY { 255 } else { 0 };
                }
            }
            letter
        }
    };
    Some(letter.larger(times))
}

/// One smooth letter for a cell, `beside` parts of a pixel to the right of where it stands.
pub(crate) fn draw_one(
    font: &FontData,
    (glyph, size): (u32, f32),
    beside: f32,
    coords: &[i16],
    room: &mut Vec<u8>,
    pen: &mut Pen,
) -> Option<Letter> {
    let key = Key {
        font: (font.data.id(), font.index),
        size: size.to_bits(),
        glyph,
        part: (beside * PARTS).round().min(PARTS - 1.0) as u8,
        times: 0,
    };
    smooth_letter(font, &key, size, coords, room, pen)
}

fn smooth_letter(
    font: &FontData,
    key: &Key,
    size: f32,
    coords: &[i16],
    room: &mut Vec<u8>,
    pen: &mut Pen,
) -> Option<Letter> {
    // No letter of any writing is larger than this around the place where it begins.
    let around = (size * 2.0).ceil() as i32 + 2;
    let (width, height) = (around * 3, around * 2 + around / 2);
    let origin = Point::new(around, around + around / 2);
    room.clear();
    room.resize((width * height * 4) as usize, 0);
    let Pen { context, resources } = pen;
    context.reset_with(ResetOptions {
        size: Some((width as u16, height as u16)),
        shrink: false,
    });
    context.set_transform(Affine::IDENTITY);
    context.set_paint(AlphaColor::<Srgb>::WHITE);
    let glyph = Glyph {
        id: key.glyph,
        x: origin.x as f32 + f32::from(key.part) / PARTS,
        y: origin.y as f32,
    };
    let drawn = context
        .glyph_run(resources, font)
        .font_size(size)
        .hint(true)
        .normalized_coords(bytemuck::cast_slice(coords))
        .fill_glyphs(std::iter::once(glyph));
    if let Err(error) = drawn {
        tracing::debug!("a letter can't be drawn: {error}");
        return None;
    }
    context.flush();
    let target = PixmapMut::new(width as u16, height as u16, room)?;
    context.render_with(
        target,
        resources,
        RasterizerSettings {
            target_init: TargetInit::SrcOver,
            ..RasterizerSettings::default()
        },
    );
    let pixels = room.as_chunks::<4>().0;
    let line = |y: i32| &pixels[(y * width) as usize..((y + 1) * width) as usize];
    let touched = |y: &i32| line(*y).iter().any(|pixel| pixel[3] > 0);
    let top = (0..height).find(touched)?;
    let bottom = (0..height).rev().find(touched)? + 1;
    let column = |x: &i32| (top..bottom).any(|y| line(y)[*x as usize][3] > 0);
    let left = (0..width).find(column)?;
    let right = (0..width).rev().find(column)? + 1;
    let own = || (top..bottom).flat_map(|y| &line(y)[left as usize..right as usize]);
    // White paint leaves as much of each color as it covers. A letter with colors of its own doesn't.
    let plain = own().all(|pixel| pixel.iter().all(|part| part.abs_diff(pixel[3]) <= 1));
    Some(Letter {
        left: left - origin.x,
        top: top - origin.y,
        width: right - left,
        height: bottom - top,
        pixels: if plain {
            Pixels::Mask(own().map(|pixel| pixel[3]).collect())
        } else {
            Pixels::Colors(own().copied().collect())
        },
    })
}
