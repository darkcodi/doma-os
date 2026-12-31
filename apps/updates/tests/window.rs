//! Doma Update as a window, without a compositor: clicks, keys and pictures.
//!
//! With `DOMA_PICTURES=/some/folder`, every state is drawn into that folder to look at.

use doma_bus::types::{BuildAt, FolderPreview, JobState};
use doma_screens::protocol::Node;
use doma_software::fake::FakeDoma;
use doma_software::service::{Ask, Kind, Services, Told, Trouble};
use doma_toolkit::{Cx, Harness, Sender};
use doma_updates_app::source::Source;
use doma_updates_app::{APP, Msg, Outside, UpdatesApp};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// The services in memory. They answer at once.
#[derive(Clone)]
struct Fake(Arc<Mutex<(FakeDoma, Option<Sender<Msg>>)>>);

impl Fake {
    fn held(&self) -> MutexGuard<'_, (FakeDoma, Option<Sender<Msg>>)> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn doma<T>(&self, change: impl FnOnce(&mut FakeDoma) -> T) -> T {
        let mut held = self.held();
        let (doma, sender) = &mut *held;
        let result = change(doma);
        if let Some(sender) = sender {
            doma.news
                .drain(..)
                .for_each(|told| sender.send(Msg::Told(told)));
        }
        result
    }

    fn tell(&self, told: Told) {
        if let Some(sender) = &self.held().1 {
            sender.send(Msg::Told(told));
        }
    }
}

impl Outside for Fake {
    fn listen(&mut self, cx: &mut Cx<Msg>) {
        self.held().1 = Some(cx.sender());
        self.tell(Told::Ready);
    }

    fn connected(&mut self, _: Services) {}

    fn ask(&mut self, ask: Ask, _: &mut Cx<Msg>) {
        let answer = self.held().0.answer(&ask);
        self.tell(answer);
        self.doma(|_| ());
    }
}

struct Window {
    app: Harness<UpdatesApp>,
    fake: Fake,
}

impl Window {
    fn open(doma: FakeDoma) -> Window {
        Self::with_source(doma, Source::default)
    }

    fn with_source(doma: FakeDoma, source: impl Fn() -> Source + 'static) -> Window {
        let fake = Fake(Arc::new(Mutex::new((doma, None))));
        let outside = fake.clone();
        let mut app = Harness::new(APP, move |start, cx| {
            UpdatesApp::with_source(outside.clone(), source(), start, cx)
        });
        app.wait();
        Window { app, fake }
    }

    fn picture(&mut self, name: &str) {
        self.app.wait();
        let window = self.app.active_window().to_string();
        assert!(
            self.app.repaint(&window).1 <= 2,
            "{name}: something changed and wasn't drawn"
        );
        for (scale, end) in [(1.5, "-150"), (1.0, "")] {
            // Also looks for mistakes in the layout.
            self.app.set_scale(scale);
            if let Some(folder) = std::env::var_os("DOMA_PICTURES") {
                let path = std::path::Path::new(&folder).join(format!("updates-{name}{end}.png"));
                self.app.save_picture(path).expect("a picture");
            }
        }
    }

    fn click(&mut self, id: &str) {
        self.app.click(id);
        self.app.wait();
    }

    fn finish(&mut self, job: &str, state: JobState, error: Option<&str>) {
        self.fake.doma(|doma| doma.finish(job, state, error));
        self.app.wait();
    }

    fn title(&self) -> String {
        self.app.node("updates.title").name
    }

    fn progress(&mut self, job: &str, percent: u8, text: &str) {
        self.fake.doma(|doma| doma.progress(job, percent, text));
        self.app.wait();
    }

    fn asked(&self, is_it: impl Fn(&Ask) -> bool) -> usize {
        self.fake
            .doma(|doma| doma.asked.iter().filter(|asked| is_it(asked)).count())
    }
}

/// The control that has the keyboard.
fn focused(node: &Node) -> Option<String> {
    match node.focused && !node.id.is_empty() {
        true => Some(node.id.clone()),
        false => node.children.iter().find_map(focused),
    }
}

fn installs(ask: &Ask) -> bool {
    matches!(ask, Ask::Install(_))
}

#[test]
fn an_update_goes_in_with_one_click() {
    let mut window = Window::open(FakeDoma::new());
    window.picture("ready");
    assert_eq!(window.title(), "10 updates are ready");
    window.click("updates.install");
    window.progress("job-1", 40, "Downloading, 52 MB of 130 MB");
    assert_eq!(window.title(), "Downloading updates");
    assert_eq!(
        window.app.node("updates.progress").value.as_deref(),
        Some("40 %")
    );
    window.picture("downloading");
    window.finish("job-1", JobState::Done, None);
    assert!(window.app.node("updates.stop").disabled);
    window.picture("switching");
    window.finish("job-2", JobState::Done, None);
    assert_eq!(window.title(), "The updates are installed");
    window.picture("done");
    window.click("updates.close");
    assert!(window.app.has_quit());
}

#[test]
fn everything_works_from_the_keyboard() {
    let mut window = Window::open(FakeDoma::new());
    window.app.press("Return");
    window.app.wait();
    assert_eq!(window.asked(installs), 1);
    window.progress("job-1", 40, "Downloading, 52 MB of 130 MB");
    // Whoever presses Escape or Return means something else than Stop.
    window.app.press("Return");
    window.app.wait();
    assert_eq!(window.asked(|ask| matches!(ask, Ask::Cancel(_))), 0);

    let mut doma = FakeDoma::new();
    doma.needs_restart = true;
    let mut window = Window::open(doma);
    let mut reached = Vec::new();
    for _ in 0..12 {
        reached.extend(focused(&window.app.tree()));
        window.app.press("Tab");
    }
    for id in [
        "updates.install",
        "updates.check",
        "updates.origin",
        "updates.news",
        "updates.details",
    ] {
        assert!(
            reached.iter().any(|reached| reached == id),
            "{id}: {reached:?}"
        );
    }
    window.click("updates.install");
    window.finish("job-1", JobState::Done, None);
    window.finish("job-2", JobState::Done, None);
    window.picture("restart");
    window.app.press("Return");
    window.app.wait();
    assert_eq!(window.asked(|ask| *ask == Ask::Leave("restart".into())), 1);
    window.app.press("Escape");
    window.app.wait();
    assert!(window.app.has_quit(), "later");
}

#[test]
fn profile_preferences_fold_the_details_without_losing_the_selected_update() {
    use serde_json::json;

    let mut window = Window::open(FakeDoma::new());
    window.click("updates.details");
    window.click("updates.item.firefox");
    assert_eq!(window.app.preferences(), json!({"details": true}));
    let mut saved = window.app.saved();
    assert!(saved["app"].get("details").is_none());
    assert_eq!(saved["app"]["selected"], "firefox");
    saved["app"]["details"] = json!(false);
    window.app.restart_with(saved);
    window.app.wait();
    assert!(window.app.node("updates.item.firefox").selected);
    window.app.set_preferences(json!({}));
    assert!(!window.app.has("updates.list"));
    window.app.set_preferences(json!({"details": true}));
    assert!(window.app.node("updates.item.firefox").selected);
    window.click("updates.details");
    assert_eq!(window.app.preferences(), json!({"details": false}));
}

#[test]
fn the_details_scroll_in_the_same_window() {
    let mut doma = FakeDoma::new();
    doma.updates.list[1].title = "Something with a name that is much too long for its line".into();
    doma.updates.list[1].to = "2026.12.24-1-gdeadbeef-unstable".into();
    doma.updates.list[2].download = Some(130_000_000);
    let mut window = Window::open(doma);
    assert!(!window.app.has("updates.item.firefox"));
    let low = window.app.size_of("updates").1;
    window.click("updates.details");
    assert_eq!(window.app.size_of("updates").1, low);
    window.picture("details");
    window.click("updates.item.firefox");
    window.app.press("End");
    window.app.wait();
    assert!(window.app.has("updates.item.ffmpeg"), "the last one");
    window.picture("details-end");
    window.click("updates.history");
    assert_eq!(window.asked(|ask| *ask == Ask::Open("history".into())), 1);
    // It is how somebody likes it.
    window.app.restart();
    window.app.wait();
    assert!(window.app.node("updates.item.ffmpeg").selected);
    window.click("updates.details");
    assert_eq!(window.app.size_of("updates").1, low);
}

#[test]
fn looking_and_every_trouble_have_words() {
    let mut doma = FakeDoma::new();
    doma.updates.checked = Some("2026-12-21T18:20:00Z".into());
    let mut window = Window::open(doma);
    window.progress("job-1", 50, "Looking for new versions");
    window.picture("looking");
    let fail = |window: &mut Window, job: &str, code: &str, text: &str| {
        let code = Some(code.to_owned());
        window
            .fake
            .doma(|doma| doma.jobs.get_mut(job).unwrap().code = code);
        window.finish(job, JobState::Failed, Some(text));
    };
    fail(
        &mut window,
        "job-1",
        "not-reachable",
        "github.com doesn't answer.",
    );
    assert_eq!(window.title(), "There is no network");
    window.picture("offline");
    window.click("updates.look-again");
    window.fake.doma(|doma| doma.updates.list.clear());
    window.finish("job-2", JobState::Done, None);
    assert_eq!(window.title(), "Doma is up to date");
    window.picture("nothing");

    let troubles = [
        ("not-reachable", "broke-off"),
        ("disk-full", "full"),
        ("not-together", "not-together"),
        ("failed", "failed"),
    ];
    for (code, picture) in troubles {
        let mut window = Window::open(FakeDoma::new());
        window.click("updates.install");
        let long = "The new Krita doesn't start: error: builder for krita-5.3.0.drv failed with exit code 2; \
                    last 25 log lines: error: builder for krita-5.3.0.drv failed with exit code 2";
        fail(&mut window, "job-1", code, &long.repeat(3));
        window.picture(picture);
        window.click("updates.retry");
        assert_eq!(window.asked(installs), 2);
    }

    let mut doma = FakeDoma::new();
    doma.updates.compiles = true;
    let mut window = Window::open(doma);
    window.picture("unfinished");
    window.click("updates.compile");
    assert_eq!(window.asked(installs), 1);

    let mut window = Window::open(FakeDoma::new());
    window.fake.tell(Told::Gone(Trouble::new(
        Kind::Gone,
        "Doma's profile service has stopped. It starts again by itself.",
    )));
    window.app.wait();
    window.picture("gone");
    window.click("updates.try-again");
    assert!(window.app.has("updates.install"));
}

#[test]
fn what_else_takes_effect_is_said_before_the_click() {
    let mut doma = FakeDoma::new();
    doma.answer(&Ask::Apply(vec![doma_profile::Change::AddApp {
        app: "steam".into(),
        computers: doma_profile::Computers::All,
    }]));
    doma.updates.restart = Some("It needs a restart, because the kernel is new.".into());
    doma.updates.download = None;
    doma.updates.at_least = Some(168_000_000);
    if let Some(news) = &mut doma.updates.news {
        news.version = None;
        news.more = Some(12);
        news.lines = vec!["Say of a fingerprint reader without a driver that nothing is broken, and call Validity by its short name".into(); 5];
    }
    let mut window = Window::open(doma);
    window.picture("most-words");
    assert_eq!(
        window.app.node("updates.under.3").name,
        "Your other changes take effect with it: Steam installed."
    );
}

#[test]
fn questions_come_in_a_window_of_their_own() {
    let mut window = Window::open(FakeDoma::new());
    window.fake.doma(|doma| doma.visit("Firefox and printing"));
    window.app.wait();
    window.click("updates.install");
    window.picture("visit");
    window.click("alert.keep-this-version");
    assert_eq!(window.asked(|ask| *ask == Ask::KeepVersion), 1);
    assert_eq!(window.asked(installs), 1);

    let mut doma = FakeDoma::new();
    doma.needs_restart = true;
    doma.at_risk = vec!["~/Scratch".into()];
    let mut window = Window::open(doma);
    window.click("updates.install");
    window.finish("job-1", JobState::Done, None);
    window.finish("job-2", JobState::Done, None);
    window.click("updates.restart");
    window.picture("at-risk");
    // Return doesn't erase anything.
    window.app.press("Return");
    window.app.wait();
    assert_eq!(window.asked(|ask| matches!(ask, Ask::Leave(_))), 0);
    window.click("updates.restart");
    window.click("alert.restart");
    assert_eq!(window.asked(|ask| *ask == Ask::Leave("restart".into())), 1);
}

#[test]
fn compiling_doma_shows_packages_only_while_they_are_being_built() {
    let mut window = Window::open(FakeDoma::new());
    window.click("updates.install");
    window.fake.doma(|doma| {
        let job = doma.jobs.get_mut("job-1").unwrap();
        job.percent = None;
        job.text = "Compiling Doma. Building doma-explorer".into();
        doma.news.push(Told::JobChanged(Box::new(job.clone())));
    });
    window.app.wait();
    assert!(!window.app.has("updates.progress"));
    assert_eq!(
        window.app.node("updates.under").name,
        "Building doma-explorer"
    );
    window.progress(
        "job-1",
        60,
        "Compiling Doma. 18 of 30 packages built. Building doma-explorer and 2 more",
    );
    assert_eq!(window.title(), "Building Doma");
    assert_eq!(
        window.app.node("updates.progress").value.as_deref(),
        Some("60 %")
    );
    assert_eq!(
        window.app.node("updates.under").name,
        "18 of 30 packages built"
    );
    assert_eq!(
        window.app.node("updates.under.1").name,
        "Building doma-explorer and 2 more"
    );
    window.picture("compiling");
    window.progress("job-1", 40, "Downloading, 52 MB of 130 MB");
    assert_eq!(window.title(), "Downloading updates");
    assert_eq!(
        window.app.node("updates.progress").value.as_deref(),
        Some("40 %")
    );
    window.progress("job-1", 10, "Starting Firefox");
    assert_eq!(window.title(), "Installing the updates");
    assert_eq!(window.app.node("updates.under").name, "Starting Firefox");
}

#[test]
fn downloads_show_received_bytes_and_packages_with_or_without_a_total() {
    let mut window = Window::open(FakeDoma::new());
    window.click("updates.install");
    window.fake.doma(|doma| {
        let job = doma.jobs.get_mut("job-1").unwrap();
        job.percent = None;
        job.text = "Downloading, 52 MB downloaded. Downloading doma-explorer and 2 more".into();
        doma.news.push(Told::JobChanged(Box::new(job.clone())));
    });
    window.app.wait();
    assert!(!window.app.has("updates.progress"));
    assert_eq!(window.app.node("updates.under").name, "52 MB downloaded");
    assert_eq!(
        window.app.node("updates.under.1").name,
        "Downloading doma-explorer and 2 more"
    );
    window.picture("receiving");
    window.progress(
        "job-1",
        40,
        "Downloading, 52 MB of 130 MB. Downloading doma-explorer and 2 more",
    );
    assert_eq!(window.title(), "Downloading updates");
    assert_eq!(
        window.app.node("updates.progress").value.as_deref(),
        Some("40 %")
    );
    assert_eq!(window.app.node("updates.under").name, "52 MB of 130 MB");
    assert_eq!(
        window.app.node("updates.under.1").name,
        "Downloading doma-explorer and 2 more"
    );
    window.picture("receiving-known");
}

fn folder_window(preview: FolderPreview) -> Window {
    let mut doma = FakeDoma::new();
    doma.setup.build = "/home/mira/Projects/doma-os".into();
    doma.updates.from_folder = true;
    doma.updates.list.retain(|item| item.name == "doma");
    let folder = doma.setup.build.clone();
    Window::with_source(doma, move || {
        Source::with_preview(folder.clone(), preview.clone())
    })
}

#[test]
fn the_folder_and_its_changes_stay_visible_during_an_update() {
    let mut window = folder_window(FolderPreview {
        current: Some("5ec3c54e1234".into()),
        latest: Some("1d81dfff4321".into()),
        behind: Some(3),
        commits: [
            (
                "1d81dfff",
                "Pin the activation helper with Steam setup support",
            ),
            (
                "dc4227e8",
                "Allow the pinned Steam layouts and launcher links during Folder assembly",
            ),
            ("a541e640", "Pin the checked Folder update fixes for main"),
        ]
        .into_iter()
        .map(|(commit, title)| BuildAt {
            commit: commit.into(),
            title: title.into(),
            ..BuildAt::default()
        })
        .collect(),
        file_count: 2,
        files: vec!["nix/archives.json".into(), "nix/modules/steam.nix".into()],
        server: Some("This computer".into()),
        ..FolderPreview::default()
    });
    assert_eq!(window.app.node("updates.current").name, "5ec3c54e");
    assert_eq!(window.app.node("updates.latest").name, "1d81dfff");
    assert_eq!(window.app.node("updates.behind").name, "3 commits behind");
    assert!(window.app.has("updates.commit.2"));
    assert!(!window.app.has("updates.news"));
    window.picture("folder");
    window.click("updates.details");
    assert!(window.app.has("updates.item.doma"));
    assert_eq!(window.app.node("updates.file.0").name, "nix/archives.json");
    window.picture("folder-files");
    window.click("updates.details");
    window.click("updates.install");
    window.progress(
        "job-1",
        40,
        "Downloading, 52 MB of 130 MB. Downloading doma-explorer and 2 more",
    );
    assert!(window.app.node("updates.origin").disabled);
    assert!(window.app.node("updates.check").disabled);
    assert!(window.app.has("updates.commit.2"));
    window.picture("folder-download");
    window.progress(
        "job-1",
        60,
        "Compiling Doma. 18 of 30 packages built. Building doma-explorer and 2 more",
    );
    assert_eq!(window.title(), "Building Doma");
    assert_eq!(
        window.app.node("updates.under").name,
        "18 of 30 packages built"
    );
    assert!(
        window
            .app
            .node("updates.location")
            .name
            .contains("This computer")
    );
    window.picture("folder-build");
    window.app.resize("updates", 510.0, 380.0);
    window.picture("folder-narrow");
    window.click("updates.close");
    assert!(window.app.has_quit());
    assert_eq!(window.asked(|ask| matches!(ask, Ask::Cancel(_))), 0);
}

#[test]
fn missing_history_shows_files_and_never_invents_a_commit_count() {
    let mut window = folder_window(FolderPreview {
        latest: Some("1d81dfff".into()),
        edits: Some(true),
        files: vec!["apps/updates/src/app.rs".into()],
        file_count: 1,
        ..FolderPreview::default()
    });
    assert_eq!(window.app.node("updates.current").name, "Unknown");
    assert_eq!(window.app.node("updates.behind").name, "Count unavailable");
    assert_eq!(
        window.app.node("updates.file.0").name,
        "apps/updates/src/app.rs"
    );
    window.picture("folder-without-history");
}

#[test]
fn choosing_a_source_and_cancelling_never_opens_system_properties() {
    let mut window = Window::open(FakeDoma::new());
    window.click("updates.origin");
    window.click("updates.origin.folder");
    assert!(window.app.has("updates.folder"));
    assert!(!window.app.has("updates.install"));
    assert_eq!(window.app.active_window(), "updates");
    window.picture("choose-folder");
    window.click("updates.source.cancel");
    assert!(window.app.has("updates.install"));
    assert_eq!(
        window.asked(|ask| matches!(ask, Ask::Open(_) | Ask::OpenAt(..) | Ask::Apply(_))),
        0
    );
}
