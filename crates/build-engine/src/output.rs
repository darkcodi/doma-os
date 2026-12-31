//! Cargo's documented JSON messages describe outputs and reused units. Cargo renders
//! diagnostics itself in human mode. The user's test output remains a byte stream,
//! even when one of its lines happens to look like a Cargo message.

use crate::request::{Request, read, regular, relative};
use crate::{Artifact, Event, Report, Span, Suite, Test, Unit};
use anyhow::Result;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

mod nextest;
mod progress;

const MAX_UNITS: usize = 32_768;
const MAX_TESTS: usize = 100_000;

#[derive(Default)]
pub(crate) struct Output {
    pub report: Report,
    pub(crate) registry: crate::seed::Units,
    files: BTreeMap<PathBuf, (bool, Option<bool>)>,
    libraries: BTreeMap<PathBuf, PathBuf>,
    pub(crate) finished: bool,
    suite: String,
    progress: progress::Progress,
    nextest_suites: BTreeMap<(String, String, String), usize>,
    active_suite: Option<usize>,
}

fn string(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}

// Some nightly Cargo builds only report the hash-suffixed .rlib under
// build/<package>/<hash>/out. Restore the usual name for a requested local
// library, never for all of its transitive dependencies.
fn requested_library(request: &Request, message: &Value) -> bool {
    let Some(path) = message["manifest_path"]
        .as_str()
        .and_then(|s| Path::new(s).strip_prefix("/workspace").ok())
    else {
        return false;
    };
    let package = message["package_id"].as_str().unwrap_or_default();
    let Some(id) = package
        .strip_prefix("path+file:///workspace")
        .and_then(|s| s.rsplit_once('#').map(|(_, id)| id))
    else {
        return false;
    };
    let mut args = request
        .args
        .iter()
        .map(String::as_str)
        .take_while(|s| *s != "--");
    let mut named = false;
    while let Some(arg) = args.next() {
        if matches!(arg, "--workspace" | "--all") {
            return true;
        }
        let wanted = match arg {
            "-p" | "--package" => args.next(),
            _ => arg
                .strip_prefix("--package=")
                .or_else(|| arg.strip_prefix("-p")),
        };
        if let Some(name) = wanted {
            named = true;
            if name == id || Some(name) == id.split('@').next() {
                return true;
            }
        }
    }
    !named && request.manifest == path
}

fn plain(bytes: &[u8]) -> String {
    let mut in_color = false;
    String::from_utf8_lossy(bytes)
        .trim()
        .chars()
        .filter(|&ch| {
            if ch == '\x1b' {
                in_color = true;
            }
            if !in_color {
                return true;
            }
            if ch == 'm' {
                in_color = false;
            }
            false
        })
        .collect()
}

impl Output {
    pub fn update(
        &mut self,
        request: &Request,
        serial: bool,
        update: crate::process::Update,
        emit: &mut impl FnMut(Event) -> Result<()>,
    ) -> Result<()> {
        use crate::process::Update;
        match update {
            Update::Line(err, bytes, time) => {
                self.line(request, err, bytes, if serial { time } else { None }, emit)
            }
            Update::Usage(sample) => emit(Event::Usage(sample)),
        }
    }

    pub fn line(
        &mut self,
        request: &Request,
        err: bool,
        bytes: Vec<u8>,
        measured: Option<u64>,
        emit: &mut impl FnMut(Event) -> Result<()>,
    ) -> Result<()> {
        if err {
            if bytes.len() <= 8192 {
                let text = plain(&bytes);
                if !self.finished
                    && bytes.ends_with(b"\r")
                    && let Some((done, total)) = progress::building(&text)
                {
                    return self.progress.units(done, total, emit);
                }
                if let Some(name) = text.strip_prefix("Downloaded ")
                    && self.report.downloads.len() < MAX_UNITS
                {
                    self.report.downloads.push(name.to_string());
                }
                if request.tests
                    && let Some(suite) = text
                        .strip_prefix("Running ")
                        .or_else(|| text.strip_prefix("Doc-tests "))
                {
                    self.suite = suite.to_string();
                }
            }
            return emit(Event::Stderr(bytes));
        }
        if (request.nextest || request.automatic)
            && bytes.first() == Some(&b'{')
            && let Ok(value) = serde_json::from_slice::<Value>(&bytes)
            && matches!(value["type"].as_str(), Some("suite" | "test"))
        {
            let before = self.report.tests.len();
            if self.nextest(&value) {
                self.progress.start(value["test_count"].as_u64(), emit)?;
            } else if self.report.tests.len() > before {
                self.progress.test(emit)?;
            }
            if !request.test_json {
                return Ok(());
            }
            return emit(Event::Stdout(bytes));
        }
        if !self.finished
            && bytes.first() == Some(&b'{')
            && let Ok(value) = serde_json::from_slice::<Value>(&bytes)
            && let Some(reason) = value["reason"].as_str()
        {
            self.registry.message(&value);
            match reason {
                "compiler-artifact" => self.artifact(request, &value),
                "build-finished" => self.finished = true,
                "compiler-message" | "build-script-executed" => {}
                _ => return emit(Event::Stdout(bytes)),
            }
            if !request.json {
                return Ok(());
            }
        } else if request.tests && bytes.len() <= 8192 {
            let text = plain(&bytes);
            let before = self.report.tests.len();
            self.test(&text, measured);
            if let Some(count) = text
                .strip_prefix("running ")
                .and_then(|rest| rest.split_once(' '))
                .filter(|(_, word)| matches!(*word, "test" | "tests"))
                .and_then(|(number, _)| number.parse().ok())
            {
                self.progress.start(Some(count), emit)?;
            } else if self.report.tests.len() > before {
                self.progress.test(emit)?;
            }
        }
        emit(Event::Stdout(bytes))
    }

    fn artifact(&mut self, request: &Request, message: &Value) {
        if self.report.units.len() >= MAX_UNITS {
            return;
        }
        let target = &message["target"];
        let kind = string(&target["kind"][0]);
        self.report.units.push(Unit {
            package: string(&message["package_id"]),
            name: string(&target["name"]),
            kind: kind.clone(),
            features: message["features"]
                .as_array()
                .into_iter()
                .flatten()
                .map(string)
                .collect(),
            fresh: message["fresh"].as_bool().unwrap_or_default(),
        });
        if request.check
            || (request.tests && !request.no_run)
            || kind == "custom-build"
            || kind == "proc-macro"
        {
            return;
        }
        let executable = message["executable"].as_str();
        let paths = message["filenames"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str);
        for path in paths.chain(executable) {
            let Ok(name) = Path::new(path).strip_prefix("/target") else {
                continue;
            };
            if !relative(name) {
                continue;
            }
            let binary = Some(path) == executable;
            let library = matches!(
                name.extension().and_then(|s| s.to_str()),
                Some("rlib" | "so" | "a" | "dwp" | "dbg")
            );
            // Dependencies can be under deps/ or build/<crate>/<hash>/out depending
            // on Cargo's version. Only the final outputs belong on the laptop.
            let public = name
                .parent()
                .and_then(Path::file_name)
                .is_some_and(|dir| dir != "deps" && dir != "out");
            if (binary && (public || request.no_run))
                || (library && (public || name.extension().is_some_and(|s| s == "so")))
            {
                self.files.insert(
                    name.to_path_buf(),
                    (binary, message["profile"]["debug_assertions"].as_bool()),
                );
            } else if !public
                && !request.tests
                && !request.release
                && request.targets.is_empty()
                && name.extension().is_some_and(|ext| ext == "rlib")
                && name.parent().is_some_and(|folder| folder.ends_with("out"))
                && requested_library(request, message)
                && let Some(lib) = target["name"].as_str()
                && !lib.is_empty()
                && lib.chars().all(|c| c.is_alphanumeric() || c == '_')
            {
                let destination = PathBuf::from(format!("debug/lib{lib}.rlib"));
                self.libraries.insert(destination, name.into());
            }
        }
    }

    fn test(&mut self, text: &str, measured: Option<u64>) {
        if self.report.tests.len() >= MAX_TESTS {
            return;
        }
        if let Some(line) = text.strip_prefix("test ")
            && let Some((name, answer)) = line.rsplit_once(" ... ")
        {
            let result = match answer.split_whitespace().next() {
                Some("ok") => "passed",
                Some("FAILED") => "failed",
                Some("ignored" | "ignored,") => "ignored",
                _ => return,
            };
            let elapsed_ms = answer
                .rsplit_once('<')
                .and_then(|(_, rest)| rest.strip_suffix("s>"))
                .and_then(|v| v.parse::<f64>().ok())
                .map(|v| (v * 1000.0).round() as u64);
            self.report.tests.push(Test {
                suite: self.suite.clone(),
                name: name.to_string(),
                result: result.into(),
                observed: elapsed_ms.is_none() && measured.is_some() && result != "ignored",
                elapsed_ms: elapsed_ms.or(measured.filter(|_| result != "ignored")),
            });
        } else if let Some(line) = text.strip_prefix("test result: ") {
            let parts: Vec<_> = line.split_whitespace().collect();
            let count = |word: &str| {
                parts
                    .windows(2)
                    .find(|pair| pair[1].trim_end_matches(';') == word)
                    .and_then(|pair| pair[0].parse().ok())
                    .unwrap_or(0)
            };
            let time = parts
                .last()
                .and_then(|s| s.strip_suffix('s'))
                .and_then(|s| s.parse::<f64>().ok());
            if self.report.suites.len() < MAX_UNITS {
                self.report.suites.push(Suite {
                    name: self.suite.clone(),
                    passed: count("passed"),
                    failed: count("failed"),
                    ignored: count("ignored"),
                    filtered: count("filtered"),
                    measured: count("measured"),
                    elapsed_ms: time.map(|t| (t * 1000.0).round() as u64),
                });
            }
        } else if text.starts_with('{')
            && let Ok(json) = serde_json::from_str::<Value>(text)
            && json["type"] == "test"
            && let Some(event) = json["event"].as_str()
        {
            let result = match event {
                "ok" => "passed",
                "failed" => "failed",
                "ignored" => "ignored",
                _ => return,
            };
            self.report.tests.push(Test {
                suite: self.suite.clone(),
                name: string(&json["name"]),
                observed: false,
                result: result.into(),
                elapsed_ms: json["exec_time"]
                    .as_f64()
                    .map(|n| (n * 1000.0).round() as u64),
            });
        }
    }

    pub fn telemetry(&mut self, dir: &Path) {
        if let Some(bytes) = read(dir, Path::new("spans"), 16 * 1024 * 1024) {
            for line in bytes.split(|b| *b == b'\n').take(MAX_TESTS) {
                if let Ok(span) = serde_json::from_slice::<Span>(line) {
                    self.report.spans.push(span);
                }
            }
            self.report.spans.sort_by_key(|s| s.start_ms);
        }
        if let Some(bytes) = read(dir, Path::new("cache"), 1024 * 1024)
            && let Ok(json) = serde_json::from_slice::<Value>(&bytes)
        {
            let stats = &json["stats"];
            let count = |key: &str| {
                stats[key]["counts"]
                    .as_object()
                    .into_iter()
                    .flat_map(|obj| obj.values())
                    .filter_map(Value::as_u64)
                    .fold(0u64, u64::saturating_add)
            };
            self.report.cache_hits = self.report.cache_hits.saturating_add(count("cache_hits"));
            self.report.cache_misses = self
                .report
                .cache_misses
                .saturating_add(count("cache_misses"));
            self.report.cache_bypasses = self
                .report
                .cache_bypasses
                .saturating_add(stats["non_cacheable_compilations"].as_u64().unwrap_or(0));
        }
    }

    pub fn artifacts(&mut self, target: &Path, timings: bool) -> Vec<Artifact> {
        if timings {
            self.files.insert(
                PathBuf::from("cargo-timings/cargo-timing.html"),
                (false, None),
            );
        }
        let mut artifacts = Vec::new();
        for (relative, source) in std::mem::take(&mut self.libraries) {
            if !self.files.contains_key(&relative) && regular(target, &source).is_some() {
                artifacts.push(Artifact {
                    relative,
                    source: Some(source),
                    executable: false,
                    debug_assertions: None,
                });
            }
        }
        artifacts.extend(std::mem::take(&mut self.files).into_iter().filter_map(
            |(relative, (executable, debug_assertions))| {
                regular(target, &relative)?;
                Some(Artifact {
                    relative,
                    source: None,
                    executable,
                    debug_assertions,
                })
            },
        ));
        artifacts
    }

    pub fn account(&mut self, mut span: Span, dir: &Path) {
        let usage = read(dir, Path::new(&span.kind), 128)
            .and_then(|bytes| serde_json::from_slice::<(u64, u64, bool)>(&bytes).ok());
        // Measurements describe this phase and all its descendants. Timeline
        // entries for rustc, linkers and tests overlap and are never added here.
        let (cpu, peak, complete) = usage.unwrap_or_default();
        span.cpu_ms = cpu;
        span.peak_kib = peak;
        self.report.cpu_incomplete |= !complete;
        self.report.status = span.status;
        self.report.cpu_ms = self.report.cpu_ms.saturating_add(span.cpu_ms);
        self.report.peak_kib = self.report.peak_kib.max(span.peak_kib);
        self.report.spans.push(span);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn folder_preserves_cargos_actual_debug_assertions_for_each_executable() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let target = root.path().join("target");
        std::fs::create_dir_all(target.join("debug"))?;
        std::fs::write(root.path().join("Cargo.toml"), "[workspace]")?;
        let request = Request::parse(&crate::Job {
            workspace: root.path().into(),
            target: target.clone(),
            args: vec!["build".into()],
            ..Default::default()
        })?;
        let mut output = Output::default();
        for (name, debug) in [("a", Some(false)), ("b", Some(true)), ("c", None)] {
            std::fs::write(target.join("debug").join(name), b"executable")?;
            let message = serde_json::json!({
                "target":{"kind":["bin"],"name":name},
                "profile":{"debug_assertions":debug},
                "executable":format!("/target/debug/{name}"),
            });
            output.artifact(&request, &message);
        }
        let programs = output.artifacts(&target, false);
        assert_eq!(
            programs
                .iter()
                .map(|item| item.debug_assertions)
                .collect::<Vec<_>>(),
            [Some(false), Some(true), None]
        );
        Ok(())
    }

    #[test]
    fn test_reports_preserve_outcomes_and_never_invent_durations() {
        let mut output = Output::default();
        output.test("test fast ... ok", None);
        output.test("test called ... ignored, depends on a real printer", None);
        output.test("test slow ... FAILED <1.25s>", Some(1242));
        output.test("test result: FAILED. 1 passed; 1 failed; 1 ignored; 0 measured; 8 filtered out; finished in 1.26s", None);
        assert_eq!(output.report.tests.len(), 3);
        assert_eq!(output.report.tests[0].elapsed_ms, None);
        assert_eq!(output.report.tests[2].elapsed_ms, Some(1250));
        let suite = &output.report.suites[0];
        assert_eq!(
            (suite.passed, suite.failed, suite.ignored, suite.filtered),
            (1, 1, 1, 8)
        );
        assert_eq!(suite.elapsed_ms, Some(1260));
    }
}
