//! Use a disposable checkout under DIR/frozen and a server registry under DIR/state.
//! With DOMA_BUILD_MEASURE=DIR the ignored test measures one real Doma program.
//! It never changes the checkout. Each run keeps its own warm target in DIR.

use anyhow::{Context, Result, ensure};
use doma_build_engine::{Cancellation, Config, Engine, Event, Job};
use std::path::Path;

#[test]
#[ignore = "requires a checkout and the server's development environment"]
fn measure_a_doma_program() -> Result<()> {
    let folder = std::env::var_os("DOMA_BUILD_MEASURE").context("Set DOMA_BUILD_MEASURE")?;
    let folder = Path::new(&folder).canonicalize()?;
    let name =
        std::env::var("DOMA_BUILD_PACKAGE").unwrap_or_else(|_| "doma-firefox-look".to_string());
    let linker = std::env::var("DOMA_BUILD_LINKER").unwrap_or_else(|_| "default".to_string());
    ensure!(matches!(linker.as_str(), "default" | "mold" | "wild"));
    let engine = Engine::new(
        folder.join("state"),
        Config {
            worker: Some(env!("CARGO_BIN_EXE_doma-build-worker").into()),
            processors: 2,
            parallel: 1,
            mold: linker == "mold",
            ..Config::default()
        },
    )?;
    let mut job = Job {
        workspace: folder.join("frozen"),
        target: folder.join(&linker),
        args: vec!["build".into(), "--locked".into(), "-p".into(), name.clone()],
        ..Job::default()
    };
    if std::env::var_os("DOMA_MEASURE_OFFLINE").is_some() {
        job.args.push("--offline".into());
    }
    if linker == "wild" {
        let wild = std::env::var("DOMA_WILD_BIN")?;
        job.env.insert(
            "RUSTFLAGS".into(),
            format!("-C linker-features=-lld -C link-arg=-B{wild}"),
        );
    }
    let outcome = engine.run(&job, &Cancellation::default(), |event| {
        if let Event::Stderr(bytes) = event {
            eprint!("{}", String::from_utf8_lossy(&bytes));
        }
        Ok(())
    })?;
    let report = outcome.report;
    let mut links: Vec<_> = report.spans.iter().filter(|s| s.kind == "link").collect();
    links.sort_by_key(|s| s.elapsed_ms);
    let last = links.last().map_or(0, |s| s.elapsed_ms);
    eprintln!(
        "{name} {linker} {} ms total, {} ms fetch, {} ms cargo, {} ms longest link, {} fresh of {} units, {} hits, {} misses",
        report.elapsed_ms,
        report.fetch_ms,
        report.build_ms,
        last,
        report.units.iter().filter(|u| u.fresh).count(),
        report.units.len(),
        report.cache_hits,
        report.cache_misses
    );
    ensure!(
        report.status == 0 && outcome.artifacts.iter().any(|a| a.executable),
        "No program built."
    );
    Ok(())
}
