//! Build list above a report, with a divider that leaves room for both at the
//! smallest supported window size. All lists only create the visible rows.

use crate::report::{self, MISSING, bytes, command, duration, state_icon, status, when};
use crate::table::{Bar, Page};
use crate::{LIST, Monitor};
use doma_build_server::Record;
use doma_toolkit::*;

pub(crate) fn columns() -> Columns {
    let s = &Look::built_in().size.builds;
    Columns::new([
        Column::growing("project", "Project", s.project),
        Column::new("status", "Status", s.state).gives(s.time),
        Column::new("time", "Elapsed", s.time).right(),
        Column::new("args", "Command", s.command).gives(s.machine),
        Column::new("started", "Started", s.date).gives(s.machine),
        Column::new("branch", "Branch", s.branch),
        Column::new("client", "From", s.machine),
        Column::new("server", "Server", s.machine),
    ])
    .sorted_backwards_by("started")
}

pub(crate) fn actions(app: &Monitor) -> Vec<MenuItem> {
    let none = app.selected().is_none();
    vec![
        MenuItem::new("builds.page.output", "View output")
            .bold()
            .disabled(none),
        MenuItem::new("builds.page.compare", "Compare builds").disabled(none),
        MenuItem::line(),
        MenuItem::new("builds.copy", "Copy command").disabled(none),
        MenuItem::new("builds.stop", "Cancel build").disabled(!can_cancel(app)),
    ]
}

fn can_cancel(app: &Monitor) -> bool {
    app.busy.is_none() && app.selected().is_some_and(|r| r.status.is_none())
}

fn menus(app: &Monitor) -> View {
    let file = Menu::new(
        "builds.file",
        "File",
        [
            MenuItem::new("builds.configure", "Build server…"),
            MenuItem::line(),
            MenuItem::new("builds.exit", "Close").keys("Alt+W"),
        ],
    );
    let build = Menu::new("builds.build", "Build", actions(app));
    let mut pages = vec![
        MenuItem::new("builds.refresh", "Refresh").keys("F5"),
        MenuItem::line(),
    ];
    for page in Page::ALL {
        pages.push(
            MenuItem::new(page.id(), page.name())
                .checked(page == app.page)
                .disabled(app.selected().is_none()),
        );
    }
    menu_bar([file, build, Menu::new("builds.view", "View", pages)])
}

fn tools(app: &Monitor) -> View {
    let none = app.selected().is_none();
    tool_bar([
        tool("builds.configure", "builds").words("Build server…"),
        tool_line(),
        tool("builds.refresh", "refresh").words("Refresh"),
        tool("builds.stop", "svc-stop")
            .words("Cancel build")
            .disabled(!can_cancel(app)),
        tool_line(),
        tool("builds.copy", "copy")
            .words("Copy command")
            .disabled(none),
        tool("builds.compare", "diff")
            .words("Compare")
            .disabled(none),
    ])
}

fn history(app: &Monitor, cx: &ViewCx) -> View {
    let columns = app.columns.fit(cx, LIST);
    let selected = app
        .records
        .iter()
        .position(|item| Some(&item.id) == app.current.as_ref());
    List::new(LIST, app.records.len())
        .name("Current and past builds")
        .columns(&columns)
        .selection(&Selection::maybe(selected))
        .menu_on_rows()
        .show(cx, |at| {
            let item = &app.records[at];
            let title = status(item);
            let words = command(&item.args);
            let project = row([
                icon(state_icon(item), 16.0),
                item_name(&item.project)
                    .cut_end()
                    .tooltip(&item.project)
                    .grow(),
            ])
            .gap(cx.look().size.builds.gap)
            .align(Align::Center);
            let cells = [
                project,
                text(title).cut_end().tooltip(title),
                text(duration(item.elapsed_ms)).cut_end(),
                text(&words).cut_end().tooltip(&words),
                text(when(item, cx.now(), false))
                    .cut_end()
                    .tooltip(when(item, cx.now(), true)),
                text(&item.branch).cut_end().tooltip(&item.branch),
                text(&item.client).cut_end().tooltip(&item.client),
                text(&item.server).cut_end().tooltip(&item.server),
            ];
            columns
                .row(cx, cells)
                .id(format!("builds.job.{}", item.id))
                .name(&item.project)
                .value(format!("{title}, {words}"))
                .with_menu()
        })
        .bar_when_needed()
        .first_focus()
}

fn footer(app: &Monitor, cx: &ViewCx) -> View {
    let s = &cx.look().size.builds;
    let active = app.records.iter().filter(|r| r.status.is_none()).count();
    let total = app.records.len();
    let pending = app
        .busy
        .map(str::to_owned)
        .or_else(|| app.warning.clone())
        .unwrap_or_else(|| {
            if total == 1 {
                "1 build".into()
            } else {
                format!("{total} builds")
            }
        });
    let destination = app
        .options
        .remote
        .as_ref()
        .map(|r| format!("Remote builds on {}", r.name))
        .unwrap_or_else(|| {
            if app.options.enabled {
                "Build server on".into()
            } else {
                "Local builds".into()
            }
        });
    status_bar([
        label("builds.count", &pending).tooltip(&pending).cut_end(),
        label("builds.running", format!("{active} running")).width(s.machine),
        label("builds.destination", &destination)
            .tooltip(&destination)
            .width(s.graph)
            .cut_end(),
    ])
}

pub(crate) fn main(app: &Monitor, cx: &ViewCx) -> View {
    let s = &cx.look().size.builds;
    let mut views = vec![menus(app), tools(app)];
    if app.records.is_empty() {
        let blank = if !app.ready {
            empty("builds.empty", "Opening build history…", "")
        } else if app.options.enabled || app.options.remote.is_some() {
            empty(
                "builds.empty",
                "No builds yet",
                "Run cargo build or cargo test on a connected computer. The results appear here.",
            )
        } else {
            let parts = vec![
                spacer().grow(),
                icon("builds",32.0),
                text("Build Rust projects on another computer").strong(),
                paragraph("Turn on Build server on the faster computer, then add its IP address on the computer you work from.").text_center().max_width(s.server[0]),
                button("builds.setup","Build server…").first_focus(),
                spacer().grow(),
            ];
            column(parts).align(Align::Center).gap(s.inset)
        };
        views.push(blank.surface(Part::Sunk).grow());
    } else {
        let min = s.history[1];
        let max = (cx.window_size().1 - s.report).max(min);
        let split = app.split.clamp(min, max);
        views.push(
            column([history(app, cx).surface(Part::Sunk).grow()])
                .height(split)
                .rigid(),
        );
        views.push(splitter_down("builds.split", split, min..=max));
        let content = app
            .selected()
            .map(|r| details(app, cx, r))
            .unwrap_or_default();
        views.push(
            tabs(
                "builds.tabs",
                app.page as usize,
                Page::ALL.map(|page| Choice::new(page.name()).id(page.id())),
                content,
            )
            .paddings(0.0, s.gap, s.gap, s.gap),
        );
    }
    views.push(footer(app, cx));
    column(views)
}

fn details(app: &Monitor, cx: &ViewCx, item: &Record) -> View {
    let s = &cx.look().size.builds;
    match app.page {
        Page::Overview => return overview(app, cx, item),
        Page::Output => {
            let log = app.log.clone().unwrap_or_else(|| "Reading output…".into());
            let display = if log.is_empty() {
                empty("builds.output-empty", "No output yet", "")
                    .surface(Part::Sunk)
                    .grow()
            } else {
                long_text("builds.output", log)
                    .name("Build output")
                    .when(app.wrap, View::wrapped)
                    .grow()
            };
            return column([
                display,
                check_box("builds.wrap", "Wrap long lines", app.wrap),
            ])
            .gap(s.gap);
        }
        Page::Compare if item.status.is_none() => {
            return empty(
                "builds.wait-report",
                "This build is still running.",
                "You can compare the results when it finishes.",
            );
        }
        Page::Compare if app.previous.is_none() => {
            return empty(
                "builds.need-two",
                "Choose two completed builds.",
                "There is only one completed build in the history.",
            );
        }
        Page::Transfers | Page::Compare => {}
        _ if item.report.is_none() => {
            return if item.status.is_none() {
                empty(
                    "builds.wait-report",
                    status(item),
                    "The report will be ready when this build finishes.",
                )
            } else {
                empty(
                    "builds.no-report",
                    "No measurements available",
                    "Open Output to see what happened.",
                )
            };
        }
        _ => {}
    }
    let mut parts = vec![];
    if app.page == Page::Compare {
        let others = app.others();
        let selected = others
            .iter()
            .position(|r| Some(&r.id) == app.previous.as_ref());
        let names = others.iter().map(|r| {
            format!(
                "{}   {}   {}   {}",
                when(r, cx.now(), true),
                r.project,
                command(&r.args),
                duration(r.elapsed_ms)
            )
        });
        parts.push(
            row([
                text("Compare with").rigid(),
                drop_down("builds.other", selected, names)
                    .name("Other build")
                    .grow(),
            ])
            .gap(s.gap)
            .align(Align::Center)
            .rigid(),
        );
    }
    let grid = &app.grid;
    let mut header = vec![
        label("builds.summary", &grid.note)
            .tooltip(&grid.note)
            .cut_end()
            .grow(),
    ];
    if app.page == Page::Tests {
        header.push(check_box("builds.suites", "Suites", app.suites).rigid());
    }
    if !matches!(app.page, Page::Compare) {
        header.push(
            search_field("builds.filter", grid.filter.as_str())
                .name("Find in report")
                .hint("Find in report")
                .width(s.filter)
                .rigid(),
        );
    }
    parts.push(row(header).gap(s.gap).align(Align::Center).rigid());
    parts.push(grid.view(cx));
    let mut foot = Vec::new();
    if !grid.foot.is_empty() {
        foot.push(text(&grid.foot).cut_end().tooltip(&grid.foot).grow());
    } else {
        foot.push(spacer().grow());
    }
    foot.push(
        button("builds.copy-row", "Copy row")
            .disabled(grid.contents().is_none())
            .rigid(),
    );
    parts.push(row(foot).gap(s.gap).align(Align::Center).rigid());
    column(parts).gap(s.gap)
}

fn overview(app: &Monitor, cx: &ViewCx, item: &Record) -> View {
    let s = &cx.look().size.builds;
    let word = if let Some(n) = item.status {
        format!("{} (exit code {n})", status(item))
    } else {
        status(item).to_string()
    };
    let line = row([
        icon(state_icon(item), 16.0),
        label("builds.status", &word)
            .strong()
            .cut_end()
            .tooltip(&word)
            .grow(),
        label("builds.duration", duration(item.elapsed_ms))
            .strong()
            .rigid(),
    ])
    .gap(s.gap)
    .align(Align::Center);
    let mut steps = vec![];
    for (i, (step, ms)) in report::time_steps(item).into_iter().enumerate() {
        let bar = Bar {
            start: 0,
            elapsed: ms,
            whole: item.elapsed_ms,
            color: Paint::Select,
        };
        steps.push(
            row([
                text(step).width(s.detail).rigid(),
                bar.view(format!("builds.phase.{i}")).min_width(0.0).grow(),
                text(duration(ms)).text_right().width(s.time).rigid(),
            ])
            .align(Align::Center)
            .gap(s.gap),
        );
    }
    let left = group("builds.phases", "Elapsed time", steps).gap(s.gap);
    let fact = |name: &str, value: String| {
        row([
            text(name).width(s.detail).rigid(),
            text(&value).tooltip(&value).cut_end().min_width(0.0).grow(),
        ])
        .align(Align::Center)
        .gap(s.gap)
    };
    let mut facts = vec![
        fact("Started", when(item, cx.now(), true)),
        fact("Computers", format!("{} → {}", item.client, item.server)),
    ];
    if !item.branch.is_empty() || !item.commit.is_empty() {
        let commit = item.commit.chars().take(12).collect::<String>();
        facts.push(fact(
            "Branch and commit",
            format!("{}  {commit}", item.branch),
        ));
    }
    if let Some(r) = &item.report {
        let cpu = report::cpu_ms(r)
            .map(duration)
            .unwrap_or_else(|| "Not recorded".into());
        let processors = match r.processors {
            1 => "1 processor".to_owned(),
            n => format!("{n} processors"),
        };
        let tool = |name: &str, source: &str, version: &str| {
            [name, source, version]
                .into_iter()
                .filter(|value| !value.is_empty())
                .collect::<Vec<_>>()
                .join(" · ")
        };
        facts.push(fact("Rust", r.toolchain.clone()));
        if !r.backend.is_empty() {
            let llvm = if r.backend == "LLVM" {
                &*r.llvm_version
            } else {
                ""
            };
            facts.push(fact(
                "Compiler backend",
                tool(&r.backend, &r.backend_source, llvm),
            ));
        }
        facts.extend([
            fact(
                "Linker",
                tool(&r.linker, &r.linker_source, &r.linker_version),
            ),
            fact("CPU time", format!("{cpu} · {processors}")),
            fact(
                "Peak memory",
                format!(
                    "{} in one process",
                    bytes(report::peak_kib(r).saturating_mul(1024))
                ),
            ),
        ]);
    }
    let right = group("builds.about", "Build details", facts).gap(s.gap);
    let pair = if cx.window_size().0 >= 2.0 * (s.detail + s.time + s.project) {
        row([left.width(0.0).grow(), right.width(0.0).grow()])
            .gap(s.inset)
            .align(Align::Stretch)
    } else {
        column([left, right]).gap(s.gap)
    };
    let mut content = vec![
        line,
        text_field("builds.command", command(&item.args))
            .name("Command")
            .read_only(),
        pair,
    ];
    if let Some(r) = &item.report {
        let (built, fresh) = report::counts(r);
        let noun = if built == 1 { "target" } else { "targets" };
        let mut note = format!("{built} {noun} built, {fresh} up to date.");
        if !r.suites.is_empty() || !r.tests.is_empty() {
            let tests = report::totals(r);
            note.push_str(&format!(
                " Tests passed {}, failed {}, ignored {}.",
                tests.passed, tests.failed, tests.ignored
            ));
        }
        content.push(label("builds.outcome", note).wrapped());
        if !r.package_backends.is_empty() {
            let choices = r.package_backends.iter().map(|(id, backend)| {
                let name = id.rsplit('#').next().unwrap_or(id);
                fact(&backend.to_string(), name.to_string())
            });
            content.push(group("builds.overrides", "Package overrides", choices).gap(s.gap));
        }
        if let Some(span) = report::longest(r, "rustc") {
            let link = report::longest(r, "link")
                .map(|s| format!("{} ({})", s.name, duration(s.elapsed_ms)))
                .unwrap_or_else(|| MISSING.into());
            content.push(paragraph(format!(
                "Longest compile · {} ({})        Longest link · {link}",
                span.name,
                duration(span.elapsed_ms)
            )));
        }
    } else if item.status.is_some() {
        content.push(link("builds.view-output", "View output"));
    } else {
        content.push(paragraph(
            "The report will be ready when the build finishes. Open Output to follow the work.",
        ));
    }
    if let Some(warning) = &app.options.warning {
        content.push(paragraph(warning).ink(Paint::No));
    }
    scroll("builds.overview", column(content).gap(s.gap)).bar_when_needed()
}
