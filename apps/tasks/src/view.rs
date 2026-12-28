//! What the window shows: the Task Manager of Windows 2000.

use crate::app::{APP, MAIN, NEW, Speed, Tab, TaskManager};
use crate::history::Line;
use crate::words::{self, Question, gigabytes, megabytes, number, time};
use crate::{problems, startup};
use doma_processes::Process;
use doma_toolkit::*;
use std::collections::BTreeSet;

pub const TABS: &str = "tasks.tabs";
pub const APPLICATIONS: &str = "tasks.applications";
pub const PROCESSES: &str = "tasks.processes";
/// Graphs of processors beside each other. More of them go below.
const BESIDE: usize = 8;

pub fn spec() -> WindowSpec {
    let sizes = &Look::built_in().size;
    let [width, height] = sizes.open.tasks;
    let [least, lowest] = sizes.tasks.least;
    WindowSpec::new(MAIN, APP.name, width, height).min_size(least, lowest)
}

pub fn new_spec() -> WindowSpec {
    let width = Look::built_in().size.tasks.new;
    WindowSpec::dialog(NEW, "New task", MAIN, width)
}

pub fn applications_columns() -> Columns {
    let sizes = &Look::built_in().size.tasks;
    Columns::new([
        Column::growing("task", "Task", sizes.name),
        Column::new("status", "Status", sizes.status),
    ])
    .sorted_by("task")
}

/// Columns that somebody can add, and what they are called in the menu.
const MORE: [(&str, &str); 2] = [("threads", "Threads"), ("user", "User")];

pub fn processes_columns(more: &BTreeSet<String>) -> Columns {
    let sizes = &Look::built_in().size.tasks;
    let own = [
        Column::growing("name", "Name", sizes.name),
        Column::new("pid", "PID", sizes.pid).right(),
        Column::new("cpu", "CPU", sizes.cpu)
            .least(sizes.cpu)
            .right(),
        Column::new("time", "CPU time", sizes.time).right(),
        Column::new("memory", "Memory", sizes.memory).right(),
    ];
    let more = MORE.iter().filter(|(id, _)| more.contains(*id));
    let more = more.map(|(id, title)| Column::new(*id, *title, sizes.more).right());
    let status = Column::new("status", "Status", sizes.status);
    Columns::new(own.into_iter().chain(more).chain([status])).sorted_backwards_by("cpu")
}

fn menus(app: &TaskManager) -> View {
    let item = MenuItem::new;
    let speed = Speed::ALL.map(|(speed, id, words)| item(id, words).chosen(app.speed == speed));
    let columns = MORE.map(|(id, words)| {
        MenuItem::new(format!("tasks.column.{id}"), words).checked(app.more.contains(id))
    });
    menu_bar([
        Menu::new(
            "tasks.menu.file",
            "File",
            [
                item("tasks.new", "New task…"),
                MenuItem::line(),
                item("tasks.close", "Close"),
            ],
        ),
        Menu::new(
            "tasks.menu.view",
            "View",
            [
                item("tasks.refresh", "Refresh now").keys("F5"),
                MenuItem::submenu("tasks.speed", "Update speed", speed),
                MenuItem::submenu("tasks.columns", "Columns", columns),
            ],
        ),
        Menu::help(APP.id),
    ])
}

pub fn main(app: &TaskManager, cx: &ViewCx) -> View {
    let at = Tab::ALL
        .iter()
        .position(|tab| tab.0 == app.tab)
        .unwrap_or(0);
    let page = match app.tab {
        Tab::Applications => applications(app, cx),
        Tab::Processes => processes(app, cx),
        Tab::Performance => performance(app),
        Tab::Startup => startup::view(app, cx),
        Tab::Problems => problems::view(app, cx),
    };
    let titles = Tab::ALL.map(|(tab, id, words)| {
        let words = match tab {
            Tab::Problems => problems::title(app.watched.as_ref()),
            _ => words.into(),
        };
        Choice::new(words).id(id)
    });
    let [above, side] = Look::built_in().size.sheet.around;
    column([
        menus(app),
        column([tabs(TABS, at, titles, page)])
            .paddings(above, side, 5.0, side)
            .grow(),
        status(app),
    ])
}

fn status(app: &TaskManager) -> View {
    let sizes = &Look::built_in().size.tasks;
    let look = app.look.as_ref();
    let count = look.map_or(0, |look| look.processes.len());
    let cpu = app.busy().map_or_else(String::new, |busy| {
        format!("All CPUs: {:.0}%", busy * 100.0)
    });
    let memory = look.map_or_else(String::new, |look| {
        let all = look.computer.memory;
        format!(
            "Memory: {:.1} of {}",
            app.used() * all as f64 / f64::from(1 << 30),
            gigabytes(all)
        )
    });
    status_bar([
        label(
            "tasks.status.processes",
            format!("Processes: {}", number(count as u64)),
        )
        .width(sizes.sum),
        label("tasks.status.cpu", cpu).width(sizes.sum),
        label("tasks.status.memory", memory),
    ])
}

fn applications(app: &TaskManager, cx: &ViewCx) -> View {
    let tasks = app.tasks();
    let chosen = app.task().map(|window| window.id);
    let chosen = tasks
        .iter()
        .position(|(window, _)| Some(window.id) == chosen);
    let columns = app.applications.fit(cx, APPLICATIONS);
    let list = List::new(APPLICATIONS, tasks.len())
        .name("Applications")
        .selection(&Selection::maybe(chosen))
        .menu_on_rows()
        .columns(&columns)
        .show(cx, |at| {
            let (window, installed) = &tasks[at];
            let title = words::title(window, &installed.name);
            let name = named_with(app.icon(&installed.icon, 16.0), title.as_str()).cut_end();
            let state = match window.silent {
                true => text("Not responding").ink(Paint::No),
                false => text("Running"),
            };
            columns
                .row(cx, [name, state])
                .id(format!("tasks.task.{}", window.id))
                .name(title)
                .with_menu()
        })
        .first_focus()
        .surface(Part::Sunk);
    let none = chosen.is_none();
    column([
        list,
        buttons([
            button("tasks.end-task", "End task").disabled(none),
            button("tasks.switch", "Switch to")
                .disabled(none)
                .on_return(),
            button("tasks.new", "New task…"),
        ]),
    ])
    .gap(10.0)
}

fn processes(app: &TaskManager, cx: &ViewCx) -> View {
    let rows = app.rows();
    let chosen = rows
        .iter()
        .position(|process| Some(process.key()) == app.process);
    let columns = app.processes.fit(cx, PROCESSES);
    let list = List::new(PROCESSES, rows.len())
        .name("Processes")
        .selection(&Selection::maybe(chosen))
        .menu_on_rows()
        .columns(&columns)
        .show(cx, |at| {
            let process = rows[at];
            columns
                .row(cx, cells(app, process))
                .id(format!("tasks.process.{}", process.pid))
                .name(&*process.name)
                .with_menu()
        })
        .first_focus()
        .surface(Part::Sunk);
    let foot = row([
        check_box("tasks.system", "Show the system's processes", app.system),
        spacer(),
        button("tasks.end-process", "End process").disabled(chosen.is_none()),
    ]);
    column([list, foot.align(Align::Center).rigid()]).gap(10.0)
}

fn cells(app: &TaskManager, process: &Process) -> Vec<View> {
    let figure = |words: String| text(words).text(Type::Clock);
    let share = app.shares.get(&process.pid);
    let cpu = share.map_or_else(String::new, |share| format!("{:.2}%", share * 100.0));
    let mut cells = vec![
        text(&*process.name),
        figure(process.pid.to_string()),
        figure(cpu).id(format!("tasks.cpu.{}", process.pid)),
        figure(time(process.used)),
        figure(megabytes(process.memory)),
    ];
    for (id, _) in MORE.iter().filter(|(id, _)| app.more.contains(*id)) {
        cells.push(figure(match *id {
            "threads" => process.threads.to_string(),
            _ => process.user.to_string(),
        }));
    }
    cells.push(text(app.state(process)));
    cells
}

/// A group box as they are in this window, with less room around what is in it.
pub fn panel(id: &str, title: &str, inside: View) -> View {
    let [above, side] = Look::built_in().size.tasks.panel;
    let mut group = group(format!("tasks.{id}"), title, [inside]);
    group.lay.padding = [above, side, side, side].map(|px| Some(Len::Px(px)));
    group
}

fn sunk(inside: View) -> View {
    column([inside.grow()])
        .align(Align::Stretch)
        .surface(Part::Sunk)
        .padding(2.0)
}

pub fn line(id: impl Into<String>, name: impl Into<String>, line: &Line, passed: usize) -> View {
    sunk(graph(id, name, [(Paint::GraphLine, line.values())], passed))
}

/// One graph for each processor.
fn cores(app: &TaskManager) -> View {
    let cores = &app.history.cores;
    let one = |at: usize| {
        let (busy, kernel) = &cores[at];
        let lines = [
            (Paint::GraphLine, busy.values()),
            (Paint::GraphOther, kernel.values()),
        ];
        sunk(graph(
            format!("tasks.core.{at}"),
            format!("Processor {}", at + 1),
            lines,
            app.history.passed,
        ))
        .share(1.0)
    };
    let all: Vec<usize> = (0..cores.len()).collect();
    // As many in each row, so that they are all equally wide.
    let rows = cores.len().div_ceil(BESIDE).max(1);
    let beside = cores.len().div_ceil(rows).max(1);
    column(all.chunks(beside).map(|cores| {
        let mut views: Vec<View> = cores.iter().map(|at| one(*at)).collect();
        views.resize_with(beside, || View::new().share(1.0));
        row(views).gap(3.0).align(Align::Stretch).share(1.0)
    }))
    .gap(3.0)
    .grow()
}

fn performance(app: &TaskManager) -> View {
    let sizes = &Look::built_in().size.tasks;
    let busy = app.busy().unwrap_or(0.0);
    let used = app.used() as f32;
    let computer = app
        .look
        .as_ref()
        .map(|look| look.computer.clone())
        .unwrap_or_default();
    let now = |id: &str, name: &str, share: f32, words: String| {
        sunk(gauge(format!("tasks.{id}"), name, share, words))
            .width(sizes.gauge)
            .grow()
    };
    let pair = |id: &str, title: &str, gauge: View, history: View| {
        row([
            panel(id, title, gauge),
            panel(
                &format!("{id}-history"),
                &format!("{title} history"),
                history.grow(),
            )
            .grow(),
        ])
        .gap(8.0)
        .align(Align::Stretch)
        .share(1.0)
        .min_height(0.0)
    };
    let percent = |share: f32| format!("{share:.0}%");
    let facts = |id: &str, title: &str, lines: [(&str, String); 3]| {
        let lines =
            lines.map(|(what, much)| row([text(what), spacer(), text(much).text(Type::Clock)]));
        panel(id, title, column(lines)).share(1.0)
    };
    let processes = app.look.as_ref().map_or(0, |look| look.processes.len());
    let memory = line(
        "tasks.memory.line",
        "Memory",
        &app.history.memory,
        app.history.passed,
    );
    let in_use = gigabytes((computer.memory as f64 * app.used()) as u64);
    column([
        pair("cpu", "CPU usage", now("cpu.now", "CPU usage", busy, percent(busy * 100.0)), cores(app)),
        pair("memory", "Memory", now("memory.now", "Memory", used, in_use), memory),
        row([
            facts(
                "totals",
                "Totals",
                [
                    ("Processes", number(processes as u64)),
                    ("Threads", number(computer.threads.into())),
                    ("Open files", number(computer.open_files)),
                ],
            ),
            facts(
                "sizes",
                "Memory",
                [
                    ("In all", gigabytes(computer.memory)),
                    ("Free for use", gigabytes(computer.free)),
                    ("Files at hand", gigabytes(computer.files_at_hand)),
                ],
            ),
            facts(
                "waits",
                "Waiting for",
                [
                    ("Processor", percent(computer.waits.processor)),
                    ("Memory", percent(computer.waits.memory)),
                    ("Disk", percent(computer.waits.disk)),
                ],
            )
            .tooltip("How much of the last ten seconds some program had to wait, because there wasn't enough for all"),
        ])
        .gap(8.0)
        .rigid(),
    ])
    .gap(6.0)
}

pub fn row_menu(app: &TaskManager, id: &str) -> Vec<MenuItem> {
    let item = MenuItem::new;
    if id.starts_with("tasks.task.") {
        return vec![
            item("tasks.switch", "Switch to").bold(),
            item("tasks.end-task", "End task"),
            MenuItem::line(),
            item("tasks.to-process", "Go to process"),
        ];
    }
    let Some(process) = app.process.and_then(|key| app.find(key)) else {
        return Vec::new();
    };
    let held = if process.is_held() {
        "Go on"
    } else {
        "Stop for now"
    };
    vec![
        item("tasks.end-process", "End process…"),
        item("tasks.end-tree", "End with all it started…"),
        MenuItem::line(),
        item("tasks.hold", held),
        MenuItem::line(),
        item("tasks.properties", "Properties").bold(),
    ]
}

pub fn question(question: &Question) -> View {
    alert(
        "end",
        "warning",
        question.asks.as_str(),
        question.more.as_str(),
        [
            button("end.now", "End now").when(question.default, View::on_return),
            button("end.cancel", "Cancel").on_escape(),
        ],
    )
}

pub fn trouble(why: &str) -> View {
    let ok = button("trouble.ok", "OK").on_return().on_escape();
    alert("trouble", "warning", "That didn't work.", why, [ok])
}

pub fn new_task(name: &str) -> View {
    let field = text_field("new.name", name)
        .name("Open")
        .first_focus()
        .grow();
    column([
        row([
            icon("tasks", 32.0).rigid(),
            paragraph("Type the name of an app or a program, and Doma opens it for you.").grow(),
        ])
        .gap(14.0),
        row([text("Open:"), field]).gap(8.0).align(Align::Center),
        buttons([
            button("new.ok", "OK")
                .on_return()
                .disabled(name.trim().is_empty()),
            button("new.cancel", "Cancel").on_escape(),
        ]),
    ])
    .gap(12.0)
    .padding(12.0)
}
