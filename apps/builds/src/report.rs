//! One build, read in different ways. CPU times and spans can overlap. A missing
//! measurement is different from a measurement of zero milliseconds.

use doma_build_engine::{Report, Span, Suite};
use doma_build_server::Record;
use jiff::{Timestamp, ZonedDateTime};
use std::collections::BTreeMap;

pub const MISSING: &str = "—";

pub fn duration(ms: u64) -> String {
    match ms {
        0..1000 => format!("{ms} ms"),
        1000..60_000 => format!("{:.2} s", ms as f64 / 1000.0),
        60_000..3_600_000 => format!("{}m {:02}s", ms / 60_000, ms / 1000 % 60),
        _ => format!(
            "{}h {:02}m {:02}s",
            ms / 3_600_000,
            ms / 60_000 % 60,
            ms / 1000 % 60
        ),
    }
}

pub fn bytes(n: u64) -> String {
    if n < 1024 {
        return format!("{n} B");
    }
    let unit = (n.ilog2() / 10).min(4);
    let amount = n as f64 / (1_u64 << (unit * 10)) as f64;
    format!(
        "{amount:.1} {}",
        ["B", "KiB", "MiB", "GiB", "TiB"][unit as usize]
    )
}

pub fn when(item: &Record, now: &ZonedDateTime, full: bool) -> String {
    let Ok(at) = Timestamp::from_millisecond(item.started_ms as i64) else {
        return MISSING.into();
    };
    let at = at.to_zoned_datetime(now.time_zone().clone());
    let format = if full {
        "%-d %b %Y, %H:%M:%S"
    } else if now.date() == at.date() {
        "%H:%M:%S"
    } else {
        "%-d %b, %H:%M:%S"
    };
    at.strftime(format).to_string()
}

/// Lossless display and copy of already redacted arguments, including empty ones.
pub fn command(args: &[String]) -> String {
    if doma_build_server::folder::is_task(args) {
        return doma_build_server::folder::TASK.into();
    }
    let args = arguments(args.iter());
    if args.is_empty() {
        "cargo".into()
    } else {
        format!("cargo {args}")
    }
}

pub(super) fn arguments<'a>(args: impl Iterator<Item = &'a String>) -> String {
    let mut line = String::new();
    for arg in args {
        if !line.is_empty() {
            line.push(' ');
        }
        if !arg.is_empty()
            && arg
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_=./+:,@%".contains(&b))
        {
            line.push_str(arg);
        } else {
            line.push('\'');
            line.push_str(&arg.replace('\'', "'\\''"));
            line.push('\'');
        }
    }
    line
}

pub fn status(item: &Record) -> &str {
    match item.status {
        None if item.stage.is_empty() => "Starting",
        None => &item.stage,
        Some(0) => "Finished",
        Some(130) if item.stage == "Interrupted" => "Interrupted",
        Some(130) => "Cancelled",
        Some(_) => "Failed",
    }
}

pub fn state_icon(item: &Record) -> &'static str {
    match item.status {
        None => "time",
        Some(0) => "ok",
        Some(130) => "svc-stop",
        Some(_) => "error",
    }
}

pub fn counts(r: &Report) -> (usize, usize) {
    let fresh = r.units.iter().filter(|unit| unit.fresh).count();
    (r.units.len() - fresh, fresh)
}

/// Linux reports the highest resident set size of one process. Processes
/// needn't reach their peaks at the same time.
pub fn peak_kib(r: &Report) -> u64 {
    r.spans
        .iter()
        .fold(r.peak_kib, |peak, s| peak.max(s.peak_kib))
}

/// Some older reports only measured the outer launcher. A process using more
/// CPU than the entire job means the total is incomplete. Nested spans (for
/// example a compile and its linker) cannot safely be added together.
pub fn cpu_ms(r: &Report) -> Option<u64> {
    if r.cpu_incomplete {
        return None;
    }
    r.spans
        .iter()
        .all(|s| s.cpu_ms <= r.cpu_ms)
        .then_some(r.cpu_ms)
}

pub fn totals(r: &Report) -> Suite {
    let mut totals = Suite::default();
    if r.suites.is_empty() {
        for case in &r.tests {
            match case.result.as_str() {
                "passed" => totals.passed += 1,
                "failed" => totals.failed += 1,
                "ignored" => totals.ignored += 1,
                _ => {}
            }
        }
    } else {
        for s in &r.suites {
            totals.passed += s.passed;
            totals.failed += s.failed;
            totals.ignored += s.ignored;
            totals.filtered += s.filtered;
            totals.measured += s.measured;
        }
    }
    totals
}

pub fn time_steps(item: &Record) -> Vec<(&'static str, u64)> {
    let transfer = &item.transfer;
    let folder = doma_build_server::folder::is_task(&item.args);
    // The Folder report can arrive before the transfers do. The source
    // and returned programs each have at least one file, even on a cache hit.
    let partial = folder && item.report.is_some() && item.status != Some(0);
    let mut steps = Vec::new();
    if !partial || transfer.files != 0 {
        steps.extend([
            ("Find changes", transfer.scan_ms),
            ("Send source", transfer.upload_ms),
            ("Prepare files", transfer.prepare_ms),
        ]);
    }
    if let Some(r) = item.report.as_ref() {
        steps.push(("In queue", r.queued_ms));
        if folder {
            steps.push(("Build programs", r.build_ms));
        } else {
            steps.push((
                "Get dependencies",
                r.fetch_ms
                    .saturating_add(r.dependency_check_ms.unwrap_or_default()),
            ));
            steps.push(("Build and test", r.build_ms));
        }
    }
    if !partial || transfer.downloaded_files != 0 {
        steps.push(("Return files", transfer.download_ms));
    }
    steps
}

pub fn step_name(kind: &str, name: &str) -> String {
    let title = match kind {
        "rustc" => "Compile",
        "cc" => "C compiler",
        "cargo" => "Cargo",
        "fetch" => "Dependencies",
        "link" => "Link",
        "test" => "Test",
        "rustdoc" => "Rustdoc",
        "doctest" => "Doc tests",
        "Nix" if !name.is_empty() => return name.into(),
        other => other,
    };
    if name.is_empty() || name.eq_ignore_ascii_case(kind) {
        title.into()
    } else {
        format!("{title} · {name}")
    }
}

pub fn longest<'a>(r: &'a Report, kind: &str) -> Option<&'a Span> {
    r.spans
        .iter()
        .filter(|s| s.kind == kind)
        .max_by_key(|s| s.elapsed_ms)
}

pub fn case_time(ms: Option<u64>, observed: bool) -> String {
    let Some(ms) = ms else { return MISSING.into() };
    let time = if ms == 0 {
        "<1 ms".to_owned()
    } else {
        duration(ms)
    };
    if observed { format!("~{time}") } else { time }
}

#[derive(Clone, Copy, Debug)]
pub enum Unit {
    Time,
    Bytes,
    Count,
}

impl Unit {
    pub fn format(self, n: u64) -> String {
        match self {
            Self::Time => duration(n),
            Self::Bytes => bytes(n),
            Self::Count => n.to_string(),
        }
    }
}

#[derive(Debug)]
pub struct Difference {
    pub title: String,
    pub old: u64,
    pub new: u64,
    pub unit: Unit,
}

impl Difference {
    pub fn change(&self) -> String {
        let sign = match self.new.cmp(&self.old) {
            std::cmp::Ordering::Equal => return MISSING.into(),
            std::cmp::Ordering::Greater => "+",
            std::cmp::Ordering::Less => "−",
        };
        format!("{sign}{}", self.unit.format(self.new.abs_diff(self.old)))
    }
}

/// Compare analogous stages and the longest invocation of each named tool.
/// If the same crate was compiled for several targets they can overlap in time.
pub fn compare(old: &Record, new: &Record) -> Vec<Difference> {
    use Unit::*;
    let mut rows = vec![];
    let mut add = |title: &str, unit, old, new| {
        rows.push(Difference {
            title: title.to_owned(),
            unit,
            old,
            new,
        })
    };
    add("Total time", Time, old.elapsed_ms, new.elapsed_ms);
    let previous: BTreeMap<_, _> = time_steps(old).into_iter().collect();
    for (name, value) in time_steps(new) {
        if let Some(before) = previous.get(name) {
            add(name, Time, *before, value);
        }
    }
    add(
        "Source files sent",
        Count,
        old.transfer.uploaded_files,
        new.transfer.uploaded_files,
    );
    add(
        "Source sent",
        Bytes,
        old.transfer.uploaded_bytes,
        new.transfer.uploaded_bytes,
    );
    add(
        "Files returned",
        Bytes,
        old.transfer.downloaded_bytes,
        new.transfer.downloaded_bytes,
    );
    if let (Some(a), Some(b)) = (&old.report, &new.report) {
        if let (Some(first), Some(second)) = (cpu_ms(a), cpu_ms(b)) {
            add("CPU time", Time, first, second);
        }
        add(
            "Peak memory per process",
            Bytes,
            peak_kib(a).saturating_mul(1024),
            peak_kib(b).saturating_mul(1024),
        );
        add(
            "Targets built",
            Count,
            counts(a).0 as u64,
            counts(b).0 as u64,
        );
        add(
            "Targets up to date",
            Count,
            counts(a).1 as u64,
            counts(b).1 as u64,
        );
        add("Compiler cache hits", Count, a.cache_hits, b.cache_hits);
        add(
            "Compiler cache misses",
            Count,
            a.cache_misses,
            b.cache_misses,
        );
        add(
            "Crates downloaded",
            Count,
            a.downloads.len() as u64,
            b.downloads.len() as u64,
        );
        let (first, second) = (totals(a), totals(b));
        if !a.suites.is_empty()
            || !b.suites.is_empty()
            || !a.tests.is_empty()
            || !b.tests.is_empty()
        {
            add("Passed tests", Count, first.passed, second.passed);
            add("Failed tests", Count, first.failed, second.failed);
            add("Ignored tests", Count, first.ignored, second.ignored);
        }
        // A Folder build may come from a server that didn't record Nix
        // activities. Only compare those the two servers both timed.
        let folder = doma_build_server::folder::is_task(&old.args)
            || doma_build_server::folder::is_task(&new.args);
        let mut spans = BTreeMap::new();
        for (index, r) in [a, b].into_iter().enumerate() {
            for span in r
                .spans
                .iter()
                .filter(|s| !matches!(s.kind.as_str(), "cargo" | "fetch"))
            {
                let pair = spans.entry((&span.kind, &span.name)).or_insert([None; 2]);
                pair[index] = pair[index].max(Some(span.elapsed_ms));
            }
        }
        let mut changes = Vec::from_iter(spans.into_iter().filter_map(|(step, [a, b])| {
            if folder && (a.is_none() || b.is_none()) {
                return None;
            }
            let (a, b) = (a.unwrap_or_default(), b.unwrap_or_default());
            (a != b).then_some((step, [a, b]))
        }));
        changes.sort_by_key(|(_, [a, b])| std::cmp::Reverse(a.abs_diff(*b)));
        for ((kind, name), [before, after]) in changes {
            add(&step_name(kind, name), Time, before, after);
        }
    }
    rows
}

/// Use comparable phases only. A longer process could have run in parallel with another.
pub fn explanation(old: &Record, new: &Record) -> String {
    if new.elapsed_ms == old.elapsed_ms {
        return "Both builds took the same time.".into();
    }
    let slower = new.elapsed_ms > old.elapsed_ms;
    let total = duration(new.elapsed_ms.abs_diff(old.elapsed_ms));
    let before: BTreeMap<_, _> = time_steps(old).into_iter().collect();
    let biggest = time_steps(new)
        .into_iter()
        .filter_map(|(name, ms)| {
            let then = *before.get(name)?;
            (ms != then && (ms > then) == slower).then_some((ms.abs_diff(then), name))
        })
        .max();
    let direction = if slower { "longer" } else { "less" };
    let mut words = format!("This build took {total} {direction}.");
    if let Some((amount, name)) = biggest {
        words.push_str(&format!(
            " The largest change was in “{name}” ({} {direction}).",
            duration(amount)
        ));
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn copy_keeps_each_argument_together() {
        assert_eq!(
            command(&["test".into(), "--".into(), "Alex's name".into(), "".into()]),
            "cargo test -- 'Alex'\\''s name' ''"
        );
    }

    #[test]
    fn a_launcher_can_report_less_work_than_its_children() {
        let mut r = Report {
            cpu_ms: 2,
            peak_kib: 52_000,
            spans: vec![
                Span {
                    kind: "rustc".into(),
                    cpu_ms: 263,
                    peak_kib: 176_000,
                    ..Span::default()
                },
                Span {
                    kind: "link".into(),
                    cpu_ms: 146,
                    peak_kib: 30_000,
                    ..Span::default()
                },
            ],
            ..Report::default()
        };
        assert_eq!(peak_kib(&r), 176_000);
        assert_eq!(cpu_ms(&r), None);
        r.cpu_ms = 300;
        assert_eq!(cpu_ms(&r), Some(300));
        r.cpu_incomplete = true;
        assert_eq!(cpu_ms(&r), None);
    }

    #[test]
    fn dependency_time_counts_the_cache_check_and_cargo_fetch_once() {
        let mut item = Record {
            report: Some(Report {
                fetch_ms: 83,
                ..Report::default()
            }),
            ..Record::default()
        };
        let time = |item: &Record| {
            time_steps(item)
                .into_iter()
                .find(|(title, _)| *title == "Get dependencies")
                .unwrap()
                .1
        };
        assert_eq!(time(&item), 83);
        item.report.as_mut().unwrap().dependency_check_ms = Some(12);
        assert_eq!(time(&item), 95);
        item.report.as_mut().unwrap().fetch_ms = 0;
        assert_eq!(time(&item), 12);
    }

    #[test]
    fn a_folder_report_can_arrive_before_the_transfer_times() {
        let mut item = Record {
            args: vec![doma_build_server::folder::TASK.into()],
            report: Some(Report {
                build_ms: 780,
                ..Report::default()
            }),
            ..Record::default()
        };
        assert_eq!(
            time_steps(&item),
            [("In queue", 0), ("Build programs", 780)]
        );
        item.transfer.files = 3;
        let steps = time_steps(&item);
        assert_eq!(steps[1], ("Send source", 0));
        assert_eq!(steps.last(), Some(&("Build programs", 780)));
    }

    #[test]
    fn folder_comparisons_need_a_measurement_from_both_runs() {
        let mut old = Record {
            args: vec![doma_build_server::folder::TASK.into()],
            report: Some(Report::default()),
            ..Record::default()
        };
        let mut new = old.clone();
        let mut build = Span {
            kind: "Build".into(),
            name: "doma-calculator".into(),
            elapsed_ms: 400,
            ..Span::default()
        };
        new.report.as_mut().unwrap().spans.push(build.clone());
        let change = |old: &Record| {
            compare(old, &new)
                .into_iter()
                .find(|d| d.title == "Build · doma-calculator")
                .map(|d| d.change())
        };
        assert_eq!(change(&old), None);
        build.elapsed_ms = 250;
        old.report.as_mut().unwrap().spans.push(build);
        assert_eq!(change(&old).as_deref(), Some("+150 ms"));
    }

    #[test]
    fn two_compilations_can_overlap_and_both_contain_the_linker() {
        let mut old = Record {
            elapsed_ms: 2000,
            report: Some(Report::default()),
            ..Record::default()
        };
        old.report.as_mut().unwrap().build_ms = 1800;
        let mut new = old.clone();
        new.elapsed_ms = 2500;
        let r = new.report.as_mut().unwrap();
        r.build_ms = 2300;
        for (kind, ms) in [("rustc", 1800), ("rustc", 1900), ("link", 900)] {
            r.spans.push(Span {
                name: "mail".into(),
                kind: kind.into(),
                elapsed_ms: ms,
                ..Span::default()
            });
        }
        let changes = compare(&old, &new);
        assert_eq!(changes[0].change(), "+500 ms");
        assert_eq!(
            changes
                .iter()
                .find(|c| c.title == "Compile · mail")
                .unwrap()
                .new,
            1900
        );
        assert!(explanation(&old, &new).contains("Build and test"));
        assert_eq!(case_time(None, false), MISSING);
        assert_eq!(case_time(Some(0), false), "<1 ms");
        assert_eq!(case_time(Some(60), true), "~60 ms");
    }
}
