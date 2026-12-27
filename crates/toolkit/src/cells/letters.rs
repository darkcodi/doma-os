//! The letters of cells, each drawn once, and rows put together from them.

use std::{collections::HashMap, sync::Arc};

use parley::{
    FontFamily, FontFamilyName, FontStyle, FontWeight, PositionedLayoutItem, StyleProperty,
    setting::{FontFeature, Tag},
    style::FontFeatures,
};
use vello_cpu::{Level, RenderContext, RenderSettings, Resources};

use super::{Cell, CellForm, CellRow, CellSize, boxes};
use crate::{
    fallback,
    geometry::Rect,
    glyphs::{self, Letter, Pen, Pixels},
    look::{Color, Look},
    text::TextEngine,
};

/// Beyond this many letters, begin anew. Chinese text has a few thousand.
const MOST: usize = 6000;

/// The pixels of letters, one after the other.
#[derive(Clone, Default)]
pub(crate) struct Stamps {
    list: Vec<Stamp>,
    masks: Vec<u8>,
    colors: Vec<[u8; 4]>,
}

/// One letter, with its place in its cell.
#[derive(Clone, Copy)]
pub(crate) struct Stamp {
    pub rect: Rect,
    from: usize,
    is_colored: bool,
}

pub(crate) enum StampPixels<'a> {
    Mask(&'a [u8]),
    Colors(&'a [[u8; 4]]),
}

impl Stamps {
    pub fn get(&self, at: u32) -> (Rect, StampPixels<'_>) {
        let Stamp {
            rect,
            from,
            is_colored,
        } = self.list[at as usize];
        let to = from + (rect.width * rect.height) as usize;
        let pixels = match is_colored {
            true => StampPixels::Colors(&self.colors[from..to]),
            false => StampPixels::Mask(&self.masks[from..to]),
        };
        (rect, pixels)
    }

    fn add(&mut self, letter: &Letter) -> u32 {
        let (from, is_colored) = match &letter.pixels {
            Pixels::Mask(mask) => {
                self.masks.extend_from_slice(mask);
                (self.masks.len() - mask.len(), false)
            }
            Pixels::Colors(colors) => {
                self.colors.extend_from_slice(colors);
                (self.colors.len() - colors.len(), true)
            }
        };
        self.list.push(Stamp {
            rect: Rect::new(letter.left, letter.top, letter.width, letter.height),
            from,
            is_colored,
        });
        self.list.len() as u32 - 1
    }
}

/// Where the cells of a row are, and what is around them.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Place {
    pub size: CellSize,
    /// The whole row, in pixels.
    pub width: i32,
    pub left: i32,
    pub ground: Color,
}

/// A row that is ready to be painted.
pub struct RowPicture {
    source: Arc<CellRow>,
    place: Place,
    /// From one pixel to the next, all the way from the left to the right.
    pub(crate) grounds: Vec<(i32, i32, Color)>,
    /// Where the cell of each letter begins, the letter, and its color.
    pub(crate) letters: Vec<(i32, u32, Color)>,
    pub(crate) lines: Vec<(Rect, Color)>,
    pub(crate) stamps: Arc<Stamps>,
}

impl std::fmt::Debug for RowPicture {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "RowPicture({:?})", self.source.text())
    }
}

impl PartialEq for RowPicture {
    fn eq(&self, other: &RowPicture) -> bool {
        self.is_of(&other.source, &other.place)
    }
}

impl RowPicture {
    pub fn is_of(&self, row: &Arc<CellRow>, place: &Place) -> bool {
        self.place == *place && self.source == *row
    }

    pub fn width(&self) -> i32 {
        self.place.width
    }

    pub fn height(&self) -> i32 {
        self.place.size.high
    }

    /// From where to where it looks different than another one, in pixels. Letters can reach into the cells beside theirs.
    pub fn difference(&self, other: &RowPicture) -> (i32, i32) {
        let (own, others) = (&self.source, &other.source);
        if self.place != other.place || own.cells.len() != others.cells.len() {
            return (0, self.width().max(other.width()));
        }
        let differs = |at: &usize| {
            own.cells[*at] != others.cells[*at]
                || own.cells[*at].form.has(CellForm::JOINED)
                    && own.joined(*at) != others.joined(*at)
        };
        let count = own.cells.len();
        let Some(first) = (0..count).find(differs) else {
            return (0, 0);
        };
        let last = (0..count).rev().find(differs).unwrap_or(first);
        let x = |column: usize| self.place.left + column as i32 * self.place.size.wide;
        (
            x(first) - self.place.size.wide,
            x(last + 1) + self.place.size.wide,
        )
    }
}

/// Everything that is kept for the letters of one size.
#[derive(Default)]
pub(crate) struct CellLetters {
    pen: Option<(RenderContext, Resources)>,
    room: Vec<u8>,
    /// The same on every processor.
    pub repeatable: bool,
    size: Option<CellSize>,
    stamps: Arc<Stamps>,
    /// The letters of ASCII in each face, as the number of the stamp and one more. 0 if nobody needed it yet.
    plain: Vec<[u32; 128]>,
    /// All others, by their face and how many cells they have.
    others: HashMap<(char, u8), Option<u32>>,
    joined: HashMap<(Box<str>, u8), Option<u32>>,
}

/// Stands for the line below a word that looks like a wave.
const WAVE: char = '\u{f0000}';

impl TextEngine {
    pub(crate) fn draw_row(
        &mut self,
        row: &Arc<CellRow>,
        place: &Place,
        look: &Look,
    ) -> Arc<RowPicture> {
        let mut own = std::mem::take(&mut self.cells);
        // Signs that nobody sees have no stamp, and there is no end of ways to put some together.
        let known = own
            .stamps
            .list
            .len()
            .max(own.others.len() + own.joined.len());
        if own.size != Some(place.size) || known > MOST {
            // Rows of the last picture have these letters still.
            own.stamps = Arc::default();
            own.plain = vec![[0; 128]; 4];
            own.others.clear();
            own.joined.clear();
            own.size = Some(place.size);
        }
        let picture = own.row(row, place, self, look);
        self.cells = own;
        Arc::new(picture)
    }
}

impl CellLetters {
    fn row(
        &mut self,
        row: &Arc<CellRow>,
        place: &Place,
        texts: &mut TextEngine,
        look: &Look,
    ) -> RowPicture {
        let CellSize {
            wide,
            high,
            base,
            rule,
            ..
        } = place.size;
        let mut picture = RowPicture {
            source: row.clone(),
            place: *place,
            grounds: vec![(0, place.left, place.ground)],
            letters: Vec::with_capacity(row.cells.len()),
            lines: Vec::new(),
            stamps: Arc::default(),
        };
        let mut paint = |from: i32, to: i32, color: Color| match picture.grounds.last_mut() {
            Some((_, end, own)) if *own == color => *end = to,
            _ => picture.grounds.push((from, to, color)),
        };
        for (column, cell) in row.cells.iter().enumerate() {
            let x = place.left + column as i32 * wide;
            paint(x, x + wide, cell.ground);
            let form = cell.form;
            if !form.has(CellForm::REST)
                && let Some(stamp) = self.stamp(row, column, cell, place.size, texts, look)
            {
                picture.letters.push((x, stamp, cell.ink));
            }
            if form.has(CellForm::STRIKE) {
                let y = base - (base as f32 * 0.29).round() as i32;
                picture.lines.push((Rect::new(x, y, wide, rule), cell.ink));
            }
            let mut line = |x: i32, y: i32, width: i32| {
                let y = y.min(high - rule);
                picture
                    .lines
                    .push((Rect::new(x, y, width, rule), cell.rule));
            };
            let below = base + rule.max((base as f32 * 0.09).round() as i32);
            match form.line() {
                CellForm::LINE => line(x, below, wide),
                CellForm::DOUBLE_LINE => {
                    line(x, below - rule, wide);
                    line(x, below + rule, wide);
                }
                CellForm::DOTS => {
                    // As many as fit, so that they go on evenly in the next cell.
                    let count = (wide / (2 * rule)).max(1);
                    (0..count).for_each(|at| line(x + wide * at / count, below, rule));
                }
                CellForm::DASHES => line(x + wide / 4, below, wide / 2),
                CellForm::WAVE => {
                    let kept = self.others.get(&(WAVE, 0)).copied();
                    let stamp = kept.flatten().unwrap_or_else(|| {
                        let stamp = Arc::make_mut(&mut self.stamps).add(&wave(place.size));
                        self.others.insert((WAVE, 0), Some(stamp));
                        stamp
                    });
                    picture.letters.push((x, stamp, cell.rule));
                }
                _ => {}
            }
        }
        paint(
            place.left + row.cells.len() as i32 * wide,
            place.width,
            place.ground,
        );
        picture.stamps = self.stamps.clone();
        picture
    }

    fn stamp(
        &mut self,
        row: &CellRow,
        column: usize,
        cell: &Cell,
        size: CellSize,
        texts: &mut TextEngine,
        look: &Look,
    ) -> Option<u32> {
        let face = cell.form.face();
        let key = face as u8 | u8::from(cell.form.has(CellForm::WIDE)) << 2;
        if cell.form.has(CellForm::JOINED)
            && let Some(text) = row.joined(column)
        {
            if let Some(known) = self.joined.get(&(text.into(), key)) {
                return *known;
            }
            let stamp = self.draw(text, cell.form, size, texts, look);
            self.joined.insert((text.into(), key), stamp);
            return stamp;
        }
        let sign = cell.sign;
        if sign <= ' ' {
            return None;
        }
        if let Some(known) = self.plain[face]
            .get(sign as usize)
            .filter(|known| **known > 0)
        {
            return Some(known - 1);
        }
        if let Some(known) = self.others.get(&(sign, key)) {
            return *known;
        }
        let stamp = match boxes::draw(sign, size.wide, size.high, size.rule) {
            Some(mask) => Some(self.add(&Letter {
                left: 0,
                top: 0,
                width: size.wide,
                height: size.high,
                pixels: Pixels::Mask(mask),
            })),
            None => self.draw(sign.encode_utf8(&mut [0; 4]), cell.form, size, texts, look),
        };
        match (self.plain[face].get_mut(sign as usize), stamp) {
            (Some(known), Some(stamp)) => *known = stamp + 1,
            _ => _ = self.others.insert((sign, key), stamp),
        }
        stamp
    }

    fn add(&mut self, letter: &Letter) -> u32 {
        Arc::make_mut(&mut self.stamps).add(letter)
    }

    /// Lays out one letter with all that belongs to it, and draws it into its cell or its two cells.
    fn draw(
        &mut self,
        text: &str,
        form: CellForm,
        size: CellSize,
        texts: &mut TextEngine,
        look: &Look,
    ) -> Option<u32> {
        let room = (size.wide * if form.has(CellForm::WIDE) { 2 } else { 1 }) as f32;
        let mut layout = lay_out(text, form, size.letter, texts, look);
        // Letters of other fonts can be wider than their place.
        if layout.full_width() > room * 1.05 {
            let fitting = size.letter * room / layout.full_width();
            layout = lay_out(text, form, fitting, texts, look);
        }
        let own = layout.full_width();
        let beside = if (own - room).abs() < 1.0 {
            0.0
        } else {
            ((room - own) / 2.0).max(0.0)
        };
        let repeatable = self.repeatable;
        let (context, resources) = self.pen.get_or_insert_with(|| {
            let level = if repeatable {
                Level::baseline()
            } else {
                RenderSettings::default().level
            };
            let settings = RenderSettings {
                level,
                num_threads: 0,
            };
            (RenderContext::new_with(1, 1, settings), Resources::new())
        });
        let mut parts = Vec::new();
        for line in layout.lines() {
            for item in line.items() {
                let PositionedLayoutItem::GlyphRun(glyphs) = item else {
                    continue;
                };
                let run = glyphs.run();
                for glyph in glyphs.positioned_glyphs() {
                    let x = beside + glyph.x;
                    let letter = glyphs::draw_one(
                        run.font(),
                        (glyph.id, run.font_size()),
                        x - x.floor(),
                        bytemuck::cast_slice(run.normalized_coords()),
                        &mut self.room,
                        &mut Pen { context, resources },
                    );
                    parts.extend(letter.map(|mut letter| {
                        letter.left += x.floor() as i32;
                        letter.top +=
                            size.base + (glyph.y - line.metrics().baseline).round() as i32;
                        letter
                    }));
                }
            }
        }
        let whole = together(parts)?;
        Some(self.add(&whole))
    }
}

fn lay_out(
    text: &str,
    form: CellForm,
    size: f32,
    texts: &mut TextEngine,
    look: &Look,
) -> parley::Layout<crate::Ink> {
    let language = texts.fonts_for(text, look);
    let (fonts, layouts) = texts.parley();
    let mut builder = layouts.ranged_builder(fonts, text, 1.0, false);
    let names = [Some(look.font.mono.as_str()), fallback::for_the_rest(look)];
    let families = names
        .into_iter()
        .flatten()
        .map(|name| FontFamilyName::Named(name.to_string().into()));
    builder.push_default(StyleProperty::FontFamily(FontFamily::List(
        families.collect::<Vec<_>>().into(),
    )));
    builder.push_default(StyleProperty::FontSize(size));
    let weight = if form.has(CellForm::BOLD) {
        600.0
    } else {
        400.0
    };
    builder.push_default(StyleProperty::FontWeight(FontWeight::new(weight)));
    if form.has(CellForm::ITALIC) {
        builder.push_default(StyleProperty::FontStyle(FontStyle::Italic));
    }
    builder.push_default(StyleProperty::Locale(language));
    let none = [b"liga", b"calt"].map(|tag| FontFeature::new(Tag::new(tag), 0));
    builder.push_default(StyleProperty::FontFeatures(FontFeatures::List(
        none.to_vec().into(),
    )));
    let mut layout = builder.build(text);
    layout.break_all_lines(None);
    layout
}

/// Puts a letter and its accents into one picture.
fn together(mut parts: Vec<Letter>) -> Option<Letter> {
    if parts.len() < 2 {
        return parts.pop();
    }
    let rect = |part: &Letter| Rect::new(part.left, part.top, part.width, part.height);
    let all = parts
        .iter()
        .fold(Rect::EMPTY, |all, part| all.union(rect(part)));
    let count = (all.width * all.height) as usize;
    let is_colored = parts
        .iter()
        .any(|part| matches!(part.pixels, Pixels::Colors(_)));
    let mut pixels = match is_colored {
        true => Pixels::Colors(vec![[0; 4]; count]),
        false => Pixels::Mask(vec![0; count]),
    };
    for part in &parts {
        let place = |at: usize| {
            let (x, y) = (at as i32 % part.width, at as i32 / part.width);
            ((part.top + y - all.y) * all.width + part.left + x - all.x) as usize
        };
        match (&mut pixels, &part.pixels) {
            (Pixels::Mask(whole), Pixels::Mask(mask)) => {
                for (at, covered) in mask.iter().enumerate() {
                    let pixel = &mut whole[place(at)];
                    *pixel = (*pixel).max(*covered);
                }
            }
            (Pixels::Colors(whole), Pixels::Colors(colors)) => {
                for (at, color) in colors.iter().enumerate().filter(|(_, color)| color[3] > 0) {
                    whole[place(at)] = *color;
                }
            }
            _ => {}
        }
    }
    Some(Letter {
        left: all.x,
        top: all.y,
        width: all.width,
        height: all.height,
        pixels,
    })
}

/// A line that goes up and down once in each cell.
fn wave(size: CellSize) -> Letter {
    let CellSize {
        wide,
        high,
        base,
        rule,
        ..
    } = size;
    let deep = (high - base).max(rule + 2).min(wide.max(4));
    let swing = (deep - rule) as f32 / 2.0;
    let turn = std::f32::consts::TAU / wide as f32;
    let mut mask = Vec::with_capacity((wide * deep) as usize);
    for y in 0..deep {
        for x in 0..wide {
            let at = (x as f32 + 0.5) * turn;
            let middle = deep as f32 / 2.0 - at.sin() * (swing - 0.5).max(0.5);
            // How far it is from the line, and not from the point of it above or below.
            let steep = (1.0 + (at.cos() * swing * turn).powi(2)).sqrt();
            let off = (y as f32 + 0.5 - middle).abs() / steep;
            let covered = (rule as f32 / 2.0 + 0.5 - off).clamp(0.0, 1.0);
            mask.push((covered * 255.0).round() as u8);
        }
    }
    Letter {
        left: 0,
        top: high - deep,
        width: wide,
        height: deep,
        pixels: Pixels::Mask(mask),
    }
}
