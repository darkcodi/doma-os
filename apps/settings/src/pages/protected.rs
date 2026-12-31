//! Protected files: what only some programs may open. The guard keeps the list (`services/guard`), and a click in here counts at once.

use crate::chooser::{Chooser, Listed, Wanted as Kind};
use crate::desk::Desk;
use crate::folders::Folders;
use crate::page::{Cx, Page, Watch};
use crate::service::Fault;
use crate::view;
use doma_guard::files::{MINUTES, Row, Seen, State, Step, folder_id};
use doma_protected_windows::picker::{self, Wanted};
use doma_protected_windows::{Apps, Picker, Protection, Who, new_in, thing_in};
use doma_toolkit::{Columns, Event, Selection, View, ViewCx, WindowSpec};
use std::path::Path;
use std::sync::Arc;

pub const KEY: &str = "protected-files";

/// Reads which apps there are. That takes a moment, so it runs beside the window.
pub type ReadApps = Arc<dyn Fn() -> Apps + Send + Sync>;

pub enum Msg {
    /// The list may be another one.
    Changed,
    Read(Result<State, String>),
    Apps(Arc<Apps>),
    Listed(Listed),
    /// Who has something open in the folder that was chosen.
    Using(String, Vec<Seen>),
    /// Another program proposes a file, and this is what the guard says about each of the programs that need it.
    Proposed(Result<Proposed, String>),
    Seen(u64, Result<Seen, String>),
    Done(Result<(), String>),
}

struct Turning {
    on: bool,
    is_done: bool,
}

/// A folder or a file that is about to get on the list.
pub struct Adding {
    pub folder: String,
    pub is_file: bool,
    pub who: Who,
    /// What the owner should know about programs that need it and can't be on its list.
    pub note: String,
}

/// A file from the window for keys that lie around.
pub struct Proposed {
    file: String,
    is_file: bool,
    /// It is on the list already.
    is_known: bool,
    programs: Vec<(String, Seen)>,
}

pub struct ProtectedFiles {
    guard: Arc<dyn Protection>,
    read_apps: ReadApps,
    folders: Folders,
    /// `None` until somebody has answered.
    pub state: Option<State>,
    /// What the box says since the last click, until the guard has done it and the list was read again. Finding the programs takes a moment, and
    /// a second click would say the same as the first one meanwhile.
    turning: Option<Turning>,
    /// Nobody answers, in a sentence.
    pub gone: Option<String>,
    /// What is selected, as the list names it. It can be there before the list is.
    selected: Option<String>,
    pub columns: Option<Columns>,
    apps: Option<Arc<Apps>>,
    pub chooser: Option<Chooser>,
    pub adding: Option<Adding>,
    /// Whose programs show in a window of their own.
    pub open: Option<String>,
    pub picker: Option<Picker>,
    watch: Option<Watch>,
}

impl ProtectedFiles {
    pub fn new(
        guard: Arc<dyn Protection>,
        read_apps: ReadApps,
        folders: Folders,
    ) -> ProtectedFiles {
        ProtectedFiles {
            guard,
            read_apps,
            folders,
            state: None,
            turning: None,
            gone: None,
            selected: None,
            columns: None,
            apps: None,
            chooser: None,
            adding: None,
            open: None,
            picker: None,
            watch: None,
        }
    }

    pub fn is_there(&self) -> bool {
        self.state.is_some() && self.gone.is_none()
    }

    pub fn is_on(&self) -> bool {
        let clicked = self.turning.as_ref().map(|turning| turning.on);
        clicked.unwrap_or_else(|| self.state.as_ref().is_none_or(|state| state.on))
    }

    pub fn rows(&self) -> &[Row] {
        self.state.as_ref().map_or(&[], |state| &state.rows)
    }

    pub fn row_named(&self, thing: &str) -> Option<&Row> {
        self.rows().iter().find(|row| row.id == thing)
    }

    pub fn at(&self) -> Option<usize> {
        let selected = self.selected.as_ref()?;
        self.rows().iter().position(|row| row.id == *selected)
    }

    pub fn row(&self) -> Option<&Row> {
        self.rows().get(self.at()?)
    }

    pub fn folders(&self) -> &Folders {
        &self.folders
    }

    pub fn apps(&self) -> Option<&Apps> {
        self.apps.as_deref()
    }

    pub fn apps_shared(&self) -> Option<Arc<Apps>> {
        self.apps.clone()
    }

    /// The programs of the line that is open in a window of its own.
    pub fn who(&self) -> Option<(&Row, Who)> {
        let row = self.row_named(self.open.as_ref()?)?;
        Some((row, Who::of(row, &self.state.as_ref()?.rules)))
    }

    fn read(&mut self, cx: &mut Cx<Msg>) {
        let state = self.guard.state();
        cx.ask(async move { Msg::Read(state.await) });
    }

    /// Does this, and shows what came of it.
    fn change(&mut self, steps: Vec<Step>, cx: &mut Cx<Msg>) {
        if !steps.is_empty() {
            let done = self.guard.change(steps);
            cx.ask(async move { Msg::Done(done.await) });
        }
    }

    // What somebody does.

    pub fn select(&mut self, selection: &Selection) {
        let row = selection.single().and_then(|at| self.rows().get(at));
        self.selected = row.map(|row| row.id.clone());
    }

    pub fn turn(&mut self, on: bool, cx: &mut Cx<Msg>) {
        self.turning = Some(Turning { on, is_done: false });
        self.change(vec![if on { Step::TurnOn } else { Step::TurnOff }], cx);
    }

    /// **Remove**, or **Protect** for one of the usual things that isn't protected.
    pub fn remove(&mut self, cx: &mut Cx<Msg>) {
        let Some(row) = self.row() else { return };
        let thing = row.id.clone();
        let step = match row.is_protected {
            true => Step::Open { thing },
            false => Step::Close { thing },
        };
        self.change(vec![step], cx);
    }

    pub fn show_programs(&mut self) {
        self.open = self.row().map(|row| row.id.clone());
    }

    /// Another tick in the window with the programs of one line.
    pub fn tick(&mut self, now: &Who, cx: &mut Cx<Msg>) {
        let Some((row, before)) = self.who() else {
            return;
        };
        let steps = now.steps_from(&before, &row.id);
        self.change(steps, cx);
    }

    // A new folder.

    pub fn browse(&mut self, cx: &mut Cx<Msg>) {
        let home = self.folders.home.clone();
        self.chooser = Some(Chooser::new(Kind::Folder, home, cx, Msg::Listed));
    }

    pub fn up(&mut self, cx: &mut Cx<Msg>) {
        if let Some(chooser) = &mut self.chooser {
            chooser.up(cx, Msg::Listed);
        }
    }

    pub fn show_hidden(&mut self, hidden: bool, cx: &mut Cx<Msg>) {
        if let Some(chooser) = &mut self.chooser {
            chooser.show_hidden(hidden, cx, Msg::Listed);
        }
    }

    pub fn pick(&mut self, path: &Path, cx: &mut Cx<Msg>) {
        let Some(chooser) = &mut self.chooser else {
            return;
        };
        let Some(folder) = chooser.choose(path, cx, Msg::Listed) else {
            return;
        };
        // A link leads to what the kernel would protect.
        let real = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_owned());
        let id = folder_id(&real(&self.folders.home), &real(&folder));
        let is_known = |id: &String| self.row_named(id).is_none();
        let known = || "This folder is on the list already.".to_owned();
        let id = id.and_then(|id| is_known(&id).then_some(id).ok_or_else(known));
        match id {
            Ok(id) => {
                let using = self.guard.using(real(&folder));
                // Without an answer, there are only fewer suggestions.
                cx.ask(async move { Msg::Using(id, using.await.unwrap_or_default()) });
            }
            Err(why) => {
                if let Some(chooser) = &mut self.chooser {
                    chooser.refuse(why);
                }
            }
        }
    }

    pub fn add(&mut self, cx: &mut Cx<Msg>) {
        if let Some(Adding { folder, who, .. }) = self.adding.take() {
            self.selected = Some(folder.clone());
            let programs = who.programs();
            self.change(vec![Step::Add { folder, programs }], cx);
        }
    }

    /// Somebody else has opened the window for this file. Nothing happens before **OK**.
    fn propose(&mut self, file: &str, programs: Vec<String>, cx: &mut Cx<Msg>) {
        let home = self.folders.home.clone();
        let path = home.join(file.strip_prefix("~/").unwrap_or(file));
        let (guard, read_apps) = (self.guard.clone(), self.read_apps.clone());
        cx.ask(async move {
            let find = move || {
                let real = |path: &Path| path.canonicalize();
                let gone = |_| "This file isn't there any more.".to_owned();
                let path = real(&path).map_err(gone)?;
                let id = folder_id(&real(&home).unwrap_or(home), &path)?;
                Ok::<_, String>((id, path.is_file(), Arc::new(read_apps())))
            };
            let found = tokio::task::spawn_blocking(find).await;
            let found = found.unwrap_or_else(|error| Err(error.to_string()));
            let (file, is_file, apps) = match found {
                Ok(found) => found,
                Err(why) => return Msg::Proposed(Err(why)),
            };
            let state = guard.state().await;
            let is_known = state.is_ok_and(|state| state.rows.iter().any(|row| row.id == file));
            let mut known = Vec::new();
            for name in programs {
                let wanted = Wanted::Typed(name.clone());
                // Who isn't installed needs nothing.
                if let Ok(seen) = picker::look(apps.clone(), guard.clone(), wanted).await {
                    known.push((name, seen));
                }
            }
            Msg::Proposed(Ok(Proposed {
                file,
                is_file,
                is_known,
                programs: known,
            }))
        });
    }

    fn has_proposed(&mut self, proposed: Proposed) {
        self.selected = Some(proposed.file.clone());
        if proposed.is_known {
            return;
        }
        let mut who = Who::default();
        let mut refused: Vec<&str> = Vec::new();
        let mut why = "";
        for (name, seen) in &proposed.programs {
            if !who.add(seen) {
                refused.push(name);
                why = if why.is_empty() { &seen.why_not } else { why };
            }
        }
        let note = match &refused[..] {
            [] => String::new(),
            [one] => format!("{one} will be refused at first. {why}"),
            [first @ .., last] => format!(
                "{} and {last} can't be on this list, so they will be refused. The balloon lets you allow them for {} hours.",
                first.join(", "),
                MINUTES / 60
            ),
        };
        self.adding = Some(Adding {
            folder: proposed.file,
            is_file: proposed.is_file,
            who,
            note,
        });
    }

    // Another program.

    pub fn allow(&mut self, cx: &mut Cx<Msg>) {
        let of_row = |row: &Row| (row.id.clone(), row.is_file);
        let thing = match (&self.adding, &self.open) {
            (Some(adding), _) => Some((adding.folder.clone(), adding.is_file)),
            (None, Some(open)) => self.row_named(open).map(of_row),
            (None, None) => self.row().map(of_row),
        };
        let Some((thing, is_file)) = thing else {
            return;
        };
        self.picker = Some(Picker::about(&thing, is_file));
        if self.apps.is_none() {
            let read = self.read_apps.clone();
            cx.block(move || Msg::Apps(Arc::new(read())));
        }
    }

    pub fn look(&mut self, turn: u64, wanted: Wanted, cx: &mut Cx<Msg>) {
        if let Some(apps) = self.apps.clone() {
            let seen = picker::look(apps, self.guard.clone(), wanted);
            cx.ask(async move { Msg::Seen(turn, seen.await) });
        }
    }

    pub fn take(&mut self, seen: Seen, cx: &mut Cx<Msg>) {
        let Some(picker) = self.picker.take() else {
            return;
        };
        if let Some(adding) = &mut self.adding {
            adding.who.add(&seen);
        } else if let Some(program) = seen.program {
            let thing = picker.thing;
            // Somebody who allows a program for a thing that is open wants it to be protected from the others.
            let is_open = self.row_named(&thing).is_some_and(|row| !row.is_protected);
            let close = is_open.then(|| Step::Close {
                thing: thing.clone(),
            });
            let allow = Step::Allow { thing, program };
            self.change(close.into_iter().chain([allow]).collect(), cx);
        }
    }

    /// Event Viewer has everything that was refused.
    pub fn show_refused(&self, cx: &mut Cx<Msg>) {
        cx.open("events", vec!["doma:events/protected-files".into()]);
    }
}

impl Page for ProtectedFiles {
    type Msg = Msg;

    fn key(&self) -> &'static str {
        KEY
    }

    fn show(&mut self, _: &Desk, cx: &mut Cx<Msg>) {
        let guard = self.guard.clone();
        self.watch =
            Some(cx.watch(|sender| guard.watch(Arc::new(move || sender.send(Msg::Changed)))));
        self.read(cx);
    }

    fn hide(&mut self) {
        let fresh = ProtectedFiles::new(
            self.guard.clone(),
            self.read_apps.clone(),
            self.folders.clone(),
        );
        let columns = self.columns.take();
        *self = ProtectedFiles { columns, ..fresh };
    }

    fn message(&mut self, message: Msg, _: &Desk, cx: &mut Cx<Msg>) {
        // The window has closed.
        if self.watch.is_none() {
            return;
        }
        match message {
            Msg::Changed => self.read(cx),
            Msg::Read(Ok(state)) => {
                self.gone = None;
                self.state = Some(state);
                self.turning.take_if(|turning| turning.is_done);
                // Somebody else has taken it off the list.
                if self.who().is_none() {
                    self.open = None;
                }
            }
            Msg::Read(Err(why)) => {
                self.gone = Some(why);
                self.turning = None;
            }
            Msg::Apps(apps) => self.apps = Some(apps),
            Msg::Listed(listed) => {
                if let Some(chooser) = &mut self.chooser {
                    chooser.listed(listed);
                }
            }
            Msg::Using(folder, using) => {
                if self.chooser.take().is_some() {
                    self.adding = Some(Adding {
                        folder,
                        is_file: false,
                        who: Who::suggested(&using),
                        note: String::new(),
                    });
                }
            }
            Msg::Proposed(Ok(proposed)) => self.has_proposed(proposed),
            Msg::Proposed(Err(why)) => cx.report(Fault::new(why)),
            Msg::Seen(turn, seen) => {
                if let Some(picker) = &mut self.picker {
                    picker.has_seen(turn, seen);
                }
            }
            Msg::Done(done) => {
                if let Some(turning) = &mut self.turning {
                    turning.is_done = true;
                }
                if let Err(why) = done {
                    cx.report(Fault::new(why));
                }
                self.read(cx);
            }
        }
    }

    fn go_to(&mut self, place: &str, _: &Desk, cx: &mut Cx<Msg>) -> Option<String> {
        if place == "on" {
            return Some(view::protected::ON.into());
        }
        if let Some((file, programs)) = new_in(place) {
            self.propose(&file, programs, cx);
            return Some(view::protected::LIST.into());
        }
        self.selected = Some(thing_in(place));
        Some(view::protected::LIST.into())
    }

    fn tabs(&self, _: &Desk) -> &'static [&'static str] {
        &[]
    }

    fn stands_alone(&self) -> bool {
        true
    }

    fn foot(&self, _: &Desk) -> Vec<View> {
        view::protected::foot(self)
    }

    fn view(&self, _: &Desk, cx: &ViewCx) -> View {
        view::protected::view(self, cx)
    }

    fn event(&mut self, event: &Event, _: &Desk, cx: &mut Cx<Msg>) {
        view::protected::event(self, event, cx);
    }

    fn windows(&self, _: &Desk) -> Vec<WindowSpec> {
        view::protected::windows(self)
    }

    fn window_view(&self, window: &str, _: &Desk, cx: &ViewCx) -> View {
        view::protected::window_view(self, window, cx)
    }

    fn row_of(&self, list: &str, name: &str, _: &Desk) -> Option<usize> {
        if list == picker::LIST {
            return self.picker.as_ref()?.row_of(self.apps()?, name);
        }
        self.rows().iter().position(|row| row.name == name)
    }
}

/// The apps of this computer.
pub fn apps_here() -> ReadApps {
    Arc::new(Apps::from_env)
}
