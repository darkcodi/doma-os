//! The window of Search. It opens in the corner where the main menu was, and goes away with the next click elsewhere.
//!
//! The program itself stays, so that the first letter in the main menu finds it ready.

use crate::apps::Picture as Drawing;
use crate::controls::{Hit, Rows};
use crate::ids;
use crate::model::{Command, Effect, Input, LINES, Model, Row, Status, Window};
use crate::pictures;
use crate::rank::Kind;
use crate::sum::Notation;
use doma_desktop::{Commands, LockState, ToCompositor, ToProgram, Topic, WindowAction};
use doma_toolkit::{
    App, AppInfo, Bar, BarKeyboard, Cx, Event, Extent, Fit, Icon, Key, Kit, Layer, MenuItem, Paint,
    Part, Picture, RichText, Start, Type, Value, View, ViewCx, What, WindowSpec, button, column,
    framed, icon, icon_as, image, label, paragraph, rich, row, search_field, text,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

pub const APP: AppInfo = AppInfo {
    id: ids::SEARCH,
    name: "Search",
};

/// What comes back from outside.
#[derive(Debug, Clone)]
pub enum Msg {
    In(Input),
    /// The compositor gave a token for what is about to open.
    Open {
        app: String,
        files: Vec<String>,
        name: String,
        token: String,
    },
    /// The picture of an app, or `None` if it can't be shown.
    Picture(PathBuf, Option<Arc<Picture>>),
    /// Something was done, and there is nothing to say about it.
    Done,
}

/// Files, apps and services: everything around Search except the compositor.
pub trait Around: 'static {
    /// Begins to tell what there is, and goes on telling what changes.
    fn begin(&mut self, cx: &mut Cx<Msg>);
    /// Carries out [`Effect::AskFiles`], [`Effect::Index`], [`Effect::Opened`] and [`Effect::Closed`].
    fn files(&mut self, effect: Effect, cx: &mut Cx<Msg>);
    /// Opens an app with files or addresses. Tells [`Input::Failed`] if that didn't work.
    fn open(
        &mut self,
        app: String,
        files: Vec<String>,
        token: String,
        name: String,
        cx: &mut Cx<Msg>,
    );
    /// Shows a notification.
    fn notify(&mut self, title: String, text: String, cx: &mut Cx<Msg>);
}

pub struct Search<A> {
    model: Model,
    around: A,
    /// Pictures that apps bring along. `None` while one is being read, and if it can't be.
    pictures: HashMap<PathBuf, Option<Arc<Picture>>>,
}

impl<A: Around> Search<A> {
    pub fn new(mut around: A, notation: Notation, start: &Start, cx: &mut Cx<Msg>) -> Search<A> {
        let mut model = Model::new(start.saved.as_ref(), notation);
        around.begin(cx);
        cx.desktop(ToCompositor::Watch {
            what: vec![Topic::Windows, Topic::Lock, Topic::Displays],
        });
        let effects = model.begin(cx.now().timestamp().as_second());
        let mut search = Search {
            model,
            around,
            pictures: HashMap::new(),
        };
        search.carry_out(effects, cx);
        search
    }

    pub fn model(&self) -> &Model {
        &self.model
    }

    pub fn around(&mut self) -> &mut A {
        &mut self.around
    }

    fn take(&mut self, input: Input, cx: &mut Cx<Msg>) {
        let effects = self.model.handle(input, cx.now().timestamp().as_second());
        self.carry_out(effects, cx);
    }

    fn carry_out(&mut self, effects: Vec<Effect>, cx: &mut Cx<Msg>) {
        for effect in effects {
            match effect {
                Effect::Opened | Effect::Closed | Effect::Index(_) | Effect::AskFiles { .. } => {
                    self.around.files(effect, cx);
                }
                Effect::AskCommands { request, window } => cx.desktop(ToCompositor::Commands {
                    request,
                    id: window,
                }),
                Effect::Open { app, files, name } => {
                    // What opens may come to the front, because the owner has just asked for it.
                    cx.activation_token(move |token| Msg::Open {
                        app,
                        files,
                        name,
                        token,
                    });
                }
                Effect::ShowWindow(id) => cx.desktop(ToCompositor::Window {
                    id,
                    action: WindowAction::Activate,
                }),
                Effect::RunCommand { window, command } => cx.desktop(ToCompositor::RunCommand {
                    id: window,
                    command,
                }),
                Effect::Copy(text) => cx.copy(text),
                Effect::Tell { title, text } => self.around.notify(title, text, cx),
            }
        }
        for row in self.model.rows() {
            if let Drawing::File(path) = &row.picture
                && !self.pictures.contains_key(path)
            {
                self.pictures.insert(path.clone(), None);
                let path = path.clone();
                cx.work(move || {
                    let picture = pictures::read(&path).map(Arc::new);
                    Msg::Picture(path, picture)
                });
            }
        }
    }

    fn picture(&self, row: &Row, size: f32) -> View {
        let look = |name: &str| {
            icon_as(Icon {
                name: name.into(),
                size,
                temporary: row.temporary,
                dims: false,
            })
        };
        match &row.picture {
            Drawing::Look(name) => look(name),
            Drawing::File(path) => match self.pictures.get(path) {
                Some(Some(picture)) => image(picture.clone(), Fit::Whole).size(size, size).rigid(),
                _ => look("app"),
            },
        }
    }

    fn row(&self, at: usize, row_of: &Row, cx: &ViewCx) -> View {
        let sizes = &cx.look().size;
        let size = &sizes.search;
        let chosen = at == self.model.at();
        let soft = if chosen {
            Paint::SelectInkSoft
        } else {
            Paint::InkSoft
        };
        let view = View::of(ids::result(at), Kit::ListItem, Hit)
            .name(row_of.name.as_str())
            .value(value(row_of.kind))
            .selected(chosen);
        let view = match self.model.file_in(at) {
            Some(_) => view.with_menu(),
            None => view,
        };
        if at == 0 && self.model.has_best() {
            let name = cut(text(row_of.name.as_str()).text(Type::Title), row_of.kind);
            let words = column([name, text(about(row_of)).ink(soft)]).grow();
            return view
                .children([self.picture(row_of, sizes.icon), words])
                .height(2.0 * sizes.row)
                .paddings(0.0, size.row_padding, 0.0, size.row_padding)
                .gap(size.best_gap);
        }
        // Where it is stands in a column of its own, so that the eye finds it below that of the row above.
        let detail = text(row_of.detail.as_str()).ink(soft).width(size.detail);
        let detail = (!row_of.detail.is_empty()).then(|| detail.rigid());
        view.children([
            self.picture(row_of, sizes.icon_small),
            marked(row_of).grow(),
        ])
        .children(detail)
        .height(sizes.row)
        .paddings(0.0, size.row_padding, 0.0, size.row_padding)
        .gap(size.row_gap)
    }

    fn results(&self, cx: &ViewCx) -> View {
        let height = cx.look().size.row;
        let padding = cx.look().size.search.row_padding;
        let instead = |value: &str, words: &str| {
            row([label(ids::STATUS, words).value(value).soft()])
                .height(height)
                .paddings(0.0, padding, 0.0, padding)
        };
        match self.model.status() {
            Status::Results => {
                let (mut lines, mut views) = (Vec::new(), Vec::new());
                let mut group = "";
                for (at, row) in self.model.rows().iter().enumerate() {
                    if at == 0 && self.model.has_best() {
                        lines.push(Some(at));
                    } else if row.kind.group() != group {
                        group = row.kind.group();
                        lines.push(None);
                        views.push(heading(group, cx));
                    }
                    lines.push(Some(at));
                    views.push(self.row(at, row, cx));
                }
                View::of(ids::RESULTS, Kit::List, Rows { lines })
                    .name("Results")
                    .children(views)
            }
            Status::Nothing => instead("nothing", "Nothing found"),
            Status::Looking => instead("looking", "Looking through your files"),
            // Too short a moment to say anything.
            Status::Waiting => row([]),
        }
    }
}

/// The name of a group, with a line that fades out behind it.
fn heading(group: &str, cx: &ViewCx) -> View {
    let size = &cx.look().size;
    let line = row([]).surface(Part::PaneRule).height(1.0).grow();
    row([text(group).strong(), line])
        .height(size.row)
        .paddings(0.0, size.search.row_padding, 0.0, size.search.row_padding)
        .gap(size.search.best_gap)
        .rigid()
}

/// The end of a file name says what it is.
fn cut(name: View, kind: Kind) -> View {
    if kind == Kind::File {
        name.cut_middle()
    } else {
        name
    }
}

/// What the first result is and where, in the line below its name. The headings say it for the others.
fn about(row: &Row) -> String {
    let what = match row.kind {
        Kind::Sum | Kind::Setting => return row.detail.clone(),
        Kind::App => return "App".into(),
        Kind::Window => "Open window of",
        Kind::Folder => "Folder in",
        Kind::File => "File in",
        Kind::Command => "Command in",
        Kind::Entry if row.detail.is_empty() => return "In Doma Keys".into(),
        Kind::Entry => return format!("In Doma Keys, for {}", row.detail),
    };
    if row.detail.is_empty() {
        return "Open window".into();
    }
    format!("{what} {}", row.detail)
}

impl<A: Around> App for Search<A> {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        if !self.model.is_open() {
            return Vec::new();
        }
        let size = &doma_toolkit::Look::built_in().size.search;
        // Where the main menu was, in which the first letter was typed.
        let bar = Bar {
            name: ids::SEARCH.into(),
            display: self.model.display.clone(),
            layer: Layer::Overlay,
            sides: [false, false, true, true],
            margins: [0.0.into(), 0.0.into(), size.edge.into(), size.edge.into()],
            keyboard: BarKeyboard::OnDemand,
            ..Bar::default()
        };
        vec![WindowSpec::bar(
            ids::SEARCH,
            bar,
            Extent::FitHeight(size.width),
        )]
    }

    fn view(&self, _: &str, cx: &ViewCx) -> View {
        let sizes = &cx.look().size;
        let size = &sizes.search;
        let words = "Type the name of an app, a window, a setting or a file, and Doma opens it. \
                     Search does sums, too.";
        let field = search_field(ids::INPUT, self.model.typed())
            .name("Search")
            // One goes on typing at the end, also after a restart.
            .select(self.model.typed().len()..self.model.typed().len())
            .first_focus();
        let results = column([self.results(cx)])
            .surface(Part::Sunk)
            .height(LINES as f32 * sizes.row + size.around)
            .rigid();
        let some = self.model.status() == Status::Results && !self.model.is_complete();
        let still = if some {
            "Still looking through your files"
        } else {
            ""
        };
        let inside = column([
            row([icon("search", sizes.icon), paragraph(words).grow()]).gap(size.icon_gap),
            row([text("Search for:"), field.grow()]).gap(size.icon_gap),
            results,
            row([
                label(ids::HINT, still).soft().grow(),
                button(ids::OPEN, self.model.verb())
                    .on_return()
                    .disabled(self.model.status() == Status::Nothing),
                button(ids::CANCEL, "Cancel").on_escape(),
            ])
            .gap(sizes.button.between),
        ])
        .gap(size.gap)
        .padding(size.padding);
        framed("search", "Search", inside)
            .closes(ids::CLOSE)
            .id(ids::SEARCH)
            .role(Kit::Search)
            .width(size.width)
    }

    /// What a file can do besides opening.
    fn menu(&self, _: &str, id: &str) -> Vec<MenuItem> {
        let row = ids::row(id).filter(|row| self.model.file_in(*row).is_some());
        row.map_or_else(Vec::new, |row| {
            vec![
                MenuItem::new(ids::result(row), "Open").bold(),
                MenuItem::new(ids::its_folder(row), "Open its folder"),
            ]
        })
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        let input = match (event.id.as_str(), event.what) {
            (ids::INPUT, What::Change(Value::Text(typed))) => Input::Type(typed),
            (ids::INPUT, What::Submit) | (ids::OPEN, What::Activate) => Input::Choose(None),
            (ids::CANCEL | ids::CLOSE, What::Activate)
            | (_, What::Cancel)
            | ("", What::Close | What::Active(false)) => Input::Close,
            (_, What::Key(press)) if press.is(Key::Down) => Input::Move(1),
            (_, What::Key(press)) if press.is(Key::Up) => Input::Move(-1),
            (ids::RESULTS, What::Part(row)) => Input::Point(row),
            (id, What::Activate) => match (ids::row(id), id.rsplit_once('.')) {
                (Some(row), _) => Input::Choose(Some(row)),
                (None, Some(("search.open-its-folder", row))) => match row.parse() {
                    Ok(row) => Input::ShowPlace(row),
                    Err(_) => return,
                },
                _ => return,
            },
            _ => return,
        };
        self.take(input, cx);
    }

    fn message(&mut self, message: Msg, cx: &mut Cx<Msg>) {
        match message {
            Msg::In(input) => self.take(input, cx),
            Msg::Open {
                app,
                files,
                name,
                token,
            } => self.around.open(app, files, token, name, cx),
            Msg::Picture(path, picture) => {
                self.pictures.insert(path, picture);
            }
            Msg::Done => {}
        }
    }

    fn desktop(&mut self, line: &ToProgram, cx: &mut Cx<Msg>) {
        let input = match line {
            ToProgram::Windows { list } => Input::Windows(list.iter().map(window).collect()),
            ToProgram::Displays { list, .. } => {
                Input::Displays(list.iter().map(|display| display.name.clone()).collect())
            }
            ToProgram::WindowChanged { window: one } => Input::WindowChanged(window(one)),
            ToProgram::WindowClosed { id } => Input::WindowClosed(*id),
            ToProgram::Lock { state } => Input::Locked(*state != LockState::Open),
            ToProgram::Done(done) => {
                // The only question Search asks the compositor. An app without menus refuses or says nothing.
                let request = done.request;
                let answer = done.clone().into_result().ok();
                let commands = answer
                    .and_then(|list| serde_json::from_value::<Commands>(list).ok())
                    .unwrap_or_default();
                let commands = commands.list.into_iter().map(|c| Command {
                    id: c.id,
                    name: c.name,
                    menu: c.menu,
                    keys: c.keys,
                });
                Input::Commands {
                    request,
                    commands: commands.collect(),
                }
            }
            _ => return,
        };
        self.take(input, cx);
    }

    fn stays_without_windows(&self) -> bool {
        true
    }

    fn save(&self) -> serde_json::Value {
        self.model.save()
    }
}

fn window(window: &doma_screens::protocol::Window) -> Window {
    Window {
        id: window.id,
        app: window.app.clone(),
        title: window.title.clone(),
        active: window.active,
        dialog: window.parent.is_some(),
    }
}

/// The name, with the parts that fit in bold.
fn marked(row: &Row) -> View {
    let mut words = RichText::new();
    let mut at = 0;
    for mark in &row.marks {
        words = words
            .plain(&row.name[at..mark.start])
            .styled(&row.name[mark.clone()], Type::ControlStrong);
        at = mark.end;
    }
    cut(rich("", words.plain(&row.name[at..])), row.kind)
}

/// What tests wait for.
fn value(kind: Kind) -> &'static str {
    match kind {
        Kind::Sum => "sum",
        Kind::App => "app",
        Kind::Window => "window",
        Kind::Setting => "setting",
        Kind::Folder => "folder",
        Kind::File => "file",
        Kind::Command => "command",
        Kind::Entry => "entry",
    }
}

#[cfg(test)]
mod tests;
