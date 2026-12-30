//! Live work and history share a selection by job ID. An index is meaningful
//! only within its list and only for the event that supplied it.

use crate::{LIST, LIVE, MAIN, Message, Monitor, News, report};
use doma_build_server::Record;
use doma_toolkit::{Columns, Cx};
use std::cmp::Ordering;
use std::time::Instant;

pub(super) mod view;

fn queued(job: &Record) -> bool {
    job.status.is_none()
        && matches!(
            job.stage.as_str(),
            "Waiting for the build server" | "Waiting for the worktree" | "Queued"
        )
}

fn compare(a: &Record, b: &Record, columns: &Columns) -> Ordering {
    let (by, reverse) = columns.sort().unwrap_or(("started", true));
    let order = match by {
        "project" => a.project.cmp(&b.project),
        "args" => a.args.cmp(&b.args),
        "branch" => a.branch.cmp(&b.branch),
        "server" => a.server.cmp(&b.server),
        "client" => a.client.cmp(&b.client),
        "status" => report::status(a).cmp(report::status(b)),
        "time" => a.elapsed_ms.cmp(&b.elapsed_ms),
        "cpu" | "ram" => {
            let measure = |r: &Record| {
                r.usage.and_then(|s| {
                    if by == "cpu" {
                        s.cpu_hundredths
                    } else {
                        s.memory_bytes
                    }
                })
            };
            match (measure(a), measure(b)) {
                (Some(x), Some(y)) => x.cmp(&y),
                (x, y) => return y.is_some().cmp(&x.is_some()),
            }
        }
        _ => a.started_ms.cmp(&b.started_ms),
    };
    let order = if reverse { order.reverse() } else { order };
    order
        .then_with(|| b.started_ms.cmp(&a.started_ms))
        .then_with(|| a.id.cmp(&b.id))
}

impl Monitor {
    pub(super) fn sort(&mut self) {
        let live = &self.live_columns;
        let history = &self.columns;
        self.records.sort_by(|a, b| {
            a.status
                .is_some()
                .cmp(&b.status.is_some())
                .then_with(|| queued(a).cmp(&queued(b)))
                .then_with(|| compare(a, b, if a.status.is_none() { live } else { history }))
        });
    }

    pub(super) fn jobs(&self, list: &str) -> &[Record] {
        let at = self.records.partition_point(|r| r.status.is_none());
        match list {
            LIVE => &self.records[..at],
            LIST => &self.records[at..],
            _ => &[],
        }
    }

    pub(super) fn reveal_selection(&self, cx: &mut Cx<Message>) {
        for id in [LIVE, LIST] {
            if let Some(at) = self
                .jobs(id)
                .iter()
                .position(|r| Some(&r.id) == self.current.as_ref())
            {
                cx.reveal(MAIN, id, at);
                break;
            }
        }
    }

    pub(super) fn change_columns(&mut self, id: &str, columns: Columns, cx: &mut Cx<Message>) {
        let live = id == LIVE;
        let current = if live {
            &mut self.live_columns
        } else {
            &mut self.columns
        };
        let mut saved = current.saved();
        // Widths fitted to a small window are temporary. Sorting must not
        // save them, and a drag must not forget columns omitted for space.
        if current.sort() != columns.sort() {
            let (key, back) = columns.sort().unwrap_or(("started", true));
            saved["sort"] = key.into();
            saved["backwards"] = back.into();
        } else {
            for column in columns.shown().filter(|col| !col.grows) {
                saved["widths"][&column.id] = column.width.into();
            }
        }
        *current = view::columns(live, false).restored(&saved);
        self.sort();
        self.layout_changed(cx);
        self.reveal_selection(cx);
    }

    /// Record the missing values before sorting so that a reading cannot
    /// expire partway through a comparison. Keep at most one effective wakeup.
    pub(super) fn readings(&mut self, cx: &mut Cx<Message>) {
        let now = Instant::now();
        let mut next = None;
        for job in self.records.iter_mut().filter(|r| r.status.is_none()) {
            job.usage = job.current_usage();
            if let Some(left) = job.usage_expires_in() {
                next = Some(next.map_or(left, |earlier: std::time::Duration| earlier.min(left)));
            }
        }
        if let Some(left) = next {
            let deadline = now + left;
            if self.expiry.is_none_or(|armed| deadline < armed) {
                self.expiry = Some(deadline);
                cx.after(left, Message(News::ReadingExpired(deadline)));
            }
        } else {
            self.expiry = None;
        }
        self.sort();
    }
}

/// Only these stages have a known denominator. The test count starts over
/// when the next suite begins.
fn progress(stage: &str) -> Option<(&'static str, u64, u64)> {
    let (phase, count) = stage.split_once(" · ")?;
    let (done, rest) = count.split_once(" of ")?;
    let (total, unit) = rest.split_once(' ')?;
    let label = match (phase, unit) {
        ("Building", "crate" | "crates") => "Compiling",
        ("Testing", "test" | "tests") => "Testing",
        _ => return None,
    };
    let (done, total) = (done.parse().ok()?, total.parse().ok()?);
    (total != 0 && done <= total).then_some((label, done, total))
}

/// The verb describes the request, not the current phase of the worker.
fn task(args: &[String]) -> (&'static str, &'static str, std::ops::Range<usize>) {
    if doma_build_server::folder::is_task(args) {
        return (doma_build_server::folder::TASK, "tray-build-hammer", 0..1);
    }
    let mut i = usize::from(args.first().is_some_and(|s| s.starts_with('+')));
    while let Some(arg) = args.get(i) {
        match arg.as_str() {
            "--" => break,
            "--config" | "--color" | "-Z" => i += 2,
            flag if flag.starts_with('-') => i += 1,
            "build" | "b" => return ("Build", "tray-build-hammer", i..i + 1),
            "check" | "c" => return ("Check", "search", i..i + 1),
            "clippy" => return ("Clippy", "code", i..i + 1),
            "run" | "r" => return ("Run", "svc-start", i..i + 1),
            "test" | "t" | "nextest" => {
                let end = i + if arg == "nextest"
                    && args
                        .get(i + 1)
                        .is_some_and(|verb| matches!(verb.as_str(), "run" | "r"))
                {
                    2
                } else {
                    1
                };
                if args[end..]
                    .iter()
                    .take_while(|s| *s != "--")
                    .any(|s| s == "--no-run")
                {
                    return ("Build tests", "tray-build-hammer", i..end);
                }
                return ("Test", "paste", i..end);
            }
            _ => break,
        }
    }
    ("Cargo", "terminal", 0..0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_jobs_show_queue_build_and_transfers_without_a_cargo_command() {
        let item = Record {
            args: vec![doma_build_server::folder::TASK.into()],
            report: Some(doma_build_engine::Report {
                queued_ms: 9,
                build_ms: 63,
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_eq!(task(&item.args).0, "Install from a folder");
        assert_eq!(report::command(&item.args), "Install from a folder");
        let steps = report::time_steps(&item);
        assert_eq!(
            &steps[3..],
            &[("In queue", 9), ("Build programs", 63), ("Return files", 0)]
        );
    }

    #[test]
    fn task_kind_is_independent_of_the_build_stage_and_test_arguments() {
        for (args, expected) in [
            ("+nightly --color auto t -- --no-run", "Test"),
            ("--config test b --tests", "Build"),
            ("test -p cli --no-run", "Build tests"),
            ("nextest run --no-run", "Build tests"),
            ("nextest r -p app", "Test"),
            ("c --tests", "Check"),
            ("clippy --all-targets", "Clippy"),
            ("run -- test", "Run"),
            ("-- test", "Cargo"),
        ] {
            let args = args
                .split_whitespace()
                .map(String::from)
                .collect::<Vec<_>>();
            assert_eq!(task(&args).0, expected);
        }
        assert_eq!(
            progress("Building · 12 of 47 crates"),
            Some(("Compiling", 12, 47))
        );
        assert_eq!(progress("Testing · 1 of 1 test"), Some(("Testing", 1, 1)));
        for stage in [
            "Testing · 1 of 0 tests",
            "Building · 9 of 8 crates",
            "Returning files",
        ] {
            assert!(progress(stage).is_none());
        }
    }
}
