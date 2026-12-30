//! One window with a picture: what its tools do.

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    sync::Arc,
};

use doma_toolkit::{KeyPress, Point as Place, Shortcut, Size};
use kurbo::Point;

use crate::{
    canvas::{Above, Act, Grip, Held, Pull},
    dialogs::Dialog,
    doc::{Document, Selection, inverted},
    drafts::About,
    files::Form as Kind,
    fill::fill,
    image::{Flat, Image, Pixel, Turn, is_possible},
    shapes::{Form, aligned, even},
    stroke::{Spray, Stroke},
    tools::{Mark, Tool, Tools, WHITE, ZOOMS},
    writing::{How, Writer, Writing},
};

/// How large a new picture is: as large as there is room for in a new window at 100%.
pub const NEW: (i32, i32) = (870, 480);

/// So far that it certainly is there.
const TO_THE_CORNER: Place = Place::new(-10_000_000, -10_000_000);

/// What the hand is doing at the moment.
enum Doing {
    Nothing,
    Stroke {
        stroke: Stroke,
        from: Point,
        /// With `Shift`: whether it goes across, as soon as that is clear.
        across: Option<bool>,
    },
    Spray {
        can: Spray,
        at: Point,
    },
    /// A line or a box is pulled from one place to another.
    Form {
        from: Point,
        to: Point,
        colors: [Pixel; 2],
    },
    /// The line of a curve is there. `pulled` says which of its two bends, and whether the hand is on it.
    Curve {
        places: [Point; 4],
        bend: usize,
        held: bool,
        colors: [Pixel; 2],
    },
    Polygon {
        corners: Vec<Point>,
        /// Where the next corner would be.
        next: Option<Point>,
        colors: [Pixel; 2],
    },
    Select {
        from: Point,
        to: Point,
        way: Vec<Point>,
    },
    /// What is selected is moved, from this place.
    Carry {
        x: i32,
        y: i32,
    },
    /// It gets another place and size, from these to those. Only the frame follows the hand, because all pixels of a large
    /// part would take too long for that.
    Stretch {
        from: [i32; 4],
        to: [i32; 4],
    },
    /// The paper gets another size.
    Paper {
        size: (i32, i32),
    },
    /// The box for a text is pulled.
    Frame {
        from: Point,
        to: Point,
    },
    Write {
        writing: Writing,
        /// The hand selects a part of it.
        held: bool,
    },
}

/// What happens after the question whether to save.
#[derive(Debug, Clone, PartialEq)]
pub enum Next {
    Close,
    New,
    Open,
}

type Layer = (Arc<Flat>, Option<Pixel>, Image);

pub struct Sheet {
    /// The window.
    pub key: String,
    pub file: Option<PathBuf>,
    pub kind: Kind,
    pub doc: Document,
    /// `None` shows all of the picture, and never larger than it is.
    pub zoom: Option<f64>,
    /// How large it shows at the moment.
    pub zoom_now: Cell<f64>,
    /// About where it is scrolled to, and how much shows.
    pub scrolled: Cell<Place>,
    pub port: Cell<Size>,
    /// Where the pointer is.
    pub over: Option<(i32, i32)>,
    pub dialog: Option<Dialog>,
    /// Something takes a while: what.
    pub busy: Option<&'static str>,
    /// It is a picture of the screen, on which something will be marked.
    pub marks: bool,
    doing: Doing,
    /// Counts the times somebody has begun to spray.
    pub sprays: u64,
    writer: RefCell<Option<Writer>>,
    shown: RefCell<Option<Image>>,
    /// What lies above the picture, ready to be drawn: made for this, with this color see-through.
    above: RefCell<Option<Layer>>,
    /// How far to scroll after this.
    pub scroll_by: Option<Place>,
    /// Steps closer that aren't a whole one yet.
    steps: f64,
}

fn pixel(at: Point) -> (i32, i32) {
    (at.x.floor() as i32, at.y.floor() as i32)
}

impl Sheet {
    pub fn new(key: String) -> Sheet {
        Sheet {
            key,
            file: None,
            kind: Kind::Png,
            doc: Document::new(Image::plain(NEW.0, NEW.1, WHITE)),
            zoom: Some(1.0),
            zoom_now: Cell::new(1.0),
            scrolled: Cell::default(),
            port: Cell::new(Size::ZERO),
            over: None,
            dialog: None,
            busy: None,
            marks: false,
            doing: Doing::Nothing,
            sprays: 0,
            writer: RefCell::new(None),
            shown: RefCell::new(None),
            above: RefCell::new(None),
            scroll_by: None,
            steps: 0.0,
        }
    }

    /// Shows this picture from now on, as if it had just been opened.
    pub fn show(&mut self, image: Image, file: Option<PathBuf>, kind: Kind) {
        self.doc = Document::new(image);
        self.file = file;
        self.kind = kind;
        self.zoom = None;
        self.doing = Doing::Nothing;
        self.scroll_by = Some(TO_THE_CORNER);
        self.changed();
    }

    /// For its draft.
    pub fn about(&self) -> About {
        About {
            file: self.file.clone(),
            zoom: self.zoom,
        }
    }

    pub fn name(&self) -> String {
        let name = self.file.as_deref().map(crate::outside::called);
        name.unwrap_or_else(|| "Untitled".into())
    }

    /// Something looks different now.
    pub fn changed(&mut self) {
        self.shown.replace(None);
    }

    /// Whether something would be lost with this window, also a text that isn't finished.
    pub fn is_changed(&self) -> bool {
        self.doc.is_changed() || self.writing().is_some_and(|writing| !writing.is_empty())
    }

    fn without(tools: &Tools) -> Option<Pixel> {
        (!tools.covers).then_some(tools.colors[1])
    }

    /// What is saved, copied as a whole and drawn on: the picture with everything that lies above it.
    pub fn whole(&self, tools: &Tools) -> Image {
        self.doc.whole(Sheet::without(tools))
    }

    /// What was taken out of the picture and lies above it.
    pub fn above(&self, tools: &Tools) -> Option<Above> {
        let mut kept = self.above.borrow_mut();
        let selection = self.doc.selection();
        let Some((selection, flat)) = selection.and_then(|own| Some((own, own.lifted()?))) else {
            *kept = None;
            return None;
        };
        let without = Sheet::without(tools);
        let same = |(of, color, _): &&(Arc<Flat>, _, _)| Arc::ptr_eq(of, flat) && *color == without;
        let image = match kept.as_ref().filter(same) {
            Some((_, _, image)) => image.clone(),
            None => {
                let mut image = Image::from_flat(flat);
                if let Some(color) = without {
                    image.each(|pixel| {
                        if *pixel == color {
                            *pixel = [0; 4];
                        }
                    });
                }
                *kept = Some((flat.clone(), without, image.clone()));
                image
            }
        };
        let (x, y) = (selection.x, selection.y);
        Some(Above { image, x, y })
    }

    /// The picture as it shows, with what the hand is just drawing, and without what lies [above](Sheet::above) it.
    pub fn shown(&self, tools: &Tools) -> Image {
        if let Some(shown) = &*self.shown.borrow() {
            return shown.clone();
        }
        let mut image = self.doc.image().clone();
        match &self.doing {
            Doing::Stroke { stroke, .. } => image = stroke.with_end(&image),
            Doing::Write { writing, .. } => {
                if let Some(flat) = self.written(writing, tools) {
                    image.lay(&flat, writing.x, writing.y, None);
                }
            }
            Doing::Select { way, .. } if way.len() > 1 => {
                let line = (1.0 / self.zoom_now.get()).ceil().max(1.0);
                let way = Form::Polygon(way.clone(), false);
                way.draw(line, Default::default(), [0, 0, 0, 255], WHITE, &mut image);
            }
            _ => {
                if let Some((form, colors)) = self.form(tools) {
                    let line = f64::from(tools.line);
                    form.draw(line, tools.filling, colors[0], colors[1], &mut image);
                }
            }
        }
        self.shown.replace(Some(image.clone()));
        image
    }

    /// The shape that isn't finished.
    fn form(&self, tools: &Tools) -> Option<(Form, [Pixel; 2])> {
        Some(match &self.doing {
            Doing::Form { from, to, colors } => (Sheet::pulled(tools.tool, *from, *to), *colors),
            Doing::Curve { places, colors, .. } => (Form::Curve(*places), *colors),
            Doing::Polygon {
                corners,
                next,
                colors,
            } => {
                let all = corners.iter().chain(next).copied().collect();
                (Form::Polygon(all, false), *colors)
            }
            _ => return None,
        })
    }

    fn pulled(tool: Tool, from: Point, to: Point) -> Form {
        match tool {
            Tool::Box => Form::Box(from, to),
            Tool::Rounded => Form::Rounded(from, to),
            Tool::Ellipse => Form::Ellipse(from, to),
            _ => Form::Line(from, to),
        }
    }

    /// What is selected or pulled open, in pixels of the picture.
    pub fn frame(&self, tools: &Tools) -> Option<[f64; 4]> {
        match &self.doing {
            Doing::Select { from, to, way } if way.is_empty() => {
                let [x0, y0, x1, y1] = self.boxed(*from, *to);
                (x1 - x0 > 1 || y1 - y0 > 1).then_some([x0, y0, x1, y1].map(f64::from))
            }
            Doing::Frame { from, to } => Some([
                from.x.min(to.x),
                from.y.min(to.y),
                from.x.max(to.x),
                from.y.max(to.y),
            ]),
            Doing::Write { writing, .. } => {
                let how = self.how(tools);
                let high = self.with_writer(|writer| writing.grown(how, writer));
                let high = high.unwrap_or(writing.height);
                let (x, y) = (writing.x, writing.y);
                Some([x, y, x + writing.width, y + high].map(f64::from))
            }
            Doing::Stretch { to, .. } => {
                let [x, y, width, height] = *to;
                Some([x, y, x + width, y + height].map(f64::from))
            }
            _ => self.doc.selection().map(Selection::frame),
        }
    }

    /// From the first to the last pixel of a box, as far as it is on the picture.
    fn boxed(&self, from: Point, to: Point) -> [i32; 4] {
        let (a, b) = (pixel(from), pixel(to));
        let image = self.doc.image();
        let side =
            |a: i32, b: i32, all: i32| (a.min(b).clamp(0, all), (a.max(b) + 1).clamp(0, all));
        let (x0, x1) = side(a.0, b.0, image.width());
        let (y0, y1) = side(a.1, b.1, image.height());
        [x0, y0, x1, y1]
    }

    /// Whether what is selected can be pulled now.
    pub fn has_grips(&self) -> bool {
        matches!(
            self.doing,
            Doing::Nothing | Doing::Carry { .. } | Doing::Stretch { .. }
        ) && self.doc.selection().is_some()
    }

    pub fn paper_pulled(&self) -> Option<(i32, i32)> {
        match self.doing {
            Doing::Paper { size } => Some(size),
            _ => None,
        }
    }

    /// The size of what the hand is pulling open, for the status bar.
    pub fn pulled_size(&self) -> Option<(i32, i32)> {
        match &self.doing {
            Doing::Form { from, to, .. }
            | Doing::Select { from, to, .. }
            | Doing::Frame { from, to } => {
                let (a, b) = (pixel(*from), pixel(*to));
                Some(((a.0 - b.0).abs() + 1, (a.1 - b.1).abs() + 1))
            }
            Doing::Paper { size } => Some(*size),
            Doing::Stretch { to, .. } => Some((to[2], to[3])),
            _ => {
                let selection = self.doc.selection()?;
                Some((selection.width, selection.height))
            }
        }
    }

    // --- Writing

    fn how(&self, tools: &Tools) -> How {
        How {
            size: tools.letters,
            bold: tools.bold,
            color: tools.colors[0],
            ground: tools.text_covers.then_some(tools.colors[1]),
        }
    }

    fn with_writer<T>(&self, work: impl FnOnce(&mut Writer) -> T) -> Option<T> {
        let mut writer = self.writer.borrow_mut();
        if writer.is_none() {
            *writer = Writer::new();
        }
        writer.as_mut().map(work)
    }

    pub fn writing(&self) -> Option<&Writing> {
        match &self.doing {
            Doing::Write { writing, .. } => Some(writing),
            _ => None,
        }
    }

    fn written(&self, writing: &Writing, tools: &Tools) -> Option<Flat> {
        let how = self.how(tools);
        self.with_writer(|writer| writing.draw(how, writer))
    }

    /// The cursor in the text, and what is selected of it.
    pub fn marks_in_text(&self, tools: &Tools) -> Option<([f64; 4], Vec<[f64; 4]>)> {
        let (writing, how) = (self.writing()?, self.how(tools));
        self.with_writer(|writer| writing.marks(how, writer))
    }

    fn write(
        &mut self,
        tools: &Tools,
        work: impl FnOnce(&mut Writing, How, &mut Writer) -> bool,
    ) -> bool {
        let how = self.how(tools);
        let mut writer = self.writer.take().or_else(Writer::new);
        let done = match (&mut self.doing, &mut writer) {
            (Doing::Write { writing, .. }, Some(writer)) => work(writing, how, writer),
            _ => false,
        };
        self.writer.replace(writer);
        self.changed();
        done
    }

    /// Types something, or puts it in from the clipboard.
    pub fn type_text(&mut self, text: &str, tools: &Tools) -> bool {
        self.write(tools, |writing, how, writer| {
            writing.insert(text, how, writer);
            true
        })
    }

    /// Does what this key means here. False if it means nothing.
    pub fn key(&mut self, press: &KeyPress, tools: &Tools) -> bool {
        if self.writing().is_some() {
            return self.write(tools, |writing, how, writer| {
                writing.key(press, how, writer)
            });
        }
        use doma_toolkit::Key::{Down, Left, Right, Up};
        let far = if press.mods.shift { 10 } else { 1 };
        let (dx, dy) = match press.key {
            Left => (-far, 0),
            Right => (far, 0),
            Up => (0, -far),
            Down => (0, far),
            _ => return false,
        };
        let Some(selection) = self.doc.selection() else {
            return false;
        };
        if press.mods.is_command() {
            return false;
        }
        let (x, y, lifted) = (selection.x + dx, selection.y + dy, selection.is_lifted());
        if !lifted {
            self.doc.step();
            self.doc.lift(tools.colors[1], false);
        }
        self.doc.move_to(x, y);
        self.changed();
        true
    }

    // --- Finishing and giving up

    /// Finishes everything that isn't finished: a text, a curve, a polygon, and what lies above the picture.
    pub fn settle(&mut self, tools: &Tools) {
        self.finish(tools);
        self.doc.settle(Sheet::without(tools));
        self.changed();
    }

    /// The same, but what is selected stays selected.
    pub fn finish(&mut self, tools: &Tools) {
        match &self.doing {
            Doing::Write { writing, .. } if !writing.is_empty() => {
                if let Some(flat) = self.written(writing, tools) {
                    let (x, y) = (writing.x, writing.y);
                    self.doc.step();
                    self.doc.image_mut().lay(&flat, x, y, None);
                }
            }
            Doing::Polygon { corners, .. } if corners.len() < 2 => {}
            Doing::Curve { .. } | Doing::Polygon { .. } => {
                if let Some((form, colors)) = self.form(tools) {
                    let form = match form {
                        Form::Polygon(_, _) => match &self.doing {
                            Doing::Polygon { corners, .. } => Form::Polygon(corners.clone(), true),
                            _ => form,
                        },
                        form => form,
                    };
                    self.put(&form, colors, tools);
                }
            }
            Doing::Stroke { .. } => {
                let doing = std::mem::replace(&mut self.doing, Doing::Nothing);
                if let Doing::Stroke { mut stroke, .. } = doing {
                    stroke.finish(self.doc.image_mut());
                }
            }
            _ => {}
        }
        self.doing = Doing::Nothing;
        self.changed();
    }

    fn put(&mut self, form: &Form, colors: [Pixel; 2], tools: &Tools) {
        self.doc.step();
        let line = f64::from(tools.line);
        let image = self.doc.image_mut();
        form.draw(line, tools.filling, colors[0], colors[1], image);
        self.changed();
    }

    /// `Esc`: what the hand is doing never was, or nothing is selected any more. A text that was written stays.
    pub fn give_up(&mut self, tools: &Tools) {
        match self.doing {
            Doing::Write { .. } => self.finish(tools),
            Doing::Nothing => self.doc.settle(Sheet::without(tools)),
            Doing::Stroke { .. } | Doing::Spray { .. } => self.doc.forget_step(),
            Doing::Carry { x, y } => self.doc.move_to(x, y),
            Doing::Stretch { .. } => self.doc.forget_step(),
            _ => {}
        }
        self.doing = Doing::Nothing;
        self.changed();
    }

    pub fn undo(&mut self, tools: &Tools) {
        // A shape that isn't finished is the last thing that somebody did.
        if matches!(self.doing, Doing::Curve { .. } | Doing::Polygon { .. }) {
            self.doing = Doing::Nothing;
        } else {
            self.finish(tools);
            self.doc.undo();
        }
        self.changed();
    }

    pub fn redo(&mut self, tools: &Tools) {
        self.finish(tools);
        self.doc.redo();
        self.changed();
    }

    // --- The hand

    /// Something happened on the paper.
    pub fn act(&mut self, act: &Act, tools: &mut Tools) {
        if self.busy.is_some() {
            return;
        }
        let point = |(x, y): (f64, f64)| Point::new(x, y);
        match act {
            Act::Press {
                at,
                right,
                count,
                keys,
            } => {
                self.over = Some(pixel(point(*at)));
                self.press(point(*at), *right, *count, *keys, tools);
            }
            Act::Move { at, keys } => {
                self.over = Some(pixel(point(*at)));
                self.go(point(*at), *keys, tools);
            }
            Act::Release { at, keys } => {
                self.go(point(*at), *keys, tools);
                self.release(tools);
            }
            Act::Lost => self.release(tools),
            Act::Leave => self.over = None,
            // The app opens them.
            Act::Drop(_) => {}
            Act::Zoom { steps, at } => self.zoom_by(*steps, *at),
            Act::Pull {
                grip,
                by,
                phase,
                keys,
            } => self.pull(*grip, *by, *phase, *keys, tools),
            Act::Key { keys, types } => {
                if let Ok(keys) = keys.parse::<Shortcut>() {
                    let mut press = KeyPress::new(keys.key, keys.mods);
                    press.text.clone_from(types);
                    self.key(&press, tools);
                }
            }
            Act::Commit(text) => {
                self.type_text(text, tools);
            }
        }
    }

    fn press(&mut self, at: Point, right: bool, count: u32, keys: Held, tools: &mut Tools) {
        let mut colors = tools.colors;
        if right {
            colors.swap(0, 1);
        }
        // The other button while one is down takes back what the first one does.
        if matches!(
            self.doing,
            Doing::Stroke { .. }
                | Doing::Spray { .. }
                | Doing::Form { .. }
                | Doing::Select { .. }
                | Doing::Frame { .. }
        ) {
            return self.give_up(tools);
        }
        if let Doing::Write { writing, .. } = &self.doing {
            let how = self.how(tools);
            let high = self.with_writer(|writer| writing.grown(how, writer));
            if writing.contains(at.x, at.y, high.unwrap_or(writing.height)) {
                self.write(tools, |writing, how, writer| {
                    writing.point(at.x, at.y, keys.shift, how, writer);
                    true
                });
                if let Doing::Write { held, .. } = &mut self.doing {
                    *held = true;
                }
                return;
            }
            // A click beside it ends the text, and does nothing else.
            return self.finish(tools);
        }
        if !matches!(self.doing, Doing::Curve { .. } | Doing::Polygon { .. }) {
            self.doc.settle(Sheet::without(tools));
        }
        self.changed();
        match tools.tool {
            Tool::Pencil | Tool::Brush | Tool::Eraser => {
                let Some((tip, size)) = tools.tip() else {
                    return;
                };
                // The left button of the eraser leaves the background.
                let color = colors[usize::from(tools.tool == Tool::Eraser)];
                self.doc.step();
                let stroke = Stroke::new(tip, size, color, at, self.doc.image_mut());
                self.doing = Doing::Stroke {
                    stroke,
                    from: at,
                    across: None,
                };
            }
            Tool::Spray => {
                self.doc.step();
                self.sprays += 1;
                let mut can =
                    Spray::new(f64::from(tools.spray), colors[0], 0x9e37_79b9 + self.sprays);
                can.puff(at, at, self.doc.image_mut());
                self.doing = Doing::Spray { can, at };
            }
            Tool::Fill => {
                let (x, y) = pixel(at);
                if self
                    .doc
                    .image()
                    .get(x, y)
                    .is_some_and(|own| own != colors[0])
                {
                    self.doc.step();
                    fill(self.doc.image_mut(), x, y, colors[0]);
                }
            }
            Tool::Pick => {
                let (x, y) = pixel(at);
                if let Some([r, g, b, part]) =
                    self.doc.image().get(x, y).filter(|color| color[3] > 0)
                {
                    debug_assert!(part > 0);
                    if !right {
                        tools.usual.ink = None;
                    }
                    tools.colors[usize::from(right)] = [r, g, b, 255];
                    tools.tool = tools.before;
                }
            }
            Tool::Zoom => {
                self.zoom_by(if right { -1.0 } else { 1.0 }, (at.x, at.y));
            }
            Tool::Line | Tool::Box | Tool::Ellipse | Tool::Rounded => {
                self.doing = Doing::Form {
                    from: at,
                    to: at,
                    colors,
                };
            }
            Tool::Curve => match &mut self.doing {
                Doing::Curve {
                    places, bend, held, ..
                } => {
                    *held = true;
                    places[1 + *bend] = at;
                    if *bend == 0 {
                        places[2] = at;
                    }
                }
                _ => {
                    self.doing = Doing::Form {
                        from: at,
                        to: at,
                        colors,
                    }
                }
            },
            Tool::Polygon => match &mut self.doing {
                Doing::Polygon { corners, next, .. } => {
                    let near = 6.0 / self.zoom_now.get();
                    let is_first = corners.len() > 2 && (corners[0] - at).hypot() < near;
                    if count >= 2 || is_first {
                        *next = None;
                        self.finish(tools);
                    } else {
                        *next = Some(at);
                    }
                }
                _ => {
                    self.doing = Doing::Polygon {
                        corners: vec![at],
                        next: Some(at),
                        colors,
                    }
                }
            },
            Tool::Select | Tool::FreeSelect if !right => {
                let way = match tools.tool {
                    Tool::FreeSelect => vec![at],
                    _ => Vec::new(),
                };
                self.doing = Doing::Select {
                    from: at,
                    to: at,
                    way,
                };
            }
            Tool::Text if !right => self.doing = Doing::Frame { from: at, to: at },
            Tool::Select | Tool::FreeSelect | Tool::Text => {}
        }
        self.remember_mark(tools);
    }

    /// Whoever marks something on a picture of the screen with another tool or color finds it there the next time.
    fn remember_mark(&self, tools: &mut Tools) {
        let draws = matches!(
            tools.tool,
            Tool::Pencil | Tool::Brush | Tool::Line | Tool::Box | Tool::Ellipse | Tool::Rounded
        );
        if self.marks && draws {
            tools.mark = Some(Mark {
                tool: tools.tool,
                color: tools.colors[0],
            });
        }
    }

    fn go(&mut self, at: Point, keys: Held, tools: &Tools) {
        let zoom = self.zoom_now.get();
        match &mut self.doing {
            Doing::Nothing | Doing::Carry { .. } | Doing::Stretch { .. } | Doing::Paper { .. } => {
                return;
            }
            Doing::Stroke {
                stroke,
                from,
                across,
            } => {
                let way = at - *from;
                if across.is_none() && way.hypot() * zoom >= 3.0 {
                    *across = Some(way.x.abs() >= way.y.abs());
                }
                let at = match (keys.shift, *across) {
                    (false, _) => at,
                    (true, Some(true)) => Point::new(at.x, from.y),
                    (true, Some(false)) => Point::new(from.x, at.y),
                    (true, None) => return,
                };
                stroke.go(at, self.doc.image_mut());
            }
            Doing::Spray { can, at: last } => {
                if (at - *last).hypot() * zoom < 2.0 {
                    return;
                }
                can.puff(*last, at, self.doc.image_mut());
                *last = at;
            }
            Doing::Form { from, to, .. } => {
                *to = match (keys.shift, tools.tool) {
                    (false, _) => at,
                    (true, Tool::Line | Tool::Curve) => aligned(*from, at),
                    (true, _) => even(*from, at),
                };
            }
            Doing::Curve {
                places, bend, held, ..
            } => {
                if !*held {
                    return;
                }
                places[1 + *bend] = at;
                if *bend == 0 {
                    places[2] = at;
                }
            }
            Doing::Polygon { corners, next, .. } => {
                let last = corners[corners.len() - 1];
                *next = Some(if keys.shift { aligned(last, at) } else { at });
            }
            Doing::Select { from, to, way } => {
                *to = match keys.shift && way.is_empty() {
                    true => even(*from, at),
                    false => at,
                };
                if !way.is_empty() {
                    way.push(at);
                }
            }
            Doing::Frame { to, .. } => *to = at,
            Doing::Write { held, .. } => {
                if *held {
                    self.write(tools, |writing, how, writer| {
                        writing.point(at.x, at.y, true, how, writer);
                        true
                    });
                }
                return;
            }
        }
        self.changed();
    }

    fn release(&mut self, tools: &mut Tools) {
        self.changed();
        match &mut self.doing {
            Doing::Stroke { .. } => self.finish(tools),
            Doing::Spray { .. } => self.doing = Doing::Nothing,
            Doing::Form { from, to, colors } if tools.tool == Tool::Curve => {
                let (from, to, colors) = (*from, *to, *colors);
                if (to - from).hypot() < 2.0 {
                    self.doing = Doing::Nothing;
                    return;
                }
                self.doing = Doing::Curve {
                    places: [from, from.lerp(to, 1.0 / 3.0), from.lerp(to, 2.0 / 3.0), to],
                    bend: 0,
                    held: false,
                    colors,
                };
            }
            Doing::Form { from, to, colors } => {
                let (form, colors) = (Sheet::pulled(tools.tool, *from, *to), *colors);
                self.doing = Doing::Nothing;
                self.put(&form, colors, tools);
            }
            Doing::Curve { bend, held, .. } => {
                *held = false;
                *bend += 1;
                if *bend == 2 {
                    self.finish(tools);
                }
            }
            Doing::Polygon { corners, next, .. } => {
                if let Some(next) = next.take()
                    && corners.last() != Some(&next)
                {
                    corners.push(next);
                }
            }
            Doing::Select { from, to, way } => {
                let (from, to, way) = (*from, *to, std::mem::take(way));
                let pulled = (to - from).hypot() * self.zoom_now.get() >= 3.0 || way.len() > 3;
                self.doing = Doing::Nothing;
                if !pulled {
                    return;
                }
                if way.is_empty() {
                    let [x0, y0, x1, y1] = self.boxed(from, to);
                    self.doc.select(x0, y0, x1, y1);
                } else {
                    self.doc.select_within(&way);
                }
            }
            Doing::Frame { from, to } => {
                let (from, to) = (*from, *to);
                let letters = i32::from(tools.letters);
                let mut x = from.x.min(to.x) as i32;
                let mut y = from.y.min(to.y) as i32;
                let (mut width, mut height) =
                    ((from.x - to.x).abs() as i32, (from.y - to.y).abs() as i32);
                if width < letters {
                    // Only a click: a box to the right edge, with the first line at the pointer.
                    y -= letters / 2;
                    x = x.min(self.doc.image().width() - letters);
                    width = (self.doc.image().width() - x).clamp(letters, letters * 20);
                }
                height = height.max(letters * 3 / 2);
                self.doing = Doing::Write {
                    writing: Writing::new(x, y, width, height),
                    held: false,
                };
            }
            Doing::Write { held, .. } => *held = false,
            Doing::Nothing | Doing::Carry { .. } | Doing::Stretch { .. } | Doing::Paper { .. } => {}
        }
    }

    /// The spray can goes on while the button is held. False if it isn't any more.
    pub fn puff(&mut self, spray: u64) -> bool {
        if spray != self.sprays {
            return false;
        }
        let Doing::Spray { can, at } = &mut self.doing else {
            return false;
        };
        can.puff(*at, *at, self.doc.image_mut());
        self.changed();
        true
    }

    pub fn is_spraying(&self) -> bool {
        matches!(self.doing, Doing::Spray { .. })
    }

    fn pull(&mut self, grip: Grip, (dx, dy): (f64, f64), phase: Pull, keys: Held, tools: &Tools) {
        let (dx, dy) = (dx.round() as i32, dy.round() as i32);
        let background = tools.colors[1];
        if phase == Pull::Start {
            self.finish(tools);
            match grip {
                Grip::Paper(..) => {
                    let image = self.doc.image();
                    let size = (image.width(), image.height());
                    self.doing = Doing::Paper { size };
                }
                _ => {
                    let Some(own) = self.doc.selection().cloned() else {
                        return;
                    };
                    let is_whole = grip == Grip::Selection;
                    self.doc.step();
                    self.doc.lift(background, keys.ctrl && is_whole);
                    self.doing = match is_whole {
                        true => Doing::Carry { x: own.x, y: own.y },
                        false => {
                            let from = [own.x, own.y, own.width, own.height];
                            Doing::Stretch { from, to: from }
                        }
                    };
                }
            }
            self.changed();
            return;
        }
        match (&mut self.doing, grip) {
            (Doing::Paper { size }, Grip::Paper(right, below)) => {
                let image = self.doc.image();
                let longer = |is_pulled: bool, own: i32, by: i32| {
                    if is_pulled { (own + by).max(1) } else { own }
                };
                let wanted = (
                    longer(right, image.width(), dx),
                    longer(below, image.height(), dy),
                );
                if is_possible(wanted.0 as u32, wanted.1 as u32) {
                    *size = wanted;
                }
                let (size, own) = (*size, (image.width(), image.height()));
                if phase == Pull::End && size != own {
                    self.doc.resize(size.0, size.1, background);
                }
            }
            (Doing::Carry { x, y }, Grip::Selection) => {
                let (from_x, from_y) = (*x, *y);
                match phase {
                    Pull::Cancel => self.doc.move_to(from_x, from_y),
                    // A click on it moves nothing, so there is nothing to take back.
                    Pull::End if (dx, dy) == (0, 0) => self.doc.forget_step(),
                    _ => self.doc.move_to(from_x + dx, from_y + dy),
                }
            }
            (Doing::Stretch { from, to }, Grip::Side(across, down)) => {
                let [x, y, width, height] = *from;
                let side = |side: i8, from: i32, long: i32, by: i32| match side {
                    -1 => {
                        let by = by.min(long - 1);
                        (from + by, long - by)
                    }
                    1 => (from, (long + by).max(1)),
                    _ => (from, long),
                };
                let (mut new_x, mut new_width) = side(across, x, width, dx);
                let (mut new_y, mut new_height) = side(down, y, height, dy);
                if keys.shift && across != 0 && down != 0 {
                    // As wide and high as before, against each other.
                    let part = (f64::from(new_width) / f64::from(width))
                        .max(f64::from(new_height) / f64::from(height));
                    new_width = ((f64::from(width) * part).round() as i32).max(1);
                    new_height = ((f64::from(height) * part).round() as i32).max(1);
                    new_x = if across < 0 { x + width - new_width } else { x };
                    new_y = if down < 0 { y + height - new_height } else { y };
                }
                if is_possible(new_width as u32, new_height as u32) {
                    *to = [new_x, new_y, new_width, new_height];
                }
                let (from, to) = (*from, *to);
                match phase {
                    Pull::Move | Pull::Start => {}
                    Pull::End if to != from => self.doc.stretch_to(to[0], to[1], to[2], to[3]),
                    Pull::End | Pull::Cancel => self.doc.forget_step(),
                }
            }
            _ => return,
        }
        if phase != Pull::Move {
            self.doing = Doing::Nothing;
        }
        self.changed();
    }

    // --- Closer and further away

    /// The next step that somebody can see, from what shows now.
    pub fn zoom_by(&mut self, steps: f64, at: (f64, f64)) {
        self.steps = match self.steps * steps < 0.0 {
            true => steps,
            false => self.steps + steps,
        };
        if self.steps.abs() < 0.9 {
            return;
        }
        let (now, closer) = (self.zoom_now.get(), self.steps > 0.0);
        self.steps = 0.0;
        let mut all = ZOOMS.iter().copied();
        let next = match closer {
            true => all.find(|zoom| *zoom > now * 1.001),
            false => all.rev().find(|zoom| *zoom < now * 0.999),
        };
        if let Some(next) = next {
            self.zoom_to(next, at);
        }
    }

    /// The place of the picture that was there stays below the pointer.
    pub fn zoom_to(&mut self, zoom: f64, at: (f64, f64)) {
        let more = zoom - self.zoom_now.get();
        let by = |at: f64| (at * more).round() as i32;
        self.scroll_by = Some(Place::new(by(at.0), by(at.1)));
        self.zoom = Some(zoom);
        self.zoom_now.set(zoom);
        self.changed();
    }

    /// The middle of what shows, for the commands of the menus.
    pub fn middle(&self) -> (f64, f64) {
        let (now, scrolled, port) = (self.zoom_now.get(), self.scrolled.get(), self.port.get());
        let at = |scrolled: i32, port: i32, all: i32| {
            (f64::from(scrolled + port / 2) / now).min(f64::from(all))
        };
        let image = self.doc.image();
        (
            at(scrolled.x, port.width, image.width()),
            at(scrolled.y, port.height, image.height()),
        )
    }

    // --- What the menus do

    /// What `Ctrl+C` copies: what is selected, or everything.
    pub fn copied(&mut self, tools: &Tools) -> Flat {
        self.finish(tools);
        let selected = self.doc.selected();
        selected.unwrap_or_else(|| self.whole(tools).all())
    }

    /// How large what is selected is, or the whole picture.
    pub fn selected_size(&self) -> (i32, i32) {
        let image = self.doc.image();
        let whole = (image.width(), image.height());
        let own = self.doc.selection();
        own.map_or(whole, |own| (own.width, own.height))
    }

    pub fn paste(&mut self, flat: Flat, tools: &mut Tools) {
        self.finish(tools);
        if self.doc.is_untouched() && self.file.is_none() {
            // An empty sheet becomes the picture, so that nothing has to be cut off or put in its place.
            self.doc.replace(Image::from_flat(&flat));
            self.zoom = None;
            self.scroll_by = Some(TO_THE_CORNER);
            self.changed();
            return;
        }
        self.settle(tools);
        let (wide, high) = (self.doc.image().width(), self.doc.image().height());
        self.doc.step();
        if flat.width > wide || flat.height > high {
            let size = (wide.max(flat.width), high.max(flat.height));
            let larger = self.doc.image().resized(size.0, size.1, tools.colors[1]);
            *self.doc.image_mut() = larger;
        }
        // In the corner of what shows, as far as it fits on the picture.
        let (zoom, scrolled) = (self.zoom_now.get(), self.scrolled.get());
        let place = |scrolled: i32, all: i32, own: i32| {
            ((f64::from(scrolled) / zoom).ceil() as i32)
                .min(all - own)
                .max(0)
        };
        let x = place(scrolled.x, self.doc.image().width(), flat.width);
        let y = place(scrolled.y, self.doc.image().height(), flat.height);
        self.doc.put_above(Selection::above(flat, x, y));
        tools.temporarily(Tool::Select);
        self.changed();
    }

    pub fn select_all(&mut self, tools: &mut Tools) {
        self.settle(tools);
        tools.temporarily(Tool::Select);
        self.doc.select_all();
    }

    pub fn clear_selected(&mut self, tools: &Tools) {
        self.finish(tools);
        self.doc.clear_selected(tools.colors[1]);
        self.changed();
    }

    pub fn crop(&mut self, tools: &Tools) {
        self.finish(tools);
        self.doc.crop(tools.colors[1], Sheet::without(tools));
        self.scroll_by = Some(TO_THE_CORNER);
        self.changed();
    }

    pub fn clear(&mut self, tools: &Tools) {
        self.settle(tools);
        let (width, height) = (self.doc.image().width(), self.doc.image().height());
        self.doc
            .replace(Image::plain(width, height, tools.colors[1]));
    }

    pub fn turn(&mut self, how: Turn, tools: &Tools) {
        self.finish(tools);
        self.doc.change(tools.colors[1], |flat| flat.turned(how));
        self.changed();
    }

    pub fn invert(&mut self, tools: &Tools) {
        self.finish(tools);
        self.doc.change(tools.colors[1], inverted);
        self.changed();
    }

    /// In percent.
    pub fn stretch(&mut self, (across, down): (f64, f64), tools: &Tools) {
        self.finish(tools);
        self.doc.change(tools.colors[1], |flat| {
            let (width, height) = stretched((flat.width, flat.height), (across, down));
            flat.stretched(width, height)
        });
        self.changed();
    }

    pub fn resize(&mut self, width: i32, height: i32, tools: &Tools) {
        self.settle(tools);
        if (width, height) != (self.doc.image().width(), self.doc.image().height()) {
            self.doc.resize(width, height, tools.colors[1]);
        }
    }
}

/// A size in percent of another one.
pub fn stretched((width, height): (i32, i32), (across, down): (f64, f64)) -> (i32, i32) {
    let part = |own: i32, percent: f64| ((f64::from(own) * percent / 100.0).round() as i32).max(1);
    (part(width, across), part(height, down))
}
