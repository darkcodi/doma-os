//! Puts the list of things to draw into pixels: premultiplied red, green, blue and alpha, a byte each.
//!
//! Letters and shapes are drawn by Vello, each letter only once. Boxes, patterns and pictures begin and end on whole
//! pixels, so they are simply copied, which is many times faster.

use std::{collections::HashMap, sync::Arc};

use doma_look::{Fill, Pattern};
use vello_cpu::{
    Level, PixmapMut, RasterizerSettings, RenderContext, RenderSettings, ResetOptions, Resources,
    TargetInit,
    color::{AlphaColor, Srgb},
    kurbo::{Affine, BezPath, Rect as Area, RoundedRect, Shape, Stroke},
};

use crate::{
    cells::{RowPicture, StampPixels},
    draw::{Drawn, Op, without},
    geometry::{Point, Rect, Region, Size},
    glyphs::{Letters, Pen},
    look::{Color, Picture},
    text::TextLayout,
};

/// Draws, and keeps what it needs for that from one picture to the next.
pub struct Painter {
    context: RenderContext,
    resources: Resources,
    letters: Letters,
    tiles: HashMap<([u32; 2], u32), Option<Arc<Picture>>>,
    level: Level,
    /// Whether it draws the same way on every processor.
    pub(crate) is_repeatable: bool,
    /// Draw the other bands of a large picture. There are none until somebody has one.
    helpers: Vec<Painter>,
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

/// Some rows of a canvas, all of them or a part for one thread.
pub(crate) struct Band<'a> {
    pixels: &'a mut [u8],
    width: i32,
    top: i32,
    height: i32,
}

/// From this many pixels on, several threads draw. Most of the time goes into memory, which is faster for several
/// processor cores than for one. Starting the threads takes about as long as filling a quarter of this.
const MANY: i64 = 1_000_000;
/// Always the same number, so that a picture doesn't depend on the computer.
const BANDS: i32 = 4;

impl Painter {
    /// How many letters are kept.
    pub(crate) fn kept(&self) -> usize {
        self.letters.kept()
    }

    pub fn new() -> Painter {
        Painter::at_level(RenderSettings::default().level)
    }

    /// Draws the same way on every processor, a little slower. For tests that compare pictures.
    pub fn repeatable() -> Painter {
        Painter {
            is_repeatable: true,
            ..Painter::at_level(Level::baseline())
        }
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
            letters: Letters::default(),
            tiles: HashMap::new(),
            level,
            is_repeatable: false,
            helpers: Vec::new(),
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
        let many = region
            .rects()
            .iter()
            .map(|part| part.intersect(whole).area())
            .sum::<i64>()
            >= MANY;
        if !many {
            self.paint_band(
                list,
                region,
                &mut Band {
                    pixels: canvas.pixels,
                    width: whole.width,
                    top: 0,
                    height: whole.height,
                },
                clear,
            );
            return;
        }
        while self.helpers.len() + 1 < BANDS as usize {
            self.helpers.push(Painter::at_level(self.level));
        }
        let mut helpers = std::mem::take(&mut self.helpers);
        let rows = (whole.height as usize).div_ceil(BANDS as usize);
        let line = whole.width as usize * 4;
        let mut bands = canvas
            .pixels
            .chunks_mut(rows * line)
            .enumerate()
            .map(|(at, pixels)| Band {
                height: (pixels.len() / line) as i32,
                pixels,
                width: whole.width,
                top: (at * rows) as i32,
            });
        let own = bands.next();
        std::thread::scope(|scope| {
            for (mut band, helper) in bands.zip(&mut helpers) {
                scope.spawn(move || helper.paint_band(list, region, &mut band, clear));
            }
            if let Some(mut band) = own {
                self.paint_band(list, region, &mut band, clear);
            }
        });
        self.helpers = helpers;
    }

    fn paint_band(&mut self, list: &[Drawn], region: &Region, canvas: &mut Band, clear: bool) {
        let whole = Rect::new(0, canvas.top, canvas.width, canvas.height);
        for part in region.rects() {
            let part = part.intersect(whole);
            if part.is_empty() {
                continue;
            }
            if clear {
                for_rows(canvas, part, |_, row| row.fill(0));
            }
            let covers = covers(list, part);
            let mut order = 0;
            for drawn in list {
                let clip = drawn.clip.intersect(part);
                for op in &drawn.ops {
                    order += 1;
                    let bounds = op.bounds().intersect(clip);
                    if bounds.is_empty() {
                        continue;
                    }
                    let is_ground =
                        matches!(op, Op::Fill { .. } | Op::Shade { .. } | Op::Tile { .. });
                    if is_ground && bounds.area() >= WORTH_IT {
                        for left in uncovered(bounds, &covers, order) {
                            self.copy(op, left, canvas);
                        }
                    } else {
                        self.draw(op, bounds, canvas);
                    }
                }
            }
        }
    }

    /// The pixels that the letters of each line of a text touch, counted from its top left corner.
    pub(crate) fn touched(&mut self, text: &TextLayout) -> Vec<Rect> {
        let mut pen = Pen {
            context: &mut self.context,
            resources: &mut self.resources,
        };
        self.letters.touched(text, &mut pen)
    }

    /// Draws one thing, and nothing of it outside of `bounds`.
    fn draw(&mut self, op: &Op, bounds: Rect, canvas: &mut Band) {
        match op {
            Op::Text {
                text,
                at,
                ink,
                tones,
            } => {
                let mut pen = Pen {
                    context: &mut self.context,
                    resources: &mut self.resources,
                };
                self.letters
                    .draw(text, *at, (*ink, tones), bounds, canvas, &mut pen);
            }
            Op::Cells { row, at } => cells(row, *at, bounds, canvas),
            Op::Trail { trail, at } => {
                let (kept, width) = (trail.read(), trail.size().width);
                for_rows(canvas, bounds, |y, row| {
                    let from = ((y - at.y) * width + bounds.x - at.x) as usize;
                    blend(row, &kept.pixels[from..from + bounds.width as usize]);
                });
            }
            Op::Upwards { text, rect, ink } => self.upwards(text, *rect, *ink, bounds, canvas),
            Op::Outline { .. } => {
                // Only the corners are round. Everything between them is copied.
                let (corners, straight) = corners(op);
                for corner in corners {
                    self.shape(op, corner.intersect(bounds), canvas);
                }
                for (rect, color) in straight {
                    let color = color.premultiplied();
                    for_rows(canvas, rect.intersect(bounds), |_, row| fill(row, color));
                }
            }
            Op::Path { .. } | Op::Shadow { .. } => self.shape(op, bounds, canvas),
            _ => self.copy(op, bounds, canvas),
        }
    }

    /// Draws a text as always, and copies it turned to the left.
    fn upwards(
        &mut self,
        text: &TextLayout,
        rect: Rect,
        ink: Color,
        bounds: Rect,
        canvas: &mut Band,
    ) {
        let (width, height) = (rect.height, rect.width);
        let mut lying = vec![0; (width * height * 4) as usize];
        let mut band = Band {
            pixels: &mut lying,
            width,
            top: 0,
            height,
        };
        let mut pen = Pen {
            context: &mut self.context,
            resources: &mut self.resources,
        };
        let all = Rect::new(0, 0, width, height);
        self.letters.draw(
            text,
            crate::geometry::Point::default(),
            (ink, &[]),
            all,
            &mut band,
            &mut pen,
        );
        let from = lying.as_chunks::<4>().0;
        for_rows(canvas, bounds, |y, row| {
            let along = rect.bottom() - 1 - y;
            for (pixel, x) in row.as_chunks_mut::<4>().0.iter_mut().zip(bounds.x..) {
                over(pixel, from[((x - rect.x) * width + along) as usize]);
            }
        });
    }

    /// Everything on whole pixels.
    fn copy(&mut self, op: &Op, bounds: Rect, canvas: &mut Band) {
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
        let Pattern::Checks { size, color } = *pattern else {
            return None;
        };
        let key = (
            [size.to_bits(), u32::from_ne_bytes(color.to_array())],
            scale.to_bits(),
        );
        self.tiles
            .entry(key)
            .or_insert_with(|| pattern.tile(scale).map(Arc::new))
            .clone()
    }

    /// Has Vello draw a shape.
    fn shape(&mut self, op: &Op, area: Rect, canvas: &mut Band) {
        if area.is_empty() {
            return;
        }
        let context = &mut self.context;
        context.reset_with(ResetOptions {
            size: Some((area.width as u16, area.height as u16)),
            shrink: false,
        });
        context.set_transform(Affine::translate((-f64::from(area.x), -f64::from(area.y))));
        draw(op, context);
        context.flush();
        let (width, height) = (canvas.width as u16, canvas.height as u16);
        if let Some(target) = PixmapMut::new(width, height, canvas.pixels) {
            context.render_with(
                target,
                &mut self.resources,
                RasterizerSettings {
                    target_init: TargetInit::SrcOver,
                    offset: (area.x, area.y - canvas.top),
                    ..RasterizerSettings::default()
                },
            );
        }
    }
}

/// From this many pixels on, it pays to look for something that covers a box. On a large display, writing pixels that
/// nobody sees would take most of the time.
const WORTH_IT: i64 = 4096;

/// Boxes that let nothing through, with their place in the order everything is drawn in.
fn covers(list: &[Drawn], part: Rect) -> Vec<(usize, Rect)> {
    let mut covers = Vec::new();
    let mut order = 0;
    for drawn in list {
        let clip = drawn.clip.intersect(part);
        for op in &drawn.ops {
            order += 1;
            let rect = match op {
                Op::Fill { rect, color } if color.a == 255 => *rect,
                Op::Cells { .. } => op.bounds(),
                _ => continue,
            };
            let rect = rect.intersect(clip);
            if rect.area() >= WORTH_IT {
                covers.push((order, rect));
            }
        }
    }
    covers
}

/// A row of cells: first what is behind them, then their letters. Both go into the same few pixels, which stay near the
/// processor meanwhile.
fn cells(row: &RowPicture, at: Point, bounds: Rect, canvas: &mut Band) {
    for_rows(canvas, bounds, |_, line| {
        for (from, to, color) in &row.grounds {
            let from = (at.x + from).clamp(bounds.x, bounds.right()) - bounds.x;
            let to = (at.x + to).clamp(bounds.x, bounds.right()) - bounds.x;
            fill(
                &mut line[from as usize * 4..to as usize * 4],
                color.premultiplied(),
            );
        }
    });
    for (x, stamp, ink) in &row.letters {
        let (place, pixels) = row.stamps.get(*stamp);
        let place = place.translate(at.x + x, at.y);
        let part = place.intersect(bounds);
        if part.is_empty() {
            continue;
        }
        let from = |y: i32| ((y - place.y) * place.width + part.x - place.x) as usize;
        let count = part.width as usize;
        match pixels {
            StampPixels::Mask(mask) => for_rows(canvas, part, |y, line| {
                let from = from(y);
                mix(line, &mask[from..from + count], ink.to_array());
            }),
            StampPixels::Colors(colors) => for_rows(canvas, part, |y, line| {
                let from = from(y);
                blend(line, &colors[from..from + count]);
            }),
        }
    }
    for (rect, color) in &row.lines {
        let rect = rect.translate(at.x, at.y).intersect(bounds);
        for_rows(canvas, rect, |_, line| fill(line, color.premultiplied()));
    }
}

/// One color over pixels that nothing shows through, as far as the mask says.
fn mix(row: &mut [u8], mask: &[u8], ink: [u8; 4]) {
    // Eight pixels at once, which is as many as the processor can do in one step.
    const AT_ONCE: usize = 8;
    let ink = [ink[0], ink[1], ink[2], 255].map(u16::from);
    let one = |pixel: &mut [u8; 4], covered: u8| {
        let covered = u16::from(covered);
        for (own, new) in pixel.iter_mut().zip(ink) {
            let sum = u16::from(*own) * (255 - covered) + new * covered + 128;
            *own = ((sum + (sum >> 8)) >> 8) as u8;
        }
    };
    let (pixels, _) = row.as_chunks_mut::<4>();
    let (many, rest) = pixels.as_chunks_mut::<AT_ONCE>();
    let (masks, last) = mask.as_chunks::<AT_ONCE>();
    for (pixels, mask) in many.iter_mut().zip(masks) {
        if *mask != [0; AT_ONCE] {
            for (pixel, covered) in pixels.iter_mut().zip(mask) {
                one(pixel, *covered);
            }
        }
    }
    for (pixel, covered) in rest.iter_mut().zip(last) {
        one(pixel, *covered);
    }
}

/// The parts of a box that nothing covers later.
fn uncovered(bounds: Rect, covers: &[(usize, Rect)], order: usize) -> Vec<Rect> {
    let mut left = vec![bounds];
    for (_, cover) in covers.iter().filter(|(later, _)| *later > order) {
        left = left
            .into_iter()
            .flat_map(|rect| without(rect, *cover))
            .collect();
        // Many small pieces cost more than a few pixels too many.
        if left.len() > 24 {
            return vec![bounds];
        }
    }
    left
}

/// The four corners of an outline, and the straight lines between them.
fn corners(op: &Op) -> ([Rect; 4], [(Rect, Color); 4]) {
    let Op::Outline {
        rect,
        width,
        radius,
        color,
    } = op
    else {
        return ([Rect::EMPTY; 4], [(Rect::EMPTY, Color::TRANSPARENT); 4]);
    };
    let size = (radius.ceil() as i32)
        .max(*width)
        .min(rect.width / 2)
        .min(rect.height / 2);
    let (left, right) = (rect.x + size, rect.right() - size);
    let (top, bottom) = (rect.y + size, rect.bottom() - size);
    let corner = |x, y| Rect::new(x, y, size, size);
    let line = |x, y, to_x, to_y| (Rect::from_edges(x, y, to_x, to_y), *color);
    (
        [
            corner(rect.x, rect.y),
            corner(right, rect.y),
            corner(rect.x, bottom),
            corner(right, bottom),
        ],
        [
            line(left, rect.y, right, rect.y + width),
            line(left, rect.bottom() - width, right, rect.bottom()),
            line(rect.x, top, rect.x + width, bottom),
            line(rect.right() - width, top, rect.right(), bottom),
        ],
    )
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
pub(crate) fn for_rows(canvas: &mut Band, part: Rect, mut work: impl FnMut(i32, &mut [u8])) {
    let line = canvas.width as usize * 4;
    let (from, to) = (part.x as usize * 4, part.right() as usize * 4);
    for y in part.y..part.bottom() {
        let start = (y - canvas.top) as usize * line;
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
pub(crate) fn blend(row: &mut [u8], line: &[[u8; 4]]) {
    for (pixel, color) in row.as_chunks_mut::<4>().0.iter_mut().zip(line) {
        match color[3] {
            255 => *pixel = *color,
            0 => {}
            _ => over(pixel, *color),
        }
    }
}

pub(crate) fn over(pixel: &mut [u8; 4], color: [u8; 4]) {
    let behind = 255 - u32::from(color[3]);
    for (own, new) in pixel.iter_mut().zip(color) {
        // Exactly divided by 255, rounded.
        let part = u32::from(*own) * behind + 128;
        *own = (u32::from(new) + ((part + (part >> 8)) >> 8)).min(255) as u8;
    }
}

fn draw(op: &Op, context: &mut RenderContext) {
    match op {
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
    fn a_large_picture_is_the_same_as_its_parts() {
        let size = Size::new(1500, 1001);
        let all = Rect::from_size(size);
        let mut ops = vec![Op::Fill {
            rect: all,
            color: RED,
        }];
        for at in 0..40 {
            // Some of them lie across the borders between the bands.
            let rect = Rect::new(at * 37, at * 24, 60, 90);
            let mut circle = BezPath::new();
            let middle = (f64::from(rect.x) + 30.0, f64::from(rect.y) + 45.0);
            circle.extend(vello_cpu::kurbo::Circle::new(middle, 29.0).path_elements(0.1));
            ops.push(Op::Outline {
                rect,
                width: 2,
                radius: 5.0,
                color: GLASS,
            });
            ops.push(Op::Shade {
                rect: rect.inset(20),
                fill: Fill::Down(vec![(RED, 0.0), (GLASS, 1.0)]),
            });
            ops.push(Op::Path {
                path: Arc::new(circle),
                line: None,
                color: GLASS,
                bounds: rect,
            });
        }
        let list = [Drawn {
            key: 1,
            clip: all,
            ops,
        }];
        let mut painter = Painter::repeatable();
        let mut paint = |region: Region, pixels: &mut Vec<u8>| {
            painter.paint(&list, &region, &mut Canvas { pixels, size }, true);
        };
        let (mut whole, mut parts) = (vec![0; 1500 * 1001 * 4], vec![0; 1500 * 1001 * 4]);
        paint(Region::of(all), &mut whole);
        for y in (0..1001).step_by(100) {
            paint(Region::of(Rect::new(0, y, 1500, 100)), &mut parts);
        }
        let most = whole.iter().zip(&parts).map(|(a, b)| a.abs_diff(*b)).max();
        assert!(most <= Some(1), "they differ by {most:?}");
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
