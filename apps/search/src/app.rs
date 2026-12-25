//! The window of Search: a part of the desktop that is there while it is open, and gone otherwise.
//!
//! The program itself stays, so that a tap on `Super` finds it ready.

use crate::apps::Picture as Drawing;
use crate::controls::{Hit, Rows};
use crate::ids;
use crate::model::{Command, Effect, Input, Model, Row, Status, Window};
use crate::pictures;
use crate::rank::Kind;
use crate::sum::Notation;
use doma_desktop::{Commands, LockState, ToCompositor, ToProgram, Topic, WindowAction};
use doma_toolkit::{
    App, AppInfo, Bar, BarKeyboard, Cx, Event, Extent, Fit, Icon, Key, Kit, Layer, Len, Paint,
    Part, Picture, RichText, Start, Type, Value, View, ViewCx, What, WindowSpec, column, icon_as,
    image, key_caps, label, large_search_field, rich, row, spacer, text,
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
            what: vec![Topic::Windows, Topic::Super, Topic::Lock],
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
        let size = &cx.look().size.search;
        let chosen = at == self.model.at();
        let soft = if chosen {
            Paint::SearchInkSoft
        } else {
            Paint::InkSoft
        };
        let name = if row_of.kind == Kind::Sum {
            text(row_of.name.as_str()).text(Type::Sum)
        } else {
            marked(row_of)
        };
        let mut detail = text(row_of.detail.as_str()).small().ink(soft).grow();
        // If there isn't enough room, the name is worth more than where it is.
        detail.lay.shrink = Some(1000.0);
        View::of(ids::result(at), Kit::ListItem, Hit)
            .name(row_of.name.as_str())
            .value(value(row_of.kind))
            .selected(chosen)
            .children([
                self.picture(row_of, 20.0),
                name,
                detail,
                text(row_of.kind.label()).small().ink(soft).rigid(),
            ])
            .height(size.row)
            .paddings(0.0, size.row_padding, 0.0, size.row_padding)
            .gap(size.row_gap)
    }

    fn results(&self, cx: &ViewCx) -> View {
        let height = cx.look().size.search.row;
        let padding = cx.look().size.search.row_padding;
        let instead = |value: &str, words: &str| {
            row([label(ids::STATUS, words).value(value).soft()])
                .height(height)
                .paddings(0.0, padding, 0.0, padding)
        };
        match self.model.status() {
            Status::Results => {
                let rows = self.model.rows().iter().enumerate();
                View::of(ids::RESULTS, Kit::List, Rows)
                    .name("Results")
                    .children(rows.map(|(at, row)| self.row(at, row, cx)))
            }
            Status::Nothing => instead("nothing", "Nothing found"),
            Status::Looking => instead("looking", "Looking through your files"),
            // The same height, so that the window doesn't jump for a frame.
            Status::Waiting => row([]).height(height),
        }
    }

    fn hint(&self, cx: &ViewCx) -> View {
        let size = &cx.look().size.search;
        // Keys stand on the line of the words beside them, which is a little above the middle.
        let key = |key: &str, does: &str| {
            let caps = key_caps(key, "").margins(0.0, 0.0, 2.0, 0.0);
            row([caps, text(does)]).gap(3.0)
        };
        let some = self.model.status() == Status::Results && !self.model.is_complete();
        let about = if some {
            "Still looking through your files"
        } else {
            "Apps, windows, commands, settings, files and sums"
        };
        row([
            key("Return", self.model.verb()),
            key("Esc", "closes"),
            spacer(),
            label(ids::HINT, about),
        ])
        .small()
        .soft()
        .gap(size.hint_gap)
        .paddings(0.0, 3.0, 0.0, 3.0)
        .margins(size.hint_above, 0.0, 0.0, 0.0)
    }
}

impl<A: Around> App for Search<A> {
    type Msg = Msg;

    fn windows(&self) -> Vec<WindowSpec> {
        if !self.model.is_open() {
            return Vec::new();
        }
        let size = &doma_toolkit::Look::built_in().size.search;
        let bar = Bar {
            name: ids::SEARCH.into(),
            layer: Layer::Overlay,
            sides: [true, false, false, false],
            margins: [Len::Part(size.top), 0.0.into(), 0.0.into(), 0.0.into()],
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
        let size = &cx.look().size.search;
        let field = large_search_field(ids::INPUT, self.model.typed())
            .name("Search")
            .hint("Search")
            // One goes on typing at the end, also after a restart.
            .select(self.model.typed().len()..self.model.typed().len())
            .first_focus();
        column([
            field,
            self.results(cx).margins(size.padding, 0.0, 0.0, 0.0),
            self.hint(cx),
        ])
        .id(ids::SEARCH)
        .role(Kit::Search)
        .name("Search")
        .surface(Part::Search)
        .padding(size.padding)
        .width(size.width)
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) {
        let input = match (event.id.as_str(), event.what) {
            (ids::INPUT, What::Change(Value::Text(typed))) => Input::Type(typed),
            (ids::INPUT, What::Submit) => Input::Choose(None),
            (_, What::Cancel) | ("", What::Close | What::Active(false)) => Input::Close,
            (_, What::Key(press)) if press.is(Key::Down) => Input::Move(1),
            (_, What::Key(press)) if press.is(Key::Up) => Input::Move(-1),
            (ids::RESULTS, What::Part(row)) => Input::Point(row),
            (id, What::Activate) => match ids::row(id) {
                Some(row) => Input::Choose(Some(row)),
                None => return,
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
            ToProgram::Super => Input::Toggle,
            ToProgram::Windows { list } => Input::Windows(list.iter().map(window).collect()),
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
            .styled(&row.name[mark.clone()], Type::SearchMark);
        at = mark.end;
    }
    let name = rich("", words.plain(&row.name[at..]));
    if row.kind == Kind::File {
        // The end of a file name says what it is.
        name.cut_middle()
    } else {
        name
    }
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
        Kind::Offer => "offer",
    }
}

#[cfg(test)]
mod tests;
