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
                worker: Some(
                    std::env::var_os("DOMA_BUILD_WORKER")
                        .unwrap_or_else(|| env!("CARGO_BIN_EXE_doma-build-worker").into())
                        .into(),
                ),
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
                Event::Stage(_) | Event::Usage(_) => {}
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
fn live_counts_reach_the_monitor_without_printing_a_terminal_progress_bar() -> Result<()> {
    let fixture = Fixture::new()?;
    let mut job = fixture.project(
        "counts",
        "fn main() {}\n#[test] fn one() {}\n#[test] fn two() {}",
    )?;
    job.args[0] = "test".into();
    let mut stages = Vec::new();
    let mut errors = Vec::new();
    let outcome = fixture
        .engine
        .run(&job, &Cancellation::default(), |event| {
            match event {
                Event::Stage(name) => stages.push(name),
                Event::Stderr(bytes) => errors.extend(bytes),
                Event::Stdout(_) | Event::Usage(_) => {}
            }
            Ok(())
        })?;
    let errors = String::from_utf8_lossy(&errors);
    assert_eq!(outcome.report.status, 0, "{errors}");
    assert!(!errors.contains("Building ["), "{errors}");
    assert!(
        stages.iter().any(|s| s.starts_with("Building · ")),
        "{stages:?}"
    );
    assert!(
        stages.iter().any(|s| s == "Testing · 2 of 2 tests"),
        "{stages:?}"
    );
    Ok(())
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
    let (same, _, _) = fixture.run(&job, 0)?;
    assert!(same.report.fetch_reused);
    assert!(same.report.dependency_check_ms.is_some());
    assert_eq!(same.report.fetch_ms, 0);
    assert!(!same.report.spans.iter().any(|s| s.kind == "fetch"));
    fs::write(
        job.workspace.join("Cargo.toml"),
        "[package]\nname='first'\nversion='0.1.1'\nedition='2024'\n",
    )?;
    let (changed, _, _) = fixture.run(&job, 0)?;
    assert!(!changed.report.fetch_reused);
    assert!(changed.report.spans.iter().any(|s| s.kind == "fetch"));
    fs::write(
        job.workspace.join("src/main.rs"),
        "fn main() { unknown(); }",
    )?;
    job.args.pop();
    job.args.push("--message-format=short".into());
    let (third, out, err) = fixture.run(&job, 101)?;
    assert!(err.contains("unknown") && out.is_empty(), "{err}\n{out}");
    assert!(third.artifacts.is_empty());
    assert!(
        fs::read_dir(fixture.dir.path().join("state/scratch"))?
            .next()
            .is_none()
    );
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
    assert!(
        out.contains("from the server") || err.contains("from the server"),
        "{err}\n{out}"
    );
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

#[test]
fn a_build_script_only_sees_its_own_files_and_cannot_rewrite_the_snapshot() -> Result<()> {
    let fixture = Fixture::new()?;
    let job = fixture.project("private", "fn main() {}")?;
    let private = fixture.dir.path().canonicalize()?.join("outside");
    fs::write(&private, "a private file")?;
    // Assertions in build.rs execute inside the sandbox. Malicious output links must
    // never become local files, even if the same path exists on the server.
    fs::write(
        job.workspace.join("build.rs"),
        format!(
            r#"
        fn main() {{
            assert!(std::fs::read({private:?}).is_err());
            assert!(std::fs::write("/cache/forged-compiler-output", "forged").is_err());
            assert!(std::fs::write("/cache-control/forge", "forged").is_err());
            for name in ["DBUS_SESSION_BUS_ADDRESS", "WAYLAND_DISPLAY", "SSH_AUTH_SOCK", "CARGO_REGISTRY_TOKEN"] {{
                assert!(std::env::var_os(name).is_none());
            }}
            let net = std::fs::read_to_string("/proc/net/dev").unwrap();
            assert!(net.lines().skip(2).all(|line| line.trim_start().starts_with("lo:")));
            std::fs::write("a-new-file", "this cannot reach the snapshot").unwrap();
            std::fs::write("Cargo.toml", "this cannot change the next build").unwrap();
        }}
    "#
        ),
    )?;
    let (result, _, _) = fixture.run(&job, 0)?;
    assert!(
        result
            .artifacts
            .iter()
            .all(|a| a.relative == Path::new("debug/private"))
    );
    assert!(!job.workspace.join("a-new-file").exists());
    assert!(fs::read_to_string(job.workspace.join("Cargo.toml"))?.contains("[package]"));
    assert_eq!(fs::read_to_string(private)?, "a private file");
    Ok(())
}

#[test]
fn cancellation_stops_the_test_and_its_children_without_waiting_for_more_output() -> Result<()> {
    use std::sync::mpsc;
    use std::time::Duration;
    let fixture = Fixture::new()?;
    let mut job = fixture.project(
        "cancel",
        r#"
        fn main() {}
        #[test] fn until_cancelled() {
            println!("ready to cancel");
            std::thread::park();
        }
    "#,
    )?;
    job.args = ["test", "--offline", "--", "--nocapture"]
        .map(String::from)
        .into();
    let stop = Cancellation::default();
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::scope(|scope| -> Result<()> {
        let waiting = scope.spawn(|| {
            fixture.engine.run(&job, &stop, |event| {
                if let Event::Stdout(bytes) = event
                    && String::from_utf8_lossy(&bytes).contains("ready to cancel")
                {
                    let _ = tx.try_send(());
                }
                Ok(())
            })
        });
        let ready = rx.recv_timeout(Duration::from_secs(30));
        stop.cancel();
        let outcome = waiting.join().unwrap()?;
        ready?;
        assert!(outcome.report.cancelled);
        assert_eq!(outcome.report.status, 130);
        assert!(outcome.artifacts.is_empty());
        Ok(())
    })
}

#[test]
fn check_and_clippy_use_the_same_toolchain_but_do_not_return_intermediates() -> Result<()> {
    let fixture = Fixture::new()?;
    let mut job = fixture.project("library", "fn main() {}")?;
    for command in ["check", "clippy"] {
        job.args[0] = command.into();
        let (checked, _, _) = fixture.run(&job, 0)?;
        assert!(checked.artifacts.is_empty());
        assert!(!checked.report.toolchain.is_empty());
    }
    Ok(())
}

#[test]
fn concurrent_worktrees_cannot_overwrite_each_others_binaries() -> Result<()> {
    let fixture = Fixture::new()?;
    let left = fixture.project(
        "left",
        r#"fn main() { println!("from the first worktree"); }"#,
    )?;
    let right = fixture.project(
        "right",
        r#"fn main() { println!("from the second worktree"); }"#,
    )?;
    fs::copy(
        left.workspace.join("Cargo.toml"),
        right.workspace.join("Cargo.toml"),
    )?;
    std::thread::scope(|scope| -> Result<()> {
        let first = scope.spawn(|| fixture.run(&left, 0));
        let second = scope.spawn(|| fixture.run(&right, 0));
        let (one, _, _) = first.join().unwrap()?;
        let (two, _, _) = second.join().unwrap()?;
        assert_eq!(one.artifacts[0].relative, two.artifacts[0].relative);
        let file = &one.artifacts[0].relative;
        assert_ne!(
            fs::read(left.target.join(file))?,
            fs::read(right.target.join(file))?
        );
        Ok(())
    })
}

#[test]
#[ignore = "requires the server's sccache package"]
fn completed_dependencies_are_shared_without_sharing_a_writable_target() -> Result<()> {
    let fixture = Fixture::new()?;
    for name in ["one", "two"] {
        let mut job = fixture.project(name, "fn main() { assert_eq!(shared::number(), 42); }")?;
        fs::write(
            job.workspace.join("Cargo.toml"),
            format!(
                "[package]\nname='{name}'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nshared={{path='shared'}}\n"
            ),
        )?;
        fs::create_dir_all(job.workspace.join("shared/src"))?;
        fs::write(
            job.workspace.join("shared/Cargo.toml"),
            "[package]\nname='shared'\nversion='0.1.0'\nedition='2024'\n",
        )?;
        fs::write(
            job.workspace.join("shared/src/lib.rs"),
            "pub fn number() -> i32 { 42 }",
        )?;
        job.env.insert("CARGO_INCREMENTAL".into(), "0".into());
        let (result, _, _) = fixture.run(&job, 0)?;
        eprintln!(
            "{name} {} ms, hits {}, misses {}",
            result.report.elapsed_ms, result.report.cache_hits, result.report.cache_misses
        );
        assert!(!result.report.cpu_incomplete, "{:?}", result.report);
        let cargo = result
            .report
            .spans
            .iter()
            .find(|s| s.kind == "cargo")
            .unwrap();
        let mut compilers = result.report.spans.iter().filter(|s| s.kind == "rustc");
        assert!(cargo.cpu_ms >= compilers.clone().map(|s| s.cpu_ms).sum::<u64>());
        assert!(compilers.all(|s| s.peak_kib <= cargo.peak_kib));
        if name == "one" {
            assert_eq!(result.report.cache_misses, 1, "{:?}", result.report);
        } else {
            assert_eq!(result.report.cache_hits, 1, "{:?}", result.report);
        }
    }
    Ok(())
}

#[test]
#[ignore = "requires access to crates.io"]
fn a_new_project_downloads_its_dependencies_before_going_offline() -> Result<()> {
    let fixture = Fixture::new()?;
    let mut job = fixture.project(
        "online",
        r#"fn main() { assert_eq!(itoa::Buffer::new().format(12), "12"); }"#,
    )?;
    fs::write(
        job.workspace.join("Cargo.toml"),
        "[package]\nname='online'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nitoa='1'\n",
    )?;
    job.args = vec!["build".into()];
    let (first, _, _) = fixture.run(&job, 0)?;
    assert!(
        first
            .report
            .downloads
            .iter()
            .any(|name| name.starts_with("itoa ")),
        "{:?}",
        first.report
    );
    fs::write(job.workspace.join("Cargo.lock"), &first.locks[0].contents)?;
    job.args.push("--offline".into());
    let (warm, _, _) = fixture.run(&job, 0)?;
    assert!(warm.report.downloads.is_empty());
    assert!(warm.report.units.iter().all(|unit| unit.fresh));
    Ok(())
}

#[test]
#[ignore = "requires cargo-nextest"]
fn nextest_returns_individual_timings_for_parallel_cases() -> Result<()> {
    let fixture = Fixture::new()?;
    let mut job = fixture.project(
        "timed",
        r#"
        fn main() {}
        #[test] fn one() { assert_eq!(2 + 2, 4); }
        #[test] fn two() { assert!(std::env::var("HOME").is_ok()); }
    "#,
    )?;
    job.args = ["nextest", "run", "--offline"].map(String::from).into();
    let (result, out, err) = fixture.run(&job, 0)?;
    assert_eq!(
        result.report.tests.len(),
        2,
        "{out}\n{err}\n{:?}",
        result.report
    );
    assert!(
        result
            .report
            .tests
            .iter()
            .all(|test| test.elapsed_ms.is_some() && test.result == "passed")
    );
    assert!(
        out.trim().is_empty() && err.contains("PASS"),
        "{out}\n{err}"
    );
    assert_eq!(result.report.suites[0].passed, 2);
    assert!(
        !result.report.suites[0].name.is_empty(),
        "{:?}",
        result.report.suites
    );
    job.args.push("--message-format=libtest-json-plus".into());
    let (_, json, _) = fixture.run(&job, 0)?;
    assert!(json.contains("\"exec_time\""), "{json}");
    Ok(())
}

#[test]
fn serial_libtest_times_a_case_when_the_name_is_flushed_before_the_result() -> Result<()> {
    let fixture = Fixture::new()?;
    let mut job = fixture.project(
        "serial",
        r#"
        fn main() {}
        #[test] fn compiler_version() {
            let version = std::process::Command::new("rustc").arg("-vV").output().unwrap();
            assert!(version.status.success());
        }
    "#,
    )?;
    job.args = ["test", "--offline", "--", "--test-threads=1"]
        .map(String::from)
        .into();
    let (result, out, _) = fixture.run(&job, 0)?;
    let test = &result.report.tests[0];
    assert!(
        test.observed && test.elapsed_ms.is_some(),
        "{test:?}\n{out}"
    );
    Ok(())
}

#[test]
fn cargo_usage_covers_its_compiler_linker_and_test_without_counting_them_twice() -> Result<()> {
    let fixture = Fixture::new()?;
    let mut job = fixture.project(
        "usage",
        r#"
        fn main() {}
        #[test] fn works() {
            let data = vec![42u8; 16 * 1024 * 1024];
            assert_eq!(std::hint::black_box(&data).iter().copied().max(), Some(42));
        }
        "#,
    )?;
    job.args[0] = "test".into();
    let (outcome, _, _) = fixture.run(&job, 0)?;
    let report = outcome.report;
    assert!(!report.cpu_incomplete);
    let span = |kind| report.spans.iter().find(|s| s.kind == kind).unwrap();
    let cargo = span("cargo");
    let fetch = span("fetch");
    let compiler = span("rustc");
    let linker = span("link");
    let test = span("test");
    eprintln!("Measured process tree: {:#?}", report.spans);
    assert!(fetch.cpu_ms > 0 && fetch.peak_kib > 0);
    assert!(compiler.cpu_ms > 0 && linker.cpu_ms > 0);
    assert!(compiler.cpu_ms >= linker.cpu_ms);
    assert!(cargo.cpu_ms >= compiler.cpu_ms + test.cpu_ms);
    assert!(cargo.peak_kib >= compiler.peak_kib.max(test.peak_kib));
    assert_eq!(report.cpu_ms, fetch.cpu_ms + cargo.cpu_ms);
    assert_eq!(report.peak_kib, fetch.peak_kib.max(cargo.peak_kib));
    assert_eq!(report.fetch_ms, fetch.elapsed_ms);
    assert_eq!(report.build_ms, cargo.elapsed_ms);
    Ok(())
}

#[test]
fn tool_discovery_and_an_llvm_retry_do_not_change_the_checkout() -> Result<()> {
    let fixture = Fixture::new()?;
    let mut job = fixture.project("retry", "fn main() {}")?;
    job.args = vec!["--doma-tools".into(), "--json".into()];
    let (discovery, out, _) = fixture.run(&job, 0)?;
    assert!(
        discovery.report.spans.is_empty()
            && discovery.artifacts.is_empty()
            && discovery.locks.is_empty()
    );
    let json: serde_json::Value = serde_json::from_str(&out)?;
    assert_eq!(json["backend"], "LLVM");
    assert!(!json["available"]["llvm"].as_str().unwrap().is_empty());
    assert!(
        json["flags"]
            .as_str()
            .unwrap()
            .contains("--doma-package-backend")
    );
    job.tools.project.backend = Some(doma_build_engine::Backend::Cranelift);
    job.args = [
        "--doma-backend=llvm",
        "--doma-linker=project",
        "build",
        "--offline",
    ]
    .map(String::from)
    .to_vec();
    let (done, _, err) = fixture.run(&job, 0)?;
    assert_eq!(done.report.backend_source, "command");
    assert_eq!(done.report.backend, "LLVM");
    assert_eq!(done.report.linker, "Rust default");
    assert!(err.contains("cargo --doma-help"));
    assert_eq!(
        job.tools.project.backend,
        Some(doma_build_engine::Backend::Cranelift)
    );
    assert!(!job.workspace.join("Cargo.lock").exists());
    Ok(())
}

#[test]
#[ignore = "requires a nightly toolchain with rustc-codegen-cranelift-preview and both mold and Wild"]
fn a_mixed_development_build_switches_linkers_and_reuses_only_matching_outputs() -> Result<()> {
    let fixture = Fixture::new()?;
    let mut job = fixture.project("mixed", "fn main() { helper::answer(); }")?;
    fs::create_dir_all(job.workspace.join("helper/src"))?;
    fs::write(
        job.workspace.join("helper/Cargo.toml"),
        "[package]\nname='helper'\nversion='0.1.0'\nedition='2024'\n",
    )?;
    fs::write(
        job.workspace.join("helper/src/lib.rs"),
        "pub fn answer() {}",
    )?;
    fs::write(
        job.workspace.join("Cargo.toml"),
        "[package]\nname='mixed'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nhelper={path='helper'}\n[workspace.metadata.doma]\nbackend='cranelift'\n[workspace.metadata.doma.packages]\nhelper='llvm'\n",
    )?;
    job.args = ["--doma-linker=mold", "build", "--offline", "-vv"]
        .map(String::from)
        .to_vec();
    let (first, _, err) = fixture.run(&job, 0)?;
    assert_eq!(first.report.backend, "Cranelift", "{err}");
    assert_eq!(
        first.report.package_backends["helper"],
        doma_build_engine::Backend::Llvm
    );
    assert_eq!(first.report.linker, "mold");
    assert!(
        err.lines().any(|line| line.contains("--crate-name mixed")
            && line.contains("codegen-backend=cranelift")),
        "{err}"
    );
    assert!(
        err.lines()
            .any(|line| line.contains("--crate-name helper")
                && line.contains("codegen-backend=llvm")),
        "{err}"
    );
    let mold = fs::read(job.target.join("debug/mixed"))?;
    fs::write(job.workspace.join("Cargo.lock"), &first.locks[0].contents)?;
    job.args[0] = "--doma-linker=wild".into();
    let (second, _, _) = fixture.run(&job, 0)?;
    assert_eq!(second.report.linker, "Wild");
    assert!(
        second
            .report
            .units
            .iter()
            .any(|u| u.name == "mixed" && !u.fresh)
    );
    let wild = fs::read(job.target.join("debug/mixed"))?;
    assert_ne!(mold.len(), wild.len());
    job.args[0] = "--doma-linker=mold".into();
    let (again, _, _) = fixture.run(&job, 0)?;
    assert!(
        again
            .report
            .units
            .iter()
            .any(|u| u.name == "mixed" && u.fresh)
    );
    assert!(fs::read(job.target.join("debug/mixed"))? == mold);
    Ok(())
}

#[test]
fn only_explicit_project_permissions_expose_network_or_named_devices() -> Result<()> {
    let fixture = Fixture::new()?;
    let host_network = fs::read_link("/proc/self/ns/net")?;
    for (name, grant) in [("limited", false), ("chosen", true), ("other", false)] {
        let mut job = fixture.project(name, "fn main() {}")?;
        job.permissions.network = grant;
        job.permissions.fuse = grant && Path::new("/dev/fuse").exists();
        fs::write(
            job.workspace.join("build.rs"),
            format!(
                r#"
            fn main() {{
                use std::path::Path;
                assert_eq!(std::fs::read_link("/proc/self/ns/net").unwrap() == Path::new({host_network:?}), {grant});
                assert_eq!(Path::new("/dev/fuse").exists(), {fuse});
                assert!(!Path::new("/dev/kvm").exists());
                assert!(!Path::new("/dev/input").exists());
                assert!(std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none());
            }}
        "#,
                fuse = job.permissions.fuse
            ),
        )?;
        fixture.run(&job, 0)?;
    }
    Ok(())
}
#[test]
fn a_compiled_library_is_returned_at_its_public_path() -> Result<()> {
    let fixture = Fixture::new()?;
    let mut job = fixture.project("library", "fn main() {}")?;
    fs::rename(
        job.workspace.join("src/main.rs"),
        job.workspace.join("src/lib.rs"),
    )?;
    job.args.push("--message-format=json".into());
    let (out, stdout, stderr) = fixture.run(&job, 0)?;
    assert!(
        out.artifacts
            .iter()
            .any(|item| item.relative == Path::new("debug/liblibrary.rlib")),
        "{out:?}\n{stdout}\n{stderr}"
    );
    Ok(())
}

#[test]
#[ignore = "requires cargo-nextest"]
fn ordinary_tests_measure_each_case_and_run_docs_once_with_the_same_filters() -> Result<()> {
    let fixture = Fixture::new()?;
    let mut job = fixture.project("ordinary", "fn main(){}")?;
    fs::write(
        job.workspace.join("Cargo.toml"),
        "[package]\nname='ordinary'\nversion='1.0.0'\nedition='2024'\n[features]\nextra=[]\n",
    )?;
    fs::write(
        job.workspace.join("src/lib.rs"),
        r#"
        /// ```
        /// assert!(ordinary::sample());
        /// std::fs::File::create_new("/target/doc-once").unwrap();
        /// ```
        pub fn sample() -> bool { cfg!(feature = "extra") }
        #[test] fn unit() { assert!(sample()); std::fs::File::create_new("/target/unit-once").unwrap(); }
    "#,
    )?;
    fs::create_dir(job.workspace.join("tests"))?;
    fs::write(
        job.workspace.join("tests/check.rs"),
        r#"
        #[test] fn integration() {
            assert!(ordinary::sample());
            std::fs::File::create_new("/target/integration-once").unwrap();
        }
    "#,
    )?;
    job.args = [
        "test",
        "--offline",
        "-p",
        "ordinary",
        "-Fextra",
        "--jobs=1",
        "--message-format=short",
    ]
    .map(String::from)
    .into();
    let (first, out, err) = fixture.run(&job, 0)?;
    assert!(err.contains("nextest measures individual tests"), "{err}");
    assert_eq!(
        first.report.tests.len(),
        3,
        "{out}\n{err}\n{:?}",
        first.report.tests
    );
    for case in ["unit", "integration"] {
        let test = first.report.tests.iter().find(|t| t.name == case).unwrap();
        assert!(test.elapsed_ms.is_some() && !test.observed && test.result == "passed");
        assert!(job.target.join(format!("{case}-once")).is_file());
    }
    assert!(job.target.join("doc-once").is_file());
    assert!(first.report.spans.iter().any(|s| s.kind == "doctest"));
    fs::remove_file(job.target.join("unit-once"))?;
    job.args
        .extend(["unit".into(), "--".into(), "--exact".into()]);
    let (filtered, _, _) = fixture.run(&job, 0)?;
    assert_eq!(
        filtered.report.tests.len(),
        1,
        "{:?}",
        filtered.report.tests
    );
    assert_eq!(filtered.report.tests[0].name, "unit");
    assert!(filtered.report.tests[0].elapsed_ms.is_some());

    // Explicit target selection excludes doctests and a zero-match filter succeeds.
    job.args = ["t", "--offline", "--test", "check", "nothing_matches"]
        .map(String::from)
        .into();
    let (empty, _, err) = fixture.run(&job, 0)?;
    assert!(
        empty.report.tests.is_empty() && !err.contains("Doc-tests"),
        "{err}"
    );

    // A failing doctest fails the original command even if the preceding cases pass.
    fs::write(
        job.workspace.join("src/lib.rs"),
        "/// ```\n/// panic!(\"doctest ran\");\n/// ```\npub fn sample() -> bool { true }\n",
    )?;
    fs::remove_file(job.target.join("integration-once"))?;
    job.args = ["test", "--offline"].map(String::from).into();
    let (docs, stdout, _) = fixture.run(&job, 101)?;
    assert!(stdout.contains("doctest ran"), "{stdout}");
    assert!(docs.report.tests.iter().any(|case| case.result == "failed"));
    // Explicitly disabled doctests must stay disabled. cargo test --doc would force them.
    fs::remove_file(job.target.join("integration-once"))?;
    fs::write(
        job.workspace.join("Cargo.toml"),
        "[package]\nname='ordinary'\nversion='1.0.0'\nedition='2024'\n[lib]\ndoctest=false\n",
    )?;
    let (disabled, _, err) = fixture.run(&job, 0)?;
    assert_eq!(disabled.report.tests.len(), 1, "{err}");
    assert!(!err.contains("Doc-tests"), "{err}");
    Ok(())
}

#[test]
fn custom_harness_is_never_run_for_discovery() -> Result<()> {
    let fixture = Fixture::new()?;
    let mut job = fixture.project("custom", "fn main(){}")?;
    fs::write(
        job.workspace.join("Cargo.toml"),
        "[package]\nname='custom'\nversion='1.0.0'\nedition='2024'\n[[test]]\nname='own'\nharness=false\n",
    )?;
    fs::create_dir(job.workspace.join("tests"))?;
    fs::write(
        job.workspace.join("tests/own.rs"),
        r#"
        fn main() {
            assert_eq!(std::env::args().count(), 1);
            std::fs::File::create_new("/target/one-call").unwrap();
        }
    "#,
    )?;
    job.args[0] = "test".into();
    let (_, _, err) = fixture.run(&job, 0)?;
    assert!(
        job.target.join("one-call").is_file() && !err.contains("nextest measures"),
        "{err}"
    );
    Ok(())
}

#[test]
#[ignore = "requires cargo-nextest and mold"]
fn cargo_config_keeps_the_warm_linker_and_test_timings_and_respects_tool_overrides() -> Result<()> {
    let fixture = Fixture::new()?;
    let mut job = fixture.project(
        "configured",
        r#"
        fn main() {}
        #[test] fn check_environment() {
            let value = std::env::var("FIXTURE").unwrap_or_default();
            if value == "runner" {
                assert_eq!(std::env::var("CUSTOM_RUNNER").unwrap(), "yes");
            } else {
                assert_eq!(std::env::var("NEXTEST").unwrap(), "1");
            }
            std::fs::write("/target/observed", value).unwrap();
        }
        "#,
    )?;
    fs::write(
        job.workspace.join("src/lib.rs"),
        r#"
        /// ```
        /// let value = std::env::var("FIXTURE").unwrap_or_default();
        /// std::fs::write("/target/doc", value).unwrap();
        /// ```
        pub fn sample() {}
    "#,
    )?;
    job.args[0] = "test".into();
    let (first, _, _) = fixture.run(&job, 0)?;
    assert_eq!(first.report.linker, "mold");
    fs::create_dir(job.workspace.join(".cargo"))?;
    fs::write(
        job.workspace.join(".cargo/extra.toml"),
        "[env]\nFIXTURE = 'from file'\n",
    )?;
    for (args, expected) in [
        (
            vec![
                "--config",
                "env.TZDIR='/usr/share/zoneinfo'",
                "test",
                "--offline",
                "--config=env.FIXTURE='runner linker=-fuse-ld='",
            ],
            "runner linker=-fuse-ld=",
        ),
        (
            vec!["test", "--offline", "--config=.cargo/extra.toml"],
            "from file",
        ),
    ] {
        job.args = args.into_iter().map(String::from).collect();
        let (run, _, err) = fixture.run(&job, 0)?;
        assert_eq!(run.report.linker, "mold");
        assert!(err.contains("nextest measures individual tests"), "{err}");
        assert!(
            run.report
                .tests
                .iter()
                .any(|t| t.name == "check_environment" && t.elapsed_ms.is_some() && !t.observed)
        );
        assert!(
            !run.report.spans.iter().any(|s| s.kind == "rustc"),
            "{:?}",
            run.report.spans
        );
        assert_eq!(fs::read_to_string(job.target.join("observed"))?, expected);
        assert_eq!(fs::read_to_string(job.target.join("doc"))?, expected);
    }
    let host = format!("{}-unknown-linux-gnu", std::env::consts::ARCH);
    job.args = vec![
        "test".into(),
        "--offline".into(),
        "--config=env.FIXTURE='runner'".into(),
        "--config".into(),
        format!("target.{host}.runner=['env','CUSTOM_RUNNER=yes']"),
    ];
    let (runner, _, err) = fixture.run(&job, 0)?;
    assert_eq!(runner.report.linker, "mold");
    assert!(!err.contains("nextest measures"), "{err}");
    assert_eq!(fs::read_to_string(job.target.join("observed"))?, "runner");

    for setting in [
        format!("target.{host}.linker='cc'"),
        "build.rustflags=['-C','linker=cc']".into(),
    ] {
        job.args = vec![
            "test".into(),
            "--offline".into(),
            format!("--config={setting}"),
        ];
        let (run, _, err) = fixture.run(&job, 0)?;
        assert_eq!(run.report.linker, "Project linker");
        assert!(err.contains("nextest measures individual tests"), "{err}");
    }
    Ok(())
}

fn locked_package(name: &str, version: &str) -> &'static str {
    let prefix = format!("[[package]]\nname = \"{name}\"\nversion = \"{version}.");
    include_str!("../../../Cargo.lock")
        .split("\n\n")
        .find(|entry| entry.starts_with(&prefix))
        .unwrap()
}

#[test]
#[ignore = "requires Bubblewrap, Landlock v3, sccache and the workspace's base64 and itoa archives"]
fn checks_reuse_only_matching_registry_libraries_across_projects() -> Result<()> {
    let fixture = Fixture::new()?;
    for (name, command, version, defaults, hits) in [
        ("a", "check", "0.22", false, 0),
        ("b", "clippy", "0.22", false, 1),
        ("c", "check", "0.22", true, 0),
        ("d", "check", "0.23", true, 0),
    ] {
        let source = if defaults {
            // Decoding into a Vec needs the allocation feature.
            r#"use base64::{Engine, engine::general_purpose::STANDARD};
               fn main() { let _ = STANDARD.decode("YQ==").unwrap(); }"#
        } else {
            "fn main() { let _ = base64::engine::general_purpose::STANDARD; }"
        };
        let mut job = fixture.project(name, source)?;
        job.project_key = name.repeat(64);
        job.args[0] = command.into();
        job.args.push("--locked".into());
        let mut manifest = format!(
            "[package]\nname='{name}'\nversion='0.1.0'\nedition='2024'\n[dependencies]\n\
             base64={{version='{version}', default-features={defaults}}}\n"
        );
        let mut lock = format!("version = 4\n\n{}\n\n", locked_package("base64", version));
        let dependencies = if command == "clippy" {
            // Skip the placeholder check so Clippy must ask the compiler cache
            // itself. Its new dependency misses while the matching base64 hits.
            fs::create_dir(job.workspace.join(".cargo"))?;
            manifest.push_str("itoa='1'\n");
            lock.push_str(locked_package("itoa", "1"));
            lock.push_str("\n\n");
            "['base64', 'itoa']"
        } else {
            "['base64']"
        };
        lock.push_str(&format!(
            "[[package]]\nname='{name}'\nversion='0.1.0'\ndependencies={dependencies}\n"
        ));
        fs::write(job.workspace.join("Cargo.toml"), manifest)?;
        fs::write(job.workspace.join("Cargo.lock"), lock)?;
        let (outcome, _, _) = fixture.run(&job, 0)?;
        let report = outcome.report;
        assert_eq!(
            (report.cache_hits, report.cache_misses),
            (hits, 1),
            "{report:?}"
        );
        assert!(
            report
                .units
                .iter()
                .any(|unit| unit.name == "base64" && unit.fresh == (command == "check")),
            "{report:?}"
        );
    }
    Ok(())
}

#[test]
#[ignore = "requires Bubblewrap and the public anyhow archive used by this workspace"]
fn linked_worktrees_reuse_dependencies_without_copying_private_outputs() -> Result<()> {
    let fixture = Fixture::new()?;
    let dependency = locked_package("anyhow", "1");
    // Use Cargo's on-disk format so only the last worktree needs a lock update.
    let lock = format!(
        r#"# This file is automatically @generated by Cargo.
# It is not intended for manual editing.
version = 4

{dependency}

[[package]]
name = "current"
version = "0.1.0"
dependencies = [
 "anyhow",
]
"#
    );
    for name in ["first", "second", "stale"] {
        let marker = format!("unique-{name}-worktree-output");
        let mut job = fixture.project(
            name,
            &format!(r#"fn main() {{ println!("{{}}", anyhow::anyhow!("{marker}")); }}"#),
        )?;
        job.project_key = "a".repeat(64);
        fs::create_dir(&job.target)?;
        job.args.push("--message-format=json".into());
        fs::write(
            job.workspace.join("Cargo.toml"),
            "[package]\nname='current'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nanyhow='1'\n",
        )?;
        let input = if name == "stale" {
            // The manifest gained a dependency already in the workspace lock.
            lock.replace("dependencies = [\n \"anyhow\",\n]\n", "")
        } else {
            lock.clone()
        };
        fs::write(job.workspace.join("Cargo.lock"), &input)?;
        fs::write(job.workspace.join("private"), name)?;
        fs::write(
            job.workspace.join("build.rs"),
            r#"fn main() { assert!(std::path::Path::new("private").is_file()); }"#,
        )?;
        let (outcome, json, _) = fixture.run(&job, 0)?;
        if name == "stale" {
            assert!(!outcome.report.fetch_reused);
            assert_eq!(outcome.locks.len(), 1);
            assert_eq!(outcome.locks[0].contents, lock.as_bytes());
            assert_eq!(fs::read_to_string(job.workspace.join("Cargo.lock"))?, input);
            assert!(
                !outcome
                    .report
                    .spans
                    .iter()
                    .any(|span| span.name == "Building dependencies")
            );
        } else {
            assert!(outcome.locks.is_empty(), "{:?}", outcome.locks);
        }
        assert!(
            outcome
                .report
                .units
                .iter()
                .any(|unit| unit.name == "anyhow" && unit.fresh),
            "{:?}",
            outcome.report
        );
        assert!(
            outcome
                .report
                .units
                .iter()
                .any(|unit| unit.name == "current" && !unit.fresh)
        );
        let binary = fs::read(job.target.join("debug/current"))?;
        assert!(binary.windows(marker.len()).any(|s| s == marker.as_bytes()));
        if name == "first" {
            // A build script or test may also overwrite any of these after Cargo
            // reports success. The next worktree must never consume this file.
            let unit = json
                .lines()
                .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
                .find(|msg| {
                    msg["target"]["name"] == "anyhow" && msg["reason"] == "compiler-artifact"
                })
                .unwrap();
            let library = unit["filenames"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|file| file.as_str())
                .find(|name| name.ends_with(".rlib"))
                .unwrap();
            let path = job.target.join(Path::new(library).strip_prefix("/target")?);
            assert!(path.is_file());
            fs::write(path, "poisoned after compilation")?;
        } else {
            assert!(
                !outcome
                    .report
                    .spans
                    .iter()
                    .any(|span| span.kind == "rustc" && span.name.starts_with("anyhow")),
                "{:?}",
                outcome.report.spans
            );
        }
    }
    Ok(())
}
