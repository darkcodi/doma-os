//! What a picture is made of: a list of simple things to draw, in whole pixels, for each control.
//!
//! Nothing is drawn here. The list of the last picture is compared with the new one, and only the difference is
//! drawn. So no control ever has to say that it changed, and none can forget to.

use std::{
    collections::HashMap,
    hash::{Hash, Hasher},
    sync::Arc,
};

use doma_look::{Dots, Fill, Pattern, Sides, Surface};
use vello_cpu::kurbo::{BezPath, Shape};

use crate::{
    art::Art,
    cells::RowPicture,
    control::{MeasureCx, middle, px},
    controls::signs,
    geometry::{Point, Rect, Region},
    layout::Scrolled,
    look::{Color, IconState, Light, Look, Paint, Part, Picture, State, Type},
    memory::Memory,
    text::{TextEngine, TextLayout, TextSpec},
    trail::Trail,
    view::View,
};

/// One thing to draw. Places are pixels of the window.
#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    Fill {
        rect: Rect,
        color: Color,
    },
    /// Colors that change from one place to another.
    Shade {
        rect: Rect,
        fill: Fill,
    },
    /// A small pattern again and again, counted from `origin`.
    Tile {
        rect: Rect,
        origin: Point,
        pattern: Pattern,
        scale: f32,
    },
    /// A line all around, inside `rect`, with round corners.
    Outline {
        rect: Rect,
        width: i32,
        radius: f32,
        color: Color,
    },
    Shadow {
        rect: Rect,
        blur: f32,
        color: Color,
    },
    Text {
        text: TextLayout,
        at: Point,
        ink: Color,
        /// The colors of its parts that have one of their own.
        tones: Vec<(Paint, Color)>,
    },
    /// A text that reads from the bottom to the top. `rect` is as wide as the text is high.
    Upwards {
        text: TextLayout,
        rect: Rect,
        ink: Color,
    },
    /// A row of cells. Nothing below it shows.
    Cells {
        row: Arc<RowPicture>,
        at: Point,
    },
    /// What was stamped so far.
    Trail {
        trail: Trail,
        at: Point,
    },
    /// A picture in exactly the size of `rect`.
    Picture {
        picture: Arc<Picture>,
        rect: Rect,
        opacity: f32,
    },
    Path {
        path: Arc<BezPath>,
        /// How wide the line is. `None` fills the shape.
        line: Option<f32>,
        color: Color,
        bounds: Rect,
    },
}

impl Op {
    /// All pixels it can touch.
    pub fn bounds(&self) -> Rect {
        match self {
            Op::Fill { rect, .. }
            | Op::Shade { rect, .. }
            | Op::Tile { rect, .. }
            | Op::Outline { rect, .. }
            | Op::Upwards { rect, .. }
            | Op::Picture { rect, .. } => *rect,
            Op::Shadow { rect, blur, .. } => rect.inset(-(blur.ceil() as i32) - 1),
            Op::Text { text, at, .. } => text.ink().translate(at.x, at.y),
            Op::Path { bounds, .. } => *bounds,
            Op::Cells { row, at } => Rect::new(at.x, at.y, row.width(), row.height()),
            Op::Trail { trail, at } => Rect::from_size(trail.size()).translate(at.x, at.y),
        }
    }
}

/// Everything one control draws.
#[derive(Debug, Clone, PartialEq)]
pub struct Drawn {
    /// The same control has the same key in the next picture.
    pub key: u64,
    /// Nothing shows outside of this.
    pub clip: Rect,
    pub ops: Vec<Op>,
}

impl Drawn {
    fn bounds(&self) -> Rect {
        self.ops
            .iter()
            .fold(Rect::EMPTY, |all, op| all.union(op.bounds()))
            .intersect(self.clip)
    }
}

/// The parts of the picture that look different. `from` and `to` are lists in the order they are drawn.
pub fn difference(from: &[Drawn], to: &[Drawn]) -> Region {
    let mut region = Region::new();
    let places: HashMap<u64, usize> = from
        .iter()
        .enumerate()
        .map(|(at, drawn)| (drawn.key, at))
        .collect();
    let mut seen = vec![false; from.len()];
    let mut furthest = None;
    for new in to {
        let Some(at) = places.get(&new.key).copied().filter(|at| !seen[*at]) else {
            region.add(new.bounds());
            continue;
        };
        seen[at] = true;
        let old = &from[at];
        // One that is drawn earlier than before can now be behind something.
        let moved = furthest.is_some_and(|furthest| at < furthest);
        furthest = furthest.max(Some(at));
        if moved || old.clip != new.clip {
            region.add(old.bounds());
            region.add(new.bounds());
        } else if old.ops != new.ops {
            differing_ops(old, new, &mut region);
        }
    }
    for (old, seen) in from.iter().zip(seen) {
        if !seen {
            region.add(old.bounds());
        }
    }
    region
}

/// Only what differs within one control, so that a progress bar draws the piece that was added.
fn differing_ops(old: &Drawn, new: &Drawn, region: &mut Region) {
    let front = old
        .ops
        .iter()
        .zip(&new.ops)
        .take_while(|(a, b)| a == b)
        .count();
    let back = old.ops[front..]
        .iter()
        .rev()
        .zip(new.ops[front..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let old_ops = &old.ops[front..old.ops.len() - back];
    let new_ops = &new.ops[front..new.ops.len() - back];
    if let ([Op::Fill { rect: a, color: x }], [Op::Fill { rect: b, color: y }]) = (old_ops, new_ops)
        && x == y
    {
        // The same color, longer or shorter.
        for rect in without(*a, *b).into_iter().chain(without(*b, *a)) {
            region.add(rect.intersect(new.clip));
        }
        return;
    }
    if old_ops.len() == new_ops.len() {
        // Those in the same place in the list are often the same thing, such as a row of cells or the hand of a clock.
        for (old, own) in old_ops.iter().zip(new_ops).filter(|(old, own)| old != own) {
            if let (Op::Cells { row: a, at: from }, Op::Cells { row: b, at: to }) = (old, own)
                && from == to
            {
                let (left, right) = a.difference(b);
                let part = Rect::new(from.x + left, from.y, right - left, b.height());
                region.add(part.intersect(own.bounds()).intersect(new.clip));
                continue;
            }
            if let (Op::Trail { trail: a, at: from }, Op::Trail { trail: b, at: to }) = (old, own)
                && from == to
                && let Some(places) = b.since(a)
            {
                for place in places {
                    region.add(place.translate(to.x, to.y).intersect(new.clip));
                }
                continue;
            }
            region.add(old.bounds().intersect(new.clip));
            region.add(own.bounds().intersect(new.clip));
        }
        return;
    }
    for op in old_ops.iter().chain(new_ops) {
        region.add(op.bounds().intersect(new.clip));
    }
}

/// The parts of `rect` outside of `other`.
pub(crate) fn without(rect: Rect, other: Rect) -> Vec<Rect> {
    let both = rect.intersect(other);
    if both.is_empty() {
        return vec![rect];
    }
    [
        Rect::from_edges(rect.x, rect.y, rect.right(), both.y),
        Rect::from_edges(rect.x, both.bottom(), rect.right(), rect.bottom()),
        Rect::from_edges(rect.x, both.y, both.x, both.bottom()),
        Rect::from_edges(both.right(), both.y, rect.right(), both.bottom()),
    ]
    .into_iter()
    .filter(|rect| !rect.is_empty())
    .collect()
}

/// How a control looks at the moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Mood {
    /// The pointer is over it.
    pub hover: bool,
    /// It is held down, and the pointer is still over it.
    pub pressed: bool,
    pub selected: bool,
    pub disabled: bool,
    /// It has the keyboard.
    pub focused: bool,
    /// It has the keyboard, and that should show.
    pub shows_focus: bool,
    /// Its window is the one with the keyboard.
    pub active: bool,
    /// Its window fills the screen, so there is no edge to pull at.
    pub maximized: bool,
    /// It is on something selected, so that softer colors have to be lighter.
    pub on_selection: bool,
}

impl Mood {
    /// The state of the box behind the control, without the focus.
    pub fn state(self) -> State {
        if self.disabled {
            State::Disabled
        } else if self.selected && !self.active {
            State::Idle
        } else if self.selected {
            State::Selected
        } else if self.pressed {
            State::Pressed
        } else if self.hover {
            State::Hover
        } else {
            State::Rest
        }
    }
}

/// What a control draws with.
pub struct DrawCx<'a> {
    /// Colors and sizes of the design.
    pub look: &'a Look,
    pub(crate) texts: &'a mut TextEngine,
    pub(crate) art: &'a mut Art,
    pub(crate) memory: &'a mut Memory,
    pub(crate) scale: f32,
    pub(crate) key: u64,
    pub(crate) view: &'a View,
    pub(crate) rect: Rect,
    pub(crate) inner: Rect,
    pub(crate) clip: Rect,
    /// For a control that scrolls its own content.
    pub(crate) scrolled: Option<Scrolled>,
    pub(crate) mood: Mood,
    pub(crate) ink: Color,
    pub(crate) text_style: Type,
    pub(crate) ops: Vec<Op>,
    pub(crate) again: bool,
}

impl DrawCx<'_> {
    /// The whole control, in pixels of the window.
    pub fn rect(&self) -> Rect {
        self.rect
    }

    /// The control without its padding.
    pub fn inner(&self) -> Rect {
        self.inner
    }

    pub fn mood(&self) -> Mood {
        self.mood
    }

    /// The view this control belongs to, with its name, value and state.
    pub fn view(&self) -> &View {
        self.view
    }

    /// The color of text here.
    pub fn ink(&self) -> Color {
        self.ink
    }

    pub fn text_style(&self) -> Type {
        self.text_style
    }

    /// The part of the control that shows content, and where the content begins. For a control that scrolls its own.
    pub fn content(&self) -> (Rect, Point) {
        self.scrolled
            .map_or((self.inner, self.inner.origin()), |scrolled| {
                let Point { x, y } = scrolled.port.origin();
                let origin = Point::new(x - scrolled.at.x, y - scrolled.at.y);
                (scrolled.port, origin)
            })
    }

    /// Where a text begins, so that it stands in the middle of the height of this box, on one line with the words of other
    /// controls beside it.
    pub fn middle(&self, place: Rect, text: &TextLayout) -> i32 {
        place.y + middle(place.height, text.size().height, self.scale)
    }

    /// Whole pixels for a logical length.
    pub fn px(&self, logical: f32) -> i32 {
        px(logical, self.scale)
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// What the control remembers.
    pub fn state<T: Default + 'static>(&mut self) -> &mut T {
        self.memory.state(self.key)
    }

    /// What the control remembers and saves.
    pub fn kept<T: crate::memory::Keep>(&mut self) -> &mut T {
        self.memory.kept(self.key, &self.view.id)
    }

    /// For questions about sizes and text.
    pub fn measure(&mut self) -> MeasureCx<'_> {
        MeasureCx {
            look: self.look,
            texts: self.texts,
            art: self.art,
            scale: self.scale,
            text_style: self.text_style,
        }
    }

    /// The color of a name, lighter if it stands on a selection.
    pub fn color(&self, paint: Paint) -> Color {
        tone(self.look, paint, self.mood)
    }

    pub fn fill(&mut self, rect: Rect, color: Color) {
        if !rect.is_empty() && color.a > 0 {
            self.ops.push(Op::Fill { rect, color });
        }
    }

    /// The box of this name, in the state the control is in.
    pub fn surface(&mut self, part: Part, rect: Rect) {
        self.surface_as(part, self.mood.state(), rect);
    }

    /// The box of this name in this state.
    pub fn surface_as(&mut self, part: Part, state: State, rect: Rect) {
        surface(
            self.look.surface(part, state),
            rect,
            self.scale,
            &mut self.ops,
        );
    }

    /// The dotted line around a box that has the keyboard, as the look has it for this part.
    pub fn focus_ring(&mut self, part: Part, rect: Rect) {
        let look = self.look;
        let focus = look.surface(part, State::Focus);
        rings(focus, rect, self.scale, &mut self.ops);
        if let Some(line) = focus.dots {
            dots(line, rect, self.scale, &mut self.ops);
        }
    }

    /// A dotted line around a box.
    pub(crate) fn dots(&mut self, line: Dots, rect: Rect) {
        dots(line, rect, self.scale, &mut self.ops);
    }

    /// A dotted line of one pixel, across or down, such as between the items of a tree. The first pixel is drawn.
    pub fn dotted(&mut self, line: Rect, color: Color) {
        dotted(line, color, self.scale, &mut self.ops);
    }

    /// Pixel by pixel, as the signs of the design are drawn: a string for each row, and a letter for each color. `c` is
    /// `ink`, `#` the color of marks, `g` shadow, `d` dark, `w` light, `f` face and `n` the selection. Anything else stays empty.
    /// Its corner is at `at`, and a pixel becomes as large as the scale is. Triangles, ticks and dots become smooth instead.
    pub fn pixels(&mut self, rows: &[&str], at: Point, ink: Color) {
        if self.scale != 1.0
            && let Some(path) = signs::outline(rows, at, self.scale)
        {
            let ink = match rows[0].contains('n') {
                true => self.look.color(Paint::Select),
                false => ink,
            };
            return self.shape(path, ink);
        }
        let one = |at: usize| (at as f32 * self.scale).round() as i32;
        let mut ops = Vec::new();
        for (y, row) in rows.iter().enumerate() {
            let letters = row.as_bytes();
            let mut x = 0;
            while x < letters.len() {
                let letter = letters[x];
                let long = letters[x..].iter().take_while(|l| **l == letter).count();
                let color = match letter {
                    b'c' => Some(ink),
                    b'#' => Some(self.look.color(Paint::Mark)),
                    b'g' => Some(self.look.color(Paint::Shadow)),
                    b'd' => Some(self.look.color(Paint::Dark)),
                    b'w' => Some(self.look.color(Paint::Light)),
                    b'f' => Some(self.look.color(Paint::Face)),
                    b'n' => Some(self.look.color(Paint::Select)),
                    _ => None,
                };
                if let Some(color) = color {
                    let rect = Rect::from_edges(
                        at.x + one(x),
                        at.y + one(y),
                        at.x + one(x + long),
                        at.y + one(y + 1),
                    );
                    ops.push(Op::Fill { rect, color });
                }
                x += long;
            }
        }
        self.ops.append(&mut ops);
    }

    /// A small x in the middle of a place, for what closes a pane or a balloon.
    pub fn small_cross(&mut self, place: Rect, ink: Color) {
        let size = (self.px(6.0), self.scale.ceil() as i32);
        signs::cross(place, size, self.scale, false, ink, &mut self.ops);
    }

    /// Lays a text out in the style of this place, on one line.
    pub fn lay_out(&mut self, text: &str) -> TextLayout {
        let spec = TextSpec::new(text, self.text_style);
        self.lay_out_as(&spec)
    }

    pub fn lay_out_as(&mut self, spec: &TextSpec) -> TextLayout {
        self.texts.layout(spec, self.look, self.scale)
    }

    /// Draws a text with its top left corner here, in the color of this place.
    pub fn text(&mut self, text: &TextLayout, at: Point) {
        self.text_in(text, at, self.ink);
    }

    pub fn text_in(&mut self, text: &TextLayout, at: Point, ink: Color) {
        if text.size().is_empty() {
            return;
        }
        let tones = text
            .paints()
            .into_iter()
            .map(|paint| (paint, self.color(paint)))
            .collect::<Vec<_>>();
        // What can't be used looks pressed into the ground: a light copy one pixel further down and right.
        if self.mood.disabled && ink == self.look.color(Paint::InkOff) {
            let (line, light) = (self.px(1.0), self.look.color(Paint::Light));
            self.ops.push(Op::Text {
                text: text.clone(),
                at: at.offset(line, line),
                ink: light,
                tones: tones.iter().map(|(paint, _)| (*paint, light)).collect(),
            });
        }
        self.ops.push(Op::Text {
            text: text.clone(),
            at,
            ink,
            tones,
        });
    }

    /// Two texts after each other that read upwards from the bottom of the control: the stripe of the main menu.
    pub fn upwards(&mut self, name: &str, more: &str) {
        let (rect, ink, light) = (self.rect, self.ink, self.color(Paint::TitleTo));
        let mut bottom = rect.bottom() - self.px(7.0);
        for (words, style, ink) in [
            (name, Type::Stripe, ink),
            (more, Type::StripeVersion, light),
        ] {
            if words.is_empty() {
                continue;
            }
            let text = self.lay_out_as(&TextSpec::new(words, style));
            let size = text.size();
            // The letters stand on a line that is 16 from the left.
            let x = rect.x + self.px(16.0) - text.baseline();
            let place = Rect::new(x, bottom - size.width, size.height, size.width);
            self.ops.push(Op::Upwards {
                text,
                rect: place,
                ink,
            });
            bottom = place.y - self.px(5.0);
        }
    }

    /// An icon in the middle of this place. The size is in logical pixels. In a control that is off, it is grey.
    pub fn icon(&mut self, name: &str, size: f32, mut state: IconState, place: Rect) {
        if self.mood.disabled {
            state.light = Light::Off;
        }
        let picture = self.art.icon(name, size, self.scale, state);
        self.picture_in_middle(picture, place);
    }

    /// A drawing in one color in the middle of this place. The width is in logical pixels.
    pub fn glyph(&mut self, name: &str, width: f32, color: Color, place: Rect) {
        if self.mood.disabled && color == self.look.color(Paint::InkOff) {
            let light = self.look.color(Paint::Light);
            let picture = self.art.glyph(name, width, self.scale, light);
            let line = self.px(1.0);
            self.picture_in_middle(picture, place.translate(line, line));
        }
        let picture = self.art.glyph(name, width, self.scale, color);
        self.picture_in_middle(picture, place);
    }

    /// The size a glyph is drawn for, in logical pixels.
    pub fn glyph_size(&mut self, name: &str) -> Option<(f32, f32)> {
        self.art.glyph_size(name)
    }

    /// A small triangle or another glyph at its own size.
    pub fn sign(&mut self, name: &str, color: Color, place: Rect) {
        if let Some((width, _)) = self.art.glyph_size(name) {
            self.glyph(name, width, color, place);
        }
    }

    fn picture_in_middle(&mut self, picture: Arc<Picture>, place: Rect) {
        let size = crate::geometry::Size::new(picture.width as i32, picture.height as i32);
        self.picture(picture, place.centered(size));
    }

    /// A picture, stretched to this place.
    pub fn picture(&mut self, picture: Arc<Picture>, rect: Rect) {
        if !rect.is_empty() {
            self.ops.push(Op::Picture {
                picture: self.art.sized(&picture, rect.size()),
                rect,
                opacity: 1.0,
            });
        }
    }

    /// A filled shape. Its places are pixels of the window.
    pub fn shape(&mut self, path: BezPath, color: Color) {
        self.path(path, None, color);
    }

    /// A line of this many pixels along a path.
    pub fn stroke(&mut self, path: BezPath, width: f32, color: Color) {
        self.path(path, Some(width), color);
    }

    fn path(&mut self, path: BezPath, line: Option<f32>, color: Color) {
        let around = path.bounding_box();
        // A line can reach further at a corner than half its width.
        let more = f64::from(line.unwrap_or(0.0)) * 2.0 + 1.0;
        let bounds = Rect::from_edges(
            (around.x0 - more).floor() as i32,
            (around.y0 - more).floor() as i32,
            (around.x1 + more).ceil() as i32,
            (around.y1 + more).ceil() as i32,
        );
        self.ops.push(Op::Path {
            path: Arc::new(path),
            line,
            color,
            bounds,
        });
    }

    /// What was stamped so far, with its corner here.
    pub fn trail(&mut self, trail: &Trail, at: Point) {
        self.ops.push(Op::Trail {
            trail: trail.clone(),
            at,
        });
    }

    /// Sends [`Input::Again`](crate::Input::Again) before the next picture of the window, for what moves by itself. That is as
    /// often as the display shows one, and never while nobody can see the window. It is asked for anew with each picture.
    pub fn again(&mut self) {
        self.again = true;
    }

    /// Nothing this control draws shows outside of this place.
    pub fn clip(&mut self, place: Rect) {
        self.clip = self.clip.intersect(place);
    }

    /// Anything else.
    pub fn push(&mut self, op: Op) {
        self.ops.push(op);
    }

    /// The state for an icon here. If its name shows the selection (`dims`), it is tinted while selected.
    pub fn icon_state(&self, temporary: bool, dims: bool) -> IconState {
        IconState {
            temporary,
            light: if self.mood.disabled {
                Light::Off
            } else if dims && self.mood.selected && self.mood.active {
                Light::Selected
            } else {
                Light::default()
            },
        }
    }
}

/// The color of a name. On a selection, colors made for a light ground become light themselves.
pub(crate) fn tone(look: &Look, paint: Paint, mood: Mood) -> Color {
    let paint = match paint {
        Paint::Ink if mood.on_selection => Paint::SelectInk,
        Paint::Encrypted if mood.on_selection => Paint::SelectInk,
        Paint::InkSoft | Paint::InkHint | Paint::InkOff | Paint::Yes | Paint::Warn | Paint::No
            if mood.on_selection =>
        {
            Paint::SelectInkSoft
        }
        Paint::Ink | Paint::InkSoft if mood.disabled => Paint::InkOff,
        other => other,
    };
    look.color(paint)
}

/// Draws a box of the look, from the bottom up, without a ring for the focus. Also for window frames.
pub fn surface(surface: &Surface, rect: Rect, scale: f32, ops: &mut Vec<Op>) {
    if rect.is_empty() {
        return;
    }
    let line = px(1.0, scale);
    for shadow in surface.shadow.iter().rev() {
        let moved = rect.translate(
            (shadow.x * scale).round() as i32,
            (shadow.y * scale).round() as i32,
        );
        ops.push(if shadow.blur > 0.0 {
            Op::Shadow {
                rect: moved,
                blur: shadow.blur * scale,
                color: shadow.color,
            }
        } else {
            Op::Fill {
                rect: moved,
                color: shadow.color,
            }
        });
    }
    outer_lines(&surface.outer, rect, line, surface.radius * scale, ops);
    rings(surface, rect, scale, ops);

    let border = surface.border;
    let within = |sides: &Sides, rect: Rect| {
        let side = |color: Option<Color>| if color.is_some() { line } else { 0 };
        rect.inset_by(
            side(sides.left),
            side(sides.top),
            side(sides.right),
            side(sides.bottom),
        )
    };
    let inside = within(&border, rect);
    match &surface.fill {
        Fill::None => {}
        Fill::Solid(color) => {
            if color.a > 0 && !inside.is_empty() {
                ops.push(Op::Fill {
                    rect: inside,
                    color: *color,
                });
            }
        }
        fill => ops.push(Op::Shade {
            rect: inside,
            fill: fill.clone(),
        }),
    }
    if surface.pattern != Pattern::None && !inside.is_empty() {
        ops.push(Op::Tile {
            rect: inside,
            origin: inside.origin(),
            pattern: surface.pattern,
            scale,
        });
    }
    sides(&surface.inner, inside, line, ops);
    if !surface.core.is_none() {
        sides(&surface.core, rect.inset(line * 2), line, ops);
    }

    let same = [border.top, border.right, border.bottom, border.left]
        .iter()
        .all(|side| *side == border.top);
    if surface.radius > 0.0
        && same
        && let Some(color) = border.top
    {
        ops.push(Op::Outline {
            rect,
            width: line,
            radius: surface.radius * scale,
            color,
        });
    } else {
        sides(&border, rect, line, ops);
    }
    if let Some(line) = surface.dots.filter(|line| line.color.a > 0) {
        dots(line, rect, scale, ops);
    }
}

/// Every second pixel all around, beginning in the upper left corner.
fn dots(line: Dots, rect: Rect, scale: f32, ops: &mut Vec<Op>) {
    let (rect, one) = (
        rect.inset((line.inset * scale).round() as i32),
        px(1.0, scale),
    );
    if rect.is_empty() {
        return;
    }
    let across = Rect::new(rect.x, rect.y, rect.width, one);
    let down = Rect::new(rect.x, rect.y, one, rect.height);
    dotted(across, line.color, scale, ops);
    dotted(
        across.translate(0, rect.height - one),
        line.color,
        scale,
        ops,
    );
    dotted(down, line.color, scale, ops);
    dotted(down.translate(rect.width - one, 0), line.color, scale, ops);
}

fn dotted(line: Rect, color: Color, scale: f32, ops: &mut Vec<Op>) {
    if !line.is_empty() {
        ops.push(Op::Tile {
            rect: line,
            // The first square of a chessboard is empty, so it begins one earlier.
            origin: Point::new(line.x - px(1.0, scale), line.y),
            pattern: Pattern::Checks { size: 1.0, color },
            scale,
        });
    }
}

/// Lines along the sides, inside `rect`. Right and below win where they meet the others.
fn sides(sides: &Sides, rect: Rect, line: i32, ops: &mut Vec<Op>) {
    let mut add = |color: Option<Color>, rect: Rect| {
        if let Some(color) = color.filter(|color| color.a > 0)
            && !rect.is_empty()
        {
            ops.push(Op::Fill { rect, color });
        }
    };
    let taken = |color: Option<Color>| if color.is_some() { line } else { 0 };
    // No pixel is painted twice, so that see-through colors stay even.
    let (right, bottom) = (taken(sides.right), taken(sides.bottom));
    add(
        sides.right,
        Rect::from_edges(rect.right() - line, rect.y, rect.right(), rect.bottom()),
    );
    add(
        sides.bottom,
        Rect::from_edges(
            rect.x,
            rect.bottom() - line,
            rect.right() - right,
            rect.bottom(),
        ),
    );
    add(
        sides.top,
        Rect::from_edges(rect.x, rect.y, rect.right() - right, rect.y + line),
    );
    add(
        sides.left,
        Rect::from_edges(
            rect.x,
            rect.y + taken(sides.top),
            rect.x + line,
            rect.bottom() - bottom,
        ),
    );
}

/// The box once more, moved by one line up and left, and down and right, as far as it peeps out.
fn outer_lines(sides: &Sides, rect: Rect, line: i32, radius: f32, ops: &mut Vec<Op>) {
    let bend = (radius / 2.0).round() as i32;
    let mut add = |color: Option<Color>, rect: Rect| {
        if let Some(color) = color.filter(|color| color.a > 0)
            && !rect.is_empty()
        {
            ops.push(Op::Fill { rect, color });
        }
    };
    let both =
        |a: Option<Color>, b: Option<Color>| if a.is_some() && b.is_some() { line } else { 0 };
    let start = both(sides.top, sides.left);
    add(
        sides.top,
        Rect::from_edges(
            rect.x - start + bend,
            rect.y - line,
            rect.right() - start - bend,
            rect.y,
        ),
    );
    add(
        sides.left,
        Rect::from_edges(
            rect.x - line,
            rect.y + bend,
            rect.x,
            rect.bottom() - start - bend,
        ),
    );
    let end = both(sides.bottom, sides.right);
    add(
        sides.bottom,
        Rect::from_edges(
            rect.x + end + bend,
            rect.bottom(),
            rect.right() + end - bend,
            rect.bottom() + line,
        ),
    );
    add(
        sides.right,
        Rect::from_edges(
            rect.right(),
            rect.y + end + bend,
            rect.right() + line,
            rect.bottom() - bend,
        ),
    );
}

fn rings(surface: &Surface, rect: Rect, scale: f32, ops: &mut Vec<Op>) {
    for ring in &surface.ring {
        let width = px(ring.width, scale);
        let out = (ring.gap * scale).round() as i32 + width;
        let around = rect.inset(-out);
        if surface.radius > 0.0 {
            ops.push(Op::Outline {
                rect: around,
                width,
                radius: surface.radius * scale + out as f32,
                color: ring.color,
            });
        } else {
            sides(&Sides::all(ring.color), around, width, ops);
        }
    }
}

/// A number for a control that is the same in every picture and every run.
pub(crate) fn key_of(parts: impl Hash) -> u64 {
    // FNV-1a, because the standard hasher may change between versions of Rust.
    struct Fnv(u64);
    impl Hasher for Fnv {
        fn finish(&self) -> u64 {
            self.0
        }
        fn write(&mut self, bytes: &[u8]) {
            for byte in bytes {
                self.0 = (self.0 ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
            }
        }
    }
    let mut hasher = Fnv(0xcbf2_9ce4_8422_2325);
    parts.hash(&mut hasher);
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Color = Color::new(200, 0, 0, 255);
    const BLUE: Color = Color::new(0, 0, 200, 255);

    fn block(key: u64, rect: Rect, color: Color) -> Drawn {
        Drawn {
            key,
            clip: Rect::new(0, 0, 1000, 1000),
            ops: vec![Op::Fill { rect, color }],
        }
    }

    #[test]
    fn nothing_changed_nothing_to_draw() {
        let list = [
            block(1, Rect::new(0, 0, 10, 10), RED),
            block(2, Rect::new(5, 5, 10, 10), BLUE),
        ];
        assert!(difference(&list, &list).is_empty());
    }

    #[test]
    fn only_what_changed_is_drawn() {
        let from = [
            block(1, Rect::new(0, 0, 10, 10), RED),
            block(2, Rect::new(50, 50, 10, 10), RED),
        ];
        let mut to = from.clone();
        to[1] = block(2, Rect::new(50, 50, 10, 10), BLUE);
        assert_eq!(difference(&from, &to).rects(), &[Rect::new(50, 50, 10, 10)]);
    }

    #[test]
    fn a_bar_that_grows_draws_the_piece_that_was_added() {
        let from = [block(1, Rect::new(0, 0, 100, 10), RED)];
        let to = [block(1, Rect::new(0, 0, 103, 10), RED)];
        assert_eq!(difference(&from, &to).rects(), &[Rect::new(100, 0, 3, 10)]);
    }

    #[test]
    fn what_is_gone_and_what_is_new_is_drawn() {
        let from = [block(1, Rect::new(0, 0, 10, 10), RED)];
        let to = [block(2, Rect::new(100, 0, 10, 10), RED)];
        let region = difference(&from, &to);
        assert!(region.intersects(Rect::new(0, 0, 10, 10)));
        assert!(region.intersects(Rect::new(100, 0, 10, 10)));
    }

    #[test]
    fn a_new_order_is_drawn_where_it_matters() {
        let (a, b) = (
            block(1, Rect::new(0, 0, 10, 10), RED),
            block(2, Rect::new(5, 0, 10, 10), BLUE),
        );
        let region = difference(&[a.clone(), b.clone()], &[b, a]);
        assert!(
            region
                .rects()
                .iter()
                .any(|r| r.contains_rect(Rect::new(5, 0, 5, 10)))
        );
    }
}
