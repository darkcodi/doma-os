//! **Put everything back…**: writes SSH keys, tokens and `.env` values into the files that they came from, and takes out what a move has
//! changed there.
//!
//! The owner does that before they turn Doma Keys off, or go to a version without it. **It never writes over a file,** and it takes nothing
//! out of Doma Keys. So it can be done twice, and in the middle nothing is lost.

use crate::part::{self, Msg, Part as Window, Stays};
use doma_guard::clean;
use doma_key_programs::keys::public_of;
use doma_key_programs::moving::{self, Places};
use doma_keys::{
    Client, Details, Event as Happened, Id, Kind, Reason, Refusal, Reply, Request, Row, Secret,
    State, field, github, old,
};
use doma_toolkit::*;
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const KEY: &str = "back";
const LIST: &str = "back.list";

const FOUND: u32 = 1;
const ONE: u32 = 2;
const ENDS: u32 = 3;

/// The service gives values of so many entries in a minute, and then it says no.
const A_MINUTE: Duration = Duration::from_secs(61);

/// How something gets back.
#[derive(Debug, Clone, PartialEq, Eq)]
enum How {
    /// This field becomes a file. The public half of an SSH key goes beside it.
    File {
        path: PathBuf,
        field: &'static str,
        public: String,
    },
    /// `gh`, Cargo, or the values of a project: more than one file changes.
    Program,
    /// The files of oo7, for an older Doma.
    Apps,
}

#[derive(Debug, Clone)]
struct Item {
    /// `None` for the passwords of apps.
    id: Option<Id>,
    title: String,
    /// `~/.ssh/id_ed25519`
    place: String,
    /// The computer on which it was there.
    on_computer: String,
    icon: &'static str,
    how: How,
    on: bool,
    came: Came,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Came {
    NotYet,
    /// A word for the list, such as *Back* or *Was there*.
    Well(String),
    /// A sentence.
    Badly(String),
}

/// Where the files of the owner are.
#[derive(Clone)]
struct Home {
    places: Places,
    /// What oo7 had.
    keyrings: PathBuf,
}

thread_local! {
    static OTHER: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

/// From now on, this thread has another home folder. For tests.
pub fn at_home(home: &Path) {
    OTHER.set(Some(home.into()));
}

impl Home {
    fn here() -> Option<Home> {
        let other = OTHER.with_borrow(Clone::clone);
        Some(match other {
            Some(home) => Home {
                keyrings: home.join(".local/share/keyrings/v1"),
                places: Places::below(&home),
            },
            None => Home {
                places: Places::of_the_owner()?,
                keyrings: old::folder()?,
            },
        })
    }
}

enum Step {
    Looks,
    List,
    Works,
    Done,
}

pub struct Back {
    home: Option<Home>,
    step: Step,
    items: Vec<Item>,
    /// So many SSH keys were never in a file.
    without: usize,
    chosen: Selection,
    trouble: String,
    notes: Vec<String>,
    stops: Arc<AtomicBool>,
}

pub fn open() -> Option<Box<dyn Window>> {
    Some(Box::new(Back {
        home: Home::here(),
        step: Step::Looks,
        items: Vec::new(),
        without: 0,
        chosen: Selection::none(),
        trouble: String::new(),
        notes: Vec::new(),
        stops: Arc::default(),
    }))
}

struct Found(Result<(Vec<Item>, usize), String>);
struct One {
    at: usize,
    came: Came,
    notes: Vec<String>,
}

/// Where an entry was, if there is a way back for it.
fn item_of(places: &Places, details: &Details) -> Option<Item> {
    let row = &details.row;
    let mut fields = details.fields.iter();
    let was_in = fields.find(|field| field.name == field::WAS_IN);
    let on_computer = was_in.map(|field| field.on.clone()).unwrap_or_default();
    let was_in = was_in.and_then(|field| field.value.clone());
    let whole = |short: &str| match short.strip_prefix("~/") {
        Some(rest) => places.home.join(rest),
        None => PathBuf::from(short),
    };
    let has = |name: &str| {
        let mut fields = details.fields.iter();
        fields.any(|field| field.name == name && !field.is_gone)
    };
    let (icon, how, place) = match (&row.kind, was_in) {
        (Kind::SshKey, Some(place)) => {
            let how = How::File {
                path: whole(&place),
                field: field::PRIVATE_KEY,
                public: row.public_key.clone(),
            };
            ("key-file", how, place)
        }
        (_, was_in) if row.from == github::TOKEN => {
            let place = places.short(&places.gh.join("hosts.yml"));
            ("key", How::Program, was_in.unwrap_or(place))
        }
        (_, was_in) if row.from.starts_with("cargo:") => {
            let place = places.short(&places.cargo.join("credentials.toml"));
            ("key", How::Program, was_in.unwrap_or(place))
        }
        (Kind::Project, was_in) => {
            let place = places.short(&Path::new(&row.folder).join(".env"));
            ("folder", How::Program, was_in.unwrap_or(place))
        }
        (_, Some(place)) if has(field::FILE) => {
            let how = How::File {
                path: whole(&place),
                field: field::FILE,
                public: String::new(),
            };
            ("key-file", how, place)
        }
        _ => return None,
    };
    // A path comes from a file of the owner, and could lead anywhere if somebody has changed the entry.
    if let How::File { path, .. } = &how
        && (!path.is_absolute()
            || path
                .components()
                .any(|part| part == std::path::Component::ParentDir))
    {
        return None;
    }
    Some(Item {
        id: Some(row.id.clone()),
        title: clean(&row.title, 80),
        place: clean(&place, 120),
        on_computer,
        icon,
        how,
        on: true,
        came: Came::NotYet,
    })
}

/// Gives each SSH key the place that it had on **this** computer. An entry only knows where it was on the one where it moved in first, and nearly
/// every computer has a key named `id_ed25519`. The public halves have stayed, and they say it.
fn on_this_computer(places: &Places, items: &mut [Item], computer: &str) {
    let files = std::fs::read_dir(places.home.join(".ssh"));
    let files = files
        .into_iter()
        .flatten()
        .flatten()
        .map(|file| file.path());
    let halves = files.filter(|path| path.extension().is_some_and(|kind| kind == "pub"));
    let mut halves: Vec<(PathBuf, Vec<u8>)> = halves
        .filter_map(|path| {
            let half = public_of(&std::fs::read_to_string(&path).ok()?)?;
            Some((path.with_extension(""), half))
        })
        .collect();
    halves.sort();
    let mut taken: BTreeSet<PathBuf> = halves.iter().map(|(path, _)| path.clone()).collect();
    let mut others = Vec::new();
    for (at, item) in items.iter_mut().enumerate() {
        let How::File { path, public, .. } = &mut item.how else {
            continue;
        };
        let half = public_of(public);
        let own = halves
            .iter()
            .filter(|(_, other)| Some(other) == half.as_ref());
        let own: Vec<&PathBuf> = own.map(|(path, _)| path).collect();
        match own.first() {
            Some(_) if own.contains(&&*path) => {}
            Some(first) => {
                path.clone_from(first);
                item.place = clean(&places.short(path), 120);
            }
            None => others.push(at),
        }
    }
    others.sort_by_key(|at| items[*at].on_computer != computer);
    for at in others {
        let item = &mut items[at];
        let How::File { path, .. } = &mut item.how else {
            continue;
        };
        if taken.insert(path.clone()) {
            continue;
        }
        // It belongs to another key here, so this one goes beside it.
        let letters = item.title.to_lowercase();
        let words = letters.split(|letter: char| !letter.is_ascii_alphanumeric());
        let words: Vec<&str> = words.filter(|word| !word.is_empty()).collect();
        let mut beside = path.as_os_str().to_owned();
        beside.push(format!("-{}", words.join("-")));
        *path = beside.into();
        item.place = clean(&places.short(path), 120);
    }
}

/// What can go back, and how many SSH keys were never in a file.
fn look(keys: &mut Client, places: &Places) -> Result<(Vec<Item>, usize), Refusal> {
    let is_wanted = |row: &Row| row.deleted.is_none() && !matches!(row.kind, Kind::Login);
    let (mut items, mut without) = (Vec::new(), 0);
    for row in keys.rows()?.into_iter().filter(is_wanted) {
        // Another window can have deleted it meanwhile.
        if let Ok(details) = keys.details(&row.id) {
            let item = item_of(places, &details);
            without += usize::from(item.is_none() && row.kind == Kind::SshKey);
            items.extend(item);
        }
    }
    let computer = keys.status()?.computer;
    on_this_computer(places, &mut items, &computer);
    items.sort_by_key(|item| (item.icon, item.title.to_lowercase()));
    let files = match keys.ask(&Request::OldFiles) {
        Ok(Reply::Files(files)) => files.0.len(),
        _ => 0,
    };
    if files > 0 {
        items.push(Item {
            id: None,
            title: "Passwords of apps from before Doma Keys".into(),
            place: "~/.local/share/keyrings".into(),
            on_computer: String::new(),
            icon: "key",
            how: How::Apps,
            on: true,
            came: Came::NotYet,
        });
    }
    Ok((items, without))
}

/// A new file for the owner alone, on the disk before anybody hears of it. `false`: there is one with this name.
fn write_new(path: &Path, content: &[u8], mode: u32) -> std::io::Result<bool> {
    let folder = path.parent().unwrap_or(Path::new("/"));
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)?;
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path);
    let mut file = match file {
        Err(error) if error.kind() == ErrorKind::AlreadyExists => return Ok(false),
        file => file?,
    };
    let written = file.write_all(content).and_then(|()| file.sync_all());
    if written.is_err() {
        // Half a key is worse than none.
        let _ = std::fs::remove_file(path);
    }
    written?;
    File::open(folder)?.sync_all()?;
    Ok(true)
}

fn to_a_file(path: &Path, value: &Secret, public: &str) -> Came {
    let failed = |error: std::io::Error| Came::Badly(format!("It can’t be written: {error}."));
    let came = match write_new(path, value.reveal().as_bytes(), 0o600) {
        Ok(true) => Came::Well("Is back".into()),
        Ok(false) => match std::fs::read(path) {
            Ok(there) if there == value.reveal().as_bytes() => Came::Well("Already there".into()),
            _ => {
                return Came::Badly(
                    "Another file has this name now, so Doma leaves it alone.".into(),
                );
            }
        },
        Err(error) => return failed(error),
    };
    if !public.is_empty() {
        let mut beside = path.as_os_str().to_owned();
        beside.push(".pub");
        if let Err(error) = write_new(Path::new(&beside), format!("{public}\n").as_bytes(), 0o644) {
            return failed(error);
        }
    }
    came
}

/// Fetches a value. After many of them the service wants a pause, and this waits for that.
fn fetch(
    keys: &mut Client,
    id: &Id,
    name: &str,
    stops: &AtomicBool,
    a_minute: Duration,
) -> Result<Secret, Refusal> {
    loop {
        match keys.show(id, name, Reason::File) {
            Err(Refusal::TooOften) if !stops.load(Ordering::Relaxed) => {
                let begun = std::time::Instant::now();
                while begun.elapsed() < a_minute && !stops.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(200).min(a_minute));
                }
            }
            answer => return answer,
        }
    }
}

fn put(keys: &mut Client, home: &Home, item: &Item, stops: &AtomicBool) -> (Came, Vec<String>) {
    let failed = |why: String| (Came::Badly(why), Vec::new());
    let Some(id) = &item.id else {
        let files = match keys.ask(&Request::OldFiles) {
            Ok(Reply::Files(files)) => files,
            Ok(_) => return failed("Doma Keys gave an odd answer.".into()),
            Err(why) => return failed(why.to_string()),
        };
        return match old::put_back(&home.keyrings, &files) {
            Ok(_) => (Came::Well("Is back".into()), Vec::new()),
            Err(error) => failed(format!("It can’t be written: {error}.")),
        };
    };
    let mut fetch = |name: &str| fetch(keys, id, name, stops, A_MINUTE);
    match &item.how {
        How::File {
            path,
            field,
            public,
        } => match fetch(field) {
            Ok(value) => (to_a_file(path, &value, public), Vec::new()),
            Err(why) => failed(why.to_string()),
        },
        How::Program | How::Apps => {
            let details = match keys.details(id) {
                Ok(details) => details,
                Err(why) => return failed(why.to_string()),
            };
            let value = |name: &str| self::fetch(keys, id, name, stops, A_MINUTE);
            let plan = match moving::back(&home.places, &details, value) {
                Ok(Some(plan)) => plan,
                Ok(None) => return failed("Doma knows no way back for this one.".into()),
                Err(why) => return failed(why.to_string()),
            };
            let is_there = plan.is_empty();
            let notes = plan.notes().map(Into::into).collect();
            match plan.write() {
                Ok(()) if is_there => (Came::Well("Already there".into()), notes),
                Ok(()) => (Came::Well("Is back".into()), notes),
                Err(why) => (Came::Badly(why.to_string()), notes),
            }
        }
    }
}

impl Back {
    fn begin(&mut self, cx: &mut Cx<Msg>) {
        let items: Vec<(usize, Item)> = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| item.on && !matches!(item.came, Came::Well(_)))
            .map(|(at, item)| (at, item.clone()))
            .collect();
        self.step = Step::Works;
        self.trouble.clear();
        self.notes.clear();
        self.stops = Arc::default();
        let Some(home) = self.home.clone() else {
            return;
        };
        let (socket, stops) = (part::socket(), self.stops.clone());
        cx.work_with(move |sender| {
            let say = |what, done: Box<dyn std::any::Any + Send>| {
                let to = KEY;
                sender.send(Msg::Done { to, what, done });
            };
            for (at, item) in items {
                if stops.load(Ordering::Relaxed) {
                    break;
                }
                let put =
                    part::with_client(socket.clone(), |keys| Ok(put(keys, &home, &item, &stops)));
                let (came, notes) =
                    put.unwrap_or_else(|why| (Came::Badly(why.to_string()), Vec::new()));
                say(ONE, Box::new(One { at, came, notes }));
            }
            say(ENDS, Box::new(()));
        });
    }

    fn table(&self, cx: &ViewCx, can_change: bool) -> View {
        let sizes = &cx.look().size.keys_parts;
        let columns = Columns::new([
            Column::growing("name", "Name", sizes.name).unsorted(),
            Column::new("place", "Goes to", sizes.back[0]).unsorted(),
            Column::new("came", "Now", sizes.back[1]).unsorted(),
        ])
        .fit(cx, LIST);
        List::new(LIST, self.items.len())
            .name("What goes back")
            .columns(&columns)
            .selection(&self.chosen)
            .show(cx, |at| {
                let item = &self.items[at];
                let name = item.title.as_str();
                let first = match can_change {
                    true => named_with(tick(format!("back.item.{at}"), name, item.on), name),
                    false => named(item.icon, name, false),
                };
                let came = match &item.came {
                    Came::NotYet => text(""),
                    Came::Well(word) => text(word.as_str()).soft(),
                    Came::Badly(_) => text("Not back").ink(Paint::Warn),
                };
                columns
                    .row(cx, [first, text(item.place.as_str()), came])
                    .id(format!("back.line.{at}"))
                    .role(Kit::ListItem)
                    .name(name)
            })
            .surface(Part::Sunk)
            .bar_when_needed()
            .height(sizes.back_list)
    }

    fn list(&self, cx: &ViewCx) -> View {
        let any = self.items.iter().any(|item| item.on);
        let words = "Do this before you turn Doma Keys off, or go to a Doma from before it. Programs then find their keys where they had them. \
                     Everything stays in Doma Keys, too.";
        dialog(
            "key",
            [
                paragraph(words).margins(0.0, 0.0, 8.0, 0.0),
                self.table(cx, true),
                paragraph("From then on, every program that you start can read these files.")
                    .soft()
                    .margins(6.0, 0.0, 0.0, 0.0),
            ]
            .into_iter()
            .chain(self.without())
            .chain([self.says()]),
            [
                button("back.begin", "Put back").on_return().enabled(any),
                button("back.close", "Cancel").on_escape(),
            ],
        )
    }

    /// Whoever leaves Doma Keys for good would miss these.
    fn without(&self) -> Option<View> {
        let said = match self.without {
            0 => return None,
            1 => "One SSH key was never in a file of yours, so it stays here. File, Export… saves it as one.".into(),
            many => format!("{many} SSH keys were never in a file of yours, so they stay here. File, Export… saves them as files."),
        };
        Some(paragraph(said).margins(6.0, 0.0, 0.0, 0.0))
    }

    fn says(&self) -> View {
        label("back.says", self.trouble.as_str())
            .wrapped()
            .ink(Paint::Warn)
            .margins(4.0, 0.0, 0.0, 0.0)
    }

    fn works(&self, cx: &ViewCx) -> View {
        let all = self.items.iter().filter(|item| item.on).count().max(1);
        let done = self.items.iter().filter(|item| item.on);
        let done = done.filter(|item| item.came != Came::NotYet).count();
        dialog(
            "key",
            [
                self.table(cx, false),
                progress(
                    "back.progress",
                    "Putting everything back",
                    done as f64 / all as f64,
                )
                .margins(8.0, 0.0, 0.0, 0.0),
            ],
            [button("back.stop", "Stop").on_escape()],
        )
    }

    fn done(&self, cx: &ViewCx) -> View {
        let on = || self.items.iter().filter(|item| item.on);
        let bad: Vec<(&str, &str)> = on()
            .filter_map(|item| match &item.came {
                Came::Badly(why) => Some((item.title.as_str(), why.as_str())),
                _ => None,
            })
            .collect();
        let is_left = on().any(|item| item.came == Came::NotYet);
        let what = match (bad.is_empty(), is_left) {
            (true, false) => "Everything is back",
            (true, true) => "Not everything is back yet",
            (false, _) => "Not everything could go back",
        };
        let lines = bad.iter().take(4).enumerate().map(|(at, (title, why))| {
            label(format!("back.why.{at}"), format!("{title}: {why}"))
                .wrapped()
                .ink(Paint::Warn)
                .margins(6.0, 0.0, 0.0, 0.0)
        });
        let notes = self.notes.iter().take(4).map(|note| {
            paragraph(clean(note, 300))
                .soft()
                .margins(6.0, 0.0, 0.0, 0.0)
        });
        let next = "Programs still ask Doma Keys until you turn it off: in Control Panel, under Security, or with security.doma-keys in \
                    your profile.";
        let again = (!bad.is_empty() || is_left)
            .then(|| button("back.begin", "Try the rest again").on_return());
        dialog(
            if bad.is_empty() && !is_left {
                "ok"
            } else {
                "warning"
            },
            [
                label("back.what", what).strong(),
                self.table(cx, false).margins(8.0, 0.0, 0.0, 0.0),
            ]
            .into_iter()
            .chain(lines)
            .chain(notes)
            .chain(self.without())
            .chain([paragraph(next).soft().margins(6.0, 0.0, 0.0, 0.0)]),
            again
                .into_iter()
                .chain([button("back.close", "Close").on_escape()]),
        )
    }
}

impl Window for Back {
    fn key(&self) -> &'static str {
        KEY
    }

    fn window(&self) -> WindowSpec {
        let width = Look::built_in().size.keys_parts.back_window;
        WindowSpec::dialog(KEY, "Put Everything Back", "keys", width).icon("key")
    }

    fn view(&self, cx: &ViewCx) -> View {
        match self.step {
            Step::Looks => dialog(
                "key",
                [text("Looking where everything was…").soft(), self.says()],
                [button("back.close", "Cancel").on_escape()],
            ),
            Step::List if self.items.is_empty() => dialog(
                "info",
                [paragraph(
                    "Nothing in Doma Keys came from a file of yours, so nothing has to go back.",
                )]
                .into_iter()
                .chain(self.without()),
                [button("back.close", "Close").on_return().on_escape()],
            ),
            Step::List => self.list(cx),
            Step::Works => self.works(cx),
            Step::Done => self.done(cx),
        }
    }

    fn opened(&mut self, cx: &mut Cx<Msg>) {
        let Some(home) = self.home.clone() else {
            self.trouble = "Doma doesn’t know your home folder.".into();
            return;
        };
        let socket = part::socket();
        cx.work(move || {
            let found = part::with_client(socket, |keys| look(keys, &home.places));
            let found = found.map_err(|why| why.to_string());
            Msg::Done {
                to: KEY,
                what: FOUND,
                done: Box::new(Found(found)),
            }
        });
    }

    fn event(&mut self, event: Event, cx: &mut Cx<Msg>) -> Stays {
        match (event.id.as_str(), event.what) {
            ("", What::Close | What::Cancel) | ("back.close", What::Activate) => {
                self.stops.store(true, Ordering::Relaxed);
                return Stays::Closes;
            }
            ("back.stop", What::Activate) => self.stops.store(true, Ordering::Relaxed),
            ("back.begin", What::Activate) => self.begin(cx),
            (LIST, What::Select(chosen)) => self.chosen = chosen,
            (LIST, What::Key(key)) if key.is(Key::Char(' ')) => {
                let rows: Vec<usize> = self.chosen.rows().collect();
                let is_on = |at: &usize| self.items.get(*at).is_some_and(|item| item.on);
                let on = !rows.iter().all(is_on);
                for at in rows {
                    if let Some(item) = self.items.get_mut(at) {
                        item.on = on;
                    }
                }
            }
            (id, What::Change(Value::Bool(on))) => {
                let at = id.strip_prefix("back.item.");
                let at = at.and_then(|at| at.parse::<usize>().ok());
                if let Some(item) = at.and_then(|at| self.items.get_mut(at)) {
                    item.on = on;
                }
            }
            _ => {}
        }
        Stays::Open
    }

    fn message(&mut self, message: Msg, _: &mut Cx<Msg>) -> Stays {
        match message {
            Msg::Happened(Happened::Status(status)) if status.state != State::Open => {
                self.stops.store(true, Ordering::Relaxed);
            }
            Msg::Done { what, done, .. } => match what {
                FOUND => {
                    if let Ok(found) = done.downcast::<Found>() {
                        match found.0 {
                            Ok((items, without)) => {
                                (self.items, self.without) = (items, without);
                                self.step = Step::List;
                            }
                            Err(why) => self.trouble = why,
                        }
                    }
                }
                ONE => {
                    if let Ok(one) = done.downcast::<One>() {
                        if let Some(item) = self.items.get_mut(one.at) {
                            item.came = one.came;
                        }
                        for note in one.notes {
                            if !self.notes.contains(&note) {
                                self.notes.push(note);
                            }
                        }
                    }
                }
                ENDS => self.step = Step::Done,
                _ => {}
            },
            _ => {}
        }
        Stays::Open
    }

    fn locked(&mut self) -> Stays {
        // What is on its way comes to its end, and says so.
        self.stops.store(true, Ordering::Relaxed);
        match self.step {
            Step::Works => Stays::Open,
            _ => Stays::Closes,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_file_comes_back_as_it_was_and_nothing_is_written_over() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join(".ssh/id_ed25519");
        let key = Secret::new("made-up key\n");
        let mode = |path: &Path| path.metadata().unwrap().permissions().mode() & 0o777;
        assert_eq!(
            to_a_file(&path, &key, "ssh-ed25519 AAAA sam"),
            Came::Well("Is back".into())
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "made-up key\n");
        assert_eq!((mode(&path), mode(path.parent().unwrap())), (0o600, 0o700));
        let public = home.path().join(".ssh/id_ed25519.pub");
        assert_eq!(
            std::fs::read_to_string(&public).unwrap(),
            "ssh-ed25519 AAAA sam\n"
        );
        // Twice is no problem.
        std::fs::write(&public, "changed by hand").unwrap();
        assert_eq!(
            to_a_file(&path, &key, "ssh-ed25519 AAAA sam"),
            Came::Well("Already there".into())
        );
        assert_eq!(std::fs::read_to_string(&public).unwrap(), "changed by hand");
        // Another key has the name now.
        let other = to_a_file(&path, &Secret::new("another"), "");
        assert!(matches!(other, Came::Badly(_)));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "made-up key\n");
        // A link that leads somewhere else is somebody's file, too.
        let link = home.path().join("link");
        std::os::unix::fs::symlink(home.path().join("elsewhere"), &link).unwrap();
        assert!(matches!(to_a_file(&link, &key, ""), Came::Badly(_)));
        assert!(!home.path().join("elsewhere").exists());
    }
}
