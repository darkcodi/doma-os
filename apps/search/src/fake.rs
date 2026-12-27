//! The desktop of the approved mock, for tests and pictures. It answers at once, late or never, as it is told.

use crate::app::{Around, Msg};
use crate::apps::{App, Offer, Picture};
use crate::files::{Found, Hit};
use crate::model::{Command, Effect, Input, Model, Window};
use crate::rank::{Query, file_points};
use crate::sum::Notation;
use doma_toolkit::{Cx, Sender};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Thursday, 24 December 2026, 14:05.
pub const NOW: i64 = 1_798_121_100;

/// How the rest of the desktop behaves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Manner {
    #[default]
    Prompt,
    /// Answers wait until [`Desktop::answer`].
    Late,
    /// Nobody answers.
    Silent,
}

/// A Search with everything around it made up.
pub struct Desktop {
    pub model: Model,
    pub now: i64,
    pub manner: Manner,
    /// What Search did, such as opening an app. Questions aren't in here.
    pub done: Vec<Effect>,
    pub files: Vec<(String, bool)>,
    /// All files are known. Before that, answers are only a beginning.
    pub complete: bool,
    pub commands: HashMap<u64, Vec<Command>>,
    late: VecDeque<Input>,
}

impl Desktop {
    /// The scene `search` of the mock: Blender in front, Home, a browser, a picture, an editor and a terminal.
    pub fn new() -> Desktop {
        let mut desktop = Desktop::with(Model::new(None, Notation::Point));
        desktop.furnish();
        desktop
    }

    pub fn with(model: Model) -> Desktop {
        Desktop {
            model,
            now: NOW,
            manner: Manner::Prompt,
            done: Vec::new(),
            files: files(),
            complete: true,
            commands: HashMap::from([(2, files_commands())]),
            late: VecDeque::new(),
        }
    }

    /// Tells Search about everything there is.
    pub fn furnish(&mut self) {
        self.tell(Input::Profile {
            keep: keep(),
            apps: ["firefox", "blender"].map(String::from).to_vec(),
            index: true,
        });
        self.tell(Input::Apps(installed()));
        self.tell(Input::Offers(offers()));
        self.tell(Input::Windows(windows()));
    }

    /// Something happens, and the desktop does what Search asks for.
    pub fn tell(&mut self, input: Input) {
        let effects = self.model.handle(input, self.now);
        self.take(effects);
    }

    pub fn take(&mut self, effects: Vec<Effect>) {
        let mut answers = Vec::new();
        for effect in effects {
            match effect {
                Effect::AskFiles {
                    request,
                    query,
                    chosen,
                } => answers.push(Input::Files(Found {
                    request,
                    hits: self.search(&query, &chosen),
                    complete: self.complete,
                })),
                Effect::AskCommands { request, window } => answers.push(Input::Commands {
                    request,
                    commands: self.commands.get(&window).cloned().unwrap_or_default(),
                }),
                Effect::Opened | Effect::Closed => {}
                effect => self.done.push(effect),
            }
        }
        match self.manner {
            Manner::Prompt => answers.into_iter().for_each(|answer| self.tell(answer)),
            Manner::Late => self.late.extend(answers),
            Manner::Silent => {}
        }
    }

    /// The oldest answer arrives. `false` if there is none.
    pub fn answer(&mut self) -> bool {
        let answer = self.late.pop_front();
        let there = answer.is_some();
        if let Some(answer) = answer {
            self.tell(answer);
        }
        there
    }

    fn search(&self, query: &Query, chosen: &HashMap<String, i32>) -> Vec<Hit> {
        search(&self.files, query, chosen)
    }
    /// Types letter by letter, as people do.
    pub fn type_text(&mut self, text: &str) {
        for letter in text.chars() {
            let typed = format!("{}{letter}", self.model.typed());
            self.tell(Input::Type(typed));
        }
    }

    /// Opens Search and types.
    pub fn search_for(&mut self, text: &str) {
        self.tell(Input::Close);
        self.tell(Input::Toggle);
        self.type_text(text);
    }

    pub fn press(&mut self, key: &str) {
        self.tell(match key {
            "Super" => Input::Toggle,
            "Escape" => Input::Close,
            "Return" => Input::Choose(None),
            "Down" => Input::Move(1),
            "Up" => Input::Move(-1),
            other => panic!("Search does nothing with {other}"),
        });
    }

    /// The rows as a person reads them: `Blender | Apps`, `Bluetooth | Control Panel | Control Panel`.
    pub fn rows(&self) -> Vec<String> {
        let rows = self.model.rows().iter();
        rows.map(|row| match row.detail.as_str() {
            "" => format!("{} | {}", row.name, row.kind.group()),
            detail => format!("{} | {detail} | {}", row.name, row.kind.group()),
        })
        .collect()
    }
}

impl Default for Desktop {
    fn default() -> Self {
        Desktop::new()
    }
}

fn search(files: &[(String, bool)], query: &Query, chosen: &HashMap<String, i32>) -> Vec<Hit> {
    let mut hits: Vec<Hit> = files
        .iter()
        .filter_map(|(path, folder)| {
            let below = path.strip_prefix("~/")?;
            let (place, name) = below.rsplit_once('/').unwrap_or(("", below));
            let points = file_points(query.fit(name, place)?, below.matches('/').count(), name);
            Some(Hit {
                path: path.clone(),
                folder: *folder,
                points: points + chosen.get(path).copied().unwrap_or(0),
            })
        })
        .collect();
    hits.sort_by_key(|hit| (std::cmp::Reverse(hit.points), !hit.folder));
    hits
}

/// Files, apps and services for the window, made up. Clones are the same one, so that a test can keep hold of it.
#[derive(Clone, Default)]
pub struct FakeAround(Arc<Mutex<Everything>>);

#[derive(Default)]
struct Everything {
    manner: Manner,
    opened: Vec<Opened>,
    notified: Vec<(String, String)>,
    broken: Vec<String>,
    looking: bool,
    late: VecDeque<Found>,
    sender: Option<Sender<Msg>>,
}

/// Something that was opened.
#[derive(Debug, Clone, PartialEq)]
pub struct Opened {
    pub app: String,
    pub files: Vec<String>,
}

impl FakeAround {
    fn lock(&self) -> MutexGuard<'_, Everything> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Somebody outside wants something of Search, such as opening it.
    pub fn ask(
        &self,
        app: &mut doma_toolkit::Harness<crate::app::Search<FakeAround>>,
        input: Input,
    ) {
        let sender = self.lock().sender.clone();
        sender.expect("it has begun").send(Msg::In(input));
        app.settle();
    }

    /// How files answer from now on.
    pub fn set_manner(&self, manner: Manner) {
        self.lock().manner = manner;
    }

    /// The home folder is still being looked through.
    pub fn set_looking(&self) {
        self.lock().looking = true;
    }

    /// This app can't be opened.
    pub fn break_app(&self, app: &str) {
        self.lock().broken.push(app.into());
    }

    /// What was opened since the last time.
    pub fn opened(&self) -> Vec<Opened> {
        std::mem::take(&mut self.lock().opened)
    }

    pub fn notified(&self) -> Vec<(String, String)> {
        std::mem::take(&mut self.lock().notified)
    }

    /// Sends Search the answers that waited.
    pub fn answer(&self) {
        let late: Vec<Found> = self.lock().late.drain(..).collect();
        late.into_iter()
            .for_each(|found| self.tell(Input::Files(found)));
    }

    /// Something changes outside.
    pub fn tell(&self, input: Input) {
        if let Some(sender) = &self.lock().sender {
            sender.send(Msg::In(input));
        }
    }
}

impl Around for FakeAround {
    fn begin(&mut self, cx: &mut Cx<Msg>) {
        self.lock().sender = Some(cx.sender());
        self.tell(Input::Profile {
            keep: keep(),
            apps: ["firefox", "blender"].map(String::from).to_vec(),
            index: true,
        });
        self.tell(Input::Apps(installed()));
        self.tell(Input::Offers(offers()));
    }

    fn files(&mut self, effect: Effect, _: &mut Cx<Msg>) {
        let Effect::AskFiles {
            request,
            query,
            chosen,
        } = effect
        else {
            return;
        };
        // One after the other: both locks at once would wait for each other.
        let manner = self.lock().manner;
        let looking = self.lock().looking;
        let found = Found {
            request,
            hits: search(&files(), &query, &chosen),
            complete: !looking,
        };
        match manner {
            Manner::Prompt => self.tell(Input::Files(found)),
            Manner::Late => self.lock().late.push_back(found),
            Manner::Silent => {}
        }
    }

    fn open(
        &mut self,
        app: String,
        files: Vec<String>,
        _token: String,
        name: String,
        _: &mut Cx<Msg>,
    ) {
        if self.lock().broken.contains(&app) {
            let why = format!("\"{app}\" isn't installed, so it can't be opened.");
            self.tell(Input::Failed { name, why });
        } else {
            self.lock().opened.push(Opened { app, files });
        }
    }

    fn notify(&mut self, title: String, text: String, _: &mut Cx<Msg>) {
        self.lock().notified.push((title, text));
    }
}

fn app(id: &str, name: &str, words: &[&str]) -> App {
    App {
        id: id.into(),
        name: name.into(),
        picture: Picture::look(id),
        words: words.iter().map(|w| (*w).into()).collect(),
        class: None,
        hidden: false,
    }
}

pub fn installed() -> Vec<App> {
    vec![
        app("blender", "Blender", &["3D", "render", "animation"]),
        app("firefox", "Firefox", &["Web Browser", "internet"]),
        app(
            "terminal",
            "Terminal",
            &["shell", "console", "command line"],
        ),
        app("editor", "Text Editor", &["notepad"]),
        app("viewer", "Viewer", &["pictures"]),
    ]
}

pub fn offers() -> Vec<Offer> {
    [
        ("gimp", "GIMP", "Photo and image editor"),
        ("inkscape", "Inkscape", "Vector drawing"),
        ("libreoffice", "LibreOffice", "Documents, tables and slides"),
        ("vlc", "VLC", "Plays almost any film or sound file"),
        (
            "blender",
            "Blender",
            "3D modelling, animation and rendering",
        ),
    ]
    .map(|(app, name, summary)| Offer {
        app: app.into(),
        name: name.into(),
        summary: summary.into(),
        picture: Picture::look(app),
    })
    .to_vec()
}

pub fn windows() -> Vec<Window> {
    [
        (1, "firefox", "The Harbor Museum"),
        (2, "explorer", "Home"),
        (3, "viewer", "harbor.jpg"),
        (4, "editor", "script.txt"),
        (5, "terminal", "Terminal"),
        (6, "editor", "studio-notes.txt"),
        (7, "blender", "Blender"),
    ]
    .map(|(id, app, title)| Window {
        id,
        app: app.into(),
        title: title.into(),
        active: id == 7,
        dialog: false,
    })
    .to_vec()
}

pub fn files_commands() -> Vec<Command> {
    [
        ("explorer.new-folder", "New folder", "File"),
        ("explorer.get-info", "Properties…", "File"),
        ("explorer.show-hidden", "Show hidden files", "Window"),
    ]
    .map(|(id, name, menu)| Command {
        id: id.into(),
        name: name.into(),
        menu: menu.into(),
        keys: None,
    })
    .to_vec()
}

pub fn keep() -> Vec<String> {
    [
        "Desktop",
        "Downloads",
        "Music",
        "Pictures",
        "Videos",
        "Documents",
        "Projects",
        ".ssh",
    ]
    .map(|name| format!("~/{name}"))
    .to_vec()
}

/// A folder ends with a slash.
pub fn files() -> Vec<(String, bool)> {
    const FILES: &[&str] = &[
        "Desktop/",
        "Documents/",
        "Downloads/",
        "Music/",
        "Pictures/",
        "Projects/",
        "Videos/",
        "studio-notes.txt",
        "recovery-codes.txt",
        "Builds/",
        "Renders/",
        "Scratch/",
        "shopping.txt",
        "Projects/blueprints/",
        "Projects/film/",
        "Projects/sketches/",
        "Projects/blocks.blend",
        "Projects/budget.ods",
        "Projects/contract.pdf",
        "Projects/logo.png",
        "Projects/voice-over.flac",
        "Projects/shots.toml",
        "Scratch/test-render/",
        "Scratch/old-export.zip",
        "Scratch/walk-01.mp4",
        "Scratch/walk-02.mp4",
        "Scratch/frame.png",
        "Scratch/ideas.txt",
        "Scratch/numbers.ods",
        "Pictures/harbor.jpg",
        "Pictures/meadow.jpg",
        "Pictures/family.jpg",
        "Pictures/Screenshots/",
        "Pictures/Camera/",
        "Pictures/poster.png",
        "Documents/Letters/",
        "Documents/Taxes/",
        "Documents/invoice-114.pdf",
        "Documents/plan-2027.ods",
        "Documents/reading-list.txt",
        "Projects/film/shots/",
        "Projects/film/script.txt",
        "Projects/film/storyboard.pdf",
        "Projects/film/robot.blend",
        "Projects/film/trailer.mp4",
        "Projects/film/.env",
    ];
    FILES
        .iter()
        .map(|path| {
            (
                format!("~/{}", path.trim_end_matches('/')),
                path.ends_with('/'),
            )
        })
        .collect()
}
