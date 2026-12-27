//! The controls with the picture: the paper, and the grips around it and around what is selected.
//!
//! The paper is drawn in tiles as they are on the screen. One is made again only if a tile of the picture below it is another
//! one, so a line across a photo costs as much as one across a note. The toolkit finds out in the same way what has changed in
//! the window.

use std::{collections::HashMap, ops::Range, sync::Arc};

use doma_toolkit::*;
use kurbo::BezPath;
use serde::{Deserialize, Serialize};

use crate::{
    image::{Image, SIDE, Tile},
    stroke::{Tip, outline},
};

/// What a person does on the paper. Places are pixels of the picture, with their parts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Act {
    Press {
        at: (f64, f64),
        /// With the other button, so with the other color.
        right: bool,
        count: u32,
        keys: Held,
    },
    Move {
        at: (f64, f64),
        keys: Held,
    },
    Release {
        at: (f64, f64),
        keys: Held,
    },
    /// The button is up, but nobody saw where.
    Lost,
    Leave,
    /// So many steps closer, or away, at this place of the picture.
    Zoom {
        steps: f64,
        at: (f64, f64),
    },
    /// A grip is pulled this far from where it was, in pixels of the picture.
    Pull {
        grip: Grip,
        by: (f64, f64),
        phase: Pull,
        keys: Held,
    },
    /// A key while text is written, as a shortcut says it, and what it types.
    Key {
        keys: String,
        types: Option<String>,
    },
    /// An input method has typed this.
    Commit(String),
    /// Files were dropped here: their addresses.
    Drop(Vec<String>),
}

/// Keys that change what a tool does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Held {
    pub shift: bool,
    pub ctrl: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Pull {
    Start,
    Move,
    End,
    Cancel,
}

/// Something that can be pulled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Grip {
    /// The right and the lower edge of the paper: which of them.
    Paper(bool, bool),
    /// An edge or a corner of what is selected: -1 is left and above, 1 right and below.
    Side(i8, i8),
    /// What is selected, as a whole.
    Selection,
}

/// Above and to the left of the paper there is this much room for the grips, in logical pixels.
pub const MARGIN: f32 = 6.0;
/// Below and to the right of it, where those stand that make it larger.
const AFTER: f32 = 10.0;
/// So large is a grip, and so large the part of it that shows.
const GRIP: f32 = 11.0;
const GRIP_SHOWS: f32 = 5.0;
/// The picture is drawn in pieces of this many pixels of the screen.
const PIECE: i32 = 128;

/// The same where the picture is made smaller. Then a piece has as much of the picture below it as at 100%, so that a thin line
/// doesn't cost a new average of everything around it.
fn piece_size(zoom: f64) -> i32 {
    match zoom < 1.0 {
        true => ((f64::from(PIECE) * zoom).round() as i32).max(24),
        false => PIECE,
    }
}

fn is_arrow(press: &KeyPress) -> bool {
    let arrow = matches!(press.key, Key::Left | Key::Right | Key::Up | Key::Down);
    arrow && !press.mods.is_command()
}

/// Whether a key does something in a text. The others are commands of the window.
fn is_for_text(press: &KeyPress) -> bool {
    match press.key {
        Key::Left | Key::Right | Key::Up | Key::Down | Key::Home | Key::End => true,
        Key::Backspace | Key::Delete => true,
        Key::Return => press.mods.is_none(),
        _ => press.text.is_some() && !press.mods.is_command(),
    }
}

/// How long something is on the screen, in physical pixels.
pub fn on_screen(length: i32, zoom: f64) -> i32 {
    ((f64::from(length) * zoom).round() as i32).max(1)
}

/// All the room around the paper, in physical pixels.
pub fn around(cx: &ViewCx) -> i32 {
    cx.px(MARGIN) + cx.px(AFTER)
}

/// The paper.
#[derive(Debug, Clone, PartialEq)]
pub struct Paper {
    pub image: Image,
    /// What was taken out of it and lies above it. It is drawn by itself, so moving it costs no more than showing it.
    pub above: Option<Above>,
    /// Pixels of the screen for each pixel of the picture. A whole number if it is more than 1.
    pub zoom: f64,
    pub grid: bool,
    /// The part that shows, in pixels of the screen from the corner of this control.
    pub part: (Range<i32>, Range<i32>),
    /// Another size that the paper would get.
    pub pulled: Option<(i32, i32)>,
    /// What is selected, or where text is written: from a corner to the other, in pixels of the picture.
    pub frame: Option<[f64; 4]>,
    /// The cursor in the text, and the parts of it that are selected.
    pub caret: Option<[f64; 4]>,
    pub marked: Vec<[f64; 4]>,
    /// What touches the paper shows below the pointer.
    pub tip: Option<(Tip, f64)>,
    pub cursor: Cursor,
    /// Keys are text now.
    pub writes: bool,
    /// Nobody will see this one, so it draws no picture. See [`ViewCx::is_trial`].
    pub trial: bool,
}

/// Something above the picture, and the place of its corner there.
#[derive(Debug, Clone, PartialEq)]
pub struct Above {
    pub image: Image,
    pub x: i32,
    pub y: i32,
}

/// Pixels of the picture that are neither white nor a color, because something shines through.
#[derive(Clone, Copy, PartialEq)]
struct Behind {
    light: [u8; 4],
    dark: [u8; 4],
    /// How large a square of the chessboard is.
    size: i32,
}

struct Piece {
    /// What was below it. They are kept, so no other tile can have their address.
    from: Vec<Arc<Tile>>,
    picture: Arc<Picture>,
}

/// What all pieces depend on: the zoom, the color of the grid, the size of everything and what shines through.
type MadeFor = (f64, Option<[u8; 4]>, (i32, i32), Option<Behind>);

#[derive(Default)]
struct Pieces {
    made_for: Option<MadeFor>,
    list: HashMap<(i32, i32), Piece>,
}

/// What the paper remembers.
#[derive(Default)]
struct Shown {
    paper: Pieces,
    above: Pieces,
    /// Where the pointer is, and whether a button is held.
    over: Option<Point>,
    held: bool,
}

/// Which pixels of the picture are below these of the screen.
fn below(zoom: f64, from: i32, to: i32, all: i32) -> Range<i32> {
    let start = (f64::from(from) / zoom).floor() as i32;
    let end = (f64::from(to) / zoom - 1e-9).ceil() as i32;
    start.clamp(0, all - 1)..end.clamp(1, all)
}

/// All tiles of the picture below a piece of the screen.
fn sources(image: &Image, zoom: f64, piece: Rect) -> Vec<Arc<Tile>> {
    let tiles = |range: Range<i32>| range.start as usize / SIDE..=(range.end as usize - 1) / SIDE;
    let across = tiles(below(zoom, piece.x, piece.right(), image.width()));
    let down = tiles(below(zoom, piece.y, piece.bottom(), image.height()));
    let row = |y| {
        across
            .clone()
            .filter_map(move |x| image.tile(x, y).cloned())
    };
    down.flat_map(row).collect()
}

/// Draws a piece of the screen.
pub(crate) fn draw_piece(
    image: &Image,
    zoom: f64,
    grid: Option<[u8; 4]>,
    piece: Rect,
) -> Vec<[u8; 4]> {
    if zoom >= 1.0 {
        larger(image, zoom as i32, grid, piece)
    } else {
        smaller(image, zoom, piece)
    }
}

fn multiplied([r, g, b, a]: [u8; 4]) -> [u8; 4] {
    if a == 255 {
        return [r, g, b, a];
    }
    let part = |own: u8| ((u32::from(own) * u32::from(a) + 127) / 255) as u8;
    [part(r), part(g), part(b), a]
}

fn larger(image: &Image, zoom: i32, grid: Option<[u8; 4]>, piece: Rect) -> Vec<[u8; 4]> {
    let mut pixels: Vec<[u8; 4]> = Vec::with_capacity((piece.width * piece.height) as usize);
    let (first, last) = (piece.x / zoom, (piece.right() - 1) / zoom);
    let mut y = piece.y;
    while y < piece.bottom() {
        let from = y / zoom;
        let row = image.flat(first, from, last - first + 1, 1);
        let start = pixels.len();
        for x in piece.x..piece.right() {
            pixels.push(multiplied(row.pixels[(x / zoom - first) as usize]));
        }
        if let Some(line) = grid {
            for x in (piece.x..piece.right()).filter(|x| x % zoom == zoom - 1) {
                pixels[start + (x - piece.x) as usize] = line;
            }
        }
        // The other rows of the same pixels.
        y += 1;
        while y < piece.bottom() && y / zoom == from {
            match grid {
                Some(line) if y % zoom == zoom - 1 => {
                    pixels.extend(std::iter::repeat_n(line, piece.width as usize));
                }
                _ => pixels.extend_from_within(start..start + piece.width as usize),
            }
            y += 1;
        }
    }
    pixels
}

/// Each pixel is the average of what is below it.
fn smaller(image: &Image, zoom: f64, piece: Rect) -> Vec<[u8; 4]> {
    let step = 1.0 / zoom;
    // Pixels of the picture, and how much of each belongs to a pixel of the screen, from 0 to 256.
    let shares = |at: i32, all: i32| -> (i32, Vec<u32>) {
        let from = f64::from(at) * step;
        let to = (f64::from(at + 1) * step).min(f64::from(all));
        let first = (from.floor() as i32).min(all - 1);
        let last = (((to - 1e-9).ceil() as i32) - 1).clamp(first, all - 1);
        let part = |x: i32| {
            let (left, right) = (from.max(f64::from(x)), to.min(f64::from(x + 1)));
            ((right - left).max(0.0) * 256.0).round() as u32
        };
        let mut parts: Vec<u32> = (first..=last).map(part).collect();
        if parts.iter().all(|part| *part == 0) {
            parts[0] = 1;
        }
        (first, parts)
    };
    let columns: Vec<_> = (piece.x..piece.right())
        .map(|x| shares(x, image.width()))
        .collect();
    let left = columns.first().map_or(0, |(first, _)| *first);
    let end = |(first, parts): &(i32, Vec<u32>)| first + parts.len() as i32;
    let width = (columns.last().map_or(1, end) - left) as usize;
    let mut pixels = Vec::with_capacity(columns.len() * piece.height as usize);
    let mut sums = vec![0u32; width * 4];
    let mut row = vec![[0; 4]; width];
    for y in piece.y..piece.bottom() {
        // First everything that is above each other, which the processor adds up many at a time.
        let (top, rows) = shares(y, image.height());
        sums.fill(0);
        for (y, high) in (top..).zip(&rows) {
            image.read(left, y, &mut row);
            if row.iter().fold(255, |all, pixel| all & pixel[3]) < 255 {
                row.iter_mut().for_each(|pixel| *pixel = multiplied(*pixel));
            }
            for (sum, own) in sums.iter_mut().zip(row.as_flattened()) {
                *sum += u32::from(*own) * high;
            }
        }
        let high: u32 = rows.iter().sum();
        for (first, parts) in &columns {
            let own = &sums.as_chunks::<4>().0[(first - left) as usize..][..parts.len()];
            let mut across = [0u64; 4];
            for (sums, wide) in own.iter().zip(parts) {
                for (sum, own) in across.iter_mut().zip(sums) {
                    *sum += u64::from(*own) * u64::from(*wide);
                }
            }
            let all = u64::from(high) * u64::from(parts.iter().sum::<u32>());
            pixels.push(across.map(|sum| ((sum + all / 2) / all) as u8));
        }
    }
    pixels
}

/// Lays see-through pixels on a chessboard, which nobody takes for a part of the picture.
fn on_chessboard(pixels: &mut [[u8; 4]], piece: Rect, behind: Behind) {
    for (row, y) in pixels.chunks_exact_mut(piece.width as usize).zip(piece.y..) {
        for (pixel, x) in row.iter_mut().zip(piece.x..) {
            if pixel[3] < 255 {
                let is_dark = (x / behind.size + y / behind.size) % 2 == 1;
                let ground = if is_dark { behind.dark } else { behind.light };
                let rest = 255 - u32::from(pixel[3]);
                for (own, ground) in pixel.iter_mut().zip(ground) {
                    *own =
                        (u32::from(*own) + (u32::from(ground) * rest + 127) / 255).min(255) as u8;
                }
            }
        }
    }
}

impl Pieces {
    /// All pieces that show in this part, with their places. Makes those that aren't there yet or look different now.
    fn follow(
        &mut self,
        image: &Image,
        zoom: f64,
        grid: Option<[u8; 4]>,
        behind: Option<Behind>,
        part: Rect,
    ) -> Vec<(Rect, Arc<Picture>)> {
        let size = (
            on_screen(image.width(), zoom),
            on_screen(image.height(), zoom),
        );
        let long = piece_size(zoom);
        let part = part.intersect(Rect::new(0, 0, size.0, size.1));
        if part.is_empty() {
            self.list.clear();
            return Vec::new();
        }
        let across = part.x / long..=(part.right() - 1) / long;
        let shown: Vec<_> = (part.y / long..=(part.bottom() - 1) / long)
            .flat_map(|y| across.clone().map(move |x| (x, y)))
            .collect();
        let made_for = (zoom, grid, size, behind);
        if self.made_for != Some(made_for) {
            self.list.clear();
            self.made_for = Some(made_for);
        }
        self.list.retain(|place, _| shown.contains(place));
        let mut wanted = Vec::new();
        for place in &shown {
            let piece = place_of(*place, long, size);
            let from = sources(image, zoom, piece);
            let same = self.list.get(place).is_some_and(|kept| {
                kept.from.len() == from.len()
                    && kept.from.iter().zip(&from).all(|(a, b)| Arc::ptr_eq(a, b))
            });
            if !same {
                wanted.push((*place, piece, from));
            }
        }
        let make = |(place, piece, from): ((i32, i32), Rect, Vec<Arc<Tile>>)| {
            let mut pixels = draw_piece(image, zoom, grid, piece);
            if let Some(behind) = behind {
                on_chessboard(&mut pixels, piece, behind);
            }
            let picture = Picture {
                width: piece.width as u32,
                height: piece.height as u32,
                pixels: pixels.into(),
            };
            let picture = Arc::new(picture);
            (place, Piece { from, picture })
        };
        // Many at once are a new picture or another zoom, and worth more than one processor.
        let tiles: usize = wanted.iter().map(|(_, _, from)| from.len()).sum();
        if tiles < 400 {
            self.list.extend(wanted.into_iter().map(make));
            wanted = Vec::new();
        }
        let each = wanted.len().div_ceil(4);
        let mut groups = Vec::new();
        while !wanted.is_empty() {
            groups.push(wanted.split_off(wanted.len().saturating_sub(each)));
        }
        std::thread::scope(|scope| {
            let make = &make;
            let work: Vec<_> = groups
                .into_iter()
                .map(|group| scope.spawn(move || group.into_iter().map(make).collect::<Vec<_>>()))
                .collect();
            for done in work {
                self.list.extend(done.join().into_iter().flatten());
            }
        });
        let place = |place: &(i32, i32)| {
            let picture = self.list.get(place)?.picture.clone();
            Some((place_of(*place, long, size), picture))
        };
        shown.iter().filter_map(place).collect()
    }
}

fn place_of((across, down): (i32, i32), long: i32, size: (i32, i32)) -> Rect {
    let whole = Rect::new(0, 0, size.0, size.1);
    Rect::new(across * long, down * long, long, long).intersect(whole)
}

impl Paper {
    fn size(&self) -> (i32, i32) {
        (
            on_screen(self.image.width(), self.zoom),
            on_screen(self.image.height(), self.zoom),
        )
    }

    /// The control with the paper on it.
    pub fn view(self, cx: &ViewCx, grips: impl IntoIterator<Item = View>) -> View {
        let logical = |px: i32| px as f32 / cx.scale();
        let (width, height) = self.pulled.map_or(self.size(), |(width, height)| {
            let own = self.size();
            (
                own.0.max(on_screen(width, self.zoom)),
                own.1.max(on_screen(height, self.zoom)),
            )
        });
        let margin = around(cx);
        View::of("paint.canvas", Kit::Canvas, self)
            .name("Picture")
            .size(logical(width + margin), logical(height + margin))
            .rigid()
            .children(grips)
    }

    fn at(&self, at: Point, cx: &InputCx) -> (f64, f64) {
        let margin = cx.px(MARGIN);
        let place = |at: i32| (f64::from(at - margin) + 0.5) / self.zoom;
        (place(at.x), place(at.y))
    }

    fn rect(&self, [x0, y0, x1, y1]: [f64; 4], corner: Point) -> Rect {
        let px = |at: f64| (at * self.zoom).round() as i32;
        Rect::from_edges(px(x0), px(y0), px(x1), px(y1)).translate(corner.x, corner.y)
    }
}

/// A line of dashes that shows on every ground.
fn dashed(cx: &mut DrawCx, rect: Rect) {
    let (light, dark) = (cx.color(Paint::Doc), cx.color(Paint::Ink));
    let one = cx.px(1.0);
    for side in [
        Rect::new(rect.x, rect.y, rect.width, one),
        Rect::new(rect.x, rect.bottom() - one, rect.width, one),
        Rect::new(rect.x, rect.y, one, rect.height),
        Rect::new(rect.right() - one, rect.y, one, rect.height),
    ] {
        cx.fill(side, light);
        let (across, long) = (side.width > side.height, side.width.max(side.height));
        let dash = one * 4;
        for at in (0..long).step_by(dash as usize * 2) {
            let rest = dash.min(long - at);
            let piece = match across {
                true => Rect::new(side.x + at, side.y, rest, one),
                false => Rect::new(side.x, side.y + at, one, rest),
            };
            cx.fill(piece, dark);
        }
    }
}

impl Control for Paper {
    fn draw(&self, cx: &mut DrawCx) {
        let margin = cx.px(MARGIN);
        let corner = cx.rect().origin().offset(margin, margin);
        let size = self.size();
        let behind = Behind {
            light: cx.color(Paint::Doc).to_array(),
            dark: cx.color(Paint::Face).to_array(),
            size: cx.px(8.0),
        };
        if self.trial {
            cx.fill(
                Rect::new(corner.x, corner.y, size.0, size.1),
                cx.look.color(Paint::Doc),
            );
            return;
        }
        let grid = self.grid.then(|| cx.color(Paint::Shadow).to_array());
        let part = Rect::from_edges(
            self.part.0.start,
            self.part.1.start,
            self.part.0.end,
            self.part.1.end,
        );
        let part = part.translate(-margin, -margin);
        let kept = cx.state::<Shown>();
        let over = kept.over.filter(|_| !kept.held || self.tip.is_some());
        let mut pieces = kept
            .paper
            .follow(&self.image, self.zoom, grid, Some(behind), part);
        match &self.above {
            Some(above) => {
                let at = |at: i32| (f64::from(at) * self.zoom).round() as i32;
                let (x, y) = (at(above.x), at(above.y));
                let part = part.translate(-x, -y);
                let above = kept.above.follow(&above.image, self.zoom, grid, None, part);
                let moved = |(rect, picture): (Rect, _)| (rect.translate(x, y), picture);
                pieces.extend(above.into_iter().map(moved));
            }
            None => kept.above.list.clear(),
        }
        for (rect, picture) in pieces {
            cx.push(Op::Picture {
                picture,
                rect: rect.translate(corner.x, corner.y),
                opacity: 1.0,
            });
        }
        cx.clip(cx.rect());
        if self.above.is_some() {
            // What reaches out of the paper isn't in the picture.
            let (all, ground) = (cx.rect(), cx.color(Paint::Shadow));
            let (right, bottom) = (corner.x + size.0, corner.y + size.1);
            for beside in [
                Rect::from_edges(all.x, all.y, all.right(), corner.y),
                Rect::from_edges(all.x, bottom, all.right(), all.bottom()),
                Rect::from_edges(all.x, corner.y, corner.x, bottom),
                Rect::from_edges(right, corner.y, all.right(), bottom),
            ] {
                cx.fill(beside, ground);
            }
        }
        for part in &self.marked {
            let mut color = cx.color(Paint::Select);
            color.a = 96;
            cx.fill(self.rect(*part, corner), color);
        }
        if let Some(frame) = self.frame {
            let rect = self.rect(frame, corner);
            dashed(cx, rect);
        }
        if let Some(caret) = self.caret {
            let mut rect = self.rect(caret, corner);
            rect.width = cx.px(1.0).max(rect.width);
            // It can be seen on black, too.
            let around = rect.inset(-cx.px(1.0));
            cx.fill(around, cx.look.color(Paint::Doc));
            cx.fill(rect, cx.look.color(Paint::Ink));
        }
        if let Some((width, height)) = self.pulled {
            let size = (on_screen(width, self.zoom), on_screen(height, self.zoom));
            dashed(cx, Rect::new(corner.x, corner.y, size.0, size.1));
        }
        // A brush of a few pixels is hidden below the pointer anyway.
        if let (Some(over), Some((tip, size))) = (over, self.tip)
            && size * self.zoom >= 6.0
        {
            let place = |at: i32| (f64::from(at - margin) + 0.5) / self.zoom;
            let middle = kurbo::Point::new(place(over.x), place(over.y));
            let on_window = |at: kurbo::Point| {
                let place = |at: f64, corner: i32| (at * self.zoom).round() + f64::from(corner);
                (place(at.x, corner.x) + 0.5, place(at.y, corner.y) + 0.5)
            };
            let mut path = BezPath::new();
            for (at, edge) in outline(tip, size, middle).into_iter().enumerate() {
                match at {
                    0 => path.move_to(on_window(edge)),
                    _ => path.line_to(on_window(edge)),
                }
            }
            path.close_path();
            let one = cx.px(1.0) as f32;
            let (light, dark) = (cx.color(Paint::Doc), cx.color(Paint::Ink));
            cx.stroke(path.clone(), one * 3.0, light);
            cx.stroke(path, one, dark);
        }
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        let keys = Held {
            shift: cx.mods().shift,
            ctrl: cx.mods().ctrl,
        };
        let act = match input {
            Input::Press {
                button: button @ (MouseButton::Left | MouseButton::Right),
                at,
                count,
            } => {
                cx.state::<Shown>().held = true;
                Act::Press {
                    at: self.at(*at, cx),
                    right: *button == MouseButton::Right,
                    count: *count,
                    keys,
                }
            }
            Input::Move { at } => {
                cx.state::<Shown>().over = Some(*at);
                let at = self.at(*at, cx);
                Act::Move { at, keys }
            }
            Input::Release { at, .. } => {
                cx.state::<Shown>().held = false;
                let at = self.at(*at, cx);
                Act::Release { at, keys }
            }
            Input::Lost => {
                cx.state::<Shown>().held = false;
                Act::Lost
            }
            Input::Leave => {
                cx.state::<Shown>().over = None;
                Act::Leave
            }
            Input::Wheel { dy, at, .. } if keys.ctrl => {
                // A notch of the wheel is one step. Two fingers go there in small parts.
                let notch = f64::from(cx.look().size.row * cx.scale()) * 3.0;
                Act::Zoom {
                    steps: -f64::from(*dy) / notch,
                    at: self.at(*at, cx),
                }
            }
            Input::Commit { text, .. } if self.writes => Act::Commit(text.clone()),
            // Before the menus, where `Delete` means what is selected, and before the view around it, which would scroll.
            Input::Key(press)
                if self.writes && is_for_text(press) || self.frame.is_some() && is_arrow(press) =>
            {
                let (key, mods) = (press.key, press.mods);
                Act::Key {
                    keys: Shortcut { mods, key }.to_string(),
                    types: press.text.clone(),
                }
            }
            Input::DragOver { kinds, .. } => {
                let is_file = kinds.iter().any(|kind| kind == FILES);
                if is_file {
                    cx.accept(FILES);
                }
                return is_file;
            }
            Input::Drop { data, .. } => {
                let text = String::from_utf8_lossy(data);
                Act::Drop(text.lines().map(|line| line.trim().to_string()).collect())
            }
            Input::Focus if self.writes => {
                cx.text_area(Some(TextArea::default()));
                return true;
            }
            Input::Blur => {
                cx.text_area(None);
                return true;
            }
            _ => return false,
        };
        tell(cx, act);
        true
    }

    fn focusable(&self) -> bool {
        true
    }

    fn has_focus_ring(&self) -> bool {
        false
    }

    fn cursor(&self) -> Cursor {
        self.cursor
    }

    /// `act` with one of [`Act`] as JSON, for tests.
    fn actions(&self) -> &'static [&'static str] {
        &["act"]
    }

    fn act(&self, action: &str, value: Option<&str>, cx: &mut InputCx) -> Result<(), Refusal> {
        let act = value.and_then(|value| serde_json::from_str::<Act>(value).ok());
        match (action, act) {
            ("act", Some(act)) => {
                tell(cx, act);
                Ok(())
            }
            _ => Err(Refusal::unsupported(action)),
        }
    }
}

fn tell(cx: &mut InputCx, act: Act) {
    match serde_json::to_value(act) {
        Ok(act) => cx.tell_for("paint.canvas", What::Custom(act)),
        Err(error) => tracing::error!("A movement got lost: {error}"),
    }
}

/// Something to pull at, over the paper.
#[derive(Debug, Clone, PartialEq)]
struct Handle {
    grip: Grip,
    zoom: f64,
    /// Which place of the picture is in its upper left corner.
    from: (f64, f64),
}

/// Where a pull began, in pixels of the window.
#[derive(Default)]
struct Pulled(Option<Point>);

impl Control for Handle {
    fn draw(&self, cx: &mut DrawCx) {
        if self.grip == Grip::Selection {
            return;
        }
        let shows = cx.px(GRIP_SHOWS);
        let place = cx.rect().centered(Size::new(shows, shows));
        let (light, dark) = (cx.color(Paint::Doc), cx.color(Paint::Select));
        cx.fill(place, light);
        cx.fill(place.inset(cx.px(1.0)), dark);
    }

    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        let corner = cx.rect().origin();
        let held = Held {
            shift: cx.mods().shift,
            ctrl: cx.mods().ctrl,
        };
        let on_window = |at: &Point| at.offset(corner.x, corner.y);
        let (at, phase) = match input {
            Input::Press {
                button: MouseButton::Left,
                at,
                ..
            } => {
                cx.state::<Pulled>().0 = Some(on_window(at));
                (Some(on_window(at)), Pull::Start)
            }
            Input::Move { at } => (Some(on_window(at)), Pull::Move),
            Input::Release { at, .. } => (Some(on_window(at)), Pull::End),
            Input::Lost => (None, Pull::Cancel),
            Input::Wheel { .. } => return false,
            _ => return false,
        };
        let Some(from) = cx.state::<Pulled>().0 else {
            if let Input::Move { at } = input {
                // Nothing is pulled, but where the pointer is still shows.
                let place = |at: i32, from: f64| from + (f64::from(at) + 0.5) / self.zoom;
                let at = (place(at.x, self.from.0), place(at.y, self.from.1));
                tell(cx, Act::Move { at, keys: held });
            }
            return false;
        };
        if matches!(phase, Pull::End | Pull::Cancel) {
            cx.state::<Pulled>().0 = None;
        }
        let at = at.unwrap_or(from);
        let by = |to: i32, from: i32| f64::from(to - from) / self.zoom;
        tell(
            cx,
            Act::Pull {
                grip: self.grip,
                by: (by(at.x, from.x), by(at.y, from.y)),
                phase,
                keys: held,
            },
        );
        true
    }

    fn interactive(&self) -> bool {
        true
    }

    fn cursor(&self) -> Cursor {
        match self.grip {
            Grip::Selection => Cursor::Move,
            Grip::Paper(true, false) | Grip::Side(_, 0) => Cursor::ResizeColumn,
            Grip::Paper(false, _) | Grip::Side(0, _) => Cursor::ResizeRow,
            Grip::Paper(true, true) => Cursor::ResizeDown,
            Grip::Side(across, down) if across == down => Cursor::ResizeDown,
            Grip::Side(..) => Cursor::ResizeUp,
        }
    }
}

/// The three grips that make the paper larger or smaller.
pub fn paper_grips(image: &Image, zoom: f64, cx: &ViewCx) -> Vec<View> {
    let (width, height) = (f64::from(image.width()), f64::from(image.height()));
    [(true, false), (false, true), (true, true)]
        .map(|(right, below)| {
            let along = |is_there: bool, all: f64| if is_there { all } else { all / 2.0 };
            let id = match (right, below) {
                (true, false) => "paint.wider",
                (false, _) => "paint.higher",
                _ => "paint.larger",
            };
            let at = (along(right, width), along(below, height));
            // Just outside, so that the last pixels can be drawn on.
            let out = |is_there: bool| if is_there { GRIP / 2.0 - 2.0 } else { 0.0 };
            grip(
                id,
                Grip::Paper(right, below),
                at,
                zoom,
                cx,
                (out(right), out(below)),
            )
        })
        .into()
}

/// The eight around what is selected, and what is selected.
pub fn selection_grips(frame: [f64; 4], zoom: f64, cx: &ViewCx) -> Vec<View> {
    let [x0, y0, x1, y1] = frame;
    let logical = |px: f64| (px * zoom).round() as f32 / cx.scale();
    let margin = cx.px(MARGIN) as f32 / cx.scale();
    let inside = Handle {
        grip: Grip::Selection,
        zoom,
        from: (x0, y0),
    };
    let inside = View::of("paint.selection", Kit::Group, inside)
        .name("Selection")
        .at(logical(x0) + margin, logical(y0) + margin)
        .size(logical(x1) - logical(x0), logical(y1) - logical(y0))
        .with_menu();
    let mut all = vec![inside];
    for down in -1..=1 {
        for across in -1..=1 {
            if (across, down) == (0, 0) {
                continue;
            }
            let along =
                |side: i8, from: f64, to: f64| from + (to - from) * f64::from(side + 1) / 2.0;
            let at = (along(across, x0, x1), along(down, y0, y1));
            let id = format!("paint.selection.{}", (down + 1) * 3 + across + 1);
            all.push(grip(id, Grip::Side(across, down), at, zoom, cx, (0.0, 0.0)));
        }
    }
    all
}

fn grip(
    id: impl Into<String>,
    grip: Grip,
    at: (f64, f64),
    zoom: f64,
    cx: &ViewCx,
    out: (f32, f32),
) -> View {
    let margin = cx.px(MARGIN) as f32;
    let place =
        |at: f64, out: f32| ((at * zoom).round() as f32 + margin) / cx.scale() - GRIP / 2.0 + out;
    let half = f64::from(cx.px(GRIP)) / 2.0 / zoom;
    let from = (at.0 - half, at.1 - half);
    View::of(id, Kit::Splitter, Handle { grip, zoom, from })
        .name("Size")
        .at(place(at.0, out.0), place(at.1, out.1))
        .size(GRIP, GRIP)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::Flat;

    const RED: [u8; 4] = [255, 0, 0, 255];
    const WHITE: [u8; 4] = [255; 4];

    #[test]
    fn a_smaller_picture_has_the_average_of_what_is_below() {
        // Every second column is black.
        let one = |at: i32| if at % 2 == 0 { [0, 0, 0, 255] } else { WHITE };
        let flat = Flat {
            width: 200,
            height: 100,
            pixels: (0..200 * 100).map(|at| one(at % 200)).collect(),
        };
        let image = Image::from_flat(&flat);
        let half = draw_piece(&image, 0.5, None, Rect::new(0, 0, 100, 50));
        assert!(half.iter().all(|pixel| *pixel == [128, 128, 128, 255]));
        let odd = draw_piece(&image, 0.4, None, Rect::new(10, 10, 30, 20));
        assert_eq!(odd.len(), 600);
        assert!(
            odd.iter()
                .all(|pixel| pixel[0].abs_diff(128) < 60 && pixel[3] == 255)
        );
    }

    #[test]
    fn pieces_beside_each_other_are_the_same_as_one() {
        let mut image = Image::plain(700, 300, WHITE);
        for at in 0..60 {
            image.fill(at * 13, at * 5, 9, 40, [at as u8 * 4, 90, 200, 255]);
        }
        for zoom in [0.37, 0.65, 1.0, 3.0] {
            let all = draw_piece(&image, zoom, None, Rect::new(0, 0, 100, 60));
            let part = draw_piece(&image, zoom, None, Rect::new(40, 20, 60, 40));
            for (row, y) in part.as_chunks::<60>().0.iter().zip(20..) {
                assert_eq!(row[..], all[y * 100 + 40..][..60], "row {y} at {zoom}");
            }
        }
    }

    #[test]
    fn a_larger_picture_has_whole_squares_and_lines_between_them() {
        let mut image = Image::plain(10, 10, WHITE);
        image.set(1, 1, RED);
        let plain = draw_piece(&image, 4.0, None, Rect::new(0, 0, 12, 12));
        assert_eq!(plain.iter().filter(|p| **p == RED).count(), 16);
        let line = [1, 2, 3, 255];
        let grid = draw_piece(&image, 4.0, Some(line), Rect::new(0, 0, 12, 12));
        assert_eq!(grid.iter().filter(|p| **p == RED).count(), 9);
        assert_eq!(grid.iter().filter(|p| **p == line).count(), 144 - 81);
    }
}
