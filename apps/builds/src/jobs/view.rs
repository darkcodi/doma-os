//! The live list stays above history. Only its rows have live measurements.
//! Both tables grow the command first and share the report below the divider.

use super::{progress as count, queued, task};
use crate::report::{MISSING, bytes, command, duration, state_icon, status, when};
use crate::{LIST, LIVE, Monitor};
use doma_build_server::{Record, UsageTotal, usage_totals};
use doma_toolkit::*;

pub(crate) fn columns(live: bool, compact: bool) -> Columns {
    let s = &Look::built_in().size.builds;
    let mut fields = vec![Column::growing("args", "Task and arguments", s.command)];
    if !compact {
        fields.extend([
            Column::new("project", "Project", s.number),
            Column::new("branch", "Branch", s.project),
        ]);
        if live {
            fields.push(Column::new("progress", "Progress", s.detail).unsorted());
        }
    }
    fields.push(Column::new(
        "status",
        if live { "Status" } else { "Result" },
        s.detail,
    ));
    if live {
        fields.extend([
            Column::new("cpu", "CPU", s.number).right(),
            Column::new("ram", "RAM", s.time).right(),
        ]);
    }
    fields.push(Column::new("time", "Elapsed", s.number).right());
    if !live {
        fields.extend([
            Column::new("started", "Started", s.date),
            Column::new("client", "From", s.time),
            Column::new("server", "Server", s.time),
        ]);
    }
    Columns::new(fields).sorted_backwards_by("started")
}

fn cpu(n: u64) -> String {
    format!("{}.{:02}%", n / 100, n % 100)
}

fn total(t: &UsageTotal) -> String {
    let value = |reading: Option<String>, covered: usize| match reading {
        None => "Unavailable".to_owned(),
        Some(n) if covered < t.jobs => format!("{n} ({covered} of {})", t.jobs),
        Some(n) => n,
    };
    let name = if t.server.is_empty() {
        "Builds".to_owned()
    } else {
        format!("Builds on {}", t.server)
    };
    format!(
        "{name}      CPU  {}      RAM  {}",
        value(t.usage.cpu_hundredths.map(cpu), t.cpu_jobs),
        value(t.usage.memory_bytes.map(bytes), t.memory_jobs)
    )
}

fn title(cx: &ViewCx, id: &str, left: String, right: View, height: f32) -> View {
    let s = &cx.look().size.builds;
    row([label(id, left).strong().rigid(), right.grow()])
        .gap(s.inset)
        .align(Align::Center)
        .paddings(0., s.inset, 0., s.inset)
        .height(height)
        .rigid()
}

fn live_heading(cx: &ViewCx, live: &[Record]) -> (View, f32) {
    let s = &cx.look().size;
    let waiting = live.iter().filter(|r| queued(r)).count();
    let counts = format!("{} running, {waiting} waiting", live.len() - waiting);
    let totals = usage_totals(live);
    let height = s.control + if totals.len() > 1 { s.row } else { 0. };
    let mut rows = totals.iter().enumerate().map(|(i, t)| {
        let line = total(t);
        let help =
            "100.00% CPU means one logical processor. Shared memory is divided among processes.";
        label(format!("builds.total.{i}"), &line)
            .tooltip(format!("{line}\n{help}"))
            .text_right()
            .cut_end()
            .height(s.row)
            .rigid()
    });
    let right = if totals.len() > 1 {
        scroll("builds.totals", column(rows))
            .bar_when_needed()
            .height(2. * s.row)
    } else {
        rows.next().unwrap_or_default()
    };
    (title(cx, "builds.running", counts, right, height), height)
}

fn table(app: &Monitor, cx: &ViewCx, id: &str) -> View {
    let sizes = &cx.look().size;
    let s = &sizes.builds;
    let records = app.jobs(id);
    let live = id == LIVE;
    let original = if live {
        &app.live_columns
    } else {
        &app.columns
    };
    let width = cx.visible_width(id) as f32 / cx.scale();
    let compact = width < s.window[0] - s.project;
    let columns = if compact {
        columns(live, true)
            .restored(&original.saved())
            .fitting(width)
    } else {
        original.fitting(width)
    };
    let selected = records
        .iter()
        .position(|r| Some(&r.id) == app.current.as_ref());
    List::new(id, records.len())
        .name(if live {
            "Current builds"
        } else {
            "Build history"
        })
        .columns(&columns)
        .selection(&Selection::maybe(selected))
        .menu_on_rows()
        .show(cx, |at| {
            let r = &records[at];
            let words = command(&r.args);
            let (verb, asset, skip) = task(&r.args);
            let rest = crate::report::arguments(
                r.args
                    .iter()
                    .enumerate()
                    .filter_map(|(at, arg)| (!skip.contains(&at)).then_some(arg)),
            );
            let task = row([
                icon(asset, sizes.icon_small),
                text(verb).rigid(),
                text(rest).cut_end().grow(),
            ])
            .gap(s.gap)
            .align(Align::Center)
            .tooltip(&words);
            let mut cells = vec![task];
            let progress_at = count(&r.stage);
            if !compact {
                cells.extend([
                    text(&r.project).cut_end().tooltip(&r.project),
                    text(&r.branch).cut_end().tooltip(&r.branch),
                ]);
                if live {
                    let bar = progress_at.map(|(_, done, total)| {
                        row([progress(
                            format!("builds.progress.{}", r.id),
                            &r.stage,
                            done as f64 / total as f64,
                        )
                        .height(sizes.progress.height_small)
                        .grow()])
                        .align(Align::Center)
                    });
                    cells.push(bar.unwrap_or_else(spacer));
                }
            }
            let mut state = status(r).to_owned();
            if live {
                if queued(r) {
                    state = "Queued".into();
                } else if let Some((phase, done, total)) = progress_at {
                    state = format!("{phase} {done} of {total}");
                }
                cells.push(text(&state).cut_end().tooltip(status(r)));
                let sample = r.current_usage();
                let metric = |key: &str, value: Option<String>| {
                    let missing = if sample.is_some() {
                        "Unavailable"
                    } else {
                        MISSING
                    };
                    let value = value.unwrap_or_else(|| missing.to_owned());
                    label(format!("builds.{key}.{}", r.id), &value)
                        .cut_end()
                        .tooltip(format!("{}   {value}", r.server))
                };
                cells.extend([
                    metric("cpu", sample.and_then(|s| s.cpu_hundredths).map(cpu)),
                    metric("ram", sample.and_then(|s| s.memory_bytes).map(bytes)),
                ]);
            } else {
                cells.push(
                    row([
                        icon(state_icon(r), sizes.icon_small),
                        text(&state).cut_end().grow(),
                    ])
                    .gap(sizes.list.gap)
                    .align(Align::Center),
                );
            }
            cells.push(text(duration(r.elapsed_ms)).cut_end());
            if !live {
                cells.extend([
                    text(when(r, cx.now(), false))
                        .cut_end()
                        .tooltip(when(r, cx.now(), true)),
                    text(&r.client).cut_end().tooltip(&r.client),
                    text(&r.server).cut_end().tooltip(&r.server),
                ]);
            }
            columns
                .row(cx, cells)
                .id(format!("builds.job.{}", r.id))
                .name(&r.project)
                .value(format!("{verb}, {state}, {words}"))
                .with_menu()
        })
        .bar_when_needed()
        .surface(Part::Sunk)
}

pub(crate) fn lists(app: &Monitor, cx: &ViewCx) -> [View; 2] {
    let sizes = &cx.look().size;
    let s = &sizes.builds;
    let live = app.jobs(LIVE);
    let history = app.jobs(LIST);
    let table_edge = sizes.list.header + s.gap;
    let mut parts = Vec::new();
    let mut minimum = s.history[1];
    let mut preferred = s.history[0];
    let mut live_height = 0.;
    if !live.is_empty() {
        let (heading, height) = live_heading(cx, live);
        parts.push(heading);
        live_height = table_edge + sizes.row * live.len() as f32;
        minimum = minimum.max(height + table_edge + sizes.row);
        if !history.is_empty() {
            minimum = height + sizes.control + 2. * (table_edge + sizes.row);
            preferred += height + live_height + s.gap;
        } else {
            preferred = height + live_height;
        }
    }
    let maximum = (cx.window_size().1 - s.report).max(minimum);
    let split = app.split.unwrap_or(preferred).clamp(minimum, maximum);
    if !live.is_empty() {
        let list = table(app, cx, LIVE).first_focus();
        parts.push(if history.is_empty() {
            list.grow()
        } else {
            // Leave space to inspect recent failures even with a long queue.
            let spare = split - minimum;
            let history_room = ((history.len() - 1) as f32 * sizes.row).min(spare / 2.);
            let available = spare - history_room + table_edge + sizes.row;
            list.share(0.).height(live_height.min(available)).rigid()
        });
    }
    if !history.is_empty() {
        let failures = history.iter().filter(|r| status(r) == "Failed").count();
        let note = if failures > 0 {
            format!("{failures} failed")
        } else {
            String::new()
        };
        parts.push(title(
            cx,
            "builds.past",
            format!("History ({})", history.len()),
            label("builds.failures", note).text_right(),
            sizes.control,
        ));
        parts.push(
            table(app, cx, LIST)
                .when(live.is_empty(), View::first_focus)
                .grow(),
        );
    }
    [
        column(parts).height(split).rigid(),
        splitter_down("builds.split", split, minimum..=maximum),
    ]
}
