//! The window that opens and saves files.

use super::small::{choices, chosen};
use super::{ASK, Around, Msg};
use crate::dialogs::chooser::{
    Act, Ask, Before, Chooser, Do, News, Question, Reading, Row, Shape, Sort, Ticket,
};
use crate::dialogs::folder::Disk;
use crate::dialogs::ids::chooser as ids;
use crate::dialogs::memory::Memory;
use crate::dialogs::{Answer, FilesRequest, Purpose};
use doma_explorer::disk::Stop;
use doma_explorer::disk::watch::{Changes, Closeness, Watcher};
use doma_explorer::words::Now;
use doma_toolkit::*;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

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
    /// The owner has had time to see what this is about. See [`FilesRequest::room`].
    ready: bool,
    /// Somebody still types or clicks as if this window weren't there.
    busy: bool,
}

/// So long nothing can be picked for an app in a room, and once more after every `Return` and double-click that comes meanwhile.
const LOOK_FIRST: Duration = Duration::from_millis(700);

/// The columns of Explorer, and what each sorts by.
const COLUMNS: [(&str, Sort); 6] = [
    ("name", Sort::Name),
    ("size", Sort::Size),
    ("type", Sort::Type),
    ("changed", Sort::Changed),
    ("after-restart", Sort::AfterRestart),
    ("repository", Sort::Repository),
];

/// One of the large icons at the left, and the least that the list beside them gets.
const PLACE: [f32; 2] = [84.0, 54.0];
const LEAST: [f32; 2] = [460.0, 330.0];
const USUAL: [f32; 2] = [563.0, 400.0];
/// Before the fields below the list, and before the drop-down above it.
const LABELS: f32 = 92.0;
/// All buttons at the right.
const BUTTON: f32 = 75.0;

fn columns(sort: Sort, backwards: bool) -> Columns {
    let columns = Columns::new([
        Column::new("name", "Name", 156.0),
        Column::new("size", "Size", 64.0).right(),
        Column::new("type", "Type", 66.0),
        Column::new("changed", "Changed", 120.0),
        Column::new("after-restart", "After restart", 84.0),
        Column::new("repository", "Repository", 76.0),
    ]);
    let by = COLUMNS.iter().find(|(_, own)| *own == sort);
    let by = by.map_or("name", |(id, _)| id);
    if backwards {
        columns.sorted_backwards_by(by)
    } else {
        columns.sorted_by(by)
    }
}

impl Files {
    pub fn new(request: FilesRequest, around: &Around, cx: &mut Cx<Msg>) -> Files {
        let app = request.asking.id.clone();
        let ready = !request.room;
        if !ready {
            cx.after(LOOK_FIRST, Msg::Ready);
        }
        let mut before: Before = cx.preferences_as();
        before.folder = around
            .memory
            .as_deref()
            .and_then(|file| Memory::load(file).folder(&app));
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
            columns: columns(before.sort, before.backwards),
            ready,
            busy: false,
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
        let (Some(file), Some(folder)) = (self.memory.clone(), folder) else {
            return;
        };
        let app = self.app.clone();
        cx.work_with(move |_| {
            // Two dialogs at once may forget one of two folders, which is no loss.
            let mut memory = Memory::load(&file);
            memory.used(&app, &folder);
            if let Err(error) = memory.save(&file) {
                tracing::error!("{} can't be written: {error}", file.display());
            }
        });
    }

    pub fn preferences(&self) -> Before {
        self.chooser.look()
    }

    pub fn set_preferences(&mut self, cx: &mut Cx<Msg>) {
        let before: Before = cx.preferences_as();
        if before == self.chooser.look() {
            return;
        }
        self.columns = columns(before.sort, before.backwards);
        let work = self.chooser.set_look(&before);
        self.hand_out(work, cx);
    }

    fn act(&mut self, act: Act, cx: &mut Cx<Msg>) -> Option<Answer> {
        let (folder, asked) = (
            self.chooser.folder().to_path_buf(),
            self.chooser.question().is_some(),
        );
        let before = self.chooser.look();
        let work = self.chooser.act(act);
        if self.chooser.look() != before {
            cx.preferences_changed();
        }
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
        let mut windows = vec![
            WindowSpec::new(ids::WINDOW, self.chooser.title(), USUAL[0], USUAL[1])
                .min_size(LEAST[0], LEAST[1]),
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

    /// The time is over. If somebody was busy meanwhile, it runs once more.
    pub fn looked(&mut self, busy: bool, cx: &mut Cx<Msg>) {
        self.ready = !std::mem::take(&mut self.busy) && !busy;
        if !self.ready {
            cx.after(LOOK_FIRST, Msg::Ready);
        }
    }

    pub fn is_ready(&self) -> bool {
        self.ready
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
        let picks = match (id, &event.what) {
            (_, What::Key(_)) => true,
            (id, what) => {
                [ids::ACCEPT, ids::QUESTION_YES].contains(&id) || matches!(what, What::Open(_))
            }
        };
        if picks && !self.ready {
            self.busy = true;
            return None;
        }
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
            (ids::HIDDEN, What::Activate) => Act::Hidden(!self.chooser.hidden()),
            (ids::AS_LIST, What::Activate) => Act::Shape(Shape::List),
            (ids::AS_DETAILS, What::Activate) => Act::Shape(Shape::Details),
            (ids::NAME, What::Change(Value::Text(name))) => Act::Name(name),
            (ids::FOLDER, What::Change(Value::Choice(at))) => {
                Act::Go(self.chooser.look_in().0.get(at)?.path.clone())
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
            (_, What::Key(press)) if press.key == Key::Char('h') && press.mods == Mods::CTRL => {
                Act::Hidden(!self.chooser.hidden())
            }
            (_, What::Key(press)) => key(&press)?,
            (id, what) => {
                let (id, value) = chosen(&self.chooser.choices, id, &what, ids::choice)?;
                Act::Choice { id, value }
            }
        };
        self.act(act, cx)
    }

    /// What the tool **Views** opens.
    pub fn menu(&self) -> Vec<MenuItem> {
        let shape = self.chooser.shape();
        vec![
            MenuItem::new(ids::AS_LIST, "List").chosen(shape == Shape::List),
            MenuItem::new(ids::AS_DETAILS, "Details").chosen(shape == Shape::Details),
            MenuItem::line(),
            MenuItem::new(ids::HIDDEN, "Hidden files")
                .checked(self.chooser.hidden())
                .keys("Ctrl+H"),
        ]
    }

    pub fn view(&self, window: &str, cx: &ViewCx) -> View {
        if window == ASK {
            return self.question();
        }
        let mut beside = vec![self.list(cx).grow()];
        if let Some(notice) = self.chooser.notice() {
            beside.push(
                row([
                    icon("warning", 16.0),
                    paragraph(notice).id(ids::NOTICE).grow(),
                ])
                .gap(6.0)
                .paddings(4.0, 6.0, 4.0, 6.0)
                .surface(Part::Tip)
                .rigid(),
            );
        }
        beside.push(self.fields());
        column([
            self.tools(),
            row([self.places(cx), column(beside).gap(8.0).grow()])
                .align(Align::Stretch)
                .gap(8.0)
                .grow(),
            self.foot(),
        ])
        .gap(6.0)
        .paddings(8.0, 8.0, 7.0, 8.0)
    }

    /// Where one is, and the ways out of there.
    fn tools(&self) -> View {
        let chooser = &self.chooser;
        let (places, open) = chooser.look_in();
        let up = open > 0;
        let names = places
            .iter()
            .map(|place| Choice::new(place.title.as_str()).icon(place.icon));
        let words = match chooser.purpose() {
            Purpose::Open { .. } => "Look in:",
            _ => "Save in:",
        };
        row([
            // As high as the drop-down, so that the words of both stand on one line.
            text(words)
                .text_right()
                .size(PLACE[0] + 4.0, Look::built_in().size.field.height)
                .margins(0.0, 4.0, 0.0, 0.0)
                .rigid(),
            drop_down(ids::FOLDER, Some(open), names)
                .name("Folder")
                .grow(),
            row([
                tool(ids::BACK, "back")
                    .tip("Back")
                    .shortcut("Alt+Left")
                    .enabled(chooser.can_go_back()),
                tool(ids::FORWARD, "forward")
                    .tip("Forward")
                    .shortcut("Alt+Right")
                    .enabled(chooser.can_go_forward()),
                tool(ids::UP, "up").tip("Up").shortcut("Alt+Up").enabled(up),
                tool(ids::NEW_FOLDER, "new-folder")
                    .tip("New folder")
                    .shortcut("Alt+N"),
                tool(ids::VIEWS, "views").tip("Views").only_drop(),
            ])
            .margins(0.0, 0.0, 0.0, 4.0)
            .rigid(),
        ])
        .gap(4.0)
        .rigid()
    }

    /// Large icons of the places that people go to, as many as fit. The rest is in **Look in**.
    fn places(&self, cx: &ViewCx) -> View {
        let chooser = &self.chooser;
        // Above and below are the tools and the line at the bottom.
        let room = cx.window_size().1 - 75.0;
        let fit = ((room / PLACE[1]) as usize).clamp(1, chooser.places.len().max(1));
        let count = fit.min(chooser.places.len());
        let mut places = List::new(ids::PLACES, count)
            .name("Places")
            .row_height(PLACE[1])
            .rows_like(Part::Place)
            .selection(&Selection::maybe(chooser.place().filter(|at| *at < count)))
            .show(cx, |at| {
                let place = &chooser.places[at];
                column([
                    icon(place.icon, 32.0),
                    text(place.title.as_str()).text(Type::Label),
                ])
                .align(Align::Center)
                .justify(Justify::Center)
                .gap(2.0)
                .id(ids::place(&place.title))
                .name(place.title.as_str())
            })
            .bar_when_needed()
            .surface(Part::Places)
            .width(PLACE[0] + 4.0);
        places.lay.grow = None;
        places.lay.shrink = Some(0.0);
        places
    }

    fn list(&self, cx: &ViewCx) -> View {
        let chooser = &self.chooser;
        let now = Now(cx.now().clone());
        let name = self.chooser.look_in();
        let name = name.0[name.1].title.clone();
        let many = matches!(chooser.purpose(), Purpose::Open { multiple: true, .. });
        let list = match chooser.shape() {
            Shape::Details => {
                let columns = self.columns.fit(cx, ids::LIST);
                let list = List::new(ids::LIST, chooser.count())
                    .name(name)
                    .selection(&self.selection())
                    .columns(&columns)
                    .typing();
                let list = if many { list.many() } else { list };
                list.show(cx, |at| match chooser.row(at, &now) {
                    Some(row) => called(columns.row(cx, details(&row)), &row),
                    None => View::new(),
                })
            }
            Shape::List => {
                let icons = Icons::new(ids::LIST, chooser.count())
                    .view(IconView::List)
                    .name(name)
                    .selection(&self.selection())
                    .typing();
                let icons = if many { icons.many() } else { icons };
                icons.show(cx, |at| match chooser.row(at, &now) {
                    Some(row) => called(named_row(&row), &row),
                    None => View::new(),
                })
            }
        };
        let list = list
            .surface(Part::Sunk)
            .busy(chooser.reading() == Reading::Waiting)
            .bar_when_needed();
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
        let words = row([label("chooser.empty", empty).ink(Paint::InkOff)])
            .justify(Justify::Center)
            .pinned(0.0, 60.0, 0.0, Len::Auto);
        stack([list, words]).grow()
    }

    /// The name, which files show, and the two ways to end.
    fn fields(&self) -> View {
        let chooser = &self.chooser;
        let words = |words: &str| text(words).width(LABELS).rigid();
        let mut lines = Vec::new();
        let field = match chooser.purpose() {
            Purpose::Open { folders: true, .. } => Some("Folder:"),
            Purpose::Open { .. } | Purpose::Save { .. } => Some("File name:"),
            Purpose::SaveAll { .. } => None,
        };
        let problem = chooser.problem();
        if let Some(name) = field {
            let field = text_field(ids::NAME, chooser.name())
                .name(name.trim_end_matches(':'))
                .invalid(problem.is_some());
            let field = match chooser.purpose() {
                Purpose::Save { .. } => field.select(0..chooser.name_stem()),
                _ => field,
            };
            lines.push(row([words(name), field.grow()]));
        }
        if let Some(problem) = problem {
            lines.push(field_note(ids::NAME_PROBLEM, problem).margins(-3.0, 0.0, 0.0, LABELS));
        }
        let (filters, on) = chooser.filters();
        if !filters.is_empty() {
            let all = filters.len();
            let names = filters.into_iter().chain(["All files".to_string()]);
            lines.push(row([
                words("Files of type:"),
                drop_down(ids::FILTER, Some(on.unwrap_or(all)), names)
                    .name("Files of type")
                    .grow(),
            ]));
        }
        lines.extend(choices(&chooser.choices, ids::choice, LABELS));
        let accept = button(ids::ACCEPT, chooser.accept_label());
        // Somebody who is typing somewhere else gives no folder away.
        let accept = match chooser.gives_folder() {
            true => accept,
            false => accept.on_return(),
        };
        let ends = column([
            accept
                .min_width(BUTTON)
                .enabled(chooser.can_accept() && self.ready),
            button(ids::CANCEL, "Cancel").min_width(BUTTON).on_escape(),
        ])
        .align(Align::Stretch)
        .gap(5.0)
        .rigid();
        row([
            column(lines).gap(7.0).paddings(1.0, 0.0, 0.0, 0.0).grow(),
            ends,
        ])
        .align(Align::Start)
        .gap(14.0)
        .rigid()
    }

    /// What survives a restart, and who asks.
    fn foot(&self) -> View {
        let chooser = &self.chooser;
        let (words, value) = chooser.persistence();
        let goes = value == "temporary";
        let sign = goes.then(|| icon("badge-clock", 16.0).rigid());
        let about = label(ids::PERSISTENCE, words).value(value).cut_middle();
        let about = if goes { about } else { about.soft() };
        let asking = format!("For {}", chooser.asking.replace("An app", "an app"));
        row(sign
            .into_iter()
            .chain([about.grow(), label(ids::ASKING, asking).soft().rigid()]))
        .gap(5.0)
        .height(17.0)
        .rigid()
    }

    fn question(&self) -> View {
        match self.chooser.question() {
            Some(Question::Replace(path)) => {
                let name = doma_explorer::home::name_of(path);
                alert(
                    ids::QUESTION,
                    "warning",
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
                    text("Name:").margins(0.0, 0.0, 3.0, 0.0),
                    text_field(ids::QUESTION_NAME, name.as_str())
                        .name("Name")
                        .invalid(problem.is_some()),
                    field_note(ids::NAME_PROBLEM, problem.clone().unwrap_or_default()),
                ],
                [
                    button(ids::QUESTION_YES, "OK")
                        .on_return()
                        .disabled(name.trim().is_empty()),
                    button(ids::QUESTION_NO, "Cancel").on_escape(),
                ],
            ),
            None => View::new(),
        }
    }
}

/// The icon and the name of a file.
fn named_row(file: &Row) -> View {
    let icon = Icon {
        name: file.icon.into(),
        size: 16.0,
        temporary: file.temporary,
        dims: true,
    };
    let icon = match file.link {
        true => link_icon(icon),
        false => icon_as(icon),
    };
    named_with(icon, file.name.as_str()).encrypted(file.repo == "Encrypted")
}

/// The cells of a file, in the words of Explorer.
fn details(file: &Row) -> [View; 6] {
    let after = text(file.after_restart);
    [
        named_row(file),
        text(file.size.as_str()),
        text(file.type_),
        text(file.changed.as_str()),
        // What is kept is the normal thing.
        if file.temporary {
            after
        } else {
            after.ink(Paint::InkOff)
        },
        text(file.repo),
    ]
}

/// What tests and readers of the screen know of a file.
fn called(view: View, file: &Row) -> View {
    view.id(file.id.as_str())
        .role(if file.folder {
            Role::Folder
        } else {
            Role::File
        })
        .name(file.name.as_str())
        .value(file.value)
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
