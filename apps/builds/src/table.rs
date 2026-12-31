//! Report tables. Keep only visible rows in the window, even for a workspace
//! with thousands of tests. Numbers sort by their value, not by the unit shown.

use crate::report::{self, MISSING, bytes, duration};
use doma_build_engine::Report;
use doma_build_server::Record;
use doma_toolkit::*;
use std::collections::HashMap;

pub const DETAILS: &str = "builds.details";

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[repr(usize)]
pub enum Page {
    #[default]
    Overview,
    Timeline,
    Crates,
    Tests,
    Transfers,
    Output,
    Compare,
}

impl Page {
    pub const ALL: [Self; 7] = [
        Self::Overview,
        Self::Timeline,
        Self::Crates,
        Self::Tests,
        Self::Transfers,
        Self::Output,
        Self::Compare,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Timeline => "Timeline",
            Self::Crates => "Crates",
            Self::Tests => "Tests",
            Self::Transfers => "Transfers",
            Self::Output => "Output",
            Self::Compare => "Compare",
        }
    }

    pub fn id(self) -> String {
        format!("builds.page.{}", self.name().to_ascii_lowercase())
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bar {
    pub start: u64,
    pub elapsed: u64,
    pub whole: u64,
    pub color: Paint,
}

impl Bar {
    pub fn view(self, id: impl Into<String>) -> View {
        View::of(id, Kit::GraphicsDocument, self)
            .name(format!(
                "{} after {}",
                duration(self.elapsed),
                duration(self.start)
            ))
            .height(Look::built_in().size.builds.bar)
            .align_self(Align::Center)
    }
}

impl Control for Bar {
    fn draw(&self, cx: &mut DrawCx) {
        let rect = cx.rect();
        if rect.width <= 0 || rect.height <= 0 {
            return;
        }
        cx.clip(rect);
        let at = |ms: u64| {
            rect.x + (ms as f64 / self.whole.max(1) as f64 * f64::from(rect.width)).round() as i32
        };
        cx.fill(rect, cx.look.color(Paint::PaneTop));
        let origin = at(self.start).min(rect.right() - 1);
        let end = at(self.start.saturating_add(self.elapsed));
        if self.elapsed != 0 {
            cx.fill(
                Rect::new(origin, rect.y, (end - origin).max(1), rect.height),
                cx.look.color(self.color),
            );
        }
    }
}

#[derive(Debug)]
struct Field {
    words: String,
    value: Option<i128>,
    bar: Option<Bar>,
}

impl Field {
    fn text(words: impl Into<String>) -> Self {
        Self {
            words: words.into(),
            value: None,
            bar: None,
        }
    }
    fn number(words: impl Into<String>, n: impl Into<i128>) -> Self {
        Self {
            value: Some(n.into()),
            ..Self::text(words)
        }
    }
    fn time(ms: u64) -> Self {
        Self::number(duration(ms), ms)
    }
    fn measured(ms: Option<u64>, observed: bool) -> Self {
        Self {
            value: ms.map(i128::from),
            ..Self::text(report::case_time(ms, observed))
        }
    }
}

#[derive(Debug, Default)]
pub struct Grid {
    pub note: String,
    pub foot: String,
    pub empty: &'static str,
    pub columns: Columns,
    rows: Vec<Vec<Field>>,
    order: Vec<usize>,
    selected: Option<usize>,
    pub filter: String,
}

impl Grid {
    pub fn from_item(item: &Record, page: Page, before: Option<&Record>, suites: bool) -> Self {
        let mut grid = match (page, item.report.as_ref()) {
            (Page::Timeline, Some(r)) => timeline(item, r),
            (Page::Tests, Some(r)) => tests(r, suites),
            (Page::Crates, Some(r)) => {
                let mut grid = crates(r);
                if doma_build_server::folder::is_task(&item.args) {
                    let (built, fresh) = report::counts(r);
                    grid.note = format!("{built} built, {fresh} up to date.");
                    grid.foot.clear();
                }
                grid
            }
            (Page::Transfers, _) => transfers(item),
            (Page::Compare, _) if before.is_some() => comparison(before.unwrap(), item),
            _ => Self::default(),
        };
        grid.arrange();
        grid
    }

    fn arrange(&mut self) {
        let filter = self.filter.trim().to_lowercase();
        self.order = (0..self.rows.len())
            .filter(|&i| {
                filter.is_empty()
                    || self.rows[i]
                        .iter()
                        .any(|field| field.words.to_lowercase().contains(&filter))
            })
            .collect();
        if let Some((column, reverse)) = self.columns.sort()
            && let Ok(at) = column.parse::<usize>()
        {
            self.order.sort_by(|&a, &b| {
                let (first, second) = (&self.rows[a][at], &self.rows[b][at]);
                let order = match (first.value, second.value) {
                    (Some(a), Some(b)) => a.cmp(&b),
                    (Some(_), None) => return std::cmp::Ordering::Less,
                    (None, Some(_)) => return std::cmp::Ordering::Greater,
                    _ => first.words.cmp(&second.words),
                };
                if reverse { order.reverse() } else { order }
            });
        }
    }

    pub fn search(&mut self, filter: String) {
        self.filter = filter;
        self.selected = None;
        self.arrange();
    }
    pub fn sort(&mut self, columns: Columns) {
        self.columns = columns;
        self.arrange();
    }
    pub fn select(&mut self, chosen: Option<usize>) {
        self.selected = chosen.and_then(|n| self.order.get(n)).copied();
    }

    pub fn contents(&self) -> Option<String> {
        let row = self.rows.get(self.selected?)?;
        Some(
            row.iter()
                .map(|v| v.words.as_str())
                .collect::<Vec<_>>()
                .join("\t"),
        )
    }

    pub fn view(&self, cx: &ViewCx) -> View {
        if self.order.is_empty() {
            let message = if self.rows.is_empty() {
                self.empty
            } else {
                "No matches"
            };
            return empty(DETAILS, message, "").surface(Part::Sunk).grow();
        }
        let columns = self.columns.fit(cx, DETAILS);
        let selected = self
            .selected
            .and_then(|n| self.order.iter().position(|i| *i == n));
        List::new(DETAILS, self.order.len())
            .name("Report details")
            .selection(&Selection::maybe(selected))
            .columns(&columns)
            .show(cx, |index| {
                let n = self.order[index];
                let fields = &self.rows[n];
                let views = fields.iter().map(|field| {
                    if let Some(bar) = field.bar {
                        bar.view(format!("builds.range.{n}"))
                    } else {
                        text(&field.words).cut_end().tooltip(&field.words)
                    }
                });
                columns
                    .row(cx, views)
                    .id(format!("builds.detail.{n}"))
                    .name(&fields[0].words)
                    .value(
                        fields[1..]
                            .iter()
                            .map(|v| v.words.as_str())
                            .collect::<Vec<_>>()
                            .join("  "),
                    )
            })
            .surface(Part::Sunk)
            .bar_when_needed()
            .min_height(0.0)
            .grow()
    }
}

fn timeline(item: &Record, r: &Report) -> Grid {
    let size = &Look::built_in().size.builds;
    let folder = doma_build_server::folder::is_task(&item.args);
    let durations_only = folder && r.spans.is_empty();
    let (note, foot) = if durations_only {
        (
            format!("Step durations · {} total", duration(item.elapsed_ms)),
            "This report has no start times or individual package times.",
        )
    } else if folder {
        (
            format!(
                "Nix commands and package builds over {} on the server",
                duration(r.elapsed_ms)
            ),
            "A package build runs inside a Nix command. A dash means no measurement was recorded.",
        )
    } else {
        (
            format!(
                "{} processes over {} on the server",
                r.spans.len(),
                duration(r.elapsed_ms)
            ),
            "Each bar shows when a process ran. Some overlap. Linking is part of compiling.",
        )
    };
    let mut grid = Grid {
        note,
        foot: foot.into(),
        empty: "No process times were recorded.",
        columns: Columns::new([
            Column::growing("0", if folder { "Step" } else { "Process" }, size.project),
            Column::new("1", "Started at", size.time).right(),
            Column::new("2", "Time on server", size.graph)
                .gives(size.machine)
                .unsorted(),
            Column::new("3", "Duration", size.time).right(),
            Column::new("4", "CPU time", size.time).right(),
            Column::new("5", "Peak memory", size.machine).right(),
            Column::new("6", "Exit code", size.number).right(),
        ])
        .sorted_by("1"),
        ..Grid::default()
    };
    if durations_only {
        // The queue can include waits both before and after sending the source.
        // Adding these durations would invent start times for older reports.
        for (step, ms) in report::time_steps(item) {
            grid.rows.push(vec![
                Field::text(step),
                Field::text(MISSING),
                Field::text(MISSING),
                Field::time(ms),
                Field::text(MISSING),
                Field::text(MISSING),
                Field::text(MISSING),
            ]);
        }
        return grid;
    }
    for span in &r.spans {
        let color = if span.status != 0 {
            Paint::No
        } else {
            match span.kind.as_str() {
                "link" => Paint::Warn,
                "test" | "doctest" => Paint::Yes,
                "fetch" | "cargo" => Paint::Shadow,
                _ => Paint::Select,
            }
        };
        // Nix reports when a package build starts and stops. Resource use
        // and exit status belong to the enclosing command.
        let process = !folder || span.kind == "Nix";
        grid.rows.push(vec![
            Field::text(report::step_name(&span.kind, &span.name)),
            Field::time(span.start_ms),
            Field {
                bar: Some(Bar {
                    start: span.start_ms,
                    elapsed: span.elapsed_ms,
                    whole: r.elapsed_ms,
                    color,
                }),
                ..Field::text(duration(span.start_ms.saturating_add(span.elapsed_ms)))
            },
            Field::time(span.elapsed_ms),
            if process && (!folder || span.cpu_ms != 0 || span.peak_kib != 0) {
                Field::time(span.cpu_ms)
            } else {
                Field::text(MISSING)
            },
            if process && (!folder || span.peak_kib != 0) {
                Field::number(bytes(span.peak_kib.saturating_mul(1024)), span.peak_kib)
            } else {
                Field::text(MISSING)
            },
            if process {
                Field::number(span.status.to_string(), span.status)
            } else {
                Field::text(MISSING)
            },
        ]);
    }
    grid
}

fn crates(r: &Report) -> Grid {
    let size = &Look::built_in().size.builds;
    let (built, fresh) = report::counts(r);
    let mut grid = Grid {
        note: format!("{built} built, {fresh} up to date. Compiler cache hit {} times, missed {}, skipped {}.", r.cache_hits, r.cache_misses, r.cache_bypasses),
        foot: "Times show the longest compiler and linker runs for each target name. See Timeline for every process.".into(),
        empty: "Cargo reported no targets.",
        columns: Columns::new([
            Column::growing("0", "Target", size.project),
            Column::new("1", "State", size.time),
            Column::new("2", "Compile", size.time).right(),
            Column::new("3", "Link", size.time).right(),
            Column::new("4", "Kind", size.machine),
            Column::new("5", "Features", size.title),
            Column::new("6", "Package", size.command),
        ]).sorted_backwards_by("2"),
        ..Grid::default()
    };
    let mut times = HashMap::new();
    for span in &r.spans {
        if matches!(span.kind.as_str(), "rustc" | "link") {
            let old = times
                .entry((span.name.as_str(), span.kind.as_str()))
                .or_insert(0);
            *old = span.elapsed_ms.max(*old);
        }
    }
    for unit in &r.units {
        let name = if unit.kind == "custom-build" {
            let package =
                unit.package
                    .rsplit_once('#')
                    .map_or(unit.package.as_str(), |(path, version)| {
                        version.split_once('@').map_or_else(
                            || path.rsplit('/').next().unwrap_or(path),
                            |(name, _)| name,
                        )
                    });
            format!("{package} (build script)")
        } else {
            unit.name.replace('-', "_")
        };
        let at = |kind| {
            if unit.fresh {
                None
            } else {
                times.get(&(name.as_str(), kind)).copied()
            }
        };
        grid.rows.push(vec![
            Field::text(&unit.name),
            Field::text(if unit.fresh { "Up to date" } else { "Built" }),
            Field::measured(at("rustc"), false),
            Field::measured(at("link"), false),
            Field::text(&unit.kind),
            Field::text(unit.features.join(", ")),
            Field::text(&unit.package),
        ]);
    }
    grid
}

fn tests(r: &Report, suites: bool) -> Grid {
    let size = &Look::built_in().size.builds;
    let sum = report::totals(r);
    let mut grid = Grid {
        note: format!(
            "{} passed, {} failed, {} ignored, {} filtered out",
            sum.passed, sum.failed, sum.ignored, sum.filtered
        ),
        foot: if suites {
            "Each suite runs in its own process. Suites can overlap.".into()
        } else if r
            .tests
            .iter()
            .any(|test| test.observed || test.elapsed_ms.is_none())
        {
            "A dash means no time was reported. ~ marks an observed time. Use cargo nextest run for individual times.".into()
        } else {
            String::new()
        },
        empty: if suites {
            "No test suites were reported."
        } else {
            "No individual tests were reported."
        },
        ..Grid::default()
    };
    if suites {
        grid.columns = Columns::new([
            Column::growing("0", "Suite", size.project),
            Column::new("1", "Duration", size.time).right(),
            Column::new("2", "Passed", size.number).right(),
            Column::new("3", "Failed", size.number).right(),
            Column::new("4", "Ignored", size.number).right(),
            Column::new("5", "Filtered out", size.time).right(),
            Column::new("6", "Measured", size.number).right(),
        ])
        .sorted_backwards_by("1");
        for s in &r.suites {
            let mut row = vec![Field::text(&s.name), Field::measured(s.elapsed_ms, false)];
            row.extend(
                [s.passed, s.failed, s.ignored, s.filtered, s.measured]
                    .map(|n| Field::number(n.to_string(), n)),
            );
            grid.rows.push(row);
        }
    } else {
        grid.columns = Columns::new([
            Column::growing("0", "Test", size.title),
            Column::new("1", "Result", size.time),
            Column::new("2", "Duration", size.time).right(),
            Column::new("3", "Suite", size.graph).gives(size.machine),
        ]);
        for test in &r.tests {
            grid.rows.push(vec![
                Field::text(&test.name),
                Field::text(&test.result),
                Field::measured(test.elapsed_ms, test.observed),
                Field::text(&test.suite),
            ]);
        }
        grid.rows.sort_by_key(|row| row[1].words != "failed");
    }
    grid
}

fn transfers(item: &Record) -> Grid {
    let size = &Look::built_in().size.builds;
    let t = &item.transfer;
    let mut grid = Grid {
        note: format!(
            "{} of {} source files sent. {} already on the server.",
            t.uploaded_files,
            t.files,
            t.files.saturating_sub(t.uploaded_files)
        ),
        empty: "No transfers were recorded.",
        columns: Columns::new([
            Column::growing("0", "Transfer", size.project),
            Column::new("1", "Seconds", size.time).right(),
            Column::new("2", "Bytes", size.detail).right(),
            Column::new("3", "Files", size.number).right(),
        ]),
        ..Grid::default()
    };
    let mut phase = |name: &str, time: Option<u64>, size: Option<u64>, count: Option<u64>| {
        grid.rows.push(vec![
            Field::text(name),
            time.map_or_else(
                || Field::text(MISSING),
                |ms| Field::number(format!("{}.{:03}", ms / 1000, ms % 1000), ms),
            ),
            size.map_or_else(|| Field::text(MISSING), |n| Field::number(n.to_string(), n)),
            count.map_or_else(|| Field::text(MISSING), |n| Field::number(n.to_string(), n)),
        ]);
    };
    phase(
        "Scan source",
        Some(t.scan_ms),
        Some(t.source_bytes),
        Some(t.files),
    );
    phase(
        "Uploaded",
        Some(t.upload_ms),
        Some(t.uploaded_bytes),
        Some(t.uploaded_files),
    );
    phase("Prepare files on server", Some(t.prepare_ms), None, None);
    let cargo = item
        .report
        .as_ref()
        .filter(|_| !doma_build_server::folder::is_task(&item.args));
    if let Some(r) = cargo {
        phase(
            if r.fetch_reused {
                "Dependencies already available"
            } else {
                "Resolve and download dependencies"
            },
            Some(r.fetch_ms),
            None,
            None,
        );
        phase(
            "Check dependencies and reuse cached files",
            r.dependency_check_ms,
            Some(r.seeded_bytes),
            None,
        );
    }
    phase(
        "Downloaded",
        Some(t.download_ms),
        Some(t.downloaded_bytes),
        Some(t.downloaded_files),
    );
    if let Some(r) = cargo {
        for name in &r.downloads {
            phase(&format!("Downloaded · {name}"), None, None, None);
        }
        grid.foot = "Cargo reports downloaded crates by name. The dependency time includes version resolution.".into();
    }
    grid
}

fn comparison(old: &Record, new: &Record) -> Grid {
    let size = &Look::built_in().size.builds;
    let rows = report::compare(old, new)
        .into_iter()
        .map(|diff| {
            vec![
                Field::text(&diff.title),
                Field::number(diff.unit.format(diff.old), diff.old),
                Field::number(diff.unit.format(diff.new), diff.new),
                Field::number(diff.change(), i128::from(diff.new) - i128::from(diff.old)),
            ]
        })
        .collect();
    Grid {
        note: report::explanation(old, new),
        foot: "For repeated processes, the longest run of each is shown. Overlapping times do not add up to the total.".into(),
        columns: Columns::new([
            Column::growing("0", "Measure", size.title),
            Column::new("1", "Other build", size.machine).right(),
            Column::new("2", "This build", size.machine).right(),
            Column::new("3", "Change", size.machine).right(),
        ]),
        rows,
        ..Grid::default()
    }
}
