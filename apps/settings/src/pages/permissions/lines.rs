//! Every answer of every app for one kind of right, as the lines of a list, and which of them somebody looks for.

use crate::faces::Faces;
use doma_permission_windows::rules::{covers, fits, lasting};
use doma_permission_windows::words;
use doma_permissions::{App, Everywhere, From, Kind, Level, May};

/// What a line is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum About {
    /// An address of the internet, or a device at home.
    Address(String),
    File {
        path: String,
        is_folder: bool,
    },
    Program(String, From),
    OpenWith(String),
    /// **No app may ask for this folder**
    Closed(String),
    /// The app may do everything.
    Everything,
    /// **What came with it**
    Own,
    /// All of the kind that has no line of its own.
    Rest,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Said {
    Level(Level),
    May(May),
}

impl Said {
    pub fn words(self) -> &'static str {
        match self {
            Said::Level(level) => words::level(level),
            Said::May(may) => words::may(may),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// Its ID. Empty for a closed folder, which isn't about an app.
    pub app: String,
    /// What people call it.
    pub name: String,
    pub about: About,
    /// The first column.
    pub what: String,
    pub said: Said,
    /// Ends with the app.
    pub for_now: bool,
}

impl Line {
    /// Whether it is a line of its own that can be taken away.
    pub fn can_go(&self) -> bool {
        matches!(
            self.about,
            About::Address(_)
                | About::File { .. }
                | About::Program(..)
                | About::OpenWith(_)
                | About::Closed(_)
        )
    }

    /// The answers to choose from.
    pub fn choices(&self) -> Vec<Said> {
        choices(&self.about)
    }

    pub fn icon(&self, kind: Kind) -> &'static str {
        match &self.about {
            About::File { path, is_folder } => words::place_icon(path, *is_folder),
            About::Closed(path) => words::place_icon(path, true),
            About::Address(_) if kind == Kind::Home => "computer",
            About::Address(_) => "web",
            About::Program(_, From::App) => "terminal",
            About::Program(_, From::YourApps) | About::OpenWith(_) => "app",
            About::Everything | About::Own | About::Rest => words::kind_icon(kind),
        }
    }

    /// What the answer cell says.
    pub fn answer(&self) -> String {
        match (&self.about, self.for_now) {
            (About::Everything, _) => words::NOT_ISOLATED.into(),
            (_, true) => format!("{}, for now", self.said.words()),
            _ => self.said.words().into(),
        }
    }
}

pub fn choices(about: &About) -> Vec<Said> {
    let yes_or_no = [Level::Yes, Level::No];
    let levels = |all: &[Level]| all.iter().copied().map(Said::Level).collect();
    match about {
        About::File { is_folder, .. } => {
            let all = words::mays(*is_folder).iter();
            all.copied().map(Said::May).collect()
        }
        About::Address(_) => levels(&yes_or_no),
        About::Program(..) | About::OpenWith(_) | About::Own | About::Rest => {
            levels(&words::LEVELS)
        }
        About::Everything | About::Closed(_) => Vec::new(),
    }
}

/// Whether a kind has lines for single things, or only one answer for each app.
pub fn has_things(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Internet | Kind::Home | Kind::Folders | Kind::Programs
    )
}

/// All lines of a kind, in the order in which people look for them: by what they are about, and the answers for the rest at the end.
pub fn lines(apps: &[App], everywhere: &Everywhere, kind: Kind, faces: &Faces) -> Vec<Line> {
    let mut all = Vec::new();
    for app in apps {
        of_app(app, kind, faces, &mut all);
    }
    if kind == Kind::Folders {
        all.extend(everywhere.closed_folders.iter().map(|path| Line {
            app: String::new(),
            name: "No app".into(),
            what: words::place(path),
            about: About::Closed(path.clone()),
            said: Said::May(May::No),
            for_now: false,
        }));
    }
    sort(&mut all, "what", false);
    all
}

fn of_app(app: &App, kind: Kind, faces: &Faces, all: &mut Vec<Line>) {
    let name = faces.name(app);
    let mut add = |about: About, what: String, said: Said, for_now: bool| {
        all.push(Line {
            app: app.app.clone(),
            name: name.clone(),
            about,
            what,
            said,
            for_now,
        });
    };
    let rest = match kind {
        Kind::Folders => Said::May(May::ReadAndChange),
        _ => Said::Level(Level::Yes),
    };
    if app.everything {
        let what = if has_things(kind) { "Everything" } else { "" };
        return add(About::Everything, what.into(), rest, false);
    }
    let yes = |allow: bool| Said::Level(if allow { Level::Yes } else { Level::No });
    let rest = match kind {
        Kind::Internet | Kind::Home => {
            let own = match kind {
                Kind::Home => &app.at_home,
                _ => &app.addresses,
            };
            for line in own {
                let about = About::Address(line.address.clone());
                let what = words::plain(&line.address);
                add(about, what, yes(line.allow), line.until_closed);
            }
            match kind {
                Kind::Home => "Every other device",
                _ => "Every other address",
            }
        }
        Kind::Folders => {
            for line in &app.files {
                let about = About::File {
                    path: line.path.clone(),
                    is_folder: line.is_folder,
                };
                let what = words::place(&line.path);
                add(about, what, Said::May(line.may), line.until_closed);
            }
            "Every other file"
        }
        Kind::Programs => {
            for line in &app.open_with {
                if let Some(answer) = line.answer {
                    let about = About::OpenWith(line.program.clone());
                    let what = open_with(faces, &line.program);
                    add(about, what, Said::Level(answer), line.until_closed);
                }
            }
            for line in &app.programs {
                // Without an answer, it only says that the program was started.
                if let Some(answer) = line.answer {
                    let about = About::Program(line.program.clone(), line.from);
                    let known = faces.name_of(&line.program);
                    let what = known.filter(|_| line.from == From::YourApps);
                    let what = what.unwrap_or_else(|| words::plain(&line.program));
                    add(about, what, Said::Level(answer), line.until_closed);
                }
            }
            if app.own_programs.is_some() {
                let said = Said::Level(app.own_programs());
                add(About::Own, "What came with it".into(), said, false);
            }
            "Every other program"
        }
        _ => "",
    };
    let level = Said::Level(lasting(app, kind));
    add(About::Rest, rest.into(), level, false);
}

pub fn open_with(faces: &Faces, program: &str) -> String {
    let name = faces
        .name_of(program)
        .unwrap_or_else(|| words::plain(program));
    format!("Open with {name}")
}

/// By the column with this ID. What is the same there goes by the other two.
pub fn sort(lines: &mut [Line], column: &str, backwards: bool) {
    let place = |line: &Line| match line.about {
        // Then there are only apps.
        _ if line.what.is_empty() => 0,
        About::Everything => 1,
        About::Own => 2,
        About::Rest => 3,
        _ => 0,
    };
    lines.sort_by_cached_key(|line| {
        // `*.blender.org` stands where people look for it.
        let what = line.what.trim_start_matches("*.").to_lowercase();
        let what = (place(line), what);
        let app = line.name.to_lowercase();
        let answer = line.answer();
        match column {
            "app" => (app, what, answer),
            "answer" => (answer, what, app),
            _ => (String::new(), what, app),
        }
    });
    if backwards {
        lines.reverse();
    }
}

/// The folder or file that somebody has typed as a path: `Documents/Secret`, `~/Secret` or `/run/media/stick`.
pub fn typed_path(words: &str) -> Option<String> {
    let words = words.trim().trim_end_matches('/').replace(" / ", "/");
    match words.chars().next()? {
        '~' | '/' => Some(words),
        _ => Some(format!("~/{words}")),
    }
}

/// Only the lines that are about these words. For a folder, everything that lets an app reach it is about it, too: an answer for a
/// folder around it, or one for everything. `folders` are those on the disk with this name.
pub fn found(
    lines: &[Line],
    apps: &[App],
    kind: Kind,
    words: &str,
    folders: &[String],
) -> Vec<Line> {
    let wanted = words.trim().to_lowercase();
    if wanted.is_empty() {
        return lines.to_vec();
    }
    let named = |line: &Line| {
        line.name.to_lowercase().contains(&wanted)
            || !matches!(line.about, About::Rest | About::Own | About::Everything)
                && line.what.to_lowercase().contains(&wanted)
            || matches!(&line.about, About::Address(address) if fits(address, &wanted))
    };
    // The folders that are meant: with this name in an answer or on the disk, and the one that was typed.
    let mut places: Vec<&str> = folders.iter().map(String::as_str).collect();
    let typed = typed_path(words).unwrap_or_default();
    if kind == Kind::Folders {
        let known = lines.iter().filter_map(|line| match &line.about {
            About::Closed(path) => Some(&**path),
            About::File { path, .. } => Some(&**path),
            _ => None,
        });
        places.extend(known.filter(|path| {
            let last = words::name_of(path).to_lowercase();
            last.contains(&wanted)
        }));
        // An app has such a name, too, and nobody means a folder then.
        if words.contains(['/', '~']) {
            places.push(&typed);
        }
        places.sort_unstable();
        places.dedup();
        places.truncate(MOST_PLACES);
    }
    let reaches = |line: &Line| {
        let Some(app) = apps.iter().find(|app| app.app == line.app) else {
            // A closed folder closes what is in it.
            return matches!(&line.about, About::Closed(closed) if places.iter().any(|place| covers(closed, place)));
        };
        match &line.about {
            About::Everything => !places.is_empty(),
            About::File { path, .. } => places.iter().any(|place| {
                let counts = app.file_rule(place);
                covers(path, place) && counts.is_some_and(|rule| rule.path == *path)
            }),
            About::Rest if line.said == Said::Level(Level::Yes) => {
                places.iter().any(|place| app.file_rule(place).is_none())
            }
            _ => false,
        }
    };
    let is_found = |line: &&Line| named(line) || kind == Kind::Folders && reaches(line);
    lines.iter().filter(is_found).cloned().collect()
}

/// More folders with one name than this are no answer to a question.
const MOST_PLACES: usize = 100;

#[cfg(test)]
mod tests {
    use super::*;
    use doma_permission_windows::fake::{address, app, folder, pictures, program};
    use doma_taskbar::installed::Places;

    fn faces() -> Faces {
        Faces::new(Places::default())
    }

    fn shown(lines: &[Line]) -> Vec<String> {
        let one = |line: &Line| format!("{} | {} | {}", line.what, line.name, line.answer());
        lines.iter().map(one).collect()
    }

    fn of(apps: &[App], kind: Kind) -> Vec<Line> {
        lines(apps, &Everywhere::default(), kind, &faces())
    }

    fn search(apps: &[App], words: &str, folders: &[&str]) -> Vec<String> {
        let everywhere = Everywhere {
            closed_folders: vec!["~/Private".into()],
            ..Everywhere::default()
        };
        let all = lines(apps, &everywhere, Kind::Folders, &faces());
        let folders: Vec<String> = folders.iter().map(|f| f.to_string()).collect();
        shown(&found(&all, apps, Kind::Folders, words, &folders))
    }

    #[test]
    fn the_list_is_that_of_the_approved_picture() {
        let apps = pictures(0);
        let all = shown(&of(&apps, Kind::Folders));
        let pictures = [
            "Documents | LibreOffice | Read and change",
            "Downloads | Blender | Empty folder",
            "Pictures | GIMP | Read and change",
            "Pictures / sea.png | Blender | Read",
            "Pictures / sea.png | Telegram | Read",
            "Projects | Blender | Read and change",
            "Projects | VS Codium | Read and change",
            "Secret | Blender | No",
            "Secret | KeePassXC | Read",
            "Secret | Telegram | No",
            "Videos | Kdenlive | Read and change",
            "Everything | Steam | Not isolated",
            "Every other file | Blender | Ask me",
        ];
        assert_eq!(all[..pictures.len()], pictures);
    }

    #[test]
    fn opening_and_running_have_separate_answers() {
        let apps = [App {
            programs: vec![program("firefox", From::YourApps, Some(Level::No), None)],
            open_with: vec![program("firefox", From::YourApps, Some(Level::Yes), None)],
            ..app("telegram", "Telegram", "telegram")
        }];
        let shown = shown(&of(&apps, Kind::Programs));
        assert!(
            shown.contains(&"Open with firefox | Telegram | Yes".into()),
            "{shown:?}"
        );
        assert!(
            shown.contains(&"firefox | Telegram | No".into()),
            "{shown:?}"
        );
    }

    #[test]
    fn everything_else_is_a_line_too() {
        let apps = [App {
            addresses: vec![
                address("zoom.us", false, None),
                address("*.a.org", true, None),
            ],
            programs: vec![
                program("ffmpeg", From::App, None, None),
                program("bash", From::App, Some(Level::Ask), None),
            ],
            own_programs: Some(Level::No),
            ..app("x", "X", "")
        }];
        assert_eq!(
            shown(&of(&apps, Kind::Internet)),
            [
                "*.a.org | X | Yes",
                "zoom.us | X | No",
                "Every other address | X | Ask me"
            ]
        );
        assert_eq!(
            shown(&of(&apps, Kind::Programs)),
            [
                "bash | X | Ask me",
                "What came with it | X | No",
                "Every other program | X | Ask me"
            ]
        );
        assert_eq!(shown(&of(&apps, Kind::Camera)), [" | X | No"]);
    }

    #[test]
    fn a_folder_shows_who_can_reach_it() {
        let reads = |path: &str, may| vec![folder(path, may, None)];
        let apps = [
            App {
                files: reads("~/Documents", May::Read),
                ..app("around", "Around", "")
            },
            App {
                files: vec![
                    folder("~/Documents", May::Read, None),
                    folder("~/Documents/Diary", May::No, None),
                ],
                ..app("not", "Not", "")
            },
            App {
                files: reads("~/Pictures", May::Read),
                ..app("elsewhere", "Elsewhere", "")
            },
            App {
                everything: true,
                ..app("all", "All", "")
            },
            App {
                levels: [(Kind::Folders, Level::Yes)].into(),
                ..app("yes", "Yes to all", "")
            },
        ];
        // One of them names the folder, so its place is known.
        let diary = [
            "Documents | Around | Read",
            "Documents / Diary | Not | No",
            "Everything | All | Not isolated",
            "Every other file | Yes to all | Yes",
        ];
        assert_eq!(search(&apps, "diary", &[]), diary);
        assert_eq!(search(&apps, "Documents/Diary", &[]), diary);
        // This one is only on the disk.
        assert_eq!(
            search(&apps, "cats", &["~/Pictures/Cats"]),
            [
                "Pictures | Elsewhere | Read",
                "Everything | All | Not isolated",
                "Every other file | Yes to all | Yes"
            ]
        );
        assert_eq!(
            search(&apps, "elsewhere", &[]),
            [
                "Pictures | Elsewhere | Read",
                "Every other file | Elsewhere | Ask me"
            ]
        );
        assert_eq!(search(&apps, "private", &[])[0], "Private | No app | No");
        assert!(search(&apps, "nowhere", &[]).is_empty());
    }

    #[test]
    fn the_columns_sort() {
        let mut all = of(&pictures(0), Kind::Folders);
        sort(&mut all, "app", false);
        assert_eq!(all[0].name, "Blender");
        sort(&mut all, "answer", true);
        assert_eq!(all[0].answer(), "Read and change");
    }

    #[test]
    fn an_address_finds_the_line_that_counts_for_it() {
        let apps = pictures(0);
        let all = of(&apps, Kind::Internet);
        let found = found(&all, &apps, Kind::Internet, "docs.blender.org", &[]);
        assert_eq!(shown(&found), ["*.blender.org | Blender | Yes"]);
    }
}
