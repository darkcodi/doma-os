//! The properties of one process.

use crate::app::{MAIN, Page, Sheet, TaskManager};
use crate::problems;
use crate::view::line;
use crate::words::{self, Kind, age, megabytes, time};
use doma_processes::Process;
use doma_toolkit::*;

pub const TABS: &str = "process";

pub fn window((pid, start): (i32, u64)) -> String {
    format!("process:{pid}:{start}")
}

pub fn spec(process: &Process) -> WindowSpec {
    let [width, height] = Look::built_in().size.open.process;
    let title = format!("{} Properties", process.name);
    let mut spec = WindowSpec::dialog(window(process.key()), title, MAIN, width);
    spec.size = Extent::Fixed(width, height);
    spec
}

/// The pages that there are for this process, with their IDs and titles.
pub fn pages(app: &TaskManager, key: (i32, u64)) -> Vec<(Page, &'static str, &'static str)> {
    let mut pages = vec![
        (Page::General, "general", "General"),
        (Page::Threads, "threads", "Threads"),
        (Page::Files, "files", "Files"),
    ];
    if app.noticed_about(key).is_some() {
        pages.insert(1, (Page::Signs, "signs", "Signs"));
    }
    pages
}

pub fn view(app: &TaskManager, sheet: &Sheet, cx: &ViewCx) -> View {
    let Some(process) = app.find(sheet.key) else {
        return View::new();
    };
    let pages = pages(app, sheet.key);
    let at = pages.iter().position(|page| page.0 == sheet.page);
    let (page, ..) = pages[at.unwrap_or(0)];
    let page = match page {
        Page::General => general(app, process),
        Page::Signs => problems::sheet(app, sheet, cx),
        Page::Threads => threads(sheet, cx),
        Page::Files => files(sheet, cx),
    };
    let tabs = pages
        .iter()
        .map(|(_, id, words)| Choice::new(*words).id(format!("process.{id}")));
    let foot = [
        button("process.end", "End process…"),
        button("process.close", "Close").on_escape(),
    ];
    doma_toolkit::sheet(TABS, at.unwrap_or(0), tabs, page, foot)
}

fn general(app: &TaskManager, process: &Process) -> View {
    let sizes = &Look::built_in().size.tasks;
    let whose = match words::kind(process) {
        Kind::Own => "Started by you or by one of your apps",
        Kind::Doma => "A part of Doma",
        Kind::System => "Belongs to the system",
    };
    let look = app.look.as_ref();
    let parent = look.and_then(|look| look.get(process.parent));
    let parent = parent.map_or_else(
        || "Nobody who is still there".into(),
        |parent| format!("{} ({})", parent.name, parent.pid),
    );
    let program = process.program.to_string_lossy().into_owned();
    let program = if program.is_empty() {
        "Only root may know".into()
    } else {
        program
    };
    let facts = [
        ("program", "Program:", program),
        ("command", "Command:", process.command.to_string()),
        ("parent", "Started by:", parent),
        ("pid", "PID:", process.pid.to_string()),
        (
            "runs",
            "Runs:",
            app.runs_for(process).map(age).unwrap_or_default(),
        ),
        ("time", "CPU time:", time(process.used)),
    ];
    let facts = facts
        .into_iter()
        .filter(|(_, _, value)| !value.is_empty())
        .map(|(id, name, value)| {
            let whole = value.clone();
            row([
                text(name).width(sizes.fact).rigid(),
                label(format!("process.{id}"), value)
                    .cut_middle()
                    .tooltip(whole)
                    .grow(),
            ])
        });
    let empty = Default::default();
    let (cpu, memory) = app.history.processes.get(&process.key()).unwrap_or(&empty);
    let last = cpu.values().last().copied().filter(|share| !share.is_nan());
    let cpu_now = last.map_or_else(String::new, |share| format!("{:.0}% of one", share * 100.0));
    let graph = |id: &str, title: &str, now: String, history| {
        column([
            row([text(title), spacer(), text(now).text(Type::Clock)]),
            line(
                format!("process.{id}.line"),
                title,
                history,
                app.history.passed,
            )
            .grow(),
        ])
        .gap(3.0)
        .align(Align::Stretch)
        .share(1.0)
    };
    column([
        row([
            app.icon_of(process, 32.0),
            column([
                label("process.name", &*process.name).strong(),
                text(whose).soft(),
            ])
            .grow(),
        ])
        .gap(10.0)
        .align(Align::Center)
        .rigid(),
        separator().rigid(),
        column(facts).gap(2.0).rigid(),
        separator().rigid(),
        row([
            graph("cpu", "Processor", cpu_now, cpu),
            graph("memory", "Memory", megabytes(process.memory), memory),
        ])
        .gap(12.0)
        .align(Align::Stretch)
        .grow(),
    ])
    .gap(8.0)
}

fn threads(sheet: &Sheet, cx: &ViewCx) -> View {
    let sizes = &Look::built_in().size.tasks;
    let columns = Columns::new([
        Column::growing("name", "Name", sizes.name).unsorted(),
        Column::new("id", "Number", sizes.more).right().unsorted(),
        Column::new("time", "CPU time", sizes.time)
            .right()
            .unsorted(),
        Column::new("state", "Status", sizes.time).unsorted(),
    ])
    .fit(cx, "process.threads-list");
    let list = List::new("process.threads-list", sheet.threads.len())
        .name("Threads")
        .columns(&columns)
        .show(cx, |at| {
            let thread = &sheet.threads[at];
            let state = match thread.state {
                'R' => "Runs",
                'T' | 't' => "Stopped",
                _ => "Waits",
            };
            let figure = |words: String| text(words).text(Type::Clock);
            let used = time(thread.used / 10_000_000);
            columns
                .row(
                    cx,
                    [
                        text(thread.name.as_str()),
                        figure(thread.id.to_string()),
                        figure(used),
                        text(state),
                    ],
                )
                .id(format!("process.thread.{}", thread.id))
                .name(thread.name.as_str())
        });
    column([list.surface(Part::Sunk)])
}

fn files(sheet: &Sheet, cx: &ViewCx) -> View {
    let Some(files) = &sheet.files else {
        return paragraph("Only root may know which files this process has open.");
    };
    if files.is_empty() {
        return paragraph("This process has no files open.");
    }
    let list = List::new("process.files-list", files.len())
        .name("Files")
        .show(cx, |at| {
            let file = files[at].as_str();
            row([text(file).cut_middle().tooltip(file).grow()])
                .paddings(0.0, 4.0, 0.0, 4.0)
                .id(format!("process.file.{at}"))
                .name(file)
        });
    column([list.surface(Part::Sunk)])
}
