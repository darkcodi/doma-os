//! Choosing files: late, missing and hostile answers, and the promise to show folders as Explorer does.

use doma_explorer::disk::read::{self, Entry};
use doma_explorer::home::Home;
use doma_explorer::kinds::Kind;
use doma_explorer::rules::Rules;
use doma_explorer::words::Now;
use doma_portal::dialogs::chooser::*;
use doma_portal::dialogs::folder::{Found, Place, Why};
use doma_portal::dialogs::{Answer, Asking, FilesRequest, Filter, Pattern, Purpose};
use std::ffi::OsString;
use std::path::PathBuf;

const HOME: &str = "/home/ana";

fn request(purpose: Purpose) -> FilesRequest {
    FilesRequest {
        asking: Asking {
            id: "org.mozilla.firefox".into(),
            name: "Firefox".into(),
            ..Asking::default()
        },
        title: String::new(),
        accept: None,
        purpose,
        folder: None,
        filters: vec![],
        filter: None,
        choices: vec![],
        room: false,
    }
}

fn open() -> FilesRequest {
    request(Purpose::Open {
        multiple: false,
        folders: false,
    })
}

fn save(name: &str) -> FilesRequest {
    request(Purpose::Save { name: name.into() })
}

fn entry(name: &str) -> Entry {
    let folder = !name.contains('.');
    Entry {
        name: name.into(),
        kind: if folder {
            Kind::Folder
        } else {
            doma_explorer::kinds::kind_of(name, false)
        },
        folder,
        link: None,
        broken: false,
        size: name.len() as u64 * 1000,
        items: None,
        changed: 1_798_000_000 + name.len() as i64,
        created: None,
    }
}

fn rules() -> Rules {
    let mut rules = Rules {
        folders: vec!["~/Documents".into(), "~/Projects".into()],
        ..Rules::default()
    };
    let include = |encrypted| doma_profile::FileRule {
        include: true,
        encrypted,
    };
    rules
        .files
        .insert("~/studio-notes.txt".into(), include(false));
    rules
        .files
        .insert("~/recovery-codes.txt".into(), include(true));
    rules
}

struct Bench {
    chooser: Chooser,
    open: Vec<(Ticket, Ask)>,
    watched: Option<PathBuf>,
    answer: Option<(Answer, Option<PathBuf>)>,
}

impl Bench {
    fn new(request: FilesRequest) -> Bench {
        Bench::after(request, &Before::default())
    }
    fn after(request: FilesRequest, before: &Before) -> Bench {
        let (chooser, work) = Chooser::start(request, before, Home::new(HOME));
        let mut bench = Bench {
            chooser,
            open: vec![],
            watched: None,
            answer: None,
        };
        bench.take(work);
        bench
    }
    fn take(&mut self, work: Vec<Do>) {
        for work in work {
            match work {
                Do::Ask(ticket, ask) => self.open.push((ticket, ask)),
                Do::Stop(ticket) => self.open.retain(|(open, _)| *open != ticket),
                Do::Watch(folder) => self.watched = Some(folder),
                Do::Answer(answer, folder) => {
                    assert!(self.answer.is_none(), "only one answer");
                    self.answer = Some((answer, folder));
                }
            }
        }
    }
    fn act(&mut self, act: Act) -> &mut Bench {
        let work = self.chooser.act(act);
        self.take(work);
        self
    }
    fn hear(&mut self, news: News) -> &mut Bench {
        let work = self.chooser.hear(news);
        self.take(work);
        self
    }
    fn ticket(&self, kind: impl Fn(&Ask) -> bool) -> Ticket {
        let found = self.open.iter().rev().find(|(_, ask)| kind(ask));
        found
            .unwrap_or_else(|| panic!("nobody asked. Open: {:?}", self.open))
            .0
    }
    fn done(&mut self, ticket: Ticket) -> Ticket {
        self.open.retain(|(open, _)| *open != ticket);
        ticket
    }
    fn contents(&mut self, names: &[&str]) -> &mut Bench {
        let ticket = self.ticket(|ask| matches!(ask, Ask::Read(_)));
        let ticket = self.done(ticket);
        self.hear(News::Contents(
            ticket,
            Ok(names.iter().map(|name| entry(name)).collect()),
        ))
    }
    fn refused(&mut self, why: Why) -> &mut Bench {
        let ticket = self.ticket(|ask| matches!(ask, Ask::Read(_)));
        let ticket = self.done(ticket);
        self.hear(News::Contents(ticket, Err(why)))
    }
    fn rules(&mut self) -> &mut Bench {
        let ticket = self.ticket(|ask| *ask == Ask::Rules);
        let ticket = self.done(ticket);
        self.hear(News::Rules(ticket, Ok(rules())))
    }
    fn found(&mut self, found: Found) -> &mut Bench {
        let ticket = self.ticket(|ask| matches!(ask, Ask::LookAt(_)));
        let ticket = self.done(ticket);
        self.hear(News::Found(ticket, Ok(found)))
    }
    /// What is shown, in its order.
    fn names(&self) -> Vec<String> {
        let now = Now::is("2026-12-24T14:05:00+01:00[Europe/Berlin]").unwrap();
        let row = |row| self.chooser.row(row, &now).unwrap().name;
        (0..self.chooser.count()).map(row).collect()
    }
    fn pick(&mut self, names: &[&str]) -> &mut Bench {
        let rows = names
            .iter()
            .map(|name| self.chooser.row_of(name).expect("it is shown"))
            .collect();
        self.act(Act::Select(rows))
    }
    fn files(&self) -> Vec<String> {
        match &self.answer {
            Some((Answer::Files { files, .. }, _)) => {
                files.iter().map(|f| f.display().to_string()).collect()
            }
            other => panic!("no files: {other:?}"),
        }
    }
}

const HOME_FILES: &[&str] = &[
    "shopping.txt",
    "Projects",
    "Documents",
    "Scratch",
    ".config",
    "studio-notes.txt",
    "recovery-codes.txt",
    "Builds",
];

#[test]
fn folders_look_as_they_do_in_files() {
    let mut bench = Bench::new(open());
    bench.contents(HOME_FILES);
    // Before the profile has answered, there are no marks, and nothing to wait for.
    let plain = [
        "Builds",
        "Documents",
        "Projects",
        "Scratch",
        "recovery-codes.txt",
        "shopping.txt",
        "studio-notes.txt",
    ];
    assert_eq!(bench.names(), plain);
    bench.rules();
    // One list in one order, whatever happens to them.
    assert_eq!(bench.names(), plain);

    let now = Now::is("2026-12-24T14:05:00+01:00[Europe/Berlin]").unwrap();
    let row = |name: &str| {
        bench
            .chooser
            .row(bench.chooser.row_of(name).unwrap(), &now)
            .unwrap()
    };
    assert_eq!(
        (row("Documents").after_restart, row("Documents").value),
        ("Kept", "persistent")
    );
    assert_eq!(
        (row("Scratch").after_restart, row("Scratch").temporary),
        ("Erased", true)
    );
    assert_eq!(
        (row("studio-notes.txt").repo, row("recovery-codes.txt").repo),
        ("Included", "Encrypted")
    );
    assert_eq!(row("recovery-codes.txt").kind, Kind::Key);

    // The rules bring the folders for the list at the left, without app data.
    let Some((_, Ask::Places(folders))) = bench.open.last() else {
        panic!("no places")
    };
    assert_eq!(folders, &["~/Documents", "~/Projects"]);
    bench.pick(&["Scratch"]);
    assert_eq!(
        bench.chooser.persistence(),
        (
            "Scratch is temporary. It will be erased at the next restart.".into(),
            "temporary"
        )
    );
}

#[test]
fn inside_a_folder_everything_has_its_state() {
    let mut bench = Bench::new(open());
    bench.contents(HOME_FILES).rules();
    bench
        .act(Act::Open(bench.chooser.row_of("Projects").unwrap()))
        .contents(&["film", "logo.png"]);
    assert_eq!(bench.names(), ["film", "logo.png"]);
    bench.pick(&["logo.png"]);
    assert_eq!(
        bench.chooser.persistence(),
        ("logo.png: Kept with Projects".into(), "inherited")
    );
    bench
        .act(Act::Go("/home/ana/Scratch".into()))
        .contents(&["frame.png"]);
    assert_eq!(bench.names(), ["frame.png"]);
    // Outside the home folder, the profile has no say.
    bench.act(Act::Go("/usr".into())).contents(&["share"]);
    assert_eq!(bench.names(), ["share"]);
    assert_eq!(bench.chooser.persistence(), (String::new(), ""));
}

#[test]
fn opening_a_file_ends_the_dialog() {
    let mut bench = Bench::new(open());
    assert_eq!(
        (bench.chooser.title(), bench.chooser.accept_label()),
        ("Open a file", "Open")
    );
    assert!(!bench.chooser.can_accept());
    bench
        .act(Act::Accept)
        .contents(HOME_FILES)
        .pick(&["Projects"])
        .act(Act::Accept);
    assert_eq!(
        bench.chooser.folder().to_str(),
        Some("/home/ana/Projects"),
        "a folder is something to look into"
    );
    bench.contents(&["logo.png", "budget.ods"]);
    bench.act(Act::Open(bench.chooser.row_of("logo.png").unwrap()));
    assert_eq!(bench.files(), ["/home/ana/Projects/logo.png"]);
    assert_eq!(
        bench.answer.as_ref().unwrap().1,
        Some("/home/ana/Projects".into()),
        "for the next time"
    );
    assert!(
        bench.open.is_empty(),
        "nothing goes on after the answer: {:?}",
        bench.open
    );
    bench.act(Act::Cancel);
}

#[test]
fn several_files_only_if_the_app_takes_them() {
    let mut bench = Bench::new(open());
    bench
        .contents(&["a.png", "b.png", "sub"])
        .pick(&["a.png", "b.png"])
        .act(Act::Accept);
    assert_eq!(bench.files(), ["/home/ana/b.png"]);
    let mut bench = Bench::new(request(Purpose::Open {
        multiple: true,
        folders: false,
    }));
    bench
        .contents(&["b.png", "a.png", "sub"])
        .pick(&["b.png", "sub", "a.png"])
        .act(Act::Accept);
    assert_eq!(
        bench.files(),
        ["/home/ana/a.png", "/home/ana/b.png"],
        "in the order of the list, without folders"
    );
}

#[test]
fn choosing_a_folder_shows_only_folders() {
    let mut bench = Bench::new(request(Purpose::Open {
        multiple: false,
        folders: true,
    }));
    bench.contents(HOME_FILES).pick(&["Builds"]);
    assert!(!bench.names().contains(&"shopping.txt".into()));
    bench.act(Act::Accept);
    assert_eq!(bench.files(), ["/home/ana/Builds"]);
    // Without a selection it is the folder that is open.
    let mut bench = Bench::new(request(Purpose::Open {
        multiple: false,
        folders: true,
    }));
    assert!(
        !bench.chooser.can_accept(),
        "nobody knows yet whether it is there"
    );
    bench.contents(&[]).act(Act::Accept);
    assert_eq!(bench.files(), ["/home/ana"]);
}

#[test]
fn the_app_says_which_files_it_can_open() {
    let mut request = open();
    let filter = |name: &str, glob: &str| Filter {
        name: name.into(),
        patterns: vec![Pattern::Glob(glob.into())],
    };
    request.filters = vec![
        filter("Pictures", "*.[pP][nN][gG]"),
        filter("Text", "*.txt"),
    ];
    request.filter = Some(7);
    let mut bench = Bench::new(request);
    bench.contents(&["a.png", "B.PNG", "c.txt", "folder"]);
    assert_eq!(
        bench.names(),
        ["folder", "a.png", "B.PNG"],
        "a filter that doesn't exist is the first one"
    );
    bench.pick(&["a.png"]).act(Act::Filter(Some(1)));
    assert_eq!(bench.names(), ["folder", "c.txt"]);
    assert!(
        !bench.chooser.can_accept(),
        "what isn't shown isn't selected"
    );
    bench.act(Act::Filter(Some(9))).act(Act::Filter(None));
    assert_eq!(bench.names().len(), 4);
}

#[test]
fn saving_asks_before_it_replaces() {
    let mut bench = Bench::new(save("harbor.jpg"));
    assert_eq!(bench.chooser.folder().to_str(), Some("/home/ana/Documents"));
    assert_eq!(&bench.chooser.name()[..bench.chooser.name_stem()], "harbor");
    bench.contents(&["harbor.jpg"]).rules();
    assert_eq!(
        bench.chooser.persistence(),
        ("harbor.jpg: Kept with Documents".into(), "inherited")
    );
    bench.act(Act::Accept);
    assert!(!bench.chooser.can_accept(), "one look at a time");
    bench.found(Found::File);
    assert_eq!(
        bench.chooser.question(),
        Some(&Question::Replace("/home/ana/Documents/harbor.jpg".into()))
    );
    bench.act(Act::No);
    assert!(bench.answer.is_none());
    bench.act(Act::Accept).found(Found::File).act(Act::Yes);
    assert_eq!(bench.files(), ["/home/ana/Documents/harbor.jpg"]);
}

#[test]
fn a_new_name_makes_the_old_look_worthless() {
    let mut bench = Bench::new(save("a.txt"));
    bench.contents(&[]).act(Act::Accept);
    let late = bench.ticket(|ask| matches!(ask, Ask::LookAt(_)));
    bench
        .act(Act::Name("b.txt".into()))
        .hear(News::Found(late, Ok(Found::Nothing)));
    assert!(bench.answer.is_none());
    bench.act(Act::Accept).found(Found::Nothing);
    assert_eq!(bench.files(), ["/home/ana/Documents/b.txt"]);
}

#[test]
fn saving_where_it_goes_away_says_so() {
    let mut bench = Bench::new(save("a.txt"));
    bench
        .contents(&[])
        .rules()
        .act(Act::Go("/home/ana/Scratch".into()))
        .contents(&[]);
    assert_eq!(
        bench.chooser.persistence(),
        (
            "a.txt is temporary. It will be erased at the next restart.".into(),
            "temporary"
        )
    );
}

#[test]
fn a_typed_way_leads_there() {
    let mut bench = Bench::new(save("report.pdf"));
    bench
        .contents(&[])
        .act(Act::Name("~/Projects/film/cut.mp4".into()))
        .act(Act::Accept)
        .found(Found::Nothing);
    assert_eq!(bench.files(), ["/home/ana/Projects/film/cut.mp4"]);

    let mut bench = Bench::new(save("report.pdf"));
    bench
        .contents(&[])
        .act(Act::Name("~/Projects/".into()))
        .act(Act::Accept)
        .found(Found::Folder);
    assert_eq!(bench.chooser.folder().to_str(), Some("/home/ana/Projects"));
    assert_eq!(
        bench.chooser.name(),
        "report.pdf",
        "the suggestion still counts"
    );
    for (name, found, notice) in [
        ("~/x/a", Found::NoFolder, "There is no folder x."),
        ("/etc/a", Found::Closed, "You can't save anything in etc."),
    ] {
        bench
            .act(Act::Name(name.into()))
            .act(Act::Accept)
            .found(found);
        assert_eq!(bench.chooser.notice(), Some(notice));
    }
}

#[test]
fn a_file_can_be_opened_by_its_name() {
    let mut bench = Bench::new(open());
    bench.contents(HOME_FILES).pick(&["shopping.txt"]);
    assert_eq!(bench.chooser.name(), "shopping.txt");
    bench
        .act(Act::Name("~/Projects/nothing.txt".into()))
        .act(Act::Accept)
        .found(Found::Nothing);
    assert_eq!(
        bench.chooser.notice(),
        Some("There is no nothing.txt in Projects.")
    );
    bench
        .act(Act::Name("~/Projects".into()))
        .act(Act::Accept)
        .found(Found::Folder);
    assert_eq!(bench.chooser.folder().to_str(), Some("/home/ana/Projects"));
    bench
        .contents(&["shots.toml"])
        .act(Act::Name("shots.toml".into()))
        .act(Act::Accept)
        .found(Found::File);
    assert_eq!(bench.files(), ["/home/ana/Projects/shots.toml"]);
}

#[test]
fn names_that_can_not_be() {
    let mut bench = Bench::new(save("../../.ssh/authorized_keys"));
    assert_eq!(
        bench.chooser.name(),
        "authorized_keys",
        "an app can't suggest a way out of the folder"
    );
    bench.contents(&[]);
    let long = "x".repeat(256);
    for name in ["", "  ", "../up.txt", "a/../../b", "a\nb", long.as_str()] {
        bench.act(Act::Name(name.into())).act(Act::Accept);
        assert!(!bench.chooser.can_accept(), "{name:?}");
        assert_eq!(
            bench.chooser.problem().is_none(),
            name.trim().is_empty(),
            "{name:?}"
        );
    }
    assert!(bench.answer.is_none());
}

#[test]
fn several_files_go_into_one_folder() {
    let names = ["a.png", "../b.png"].map(OsString::from).to_vec();
    let mut bench = Bench::new(request(Purpose::SaveAll { names }));
    bench.contents(&["Old"]).rules();
    assert_eq!(
        bench.chooser.persistence(),
        ("2 files: Kept with Documents".into(), "inherited")
    );
    bench.act(Act::Accept);
    let (ticket, ask) = bench.open.last().cloned().unwrap();
    let folder = PathBuf::from("/home/ana/Documents");
    assert_eq!(
        ask,
        Ask::FreePaths {
            folder: folder.clone(),
            names: ["a.png", "b.png"].map(OsString::from).to_vec()
        }
    );
    bench.done(ticket);
    bench.hear(News::FreePaths(
        ticket,
        Ok(vec![folder.join("a 2.png"), folder.join("b.png")]),
    ));
    assert_eq!(
        bench.files(),
        ["/home/ana/Documents/a 2.png", "/home/ana/Documents/b.png"]
    );
}

#[test]
fn it_begins_where_the_app_was_last_or_somewhere_that_exists() {
    let before = Before {
        folder: Some("/home/ana/Gone".into()),
        ..Before::default()
    };
    let mut request = open();
    request.folder = Some("/home/ana/Also gone".into());
    let mut bench = Bench::after(request, &before);
    assert_eq!(bench.chooser.folder().to_str(), Some("/home/ana/Also gone"));
    bench.refused(Why::Gone);
    assert_eq!(bench.chooser.folder().to_str(), Some("/home/ana/Gone"));
    bench.refused(Why::Other("you may not open it".into()));
    assert_eq!(bench.chooser.folder().to_str(), Some(HOME));
    assert_eq!(bench.chooser.notice(), None, "it was only a suggestion");
    let mut request = open();
    request.folder = Some("relative/path".into());
    assert_eq!(Bench::new(request).chooser.folder().to_str(), Some(HOME));
}

#[test]
fn a_folder_that_vanishes_leads_to_the_one_around_it() {
    let mut bench = Bench::new(open());
    bench
        .contents(HOME_FILES)
        .act(Act::Go("/home/ana/Renders/night".into()))
        .refused(Why::Gone);
    assert_eq!(bench.chooser.folder().to_str(), Some("/home/ana/Renders"));
    assert_eq!(bench.chooser.notice(), Some("night isn't there any more."));
    // One that can't be opened stays, and says why.
    bench
        .contents(&[])
        .act(Act::Go("/root".into()))
        .refused(Why::Other("you may not open it".into()));
    assert_eq!(bench.chooser.reading(), Reading::Failed);
    assert_eq!(
        bench.chooser.notice(),
        Some("root can't be opened: you may not open it.")
    );
    bench.act(Act::Back);
    assert_eq!(bench.chooser.folder().to_str(), Some("/home/ana/Renders"));
}

#[test]
fn a_late_answer_about_another_folder_does_nothing() {
    let mut bench = Bench::new(open());
    let late = bench.ticket(|ask| matches!(ask, Ask::Read(_)));
    bench.act(Act::Go("/home/ana/Projects".into()));
    bench.hear(News::Contents(late, Ok(vec![entry("wrong.txt")])));
    assert_eq!(bench.chooser.reading(), Reading::Waiting);
    bench.contents(&["right.txt"]);
    assert_eq!(bench.names(), ["right.txt"]);
}

#[test]
fn what_changes_on_the_disk_shows_and_the_selection_stays() {
    let mut bench = Bench::new(open());
    bench.contents(&["a.txt", "b.txt"]).pick(&["b.txt"]);
    assert_eq!(bench.watched, Some(HOME.into()));
    bench
        .hear(News::Changed(HOME.into()))
        .hear(News::Changed(HOME.into()))
        .hear(News::Changed("/x".into()));
    assert_eq!(
        bench.names(),
        ["a.txt", "b.txt"],
        "nothing flickers meanwhile"
    );
    bench.contents(&["b.txt", "c.txt"]);
    assert_eq!(bench.names(), ["b.txt", "c.txt"]);
    assert_eq!(bench.chooser.selected_rows(), [0]);
    bench.contents(&["c.txt"]);
    assert!(!bench.chooser.can_accept(), "the selected file is gone");
    assert!(
        !bench
            .open
            .iter()
            .any(|(_, ask)| matches!(ask, Ask::Read(_)))
    );
}

#[test]
fn back_and_up_select_where_one_came_from() {
    let mut bench = Bench::new(open());
    bench
        .contents(HOME_FILES)
        .act(Act::Go("/home/ana/Projects".into()))
        .contents(&["film"])
        .act(Act::Up);
    bench.contents(HOME_FILES);
    assert_eq!(
        bench.chooser.selected_rows(),
        [bench.chooser.row_of("Projects").unwrap()]
    );
    bench
        .act(Act::Back)
        .contents(&["film"])
        .act(Act::Back)
        .contents(HOME_FILES);
    assert!(!bench.chooser.can_go_back() && bench.chooser.can_go_forward());
    bench.act(Act::Forward);
    assert_eq!(bench.chooser.folder().to_str(), Some("/home/ana/Projects"));
}

#[test]
fn a_new_folder_opens_once_it_is_made() {
    let mut bench = Bench::new(save("a.txt"));
    bench
        .contents(&[])
        .act(Act::NewFolder)
        .act(Act::FolderName("a/b".into()))
        .act(Act::Yes);
    assert!(matches!(
        bench.chooser.question(),
        Some(Question::NewFolder {
            problem: Some(_),
            ..
        })
    ));
    bench
        .act(Act::FolderName(" Letters ".into()))
        .act(Act::Yes)
        .act(Act::Yes);
    let (ticket, ask) = bench.open.last().cloned().unwrap();
    assert_eq!(
        ask,
        Ask::MakeFolder {
            folder: "/home/ana/Documents".into(),
            name: "Letters".into()
        }
    );
    assert_eq!(
        bench
            .open
            .iter()
            .filter(|(_, ask)| matches!(ask, Ask::MakeFolder { .. }))
            .count(),
        1
    );
    bench.done(ticket);
    bench.hear(News::FolderMade(ticket, Ok(())));
    assert_eq!(
        bench.chooser.folder().to_str(),
        Some("/home/ana/Documents/Letters")
    );
    assert_eq!(bench.chooser.question(), None);
}

#[test]
fn a_part_that_vanishes_leaves_a_window_that_works() {
    let mut bench = Bench::new(save("a.txt"));
    for (ticket, _) in bench.open.clone() {
        bench.done(ticket);
        bench.hear(News::Lost(ticket));
    }
    // Reading was lost, so it began somewhere else.
    bench.contents(&[]).act(Act::Accept);
    let looking = bench.ticket(|ask| matches!(ask, Ask::LookAt(_)));
    bench.hear(News::Lost(looking));
    assert!(bench.chooser.notice().is_some() && bench.chooser.can_accept());
}

#[test]
fn an_app_can_not_fill_the_window_with_its_own_words() {
    let mut request = open();
    request.title = "x\n".repeat(100_000);
    request.accept = Some("_Import everything from this folder right now".into());
    let bench = Bench::new(request);
    assert!(bench.chooser.title().chars().count() <= 81 && !bench.chooser.title().contains('\n'));
    assert_eq!(bench.chooser.accept_label(), "Import everything from t…");
    assert_eq!(bench.chooser.asking, "Firefox");
}

#[test]
fn ten_thousand_files_are_quick() {
    let entries: Vec<Entry> = (0..10_000)
        .map(|n| entry(&format!("file-{n}.txt")))
        .collect();
    let mut bench = Bench::new(open());
    bench.rules();
    let ticket = bench.ticket(|ask| matches!(ask, Ask::Read(_)));
    let start = std::time::Instant::now();
    bench.hear(News::Contents(ticket, Ok(entries)));
    // Far from a limit on purpose: this catches work that grows with the square, not a slow computer.
    assert!(start.elapsed() < std::time::Duration::from_secs(5));
    assert_eq!(bench.chooser.count(), 10_000);
}

#[test]
fn places_and_counts_arrive_when_they_like() {
    let mut bench = Bench::new(open());
    let places = bench.ticket(|ask| matches!(ask, Ask::Places(_)));
    let place = Place {
        title: "Home".into(),
        path: HOME.into(),
        icon: "home",
    };
    bench.hear(News::Places(places, vec![place]));
    assert_eq!(bench.chooser.place(), Some(0));
    bench.contents(&["Projects", "a.txt"]);
    let counts = bench.ticket(|ask| matches!(ask, Ask::Count { .. }));
    bench.hear(News::Counts(
        counts,
        vec![("Projects".into(), 9), ("Gone".into(), 1)],
    ));
    let now = Now::is("2026-12-24T14:05:00+01:00[Europe/Berlin]").unwrap();
    assert_eq!(bench.chooser.row(0, &now).unwrap().size, "9 items");
}

#[test]
fn real_folders_are_read_like_in_files() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    std::fs::write(dir.path().join("a.png"), "x").unwrap();
    let entries = read::read(dir.path(), &Default::default()).unwrap();
    let mut bench = Bench::new(open());
    let ticket = bench.ticket(|ask| matches!(ask, Ask::Read(_)));
    bench.hear(News::Contents(ticket, Ok(entries)));
    assert_eq!(bench.names(), ["sub", "a.png"]);
}

/// What an app calls a file is what the owner reads, and what comes of it.
#[test]
fn a_suggested_name_has_nothing_that_nobody_sees() {
    let mut bench = Bench::new(save("sea\u{202e}gnp.desktop\u{200b}"));
    bench.contents(&[]);
    assert_eq!(bench.chooser.name(), "seagnp.desktop");
    let mut request = request(Purpose::SaveAll {
        names: vec![".envrc".into(), "a\u{202e}b".into()],
    });
    request.room = true;
    let mut bench = Bench::new(request);
    bench.contents(&[]);
    bench.act(Act::Accept);
    let (_, ask) = bench.open.pop().unwrap();
    let Ask::FreePaths { names, .. } = ask else {
        panic!("{ask:?}")
    };
    assert_eq!(names, ["envrc", "ab"]);
}
