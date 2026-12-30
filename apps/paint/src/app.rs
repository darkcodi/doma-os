//! Paint as an app: its windows, and what goes between them, files and the clipboard.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use doma_toolkit::*;
use serde::{Deserialize, Serialize};

use crate::{
    canvas::Act,
    dialogs::{Dialog, Outcome},
    drafts::{About, Drafts},
    files::{self, Form},
    image::{Flat, Image, Turn},
    outside::{Chosen, Desk, Hold, Outside, Wanted, called},
    sheet::{NEW, Next, Sheet},
    tools::{ERASERS, LETTERS, SPRAYS, Tool, Tools, ZOOMS, first_palette},
    view::{self, CANVAS, VIEW},
};

pub const APP: AppInfo = AppInfo {
    id: "paint",
    name: "Paint",
};

/// The first window, and what the others begin with.
pub const MAIN: &str = "paint";
/// Before a file: something will be marked on this picture of the screen, so everything is ready for that. The notification
/// about the picture leads here.
pub const MARK: &str = "doma:paint/mark/";

/// The spray can sprays this often while the button is held.
const PUFF: Duration = Duration::from_millis(30);

/// A draft is written so long after a change, with everything that has changed by then.
const SOON: Duration = Duration::from_secs(2);

/// What is taken from the clipboard: a picture, or a file with one.
const TAKES: &[&str] = &["image/png", "image/bmp", "image/jpeg", FILES];

pub struct Paint {
    pub(crate) sheets: Vec<Sheet>,
    pub(crate) tools: Tools,
    /// There is a picture on the clipboard, or a file that may be one.
    pub(crate) can_paste: bool,
    /// What is on the clipboard is from here. It would be gone with this program.
    lends: bool,
    /// A picture is being made ready for the clipboard.
    copying: bool,
    /// These windows close when it is there.
    closing: Vec<String>,
    outside: Arc<dyn Outside>,
    /// Why the computer shouldn't shut down without a question, and what makes it ask.
    unsaved: Option<String>,
    hold: Option<Hold>,
    drafts: Drafts,
    /// What is in the draft of a window, by the number of its state.
    drafted: BTreeMap<String, u64>,
    /// One is written soon, or right now.
    drafting: bool,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    /// The files that were open, by their windows. They open again if the desktop was replaced meanwhile, and not at the next
    /// sign-in. What isn't saved is in a draft.
    files: BTreeMap<String, PathBuf>,
    session: Option<String>,
}

fn session() -> Option<String> {
    std::env::var("XDG_SESSION_ID").ok()
}

pub enum Msg {
    Read(String, PathBuf, bool, Result<Flat, String>),
    Copied(Result<Vec<u8>, String>),
    Pasted(String, Result<Flat, String>),
    /// The name of a window for the one that asks for a file.
    Asks(String, Wanted, Option<Next>, String),
    Chosen(String, Wanted, Option<Next>, Result<Chosen, String>),
    /// The same for the print window.
    Prints(String, String),
    Printed(String, Result<(), String>),
    /// With the number of what was written.
    Written(String, u64, PathBuf, Option<Next>, Result<(), String>),
    Puff(String, u64),
    AboutOpened(zbus::Result<u32>),
    /// With the reason it was asked for.
    Held(String, Result<Hold, String>),
    /// Something has changed a moment ago.
    Draft,
    /// The windows whose drafts are written, with the numbers of what is in them.
    Drafted(Vec<(String, u64)>),
}

impl Paint {
    pub fn new(start: Start, cx: &mut Cx<Msg>) -> Paint {
        Paint::with(Arc::new(Desk), start, cx)
    }

    pub fn with(outside: Arc<dyn Outside>, start: Start, cx: &mut Cx<Msg>) -> Paint {
        let saved: Saved = start.saved_as();
        let mut paint = Paint {
            sheets: Vec::new(),
            tools: cx.preferences_as::<Tools>().checked(),
            can_paste: false,
            lends: false,
            copying: false,
            closing: Vec::new(),
            drafts: Drafts::new(outside.drafts()),
            drafted: BTreeMap::new(),
            drafting: false,
            outside,
            unsaved: None,
            hold: None,
        };
        for (window, about, flat) in paint.drafts.read() {
            let mut sheet = Sheet::new(window.clone());
            let kind = about.file.as_deref().and_then(Form::of);
            sheet.show(
                Image::from_flat(&flat),
                about.file,
                kind.unwrap_or_default(),
            );
            sheet.zoom = about.zoom.filter(|zoom| ZOOMS.contains(zoom));
            sheet.doc.was_never_saved();
            paint.drafted.insert(window, sheet.doc.id());
            paint.sheets.push(sheet);
        }
        if saved.session.is_some() && saved.session == session() {
            for (window, file) in saved.files {
                if paint.at(&window).is_none() {
                    paint.sheets.push(Sheet::new(window));
                    paint.read(paint.sheets.len() - 1, file, false, cx);
                }
            }
        }
        paint.open(start.args, cx);
        paint.hold(cx);
        paint
    }

    fn at(&self, key: &str) -> Option<usize> {
        self.sheets.iter().position(|sheet| sheet.key == key)
    }

    fn new_sheet(&mut self) -> usize {
        let key = |at: usize| match at {
            1 => MAIN.to_string(),
            at => format!("{MAIN}.{at}"),
        };
        let free = (1..).map(key).find(|key| self.at(key).is_none());
        self.sheets.push(Sheet::new(free.unwrap_or_default()));
        self.sheets.len() - 1
    }

    /// Opens files in windows of their own, or an empty sheet if there is none and no window.
    fn open(&mut self, words: Vec<String>, cx: &mut Cx<Msg>) {
        for word in words {
            let marked = word.strip_prefix(MARK);
            let (marks, name) = (marked.is_some(), marked.unwrap_or(&word));
            let path = match crate::outside::path(name) {
                Some(path) => path,
                None => std::path::absolute(name).unwrap_or_else(|_| name.into()),
            };
            if let Some(there) = self
                .sheets
                .iter()
                .find(|sheet| sheet.file.as_ref() == Some(&path))
            {
                cx.raise(there.key.as_str());
                continue;
            }
            let unused = |sheet: &Sheet| {
                sheet.file.is_none()
                    && !sheet.is_changed()
                    && sheet.doc.is_untouched()
                    && sheet.busy.is_none()
            };
            let at = match self.sheets.iter().position(unused) {
                Some(at) => at,
                None => self.new_sheet(),
            };
            self.read(at, path, marks, cx);
            cx.raise(self.sheets[at].key.as_str());
        }
        if self.sheets.is_empty() {
            self.new_sheet();
        }
    }

    fn read(&mut self, at: usize, path: PathBuf, marks: bool, cx: &mut Cx<Msg>) {
        self.sheets[at].busy = Some("Opening the picture…");
        let key = self.sheets[at].key.clone();
        cx.work(move || {
            let read = files::read(&path);
            Msg::Read(key, path, marks, read)
        });
    }

    /// Asks for a file, in a window that belongs to this one.
    fn choose(&mut self, at: usize, wanted: Wanted, then: Option<Next>, cx: &mut Cx<Msg>) {
        let key = self.sheets[at].key.clone();
        self.sheets[at].busy = Some(match wanted {
            Wanted::Open => "Choose a picture.",
            Wanted::Save(..) => "Choose a place for the picture.",
        });
        let window = key.clone();
        cx.window_handle(window, move |handle| Msg::Asks(key, wanted, then, handle));
    }

    fn save(&mut self, at: usize, then: Option<Next>, cx: &mut Cx<Msg>) {
        let sheet = &self.sheets[at];
        match sheet.file.clone().filter(|path| Form::of(path).is_some()) {
            Some(path) => self.write(at, path, then, cx),
            None => self.save_as(at, then, cx),
        }
    }

    fn save_as(&mut self, at: usize, then: Option<Next>, cx: &mut Cx<Msg>) {
        let sheet = &self.sheets[at];
        let form = sheet.kind;
        let stem = match &sheet.file {
            Some(path) => path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            None => "Untitled".into(),
        };
        let name = match &sheet.file {
            Some(path) if Form::of(path).is_some() => called(path),
            _ => format!("{stem}.{}", form.endings()[0]),
        };
        self.choose(at, Wanted::Save(name, form), then, cx);
    }

    /// Shows the print window. It belongs to this one.
    fn print(&mut self, at: usize, cx: &mut Cx<Msg>) {
        self.sheets[at].busy = Some("Print the picture.");
        let key = self.sheets[at].key.clone();
        cx.window_handle(key.clone(), move |handle| Msg::Prints(key, handle));
    }

    fn write(&mut self, at: usize, path: PathBuf, then: Option<Next>, cx: &mut Cx<Msg>) {
        let tools = &self.tools;
        let sheet = &mut self.sheets[at];
        sheet.finish(tools);
        sheet.busy = Some("Saving the picture…");
        let image = sheet.whole(tools);
        let (key, id) = (sheet.key.clone(), sheet.doc.id());
        let form = Form::of(&path).unwrap_or_default();
        cx.work(move || {
            let written = files::encode(image.all(), form, false);
            let done = written.and_then(|bytes| files::write(&path, &bytes));
            Msg::Written(key, id, path, then, done)
        });
    }

    /// Does this, or asks first if something would be lost.
    fn after_saving(&mut self, at: usize, next: Next, cx: &mut Cx<Msg>) {
        if self.sheets[at].is_changed() {
            self.sheets[at].dialog = Some(Dialog::Unsaved(next));
        } else {
            self.go_on(at, next, cx);
        }
    }

    fn go_on(&mut self, at: usize, next: Next, cx: &mut Cx<Msg>) {
        match next {
            Next::Close if self.copying => self.closing.push(self.sheets[at].key.clone()),
            Next::Close => {
                self.sheets.remove(at);
            }
            Next::New => {
                let sheet = &mut self.sheets[at];
                let paper = Image::plain(NEW.0, NEW.1, self.tools.colors[1]);
                sheet.show(paper, None, Form::Png);
                sheet.zoom = Some(1.0);
                sheet.marks = false;
            }
            Next::Open => self.choose(at, Wanted::Open, None, cx),
        }
    }

    fn copy(&mut self, at: usize, cx: &mut Cx<Msg>) {
        let sheet = &mut self.sheets[at];
        if let Some(writing) = sheet.writing()
            && !writing.marked_text().is_empty()
        {
            cx.copy(writing.marked_text());
            return;
        }
        let flat = sheet.copied(&self.tools);
        self.copying = true;
        cx.work(move || Msg::Copied(files::encode(flat, Form::Png, true)));
    }

    /// What a menu or a key asks for. False if it is something else.
    fn command(&mut self, at: usize, id: &str, cx: &mut Cx<Msg>) -> bool {
        let tools = &mut self.tools;
        let sheet = &mut self.sheets[at];
        if let Some(tool) = Tool::ALL
            .iter()
            .find(|tool| id.strip_prefix("paint.tool.") == Some(tool.key()))
        {
            // What is selected stays while somebody only looks for the next tool of the same kind.
            match tool.selects() && tools.tool.selects() {
                true => sheet.finish(tools),
                false => sheet.settle(tools),
            }
            if *tool == Tool::Pick {
                tools.temporarily(*tool);
            } else {
                tools.usual.tool = None;
                tools.choose(*tool);
            }
            cx.focus(sheet.key.as_str(), CANVAS);
            return true;
        }
        if let Some(zoom) = id.strip_prefix("paint.zoom.") {
            let zoom = zoom.parse::<f64>().unwrap_or(100.0) / 100.0;
            let step = crate::tools::ZOOMS
                .iter()
                .find(|step| (*step - zoom).abs() < 0.006);
            sheet.zoom_to(*step.unwrap_or(&1.0), sheet.middle());
            return true;
        }
        let number = |of: &str| id.strip_prefix(of).and_then(|rest| rest.parse::<u8>().ok());
        if let Some(line) = number("paint.line.") {
            tools.usual.line = None;
            tools.line = line;
        } else if let Some(size) = number("paint.eraser.").filter(|size| ERASERS.contains(size)) {
            tools.eraser = size;
        } else if let Some(size) = number("paint.spray.").filter(|size| SPRAYS.contains(size)) {
            tools.spray = size;
        } else if let Some((tip, size)) = id
            .strip_prefix("paint.brush.")
            .and_then(|rest| rest.split_once('.'))
        {
            tools.usual.brush = None;
            tools.brush = (tip.parse().unwrap_or(0), size.parse().unwrap_or(0));
            *tools = std::mem::take(tools).checked();
        } else {
            return self.other_command(at, id, cx);
        }
        sheet.changed();
        true
    }

    fn other_command(&mut self, at: usize, id: &str, cx: &mut Cx<Msg>) -> bool {
        let tools = &mut self.tools;
        let sheet = &mut self.sheets[at];
        match id {
            "paint.new" => self.after_saving(at, Next::New, cx),
            "paint.open" => self.after_saving(at, Next::Open, cx),
            "paint.save" => self.save(at, None, cx),
            "paint.save-as" => {
                sheet.finish(tools);
                self.save_as(at, None, cx);
            }
            "paint.print" => self.print(at, cx),
            "paint.undo" => sheet.undo(tools),
            "paint.redo" => sheet.redo(tools),
            "paint.copy" => self.copy(at, cx),
            "paint.cut" => {
                let marked = sheet
                    .writing()
                    .map(|writing| !writing.marked_text().is_empty());
                self.copy(at, cx);
                match marked {
                    Some(true) => _ = self.sheets[at].type_text("", &self.tools),
                    Some(false) => {}
                    None => self.sheets[at].clear_selected(&self.tools),
                }
            }
            "paint.paste" if sheet.writing().is_some() => cx.paste(sheet.key.as_str(), CANVAS),
            "paint.paste" => cx.paste_as(sheet.key.as_str(), CANVAS, TAKES),
            "paint.clear-selection" => sheet.clear_selected(tools),
            "paint.select-all" => {
                if sheet.writing().is_some() {
                    let press = KeyPress::new(Key::Char('a'), Mods::CTRL);
                    sheet.key(&press, tools);
                } else {
                    sheet.select_all(tools);
                }
            }
            "paint.crop" => sheet.crop(tools),
            "paint.fit" => {
                sheet.zoom = None;
                sheet.changed();
            }
            "paint.zoom-in" => sheet.zoom_by(1.0, sheet.middle()),
            "paint.zoom-out" => sheet.zoom_by(-1.0, sheet.middle()),
            "paint.grid" => tools.grid = !tools.grid,
            "paint.turn.across" => sheet.turn(Turn::Across, tools),
            "paint.turn.down" => sheet.turn(Turn::Down, tools),
            "paint.turn.right" => sheet.turn(Turn::Right, tools),
            "paint.turn.left" => sheet.turn(Turn::Left, tools),
            "paint.turn.half" => sheet.turn(Turn::Half, tools),
            "paint.stretch" => {
                sheet.finish(tools);
                sheet.dialog = Some(Dialog::Stretch {
                    across: 100.0,
                    down: 100.0,
                    together: true,
                });
            }
            "paint.invert" => sheet.invert(tools),
            "paint.attributes" => {
                sheet.finish(tools);
                let image = sheet.doc.image();
                sheet.dialog = Some(Dialog::Size {
                    width: f64::from(image.width()),
                    height: f64::from(image.height()),
                });
            }
            "paint.clear" => sheet.clear(tools),
            "paint.covers" => tools.covers = !tools.covers,
            "paint.opaque" | "paint.transparent" => {
                let covers = match tools.tool {
                    Tool::Text => &mut tools.text_covers,
                    _ => &mut tools.covers,
                };
                *covers = id == "paint.opaque";
            }
            "paint.filling.outline" | "paint.filling.both" | "paint.filling.solid" => {
                tools.usual.filling = None;
                tools.filling = match id {
                    "paint.filling.outline" => crate::shapes::Filling::Outline,
                    "paint.filling.both" => crate::shapes::Filling::Both,
                    _ => crate::shapes::Filling::Solid,
                };
            }
            "paint.edit-color" => {
                let place = tools
                    .palette
                    .iter()
                    .position(|color| *color == tools.colors[0]);
                sheet.dialog = Some(Dialog::color(0, place, tools.colors[0]));
            }
            "paint.swap" | "paint.colors" => {
                tools.usual.ink = None;
                tools.colors.swap(0, 1);
            }
            "paint.first-colors" => tools.palette = first_palette(),
            "paint.about" => {
                cx.spawn(async { Msg::AboutOpened(open_about().await) });
            }
            _ => return false,
        }
        if let Some(sheet) = self.sheets.get_mut(at) {
            sheet.changed();
        }
        true
    }

    fn dialog_event(&mut self, at: usize, event: &Event, cx: &mut Cx<Msg>) {
        let Some(dialog) = &mut self.sheets[at].dialog else {
            return;
        };
        let outcome = dialog.event(&event.id, &event.what);
        if outcome == Outcome::Stays {
            return;
        }
        self.sheets[at].dialog = None;
        let tools = &mut self.tools;
        match outcome {
            Outcome::Stays | Outcome::Closes => {}
            Outcome::Save(next) => self.save(at, Some(next), cx),
            Outcome::DontSave(next) => {
                self.sheets[at].give_up(tools);
                self.go_on(at, next, cx);
            }
            Outcome::Stretch(across, down) => {
                if (across, down) != (100.0, 100.0) {
                    self.sheets[at].stretch((across, down), tools);
                }
            }
            Outcome::Size(width, height) => self.sheets[at].resize(width, height, tools),
            Outcome::Color(slot, place, color) => {
                if slot == 0 {
                    tools.usual.ink = None;
                }
                tools.colors[slot] = color;
                if let Some(own) = place.and_then(|place| tools.palette.get_mut(place)) {
                    *own = color;
                }
                self.sheets[at].changed();
                cx.preferences_changed();
            }
            Outcome::SaveAnyway(path, then) => self.write(at, path, then, cx),
        }
    }

    fn color_event(&mut self, at: usize, id: &str, what: &serde_json::Value) {
        let place = id
            .strip_prefix("paint.color.")
            .and_then(|at| at.parse::<usize>().ok());
        let color = place.and_then(|place| self.tools.palette.get(place).copied());
        if let (Some(place), Some(color)) = (place, color) {
            let slot = usize::from(what["right"] == true);
            if slot == 0 {
                self.tools.usual.ink = None;
            }
            self.tools.colors[slot] = color;
            if what["edit"] == true {
                self.sheets[at].dialog = Some(Dialog::color(slot, Some(place), color));
            }
        }
        self.sheets[at].changed();
    }

    fn act(&mut self, at: usize, act: &Act, cx: &mut Cx<Msg>) {
        if let Act::Drop(files) = act {
            let files = files
                .iter()
                .filter(|file| crate::outside::path(file).is_some());
            return self.open(files.cloned().collect(), cx);
        }
        let sheet = &mut self.sheets[at];
        let sprayed = sheet.is_spraying();
        let before = (self.tools.colors, self.tools.usual.ink, self.tools.mark);
        sheet.act(act, &mut self.tools);
        if before != (self.tools.colors, self.tools.usual.ink, self.tools.mark) {
            cx.preferences_changed();
        }
        if sheet.is_spraying() && !sprayed {
            cx.after(PUFF, Msg::Puff(sheet.key.clone(), sheet.sprays));
        }
    }

    /// The file that somebody chose to save in.
    fn save_in(
        &mut self,
        at: usize,
        path: &Path,
        form: Option<Form>,
        then: Option<Next>,
        cx: &mut Cx<Msg>,
    ) {
        let mut path = path.to_owned();
        if Form::of(&path).is_none() {
            // Without a known ending, no program would know what is in it.
            let mut name = path.file_name().unwrap_or_default().to_owned();
            name.push(format!(".{}", form.unwrap_or_default().endings()[0]));
            path.set_file_name(name);
            if path.symlink_metadata().is_ok() {
                // Nobody was asked whether this one may be replaced.
                self.sheets[at].dialog = Some(Dialog::Problem {
                    title: format!("{} is there already", called(&path)),
                    text: "Choose another name, or that one to replace it.".into(),
                });
                return;
            }
        }
        let keeps = Form::of(&path).is_some_and(Form::keeps_see_through);
        if !keeps && self.sheets[at].whole(&self.tools).is_see_through() {
            self.sheets[at].dialog = Some(Dialog::SeeThrough { path, then });
            return;
        }
        self.write(at, path, then, cx);
    }

    /// Has the desktop ask before the computer shuts down, as long as something isn't saved.
    fn hold(&mut self, cx: &mut Cx<Msg>) {
        let mut changed = self.sheets.iter().filter(|sheet| sheet.is_changed());
        let why = match (changed.next(), changed.count()) {
            (None, _) => None,
            (Some(one), 0) => Some(format!("{} isn't saved", one.name())),
            (Some(_), more) => Some(format!("{} pictures aren't saved", more + 1)),
        };
        if why == self.unsaved {
            return;
        }
        self.unsaved.clone_from(&why);
        match why {
            Some(why) => {
                let held = self.outside.hold(why.clone());
                cx.spawn(async move { Msg::Held(why, held.await) });
            }
            None => self.hold = None,
        }
    }

    /// Writes what isn't saved into drafts, a moment after the last change, and takes away those that nobody needs any more.
    fn keep(&mut self, cx: &mut Cx<Msg>) {
        let changed = |window: &String| {
            let sheet = self.sheets.iter().find(|sheet| sheet.key == *window);
            sheet.is_some_and(Sheet::is_changed)
        };
        let drafts = &self.drafts;
        self.drafted.retain(|window, _| {
            let stays = changed(window);
            if !stays {
                drafts.remove(window);
            }
            stays
        });
        if !self.drafting && self.not_drafted().next().is_some() {
            self.drafting = true;
            cx.after(SOON, Msg::Draft);
        }
    }

    /// Those with something that is in no file and in no draft.
    fn not_drafted(&self) -> impl Iterator<Item = &Sheet> {
        self.sheets.iter().filter(|sheet| {
            sheet.doc.is_changed() && self.drafted.get(&sheet.key) != Some(&sheet.doc.id())
        })
    }

    /// What follows from every change: the desktop knows whether something isn't saved, and the view scrolls after the picture
    /// has got another size on the screen.
    fn follow(&mut self, cx: &mut Cx<Msg>) {
        self.hold(cx);
        self.keep(cx);
        for sheet in &mut self.sheets {
            if let Some(by) = sheet.scroll_by.take() {
                cx.scroll_by(sheet.key.as_str(), VIEW, by);
            }
        }
    }
}

/// The window that asks something, and the one it belongs to.
fn dialog_of(key: &str) -> String {
    format!("{key}.dialog")
}

impl App for Paint {
    type Msg = Msg;
    const PREFERENCES: &'static str = "paint";

    fn preferences(&self) -> serde_json::Value {
        serde_json::json!(self.tools.chosen())
    }

    fn set_preferences(&mut self, cx: &mut Cx<Msg>) {
        let tools = cx.preferences_as::<Tools>().checked();
        if self.tools.chosen() != tools {
            self.tools = tools;
            for sheet in &mut self.sheets {
                sheet.changed();
            }
        }
    }

    fn windows(&self) -> Vec<WindowSpec> {
        let mut all = Vec::new();
        for sheet in &self.sheets {
            let (width, height) = view::window_size();
            let title = format!("{} - {}", sheet.name(), APP.name);
            all.push(
                WindowSpec::new(sheet.key.as_str(), title, width, height).min_size(380.0, 380.0),
            );
            if let Some(dialog) = &sheet.dialog {
                all.push(dialog.window(dialog_of(&sheet.key), &sheet.key));
            }
        }
        all
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        if let Some(at) = self.at(window) {
            return view::main_view(self, &self.sheets[at], cx);
        }
        let sheet = self
            .sheets
            .iter()
            .find(|sheet| dialog_of(&sheet.key) == window);
        match sheet.and_then(|sheet| Some((sheet, sheet.dialog.as_ref()?))) {
            Some((sheet, dialog)) => dialog.view(sheet, &self.tools, cx),
            None => View::new(),
        }
    }

    fn menu(&self, window: &str, id: &str) -> Vec<MenuItem> {
        match self.at(window) {
            Some(at) if id == "paint.selection" => view::selection_menu(&self.sheets[at]),
            _ => Vec::new(),
        }
    }

    fn not_yet(&self, window: &str) -> bool {
        // Opens with the picture that is being read, and not with an empty sheet before.
        self.at(window).is_some_and(|at| {
            let sheet = &self.sheets[at];
            sheet.busy.is_some() && sheet.file.is_none() && sheet.doc.is_untouched()
        })
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        let Some(at) = self.at(&event.window) else {
            let of = |sheet: &Sheet| dialog_of(&sheet.key) == event.window;
            if let Some(at) = self.sheets.iter().position(of) {
                self.dialog_event(at, &event, cx);
                self.follow(cx);
            }
            return;
        };
        match (event.id.as_str(), &event.what) {
            (_, What::Close) => {
                // While a file is being written, the window waits for the end of that.
                if self.sheets[at].busy.is_none() {
                    self.after_saving(at, Next::Close, cx);
                }
            }
            (CANVAS, What::Custom(act)) => {
                if let Ok(act) = serde_json::from_value::<Act>(act.clone()) {
                    self.act(at, &act, cx);
                }
            }
            (CANVAS, What::Paste(text)) => _ = self.sheets[at].type_text(text, &self.tools),
            (CANVAS, What::PasteAs { form, data }) => {
                let (form, data) = (form.clone(), data.clone());
                let key = self.sheets[at].key.clone();
                self.sheets[at].busy = Some("Pasting the picture…");
                cx.work(move || Msg::Pasted(key, pasted(&form, &data)));
            }
            ("paint.letters", What::Change(Value::Choice(to))) => {
                self.tools.usual.letters = None;
                self.tools.letters = LETTERS.get(*to).copied().unwrap_or(24);
                cx.preferences_changed();
                self.sheets[at].changed();
            }
            ("paint.bold", What::Change(Value::Bool(on))) => {
                self.tools.bold = *on;
                cx.preferences_changed();
                self.sheets[at].changed();
            }
            (id, What::Custom(what)) => {
                self.color_event(at, id, what);
                cx.preferences_changed();
            }
            (id, What::Activate) => {
                let before = self.tools.chosen();
                self.command(at, id, cx);
                if self.tools.chosen() != before {
                    cx.preferences_changed();
                }
            }
            (_, What::Cancel) => self.sheets[at].give_up(&self.tools),
            (_, What::Key(press)) => _ = self.sheets[at].key(press, &self.tools),
            _ => {}
        }
        if event.id != CANVAS
            && self
                .at(&event.window)
                .is_some_and(|at| self.sheets[at].writing().is_some())
        {
            // Whoever makes the letters larger goes on writing, and the space bar belongs to the text.
            cx.focus(event.window.as_str(), CANVAS);
        }
        self.follow(cx);
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        let problem = |title: String, text: String| Some(Dialog::Problem { title, text });
        match message {
            Msg::Read(key, path, marks, read) => {
                let Some(at) = self.at(&key) else { return };
                let sheet = &mut self.sheets[at];
                sheet.busy = None;
                match read {
                    Ok(flat) => {
                        if marks {
                            self.tools.mark_on(flat.width.max(flat.height));
                        }
                        sheet.marks = marks;
                        let form = Form::of(&path).unwrap_or_default();
                        sheet.show(Image::from_flat(&flat), Some(path), form);
                        cx.focus(key, CANVAS);
                    }
                    Err(why) => {
                        sheet.dialog = problem(format!("{} can't be opened", called(&path)), why);
                    }
                }
            }
            Msg::Copied(ready) => {
                self.copying = false;
                match ready {
                    Ok(bytes) => {
                        cx.copy_as(Carried::new("image/png", bytes));
                        self.lends = true;
                    }
                    Err(why) => tracing::error!("Nothing was copied: {why}"),
                }
                let closing = std::mem::take(&mut self.closing);
                self.sheets.retain(|sheet| !closing.contains(&sheet.key));
            }
            Msg::Pasted(key, read) => {
                let Some(at) = self.at(&key) else { return };
                let sheet = &mut self.sheets[at];
                sheet.busy = None;
                match read {
                    Ok(flat) => sheet.paste(flat, &mut self.tools),
                    Err(why) => sheet.dialog = problem("This can't be pasted".into(), why),
                }
            }
            Msg::Asks(key, wanted, then, handle) => {
                let Some(at) = self.at(&key) else { return };
                let own = self.sheets[at].file.as_deref().and_then(Path::parent);
                let folder = own.map(Path::to_owned).or_else(pictures);
                let outside = self.outside.clone();
                cx.work(move || {
                    let chosen = outside.choose(wanted.clone(), folder, handle);
                    Msg::Chosen(key, wanted, then, chosen)
                });
            }
            Msg::Chosen(key, wanted, then, chosen) => {
                let Some(at) = self.at(&key) else { return };
                self.sheets[at].busy = None;
                match (chosen, wanted) {
                    (Ok(None), _) => {}
                    (Ok(Some((path, _))), Wanted::Open) => self.read(at, path, false, cx),
                    (Ok(Some((path, form))), Wanted::Save(..)) => {
                        self.save_in(at, &path, form, then, cx);
                    }
                    (Err(why), _) => {
                        self.sheets[at].dialog = problem("No file can be chosen now".into(), why);
                    }
                }
            }
            Msg::Prints(key, handle) => {
                let Some(at) = self.at(&key) else { return };
                let tools = &self.tools;
                let sheet = &mut self.sheets[at];
                sheet.finish(tools);
                let title = sheet.file.as_deref().map_or("Untitled".into(), called);
                let (image, outside) = (sheet.whole(tools), self.outside.clone());
                cx.work(move || Msg::Printed(key, outside.print(title, image.all(), handle)));
            }
            Msg::Printed(key, done) => {
                let Some(at) = self.at(&key) else { return };
                self.sheets[at].busy = None;
                if let Err(why) = done {
                    tracing::warn!("{why}");
                    let why = "Your picture is still here. Try it again.".into();
                    let what = "The print window didn’t open".into();
                    self.sheets[at].dialog = problem(what, why);
                }
            }
            Msg::Written(key, id, path, then, done) => {
                let Some(at) = self.at(&key) else { return };
                let sheet = &mut self.sheets[at];
                sheet.busy = None;
                if let Err(why) = done {
                    sheet.dialog = problem(format!("{} wasn't saved", called(&path)), why);
                    return;
                }
                sheet.kind = Form::of(&path).unwrap_or_default();
                sheet.file = Some(path);
                sheet.doc.is_saved(id);
                if let Some(next) = then {
                    self.go_on(at, next, cx);
                }
            }
            Msg::Puff(key, spray) => {
                let Some(at) = self.at(&key) else { return };
                if self.sheets[at].puff(spray) {
                    cx.after(PUFF, Msg::Puff(key, spray));
                }
            }
            Msg::Held(why, held) => match held {
                Ok(hold) if self.unsaved.as_ref() == Some(&why) => self.hold = Some(hold),
                // Everything is saved by now, or there is another reason.
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!("Nobody will ask before the computer shuts down: {error}");
                }
            },
            Msg::Draft => {
                let tools = &self.tools;
                let of = |sheet: &Sheet| {
                    let window = sheet.key.clone();
                    (window, sheet.about(), sheet.whole(tools), sheet.doc.id())
                };
                let all: Vec<_> = self.not_drafted().map(of).collect();
                let drafts = self.drafts.clone();
                cx.work(move || {
                    let write = |(window, about, image, id): (String, About, Image, u64)| {
                        if let Err(error) = drafts.keep(&window, &about, &image) {
                            tracing::warn!("A draft can't be written: {error}");
                        }
                        (window, id)
                    };
                    Msg::Drafted(all.into_iter().map(write).collect())
                });
            }
            Msg::Drafted(written) => {
                self.drafting = false;
                self.drafted.extend(written);
            }
            Msg::AboutOpened(opened) => {
                if let Err(error) = opened {
                    tracing::warn!("System Properties can't be opened: {error}");
                }
            }
        }
        self.follow(cx);
    }

    fn called(&mut self, files: Vec<String>, cx: &mut Cx<Msg>) {
        self.open(files, cx);
    }

    fn clipboard(&mut self, holds: Holds, _: &mut Cx<Msg>) {
        self.can_paste = holds.picture || holds.files;
        self.lends = holds.own;
    }

    /// What was copied stays on the clipboard after the window is closed, until somebody copies something else.
    fn stays_without_windows(&self) -> bool {
        self.lends || self.copying
    }

    fn outlives_desktop(&self) -> bool {
        self.sheets.iter().any(Sheet::is_changed)
    }

    fn save(&self) -> serde_json::Value {
        let files = self.sheets.iter().filter(|sheet| !sheet.is_changed());
        let files = files.filter_map(|sheet| Some((sheet.key.clone(), sheet.file.clone()?)));
        let saved = Saved {
            files: files.collect(),
            session: session(),
        };
        serde_json::to_value(saved).unwrap_or_default()
    }
}

/// The session ends, or the desktop is replaced. What was drawn last isn't in a draft yet, and a text may not be finished.
impl Drop for Paint {
    fn drop(&mut self) {
        for sheet in &mut self.sheets {
            sheet.finish(&self.tools);
        }
        for sheet in self.not_drafted() {
            let image = sheet.whole(&self.tools);
            if let Err(error) = self.drafts.keep(&sheet.key, &sheet.about(), &image) {
                tracing::error!("What was drawn last in {} is lost: {error}", sheet.name());
            }
        }
    }
}

async fn open_about() -> zbus::Result<u32> {
    let bus = zbus::Connection::session().await?;
    let session = doma_bus::SessionProxy::new(&bus).await?;
    session.open("about", &[], "").await
}

/// Where pictures are.
fn pictures() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let pictures = home.join("Pictures");
    Some(if pictures.is_dir() { pictures } else { home })
}

/// A picture from the clipboard, or from a file that was copied.
fn pasted(form: &str, data: &[u8]) -> Result<Flat, String> {
    if form != FILES {
        return files::decode(data);
    }
    let text = String::from_utf8_lossy(data);
    let first = text
        .lines()
        .find_map(|line| crate::outside::path(line.trim()));
    files::read(&first.ok_or("There is no file on the clipboard.")?)
}
