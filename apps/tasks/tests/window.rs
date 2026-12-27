//! Task Manager as a person sees it, on a made-up laptop. The harness fails if a window has a mistake in its layout.
//!
//! `DOMA_PICTURES=folder cargo test -p doma-tasks --test window` writes a picture of every page.

use doma_desktop::{LockState, ToCompositor, ToProgram, WindowAction};
use doma_processes::Reader;
use doma_processes::fake::{self, Made};
use doma_screens::protocol::Window;
use doma_tasks::app::{APP, MAIN, Msg, TaskManager, Whom};
use doma_tasks::outside::Outside;
use doma_toolkit::{Cx, Harness, write_png};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The laptop, and what was done to it.
struct Laptop {
    proc: tempfile::TempDir,
    reader: Mutex<Reader>,
    looks: Mutex<u64>,
    done: Mutex<Vec<String>>,
}

#[derive(Clone)]
struct Pretended(Arc<Laptop>);

impl Laptop {
    fn new() -> Arc<Laptop> {
        let proc = tempfile::tempdir().unwrap();
        fake::laptop(proc.path()).unwrap();
        Arc::new(Laptop {
            reader: Mutex::new(Reader::new(proc.path())),
            proc,
            looks: Mutex::default(),
            done: Mutex::default(),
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
            look.at = std::time::Instant::now() + Duration::from_secs(looks);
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

    fn apps(&mut self, _: &mut Cx<Msg>) {}

    fn pictures(&mut self, _: Vec<PathBuf>, _: &mut Cx<Msg>) {}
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
    let outside = Pretended(laptop.clone());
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
            &PathBuf::from(folder).join(format!("{name}.png")),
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
    assert!(
        !rows.contains(&"tasks.process.2350".to_owned()),
        "those of the system are hidden"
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
    assert_eq!(app.node("tasks.status.cpu").name, "CPU usage: 62%");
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
