//! The texts that are open, and what happens to them.

use std::{
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use doma_printing::window;
use doma_toolkit::*;
use serde::{Deserialize, Serialize};

use crate::{
    drafts::{About, Drafts},
    file::{self, Opened, Refused, Stamp},
    format::{self, Ends, Format},
    outside::{Answer, Ask, Outside},
};

pub const APP: AppInfo = AppInfo {
    id: "notepad",
    name: "Notepad",
};
/// The control with the text.
pub const TEXT: &str = "notepad.text";
pub(crate) const WHAT: &str = "notepad.find.what";
pub(crate) const WITH: &str = "notepad.find.with";

/// Most files are open before that. Then the window comes with its text in it, and otherwise it says what it waits for.
const PATIENCE: Duration = Duration::from_millis(300);
/// From a change until it is in the draft.
const SOON: Duration = Duration::from_secs(1);
/// The sizes of letters, in logical pixels.
const SIZES: [u16; 12] = [9, 10, 11, 12, 13, 14, 16, 18, 21, 24, 32, 48];
const USUAL: u16 = 12;

pub enum Msg {
    Opened(u64, Result<Opened, String>),
    /// It takes long.
    Show(u64),
    Saved(u64, Box<Written>, Result<Stamp, Refused>),
    Picked(u64, Ask, Result<Answer, String>),
    /// The window has a name that the print window knows.
    Prints(u64, String),
    Printed(u64, Result<(), String>),
    /// Time to write a draft.
    Keep(u64),
    Kept(u64, u64, Duration),
    Recent(Vec<PathBuf>),
    Held,
}

/// What was written into a file.
#[derive(Debug, Clone)]
pub struct Written {
    file: PathBuf,
    format: Format,
    /// The state of the text.
    state: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage {
    /// Its window isn't there yet, or says that it is being opened.
    Opening {
        hidden: bool,
    },
    /// Only its question shows.
    Asking,
    Ready,
}

/// What a window asks or says.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Asking {
    /// Something would be lost.
    Close,
    /// Somebody else has changed the file, and so has this window.
    Changed,
    /// The same, noticed while saving.
    Overwrite,
    /// The encoding doesn't have this letter.
    Letter(char),
    NotText,
    GoTo(f64),
    /// The disk doesn’t take the text, and why.
    CantSave(String),
    /// What went wrong, and why.
    Trouble(String, String),
}

/// What the strip below the text looks for.
#[derive(Debug, Clone, Default)]
pub(crate) struct Finding {
    pub what: String,
    pub with: String,
    pub case: bool,
    pub replaces: bool,
    pub shown: bool,
    /// Instead of "Find:".
    pub said: Option<String>,
}

pub(crate) struct Doc {
    pub number: u64,
    pub file: Option<PathBuf>,
    pub paper: Rc<Paper>,
    pub format: Format,
    /// What the file was like when it was read or written.
    stamp: Option<Stamp>,
    /// What somebody was already asked about.
    seen: Option<Stamp>,
    /// The text and the format that the file has. `None` if it has neither, as after a crash.
    saved: Option<(u64, Format)>,
    pub stage: Stage,
    pub finding: Finding,
    pub asking: Option<Asking>,
    /// It can only be read.
    pub fixed: bool,
    no_text: bool,
    /// The file belongs to somebody else, or nobody may write it.
    pub guarded: bool,
    pub saving: bool,
    /// A dialog for files or the print window is open.
    picking: bool,
    /// Closes once it is saved.
    closes: bool,
    /// The name of its draft.
    draft: String,
    /// The state that is in the draft.
    drafted: Option<u64>,
    /// A draft is written soon, or right now.
    drafts: bool,
    /// What was selected before the desktop was replaced, until the file is read.
    returns_to: Option<Range<usize>>,
    /// The line that somebody wants to see once the file is there, from 1.
    goes_to: Option<usize>,
}

/// Later ones sort behind earlier ones, and none has the name of another.
fn draft_name() -> String {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    format!("{:015}-{count:05}", jiff::Timestamp::now().as_millisecond())
}

impl Doc {
    fn new(number: u64) -> Doc {
        let paper = Rc::new(Paper::default());
        Doc {
            number,
            file: None,
            format: Format::default(),
            stamp: None,
            seen: None,
            saved: Some((paper.state(), Format::default())),
            paper,
            stage: Stage::Ready,
            finding: Finding::default(),
            asking: None,
            fixed: false,
            no_text: false,
            guarded: false,
            saving: false,
            picking: false,
            closes: false,
            draft: draft_name(),
            drafted: None,
            drafts: false,
            returns_to: None,
            goes_to: None,
        }
    }

    pub fn key(&self) -> String {
        format!("text.{}", self.number)
    }

    pub fn asks_key(&self) -> String {
        format!("asks.{}", self.number)
    }

    pub fn name(&self) -> String {
        let name = self.file.as_deref().and_then(Path::file_name);
        name.map_or("Untitled".into(), |name| {
            name.to_string_lossy().into_owned()
        })
    }

    /// Something would be lost with the window.
    pub fn is_changed(&self) -> bool {
        if self.fixed || self.stage != Stage::Ready {
            return false;
        }
        let is_nothing = self.file.is_none() && self.paper.is_empty();
        let is_saved = |(state, format): &(u64, Format)| {
            *state == self.paper.state() && *format == self.format
        };
        !is_nothing && !self.saved.as_ref().is_some_and(is_saved)
    }

    /// Nobody has done anything with it, so a file can open in its window.
    fn is_fresh(&self) -> bool {
        self.stage == Stage::Ready
            && self.file.is_none()
            && self.paper.is_empty()
            && self.asking.is_none()
            && !self.picking
    }

    /// A picture or a program, which nobody should write as a text.
    pub fn is_no_text(&self) -> bool {
        self.fixed && self.no_text
    }

    /// Its draft isn't needed any more, not even one that is being written right now.
    fn let_draft_go(&mut self, drafts: &Drafts) {
        drafts.remove(&self.draft);
        (self.draft, self.drafted) = (draft_name(), None);
    }

    fn folder(&self) -> Option<PathBuf> {
        Some(self.file.as_ref()?.parent()?.to_path_buf())
    }

    fn about(&self) -> About {
        About {
            file: self.file.clone(),
            format: self.format.clone(),
            stamp: self.stamp,
            selected: Some(self.paper.selected()),
        }
    }

    /// The text in the parts that a file with this format gets.
    fn parts(&self, format: &Format) -> Vec<Arc<str>> {
        let parts = self.paper.parts();
        if self.format.ends == Ends::Mixed && format.ends != Ends::Mixed {
            return vec![format::even(&parts.concat()).into()];
        }
        parts
    }
}

/// How texts are shown. It belongs to the person, and all windows have the same.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub(crate) struct Settings {
    pub wrap: bool,
    /// All letters are equally wide.
    pub even: bool,
    pub size: u16,
    pub status: bool,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            wrap: true,
            even: false,
            size: USUAL,
            status: true,
        }
    }
}

impl Settings {
    pub fn letters(self) -> Letters {
        Letters {
            style: if self.even { Type::Mono } else { Type::Body },
            size: Some(self.size),
        }
    }

    fn at(self) -> usize {
        SIZES
            .partition_point(|size| *size < self.size)
            .min(SIZES.len() - 1)
    }

    pub fn is_largest(self) -> bool {
        self.at() == SIZES.len() - 1
    }

    pub fn is_smallest(self) -> bool {
        self.at() == 0
    }
}

/// What Notepad remembers.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
struct Saved {
    /// The files that were open. They open again if the desktop was replaced meanwhile, and not at the next sign-in.
    files: Vec<PathBuf>,
    /// What was selected in each of them, in the same order.
    selected: Vec<Range<usize>>,
    session: Option<String>,
}

fn session() -> Option<String> {
    std::env::var("XDG_SESSION_ID").ok()
}

pub struct Notepad {
    outside: Arc<dyn Outside>,
    drafts: Drafts,
    pub(crate) docs: Vec<Doc>,
    pub(crate) settings: Settings,
    pub(crate) recent: Vec<PathBuf>,
    /// Why the computer should wait, as somebody was told last.
    held: Option<String>,
}

type Context<'a> = Cx<'a, Msg>;

impl Notepad {
    pub fn new(outside: Arc<dyn Outside>, start: Start, cx: &mut Context) -> Notepad {
        let saved: Saved = start.saved_as();
        let mut own = Notepad {
            drafts: Drafts::new(outside.drafts()),
            outside,
            docs: Vec::new(),
            settings: cx.preferences_as(),
            recent: Vec::new(),
            held: None,
        };
        for (id, about, text) in own.drafts.read() {
            let mut doc = Doc::new(own.free_number());
            doc.draft = id;
            (doc.file, doc.format, doc.stamp) = (about.file, about.format, about.stamp);
            doc.paper.set(Prepared::new(&text));
            // Whoever has typed goes on at the end.
            doc.paper
                .select(about.selected.unwrap_or(usize::MAX..usize::MAX));
            doc.drafted = Some(doc.paper.state());
            doc.saved = None;
            own.docs.push(doc);
        }
        if saved.session.is_some() && saved.session == session() {
            let mut selected = saved.selected.into_iter();
            for file in saved.files {
                own.open(file.clone(), None, cx);
                let mut docs = own.docs.iter_mut();
                if let Some(doc) = docs.rfind(|doc| doc.file.as_ref() == Some(&file)) {
                    doc.returns_to = selected.next();
                }
            }
        }
        own.open_all(start.args, cx);
        if own.docs.is_empty() {
            own.docs.push(Doc::new(1));
        }
        own.look_for_recent(cx);
        own.hold(cx);
        own
    }

    fn open_all(&mut self, files: Vec<String>, cx: &mut Context) {
        let mut line = None;
        for file in files {
            if let Some(number) = file.strip_prefix(crate::LINE) {
                line = number.parse().ok();
                continue;
            }
            let file = crate::outside::path(&file).unwrap_or_else(|| file.into());
            self.open(file.clone(), None, cx);
            let line = line.take();
            let mut docs = self.docs.iter_mut();
            if let Some(doc) = docs.find(|doc| doc.file.as_ref() == Some(&file)) {
                match (line, doc.stage) {
                    (Some(line), Stage::Ready) => doc.paper.go_to_line(line),
                    _ => doc.goes_to = line,
                }
            }
        }
    }

    /// The smallest one that nobody has. The toolkit remembers by it where a window was.
    fn free_number(&self) -> u64 {
        let is_free = |number: &u64| self.docs.iter().all(|doc| doc.number != *number);
        (1..).find(is_free).unwrap_or(1)
    }

    pub(crate) fn doc(&self, window: &str) -> Option<&Doc> {
        let number = window.split_once('.')?.1.parse::<u64>().ok()?;
        self.docs.iter().find(|doc| doc.number == number)
    }

    fn at(&mut self, number: u64) -> Option<&mut Doc> {
        self.docs.iter_mut().find(|doc| doc.number == number)
    }

    fn new_text(&mut self) {
        let number = self.free_number();
        self.docs.push(Doc::new(number));
    }

    /// Opens a file in a window of its own, or in this one if nothing is in there.
    fn open(&mut self, file: PathBuf, from: Option<u64>, cx: &mut Context) {
        if let Some(doc) = self
            .docs
            .iter()
            .find(|doc| doc.file.as_ref() == Some(&file))
        {
            cx.raise(doc.key());
            return;
        }
        let fresh = from.filter(|from| {
            self.docs
                .iter()
                .any(|doc| doc.number == *from && doc.is_fresh())
        });
        let number = fresh.unwrap_or_else(|| {
            let number = self.free_number();
            self.docs.push(Doc::new(number));
            number
        });
        let hidden = fresh.is_none();
        if let Some(doc) = self.at(number) {
            doc.file = Some(file);
            doc.stage = Stage::Opening { hidden };
        }
        cx.after(PATIENCE, Msg::Show(number));
        self.read(number, None, cx);
    }

    /// Reads the file of a window, or reads it again.
    fn read(&mut self, number: u64, encoding: Option<String>, cx: &mut Context) {
        let Some(file) = self.at(number).and_then(|doc| doc.file.clone()) else {
            return;
        };
        cx.work(move || Msg::Opened(number, file::open(&file, encoding.as_deref())));
    }

    fn opened(&mut self, number: u64, opened: Result<Opened, String>, cx: &mut Context) {
        let Some(doc) = self.docs.iter_mut().find(|doc| doc.number == number) else {
            return;
        };
        let is_new = doc.stage != Stage::Ready;
        let opened = match opened {
            Ok(opened) => opened,
            Err(why) => {
                doc.asking = Some(Asking::Trouble(
                    format!("“{}” can’t be opened.", doc.name()),
                    why,
                ));
                if is_new {
                    doc.stage = Stage::Asking;
                }
                return;
            }
        };
        doc.paper.set(opened.text);
        if let Some(selected) = doc.returns_to.take() {
            doc.paper.select(selected);
        }
        if let Some(line) = doc.goes_to.take() {
            doc.paper.go_to_line(line);
        }
        doc.format = opened.format;
        doc.stamp = opened.stamp;
        doc.saved = Some((doc.paper.state(), doc.format.clone()));
        doc.fixed = !opened.is_text || !opened.is_exact;
        doc.no_text = !opened.is_text;
        doc.guarded = !opened.is_writable;
        doc.paper.fix(doc.fixed);
        doc.asking = (!opened.is_text).then_some(Asking::NotText);
        doc.stage = if opened.is_text {
            Stage::Ready
        } else {
            Stage::Asking
        };
        doc.let_draft_go(&self.drafts);
        if opened.is_text && opened.stamp.is_some() && is_new {
            let (outside, file) = (self.outside.clone(), doc.file.clone().unwrap_or_default());
            cx.work(move || {
                outside.remember(&file);
                Msg::Recent(outside.recent())
            });
        }
    }

    // --- Saving -----------------------------------------------------------------------------------------------------

    /// Writes a text into its file, or asks for one. `force`: also over what somebody else has written there.
    fn save(&mut self, number: u64, force: bool, cx: &mut Context) {
        let Some(doc) = self.at(number).filter(|doc| !doc.saving) else {
            return;
        };
        match doc.file.clone().filter(|_| !doc.fixed) {
            Some(file) => {
                let known = (!force).then_some(doc.stamp);
                let format = doc.format.clone();
                self.write(number, file, format, known, cx);
            }
            None => self.pick_place(number, cx),
        }
    }

    fn write(
        &mut self,
        number: u64,
        file: PathBuf,
        format: Format,
        known: Option<Option<Stamp>>,
        cx: &mut Context,
    ) {
        let Some(doc) = self.at(number) else { return };
        doc.saving = true;
        let parts = doc.parts(&format);
        let written = Written {
            file,
            format,
            state: doc.paper.state(),
        };
        cx.work(move || {
            let done = file::save(&written.file, &parts, &written.format, known);
            Msg::Saved(number, Box::new(written), done)
        });
    }

    fn saved(
        &mut self,
        number: u64,
        written: Written,
        done: Result<Stamp, Refused>,
        cx: &mut Context,
    ) {
        let Some(doc) = self.docs.iter_mut().find(|doc| doc.number == number) else {
            return;
        };
        doc.saving = false;
        let stamp = match done {
            Ok(stamp) => stamp,
            Err(why) => {
                doc.closes = doc.closes && matches!(why, Refused::Changed | Refused::Letter(_));
                doc.seen = Stamp::of(&written.file);
                doc.asking = Some(match why {
                    Refused::Changed => Asking::Overwrite,
                    Refused::Letter(letter) => Asking::Letter(letter),
                    Refused::Disk(why) => Asking::CantSave(why),
                });
                return;
            }
        };
        let is_new = doc.file.as_ref() != Some(&written.file);
        if doc.format.ends == Ends::Mixed && written.format.ends != Ends::Mixed {
            // The text in the window has the ends of the file now.
            let parts = doc.parts(&written.format);
            doc.paper.set(Prepared::new(&parts.concat()));
            doc.saved = Some((doc.paper.state(), written.format.clone()));
        } else {
            doc.saved = Some((written.state, written.format.clone()));
        }
        (doc.format, doc.stamp) = (written.format, Some(stamp));
        doc.file = Some(written.file);
        doc.guarded = false;
        let closes = std::mem::take(&mut doc.closes);
        if !doc.is_changed() {
            doc.let_draft_go(&self.drafts);
        }
        if is_new {
            let (outside, file) = (self.outside.clone(), doc.file.clone().unwrap_or_default());
            cx.work(move || {
                outside.remember(&file);
                Msg::Recent(outside.recent())
            });
        }
        if closes {
            self.close(number, cx);
        }
    }

    fn pick(&mut self, number: u64, ask: Ask, cx: &mut Context) {
        let Some(doc) = self.at(number).filter(|doc| !doc.picking) else {
            return;
        };
        doc.picking = true;
        let answer = self.outside.pick(ask.clone());
        cx.spawn(async move { Msg::Picked(number, ask, answer.await) });
    }

    fn pick_place(&mut self, number: u64, cx: &mut Context) {
        let Some(doc) = self.at(number) else { return };
        let name = if doc.file.is_some() {
            doc.name()
        } else {
            "Untitled.txt".into()
        };
        let ask = Ask::Save {
            folder: doc.folder(),
            name,
            format: doc.format.clone(),
        };
        self.pick(number, ask, cx);
    }

    fn picked(&mut self, number: u64, ask: Ask, answer: Result<Answer, String>, cx: &mut Context) {
        let Some(doc) = self.at(number) else { return };
        doc.picking = false;
        let answer = answer.unwrap_or_else(|error| {
            tracing::warn!("{error}");
            doc.asking = Some(Asking::Trouble(
                "The window for choosing a file didn’t open.".into(),
                "Your text is still here. Try it again.".into(),
            ));
            Answer {
                files: Vec::new(),
                format: None,
            }
        });
        if answer.files.is_empty() {
            doc.closes = false;
            return;
        }
        match ask {
            Ask::Open { .. } => {
                for file in answer.files {
                    self.open(file, Some(number), cx);
                }
            }
            Ask::Save { format, .. } => {
                let file = answer.files.into_iter().next().unwrap_or_default();
                // The dialog has asked before it gives a name that somebody has already.
                self.write(number, file, answer.format.unwrap_or(format), None, cx);
            }
        }
    }

    // --- Printing ----------------------------------------------------------------------------------------------------

    /// Asks for a name of the window first, so that the print window can belong to it.
    fn print(&mut self, number: u64, cx: &mut Context) {
        let Some(doc) = self.at(number) else { return };
        if doc.picking || doc.stage != Stage::Ready || doc.is_no_text() {
            return;
        }
        doc.picking = true;
        cx.window_handle(doc.key(), move |handle| Msg::Prints(number, handle));
    }

    fn prints(&mut self, number: u64, window: String, cx: &mut Context) {
        let even = self.settings.even;
        let Some(doc) = self.at(number) else { return };
        let parts = doc.paper.parts();
        let ask = window::Ask {
            app: APP.id.into(),
            window,
            title: doc.name(),
            what: window::Content::Text {
                bytes: parts.iter().map(|part| part.len() as u64).sum(),
                selected: Some(doc.paper.selected()).filter(|range| !range.is_empty()),
                even,
            },
        };
        let outside = self.outside.clone();
        cx.work(move || Msg::Printed(number, outside.print(&ask, &parts)));
    }

    fn printed(&mut self, number: u64, done: Result<(), String>) {
        let Some(doc) = self.at(number) else { return };
        doc.picking = false;
        if let Err(error) = done {
            tracing::warn!("{error}");
            doc.asking = Some(Asking::Trouble(
                "The print window didn’t open.".into(),
                "Your text is still here. Try it again.".into(),
            ));
        }
    }

    // --- Closing ----------------------------------------------------------------------------------------------------

    fn close(&mut self, number: u64, cx: &mut Context) {
        let Some(doc) = self.at(number) else { return };
        if doc.picking {
            // Its dialog comes first.
            cx.ring(doc.key());
        } else if doc.saving {
            doc.closes = true;
        } else if doc.is_changed() {
            doc.asking = Some(Asking::Close);
        } else {
            self.forget(number);
        }
    }

    fn forget(&mut self, number: u64) {
        if let Some(at) = self.docs.iter().position(|doc| doc.number == number) {
            let doc = self.docs.remove(at);
            self.drafts.remove(&doc.draft);
        }
    }

    // --- Drafts -----------------------------------------------------------------------------------------------------

    /// Something was typed.
    fn touched(&mut self, number: u64, cx: &mut Context) {
        let Some(doc) = self.at(number) else { return };
        if !doc.drafts {
            doc.drafts = true;
            cx.after(SOON, Msg::Keep(number));
        }
    }

    fn keep(&mut self, number: u64, cx: &mut Context) {
        let Some(doc) = self.docs.iter_mut().find(|doc| doc.number == number) else {
            return;
        };
        if !doc.is_changed() {
            doc.drafts = false;
            if doc.drafted.is_some() {
                doc.let_draft_go(&self.drafts);
            }
            return;
        }
        let (drafts, id, state) = (self.drafts.clone(), doc.draft.clone(), doc.paper.state());
        let (about, parts) = (doc.about(), doc.paper.parts());
        cx.work(move || {
            let start = Instant::now();
            if let Err(error) = drafts.keep(&id, &about, &parts) {
                tracing::warn!("A draft can't be written: {error}");
            }
            Msg::Kept(number, state, start.elapsed())
        });
    }

    /// Goes on if more was typed meanwhile. A large text, which takes long to write, is written less often.
    fn kept(&mut self, number: u64, state: u64, took: Duration, cx: &mut Context) {
        let Some(doc) = self.at(number) else { return };
        doc.drafted = Some(state);
        if doc.paper.state() == state && doc.is_changed() {
            doc.drafts = false;
        } else {
            cx.after(SOON.max(took * 20), Msg::Keep(number));
        }
    }

    /// Has the desktop ask before the computer shuts down, as long as something isn't saved.
    fn hold(&mut self, cx: &mut Context) {
        let changed: Vec<&Doc> = self.docs.iter().filter(|doc| doc.is_changed()).collect();
        let why = match changed.as_slice() {
            [] => None,
            [one] => Some(format!("“{}” isn’t saved", one.name())),
            more => Some(format!("{} texts aren’t saved", more.len())),
        };
        if why != self.held {
            self.held = why.clone();
            let held = self.outside.hold(why);
            cx.spawn(async move {
                held.await;
                Msg::Held
            });
        }
    }

    // --- What a person does -----------------------------------------------------------------------------------------

    fn look_for_recent(&self, cx: &mut Context) {
        let outside = self.outside.clone();
        cx.work(move || Msg::Recent(outside.recent()));
    }

    /// The window has the keyboard again. Nothing watches the file meanwhile.
    fn look_at_file(&mut self, number: u64, cx: &mut Context) {
        self.look_for_recent(cx);
        let Some(doc) = self.at(number) else { return };
        let (Some(file), Some(known), Stage::Ready) = (&doc.file, doc.stamp, doc.stage) else {
            return;
        };
        if doc.asking.is_some() || doc.saving || doc.picking {
            return;
        }
        match Stamp::of(file) {
            Some(now) if now == known || doc.seen == Some(now) => {}
            Some(now) if doc.is_changed() => {
                doc.stamp = Some(now);
                doc.asking = Some(Asking::Changed);
            }
            Some(_) => {
                let encoding = doc.format.encoding.clone();
                self.read(number, Some(encoding), cx);
            }
            None => {
                // Somebody has deleted it. What is here is all that is left.
                (doc.stamp, doc.saved) = (None, None);
                self.touched(number, cx);
            }
        }
    }

    fn find(&mut self, number: u64, forward: bool) {
        let Some(doc) = self.at(number).filter(|doc| !doc.finding.what.is_empty()) else {
            return;
        };
        let is_there = doc.paper.find(&doc.finding.what, doc.finding.case, forward);
        doc.finding.said = (!is_there).then(|| "Not found:".into());
    }

    fn replace(&mut self, number: u64, all: bool, cx: &mut Context) {
        let Some(doc) = self
            .at(number)
            .filter(|doc| !doc.finding.what.is_empty() && !doc.fixed)
        else {
            return;
        };
        let Finding {
            what, with, case, ..
        } = doc.finding.clone();
        if all {
            let count = doc.paper.replace_all(&what, &with, case);
            self.touched(number, cx);
            if let Some(doc) = self.at(number) {
                doc.finding.said = Some(match count {
                    0 => "Not found:".into(),
                    count => format!("Replaced {count}:"),
                });
            }
            return;
        }
        if doc.paper.has_selected(&what, case) {
            doc.paper.insert(&with);
            self.touched(number, cx);
        }
        self.find(number, true);
    }

    fn command(&mut self, number: u64, id: &str, cx: &mut Context) {
        let id = id.strip_prefix("notepad.").unwrap_or(id);
        let Some(doc) = self.docs.iter_mut().find(|doc| doc.number == number) else {
            return;
        };
        let before = doc.paper.state();
        let settings = self.settings;
        match id {
            "new" => self.new_text(),
            "open" => {
                let ask = Ask::Open {
                    folder: doc.folder(),
                };
                self.pick(number, ask, cx);
            }
            "save" => self.save(number, false, cx),
            "save-as" => self.pick_place(number, cx),
            "print" => self.print(number, cx),
            "close" => self.close(number, cx),
            "undo" => doc.paper.undo(),
            "redo" => doc.paper.redo(),
            "copy" | "cut" if !doc.paper.selected().is_empty() => {
                cx.copy(doc.paper.selected_text());
                if id == "cut" {
                    doc.paper.insert("");
                }
            }
            "paste" => cx.paste(doc.key(), TEXT),
            "delete" => doc.paper.insert(""),
            "select-all" => doc.paper.select_all(),
            "date" => doc
                .paper
                .insert(&cx.now().strftime("%-d %B %Y, %H:%M").to_string()),
            "find" | "replace" => {
                let selected = doc.paper.selected();
                if !selected.is_empty() && selected.len() < 200 {
                    let marked = doc.paper.selected_text();
                    if !marked.contains('\n') {
                        doc.finding.what = marked;
                    }
                }
                doc.finding.said = None;
                doc.finding.shown = true;
                doc.finding.replaces = id == "replace" && !doc.fixed;
                cx.focus(doc.key(), WHAT);
            }
            "find.next" => self.find(number, true),
            "find.previous" => self.find(number, false),
            "find.replace" => self.replace(number, false, cx),
            "find.all" => self.replace(number, true, cx),
            "find.close" => {
                doc.finding.shown = false;
                cx.focus(doc.key(), TEXT);
            }
            "go-to" => doc.asking = Some(Asking::GoTo(doc.paper.place().0 as f64)),
            "wrap" => self.settings.wrap = !self.settings.wrap,
            "even" => self.settings.even = !self.settings.even,
            "status-bar" => self.settings.status = !self.settings.status,
            "larger" => self.settings.size = SIZES[(self.settings.at() + 1).min(SIZES.len() - 1)],
            "smaller" => self.settings.size = SIZES[self.settings.at().saturating_sub(1)],
            "usual-size" => self.settings.size = USUAL,
            "asks.cancel" => {
                doc.closes = false;
                doc.asking = None;
                if doc.stage == Stage::Asking {
                    self.forget(number);
                }
            }
            "asks.save" => {
                (doc.asking, doc.closes) = (None, true);
                self.save(number, false, cx);
            }
            "asks.lose" => self.forget(number),
            "asks.anyway" => {
                doc.asking = None;
                self.save(number, true, cx);
            }
            "asks.elsewhere" => {
                doc.asking = None;
                self.pick_place(number, cx);
            }
            "asks.unicode" => {
                doc.asking = None;
                let format = Format {
                    encoding: Format::default().encoding,
                    mark: false,
                    ends: doc.format.ends,
                };
                if let Some(file) = doc.file.clone() {
                    let known = Some(doc.stamp);
                    self.write(number, file, format, known, cx);
                }
            }
            "asks.read-again" => {
                doc.asking = None;
                let encoding = doc.format.encoding.clone();
                self.read(number, Some(encoding), cx);
            }
            "asks.show" => (doc.asking, doc.stage) = (None, Stage::Ready),
            "asks.go" => {
                if let Some(Asking::GoTo(line)) = doc.asking.take() {
                    doc.paper.go_to_line(line as usize);
                }
            }
            _ => {
                if let Some(encoding) = id.strip_prefix("read-as.") {
                    self.read(number, Some(encoding.to_string()), cx);
                } else if let Some(at) = id
                    .strip_prefix("recent.")
                    .and_then(|at| at.parse::<usize>().ok())
                    && let Some(file) = self.recent.get(at).cloned()
                {
                    self.open(file, Some(number), cx);
                }
            }
        }
        if self.settings != settings {
            cx.preferences_changed();
        }
        if self
            .at(number)
            .is_some_and(|doc| doc.paper.state() != before)
        {
            self.touched(number, cx);
        }
    }

    /// Hands that come from Windows press `Ctrl` where the menus say `Alt`.
    fn key(&mut self, number: u64, press: &KeyPress, cx: &mut Context) {
        let id = match (press.latin, press.mods.shift) {
            _ if !press.mods.ctrl || press.mods.alt => return,
            (Some('n'), _) => "new",
            (Some('o'), _) => "open",
            (Some('s'), false) => "save",
            (Some('s'), true) => "save-as",
            (Some('f'), _) => "find",
            (Some('h'), _) => "replace",
            (Some('p'), _) => "print",
            (Some('g'), _) => "go-to",
            (Some('w'), _) => "close",
            _ => return,
        };
        self.command(number, id, cx);
    }

    pub(crate) fn happened(&mut self, event: Event, cx: &mut Context) {
        let Some((number, is_main)) = self
            .doc(&event.window)
            .map(|doc| (doc.number, doc.key() == event.window))
        else {
            return;
        };
        match (event.id.as_str(), event.what) {
            ("", What::Close) if is_main => self.close(number, cx),
            ("", What::Close) => self.command(number, "asks.cancel", cx),
            ("", What::Active(true)) if is_main => self.look_at_file(number, cx),
            (_, What::Key(press)) if is_main => self.key(number, &press, cx),
            (TEXT, What::Custom(news)) if news == Paper::CHANGED => {
                if let Some(doc) = self.at(number) {
                    doc.finding.said = None;
                }
                self.touched(number, cx);
            }
            (TEXT, What::Paste(text)) => {
                if let Some(doc) = self.at(number) {
                    doc.paper.insert(&text);
                }
                self.touched(number, cx);
            }
            (TEXT, What::Drop(dropped)) => {
                for file in dropped.files() {
                    self.open(file, Some(number), cx);
                }
            }
            (WHAT, What::Submit) => self.find(number, !event.mods.shift),
            (WITH, What::Submit) => self.replace(number, false, cx),
            (id, What::Change(value)) => {
                let Some(doc) = self.at(number) else { return };
                match (id, value, &mut doc.asking) {
                    (WHAT, Value::Text(what), _) => {
                        (doc.finding.what, doc.finding.said) = (what, None)
                    }
                    (WITH, Value::Text(with), _) => doc.finding.with = with,
                    ("notepad.find.case", Value::Bool(case), _) => {
                        (doc.finding.case, doc.finding.said) = (case, None)
                    }
                    (_, Value::Number(typed), Some(Asking::GoTo(line))) => *line = typed,
                    _ => {}
                }
            }
            (id, What::Activate) => {
                let id = id.to_string();
                self.command(number, &id, cx);
            }
            _ => {}
        }
        self.hold(cx);
    }

    pub(crate) fn heard(&mut self, message: Msg, cx: &mut Context) {
        match message {
            Msg::Opened(number, opened) => self.opened(number, opened, cx),
            Msg::Show(number) => {
                if let Some(doc) = self.at(number)
                    && let Stage::Opening { hidden } = &mut doc.stage
                {
                    *hidden = false;
                }
            }
            Msg::Saved(number, written, done) => self.saved(number, *written, done, cx),
            Msg::Picked(number, ask, answer) => self.picked(number, ask, answer, cx),
            Msg::Prints(number, window) => self.prints(number, window, cx),
            Msg::Printed(number, done) => self.printed(number, done),
            Msg::Keep(number) => self.keep(number, cx),
            Msg::Kept(number, state, took) => self.kept(number, state, took, cx),
            Msg::Recent(files) => self.recent = files,
            Msg::Held => return,
        }
        self.hold(cx);
    }

    /// Somebody has started Notepad again.
    pub(crate) fn asked(&mut self, files: Vec<String>, cx: &mut Context) {
        if files.is_empty() {
            self.new_text();
        }
        self.open_all(files, cx);
    }

    pub(crate) fn saved_state(&self) -> serde_json::Value {
        let docs = self.docs.iter().filter(|doc| !doc.is_changed());
        let files = docs.filter_map(|doc| Some((doc.file.clone()?, doc.paper.selected())));
        let (files, selected) = files.unzip();
        let saved = Saved {
            files,
            selected,
            session: session(),
        };
        serde_json::to_value(saved).unwrap_or_default()
    }
}

/// The session ends, or the desktop is replaced. What was typed in the last second isn't in a draft yet.
impl Drop for Notepad {
    fn drop(&mut self) {
        for doc in self.docs.iter().filter(|doc| doc.is_changed()) {
            // Only the cursor may be somewhere else since.
            if doc.drafted == Some(doc.paper.state()) {
                let _ = self.drafts.note(&doc.draft, &doc.about());
                continue;
            }
            let kept = self
                .drafts
                .keep(&doc.draft, &doc.about(), &doc.paper.parts());
            if let Err(error) = kept {
                tracing::error!("What was typed last in {} is lost: {error}", doc.name());
            }
        }
    }
}
