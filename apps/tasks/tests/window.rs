//! Task Manager as a person sees it, on a made-up laptop. The harness fails if a window has a mistake in its layout.
//!
//! `DOMA_PICTURES=folder cargo test -p doma-tasks --test window` writes a picture of every page.

use doma_bus::types::{Deed, Did, Noticed, Sign, StartupList, Trouble, Watched};
use doma_desktop::{LockState, ToCompositor, ToProgram, WindowAction};
use doma_processes::Reader;
use doma_processes::fake::{self, Made};
use doma_profile::Startup;
use doma_screens::protocol::Window;
use doma_taskbar::model::apps::{App as Installed, Catalog, Icon};
use doma_tasks::app::{APP, MAIN, Msg, TaskManager, Whom};
use doma_tasks::outside::Outside;
use doma_tasks::problems::Order;
use doma_toolkit::{Cx, Harness, write_png};
use jiff::Timestamp;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The laptop, and what was done to it.
struct Laptop {
    start: std::time::Instant,
    proc: tempfile::TempDir,
    reader: Mutex<Reader>,
    looks: Mutex<u64>,
    done: Mutex<Vec<String>>,
    watched: Mutex<Watched>,
    startup: Mutex<StartupList>,
}

#[derive(Clone)]
struct Pretended(Arc<Laptop>, fn(&mut doma_processes::Look, u64));

impl Laptop {
    fn new() -> Arc<Laptop> {
        let proc = tempfile::tempdir().unwrap();
        fake::laptop(proc.path()).unwrap();
        Arc::new(Laptop {
            start: std::time::Instant::now(),
            reader: Mutex::new(Reader::new(proc.path())),
            proc,
            looks: Mutex::default(),
            done: Mutex::default(),
            watched: Mutex::new(Watched::default()),
            startup: Mutex::new(StartupList {
                target: "laptop".into(),
                on: vec![opens("firefox"), runs("sync-photos --quiet")],
                off: Vec::new(),
            }),
        })
    }

    fn at(&self) -> &Path {
        self.proc.path()
    }

    fn looks(&self) -> u64 {
        *self.looks.lock().unwrap()
    }

    fn did(&self, what: String) {
        self.done.lock().unwrap().push(what);
    }

    fn done(&self) -> Vec<String> {
        std::mem::take(&mut self.done.lock().unwrap())
    }
}

impl Outside for Pretended {
    fn look(&mut self, cx: &mut Cx<Msg>) {
        let laptop = self.0.clone();
        let sample = self.1;
        cx.work(move || {
            // The page and the compiler go on between two looks, which are a second apart.
            let looks = {
                let mut looks = laptop.looks.lock().unwrap();
                *looks += 1;
                *looks
            };
            for made in fake::usual() {
                let more = if [4311, 6460].contains(&made.pid) {
                    100
                } else {
                    0
                };
                let used = made.used + more * looks;
                if laptop.at().join(made.pid.to_string()).exists() {
                    fake::process(laptop.at(), &Made { used, ..made }).unwrap();
                }
            }
            let busy = [40, 100, 97, 12].map(|share| 40_000 + looks * share);
            fake::computer(
                laptop.at(),
                busy,
                1_000_000 + looks * 100,
                4_800 - looks * 10,
                11.0,
            )
            .unwrap();
            let mut look = laptop.reader.lock().unwrap().look();
            look.at = laptop.start + Duration::from_secs(looks);
            sample(&mut look, looks);
            Msg::Looked(Box::new(look))
        });
    }

    fn details(&mut self, whom: Whom, cx: &mut Cx<Msg>) {
        let laptop = self.0.clone();
        cx.work(move || {
            let (proc, pid) = (laptop.at(), whom.key.0);
            Msg::Details(
                whom.key,
                doma_processes::threads(proc, pid),
                doma_processes::files(proc, pid),
            )
        });
    }

    fn end_app(&mut self, whom: Whom, cx: &mut Cx<Msg>) {
        self.0
            .did(format!("end the app {} {}", whom.key.0, whom.name));
        cx.work(|| Msg::Done(Ok(())));
    }

    fn end(&mut self, whom: Vec<Whom>, cx: &mut Cx<Msg>) {
        for one in whom {
            self.0.did(format!("end {} {}", one.key.0, one.name));
            std::fs::remove_dir_all(self.0.at().join(one.key.0.to_string())).unwrap();
        }
        cx.work(|| Msg::Done(Ok(())));
    }

    fn hold(&mut self, whom: Whom, on: bool, cx: &mut Cx<Msg>) {
        self.0.did(format!("hold {} {on}", whom.name));
        cx.work(|| Msg::Done(Err("“bash” is still there. Linux says: no.".into())));
    }

    fn open(&mut self, app: String, files: Vec<String>, _: &mut Cx<Msg>) {
        self.0.did(format!("open {app} {files:?}"));
    }

    fn apps(&mut self, cx: &mut Cx<Msg>) {
        let app = |id: &str, name: &str, icon: &str| Installed {
            id: id.into(),
            name: name.into(),
            icon: Icon::Look(icon.into()),
            class: None,
            hidden: false,
            kind: None,
            group: None,
        };
        let catalog = Catalog::new(vec![
            app("firefox", "Firefox", "firefox"),
            app("blender", "Blender", "blender"),
            app("signal", "Signal", "signal"),
        ]);
        cx.work(|| Msg::Apps(catalog));
    }

    fn pictures(&mut self, _: Vec<PathBuf>, _: &mut Cx<Msg>) {}

    fn startup(&mut self, cx: &mut Cx<Msg>) {
        let startup = self.0.startup.lock().unwrap().clone();
        cx.work(|| Msg::Startup(Some(startup)));
    }

    fn set_startup(&mut self, target: String, entry: Startup, starts: bool, cx: &mut Cx<Msg>) {
        {
            let mut entries = self.0.startup.lock().unwrap();
            assert_eq!(entries.target, target);
            entries.set(entry, starts);
        }
        self.startup(cx);
    }

    fn watcher(&mut self, cx: &mut Cx<Msg>) {
        let watched = self.0.watched.lock().unwrap().clone();
        cx.work(|| Msg::Watched(Some(Box::new(watched))));
    }

    fn order(&mut self, order: Order, cx: &mut Cx<Msg>) {
        {
            let mut watched = self.0.watched.lock().unwrap();
            match &order {
                Order::Lower(on) => watched.lowers = *on,
                Order::PutBack(id) => {
                    let mut all = watched.noticed.iter_mut();
                    let noticed = all.find(|noticed| noticed.id == *id).unwrap();
                    (noticed.lowered, noticed.over) = (false, true);
                    noticed.did.push(did(0, Deed::BackAsked));
                }
                Order::LeaveAlone {
                    app,
                    name,
                    on: true,
                } => {
                    watched.left_alone.insert(app.clone(), name.clone());
                }
                Order::LeaveAlone { app, .. } => drop(watched.left_alone.remove(app)),
                Order::Clear => watched.noticed.retain(|noticed| !noticed.over),
            }
        }
        self.0.did(format!("{order:?}"));
        self.watcher(cx);
    }
}

fn opens(app: &str) -> Startup {
    Startup {
        open: Some(app.into()),
        run: None,
    }
}

fn runs(command: &str) -> Startup {
    Startup {
        open: None,
        run: Some(command.into()),
    }
}

type App = Harness<TaskManager>;

fn window(id: u64, app: &str, title: &str, pid: u32) -> Window {
    let json = serde_json::json!({
        "id": id, "app": app, "title": title, "pid": pid, "bounds": { "x": 0.0, "y": 0.0, "width": 9.0, "height": 9.0 },
        "active": id == 1, "visible": true, "has-tree": false,
    });
    serde_json::from_value(json).unwrap()
}

fn started() -> (Arc<Laptop>, App) {
    let laptop = Laptop::new();
    let outside = Pretended(laptop.clone(), |_, _| {});
    let mut app = Harness::new(APP, move |start, cx| {
        TaskManager::with(outside.clone(), start, cx)
    });
    let list = vec![
        window(1, "org.mozilla.firefox", "Tram timetable — Firefox", 4123),
        window(2, "terminal", "doma: bash", 5532),
        window(3, "explorer", "Documents", 2980),
        window(9, "tasks", "Task Manager", 9000),
    ];
    app.wait();
    app.from_desktop(&ToProgram::Windows { list });
    (laptop, app)
}

/// Lets time go by, with everything that is due in it.
fn pass(app: &mut App, seconds: u32) {
    for _ in 0..seconds * 10 {
        app.pass(Duration::from_millis(100));
        app.wait();
    }
}

fn picture(app: &mut App, name: &str) {
    if let Some(folder) = std::env::var_os("DOMA_PICTURES") {
        app.set_scale(1.5);
        write_png(
            &app.picture(),
            PathBuf::from(folder).join(format!("{name}.png")),
        )
        .unwrap();
        app.set_scale(1.0);
    }
}

fn sent(app: &mut App) -> Vec<(u64, WindowAction)> {
    let lines = std::mem::take(&mut app.told_desktop).into_iter();
    lines
        .filter_map(|line| match line {
            ToCompositor::Window { id, action } => Some((id, action)),
            _ => None,
        })
        .collect()
}

#[test]
fn an_app_is_asked_to_close_and_ended_if_it_stays() {
    let (laptop, mut app) = started();
    assert!(!app.has("tasks.task.9"), "it isn't in its own list");
    picture(&mut app, "applications");
    sent(&mut app);
    // The window that somebody came from is chosen already.
    app.click("tasks.end-task");
    assert_eq!(sent(&mut app), [(1, WindowAction::Close)]);
    pass(&mut app, 7);
    assert_eq!(
        app.node("end.question").name,
        "Firefox hasn't closed yet. End it now?"
    );
    picture(&mut app, "question");
    app.click("end.now");
    app.wait();
    assert_eq!(laptop.done(), ["end the app 4123 firefox"]);

    // One that has closed, or has a question of its own, is left alone.
    app.click("tasks.task.2");
    app.press("Delete");
    app.from_desktop(&ToProgram::WindowClosed { id: 2 });
    app.click("tasks.task.3");
    app.press("Delete");
    let asks = Window {
        parent: Some(3),
        ..window(4, "explorer", "Save?", 2980)
    };
    app.from_desktop(&ToProgram::WindowChanged { window: asks });
    pass(&mut app, 7);
    assert!(!app.has("end.question"));
    app.click("tasks.switch");
    assert_eq!(sent(&mut app).last(), Some(&(3, WindowAction::Activate)));
}

#[test]
fn process_cpu_counts_logical_processors_and_the_footer_counts_the_whole_computer() {
    let laptop = Laptop::new();
    let outside = Pretended(laptop, |look, looks| {
        // Thirty-two processors and 80 ticks per processor between readings.
        look.at -= Duration::from_millis(200 * looks);
        look.computer.cores = look.computer.cores.repeat(8);
        for process in &mut look.processes {
            let ticks = match process.pid {
                6460 => 1280,
                4311 => 160,
                4123 => 80,
                4350 => 5,
                _ => 0,
            };
            process.used = 10_000 + ticks * looks;
        }
    });
    let mut app = Harness::new(APP, move |start, cx| {
        TaskManager::with(outside.clone(), start, cx)
    });
    app.wait();
    app.click("tasks.processes-tab");
    pass(&mut app, 3);
    assert_eq!(app.node("tasks.cpu.6460").name, "1600.00%");
    assert!(app.has("tasks.processes.column.status"));
    assert_eq!(app.node("tasks.cpu.4311").name, "200.00%");
    assert_eq!(app.node("tasks.cpu.4123").name, "100.00%");
    assert_eq!(app.node("tasks.cpu.4350").name, "6.25%");
    assert_eq!(app.node("tasks.cpu.5532").name, "0.00%");
    assert_eq!(app.node("tasks.status.cpu").name, "All CPUs: 62%");
    let [width, height] = doma_toolkit::Look::built_in().size.tasks.least;
    app.resize(MAIN, width, height);
    app.set_scale(1.5);
    assert_eq!(app.node("tasks.cpu.6460").name, "1600.00%");
}

#[test]
fn processes_are_sorted_by_what_they_use_and_end_after_a_question() {
    let (laptop, mut app) = started();
    app.click("tasks.processes-tab");
    pass(&mut app, 3);
    let list = app.node("tasks.processes");
    let rows: Vec<String> = list
        .children
        .iter()
        .filter(|row| row.id.starts_with("tasks.process."))
        .map(|row| row.id.clone())
        .collect();
    assert_eq!(
        rows[..2],
        ["tasks.process.6460", "tasks.process.4311"],
        "the busy ones are at the top"
    );
    let mut shown = rows.clone();
    shown.sort();
    let opened = [4123, 4311, 4350, 5532, 5540, 6402, 6460];
    assert_eq!(
        shown,
        opened.map(|pid| format!("tasks.process.{pid}")),
        "the system and the parts of the desktop are hidden"
    );
    app.click("tasks.system");
    app.click("tasks.process.4311");
    picture(&mut app, "processes");
    app.press("Delete");
    assert_eq!(app.node("end.question").name, "End “Web Content”?");
    app.click("end.cancel");
    assert_eq!(laptop.done(), [""; 0]);

    app.right_click("tasks.process.5540");
    picture(&mut app, "menu");
    app.click("tasks.end-tree");
    assert_eq!(
        app.node("end.question").name,
        "End “bash” and the 2 processes that it has started?"
    );
    app.click("end.now");
    app.wait();
    let ended = ["end 6460 rustc", "end 6402 cargo", "end 5540 bash"];
    assert_eq!(laptop.done(), ended);

    // Nothing is forbidden, but it says what will happen.
    app.click("tasks.process.2411");
    app.click("tasks.end-process");
    assert_eq!(
        app.node("end.question").name,
        "“doma-compositor” is a part of Doma. End it?"
    );
    assert!(
        app.node("end.more")
            .name
            .starts_with("It draws all windows.")
    );
    picture(&mut app, "question-doma");
    app.click("end.now");
    app.wait();
    assert_eq!(laptop.done(), ["end 2411 doma-compositor"]);
}

#[test]
fn nothing_is_read_while_nobody_sees_it() {
    let (laptop, mut app) = started();
    pass(&mut app, 5);
    let seen = laptop.looks();
    assert!((5..=7).contains(&seen), "about once a second: {seen}");

    app.show_window(MAIN, false);
    pass(&mut app, 60);
    assert_eq!(laptop.looks(), seen, "minimized");
    app.show_window(MAIN, true);
    app.wait();
    assert_eq!(laptop.looks(), seen + 1, "at once");

    app.from_desktop(&ToProgram::Lock {
        state: LockState::Locked,
    });
    let seen = laptop.looks();
    pass(&mut app, 60);
    assert_eq!(laptop.looks(), seen, "behind the lock screen");
    app.from_desktop(&ToProgram::Lock {
        state: LockState::Open,
    });
    pass(&mut app, 3);
    assert!(laptop.looks() > seen + 1);

    app.click("tasks.menu.view");
    app.click("tasks.speed");
    app.click("tasks.speed.paused");
    let seen = laptop.looks();
    pass(&mut app, 60);
    assert_eq!(laptop.looks(), seen, "paused");
    app.press("F5");
    app.wait();
    assert_eq!(laptop.looks(), seen + 1);
}

#[test]
fn the_performance_of_the_computer_and_of_one_process() {
    let (_, mut app) = started();
    app.click("tasks.performance-tab");
    pass(&mut app, 30);
    // (40 + 100 + 97 + 12) / 4
    assert_eq!(app.node("tasks.status.cpu").name, "All CPUs: 62%");
    assert_eq!(app.node("tasks.cpu.now").value.as_deref(), Some("62%"));
    picture(&mut app, "performance");

    app.click("tasks.processes-tab");
    app.double_click("tasks.process.4311");
    pass(&mut app, 30);
    assert_eq!(app.node("process.parent").name, "firefox (4123)");
    picture(&mut app, "properties");
    app.click("process.files");
    app.wait();
    assert_eq!(
        app.node("process.file.0").name,
        "/home/ada/Documents/garden.ods"
    );
    app.click("process.threads");
    app.click("process.close");
    assert!(!app.has("process.name"));
}

#[test]
fn the_rest_of_the_window() {
    let (laptop, mut app) = started();
    app.click("tasks.new");
    app.type_text("explorer ~/Documents");
    app.press("Return");
    assert_eq!(laptop.done(), ["open explorer [\"~/Documents\"]"]);

    app.click("tasks.processes-tab");
    app.click("tasks.menu.view");
    app.click("tasks.columns");
    app.click("tasks.column.threads");
    app.right_click("tasks.process.5540");
    app.click("tasks.hold");
    app.wait();
    assert_eq!(laptop.done(), ["hold bash true"]);
    assert!(app.node("trouble.more").name.contains("Linux says: no."));
    app.click("trouble.ok");
    app.restart();
    app.wait();
    assert!(app.has("tasks.processes"), "the page is there again");
}

#[test]
fn an_app_that_doesnt_answer_ends_with_two_clicks() {
    let (laptop, mut app) = started();
    let stuck = |silent| Window {
        silent,
        ..window(2, "terminal", "doma: bash", 5532)
    };
    let changed = |silent| ToProgram::WindowChanged {
        window: stuck(silent),
    };
    app.from_desktop(&changed(true));
    let list = app.node("tasks.applications");
    let rows = list.children.iter().map(|row| row.id.as_str());
    let first = rows.clone().find(|id| id.starts_with("tasks.task."));
    assert_eq!(first, Some("tasks.task.2"), "it is at the top");
    picture(&mut app, "not-responding");
    sent(&mut app);
    // Nobody has to choose it first.
    app.click("tasks.end-task");
    assert_eq!(
        app.node("end.question").name,
        "Terminal isn't responding. End it now?"
    );
    app.click("end.now");
    app.wait();
    assert_eq!(laptop.done(), ["end the app 5532 doma-terminal"]);
    assert_eq!(sent(&mut app), [], "asking it to close would be useless");
    app.click("tasks.processes-tab");
    assert!(app.has("tasks.process.5532"));
    app.from_desktop(&changed(false));
}

/// The clock of the harness.
fn did(minutes_ago: i64, what: Deed) -> Did {
    let now = Timestamp::now().as_second();
    let at = now - minutes_ago * 60;
    Did { at, what }
}

fn noticed(laptop: &Laptop) -> Watched {
    let start = |pid| laptop.reader.lock().unwrap().process(pid).unwrap().start;
    let stuck = Noticed {
        id: 4,
        what: Trouble::Stuck,
        app: "firefox".into(),
        name: "Firefox".into(),
        part: "Tram timetable".into(),
        pid: 4123,
        start: start(4123),
        signs: vec![
            Sign::Silent,
            Sign::Busy { seconds: 245 },
            Sign::Pauses { a_minute: 0 },
            Sign::NothingRead,
            Sign::Memory {
                from: 188 << 20,
                to: 412 << 20,
            },
        ],
        did: vec![
            did(3, Deed::Noticed),
            did(2, Deed::Lowered),
            did(2, Deed::Told),
        ],
        lowered: true,
        over: false,
    };
    let memory = Noticed {
        id: 3,
        what: Trouble::Memory,
        app: "blender".into(),
        name: "Blender".into(),
        part: "blender".into(),
        pid: 77,
        start: 7,
        signs: vec![Sign::Holds {
            bytes: 5 << 30,
            of: 8 << 30,
        }],
        did: vec![did(17 * 60, Deed::Noticed), did(17 * 60, Deed::Told)],
        over: true,
        ..Noticed::default()
    };
    Watched {
        noticed: vec![stuck, memory],
        ..Watched::default()
    }
}

#[test]
fn problems_say_why_and_what_doma_did_and_have_a_way_back() {
    let laptop = Laptop::new();
    *laptop.watched.lock().unwrap() = noticed(&laptop);
    let outside = Pretended(laptop.clone(), |_, _| {});
    let mut app = Harness::new(APP, move |start, cx| {
        TaskManager::with(outside.clone(), start, cx)
    });
    app.wait();
    assert_eq!(app.node("tasks.problems-tab").name, "Problems (1)");
    app.click("tasks.problems-tab");
    assert_eq!(app.node("tasks.problem.4").name, "Firefox: Tram timetable");
    assert!(
        app.node("tasks.did")
            .name
            .contains("until it answers again")
    );
    picture(&mut app, "problems");

    // The same in its properties, with more words.
    app.click("tasks.why");
    app.wait();
    assert!(app.has("process.signs"));
    if let Some(folder) = std::env::var_os("DOMA_PICTURES") {
        let sheet = app.windows()[1].key.clone();
        app.set_scale(1.5);
        write_png(
            &app.picture_of(&sheet),
            PathBuf::from(folder).join("signs.png"),
        )
        .unwrap();
        app.set_scale(1.0);
    }
    app.click("process.leave-alone");
    app.wait();
    assert_eq!(app.node("process.leave-alone").name, "Watch Firefox again");
    app.click("process.put-back");
    app.wait();
    let leave = r#"LeaveAlone { app: "firefox", name: "Firefox", on: true }"#;
    assert_eq!(laptop.done(), [leave, "PutBack(4)"]);
    app.click("process.close");

    assert_eq!(app.node("tasks.problems-tab").name, "Problems");
    assert!(
        app.node("tasks.did")
            .name
            .contains("because you wanted that")
    );
    app.click("tasks.problem.3");
    picture(&mut app, "problems-memory");
    app.click("tasks.by-itself");
    app.click("tasks.clear");
    app.wait();
    assert_eq!(laptop.done(), ["Lower(false)", "Clear"]);
    assert!(!app.has("tasks.problem.3"));
    picture(&mut app, "problems-none");
}

#[test]
fn a_balloon_leads_to_problems() {
    let (_, mut app) = started();
    assert!(app.has("tasks.applications"));
    app.call(&["problems"]);
    assert!(app.has("tasks.by-itself"));
}

#[test]
fn what_starts_at_sign_in_is_in_the_profile() {
    let (laptop, mut app) = started();
    app.click("tasks.startup-tab");
    app.wait();
    picture(&mut app, "startup");
    assert_eq!(app.node("tasks.startup.0").name, "Firefox");
    assert_eq!(app.node("tasks.startup.1").name, "sync-photos --quiet");
    let now = || laptop.startup.lock().unwrap().on.clone();

    // It stays in the list, so that it can come back.
    app.click("tasks.startup.0");
    app.click("tasks.startup.turn");
    app.wait();
    assert_eq!(now(), [runs("sync-photos --quiet")]);
    assert_eq!(laptop.startup.lock().unwrap().off, [opens("firefox")]);
    assert_eq!(app.node("tasks.startup.1").name, "Firefox");
    app.restart();
    app.wait();
    app.click("tasks.startup.1");
    assert_eq!(app.node("tasks.startup.turn").name, "Start again");
    app.click("tasks.startup.turn");
    app.wait();
    assert_eq!(now(), [runs("sync-photos --quiet"), opens("firefox")]);
    assert!(laptop.startup.lock().unwrap().off.is_empty());

    app.click("tasks.startup.add");
    app.click("add.app.signal");
    app.press("Return");
    app.wait();
    assert_eq!(now().last(), Some(&opens("signal")));
    // Once is enough.
    app.click("tasks.startup.add");
    app.double_click("add.app.signal");
    app.wait();
    assert_eq!(now().len(), 3);
    app.click("tasks.startup.services");
    assert_eq!(laptop.done(), [r#"open services []"#]);
}

#[test]
fn the_desktop_shows_only_while_it_has_a_window_of_explorer() {
    let (laptop, mut app) = started();
    let part = |pid, name, program| Made {
        pid,
        parent: 2390,
        name,
        program,
        ..Made::default()
    };
    let made = [
        part(2980, "doma-explorer", "/nix/store/d/bin/doma-explorer"),
        part(
            2990,
            "xwayland-satell",
            "/nix/store/x/bin/xwayland-satellite",
        ),
    ];
    for made in &made {
        fake::process(laptop.at(), made).unwrap();
    }
    // An older app is behind a program of the desktop, and the question of the taskbar is no app.
    for window in [
        window(5, "org.mozilla.firefox", "An older app", 2990),
        window(6, "taskbar", "Sign out now?", 2460),
    ] {
        app.from_desktop(&ToProgram::WindowChanged { window });
    }
    app.click("tasks.processes-tab");
    pass(&mut app, 2);
    assert!(app.has("tasks.process.2980"));
    for part in [2990, 2460, 2411, 2390] {
        assert!(!app.has(&format!("tasks.process.{part}")), "{part}");
    }
    app.from_desktop(&ToProgram::WindowClosed { id: 3 });
    assert!(!app.has("tasks.process.2980"));
    app.click("tasks.system");
    for all in [2980, 2990, 2460, 2411, 2390, 2350, 1] {
        assert!(app.has(&format!("tasks.process.{all}")), "{all}");
    }
}

#[test]
fn task_manager_preferences_follow_the_profile_instead_of_the_old_session() {
    use serde_json::json;
    let laptop = Laptop::new();
    let outside = Pretended(laptop.clone(), |_, _| {});
    let stale = json!({"app":{"tab":"startup","speed":"high","off":[{"run":"old command"}]}});
    let choices = json!({
        "tab":"processes", "speed":"paused", "system":true, "more":["user"],
        "processes":{"sort":"memory","widths":{"pid":105.0}},
    });
    let mut app = Harness::with_preferences(
        APP,
        1.0,
        stale.clone(),
        vec![],
        choices,
        move |start, cx| TaskManager::with(outside.clone(), start, cx),
    );
    app.wait();
    assert!(app.has("tasks.processes"));
    assert_eq!(app.preferences()["processes"]["sort"], "memory");
    assert_eq!(app.preferences()["processes"]["widths"]["pid"], 105.0);
    assert_eq!(app.preferences()["more"], json!(["user"]));
    let seen = laptop.looks();
    pass(&mut app, 5);
    assert_eq!(laptop.looks(), seen);

    app.click("tasks.system");
    app.click("tasks.processes.column.pid");
    app.click("tasks.menu.view");
    app.click("tasks.columns");
    app.click("tasks.column.threads");
    app.click("tasks.menu.view");
    app.click("tasks.speed");
    app.click("tasks.speed.low");
    app.restart_with(stale);
    app.wait();
    let changed = app.preferences();
    assert_eq!(changed["system"], false);
    assert_eq!(changed["processes"]["sort"], "pid");
    assert_eq!(changed["speed"], "low");
    assert_eq!(changed["more"], json!(["threads", "user"]));
    doma_profile::check_preferences("tasks", &changed).unwrap();
    assert!(app.saved()["app"].is_null());

    app.set_preferences(json!({"tab":"startup","speed":"paused"}));
    app.wait();
    assert_eq!(app.node("tasks.startup.1").name, "sync-photos --quiet");
    assert!(!app.has("tasks.startup.2"));
    let seen = laptop.looks();
    pass(&mut app, 5);
    assert_eq!(laptop.looks(), seen);
    app.set_preferences(json!({}));
    assert!(app.has("tasks.applications"));
    assert_eq!(app.preferences()["more"], json!([]));
    assert_eq!(app.preferences()["processes"], json!({"widths":{}}));
    pass(&mut app, 2);
    assert!(laptop.looks() > seen);

    app.call(&["problems"]);
    app.click("tasks.menu.view");
    app.click("tasks.speed");
    app.click("tasks.speed.paused");
    app.restart();
    app.wait();
    assert!(
        app.has("tasks.applications"),
        "a balloon doesn't choose the usual tab"
    );
    assert_eq!(app.preferences()["speed"], "paused");
}
