//! These are real builds in isolated namespaces. The test never exposes its own
//! Cargo home, Git state, session bus, display, or credentials to the worker.

use anyhow::{Result, ensure};
use doma_build_engine::{Cancellation, Config, Engine, Event, Job, Outcome};
use std::fs;
use std::path::Path;
use tempfile::TempDir;

struct Fixture {
    dir: TempDir,
    engine: Engine,
}

impl Fixture {
    fn new() -> Result<Self> {
        let dir = tempfile::tempdir()?;
        let engine = Engine::new(
            dir.path().join("state"),
            Config {
                worker: Some(env!("CARGO_BIN_EXE_doma-build-worker").into()),
                processors: 2,
                parallel: 2,
                ..Config::default()
            },
        )?;
        Ok(Self { dir, engine })
    }

    fn project(&self, name: &str, source: &str) -> Result<Job> {
        let base = self.dir.path().canonicalize()?.join(name);
        let workspace = base.join("workspace");
        fs::create_dir_all(workspace.join("src"))?;
        fs::write(
            workspace.join("Cargo.toml"),
            format!("[package]\nname = '{name}'\nversion = '0.1.0'\nedition='2024'\n"),
        )?;
        fs::write(workspace.join("src/main.rs"), source)?;
        Ok(Job {
            workspace,
            target: base.join("target"),
            args: vec!["build".into(), "--offline".into()],
            ..Job::default()
        })
    }

    fn run(&self, job: &Job, status: i32) -> Result<(Outcome, String, String)> {
        let mut out = Vec::new();
        let mut err = Vec::new();
        let outcome = self.engine.run(job, &Cancellation::default(), |event| {
            match event {
                Event::Stdout(bytes) => out.extend(bytes),
                Event::Stderr(bytes) => err.extend(bytes),
                Event::Stage(_) => {}
            }
            Ok(())
        })?;
        let out = String::from_utf8_lossy(&out).into_owned();
        let err = String::from_utf8_lossy(&err).into_owned();
        ensure!(
            outcome.report.status == status,
            "wanted {status}, got {}\n{err}\n{out}",
            outcome.report.status
        );
        Ok((outcome, out, err))
    }
}

#[test]
fn real_build_returns_the_binary_and_lock_file_and_reuses_a_warm_target() -> Result<()> {
    let fixture = Fixture::new()?;
    let mut job = fixture.project("first", "fn main() { println!(\"hello\"); }")?;
    let (first, stdout, _) = fixture.run(&job, 0)?;
    assert!(stdout.is_empty(), "{stdout}");
    assert_eq!(first.locks.len(), 1);
    assert_eq!(first.locks[0].relative, Path::new("Cargo.lock"));
    assert!(!job.workspace.join("Cargo.lock").exists());
    assert_eq!(first.artifacts.len(), 1);
    let artifact = &first.artifacts[0];
    assert!(artifact.executable);
    assert_eq!(artifact.relative, Path::new("debug/first"));
    assert!(job.target.join(&artifact.relative).is_file());
    assert!(
        first
            .report
            .spans
            .iter()
            .any(|span| span.kind == "rustc" && span.name == "first"),
        "{:?}",
        first.report
    );
    assert!(
        first.report.spans.iter().any(|span| span.kind == "link"),
        "{:?}",
        first.report
    );
    fs::write(job.workspace.join("Cargo.lock"), &first.locks[0].contents)?;
    job.args.push("--message-format=json".into());
    let (second, json, _) = fixture.run(&job, 0)?;
    assert!(
        second
            .report
            .units
            .iter()
            .any(|unit| unit.name == "first" && unit.fresh),
        "{:?}",
        second.report
    );
    assert_eq!(second.artifacts.len(), 1);
    for line in json.lines() {
        let _: serde_json::Value = serde_json::from_str(line)?;
    }
    assert!(json.contains("/target/debug/first"), "{json}");
    fs::write(
        job.workspace.join("src/main.rs"),
        "fn main() { unknown(); }",
    )?;
    job.args.pop();
    job.args.push("--message-format=short".into());
    let (third, out, err) = fixture.run(&job, 101)?;
    assert!(err.contains("unknown") && out.is_empty(), "{err}\n{out}");
    assert!(third.artifacts.is_empty());
    Ok(())
}

#[test]
fn test_runs_on_the_server_and_reports_results_with_suite_resources() -> Result<()> {
    let fixture = Fixture::new()?;
    let mut job = fixture.project(
        "second",
        r#"
        fn main() {}
        #[test] fn works() { assert_eq!(std::env::var("HOME").unwrap(), "/home/build"); }
        #[test] fn fails() { panic!("from the server"); }
        #[test] #[ignore] fn skipped() {}
    "#,
    )?;
    job.args[0] = "test".into();
    let (run, out, err) = fixture.run(&job, 101)?;
    assert!(out.contains("from the server"), "{err}\n{out}");
    assert_eq!(run.report.tests.len(), 3, "{:?}", run.report);
    let suite = &run.report.suites[0];
    assert_eq!((suite.passed, suite.failed, suite.ignored), (1, 1, 1));
    assert!(
        run.report
            .spans
            .iter()
            .any(|s| s.kind == "test" && s.status == 101 && s.peak_kib > 0),
        "{:?}",
        run.report
    );
    assert!(run.artifacts.is_empty());
    job.args
        .extend(["--".into(), "works".into(), "--exact".into()]);
    let (filtered, _, _) = fixture.run(&job, 0)?;
    assert_eq!(filtered.report.tests.len(), 1);
    assert_eq!(filtered.report.suites[0].filtered, 2);
    Ok(())
}
