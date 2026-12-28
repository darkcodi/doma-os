//! The page Displays against a compositor on a real socket, whose seconds pass when the test says so.

use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use doma_desktop::{
    Done, Mode, Refusal, Screen, Server, ServerEvent, ToCompositor, ToProgram, Topic, code,
};
use doma_profile::{Display, Projection};
use tempfile::TempDir;

use super::system::Computer;
use crate::pages::devices::displays::{Ask, Displays, PROJECTION};
use crate::pages::devices::displays_page::DisplaysPage;
use crate::testing::{Bench, Fake};

pub struct Desktop {
    folder: TempDir,
    state: Mutex<State>,
}

struct State {
    listener: UnixListener,
    server: Server,
    watchers: Vec<doma_desktop::ProgramId>,
    displays: Vec<Display>,
    before: Option<Vec<Display>>,
    left: u32,
    refuse: Option<&'static str>,
    projection: Option<Projection>,
    was: Option<Projection>,
}

fn display(name: &str, x: i32, y: i32, width: u32, height: u32) -> Display {
    Display {
        main: false,
        name: name.into(),
        on: true,
        x,
        y,
        width,
        height,
        refresh: 60_000,
        scale: 1.0,
        rotation: 0,
    }
}

impl Desktop {
    fn start() -> Arc<Desktop> {
        let folder = tempfile::tempdir().expect("a temporary folder");
        let listener = UnixListener::bind(folder.path().join("desktop.sock")).expect("a socket");
        listener
            .set_nonblocking(true)
            .expect("a socket that never waits");
        Arc::new(Desktop {
            folder,
            state: Mutex::new(State {
                listener,
                server: Server::new().expect("a server"),
                watchers: Vec::new(),
                displays: vec![
                    display("Studio 27 001", 0, 0, 2560, 1440),
                    display("Side 24 002", 2560, 140, 1920, 1200),
                ],
                before: None,
                left: 0,
                refuse: None,
                projection: None,
                was: None,
            }),
        })
    }

    pub fn socket(&self) -> PathBuf {
        self.folder.path().join("desktop.sock")
    }

    fn with<T>(&self, run: impl FnOnce(&mut State) -> T) -> T {
        run(&mut self.state.lock().expect("no test panicked with it"))
    }

    /// Does everything that programs have asked for. Returns whether there was anything.
    fn work(&self) -> bool {
        self.with(|state| {
            let mut worked = false;
            while let Ok((stream, _)) = state.listener.accept() {
                state.server.add(stream).expect("a program");
                worked = true;
            }
            for event in state.server.dispatch() {
                worked = true;
                let ServerEvent::Line(id, line) = event else {
                    continue;
                };
                match line {
                    ToCompositor::Watch { what } => {
                        assert_eq!(what, [Topic::Displays]);
                        state.watchers.push(id);
                        state.announce();
                    }
                    ToCompositor::TryDisplays {
                        request,
                        displays,
                        seconds,
                    } => {
                        let answer = match state.refuse.take() {
                            Some(why) => Err(Refusal::new(code::REFUSED, why)),
                            None => {
                                let old = std::mem::replace(&mut state.displays, displays);
                                state.before.get_or_insert(old);
                                state.left = seconds;
                                state.announce();
                                Ok(())
                            }
                        };
                        let done = Done::new(request, answer);
                        state.server.send(id, &ToProgram::Done(done));
                    }
                    ToCompositor::KeepDisplays { request } => {
                        let answer = match state.before.take() {
                            Some(_) => Ok(()),
                            None => Err(Refusal::new(
                                code::REFUSED,
                                "The time was up, so the previous layout is back.",
                            )),
                        };
                        state.announce();
                        let done = Done::new(request, answer);
                        state.server.send(id, &ToProgram::Done(done));
                    }
                    ToCompositor::Project { show, seconds } => {
                        let before = state.projection.replace(show);
                        state.was = before.filter(|_| seconds.is_some());
                        state.left = seconds.unwrap_or_default();
                        state.announce();
                    }
                    ToCompositor::DropDisplays { request } => {
                        state.go_back();
                        let done = Done::new(request, Ok(()));
                        state.server.send(id, &ToProgram::Done(done));
                    }
                    _ => {}
                }
            }
            worked
        })
    }

    fn time_is_up(&self) {
        self.with(State::go_back);
    }

    fn places(&self) -> Vec<(i32, i32)> {
        self.with(|state| state.displays.iter().map(|d| (d.x, d.y)).collect())
    }
}

impl State {
    fn go_back(&mut self) {
        if let Some(before) = self.before.take() {
            self.displays = before;
            self.announce();
        }
    }

    fn announce(&mut self) {
        let screens = self.displays.iter().map(|display| Screen {
            name: display.name.clone(),
            title: display.name[..display.name.len() - 4].into(),
            modes: vec![Mode {
                width: 1920,
                height: 1200,
                refresh: 60_000,
            }],
            ..Screen::default()
        });
        let line = ToProgram::Displays {
            list: self.displays.clone(),
            unconfirmed: self.before.is_some() || self.was.is_some(),
            seconds: (self.before.is_some() || self.was.is_some()).then_some(self.left),
            screens: screens.collect(),
            projection: self.projection,
            copies: Vec::new(),
            was: self.was,
        };
        for id in &self.watchers {
            self.server.send(*id, &line);
        }
    }
}

/// Lets page and compositor talk until the page shows what is expected.
async fn until(bench: &mut Bench, desktop: &Desktop, what: impl Fn(&Displays) -> bool) {
    let waiting = async {
        loop {
            desktop.work();
            bench.settle();
            if what(model(bench)) {
                return;
            }
            // The connection runs on the runtime of the test.
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    };
    if tokio::time::timeout(Duration::from_secs(10), waiting)
        .await
        .is_err()
    {
        panic!("it never came: {:?}", model(bench));
    }
}

fn model(bench: &Bench) -> &Displays {
    &bench.page::<DisplaysPage>().model
}

fn act(bench: &mut Bench, run: impl FnOnce(&mut Displays) -> Vec<Ask>) {
    bench.on::<DisplaysPage>(|page, desk, cx| page.act(desk, cx, run));
}

fn drag(displays: &mut Displays) -> Vec<Ask> {
    displays.grab(0);
    displays.drag_to(230.0, 0.0);
    displays.drop_here()
}

async fn start() -> (Bench, Arc<Desktop>, Computer) {
    start_with(Fake::new()).await
}

async fn start_with(fake: Fake) -> (Bench, Arc<Desktop>, Computer) {
    let desktop = Desktop::start();
    let computer = Computer {
        desktop: Some(desktop.clone()),
        ..Computer::default()
    };
    let page = DisplaysPage::new(Arc::new(computer.clone()));
    let mut bench = Bench::new(fake, vec![Box::new(page)]);
    assert_eq!(
        model(&bench).words(),
        Some(("Looking for your screens…".into(), false))
    );
    until(&mut bench, &desktop, |page| page.words().is_none()).await;
    (bench, desktop, computer)
}

#[tokio::test]
async fn a_confirmed_layout_goes_into_the_hardware_settings() {
    let (mut bench, desktop, computer) = start().await;
    assert_eq!(model(&bench).pictures()[0].title, "Studio 27");
    computer.kept().displays = vec![display("At work 003", 0, 0, 1920, 1080)];
    act(&mut bench, drag);
    until(&mut bench, &desktop, |page| page.countdown().is_some()).await;
    assert_eq!(desktop.places()[0].0, 1920);
    assert!(bench.fake.sent("apply").is_empty(), "nobody has said yes");
    assert_eq!(bench.pass(), [Duration::from_secs(1)]);
    assert_eq!(
        model(&bench).countdown().expect("a countdown").text,
        "The previous one returns in 14 seconds."
    );
    act(&mut bench, Displays::keep);
    until(&mut bench, &desktop, |page| page.countdown().is_none()).await;
    bench.settle();
    assert_eq!(model(&bench).trouble(), None);
    let hardware = bench.fake.file("hosts/desktop/hardware.toml");
    assert_eq!(hardware.matches("[[display]]").count(), 3, "{hardware}");
    assert!(hardware.contains("name = \"At work 003\""), "{hardware}");
}

#[tokio::test]
async fn a_yes_before_the_profile_has_answered_is_written_too() {
    let fake = Fake::new();
    fake.hold("status");
    let (mut bench, desktop, _) = start_with(fake).await;
    act(&mut bench, drag);
    until(&mut bench, &desktop, |page| page.countdown().is_some()).await;
    act(&mut bench, Displays::keep);
    until(&mut bench, &desktop, |page| page.countdown().is_none()).await;
    bench.settle();
    assert!(bench.fake.sent("apply").is_empty());
    bench.fake.release("status");
    bench.settle();
    assert_eq!(model(&bench).trouble(), None);
    let hardware = bench.fake.file("hosts/desktop/hardware.toml");
    assert!(hardware.contains("name = \"Studio 27 001\""), "{hardware}");
}

#[tokio::test]
async fn nothing_is_written_when_the_time_is_up() {
    let (mut bench, desktop, _) = start().await;
    let before = desktop.places();
    act(&mut bench, drag);
    until(&mut bench, &desktop, |page| page.countdown().is_some()).await;
    desktop.time_is_up();
    until(&mut bench, &desktop, |page| page.countdown().is_none()).await;
    assert_eq!(desktop.places(), before);
    assert!(bench.fake.sent("apply").is_empty());
}

#[tokio::test]
async fn a_refusal_is_said() {
    let (mut bench, desktop, _) = start().await;
    desktop.with(|state| state.refuse = Some("Studio 27 can't show that."));
    act(&mut bench, drag);
    until(&mut bench, &desktop, |page| page.trouble().is_some()).await;
    assert_eq!(
        model(&bench).trouble().expect("trouble").text,
        "Studio 27 can't show that."
    );
    assert_eq!(model(&bench).countdown(), None);
}

#[tokio::test]
async fn the_compositor_can_stop() {
    let (mut bench, desktop, _) = start().await;
    act(&mut bench, drag);
    until(&mut bench, &desktop, |page| page.countdown().is_some()).await;
    desktop.with(|state| state.server = Server::new().expect("a server"));
    until(&mut bench, &desktop, |page| page.words().is_some()).await;
    assert_eq!(
        model(&bench).words(),
        Some((
            "The desktop doesn't answer, so the screens can't be changed right now.".into(),
            true
        ))
    );
    assert_eq!(model(&bench).countdown(), None);
    bench.on::<DisplaysPage>(|page, _, cx| page.again(cx));
    until(&mut bench, &desktop, |page| page.words().is_none()).await;
}

#[tokio::test]
async fn the_window_stays_during_a_trial_and_nothing_goes_on_after_it() {
    let (mut bench, desktop, _) = start().await;
    act(&mut bench, drag);
    until(&mut bench, &desktop, |page| page.countdown().is_some()).await;
    bench.act(|frame, cx| frame.close_wanted("displays", cx));
    bench.settle();
    assert_eq!(bench.frame.shown().next(), Some("displays"));
    bench.pass();
    assert_eq!(
        model(&bench).countdown().expect("a countdown").text,
        "The previous one returns in 14 seconds."
    );
    desktop.time_is_up();
    until(&mut bench, &desktop, |page| page.countdown().is_none()).await;
    bench.act(|frame, cx| frame.close_wanted("displays", cx));
    bench.settle();
    assert_eq!(bench.frame.shown().next(), None);
    assert_eq!(bench.running(), 1, "only the profile is still followed");
}

#[tokio::test]
async fn night_light_changes_the_profile() {
    use crate::pages::devices::displays::Night;
    let (mut bench, _, _) = start().await;
    assert_eq!(model(&bench).night(), Some(Night::Warm));
    act(&mut bench, |page| page.set_night(Night::Warmer));
    assert_eq!(model(&bench).night(), Some(Night::Warmer), "at once");
    bench.settle();
    assert!(bench.fake.file("doma.toml").contains("warmth = 2700"));
}

#[tokio::test]
async fn what_several_screens_show_is_written_unless_the_taskbar_asks() {
    let (mut bench, desktop, _) = start().await;
    desktop.with(|state| {
        state.projection = Some(Projection::Extend);
        state.announce();
    });
    let shows = |at| move |page: &Displays| page.several().is_some_and(|choice| choice.at == at);
    until(&mut bench, &desktop, shows(2)).await;
    act(&mut bench, |page| page.choose(PROJECTION, 1));
    until(&mut bench, &desktop, shows(1)).await;
    bench.settle();
    let hardware = bench.fake.file("hosts/desktop/hardware.toml");
    let line = "\"Side 24 002 + Studio 27 001\" = \"duplicate\"";
    assert!(hardware.contains(line), "{hardware}");
    // This one makes a screen dark. The question about it isn't here.
    act(&mut bench, |page| page.choose(PROJECTION, 3));
    until(&mut bench, &desktop, shows(3)).await;
    bench.settle();
    assert_eq!(desktop.with(|state| state.left), 15);
    assert_eq!(model(&bench).countdown(), None);
    let hardware = bench.fake.file("hosts/desktop/hardware.toml");
    assert!(hardware.contains(line), "{hardware}");
}
