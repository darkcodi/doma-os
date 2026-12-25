//! Puts the list of things to draw into pixels: premultiplied red, green, blue and alpha, a byte each.
//!
//! Text and shapes are drawn by Vello. Boxes, patterns and pictures begin and end on whole pixels, so they are simply
//! copied, which is many times faster.

use std::{collections::HashMap, sync::Arc};

use doma_look::{Fill, Pattern};
use parley::PositionedLayoutItem;
use vello_cpu::{
    Glyph, Level, PixmapMut, RasterizerSettings, RenderContext, RenderSettings, ResetOptions,
    Resources, TargetInit,
    color::{AlphaColor, Srgb},
    kurbo::{Affine, BezPath, Rect as Area, RoundedRect, Shape, Stroke},
    peniko,
};

use crate::{
    draw::{Drawn, Op},
    geometry::{Point, Rect, Region, Size},
    look::{Color, Picture},
};

/// Draws, and keeps what it needs for that from one picture to the next.
pub struct Painter {
    context: RenderContext,
    resources: Resources,
    tiles: HashMap<([u32; 4], u32), Option<Arc<Picture>>>,
}

impl Default for Painter {
    fn default() -> Painter {
        Painter::new()
    }
}

/// The picture of a window in memory.
pub struct Canvas<'a> {
    /// `width × height × 4` bytes.
    pub pixels: &'a mut [u8],
    pub size: Size,
}

impl Painter {
    pub fn new() -> Painter {
        Painter::at_level(RenderSettings::default().level)
    }

    /// Draws the same way on every processor, a little slower. For tests that compare pictures.
    pub fn repeatable() -> Painter {
        Painter::at_level(Level::baseline())
    }

    fn at_level(level: Level) -> Painter {
        Painter {
            context: RenderContext::new_with(
                1,
                1,
                RenderSettings {
                    level,
                    num_threads: 0,
                },
            ),
            resources: Resources::new(),
            tiles: HashMap::new(),
        }
    }

    /// Draws everything in `list` that touches `region`, and no pixel outside of it. With `clear`, the region is
    /// emptied first. Otherwise something in the list has to cover all of it.
    pub fn paint(&mut self, list: &[Drawn], region: &Region, canvas: &mut Canvas, clear: bool) {
        let whole = Rect::from_size(canvas.size);
        let expected = whole.area() * 4;
        if whole.is_empty() || canvas.pixels.len() as i64 != expected {
            debug_assert!(whole.is_empty(), "the canvas has another size than it says");
            return;
        }
        for part in region.rects() {
            let part = part.intersect(whole);
            if part.is_empty() {
                continue;
            }
            if clear {
                for_rows(canvas, part, |_, row| row.fill(0));
            }
            // Vello's part of the picture is collected for as long as nothing has to be copied on top of it.
            let mut waiting: Vec<(&Op, Rect)> = Vec::new();
            for drawn in list {
                let clip = drawn.clip.intersect(part);
                if clip.is_empty() {
                    continue;
                }
                for op in &drawn.ops {
                    let bounds = op.bounds().intersect(clip);
                    if bounds.is_empty() {
                        continue;
                    }
                    if matches!(
                        op,
                        Op::Text { .. } | Op::Outline { .. } | Op::Path { .. } | Op::Shadow { .. }
                    ) {
                        waiting.push((op, bounds));
                    } else {
                        if waiting.iter().any(|(_, other)| other.intersects(bounds)) {
                            self.shapes(&mut waiting, canvas);
                        }
                        self.copy(op, bounds, canvas);
                    }
                }
            }
            self.shapes(&mut waiting, canvas);
        }
    }

    /// Everything on whole pixels.
    fn copy(&mut self, op: &Op, bounds: Rect, canvas: &mut Canvas) {
        match op {
            Op::Fill { color, .. } => {
                let color = color.premultiplied();
                for_rows(canvas, bounds, |_, row| fill(row, color));
            }
            Op::Shade { rect, fill: shade } => match shade {
                Fill::Down(_) => for_rows(canvas, bounds, |y, row| {
                    fill(
                        row,
                        shade.at(middle(y - rect.y, rect.height)).premultiplied(),
                    );
                }),
                Fill::Right(_) => {
                    let line: Vec<[u8; 4]> = (bounds.x..bounds.right())
                        .map(|x| shade.at(middle(x - rect.x, rect.width)).premultiplied())
                        .collect();
                    for_rows(canvas, bounds, |_, row| blend(row, &line));
                }
                _ => {
                    // To the corner, or one color.
                    let mut line = Vec::new();
                    for_rows(canvas, bounds, |y, row| {
                        line.clear();
                        line.extend((bounds.x..bounds.right()).map(|x| {
                            let across = middle(x - rect.x, rect.width);
                            let down = middle(y - rect.y, rect.height);
                            shade.at((across + down) / 2.0).premultiplied()
                        }));
                        blend(row, &line);
                    });
                }
            },
            Op::Tile {
                origin,
                pattern,
                scale,
                ..
            } => {
                let Some(tile) = self.tile(pattern, *scale) else {
                    return;
                };
                let (width, height) = (tile.width as i32, tile.height as i32);
                let mut line = Vec::new();
                for_rows(canvas, bounds, |y, row| {
                    let from = ((y - origin.y).rem_euclid(height) * width) as usize;
                    let source = &tile.pixels[from..from + width as usize];
                    line.clear();
                    line.extend(
                        (bounds.x..bounds.right())
                            .map(|x| source[(x - origin.x).rem_euclid(width) as usize]),
                    );
                    blend(row, &line);
                });
            }
            Op::Picture {
                picture,
                rect,
                opacity,
            } => {
                let width = picture.width as i32;
                if width != rect.width || picture.height as i32 != rect.height {
                    debug_assert!(false, "a picture has to be scaled before it is drawn");
                    return;
                }
                let mut faded = Vec::new();
                for_rows(canvas, bounds, |y, row| {
                    let from = ((y - rect.y) * width + bounds.x - rect.x) as usize;
                    let line = &picture.pixels[from..from + bounds.width as usize];
                    if *opacity >= 1.0 {
                        blend(row, line);
                    } else {
                        faded.clear();
                        faded.extend(line.iter().map(|pixel| {
                            pixel.map(|part| (f32::from(part) * opacity).round() as u8)
                        }));
                        blend(row, &faded);
                    }
                });
            }
            _ => {}
        }
    }

    fn tile(&mut self, pattern: &Pattern, scale: f32) -> Option<Arc<Picture>> {
        let (kind, size, color) = match *pattern {
            Pattern::None => return None,
            Pattern::Diagonal { step, color } => (0, step, color),
            Pattern::Stripes { width, color } => (1, width, color),
            Pattern::Checks { size, color } => (2, size, color),
            Pattern::Grid { step, color } => (3, step, color),
        };
        let key = (
            [
                kind,
                size.to_bits(),
                u32::from_ne_bytes(color.to_array()),
                0,
            ],
            scale.to_bits(),
        );
        self.tiles
            .entry(key)
            .or_insert_with(|| pattern.tile(scale).map(Arc::new))
            .clone()
    }

    /// Text and shapes, all at once.
    fn shapes(&mut self, waiting: &mut Vec<(&Op, Rect)>, canvas: &mut Canvas) {
        if waiting.is_empty() {
            return;
        }
        let area = waiting
            .iter()
            .fold(Rect::EMPTY, |all, (_, bounds)| all.union(*bounds));
        let context = &mut self.context;
        context.reset_with(ResetOptions {
            size: Some((area.width as u16, area.height as u16)),
            shrink: false,
        });
        context.set_transform(Affine::translate((-f64::from(area.x), -f64::from(area.y))));
        for (op, bounds) in waiting.drain(..) {
            let cut = !bounds.contains_rect(op.bounds());
            if cut {
                context.push_clip_rect(&to_area(bounds));
            }
            draw(op, context, &mut self.resources);
            if cut {
                context.pop_clip();
            }
        }
        context.flush();
        let (width, height) = (canvas.size.width as u16, canvas.size.height as u16);
        if let Some(target) = PixmapMut::new(width, height, canvas.pixels) {
            context.render_with(
                target,
                &mut self.resources,
                RasterizerSettings {
                    target_init: TargetInit::SrcOver,
                    offset: (area.x, area.y),
                    ..RasterizerSettings::default()
                },
            );
        }
    }
}

fn middle(at: i32, length: i32) -> f32 {
    (at as f32 + 0.5) / length.max(1) as f32
}

fn to_area(rect: Rect) -> Area {
    Area::new(
        f64::from(rect.x),
        f64::from(rect.y),
        f64::from(rect.right()),
        f64::from(rect.bottom()),
    )
}

fn to_color(color: Color) -> AlphaColor<Srgb> {
    AlphaColor::from_rgba8(color.r, color.g, color.b, color.a)
}

/// Calls `work` for each row of a part of the canvas, with its place from the top and its pixels.
fn for_rows(canvas: &mut Canvas, part: Rect, mut work: impl FnMut(i32, &mut [u8])) {
    let line = canvas.size.width as usize * 4;
    let (from, to) = (part.x as usize * 4, part.right() as usize * 4);
    for y in part.y..part.bottom() {
        let start = y as usize * line;
        if let Some(row) = canvas.pixels.get_mut(start + from..start + to) {
            work(y, row);
        }
    }
}

/// One premultiplied color over all of these pixels.
fn fill(row: &mut [u8], color: [u8; 4]) {
    if color[3] == 255 {
        for pixel in row.as_chunks_mut::<4>().0 {
            *pixel = color;
        }
    } else if color[3] > 0 {
        for pixel in row.as_chunks_mut::<4>().0 {
            over(pixel, color);
        }
    }
}

/// Premultiplied pixels over others.
fn blend(row: &mut [u8], line: &[[u8; 4]]) {
    for (pixel, color) in row.as_chunks_mut::<4>().0.iter_mut().zip(line) {
        match color[3] {
            255 => *pixel = *color,
            0 => {}
            _ => over(pixel, *color),
        }
    }
}

fn over(pixel: &mut [u8; 4], color: [u8; 4]) {
    let behind = 255 - u32::from(color[3]);
    for (own, new) in pixel.iter_mut().zip(color) {
        // Exactly divided by 255, rounded.
        let part = u32::from(*own) * behind + 128;
        *own = (u32::from(new) + ((part + (part >> 8)) >> 8)).min(255) as u8;
    }
}

fn draw(op: &Op, context: &mut RenderContext, resources: &mut Resources) {
    match op {
        Op::Text {
            text,
            at,
            ink,
            tones,
        } => draw_text(text, *at, *ink, tones, context, resources),
        Op::Outline {
            rect,
            width,
            radius,
            color,
        } => {
            // The space between two round boxes. A stroke would have the same bend inside and outside.
            let inner = rect.inset(*width);
            let mut path = RoundedRect::from_rect(to_area(*rect), f64::from(*radius)).to_path(0.05);
            let bend = (f64::from(*radius) - f64::from(*width)).max(0.0);
            path.extend(
                RoundedRect::from_rect(to_area(inner), bend)
                    .to_path(0.05)
                    .reverse_subpaths(),
            );
            context.set_paint(to_color(*color));
            context.fill_path(&path);
        }
        Op::Path {
            path, line, color, ..
        } => {
            context.set_paint(to_color(*color));
            draw_path(path, *line, context);
        }
        Op::Shadow { rect, blur, color } => {
            context.set_paint(to_color(*color));
            context.fill_blurred_rounded_rect(&to_area(*rect), 0.0, blur / 2.0);
        }
        _ => {}
    }
}

fn draw_path(path: &BezPath, line: Option<f32>, context: &mut RenderContext) {
    match line {
        None => context.fill_path(path),
        Some(width) => {
            context.set_stroke(Stroke::new(f64::from(width)));
            context.stroke_path(path);
        }
    }
}

fn draw_text(
    text: &crate::text::TextLayout,
    at: Point,
    ink: Color,
    tones: &[(crate::look::Paint, Color)],
    context: &mut RenderContext,
    resources: &mut Resources,
) {
    let (left, top) = (at.x as f32, at.y as f32);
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
            context.set_paint(to_color(color));
            let run = glyphs.run();
            let snap = text.snaps();
            let placed = glyphs.positioned_glyphs().map(|glyph| Glyph {
                id: glyph.id,
                x: left + if snap { glyph.x.round() } else { glyph.x },
                // Hinting rounds too, and at half a pixel it may go the other way in a part that is drawn again.
                y: top + glyph.y.round(),
            });
            let font: &peniko::FontData = run.font();
            let coords: &[i16] = bytemuck::cast_slice(run.normalized_coords());
            let drawn = context
                .glyph_run(resources, font)
                .font_size(run.font_size())
                .hint(true)
                .normalized_coords(bytemuck::cast_slice(coords))
                .fill_glyphs(placed);
            if let Err(error) = drawn {
                tracing::debug!("a letter can't be drawn: {error}");
            }
            if glyphs.style().underline.is_some() {
                let metrics = run.font_metrics();
                let thick = metrics.underline_size.round().max(1.0);
                let y = top + (glyphs.baseline() - metrics.underline_offset).round();
                context.fill_rect(&Area::new(
                    f64::from(left + glyphs.offset()),
                    f64::from(y),
                    f64::from(left + glyphs.offset() + glyphs.advance()),
                    f64::from(y + thick),
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Color = Color::new(200, 10, 0, 255);
    const GLASS: Color = Color::new(0, 0, 255, 128);

    fn painted(ops: Vec<Op>, region: Region) -> Vec<u8> {
        let size = Size::new(20, 10);
        let mut pixels = vec![0; 800];
        let list = [Drawn {
            key: 1,
            clip: Rect::from_size(size),
            ops,
        }];
        Painter::repeatable().paint(
            &list,
            &region,
            &mut Canvas {
                pixels: &mut pixels,
                size,
            },
            true,
        );
        pixels
    }

    fn pixel(pixels: &[u8], x: usize, y: usize) -> [u8; 4] {
        let at = (y * 20 + x) * 4;
        pixels[at..at + 4].try_into().unwrap()
    }

    #[test]
    fn a_box_fills_its_pixels_and_no_others() {
        let rect = Rect::new(2, 3, 5, 4);
        let pixels = painted(
            vec![Op::Fill { rect, color: RED }],
            Region::of(Rect::new(0, 0, 20, 10)),
        );
        for y in 0..10 {
            for x in 0..20 {
                let inside = rect.contains(Point::new(x, y));
                let expected = if inside { [200, 10, 0, 255] } else { [0; 4] };
                assert_eq!(pixel(&pixels, x as usize, y as usize), expected);
            }
        }
    }

    #[test]
    fn nothing_outside_the_region_is_touched() {
        let all = Rect::new(0, 0, 20, 10);
        let pixels = painted(
            vec![
                Op::Fill {
                    rect: all,
                    color: RED,
                },
                Op::Outline {
                    rect: all,
                    width: 2,
                    radius: 3.0,
                    color: GLASS,
                },
            ],
            Region::of(Rect::new(5, 0, 3, 10)),
        );
        assert_eq!(pixel(&pixels, 4, 0), [0; 4]);
        assert_eq!(pixel(&pixels, 8, 0), [0; 4]);
        assert_ne!(pixel(&pixels, 6, 0), [0; 4]);
    }

    #[test]
    fn what_is_see_through_mixes_with_what_is_below() {
        let all = Rect::new(0, 0, 20, 10);
        let fill = |color| Op::Fill { rect: all, color };
        let pixels = painted(vec![fill(RED), fill(GLASS)], Region::of(all));
        let [r, g, b, a] = pixel(&pixels, 3, 3);
        assert_eq!(a, 255);
        assert!(r.abs_diff(100) <= 1 && g.abs_diff(5) <= 1 && b.abs_diff(128) <= 1);
    }

    #[test]
    fn a_box_over_a_shape_covers_it() {
        let all = Rect::new(0, 0, 20, 10);
        let mut circle = BezPath::new();
        circle.extend(vello_cpu::kurbo::Circle::new((10.0, 5.0), 4.0).path_elements(0.1));
        let pixels = painted(
            vec![
                Op::Path {
                    path: Arc::new(circle),
                    line: None,
                    color: GLASS,
                    bounds: all,
                },
                Op::Fill {
                    rect: all,
                    color: RED,
                },
            ],
            Region::of(all),
        );
        assert_eq!(pixel(&pixels, 10, 5), [200, 10, 0, 255]);
    }
}
