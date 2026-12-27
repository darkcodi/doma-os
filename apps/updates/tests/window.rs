//! Doma Update as a window, without a compositor: clicks, keys and pictures.
//!
//! With `DOMA_PICTURES=/some/folder`, every state is drawn into that folder to look at.

use doma_bus::types::{JobState, PendingState};
use doma_software::fake::FakeDoma;
use doma_software::service::{Ask, Kind, Services, Told, Trouble};
use doma_toolkit::{Cx, Harness, Sender};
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
        let fake = Fake(Arc::new(Mutex::new((doma, None))));
        let outside = fake.clone();
        let mut app = Harness::new(APP, move |start, cx| {
            UpdatesApp::with(outside.clone(), start, cx)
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
        if let Some(folder) = std::env::var_os("DOMA_PICTURES") {
            let path = std::path::Path::new(&folder).join(format!("updates-{name}.png"));
            self.app.save_picture(path).expect("a picture");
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

    fn asked(&self, ask: &Ask) -> usize {
        self.fake
            .doma(|doma| doma.asked.iter().filter(|asked| *asked == ask).count())
    }
}

#[test]
fn an_update_goes_in_by_clicking() {
    let mut window = Window::open(FakeDoma::new());
    window.picture("start");
    assert_eq!(window.title(), "2 security fixes and 8 new versions");
    assert_eq!(
        window.app.node("updates.item.firefox").value.as_deref(),
        Some("149.0.2")
    );
    let tick = window.app.node("updates.tick.firefox");
    assert!(tick.checked == Some(true) && tick.disabled, "{tick:?}");
    window.click("updates.item.firefox");
    assert!(
        window
            .app
            .node("updates.note")
            .name
            .starts_with("Closes a hole")
    );
    window.picture("note");

    window.click("updates.install");
    window.finish("job-1", JobState::Done, None);
    window
        .fake
        .doma(|doma| doma.progress("job-2", 55, "Building"));
    window.app.wait();
    assert_eq!(window.title(), "Building and testing");
    assert_eq!(
        window.app.node("updates.progress").value.as_deref(),
        Some("55 %")
    );
    assert!(window.app.node("updates.install").disabled);
    window.picture("building");
    window.finish("job-2", JobState::Done, None);
    window.picture("built");
    window.click("updates.activate");
    window.finish("job-3", JobState::Done, None);
    assert_eq!(window.title(), "Everything is up to date");
    window.picture("done");
}

#[test]
fn a_restart_is_announced_before_the_click() {
    let mut window = Window::open(FakeDoma::new());
    // What the selected line says comes after it.
    window.click("updates.item.firefox");
    window.click("updates.install");
    window.finish("job-1", JobState::Done, None);
    let why = "It needs a restart, because the kernel is new.";
    window
        .fake
        .doma(|doma| doma.status.restart = Some(why.into()));
    window.finish("job-2", JobState::Done, None);
    assert_eq!(window.title(), "Ready to activate");
    let note = window.app.node("updates.note").name;
    assert!(note.starts_with(&format!("{why} Closes")), "{note}");
    window.picture("needs-restart");

    window.fake.doma(|doma| {
        doma.status.pending[0].state = PendingState::NeedsRestart;
        doma.status.restart = None;
    });
    window.fake.tell(Told::Changed);
    window.app.wait();
    assert_eq!(window.title(), "Almost done");
    let note = window.app.node("updates.note").name;
    let finishes = "Ready. The next restart finishes it. Closes";
    assert!(note.starts_with(finishes), "{note}");
    window.picture("waits");
}

#[test]
fn everything_works_from_the_keyboard() {
    let mut window = Window::open(FakeDoma::new());
    window.app.press("Return");
    window.app.wait();
    assert_eq!(window.asked(&Ask::Update), 1);

    let mut window = Window::open(FakeDoma::new());
    window.app.press("Tab");
    window.app.press("space");
    window.app.wait();
    assert_eq!(
        window.asked(&Ask::LookForUpdates),
        1,
        "the first control is Check now"
    );
}

#[test]
fn checking_and_failing_have_words() {
    let mut window = Window::open(FakeDoma::new());
    window.click("updates.check");
    assert_eq!(window.app.node("updates.under").name, "Checking");
    window.picture("checking");
    window.finish(
        "job-1",
        JobState::Failed,
        Some("There is no network. Connect and check again."),
    );
    window.picture("offline");
    window.click("updates.history");
    assert_eq!(window.asked(&Ask::Open("history".into())), 1);

    window.click("updates.install");
    window.finish("job-2", JobState::Done, None);
    window.finish(
        "job-3",
        JobState::Failed,
        Some("Graphics 26.3.2 doesn't start on this computer. Nothing has changed."),
    );
    window.picture("failed");
    assert!(window.app.has("updates.undo") && window.app.has("updates.retry"));

    window.fake.tell(Told::Gone(Trouble::new(
        Kind::Gone,
        "Doma's profile service has stopped. It starts again by itself.",
    )));
    window.app.wait();
    window.picture("gone");
    window.click("updates.try-again");
    assert!(!window.app.has("updates.service"));
}

#[test]
fn a_visit_asks_first() {
    let mut window = Window::open(FakeDoma::new());
    window.fake.doma(|doma| doma.visit("Firefox and printing"));
    window.app.wait();
    window.click("updates.install");
    window.picture("visit");
    window.click("alert.keep-this-version");
    assert_eq!(
        (window.asked(&Ask::KeepVersion), window.asked(&Ask::Update)),
        (1, 1)
    );
}

#[test]
fn long_names_and_small_windows_look_right() {
    let mut doma = FakeDoma::new();
    doma.updates.list[1].title =
        "Something with a name that is much too long for its column".into();
    doma.updates.list[1].to = "2026.12.24-1-gdeadbeef-unstable".into();
    let mut window = Window::open(doma);
    window.app.resize("updates", 440.0, 300.0);
    window.picture("small");
}

#[test]
fn a_doma_that_would_be_compiled_says_so() {
    let mut doma = FakeDoma::new();
    doma.updates.compiles = true;
    let mut window = Window::open(doma);
    let note = window.app.node("updates.note").name;
    assert!(note.ends_with("which takes long."), "{note}");
    assert!(!window.app.node("updates.install").disabled);
    window.picture("compiles");
}

#[test]
fn an_update_on_its_way_has_a_button_that_stops_it() {
    let mut doma = FakeDoma::new();
    doma.updates.download = Some(130_000_000);
    let mut window = Window::open(doma);
    window.picture("size");
    assert!(!window.app.has("updates.stop"));
    window.click("updates.install");
    window
        .fake
        .doma(|doma| doma.progress("job-1", 40, "Downloading, 52 MB of 130 MB"));
    window.app.wait();
    window.picture("getting");
    assert!(!window.app.node("updates.stop").disabled);
    // Somebody who presses Escape means something else.
    window.app.press("Escape");
    assert!(window.app.has("updates.stop"));
    window.click("updates.stop");
    assert!(!window.app.has("updates.stop"));
    assert!(!window.app.node("updates.install").disabled);
}

#[test]
fn a_long_reason_has_room() {
    let mut doma = FakeDoma::new();
    let why = "error: builder for krita-5.3.0.drv failed with exit code 2;\n  last 25 log lines:\n";
    doma.updates.trouble = Some(why.repeat(9));
    let mut window = Window::open(doma);
    let note = window.app.node("updates.note").name;
    assert!(
        note.contains("on this computer. error: builder for krita")
            && note.ends_with("Update tries it again."),
        "{note}"
    );
    assert!(!window.app.node("updates.install").disabled);
    window.picture("not-together");
}
