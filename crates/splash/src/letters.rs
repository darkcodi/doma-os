//! The letters of the font: pixel by pixel in the sizes that it has them for, and as outlines in every other size.

use std::fmt::Write;

use harfrust::font::glyph::bitmap::Pixels;
use harfrust::font::glyph::outline::{DrawMemory, DrawOptions, PathSink};
use harfrust::{Buffer, Font, GlyphId, ShapeOptions, ShaperFont};

/// A font file.
pub struct Letters(Font);

/// A letter in pixels.
pub struct Letter {
    /// How far it is to the next one.
    pub advance: i32,
    pub runs: Vec<Run>,
}

/// Dark pixels in a row. `x` and `y` are from the point on the line that the letter stands on.
pub struct Run {
    pub x: i32,
    pub y: i32,
    pub length: i32,
}

impl Letters {
    pub fn new(file: Vec<u8>) -> Option<Letters> {
        Font::new(file, 0).map(Letters)
    }

    /// Whether the font has pixels for this size.
    pub fn has(&self, size: u32) -> bool {
        self.0
            .bitmap_strikes()
            .iter()
            .any(|strike| u32::from(strike.ppem()) == size)
    }

    pub fn letter(&self, character: char, size: u32) -> Letter {
        let glyph = self
            .0
            .charmap()
            .map_unicode(character)
            .unwrap_or(GlyphId::NOTDEF);
        let strikes = self.0.bitmap_strikes();
        let strike = strikes
            .iter()
            .find(|strike| u32::from(strike.ppem()) == size);
        let found = strike.expect("a size with pixels").get(glyph);
        let Some(found) = found else {
            // Not every character is there in pixels, and the space is one of them.
            if !character.is_whitespace() {
                return self.letter('?', size);
            }
            let units = f32::from(self.0.units_per_em());
            let advance = self.0.glyph_metrics().h_advance(glyph) * size as f32 / units;
            return Letter {
                advance: (advance + 0.5) as i32,
                runs: Vec::new(),
            };
        };
        let Pixels::Mask(mask) = found.pixels() else {
            panic!("{character} has colors");
        };
        let mut runs: Vec<Run> = Vec::new();
        for (y, row) in mask.rows().enumerate() {
            let y = y as i32 - found.inner_y_bearing();
            let mut dark = false;
            for (x, covered) in row.pixels().enumerate() {
                let before = dark;
                dark = covered > 0;
                match runs.last_mut() {
                    Some(run) if before && dark => run.length += 1,
                    _ if dark => runs.push(Run {
                        x: found.inner_x_bearing() + x as i32,
                        y,
                        length: 1,
                    }),
                    _ => {}
                }
            }
        }
        Letter {
            advance: found.h_advance().unwrap_or(0) as i32,
            runs,
        }
    }

    /// How long a text is in pixels.
    pub fn wide(&self, text: &str, size: u32) -> i32 {
        text.chars()
            .map(|character| self.letter(character, size).advance)
            .sum()
    }

    /// A text as one path of an SVG, with its first letter at this point.
    pub fn outline(&self, text: &str, size: f32, (left, line): (i32, i32)) -> String {
        let mut buffer = Buffer::new();
        buffer.push_str(text);
        buffer.guess_segment_properties();
        harfrust::shape(&ShaperFont::new(&self.0), &mut buffer, ShapeOptions::new())
            .expect("a text that can be set");
        let outlines = self.0.outline_glyphs();
        let scale = size / f32::from(self.0.units_per_em());
        let mut outline = Outline {
            path: String::new(),
            scale,
            x: 0.0,
            y: 0.0,
        };
        let mut x = 0.0;
        for (glyph, place) in buffer.glyph_infos().iter().zip(buffer.glyph_positions()) {
            outline.x = left as f32 + x + place.x_offset as f32 * scale;
            outline.y = line as f32 - place.y_offset as f32 * scale;
            if let Some(glyph) = outlines.get(GlyphId::new(glyph.glyph_id)) {
                glyph
                    .draw(&DrawOptions::default(), DrawMemory::Scratch, &mut outline)
                    .expect("a letter that can be drawn");
            }
            x += place.x_advance as f32 * scale;
        }
        outline.path
    }

    /// The letters of Europe as a font of pixels only, `zoom` times as large, in the format BDF.
    pub fn as_bdf(&self, name: &str, size: u32, zoom: i32) -> String {
        let characters = ('\u{20}'..'\u{180}').chain('\u{2010}'..'\u{2030}');
        let there: Vec<char> = characters
            .filter(|character| self.0.charmap().map_unicode(*character).is_some())
            .collect();
        let (large, up, down) = (size as i32 * zoom, 10 * zoom, 3 * zoom);
        let mut bdf = format!(
            "STARTFONT 2.1\n\
             FONT -doma-{name}-medium-r-normal--{large}-{}-72-72-p-0-iso10646-1\n\
             SIZE {large} 72 72\n\
             FONTBOUNDINGBOX {} {} 0 {}\n\
             STARTPROPERTIES 5\n\
             PIXEL_SIZE {large}\n\
             FONT_ASCENT {up}\n\
             FONT_DESCENT {down}\n\
             CHARSET_REGISTRY \"ISO10646\"\n\
             CHARSET_ENCODING \"1\"\n\
             ENDPROPERTIES\n\
             CHARS {}\n",
            large * 10,
            large * 2,
            up + down,
            -down,
            there.len(),
        );
        for character in there {
            self.add_to_bdf(&mut bdf, character, size, zoom)
                .expect("a string takes everything");
        }
        bdf + "ENDFONT\n"
    }

    fn add_to_bdf(
        &self,
        bdf: &mut String,
        character: char,
        size: u32,
        zoom: i32,
    ) -> std::fmt::Result {
        let Letter { advance, runs } = self.letter(character, size);
        let left = runs.iter().map(|run| run.x).min().unwrap_or(0);
        let right = runs.iter().map(|run| run.x + run.length).max().unwrap_or(1);
        let top = runs.iter().map(|run| run.y).min().unwrap_or(0);
        let bottom = runs.iter().map(|run| run.y + 1).max().unwrap_or(1);
        let wide = (right - left) * zoom;
        let mut rows = vec![0_u64; (bottom - top) as usize];
        for Run { x, y, length } in runs {
            let dark = (1 << (length * zoom)) - 1;
            rows[(y - top) as usize] |= dark << (wide - (x - left + length) * zoom);
        }
        let code = u32::from(character);
        writeln!(bdf, "STARTCHAR U{code:04X}\nENCODING {code}")?;
        writeln!(bdf, "SWIDTH {} 0", advance * 1000 / size as i32)?;
        writeln!(bdf, "DWIDTH {} 0", advance * zoom)?;
        let high = (bottom - top) * zoom;
        writeln!(
            bdf,
            "BBX {wide} {high} {} {}\nBITMAP",
            left * zoom,
            -bottom * zoom
        )?;
        // Whole bytes, with the letter at the left.
        let digits = (wide + 7) / 8 * 2;
        for row in rows {
            for _ in 0..zoom {
                writeln!(
                    bdf,
                    "{:0width$X}",
                    row << (digits * 4 - wide),
                    width = digits as usize
                )?;
            }
        }
        writeln!(bdf, "ENDCHAR")
    }
}

/// Writes down the outlines of letters, which are upside down in a font.
struct Outline {
    path: String,
    scale: f32,
    x: f32,
    y: f32,
}

impl Outline {
    fn add(&mut self, letter: char, points: &[(f32, f32)]) {
        self.path.push(letter);
        for (x, y) in points {
            let (x, y) = (x * self.scale + self.x, y * -self.scale + self.y);
            write!(self.path, "{x} {y} ").expect("a string takes everything");
        }
    }
}

impl PathSink for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.add('M', &[(x, y)]);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.add('L', &[(x, y)]);
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.add('Q', &[(cx, cy), (x, y)]);
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        self.add('C', &[(cx0, cy0), (cx1, cy1), (x, y)]);
    }

    fn close(&mut self) {
        self.path.push('z');
    }
}
