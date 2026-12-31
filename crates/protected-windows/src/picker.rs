//! The window **Allow a program**: a list of the installed apps, and a field for any other program. The guard says about each whether it can
//! be allowed for good, before anybody clicks on **OK**.

use crate::service::Protection;
use doma_guard::files::{FOR_FOLDERS, Seen};
use doma_guard::{clean, files::is_folder};
use doma_taskbar::installed::Places;
use doma_taskbar::model::apps::Icon;
use doma_taskbar::pictures::{Pictures, read_all};
use doma_taskbar::program::{Came, Finder};
use doma_toolkit::*;
use std::path::PathBuf;
use std::sync::Arc;

pub const TITLE: &str = "Allow a program";
pub const LIST: &str = "protected.pick.list";
pub const OTHER: &str = "protected.pick.other";
pub const OK: &str = "protected.pick.ok";
pub const CANCEL: &str = "protected.pick.cancel";
/// Why it can't be, or what the owner should know.
pub const NOTE: &str = "protected.pick.note";
/// How wide the window is.
pub const WIDE: f32 = 340.0;
/// So many lines of the list show.
const LINES: f32 = 8.0;

/// An app in the list.
#[derive(Debug, Clone)]
struct One {
    id: String,
    name: String,
    icon: Icon,
    /// A part of Doma for files that somebody picks. What it is called on the list is known.
    own: Option<Seen>,
}

/// The apps of this computer.
#[derive(Debug)]
pub struct Apps {
    finder: Finder,
    all: Vec<One>,
    pictures: Pictures,
    home: PathBuf,
    /// Folders with programs, for those that are typed without one.
    programs: Vec<PathBuf>,
}

/// Only for whoever keeps one in something that is compared.
impl PartialEq for Apps {
    fn eq(&self, other: &Apps) -> bool {
        std::ptr::eq(self, other)
    }
}

impl Apps {
    /// Reads the disk, so it belongs beside the interface.
    pub fn read(places: Places, home: PathBuf, programs: Vec<PathBuf>) -> Apps {
        let known = places.read();
        let mut all: Vec<One> = known
            .installed()
            .filter(|app| !app.hidden && known.has_program(&app.id))
            .map(|app| One {
                id: app.id.clone(),
                name: clean(&app.name, 60),
                icon: app.icon.clone(),
                own: None,
            })
            .collect();
        all.extend(FOR_FOLDERS.map(|(name, icon, program)| One {
            id: program.into(),
            name: name.into(),
            icon: Icon::look(icon),
            own: Some(Seen {
                name: name.into(),
                icon: icon.into(),
                program: Some(program.into()),
                ..Seen::default()
            }),
        }));
        all.sort_by_cached_key(|one| (one.name.to_lowercase(), one.id.clone()));
        let files = all.iter().filter_map(|one| match &one.icon {
            Icon::File(file) => Some(file.clone()),
            Icon::Look(_) => None,
        });
        let mut pictures = Pictures::default();
        pictures.learn(read_all(files.collect()));
        Apps {
            finder: Finder::new(places),
            all,
            pictures,
            home,
            programs,
        }
    }

    /// Those that the environment names.
    pub fn from_env() -> Apps {
        let get = |name: &str| std::env::var_os(name);
        let programs = std::env::split_paths(&get("PATH").unwrap_or_default()).collect();
        let home = get("HOME").map_or_else(|| "/".into(), PathBuf::from);
        Apps::read(Places::from_environment(get), home, programs)
    }

    fn show(&self, one: &One) -> View {
        match &one.icon {
            Icon::Look(name) => icon(name.as_str(), 16.0),
            Icon::File(file) => match self.pictures.get(file) {
                Some(picture) => image(picture, Fit::Whole).size(16.0, 16.0).rigid(),
                None => icon("app", 16.0),
            },
        }
    }

    /// What the guard has to look at: a whole path, or `app:` and an ID. Looks at the disk.
    fn find(&self, wanted: &Wanted) -> Result<String, String> {
        let path = match wanted {
            Wanted::App(id) => {
                let look = self.finder.look(id, None);
                let came = look.entry.map(|entry| entry.came);
                if matches!(came, Some(Came::Flathub(_) | Came::Download(_))) {
                    return Ok(format!("app:{id}"));
                }
                look.path.map_err(|why| why.to_string())?
            }
            Wanted::Typed(typed) => {
                let gone = || format!("There is no program called “{}”.", clean(typed, 60));
                let path = match (typed.strip_prefix("~/"), typed.contains('/')) {
                    (Some(rest), _) => Some(self.home.join(rest)),
                    (None, true) => Some(PathBuf::from(typed)).filter(|path| path.is_absolute()),
                    (None, false) => {
                        let mut all = self.programs.iter().map(|folder| folder.join(typed));
                        all.find(|path| path.is_file())
                    }
                };
                let path = path.and_then(|path| path.canonicalize().ok());
                path.filter(|path| path.is_file()).ok_or_else(gone)?
            }
        };
        let path = path.to_str().map(str::to_owned);
        path.ok_or_else(|| "The name of this program has letters that Doma can't read.".into())
    }
}

/// Which program the guard should look at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wanted {
    App(String),
    /// A name or a path.
    Typed(String),
}

/// What came of something that somebody did in the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Done {
    Nothing,
    /// Ask [`look`], and hand what it says to [`Picker::has_seen`], with this number.
    Look(u64, Wanted),
    Taken(Seen),
    Closed,
}

/// Finds the program and asks the guard about it.
pub async fn look(
    apps: Arc<Apps>,
    guard: Arc<dyn Protection>,
    wanted: Wanted,
) -> Result<Seen, String> {
    let found = tokio::task::spawn_blocking(move || apps.find(&wanted));
    let found = found.await.map_err(|error| error.to_string())??;
    guard.look(found).await
}

/// The window, while it is open.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Picker {
    /// As on the list of protected things.
    pub thing: String,
    /// `your SSH keys`
    words: String,
    /// The ID of the app that is selected.
    chosen: Option<String>,
    typed: String,
    seen: Option<Result<Seen, String>>,
    turn: u64,
}

impl Picker {
    /// `thing` can be a folder that isn't on the list yet.
    pub fn new(thing: &str) -> Picker {
        Picker::about(thing, false)
    }

    /// The same for what can also be a single file.
    pub fn about(thing: &str, is_file: bool) -> Picker {
        Picker {
            thing: thing.into(),
            words: crate::what(&doma_guard::files::in_words(thing), is_file),
            ..Picker::default()
        }
    }

    /// Doma's own parts open only what is picked in them, so they are of use for a folder.
    fn list<'a>(&self, apps: &'a Apps) -> Vec<&'a One> {
        let with_own = is_folder(&self.thing);
        let all = apps.all.iter();
        all.filter(|one| with_own || one.own.is_none()).collect()
    }

    fn at(&self, list: &[&One]) -> Option<usize> {
        let chosen = self.chosen.as_ref()?;
        list.iter().position(|one| one.id == *chosen)
    }

    /// The program that **OK** takes.
    pub fn taken(&self) -> Option<&Seen> {
        let seen = self.seen.as_ref()?.as_ref().ok()?;
        seen.program.is_some().then_some(seen)
    }

    pub fn has_seen(&mut self, turn: u64, seen: Result<Seen, String>) {
        if self.turn == turn {
            self.seen = Some(seen);
        }
    }

    /// The row of an app in the list, for tests.
    pub fn row_of(&self, apps: &Apps, name: &str) -> Option<usize> {
        self.list(apps).iter().position(|one| one.name == name)
    }

    fn choose(&mut self, one: Option<&One>) -> Done {
        self.turn += 1;
        self.typed.clear();
        self.chosen = one.map(|one| one.id.clone());
        self.seen = one.and_then(|one| one.own.clone()).map(Ok);
        match one {
            Some(one) if one.own.is_none() => Done::Look(self.turn, Wanted::App(one.id.clone())),
            _ => Done::Nothing,
        }
    }

    /// `id` and `what` are those of the event in the window.
    pub fn event(&mut self, id: &str, what: &What, apps: Option<&Apps>) -> Done {
        let list = apps.map(|apps| self.list(apps)).unwrap_or_default();
        match (id, what) {
            (LIST, What::Select(selection)) => {
                let one = selection.single().and_then(|at| list.get(at).copied());
                self.choose(one)
            }
            (LIST, What::Typed(typed)) => {
                let found = typed.find(self.at(&list), list.len(), |at| &list[at].name);
                match found {
                    Some(at) => self.choose(Some(list[at])),
                    None => Done::Nothing,
                }
            }
            (OTHER, What::Change(Value::Text(typed))) => {
                self.turn += 1;
                self.chosen = None;
                self.seen = None;
                self.typed = typed.clone();
                match typed.trim() {
                    "" => Done::Nothing,
                    name => Done::Look(self.turn, Wanted::Typed(name.into())),
                }
            }
            (OK, What::Activate) | (LIST, What::Open(_)) => match self.taken() {
                Some(seen) => Done::Taken(seen.clone()),
                None => Done::Nothing,
            },
            (CANCEL, What::Activate) | ("", What::Close) => Done::Closed,
            _ => Done::Nothing,
        }
    }

    pub fn view(&self, apps: Option<&Apps>, cx: &ViewCx) -> View {
        let list = apps.map(|apps| self.list(apps)).unwrap_or_default();
        let columns = Columns::new([Column::growing("name", "Program", 200.0).unsorted()]);
        let rows = List::new(LIST, list.len())
            .name("Programs")
            .selection(&Selection::maybe(self.at(&list)))
            .typing()
            .show(cx, |at| {
                let one = list[at];
                let picture = apps.map_or_else(View::new, |apps| apps.show(one));
                columns
                    .row(cx, [named_with(picture, one.name.as_str())])
                    .id(format!("{LIST}.{at}"))
                    .role(Kit::ListItem)
                    .name(one.name.as_str())
            })
            .bar_when_needed()
            .first_focus();
        let rows = column([rows.grow()])
            .align(Align::Stretch)
            .surface(Part::Sunk)
            .height(cx.look().size.row * LINES + 4.0)
            .rigid();
        let other = text_field(OTHER, self.typed.as_str())
            .name("Another program, by its name or path")
            .width(Len::Part(1.0));
        let (words, is_no) = match &self.seen {
            Some(Err(why)) => (why.as_str(), true),
            Some(Ok(seen)) if seen.program.is_none() => (seen.why_not.as_str(), true),
            Some(Ok(seen)) => (seen.careful.as_str(), false),
            None => ("", false),
        };
        // It has its room from the beginning, so that the buttons stay where they are.
        let note = label(NOTE, words)
            .wrapped()
            .when(is_no, |note| note.ink(Paint::Warn))
            .min_height(2.0 * cx.look().size.row)
            .rigid();
        column([
            paragraph(format!("Which program may open {}?", self.words)).rigid(),
            rows,
            form([line("Another one:", other)])
                .label_width(Track::Fit)
                .rigid(),
            note,
            row([
                spacer(),
                button(OK, "OK").on_return().enabled(self.taken().is_some()),
                button(CANCEL, "Cancel").on_escape(),
            ])
            .gap(cx.look().size.button.between)
            .rigid(),
        ])
        .gap(8.0)
        .padding(12.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::Fake;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    fn made_up() -> (tempfile::TempDir, Apps) {
        let home = tempfile::tempdir().unwrap();
        let folder = |name: &str| {
            let folder = home.path().join(name);
            fs::create_dir_all(&folder).unwrap();
            folder
        };
        let (entries, bin) = (folder("share/applications"), folder("bin"));
        for name in ["krita", "restic"] {
            let program = bin.join(name);
            fs::write(&program, "#!/bin/sh\n").unwrap();
            fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let entry = format!(
            "[Desktop Entry]\nType=Application\nName=Krita\nExec={}\n",
            bin.join("krita").display()
        );
        fs::write(entries.join("krita.desktop"), entry).unwrap();
        let places = Places::from_environment(|name| match name {
            "XDG_DATA_HOME" => Some(home.path().join("share").into()),
            "XDG_DATA_DIRS" => Some(home.path().join("nothing").into()),
            "PATH" => Some(bin.clone().into()),
            _ => None,
        });
        let apps = Apps::read(places, home.path().into(), vec![bin]);
        (home, apps)
    }

    #[test]
    fn finds_apps_and_what_is_typed() {
        let (home, apps) = made_up();
        let bin = home.path().canonicalize().unwrap().join("bin");
        let find = |wanted: Wanted| apps.find(&wanted);
        let typed = |text: &str| find(Wanted::Typed(text.into()));
        let restic = bin.join("restic").display().to_string();
        assert_eq!(
            find(Wanted::App("krita".into())),
            Ok(bin.join("krita").display().to_string())
        );
        assert_eq!(typed("restic"), Ok(restic.clone()));
        assert_eq!(typed("~/bin/restic"), Ok(restic.clone()));
        assert_eq!(typed(&restic), Ok(restic));
        for wrong in ["borg", "bin/restic", "~/bin", "a\u{202e}b"] {
            assert!(
                typed(wrong)
                    .unwrap_err()
                    .starts_with("There is no program called")
            );
        }
    }

    #[test]
    fn domas_own_parts_are_only_for_folders() {
        let (_home, apps) = made_up();
        let names = |thing: &str| -> Vec<String> {
            let list = Picker::new(thing);
            list.list(&apps)
                .iter()
                .map(|one| one.name.clone())
                .collect()
        };
        assert_eq!(names("ssh-keys"), ["Krita"]);
        assert_eq!(names("~/Documents").len(), 1 + FOR_FOLDERS.len());
    }

    #[test]
    fn a_late_answer_is_about_nothing() {
        let (_home, apps) = made_up();
        let mut picker = Picker::new("ssh-keys");
        let typed = |text: &str| What::Change(Value::Text(text.into()));
        let Done::Look(first, _) = picker.event(OTHER, &typed("restic"), Some(&apps)) else {
            panic!("nobody looks");
        };
        let Done::Look(second, wanted) = picker.event(OTHER, &typed("bash"), Some(&apps)) else {
            panic!("nobody looks");
        };
        assert_eq!(wanted, Wanted::Typed("bash".into()));
        let fake = Fake::default();
        let path = "/nix/store/fhydhyv46w7dz1m0jm3bnvbxyim32xh0-";
        picker.has_seen(
            first,
            Ok(fake.files.sees(&format!("{path}restic-0.18/bin/restic"))),
        );
        assert!(picker.taken().is_none());
        picker.has_seen(
            second,
            Ok(fake.files.sees(&format!("{path}bash-5.3/bin/bash"))),
        );
        assert!(
            picker.taken().is_none(),
            "a shell can't be allowed for good"
        );
        assert_eq!(picker.event(OTHER, &typed(""), Some(&apps)), Done::Nothing);
        assert!(picker.seen.is_none());
    }
}
