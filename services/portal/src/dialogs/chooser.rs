//! Choosing files to open, and names to save under.
//!
//! The model behind the window. It draws nothing and waits for nothing: what takes time leaves it as a [`Do`] and comes
//! back as [`News`], in any order, or never.

use super::folder::{Found, Place, Why};
use super::{Answer, Choices, FilesRequest, Filter, Purpose, text, uri};
use doma_explorer::disk::read::Entry;
use doma_explorer::home::{Home, shown};
use doma_explorer::kinds::{Kind, stem};
use doma_explorer::rules::{InFolder, Lasting, Repo, Rules};
use doma_explorer::words::{self, Now};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

/// Names one request. An older answer is too late, and is ignored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Ticket(u64);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Do {
    Ask(Ticket, Ask),
    /// Nobody needs the answer any more.
    Stop(Ticket),
    /// Say when something in this folder changes, and in no other.
    Watch(PathBuf),
    /// The owner has decided. The window closes. Remembers the folder for the next time.
    Answer(Answer, Option<PathBuf>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    Read(PathBuf),
    Count {
        folder: PathBuf,
        names: Vec<OsString>,
        hidden: bool,
    },
    Rules,
    /// The folders among these that exist, and the drives.
    Places(Vec<String>),
    MakeFolder {
        folder: PathBuf,
        name: String,
    },
    LookAt(PathBuf),
    FreePaths {
        folder: PathBuf,
        names: Vec<OsString>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum News {
    Contents(Ticket, Result<Vec<Entry>, Why>),
    Counts(Ticket, Vec<(OsString, u64)>),
    Rules(Ticket, Result<Rules, Why>),
    Places(Ticket, Vec<Place>),
    FolderMade(Ticket, Result<(), Why>),
    Found(Ticket, Result<Found, Why>),
    FreePaths(Ticket, Result<Vec<PathBuf>, Why>),
    /// Whoever worked on it is gone.
    Lost(Ticket),
    /// The watched folder isn't what it was.
    Changed(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    Go(PathBuf),
    Up,
    Back,
    Forward,
    /// These rows are selected now.
    Select(Vec<usize>),
    Open(usize),
    Name(String),
    /// A filter by its place, or all files.
    Filter(Option<usize>),
    Hidden(bool),
    /// By this, and whether the other way round.
    Sort(Sort, bool),
    Shape(Shape),
    Choice {
        id: String,
        value: String,
    },
    NewFolder,
    /// The name of the new folder.
    FolderName(String),
    Accept,
    Yes,
    No,
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Sort {
    AfterRestart,
    Repository,
    Size,
    Type,
    Changed,
    /// Also for a word from another version of Doma.
    #[default]
    #[serde(other)]
    Name,
}

/// How the files are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Shape {
    Details,
    /// Small icons with names, in columns. Also for a word from another version of Doma.
    #[default]
    #[serde(other)]
    List,
}

/// One file or folder as it is shown, in the same words as in Explorer.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    /// The name of its icon.
    pub icon: &'static str,
    pub folder: bool,
    pub link: bool,
    pub temporary: bool,
    /// `Kept`, `Erased`, or nothing if the profile has no say here.
    pub after_restart: &'static str,
    pub value: &'static str,
    pub repo: &'static str,
    pub size: String,
    pub type_: &'static str,
    pub changed: String,
    pub selected: bool,
}

/// Something that has to be answered first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Question {
    /// There is a file with this name.
    Replace(PathBuf),
    NewFolder {
        name: String,
        problem: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reading {
    Waiting,
    Ready,
    Failed,
}

/// More names than this aren't counted: nobody reads them, and it could take minutes on a slow drive.
const MOST_COUNTED: usize = 500;

#[derive(Debug, Clone)]
pub struct Chooser {
    title: String,
    accept: String,
    purpose: Purpose,
    gives_folder: bool,
    room: bool,
    pub asking: String,
    filters: Vec<Filter>,
    filter: Option<usize>,
    pub choices: Choices,
    home: Home,

    folder: PathBuf,
    /// Where to begin if the first one isn't there.
    begin_at: Vec<PathBuf>,
    back: Vec<PathBuf>,
    forward: Vec<PathBuf>,
    entries: Vec<Entry>,
    /// Places in `entries`, in the order they are shown.
    order: Vec<usize>,
    reading: Reading,
    rules: Option<Rules>,
    in_folder: InFolder,
    pub places: Vec<Place>,
    selected: BTreeSet<OsString>,
    select_next: Option<OsString>,
    /// What is in the field for the name.
    name: String,
    /// The owner has typed it. Otherwise it follows what is selected.
    typed: bool,
    hidden: bool,
    sort: Sort,
    backwards: bool,
    shape: Shape,
    question: Option<Question>,
    notice: Option<String>,

    last: u64,
    contents: Option<Ticket>,
    /// It changed while it was being read.
    again: bool,
    counts: Option<Ticket>,
    asked_rules: Option<Ticket>,
    asked_places: Option<Ticket>,
    making: Option<(Ticket, String)>,
    looking: Option<(Ticket, PathBuf)>,
    freeing: Option<Ticket>,
    closed: bool,
}

/// What a dialog remembers from the last time.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Before {
    /// Only in this computer's history. The other fields follow the profile.
    #[serde(skip)]
    pub folder: Option<PathBuf>,
    pub hidden: bool,
    pub sort: Sort,
    pub backwards: bool,
    pub shape: Shape,
}

/// Something like `~/.config/autostart`.
fn is_hidden(path: &Path) -> bool {
    let mut parts = path.components();
    parts.any(|part| part.as_os_str().as_encoded_bytes().starts_with(b"."))
}

impl Chooser {
    /// Opens at once. What is in the folder arrives later.
    pub fn start(mut request: FilesRequest, before: &Before, home: Home) -> (Chooser, Vec<Do>) {
        let gives_folder = request.room && request.purpose.is_about_folders();
        if gives_folder {
            // The app gets all that is in it. It must not call that by another name.
            (request.title, request.accept) = (String::new(), None);
        }
        let title = text::line(&request.title, 80);
        let saves = !matches!(request.purpose, Purpose::Open { .. });
        let (default_title, default_accept) = match &request.purpose {
            Purpose::Open { folders: true, .. } => ("Choose a folder", "Choose"),
            Purpose::Open { multiple: true, .. } => ("Open files", "Open"),
            Purpose::Open { .. } => ("Open a file", "Open"),
            Purpose::Save { .. } => ("Save", "Save"),
            Purpose::SaveAll { .. } => ("Save in a folder", "Save"),
        };
        let accept = request.accept.as_deref().filter(|_| !request.room);
        let accept = text::label(accept.unwrap_or_default(), 24);
        // No app in a room leads the owner to `~/.ssh`, or to a name such as `.bashrc`, where one click would let it out of there.
        let may_begin = |path: &&PathBuf| !request.room || !is_hidden(path);
        let mut begin_at = Vec::new();
        begin_at.extend(
            request
                .folder
                .iter()
                .filter(may_begin)
                .chain(&before.folder)
                .filter(|path| path.is_absolute())
                .cloned(),
        );
        if saves {
            begin_at.push(home.path().join("Documents"));
        }
        begin_at.push(home.path().into());
        begin_at.push("/".into());
        begin_at.dedup();
        let folder = begin_at.remove(0);
        let name = match &request.purpose {
            Purpose::Save { name } => suggested(name, request.room),
            _ => String::new(),
        };
        let mut filters = request.filters;
        filters.truncate(100);
        let mut chooser = Chooser {
            title: if title.is_empty() {
                default_title.into()
            } else {
                title
            },
            accept: if accept.is_empty() {
                default_accept.into()
            } else {
                accept
            },
            asking: request.asking.called(),
            filter: request
                .filter
                .filter(|at| *at < filters.len())
                .or((!filters.is_empty()).then_some(0)),
            purpose: request.purpose,
            gives_folder,
            room: request.room,
            filters,
            choices: Choices::new(request.choices),
            in_folder: InFolder::new(None, &home, &folder),
            folder: folder.clone(),
            begin_at,
            home,
            back: vec![],
            forward: vec![],
            entries: vec![],
            order: vec![],
            reading: Reading::Waiting,
            rules: None,
            places: vec![],
            selected: BTreeSet::new(),
            select_next: None,
            name,
            typed: false,
            hidden: before.hidden,
            sort: before.sort,
            backwards: before.backwards,
            shape: before.shape,
            question: None,
            notice: None,
            last: 0,
            contents: None,
            again: false,
            counts: None,
            asked_rules: None,
            asked_places: None,
            making: None,
            looking: None,
            freeing: None,
            closed: false,
        };
        let mut out = Vec::new();
        chooser.show(folder, &mut out);
        chooser.asked_places = Some(chooser.ask(
            &mut out,
            Ask::Places(visible(&doma_profile::default_folders())),
        ));
        chooser.asked_rules = Some(chooser.ask(&mut out, Ask::Rules));
        (chooser, out)
    }

    pub fn act(&mut self, act: Act) -> Vec<Do> {
        let mut out = Vec::new();
        if self.closed {
            return out;
        }
        match (&mut self.question, act) {
            (Some(_), Act::No | Act::Cancel) => self.question = None,
            (Some(Question::NewFolder { name, problem }), Act::FolderName(new)) => {
                *name = new;
                *problem = None;
            }
            (Some(_), Act::Yes | Act::Accept) => self.yes(&mut out),
            // Nothing behind an open question can be used.
            (Some(_), _) => {}
            (None, act) => self.act_on_list(act, &mut out),
        }
        out
    }

    fn act_on_list(&mut self, act: Act, out: &mut Vec<Do>) {
        match act {
            Act::Go(folder) => self.go(folder, out),
            Act::Up => {
                if let Some(up) = self.folder.parent().map(Path::to_path_buf) {
                    self.select_next = self.folder.file_name().map(OsStr::to_owned);
                    self.go(up, out);
                }
            }
            Act::Back => {
                if let Some(folder) = self.back.pop() {
                    self.forward.push(self.folder.clone());
                    self.select_next = came_from(&folder, &self.folder);
                    self.show(folder, out);
                }
            }
            Act::Forward => {
                if let Some(folder) = self.forward.pop() {
                    self.back.push(self.folder.clone());
                    self.show(folder, out);
                }
            }
            Act::Select(rows) => self.select(&rows),
            Act::Open(row) => {
                let Some(entry) = self.entry(row) else { return };
                if entry.folder {
                    let folder = self.folder.join(&entry.name);
                    self.go(folder, out);
                } else {
                    // Return opens everything that is selected, not only the row where the keyboard is.
                    if !self.selected_rows().contains(&row) {
                        self.select(&[row]);
                    }
                    self.accept(out);
                }
            }
            Act::Name(name) => {
                self.name = name;
                self.typed = true;
                if matches!(self.purpose, Purpose::Open { .. }) {
                    self.selected.clear();
                }
                self.notice = None;
                self.stop_looking(out);
            }
            Act::Filter(filter) if filter.is_none_or(|at| at < self.filters.len()) => {
                self.filter = filter;
                self.arrange();
            }
            Act::Hidden(hidden) => {
                self.hidden = hidden;
                self.arrange();
                self.count_inside(out);
            }
            Act::Sort(sort, backwards) => {
                (self.sort, self.backwards) = (sort, backwards);
                self.arrange();
            }
            Act::Shape(shape) => self.shape = shape,
            Act::Choice { id, value } => self.choices.set(&id, &value),
            Act::NewFolder if self.reading == Reading::Ready => {
                self.question = Some(Question::NewFolder {
                    name: "New folder".into(),
                    problem: None,
                });
            }
            Act::Accept => self.accept(out),
            Act::Cancel => self.finish(Answer::No, None, out),
            _ => {}
        }
    }

    pub fn hear(&mut self, news: News) -> Vec<Do> {
        let mut out = Vec::new();
        if self.closed {
            return out;
        }
        match news {
            News::Contents(ticket, contents) if self.contents == Some(ticket) => {
                self.contents = None;
                self.contents_arrived(contents, &mut out);
            }
            News::Counts(ticket, counts) if self.counts == Some(ticket) => {
                self.counts = None;
                for (name, count) in counts {
                    if let Some(entry) = self.entries.iter_mut().find(|entry| entry.name == name) {
                        entry.items = Some(count);
                    }
                }
                if self.sort == Sort::Size {
                    self.arrange();
                }
            }
            News::Rules(ticket, rules) if self.asked_rules == Some(ticket) => {
                self.asked_rules = None;
                // Without them there are no marks, and everything else works.
                if let Ok(rules) = rules {
                    self.asked_places =
                        Some(self.ask(&mut out, Ask::Places(visible(&rules.folders))));
                    self.rules = Some(rules);
                    self.arrange();
                }
            }
            News::Places(ticket, places) if self.asked_places == Some(ticket) => {
                self.asked_places = None;
                self.places = places;
                // Not all of them fit beside the list, so what people need most comes first.
                self.places.sort_by_key(|place| match place.icon {
                    "home" => 0,
                    "desktop" => 1,
                    "documents" => 2,
                    "downloads" => 3,
                    "usb" => 4,
                    "projects" => 5,
                    "pictures" => 6,
                    "storage" => 8,
                    _ => 7,
                });
            }
            News::FolderMade(ticket, made)
                if self
                    .making
                    .as_ref()
                    .is_some_and(|(mine, _)| *mine == ticket) =>
            {
                let Some((_, name)) = self.making.take() else {
                    return out;
                };
                match (made, &mut self.question) {
                    (Ok(()), question) => {
                        *question = None;
                        let folder = self.folder.join(name);
                        self.go(folder, &mut out);
                    }
                    (Err(why), Some(Question::NewFolder { problem, .. })) => {
                        *problem = Some(why.words().into());
                    }
                    (Err(why), _) => self.notice = Some(why.words().into()),
                }
            }
            News::Found(ticket, found)
                if self
                    .looking
                    .as_ref()
                    .is_some_and(|(mine, _)| *mine == ticket) =>
            {
                let Some((_, path)) = self.looking.take() else {
                    return out;
                };
                self.found(path, found, &mut out);
            }
            News::FreePaths(ticket, paths) if self.freeing == Some(ticket) => {
                self.freeing = None;
                match paths {
                    Ok(files) => self.files_chosen(files, &mut out),
                    Err(why) => {
                        self.notice = Some(format!("Nothing can be saved here: {}.", why.words()))
                    }
                }
            }
            News::Lost(ticket) => {
                let lost = || Why::Other("a part of Doma stopped without an answer".into());
                if self.contents == Some(ticket) {
                    self.contents = None;
                    self.contents_arrived(Err(lost()), &mut out);
                } else if self
                    .making
                    .as_ref()
                    .is_some_and(|(mine, _)| *mine == ticket)
                {
                    self.making = None;
                    self.question = None;
                    self.notice = Some("The folder couldn't be made.".into());
                } else if self
                    .looking
                    .as_ref()
                    .is_some_and(|(mine, _)| *mine == ticket)
                {
                    self.looking = None;
                    self.notice = Some("That didn't work. Try again.".into());
                } else if self.freeing == Some(ticket) {
                    self.freeing = None;
                    self.notice = Some("That didn't work. Try again.".into());
                }
            }
            News::Changed(folder) if folder == self.folder => {
                if self.contents.is_some() {
                    self.again = true;
                } else {
                    self.contents = Some(self.ask(&mut out, Ask::Read(folder)));
                }
            }
            _ => {}
        }
        out
    }

    fn contents_arrived(&mut self, contents: Result<Vec<Entry>, Why>, out: &mut Vec<Do>) {
        match contents {
            Ok(entries) => {
                self.begin_at.clear();
                // What was counted before stays until it is counted again.
                let counted: Vec<(OsString, u64)> = self
                    .entries
                    .iter()
                    .filter_map(|e| Some((e.name.clone(), e.items?)))
                    .collect();
                self.entries = entries;
                for (name, items) in counted {
                    if let Some(entry) = self.entries.iter_mut().find(|entry| entry.name == name) {
                        entry.items = Some(items);
                    }
                }
                self.reading = Reading::Ready;
                if let Some(name) = self.select_next.take() {
                    self.selected = BTreeSet::from([name]);
                }
                self.arrange();
                self.count_inside(out);
                if std::mem::take(&mut self.again) {
                    let folder = self.folder.clone();
                    self.contents = Some(self.ask(out, Ask::Read(folder)));
                }
            }
            Err(why) => {
                // The place to begin was only a suggestion.
                if !self.begin_at.is_empty() {
                    let next = self.begin_at.remove(0);
                    self.show(next, out);
                    return;
                }
                let name = self.home.title(&self.folder);
                if why == Why::Gone
                    && let Some(up) = self.folder.parent().map(Path::to_path_buf)
                {
                    self.show(up, out);
                    self.notice = Some(format!("{name} isn't there any more."));
                    return;
                }
                self.entries.clear();
                self.order.clear();
                self.selected.clear();
                self.reading = Reading::Failed;
                self.notice = Some(format!("{name} can't be opened: {}.", why.words()));
            }
        }
    }

    fn go(&mut self, folder: PathBuf, out: &mut Vec<Do>) {
        if folder == self.folder && self.reading == Reading::Ready {
            return;
        }
        self.back.push(std::mem::take(&mut self.folder));
        self.forward.clear();
        self.show(folder, out);
    }

    fn show(&mut self, folder: PathBuf, out: &mut Vec<Do>) {
        for ticket in [
            self.contents.take(),
            self.counts.take(),
            self.freeing.take(),
        ]
        .into_iter()
        .flatten()
        {
            out.push(Do::Stop(ticket));
        }
        self.stop_looking(out);
        self.folder = folder.clone();
        self.entries.clear();
        self.selected.clear();
        self.order.clear();
        self.again = false;
        self.follow_selection();
        self.notice = None;
        self.reading = Reading::Waiting;
        self.in_folder = InFolder::new(self.rules.as_ref(), &self.home, &self.folder);
        out.push(Do::Watch(folder.clone()));
        self.contents = Some(self.ask(out, Ask::Read(folder)));
    }

    fn stop_looking(&mut self, out: &mut Vec<Do>) {
        if let Some((ticket, _)) = self.looking.take() {
            out.push(Do::Stop(ticket));
        }
    }

    fn ask(&mut self, out: &mut Vec<Do>, ask: Ask) -> Ticket {
        self.last += 1;
        let ticket = Ticket(self.last);
        out.push(Do::Ask(ticket, ask));
        ticket
    }

    fn count_inside(&mut self, out: &mut Vec<Do>) {
        if let Some(ticket) = self.counts.take() {
            out.push(Do::Stop(ticket));
        }
        let names: Vec<OsString> = self
            .shown()
            .filter(|entry| entry.folder)
            .take(MOST_COUNTED)
            .map(|entry| entry.name.clone())
            .collect();
        if !names.is_empty() {
            let ask = Ask::Count {
                folder: self.folder.clone(),
                names,
                hidden: self.hidden,
            };
            self.counts = Some(self.ask(out, ask));
        }
    }

    fn shows(&self, entry: &Entry) -> bool {
        let folders_only = matches!(
            self.purpose,
            Purpose::Open { folders: true, .. } | Purpose::SaveAll { .. }
        );
        (self.hidden || !entry.is_hidden())
            && (entry.folder
                || (!folders_only
                    && self
                        .filter
                        .is_none_or(|at| self.filters[at].fits(&entry.name.to_string_lossy()))))
    }

    /// Orders what is shown as Explorer does: folders first, and what is temporary among the others.
    fn arrange(&mut self) {
        self.in_folder = InFolder::new(self.rules.as_ref(), &self.home, &self.folder);
        let states: Vec<(Lasting, Repo)> = self
            .entries
            .iter()
            .map(|entry| self.in_folder.of(entry.name.to_str()))
            .collect();
        let mut order: Vec<usize> = (0..self.entries.len())
            .filter(|at| self.shows(&self.entries[*at]))
            .collect();
        order.sort_by(|a, b| {
            let (x, y) = (&self.entries[*a], &self.entries[*b]);
            let by = match self.sort {
                Sort::Name => Ordering::Equal,
                Sort::AfterRestart => {
                    let goes = |at: &usize| states[*at].0.is_temporary();
                    goes(a).cmp(&goes(b))
                }
                Sort::Repository => states[*b].1.words().cmp(states[*a].1.words()),
                Sort::Size if x.folder && y.folder => x.items.cmp(&y.items),
                Sort::Size => x.size.cmp(&y.size),
                Sort::Type => x.kind.words().cmp(y.kind.words()),
                Sort::Changed => x.changed.cmp(&y.changed),
            };
            let by = by.then_with(|| natural(&x.name.to_string_lossy(), &y.name.to_string_lossy()));
            y.folder
                .cmp(&x.folder)
                .then(if self.backwards { by.reverse() } else { by })
        });
        self.order = order;
        let shown: BTreeSet<OsString> = self.shown().map(|entry| entry.name.clone()).collect();
        self.selected.retain(|name| shown.contains(name));
        if !self.typed {
            self.follow_selection();
        }
    }

    /// Where files are opened, the field for the name says what is selected.
    fn follow_selection(&mut self) {
        let Purpose::Open { folders, .. } = self.purpose else {
            return;
        };
        let chosen = self.chosen().into_iter().filter(|e| e.folder == folders);
        let names: Vec<String> = chosen.map(|entry| shown(&entry.name)).collect();
        self.typed = false;
        self.name = match names.as_slice() {
            [one] => one.clone(),
            several => {
                let several: Vec<String> = several.iter().map(|n| format!("“{n}”")).collect();
                several.join(" ")
            }
        };
    }

    fn shown(&self) -> impl Iterator<Item = &Entry> {
        self.order.iter().filter_map(|at| self.entries.get(*at))
    }

    fn entry(&self, row: usize) -> Option<&Entry> {
        self.entries.get(*self.order.get(row)?)
    }

    fn select(&mut self, rows: &[usize]) {
        let several = matches!(self.purpose, Purpose::Open { multiple: true, .. });
        let mut names = rows
            .iter()
            .filter_map(|row| Some(self.entry(*row)?.name.clone()));
        self.selected = if several {
            names.collect()
        } else {
            names.next_back().into_iter().collect()
        };
        self.notice = None;
        self.follow_selection();
        // In a Save dialog, a click on a file means its name.
        if let Purpose::Save { .. } = self.purpose
            && let [row] = rows
            && let Some(entry) = self.entry(*row).filter(|entry| !entry.folder)
        {
            self.name = shown(&entry.name);
        }
    }

    fn chosen(&self) -> Vec<&Entry> {
        self.shown()
            .filter(|entry| self.selected.contains(&entry.name))
            .collect()
    }

    /// Whether the button that ends the dialog does anything now.
    pub fn can_accept(&self) -> bool {
        if self.looking.is_some() || self.freeing.is_some() {
            return false;
        }
        match self.purpose {
            Purpose::Open { .. } if self.typed && !self.name.trim().is_empty() => {
                self.target().is_ok()
            }
            Purpose::Open { folders: false, .. } => !self.selected.is_empty(),
            Purpose::Open { folders: true, .. } | Purpose::SaveAll { .. } => {
                self.reading == Reading::Ready
            }
            Purpose::Save { .. } => self.target().is_ok(),
        }
    }

    fn accept(&mut self, out: &mut Vec<Do>) {
        if !self.can_accept() {
            return;
        }
        let chosen = self.chosen();
        let paths = |folders: bool| -> Vec<PathBuf> {
            chosen
                .iter()
                .filter(|e| e.folder == folders)
                .map(|e| self.folder.join(&e.name))
                .collect()
        };
        match &self.purpose {
            Purpose::Open { .. } if self.typed && !self.name.trim().is_empty() => {
                self.look_at_target(out);
            }
            Purpose::Open { folders: false, .. } => match (paths(false), paths(true).as_slice()) {
                (files, []) => self.files_chosen(files, out),
                // A folder is something to look into.
                (files, [folder]) if files.is_empty() => {
                    let folder = folder.clone();
                    self.go(folder, out);
                }
                (files, _) if files.is_empty() => {}
                (files, _) => self.files_chosen(files, out),
            },
            Purpose::Open { folders: true, .. } => {
                let folders = paths(true);
                let folders = if folders.is_empty() {
                    vec![self.folder.clone()]
                } else {
                    folders
                };
                self.files_chosen(folders, out);
            }
            Purpose::Save { .. } => self.look_at_target(out),
            Purpose::SaveAll { names } => {
                let folder = chosen
                    .first()
                    .map_or(self.folder.clone(), |entry| self.folder.join(&entry.name));
                let names = names.iter().filter_map(|name| {
                    let name = uri::plain_name(name)?;
                    // Nobody sees these names before they are there.
                    let Some(text) = name.to_str().filter(|_| self.gives_folder) else {
                        return Some(name);
                    };
                    let text = suggested(text, true);
                    (!text.is_empty()).then(|| text.into())
                });
                let names = names.collect();
                self.freeing = Some(self.ask(out, Ask::FreePaths { folder, names }));
            }
        }
    }

    /// What is there by the name that was typed?
    fn look_at_target(&mut self, out: &mut Vec<Do>) {
        if let Ok(target) = self.target() {
            let ticket = self.ask(out, Ask::LookAt(target.clone()));
            self.looking = Some((ticket, target));
        }
    }

    fn found(&mut self, path: PathBuf, found: Result<Found, Why>, out: &mut Vec<Do>) {
        let folder = path
            .parent()
            .map(|folder| self.home.title(folder))
            .unwrap_or_default();
        let name = doma_explorer::home::name_of(&path);
        let opens = match self.purpose {
            Purpose::Open { folders, .. } => Some(folders),
            _ => None,
        };
        match found {
            Ok(Found::File) if opens == Some(false) => self.files_chosen(vec![path], out),
            Ok(Found::Folder) if opens == Some(true) => self.files_chosen(vec![path], out),
            Ok(Found::File) if opens == Some(true) => {
                self.notice = Some(format!("{name} is no folder."));
            }
            Ok(Found::Nothing) if opens.is_some() => {
                self.notice = Some(format!("There is no {name} in {folder}."));
            }
            Ok(Found::Nothing) => self.files_chosen(vec![path], out),
            Ok(Found::File) => self.question = Some(Question::Replace(path)),
            Ok(Found::Folder) => {
                // The owner typed the way to a folder. The suggested name still counts there.
                if let Purpose::Save { name } = &self.purpose {
                    self.name = suggested(name, self.room);
                }
                self.go(path, out);
            }
            Ok(Found::NoFolder) => self.notice = Some(format!("There is no folder {folder}.")),
            Ok(Found::Closed) => {
                self.notice = Some(format!("You can't save anything in {folder}."))
            }
            Err(why) => self.notice = Some(format!("That doesn't work: {}.", why.words())),
        }
    }

    fn yes(&mut self, out: &mut Vec<Do>) {
        match &mut self.question {
            Some(Question::Replace(path)) => {
                let path = path.clone();
                self.files_chosen(vec![path], out);
            }
            Some(Question::NewFolder { name, problem }) if self.making.is_none() => {
                let name = name.trim().to_string();
                *problem = name_problem(&name);
                if problem.is_none() && !name.is_empty() {
                    let ask = Ask::MakeFolder {
                        folder: self.folder.clone(),
                        name: name.clone(),
                    };
                    let ticket = self.ask(out, ask);
                    self.making = Some((ticket, name));
                }
            }
            _ => {}
        }
    }

    fn files_chosen(&mut self, files: Vec<PathBuf>, out: &mut Vec<Do>) {
        let folder = match &self.purpose {
            Purpose::Save { .. } | Purpose::SaveAll { .. } => files
                .first()
                .and_then(|file| file.parent())
                .map(Path::to_path_buf),
            Purpose::Open { .. } => Some(self.folder.clone()),
        };
        let choices = self.choices.answers();
        self.finish(
            Answer::Files {
                files,
                filter: self.filter,
                choices,
            },
            folder,
            out,
        );
    }

    fn finish(&mut self, answer: Answer, folder: Option<PathBuf>, out: &mut Vec<Do>) {
        let waiting = [
            self.contents.take(),
            self.counts.take(),
            self.asked_rules.take(),
            self.asked_places.take(),
            self.making.take().map(|(ticket, _)| ticket),
            self.looking.take().map(|(ticket, _)| ticket),
            self.freeing.take(),
        ];
        out.extend(waiting.into_iter().flatten().map(Do::Stop));
        self.closed = true;
        self.question = None;
        out.push(Do::Answer(answer, folder));
    }

    /// Where the typed name leads. The error is a sentence, or empty while nothing is typed.
    fn target(&self) -> Result<PathBuf, String> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err(String::new());
        }
        let path = if name == "~" || name.starts_with("~/") || name.starts_with('/') {
            self.home.long(name)
        } else {
            let climbs = Path::new(name)
                .components()
                .any(|part| part == Component::ParentDir);
            (!climbs).then(|| self.folder.join(name))
        };
        let Some(path) = path else {
            return Err("Write the way to the folder without “..”.".into());
        };
        let last = path.file_name().unwrap_or_default().to_string_lossy();
        name_problem(last.trim_end_matches('/')).map_or(Ok(path), Err)
    }

    /// What is wrong with the typed name.
    pub fn problem(&self) -> Option<String> {
        if !self.typed && matches!(self.purpose, Purpose::Open { .. }) {
            return None;
        }
        self.target().err().filter(|problem| !problem.is_empty())
    }

    pub fn title(&self) -> &str {
        &self.title
    }
    pub fn accept_label(&self) -> &str {
        &self.accept
    }
    /// Whether the owner gives a whole folder away with this. Then `Return` isn't enough.
    pub fn gives_folder(&self) -> bool {
        self.gives_folder
    }
    pub fn purpose(&self) -> &Purpose {
        &self.purpose
    }
    pub fn folder(&self) -> &Path {
        &self.folder
    }
    pub fn reading(&self) -> Reading {
        self.reading
    }
    pub fn question(&self) -> Option<&Question> {
        self.question.as_ref()
    }
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    /// The part of the name to select at first, in bytes: all but the ending.
    pub fn name_stem(&self) -> usize {
        stem(&self.name).0.len()
    }
    pub fn can_go_back(&self) -> bool {
        !self.back.is_empty()
    }
    pub fn can_go_forward(&self) -> bool {
        !self.forward.is_empty()
    }
    pub fn hidden(&self) -> bool {
        self.hidden
    }
    pub fn sort(&self) -> (Sort, bool) {
        (self.sort, self.backwards)
    }
    /// The titles for the menu, and which one is on.
    pub fn filters(&self) -> (Vec<String>, Option<usize>) {
        (
            self.filters.iter().map(Filter::title).collect(),
            self.filter,
        )
    }
    /// The folder that is open and the ones above it, from the inside out.
    pub fn way_up(&self) -> Vec<(String, PathBuf)> {
        self.folder
            .ancestors()
            .map(|path| (self.home.title(path), path.to_path_buf()))
            .collect()
    }
    /// What **Look in** offers, from the outside in: the way to the folder that is open, then the other places. With it
    /// goes which one is open.
    pub fn look_in(&self) -> (Vec<Place>, usize) {
        // The folder that holds the home folders says nothing to anybody.
        let homes = self.home.path().parent();
        let own = self.home.has(&self.folder);
        let mut all: Vec<Place> = self
            .way_up()
            .into_iter()
            .filter(|(_, path)| !own || path.parent().is_none() || Some(&**path) != homes)
            .map(|(title, path)| Place {
                title,
                icon: self.home.icon(&path),
                path,
            })
            .collect();
        all.reverse();
        let open = all.len() - 1;
        for place in &self.places {
            if all.iter().all(|known| known.path != place.path) {
                all.push(place.clone());
            }
        }
        (all, open)
    }
    /// Which of the places is open.
    pub fn place(&self) -> Option<usize> {
        self.places
            .iter()
            .position(|place| place.path == self.folder)
    }
    /// How many files are shown.
    pub fn count(&self) -> usize {
        self.order.len()
    }
    pub fn shape(&self) -> Shape {
        self.shape
    }
    pub fn selected_rows(&self) -> Vec<usize> {
        let shown = self.shown().enumerate();
        shown
            .filter(|(_, entry)| self.selected.contains(&entry.name))
            .map(|(at, _)| at)
            .collect()
    }
    /// The row of a file, for tests that look for it by name.
    pub fn row_of(&self, name: &str) -> Option<usize> {
        self.shown().position(|entry| shown(&entry.name) == name)
    }

    pub fn row(&self, row: usize, now: &Now) -> Option<Row> {
        let entry = self.entry(row)?;
        let (lasting, repo) = self.in_folder.of(entry.name.to_str());
        let name = shown(&entry.name);
        let kind = match entry.kind {
            Kind::Text if repo == Repo::Encrypted => Kind::Key,
            kind => kind,
        };
        Some(Row {
            id: super::ids::chooser::item(&name),
            icon: match kind {
                Kind::Folder => self.home.icon(&self.folder.join(&entry.name)),
                kind => kind.icon(),
            },
            type_: entry.kind.words(),
            kind,
            folder: entry.folder,
            link: entry.link.is_some(),
            temporary: lasting.is_temporary(),
            after_restart: match lasting {
                Lasting::Unknown | Lasting::Elsewhere => "",
                Lasting::Temporary => "Erased",
                _ => "Kept",
            },
            value: lasting.value(),
            repo: match repo {
                Repo::Included => "Included",
                Repo::Encrypted => "Encrypted",
                Repo::No | Repo::LeftOut => "",
            },
            size: match entry.items {
                _ if entry.broken => String::new(),
                Some(items) if entry.folder => words::items(items),
                None if entry.folder => String::new(),
                _ => words::size(entry.size),
            },
            changed: now.moment(entry.changed),
            selected: self.selected.contains(&entry.name),
            name,
        })
    }

    /// Whether what is chosen survives a restart, or what is about to be saved. The value is that of `explorer.persistence`.
    pub fn persistence(&self) -> (String, &'static str) {
        let about = |name: String, lasting: &Lasting| match lasting {
            Lasting::Unknown | Lasting::Elsewhere => (String::new(), ""),
            Lasting::Temporary => (
                format!("{name} is temporary. It will be erased at the next restart."),
                lasting.value(),
            ),
            lasting => (format!("{name}: {}", lasting.words()), lasting.value()),
        };
        let state = |path: &Path| match (&self.rules, self.home.short(path)) {
            (_, None) => Lasting::Elsewhere,
            (None, _) => Lasting::Unknown,
            (Some(rules), Some(short)) => rules.lasting(&short),
        };
        match (&self.purpose, self.chosen().as_slice()) {
            (Purpose::Save { .. }, _) => match self.target() {
                Ok(path) => about(doma_explorer::home::name_of(&path), &state(&path)),
                Err(_) => (String::new(), ""),
            },
            (Purpose::SaveAll { names }, chosen) => {
                let folder = chosen
                    .first()
                    .map_or(self.folder.clone(), |one| self.folder.join(&one.name));
                let files = words::counted(names.len() as u64, "file", "files");
                about(files, &state(&folder.join("file")))
            }
            (_, [one]) => about(shown(&one.name), &self.in_folder.of(one.name.to_str()).0),
            (_, []) if self.home.is_home(&self.folder) => (String::new(), ""),
            (_, []) => about(self.home.title(&self.folder), &state(&self.folder)),
            (_, several) => (
                format!("{} selected", words::items(several.len() as u64)),
                "",
            ),
        }
    }

    /// Apply another profile even behind a question, keeping the active folder and edits.
    pub fn set_look(&mut self, look: &Before) -> Vec<Do> {
        let mut work = Vec::new();
        let hidden = self.hidden != look.hidden;
        self.hidden = look.hidden;
        self.sort = look.sort;
        self.backwards = look.backwards;
        self.shape = look.shape;
        self.arrange();
        if hidden {
            self.count_inside(&mut work);
        }
        work
    }

    /// For the next time.
    pub fn look(&self) -> Before {
        Before {
            folder: None,
            hidden: self.hidden,
            sort: self.sort,
            backwards: self.backwards,
            shape: self.shape,
        }
    }
}

/// Folders of the profile that a person looks for in the list at the left. App data isn't among them.
fn visible(folders: &[String]) -> Vec<String> {
    let mut folders: Vec<String> = folders
        .iter()
        .filter(|short| {
            let rest = short.trim_start_matches("~/");
            !rest.is_empty() && !rest.starts_with('.') && !rest.contains("/.")
        })
        .cloned()
        .collect();
    folders.sort_by(|a, b| natural(a, b));
    folders
}

/// Going back up selects the folder one was in.
fn came_from(parent: &Path, child: &Path) -> Option<OsString> {
    child
        .strip_prefix(parent)
        .ok()?
        .components()
        .next()
        .map(|part| part.as_os_str().to_owned())
}

/// The order of Explorer: `walk-2` before `walk-10`, and `a` beside `A`.
fn natural(a: &str, b: &str) -> Ordering {
    fn number(chars: &mut std::iter::Peekable<std::str::Chars>) -> String {
        let mut digits = String::new();
        while let Some(digit) = chars.next_if(char::is_ascii_digit) {
            if digit != '0' || !digits.is_empty() {
                digits.push(digit);
            }
        }
        digits
    }
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        let by = match (x.peek(), y.peek()) {
            // Only capitals or leading zeros differ.
            (None, None) => return a.cmp(b),
            (Some(p), Some(q)) if p.is_ascii_digit() && q.is_ascii_digit() => {
                let (m, n) = (number(&mut x), number(&mut y));
                m.len().cmp(&n.len()).then_with(|| m.cmp(&n))
            }
            (Some(_), Some(_)) => {
                let lower = |c: Option<char>| c.into_iter().flat_map(char::to_lowercase);
                lower(x.next()).cmp(lower(y.next()))
            }
            (p, q) => p.is_some().cmp(&q.is_some()),
        };
        if by != Ordering::Equal {
            return by;
        }
    }
}

/// The name that an app suggests, without what the owner wouldn't see: `sea.png        .desktop`. In a room, it also suggests nothing hidden
/// such as `.bashrc`.
fn suggested(name: &str, room: bool) -> String {
    let Some(name) = uri::plain_name(OsStr::new(name)) else {
        return String::new();
    };
    let name = shown(&name).replace(text::is_hidden, "");
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    match room {
        true => name.trim_start_matches(['.', ' ']).to_owned(),
        false => name,
    }
}

fn name_problem(name: &str) -> Option<String> {
    if name == "." || name == ".." || name.contains('/') {
        Some("A name can't contain “/”.".into())
    } else if name.chars().any(char::is_control) {
        Some("A name can't contain line breaks or invisible letters.".into())
    } else if OsStr::new(name).as_bytes().len() > 255 {
        Some("This name is too long.".into())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_in_names_count() {
        let mut names = [
            "walk-10",
            "walk-2",
            "Walk-1",
            "apple",
            "walk-02",
            "Zebra",
            "walk",
            "99999999999999999999999",
        ];
        names.sort_by(|a, b| natural(a, b));
        let sorted = [
            "99999999999999999999999",
            "apple",
            "walk",
            "Walk-1",
            "walk-02",
            "walk-2",
            "walk-10",
            "Zebra",
        ];
        assert_eq!(names, sorted);
    }
}
