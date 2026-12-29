//! Text that is still being written, before it becomes a part of the picture.

use std::sync::Arc;

use doma_look::LookPlace;
use doma_toolkit::*;
use parley::{Affinity, Selection as Marked};

use crate::image::{Flat, Pixel};

/// Lays out and draws text. Made with the first text, because it reads all fonts.
pub struct Writer {
    engine: TextEngine,
    painter: Painter,
    look: Arc<Look>,
}

impl Writer {
    pub fn new() -> Option<Writer> {
        let place = LookPlace::find();
        let look = place.load().0;
        let engine = TextEngine::new(&place, &look)
            .inspect_err(|error| tracing::error!("There is nothing to write with: {error}"))
            .ok()?;
        Some(Writer {
            engine,
            painter: Painter::repeatable(),
            look,
        })
    }

    fn lay_out(&mut self, text: &str, how: How, width: i32) -> TextLayout {
        let style = if how.bold { Type::Strong } else { Type::Body };
        let scale = f32::from(how.size) / self.look.text(style).size;
        let spec = TextSpec::new(text, style).wrapped(width);
        self.engine.layout(&spec, &self.look, scale)
    }
}

/// How the letters look.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct How {
    pub size: u16,
    pub bold: bool,
    pub color: Pixel,
    /// What is behind them, if they cover the picture.
    pub ground: Option<Pixel>,
}

/// A box with text in it.
pub struct Writing {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub text: String,
    marked: Marked,
}

/// Between the edge of the box and the text.
const INSIDE: i32 = 2;

impl Writing {
    pub fn new(x: i32, y: i32, width: i32, height: i32) -> Writing {
        Writing {
            x,
            y,
            width,
            height,
            text: String::new(),
            marked: Marked::default(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty()
    }

    fn layout(&self, how: How, writer: &mut Writer) -> TextLayout {
        writer.lay_out(&self.text, how, (self.width - 2 * INSIDE).max(1))
    }

    /// How high it is: as high as it was pulled, or as high as the text.
    pub fn grown(&self, how: How, writer: &mut Writer) -> i32 {
        let text = self.layout(how, writer).size().height + 2 * INSIDE;
        self.height.max(text)
    }

    pub fn contains(&self, x: f64, y: f64, height: i32) -> bool {
        let inside =
            |at: f64, from: i32, long: i32| at >= f64::from(from) && at < f64::from(from + long);
        inside(x, self.x, self.width) && inside(y, self.y, height)
    }

    /// The text as pixels, as large as its box.
    pub fn draw(&self, how: How, writer: &mut Writer) -> Flat {
        let height = self.grown(how, writer);
        let layout = self.layout(how, writer);
        let size = Size::new(self.width.max(1), height.max(1));
        let mut pixels = vec![0; size.width as usize * size.height as usize * 4];
        let whole = Rect::from_size(size);
        let color = |[r, g, b, a]: Pixel| Color::new(r, g, b, a);
        let mut ops = Vec::new();
        if let Some(ground) = how.ground {
            let color = color(ground);
            ops.push(Op::Fill { rect: whole, color });
        }
        ops.push(Op::Text {
            text: layout,
            at: Point::new(INSIDE, INSIDE),
            ink: color(how.color),
            tones: Vec::new(),
        });
        let list = [Drawn {
            key: 1,
            clip: whole,
            ops,
        }];
        let mut canvas = Canvas {
            pixels: &mut pixels,
            size,
        };
        writer
            .painter
            .paint(&list, &Region::of(whole), &mut canvas, true);
        let plain = |pixel: &[u8; 4]| match pixel[3] {
            0 => [0; 4],
            // The color is the same everywhere, only how much of it there is differs.
            part if how.ground.is_none() => [how.color[0], how.color[1], how.color[2], part],
            _ => *pixel,
        };
        Flat {
            width: size.width,
            height: size.height,
            pixels: pixels.as_chunks::<4>().0.iter().map(plain).collect(),
        }
    }

    /// The cursor, and what is selected, in pixels of the picture.
    pub fn marks(&self, how: How, writer: &mut Writer) -> ([f64; 4], Vec<[f64; 4]>) {
        let layout = self.layout(how, writer);
        let down = lower(&layout);
        let place = |area: &parley::BoundingBox| {
            let (x, y) = (
                f64::from(self.x + INSIDE),
                f64::from(self.y + INSIDE) + down,
            );
            [area.x0 + x, area.y0 + y, area.x1 + x, area.y1 + y]
        };
        let marked = self.marked.refresh(layout.parley());
        let wide = (f32::from(how.size) / 16.0).max(1.0);
        let caret = place(&marked.focus().geometry(layout.parley(), wide));
        let areas = marked.geometry(layout.parley());
        (caret, areas.iter().map(|(area, _)| place(area)).collect())
    }

    /// The pointer was pressed or pulled in the box.
    pub fn point(&mut self, x: f64, y: f64, extend: bool, how: How, writer: &mut Writer) {
        let layout = self.layout(how, writer);
        let down = lower(&layout);
        let across = (x - f64::from(self.x + INSIDE)) as f32;
        let down = (y - f64::from(self.y + INSIDE) - down) as f32;
        self.marked = match extend {
            true => self.marked.extend_to_point(layout.parley(), across, down),
            false => Marked::from_point(layout.parley(), across, down),
        };
    }

    pub fn insert(&mut self, text: &str, how: How, writer: &mut Writer) {
        let text: String = text
            .chars()
            .filter(|letter| *letter == '\n' || !letter.is_control())
            .collect();
        let range = self.marked.text_range();
        let end = range.start + text.len();
        self.text.replace_range(range, &text);
        self.set_cursor(end, how, writer);
    }

    fn set_cursor(&mut self, at: usize, how: How, writer: &mut Writer) {
        let layout = self.layout(how, writer);
        self.marked = Marked::from_byte_index(layout.parley(), at, Affinity::Downstream);
    }

    pub fn marked_text(&self) -> &str {
        self.text.get(self.marked.text_range()).unwrap_or_default()
    }

    /// Does what a key means in a text. False if it means nothing there.
    pub fn key(&mut self, press: &KeyPress, how: How, writer: &mut Writer) -> bool {
        let layout = self.layout(how, writer);
        let on = layout.parley();
        let (shift, ctrl) = (press.mods.shift, press.mods.ctrl);
        let marked = self.marked.refresh(on);
        let moved = match press.key {
            Key::Left | Key::Right if ctrl => {
                let focus = layout.visual_word(marked.focus(), press.key == Key::Right);
                if shift {
                    Marked::new(marked.anchor(), focus)
                } else {
                    focus.into()
                }
            }
            Key::Left => marked.previous_visual(on, shift),
            Key::Right => marked.next_visual(on, shift),
            Key::Up => marked.previous_line(on, shift),
            Key::Down => marked.next_line(on, shift),
            Key::Home => marked.line_start(on, shift),
            Key::End => marked.line_end(on, shift),
            Key::Char('a') if ctrl => {
                let all = Marked::from_byte_index(on, 0, Affinity::Downstream);
                all.move_lines(on, isize::MAX / 2, true)
            }
            Key::Backspace | Key::Delete => {
                let range = if !marked.is_collapsed() {
                    marked.text_range()
                } else {
                    let at = marked.focus();
                    let other = match (press.key, ctrl) {
                        (Key::Backspace, false) => at.previous_visual(on),
                        (Key::Backspace, true) => at.previous_logical_word(on),
                        (_, false) => at.next_visual(on),
                        (_, true) => at.next_logical_word(on),
                    };
                    at.index().min(other.index())..at.index().max(other.index())
                };
                let start = range.start;
                self.text.replace_range(range, "");
                self.set_cursor(start, how, writer);
                return true;
            }
            Key::Return => {
                self.insert("\n", how, writer);
                return true;
            }
            _ => match &press.text {
                Some(text) if !press.mods.is_command() => {
                    self.insert(&text.clone(), how, writer);
                    return true;
                }
                _ => return false,
            },
        };
        self.marked = moved;
        true
    }
}

/// How much lower the letters are drawn than Parley puts them.
fn lower(layout: &TextLayout) -> f64 {
    let own = layout.parley().first_baseline().unwrap_or(0.0).round();
    f64::from(layout.baseline()) - f64::from(own)
}
