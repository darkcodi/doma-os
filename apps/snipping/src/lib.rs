//! Snipping Tool. While waiting to take a picture there are no windows at all.
//! No pixels, labels or clipboard contents are written to the app's saved state.
mod canvas;
mod capture;
mod marks;
#[cfg(test)]
mod tests;
mod view;

use canvas::Drag;
use capture::{Frame, Monitor, bounds, crop};
use doma_paint::{
    dialogs::{Dialog, Outcome},
    writing::Writer,
};
use doma_portal::dialogs::share::Source;
use doma_toolkit::*;
use marks::{Document, Mark, ShapeOf, Tool};
use std::{path::PathBuf, sync::Arc, time::Duration};

pub const APP: AppInfo = AppInfo {
    id: "snipping",
    name: "Snipping Tool",
};
const MAIN: &str = "snipping";
const AREA: &str = "doma:snipping/area";
const DIALOG: &str = "snipping.dialog";
const DELAYS: [u64; 4] = [0, 3, 5, 10];

#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Area,
    Window(String),
    Screen,
    Again,
}

pub enum Msg {
    Windows(Result<Vec<Source>, String>),
    Now(Target),
    Taken(Target, Result<Frame, String>),
    Handle(String),
    Path(Result<Option<PathBuf>, String>),
    Copied(Result<Vec<u8>, String>),
    Saved(Result<String, String>),
}

enum Ask {
    Windows(Vec<Source>, usize),
    Text(Option<usize>, Point, String),
    Color(Dialog),
    Problem(String),
    Help,
}

struct Frozen {
    monitors: Vec<Monitor>,
    parts: Vec<Arc<Picture>>,
    picture: Arc<Picture>,
    area: Rect,
    drag: Option<Drag>,
}

#[derive(Default)]
pub struct Snips {
    mode: usize,
    delay: usize,
    waiting: bool,
    closed: bool,
    quick: bool,
    busy: bool,
    lends: bool,
    frozen: Option<Frozen>,
    last: Option<(Vec<Monitor>, Rect)>,
    doc: Option<Document>,
    tool: Tool,
    color: Color,
    drawing: Option<Mark>,
    actual: bool,
    ask: Option<Ask>,
    writer: Option<Writer>,
    note: String,
    #[cfg(test)]
    sample: Option<fn(&Target) -> Frame>,
}

impl Snips {
    pub fn new(start: Start, c: &mut Cx<Msg>) -> Self {
        let mut app = Self {
            color: Look::built_in().palette[16],
            ..Self::default()
        };
        app.called(start.args, c);
        app
    }

    fn begin(&mut self, target: Target, c: &mut Cx<Msg>) {
        self.waiting = true;
        self.ask = None;
        self.note.clear();
        self.drawing = None;
        // Let the shell unmap the editor before the capture connection asks for a frame.
        let seconds = if self.quick { 0 } else { DELAYS[self.delay] };
        c.after(
            if seconds == 0 {
                Duration::from_millis(80)
            } else {
                Duration::from_secs(seconds)
            },
            Msg::Now(target),
        );
    }
    fn received(&mut self, target: Target, frame: Frame) {
        self.waiting = false;
        let Frame { picture, monitors } = frame;
        match target {
            Target::Area | Target::Again => {
                if target == Target::Again
                    && let Some((layout, area)) = &self.last
                    && *layout == monitors
                {
                    self.use_picture(crop(&picture, *area));
                    return;
                }
                let parts = monitors.iter().map(|m| crop(&picture, m.part)).collect();
                self.frozen = Some(Frozen {
                    monitors,
                    parts,
                    picture,
                    area: Rect::EMPTY,
                    drag: None,
                });
            }
            _ => self.use_picture(picture),
        }
    }
    fn use_picture(&mut self, picture: Arc<Picture>) {
        self.doc = Some(Document::new(picture));
        self.actual = false;
        self.quick = false;
    }
    fn selection(&mut self, what: What, c: &mut Cx<Msg>) {
        const COPY: Shortcut = Shortcut {
            mods: Mods::CTRL,
            key: Key::Char('c'),
        };
        let Some(f) = &mut self.frozen else { return };
        match what {
            What::Cancel | What::Close => {
                self.frozen = None;
                self.closed = self.quick && self.doc.is_none();
                self.quick = false;
            }
            What::Key(key) if COPY.matches(&key) && !f.area.is_empty() => {
                // Keep keyboard focus until the PNG can be offered to the clipboard.
                let selected = Document::new(crop(&f.picture, f.area));
                self.busy = true;
                c.work(move || Msg::Copied(selected.png(true)));
            }
            What::Key(key) if key.is(Key::Return) && !f.area.is_empty() => {
                let selected = crop(&f.picture, f.area);
                self.last = Some((f.monitors.clone(), f.area));
                self.frozen = None;
                self.use_picture(selected);
            }
            What::Custom(data) => {
                if let Ok((phase, x, y, radius)) =
                    serde_json::from_value::<(String, i32, i32, i32)>(data)
                {
                    let p = Point::new(x, y);
                    if phase == "start" {
                        f.drag = Some(Drag::start(p, f.area, radius));
                    }
                    if let Some(drag) = f.drag {
                        f.area = drag.to(p, bounds(&f.picture));
                    }
                    if phase == "end" {
                        f.drag = None;
                    }
                }
            }
            _ => {}
        }
    }

    fn draw(&mut self, phase: &str, p: Point) {
        let Some(doc) = &mut self.doc else { return };
        if phase == "start" {
            self.note.clear();
            match self.tool {
                Tool::Text => {
                    let hit = doc
                        .marks
                        .iter()
                        .rposition(|m| matches!(m.shape, ShapeOf::Text(..)) && m.hit(p));
                    let (at, words) = match hit.map(|i| &doc.marks[i].shape) {
                        Some(ShapeOf::Text(at, words, _)) => (*at, words.clone()),
                        _ => (p, String::new()),
                    };
                    self.ask = Some(Ask::Text(hit, at, words));
                }
                Tool::Erase => {
                    if let Some(i) = doc.marks.iter().rposition(|m| m.hit(p)) {
                        doc.change(Some(i), None);
                    }
                }
                _ => self.drawing = Some(Mark::start(self.tool, p, self.color)),
            }
        } else if let Some(mark) = &mut self.drawing {
            mark.extend(p);
            if phase == "end" {
                doc.change(None, self.drawing.take());
            }
        }
    }

    fn command(&mut self, id: &str, c: &mut Cx<Msg>) {
        self.note.clear();
        match id {
            "new" | "file.new" => match self.mode {
                1 => {
                    self.busy = true;
                    c.work(|| Msg::Windows(capture::windows()));
                }
                2 => self.begin(Target::Screen, c),
                _ => self.begin(Target::Area, c),
            },
            "again" | "file.again" if self.last.is_some() => self.begin(Target::Again, c),
            "close" => {
                self.closed = true;
                self.doc = None;
            }
            "save" | "file.save" if self.doc.is_some() => {
                self.busy = true;
                c.window_handle(MAIN, Msg::Handle);
            }
            "copy" | "edit.copy" => {
                if let Some(doc) = self.doc.clone() {
                    self.busy = true;
                    c.work(move || Msg::Copied(doc.png(true)));
                }
            }
            "undo" | "edit.undo" => {
                if let Some(doc) = &mut self.doc {
                    doc.undo();
                }
            }
            "actual" => self.actual = true,
            "fit" => self.actual = false,
            "help" => self.ask = Some(Ask::Help),
            "more" => self.ask = Some(Ask::Color(Dialog::color(0, None, self.color.to_array()))),
            _ => {
                if let Some(i) = id
                    .strip_prefix("color.")
                    .and_then(|v| v.parse::<usize>().ok())
                    && let Some(color) = Look::built_in().palette.get(i)
                {
                    self.color = *color;
                }
                if let Some((tool, _, _, _)) = view::TOOLS
                    .iter()
                    .find(|(_, name, _, _)| *name == id.trim_start_matches("tools."))
                {
                    self.tool = *tool;
                }
            }
        }
    }
    fn dialog_event(&mut self, id: &str, what: What, c: &mut Cx<Msg>) {
        if matches!(what, What::Cancel | What::Close) || id == "cancel" {
            self.ask = None;
            return;
        }
        match (&mut self.ask, id, what) {
            (Some(Ask::Color(dialog)), _, what) => match dialog.event(id, &what) {
                Outcome::Color(_, _, color) => {
                    let [r, g, b, a] = color;
                    self.color = Color::new(r, g, b, a);
                    self.ask = None;
                }
                Outcome::Closes => self.ask = None,
                _ => {}
            },
            (Some(Ask::Windows(_, at)), "which", What::Change(Value::Choice(i))) => *at = i,
            (Some(Ask::Windows(windows, at)), "ok", What::Activate) => {
                if let Some(id) = windows.get(*at).map(|s| s.id.clone()) {
                    self.begin(Target::Window(id), c);
                }
            }
            (Some(Ask::Text(_, _, words)), "words", What::Change(Value::Text(value))) => {
                *words = value
            }
            (Some(Ask::Text(index, at, words)), "ok", What::Activate)
            | (Some(Ask::Text(index, at, words)), "words", What::Submit) => {
                if words.trim().is_empty() || words.chars().count() > 120 {
                    return;
                }
                if self.writer.is_none() {
                    self.writer = Writer::new();
                }
                if let (Some(writer), Some(doc)) = (&mut self.writer, &mut self.doc) {
                    doc.change(
                        *index,
                        Some(Mark::label(*at, words.clone(), self.color, writer)),
                    );
                    self.ask = None;
                } else {
                    self.ask = Some(Ask::Problem("The font for the text is missing.".into()));
                }
            }
            (_, "ok", What::Activate) => self.ask = None,
            _ => {}
        }
    }
}

impl App for Snips {
    type Msg = Msg;
    fn windows(&self) -> Vec<WindowSpec> {
        self.specs()
    }
    fn view(&self, window: &str, c: &ViewCx) -> View {
        self.show(window, c)
    }
    fn event(&mut self, e: Event, c: &mut Cx<Msg>) {
        if self.busy || self.waiting {
            return;
        }
        if self.frozen.is_some() {
            self.selection(e.what, c);
            return;
        }
        if e.window == DIALOG {
            self.dialog_event(&e.id, e.what, c);
            return;
        }
        if self.ask.is_some() {
            return;
        }
        match (e.id.as_str(), e.what) {
            (_, What::Close) => self.command("close", c),
            (id, What::Activate) => self.command(id, c),
            ("mode", What::Change(Value::Choice(i))) => self.mode = i,
            ("delay", What::Change(Value::Choice(i))) if i < DELAYS.len() => self.delay = i,
            ("picture", What::Custom(data)) => {
                if let Ok((phase, x, y, _)) =
                    serde_json::from_value::<(String, i32, i32, i32)>(data)
                {
                    self.draw(&phase, Point::new(x, y));
                }
            }
            _ => {}
        }
    }
    fn message(&mut self, m: Msg, c: &mut Cx<Msg>) {
        let error = match m {
            Msg::Now(target) => {
                #[cfg(test)]
                if let Some(fake) = self.sample {
                    let frame = fake(&target);
                    self.received(target, frame);
                    return;
                }
                c.work(move || {
                    let source = match &target {
                        Target::Window(id) => Some(id.as_str()),
                        _ => None,
                    };
                    let frame = capture::take(source);
                    Msg::Taken(target, frame)
                });
                return;
            }
            Msg::Taken(target, result) => {
                self.waiting = false;
                result.map(|frame| self.received(target, frame))
            }
            Msg::Windows(result) => result.map(|windows| self.ask = Some(Ask::Windows(windows, 0))),
            Msg::Handle(handle) => {
                let name = c.now().strftime("Screen %Y-%m-%d %H.%M.%S.png").to_string();
                c.spawn(async move { Msg::Path(capture::choose(handle, name).await) });
                return;
            }
            Msg::Path(Ok(Some(path))) if let Some(doc) = self.doc.clone() => {
                c.work(move || Msg::Saved(save(&doc, path)));
                return;
            }
            Msg::Path(result) => result.map(drop),
            Msg::Copied(result) => {
                if let Some(f) = self.frozen.take() {
                    self.last = Some((f.monitors, f.area));
                    self.closed = result.is_ok() && self.quick && self.doc.is_none();
                    self.quick = false;
                }
                result.map(|bytes| {
                    c.copy_as(Carried::new("image/png", bytes));
                    self.lends = true;
                    self.note = "Copied to the clipboard.".into();
                })
            }
            Msg::Saved(result) => result.map(|file| self.note = format!("Saved {file}.")),
        };
        self.busy = false;
        if let Err(why) = error {
            self.quick = false;
            self.ask = Some(Ask::Problem(why));
        }
    }
    fn called(&mut self, args: Vec<String>, c: &mut Cx<Msg>) {
        if self.busy || self.waiting || self.frozen.is_some() || self.ask.is_some() {
            return;
        }
        self.closed = false;
        if args.iter().any(|arg| arg == AREA) {
            self.quick = true;
            self.begin(Target::Area, c);
        }
    }
    fn menu(&self, _: &str, id: &str) -> Vec<MenuItem> {
        if id == "new" {
            vec![MenuItem::new("again", "Same area").enabled(self.last.is_some())]
        } else {
            vec![]
        }
    }
    fn stays_without_windows(&self) -> bool {
        self.waiting || self.lends
    }
    fn clipboard(&mut self, holds: Holds, _: &mut Cx<Msg>) {
        self.lends = holds.own;
    }
}

/// Write beside the destination with owner-only permissions. When adding a missing extension,
/// the chooser never asked about that other file, so never replace it.
fn save(doc: &Document, mut path: PathBuf) -> Result<String, String> {
    use std::io::Write;
    let added = path.extension().is_none();
    if added {
        path.set_extension("png");
    }
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("png"))
    {
        return Err("Use a file name ending in .png.".into());
    }
    if path.metadata().is_ok_and(|m| m.permissions().readonly()) {
        return Err("The file is protected against changes.".into());
    }
    let folder = path.parent().ok_or("Choose a folder for the picture.")?;
    let bytes = doc.png(false)?;
    let write = || -> std::io::Result<()> {
        let mut temp = tempfile::NamedTempFile::new_in(folder)?;
        temp.write_all(&bytes)?;
        temp.as_file().sync_all()?;
        if added {
            temp.persist_noclobber(&path)?;
        } else {
            temp.persist(&path)?;
        }
        Ok(())
    };
    write().map_err(|error| format!("The picture couldn't be saved. {error}"))?;
    Ok(doma_paint::outside::called(&path))
}
