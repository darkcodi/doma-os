//! The window that opens and saves files.

use super::small::{choices, chosen};
use super::{ASK, Around, Msg};
use crate::dialogs::chooser::{Act, Ask, Chooser, Do, News, Question, Reading, Sort, Ticket};
use crate::dialogs::folder::Disk;
use crate::dialogs::ids::chooser as ids;
use crate::dialogs::memory::Memory;
use crate::dialogs::{Answer, FilesRequest, Purpose};
use doma_explorer::disk::Stop;
use doma_explorer::disk::watch::{Changes, Closeness, Watcher};
use doma_explorer::kinds::Kind;
use doma_explorer::words::Now;
use doma_toolkit::*;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

pub struct Files {
    chooser: Chooser,
    disk: Arc<dyn Disk>,
    working: HashMap<Ticket, Stop>,
    watcher: Option<Watcher>,
    /// Who asks, and where to remember the folder for it.
    app: String,
    memory: Option<PathBuf>,
    /// As the list reported it last. It knows where `Shift` goes on from.
    selection: Selection,
    columns: Columns,
}

/// The columns of Explorer, and what each sorts by.
const COLUMNS: [(&str, Sort); 5] = [
    ("name", Sort::Name),
    ("after-restart", Sort::AfterRestart),
    ("repository", Sort::Repository),
    ("size", Sort::Size),
    ("changed", Sort::Changed),
];

fn columns(look: &Look) -> Columns {
    let sizes = &look.size.files;
    Columns::new([
        Column::growing("name", "Name", sizes.name_min),
        Column::new("after-restart", "After restart", sizes.kept),
        Column::new("repository", "Repository", sizes.repository),
        Column::new("size", "Size", sizes.size).right(),
        Column::new("changed", "Changed", sizes.changed),
    ])
    .sorted_by("name")
}

impl Files {
    pub fn new(request: FilesRequest, around: &Around, cx: &mut Cx<Msg>) -> Files {
        let app = request.asking.id.clone();
        let before = around
            .memory
            .as_deref()
            .map(Memory::load)
            .unwrap_or_default()
            .before(&app);
        let (chooser, work) = Chooser::start(request, &before, around.home.clone());
        let sender = cx.sender();
        let tell = move |changes: Changes| {
            for folder in changes.whole {
                sender.send(Msg::Files(News::Changed(folder)));
            }
        };
        let mut files = Files {
            chooser,
            disk: around.disk.clone(),
            working: HashMap::new(),
            // Without it, the list shows the folder as it was.
            watcher: Watcher::new(tell).ok(),
            app,
            memory: around.memory.clone(),
            selection: Selection::none(),
            columns: columns(Look::built_in()),
        };
        // Nothing can be decided before the owner has seen anything.
        files.hand_out(work, cx);
        if matches!(files.chooser.purpose(), Purpose::Save { .. }) {
            cx.focus(ids::WINDOW, ids::NAME);
        } else {
            cx.focus(ids::WINDOW, ids::LIST);
        }
        files
    }

    /// Starts what the model asks for. Returns the answer if the owner has decided.
    fn hand_out(&mut self, work: Vec<Do>, cx: &mut Cx<Msg>) -> Option<Answer> {
        let mut decided = None;
        for work in work {
            match work {
                Do::Ask(ticket, ask) => {
                    let stop = Stop::default();
                    self.working.insert(ticket, stop.clone());
                    let disk = self.disk.clone();
                    let lost = Lost {
                        ticket,
                        sender: Some(cx.sender()),
                    };
                    cx.work_with(move |_| {
                        let news = perform(&*disk, ticket, ask, &stop);
                        lost.found(news);
                    });
                }
                Do::Stop(ticket) => {
                    if let Some(stop) = self.working.remove(&ticket) {
                        stop.now();
                    }
                }
                Do::Watch(folder) => {
                    if let Some(watcher) = &self.watcher {
                        watcher.set(&[(folder, Closeness::Whole)]);
                    }
                }
                Do::Answer(answer, folder) => {
                    self.remember(folder, cx);
                    decided = Some(answer);
                }
            }
        }
        decided
    }

    fn remember(&self, folder: Option<PathBuf>, cx: &mut Cx<Msg>) {
        let Some(file) = self.memory.clone() else {
            return;
        };
        let (app, look) = (self.app.clone(), self.chooser.look());
        cx.work_with(move |_| {
            // Two dialogs at once may forget one of two folders, which is no loss.
            let mut memory = Memory::load(&file);
            memory.used(&app, folder.as_deref(), look);
            if let Err(error) = memory.save(&file) {
                eprintln!("doma-portal: {} can't be written: {error}", file.display());
            }
        });
    }

    fn act(&mut self, act: Act, cx: &mut Cx<Msg>) -> Option<Answer> {
        let (folder, asked) = (
            self.chooser.folder().to_path_buf(),
            self.chooser.question().is_some(),
        );
        let work = self.chooser.act(act);
        let answer = self.hand_out(work, cx);
        if self.chooser.folder() != folder
            && !matches!(self.chooser.purpose(), Purpose::Save { .. })
        {
            cx.focus(ids::WINDOW, ids::LIST);
        }
        if self.chooser.question().is_some() && !asked {
            let first = match self.chooser.question() {
                Some(Question::NewFolder { .. }) => ids::QUESTION_NAME,
                _ => ids::QUESTION_NO,
            };
            cx.focus(ASK, first);
        }
        answer
    }

    pub fn hear(&mut self, news: News, cx: &mut Cx<Msg>) -> Option<Answer> {
        let asked = self.chooser.question().is_some();
        let work = self.chooser.hear(news);
        if let [row, ..] = self.chooser.selected_rows()[..]
            && self.selection.is_empty()
        {
            cx.reveal(ids::WINDOW, ids::LIST, row);
        }
        if self.chooser.question().is_some() && !asked {
            cx.focus(ASK, ids::QUESTION_NO);
        }
        self.hand_out(work, cx)
    }

    pub fn windows(&self) -> Vec<WindowSpec> {
        let look = Look::built_in();
        let [width, height] = look.size.open.settings;
        let mut windows = vec![
            WindowSpec::framed(ids::WINDOW, self.chooser.title(), [width + 70.0, height])
                .min_size(480.0, 320.0),
        ];
        match self.chooser.question() {
            Some(Question::Replace(_)) => {
                windows.push(WindowSpec::alert(ASK, "Replace", ids::WINDOW))
            }
            Some(Question::NewFolder { .. }) => {
                windows.push(WindowSpec::dialog(
                    ASK,
                    "New folder",
                    ids::WINDOW,
                    look.size.open.rename[0],
                ));
            }
            None => {}
        }
        windows
    }

    pub fn row_of(&self, list: &str, name: &str) -> Option<usize> {
        match list {
            ids::LIST => self.chooser.row_of(name),
            ids::PLACES => self
                .chooser
                .places
                .iter()
                .position(|place| place.title == name),
            _ => None,
        }
    }

    /// The selection of the list, with the place where the keyboard is as long as it fits.
    fn selection(&self) -> Selection {
        let rows = self.chooser.selected_rows();
        if self.selection.rows().eq(rows.iter().copied()) {
            self.selection.clone()
        } else {
            rows.into_iter().collect()
        }
    }

    pub fn event(&mut self, event: Event, cx: &mut Cx<Msg>) -> Option<Answer> {
        let id = event.id.as_str();
        if event.window == ASK {
            let act = match (id, event.what) {
                (ids::QUESTION_YES, What::Activate) => Act::Yes,
                (ids::QUESTION_NAME, What::Change(Value::Text(name))) => Act::FolderName(name),
                (ids::QUESTION_NO, What::Activate) | (_, What::Close | What::Cancel) => Act::No,
                _ => return None,
            };
            return self.act(act, cx);
        }
        let act = match (id, event.what) {
            ("", What::Close) | (ids::CANCEL, What::Activate) | (_, What::Cancel) => Act::Cancel,
            (ids::ACCEPT, What::Activate) => Act::Accept,
            (ids::BACK, What::Activate) => Act::Back,
            (ids::FORWARD, What::Activate) => Act::Forward,
            (ids::UP, What::Activate) => Act::Up,
            (ids::NEW_FOLDER, What::Activate) => Act::NewFolder,
            (ids::HIDDEN, What::Change(Value::Bool(on))) => Act::Hidden(on),
            (ids::NAME, What::Change(Value::Text(name))) => Act::Name(name),
            (ids::FOLDER, What::Change(Value::Choice(at))) => {
                Act::Go(self.chooser.way_up().get(at)?.1.clone())
            }
            (ids::FILTER, What::Change(Value::Choice(at))) => {
                let (titles, _) = self.chooser.filters();
                Act::Filter((at < titles.len()).then_some(at))
            }
            (ids::PLACES, What::Select(rows)) => Act::Go(
                self.chooser
                    .places
                    .get(rows.lead.or(rows.single())?)?
                    .path
                    .clone(),
            ),
            (ids::LIST, What::Select(rows)) => {
                let act = Act::Select(rows.rows().collect());
                self.selection = rows;
                act
            }
            (ids::LIST, What::Open(row)) => Act::Open(row),
            (ids::LIST, What::Typed(typed)) => {
                let now = Now(cx.now().clone());
                let names: Vec<String> = (0..self.chooser.count())
                    .map(|row| {
                        self.chooser
                            .row(row, &now)
                            .map(|row| row.name)
                            .unwrap_or_default()
                    })
                    .collect();
                let found = typed.pick(&self.selection(), names.len(), |at| names[at].as_str())?;
                if let Some(row) = found.single() {
                    cx.reveal(ids::WINDOW, ids::LIST, row);
                }
                let act = Act::Select(found.rows().collect());
                self.selection = found;
                act
            }
            (ids::LIST, What::Columns(columns)) => {
                self.columns = columns;
                let (name, backwards) = self.columns.sort()?;
                let sort = COLUMNS.iter().find(|(id, _)| *id == name)?.1;
                Act::Sort(sort, backwards)
            }
            (_, What::Key(press)) => key(&press)?,
            (id, what) => {
                let (id, value) = chosen(&self.chooser.choices, id, &what, ids::choice)?;
                Act::Choice { id, value }
            }
        };
        self.act(act, cx)
    }

    pub fn view(&self, window: &str, cx: &ViewCx) -> View {
        if window == ASK {
            return self.question();
        }
        let look = cx.look();
        let gap = look.size.settings.pages_margin;
        let mut parts = vec![self.tools(), self.body(cx)];
        if let Purpose::Save { .. } = self.chooser.purpose() {
            let problem = self.chooser.problem();
            parts.push(
                row([
                    text("Name").rigid(),
                    text_field(ids::NAME, self.chooser.name())
                        .name("Name")
                        .select(0..self.chooser.name_stem())
                        .invalid(problem.is_some())
                        .grow(),
                ])
                .gap(10.0),
            );
            if let Some(problem) = problem {
                parts.push(field_note(ids::NAME_PROBLEM, problem));
            }
        }
        parts.extend(choices(&self.chooser.choices, ids::choice));
        if let Some(notice) = self.chooser.notice() {
            parts.push(
                row([icon("warn", 16.0), paragraph(notice).id(ids::NOTICE).grow()])
                    .gap(8.0)
                    .paddings(6.0, 9.0, 6.0, 9.0)
                    .surface(Part::Warning)
                    .rigid(),
            );
        }
        parts.push(self.foot());
        column(parts).gap(gap).paddings(gap, 12.0, 12.0, 12.0)
    }

    /// Where one is, and the ways out of there.
    fn tools(&self) -> View {
        let chooser = &self.chooser;
        let arrow = |id: &str, sign: &'static str, name: &str, keys: &str| {
            View::of(id, Kit::Button, Arrow(sign))
                .name(name)
                .tooltip(name)
                .shortcut(keys)
        };
        let way = chooser.way_up();
        let names = way.iter().map(|(name, path)| {
            Choice::new(name.as_str()).icon(if path.as_os_str() == "/" {
                "disk"
            } else {
                "folder"
            })
        });
        row([
            arrow(ids::BACK, "left", "Back", "Alt+Left").enabled(chooser.can_go_back()),
            arrow(ids::FORWARD, "right", "Forward", "Alt+Right").enabled(chooser.can_go_forward()),
            arrow(ids::UP, "up", "The folder around it", "Alt+Up").enabled(way.len() > 1),
            gap(2.0),
            drop_down(ids::FOLDER, Some(0), names).name("Folder"),
            spacer(),
            check_box(ids::HIDDEN, "Hidden files", chooser.hidden())
                .shortcut("Ctrl+H")
                .rigid(),
            button(ids::NEW_FOLDER, "New folder…").shortcut("Alt+N"),
        ])
        .gap(6.0)
        .rigid()
    }

    fn body(&self, cx: &ViewCx) -> View {
        let look = cx.look();
        let chooser = &self.chooser;
        let places = List::new(ids::PLACES, chooser.places.len())
            .name("Places")
            .row_height(look.size.settings.page_row)
            .selection(&Selection::maybe(chooser.place()))
            .show(cx, |at| {
                let place = &chooser.places[at];
                row([
                    icon(place.icon, look.size.icon_medium),
                    text(place.title.as_str()).grow(),
                ])
                .gap(7.0)
                .paddings(
                    0.0,
                    look.size.list.item_padding,
                    0.0,
                    look.size.list.item_padding,
                )
                .id(ids::place(&place.title))
                .name(place.title.as_str())
            })
            .surface(Part::Sunk)
            .width(look.size.settings.pages);
        let mut places = places;
        places.lay.grow = None;
        places.lay.shrink = Some(0.0);
        row([places, self.list(cx)])
            .align(Align::Stretch)
            .gap(look.size.settings.pages_margin)
            .grow()
    }

    fn list(&self, cx: &ViewCx) -> View {
        let look = cx.look();
        let chooser = &self.chooser;
        let now = Now(cx.now().clone());
        let columns = self.columns.fit(cx, ids::LIST);
        let zones = chooser.zones();
        let mut groups = vec![if zones.known {
            Group::kept(zones.kept, look)
        } else {
            Group::new(zones.kept).on(Part::Kept)
        }];
        if let Some(count) = zones.temporary {
            let whole = zones.kept == 0 && chooser.persistence().1 == "temporary";
            if whole {
                groups.clear();
            }
            let meaning = if whole {
                "Everything in here is gone after the next restart"
            } else {
                "Gone after the next restart"
            };
            groups.push(Group::temporary("Temporary", meaning, count, look));
        }
        let mut list = List::new(ids::LIST, chooser.count())
            .name(
                chooser
                    .way_up()
                    .first()
                    .map(|(name, _)| name.clone())
                    .unwrap_or_default(),
            )
            .selection(&self.selection())
            .columns(&columns)
            .typing()
            .groups(groups);
        if let Purpose::Open { multiple: true, .. } = chooser.purpose() {
            list = list.many();
        }
        let list = list
            .show(cx, |at| match chooser.row(at, &now) {
                Some(row) => file_row(&row, &columns, cx),
                None => View::new(),
            })
            .surface(Part::Sunk)
            .busy(chooser.reading() == Reading::Waiting);
        let empty = match chooser.reading() {
            Reading::Ready if chooser.count() == 0 => {
                match (chooser.purpose(), chooser.filters().1) {
                    (Purpose::Open { folders: true, .. } | Purpose::SaveAll { .. }, _) => {
                        "No folders in here"
                    }
                    (_, Some(_)) => "Nothing in here that fits",
                    _ => "This folder is empty",
                }
            }
            Reading::Failed => "This folder can't be shown",
            _ => return list,
        };
        let words = row([label("chooser.empty", empty).soft()])
            .justify(Justify::Center)
            .pinned(0.0, 60.0, 0.0, Len::Auto);
        stack([list, words]).grow()
    }

    /// What survives, who asks, and the two ways to end.
    fn foot(&self) -> View {
        let chooser = &self.chooser;
        let (words, value) = chooser.persistence();
        let peg = match value {
            "persistent" => Some(Part::PegKept),
            "inherited" => Some(Part::PegKeptWith),
            "temporary" => Some(Part::PegTemporary),
            _ => None,
        };
        let mut about = Vec::new();
        about.extend(peg.map(|peg| View::new().surface(peg).size(9.0, 9.0).rigid()));
        about.push(label(ids::PERSISTENCE, words).value(value).small().grow());
        let mut parts = vec![
            column([
                row(about).gap(6.0),
                label(
                    ids::ASKING,
                    format!("For {}", chooser.asking.replace("An app", "an app")),
                )
                .small()
                .soft(),
            ])
            .grow(),
        ];
        let (filters, on) = chooser.filters();
        if !filters.is_empty() {
            let all = filters.len();
            let names = filters.into_iter().chain(["All files".to_string()]);
            parts.push(
                drop_down(ids::FILTER, Some(on.unwrap_or(all)), names)
                    .name("Show")
                    .rigid(),
            );
        }
        parts.extend([
            button(ids::CANCEL, "Cancel").on_escape(),
            button(ids::ACCEPT, chooser.accept_label())
                .on_return()
                .enabled(chooser.can_accept()),
        ]);
        row(parts).gap(9.0).rigid()
    }

    fn question(&self) -> View {
        match self.chooser.question() {
            Some(Question::Replace(path)) => {
                let name = doma_explorer::home::name_of(path);
                alert(
                    ids::QUESTION,
                    "warn",
                    format!("Replace {name}?"),
                    "There is a file with this name already. What is in it now will be gone.",
                    [
                        button(ids::QUESTION_YES, "Replace"),
                        button(ids::QUESTION_NO, "Cancel").on_return().on_escape(),
                    ],
                )
            }
            Some(Question::NewFolder { name, problem }) => dialog(
                "folder",
                [
                    text_field(ids::QUESTION_NAME, name.as_str())
                        .name("Name")
                        .invalid(problem.is_some()),
                    field_note(ids::NAME_PROBLEM, problem.clone().unwrap_or_default()),
                ],
                [
                    button(ids::QUESTION_NO, "Cancel").on_escape(),
                    button(ids::QUESTION_YES, "Make it")
                        .on_return()
                        .disabled(name.trim().is_empty()),
                ],
            ),
            None => View::new(),
        }
    }
}

/// A button with a sign on it. Its name isn't drawn, and is there for everybody who reads the controls.
#[derive(Debug, PartialEq)]
struct Arrow(&'static str);

impl Arrow {
    fn button() -> Button {
        Button {
            small: true,
            ..Button::default()
        }
    }
}

impl Control for Arrow {
    fn lay(&self, view: &View, look: &Look) -> Lay {
        Arrow::button().lay(view, look)
    }
    fn surface(&self, view: &View) -> Option<Part> {
        Arrow::button().surface(view)
    }
    fn measure(&self, _: &View, _: Space, cx: &mut MeasureCx) -> Size {
        let (width, height) = cx.glyph_size(self.0).unwrap_or((14.0, 14.0));
        Size::new(cx.px(width), cx.px(height))
    }
    fn draw(&self, cx: &mut DrawCx) {
        let (ink, place) = (cx.ink(), cx.inner());
        cx.sign(self.0, ink, place);
    }
    fn input(&self, input: &Input, cx: &mut InputCx) -> bool {
        Arrow::button().input(input, cx)
    }
    fn focusable(&self) -> bool {
        true
    }
}

fn file_row(row_: &crate::dialogs::chooser::Row, columns: &Columns, cx: &ViewCx) -> View {
    let gap = cx.look().size.files.icon_gap;
    let peg = match row_.value {
        "persistent" => Some(Part::PegKept),
        "inherited" => Some(Part::PegKeptWith),
        "temporary" => Some(Part::PegTemporary),
        _ => None,
    };
    let quiet = |view: View, quiet: bool| if quiet { view.soft() } else { view };
    let picture = Icon {
        name: picture(row_.kind).into(),
        size: 16.0,
        temporary: row_.temporary,
        dims: false,
    };
    let mut state: Vec<View> = peg
        .map(|peg| View::new().surface(peg).size(9.0, 9.0).rigid())
        .into_iter()
        .collect();
    state.push(quiet(text(row_.lasting.as_str()), row_.inherited).grow());
    columns
        .row(
            cx,
            [
                row([
                    icon_as(picture),
                    text(row_.name.as_str()).cut_middle().grow(),
                ])
                .gap(gap),
                row(state).gap(gap),
                quiet(text(row_.repo), row_.inherited),
                text(row_.size.as_str()).text(Type::Number).soft(),
                text(row_.changed.as_str()).text(Type::Number).soft(),
            ],
        )
        .id(row_.id.as_str())
        .role(if row_.folder {
            Role::Folder
        } else {
            Role::File
        })
        .name(row_.name.as_str())
        .value(row_.value)
}

/// The icon for a kind of file, as in Explorer.
fn picture(kind: Kind) -> &'static str {
    match kind {
        Kind::Folder => "folder",
        Kind::Text => "text",
        Kind::Settings => "toml",
        Kind::Image => "image",
        Kind::Video => "video",
        Kind::Audio => "audio",
        Kind::Table => "table",
        Kind::Pdf => "pdf",
        Kind::Document => "document",
        Kind::Slides => "slides",
        Kind::Model => "model",
        Kind::Archive => "archive",
        Kind::Key => "key-file",
        Kind::Font => "font",
        Kind::Program => "program",
        Kind::Disk => "disk-image",
        Kind::Other => "file",
    }
}

/// Keys that nothing in the window wanted.
fn key(press: &KeyPress) -> Option<Act> {
    match press.key {
        Key::Backspace if press.mods.is_none() => Some(Act::Up),
        _ => None,
    }
}

fn perform(disk: &dyn Disk, ticket: Ticket, ask: Ask, stop: &Stop) -> News {
    match ask {
        Ask::Read(folder) => News::Contents(ticket, disk.read(&folder, stop)),
        Ask::Count {
            folder,
            names,
            hidden,
        } => News::Counts(ticket, disk.count(&folder, &names, hidden, stop)),
        Ask::Rules => News::Rules(ticket, disk.rules()),
        Ask::Places(folders) => News::Places(ticket, disk.places(&folders)),
        Ask::MakeFolder { folder, name } => {
            News::FolderMade(ticket, disk.make_folder(&folder, &name))
        }
        Ask::LookAt(path) => News::Found(ticket, disk.look_at(&path)),
        Ask::FreePaths { folder, names } => {
            News::FreePaths(ticket, disk.free_paths(&folder, &names))
        }
    }
}

/// Says that nobody works on a request any more, if its thread ends without an answer.
struct Lost {
    ticket: Ticket,
    sender: Option<Sender<Msg>>,
}

impl Lost {
    fn found(mut self, news: News) {
        if let Some(sender) = self.sender.take() {
            sender.send(Msg::Files(news));
        }
    }
}

impl Drop for Lost {
    fn drop(&mut self) {
        if let Some(sender) = self.sender.take() {
            sender.send(Msg::Files(News::Lost(self.ticket)));
        }
    }
}
