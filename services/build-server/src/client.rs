//! Laptop side. A disconnected server is an error even for the first build.
//! Nothing tries a second, local compilation behind the user's back.

use crate::auth;
use crate::cargo::{self, Call};
use crate::channel::{Guest, Link};
use crate::files::{self, Index, Item, Manifest};
use crate::history::{Record, Recorder, Side, Watch};
use crate::protocol::{Changes, Message, Request, remember};
use crate::source::Source;
use crate::state::{Server, State, computer, private};
use crate::store::wanted_outputs;
use crate::wire;
use anyhow::{Context, Result, bail, ensure};
use doma_build_engine::Cancellation;
use serde_json::Value;
use std::env;
use std::fs::File;
use std::io::{IsTerminal, Write, stderr, stdout};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub(crate) enum Route {
    Local,
    Direct(Server),
    Task(PathBuf),
}

pub(crate) fn build(state: &State, route: &Route, mut call: Call) -> Result<i32> {
    let cwd = env::current_dir()?;
    let mut recorder = Recorder::start(
        state,
        Record {
            client: computer(),
            server: match route {
                Route::Local => computer(),
                Route::Direct(server) => server.name.clone(),
                Route::Task(_) => "Build server".to_owned(),
            },
            server_id: match route {
                Route::Local => "local".into(),
                Route::Direct(server) => server.key.clone(),
                // A sandbox has a single channel. The outside coordinator,
                // which owns the real history, uses the paired computer's key.
                Route::Task(_) => "task".into(),
            },
            project: cwd
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            args: call.display.clone(),
            stage: "Connecting".into(),
            ..Record::default()
        },
    )?;
    let stop = Cancellation::default();
    let result = send(state, route, &mut call, &cwd, &mut recorder, &stop);
    match result {
        Ok((status, target, bins)) => {
            recorder.finish(status)?;
            if !call.args.iter().any(|arg| arg == "--doma-tools")
                && recorder.record.report.as_ref().is_some_and(|r| {
                    r.backend.starts_with("Cranelift")
                        || r.package_backends
                            .values()
                            .any(|backend| *backend == crate::Backend::Cranelift)
                })
                && let Some(retry) = call.retry()
            {
                eprintln!("To retry with LLVM, run {retry}");
            }
            if status == 0
                && let Some(arguments) = call.run
            {
                return cargo::execute(&target, &bins, &arguments);
            }
            Ok(status)
        }
        Err(_) if stop.cancelled() => {
            recorder.finish(130)?;
            Ok(130)
        }
        Err(error) => {
            let _ = recorder.log(format!("{error:#}\n").as_bytes());
            let _ = recorder.finish(101);
            Err(error)
        }
    }
}

fn send(
    state: &State,
    route: &Route,
    call: &mut Call,
    cwd: &Path,
    record: &mut Recorder,
    stop: &Cancellation,
) -> Result<(i32, PathBuf, Vec<PathBuf>)> {
    let server = match route {
        Route::Local => return crate::local::build(state, call, cwd, record, stop),
        Route::Task(path) => return exchange(state, call, cwd, record, || Guest::connect(path)),
        Route::Direct(server) => server,
    };
    let wire = auth::connect(state, server).context(
        "The remote build could not start. Set DOMA_BUILD_LOCAL=1 to build on this computer.",
    )?;
    wire.socket.set_read_timeout(None)?;
    wire.socket
        .set_write_timeout(Some(Duration::from_secs(60)))?;
    let _watch = Watch::start(
        state,
        &record.record.id,
        &wire.socket,
        stop.clone(),
        Side::Laptop,
    )?;
    exchange(state, call, cwd, record, || Ok(wire))
}

pub(crate) fn describe(
    state: &State,
    call: &mut Call,
    cwd: &Path,
    record: &mut Recorder,
    local: bool,
) -> Result<(Source, Request, PathBuf)> {
    record.stage("Finding changes")?;
    let start = Instant::now();
    let source = Source::scan(state, cwd, call.manifest.as_deref(), call.target.as_deref())?;
    call.prepare(&source)?;
    record.record.project = source.project.clone();
    record.record.project_key = source.workspace_key.clone();
    record.record.branch = source.branch.clone();
    record.record.commit = source.commit.clone();
    let previous = state.cache.join("sent").join(&source.key);
    let changes = if local {
        Changes::default()
    } else {
        private(previous.parent().unwrap())?;
        Changes::new(&previous, &source.files)?
    };
    let scan_ms = start.elapsed().as_millis() as u64;
    record.record.transfer.scan_ms = scan_ms;
    record.record.transfer.files = source.files.len() as u64;
    record.record.transfer.source_bytes = source.bytes;
    record.stage(if local {
        "Preparing the worktree"
    } else {
        "Sending changes"
    })?;
    let request = Request {
        live_usage: true,
        project: source.project.clone(),
        client: computer(),
        branch: source.branch.clone(),
        commit: source.commit.clone(),
        key: source.key.clone(),
        workspace_key: source.workspace_key.clone(),
        tools_key: source.tools_key.clone(),
        cwd: source.working.clone(),
        scan_ms,
        args: call.args.clone(),
        display: record.record.args.clone(),
        env: cargo::environment(),
        toolchain: call.toolchain.clone().or_else(|| source.toolchain.clone()),
        explicit_toolchain: call.explicit_toolchain,
        interactive: stderr().is_terminal(),
        changes,
    };
    Ok((source, request, previous))
}

fn exchange<L: Link>(
    state: &State,
    call: &mut Call,
    cwd: &Path,
    record: &mut Recorder,
    connection: impl FnOnce() -> Result<L>,
) -> Result<(i32, PathBuf, Vec<PathBuf>)> {
    let (source, request, previous) = describe(state, call, cwd, record, false)?;
    // No task-channel slot or handshake timeout while scanning a large tree.
    let mut wire = connection()?;
    wire.begin(&request)?;
    let mut ready = false;
    let mut uploaded = false;
    let mut artifacts = None;
    loop {
        let message: Message = wire
            .reply()
            .context("Lost contact with the build server.")?;
        match message {
            Message::Full if !uploaded => wire::send(&mut wire, &source.files)?,
            Message::Missing(paths) if !uploaded => {
                files::send(&mut wire, &source.base, &source.files, &paths)?;
                uploaded = true;
            }
            Message::Ready(transfer) if uploaded && !ready => {
                remember(&previous, &source.files)?;
                record.record.transfer = transfer;
                record.stage("Waiting for the build server")?;
                ready = true;
            }
            Message::Stage(stage) if ready => record.stage(&stage)?,
            Message::Usage(sample) if ready && artifacts.is_none() => record.usage(sample)?,
            Message::Output { stderr, text } if ready => {
                let text = local_paths(text, &source.base, &source.target, stderr);
                emit(record, stderr, text.as_bytes())?;
            }
            Message::Bytes { stderr, data } if ready => emit(record, stderr, &data)?,
            Message::Artifacts { files, bins, locks } if ready && artifacts.is_none() => {
                record.stage("Saving the results")?;
                ensure!(
                    bins.iter().all(|bin| matches!(
                        files.get(bin),
                        Some(Item::File { execute: true, .. })
                    )),
                    "The server did not supply the requested program."
                );
                if !locks.is_empty() {
                    let root = File::open(&source.base)?;
                    for (path, contents) in locks {
                        files::install_lock(&root, &source.files, &path, contents.as_bytes())?;
                    }
                }
                outputs(state, &source, &mut wire, &files)?;
                artifacts = Some(bins);
                wire::send(&mut wire, &true)?;
            }
            Message::Done(report, transfer) => {
                let bins =
                    artifacts.context("The build server did not finish sending the results.")?;
                let status = report.status;
                record.record.transfer = transfer;
                record.record.report = Some(*report);
                return Ok((status, source.target, bins));
            }
            Message::Cancelled(report) => {
                record.record.report = report.map(|report| *report);
                return Ok((130, source.target, Vec::new()));
            }
            Message::Error(description) => bail!("{description}"),
            _ => bail!("Unexpected reply from the build server."),
        }
    }
}

fn outputs(state: &State, source: &Source, wire: &mut impl Link, files: &Manifest) -> Result<()> {
    if files.is_empty() {
        wire::send(wire, &Vec::<PathBuf>::new())?;
        return Ok(());
    }
    files::validate(files, false)?;
    let new = !source.target.try_exists()?;
    private(&source.target)?;
    if new && let Ok(mut file) = File::create_new(source.target.join("CACHEDIR.TAG")) {
        file.write_all(crate::source::CACHE_TAG)?;
    }
    let mut index = Index::load(&state.cache.join("received"), &source.target)?;
    let paths = wanted_outputs(&source.target, &mut index, files)?;
    wire::send(wire, &paths)?;
    let root = File::open(&source.target)?;
    files::receive(wire, files, &paths, |path, hash, execute, input| {
        files::install(&root, path, hash, execute, input)
    })?;
    for path in paths {
        index.file(&root, &path)?;
    }
    index.save()
}

pub(crate) fn emit(record: &mut Recorder, err: bool, bytes: &[u8]) -> Result<()> {
    record.log(bytes)?;
    if err {
        stderr().lock().write_all(bytes)?;
    } else {
        stdout().lock().write_all(bytes)?;
    }
    Ok(())
}

/// Replace paths in the JSON values rather than in the serialized text, so
/// quotes and backslashes in a local file name cannot break Cargo's protocol.
pub(crate) fn local_paths(text: String, source: &Path, target: &Path, err: bool) -> String {
    let source = source.to_string_lossy();
    let target = target.to_string_lossy();
    fn rewrite(s: &str, source: &str, target: &str) -> String {
        let mut output = String::with_capacity(s.len());
        let mut start = 0;
        for (i, _) in s.match_indices('/') {
            if i < start
                || (i > 0
                    && (s.as_bytes()[i - 1].is_ascii_alphanumeric()
                        || matches!(s.as_bytes()[i - 1], b'_' | b'-' | b'.')))
            {
                continue;
            }
            for (from, to) in [("/workspace", source), ("/target", target)] {
                if let Some(after) = s[i..].strip_prefix(from)
                    && !after.starts_with(|c: char| {
                        c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')
                    })
                {
                    output.push_str(&s[start..i]);
                    output.push_str(to);
                    start = i + from.len();
                    break;
                }
            }
        }
        output.push_str(&s[start..]);
        output
    }
    fn values(value: &mut Value, source: &str, target: &str) {
        match value {
            Value::String(s) => *s = rewrite(s, source, target),
            Value::Array(a) => a.iter_mut().for_each(|v| values(v, source, target)),
            Value::Object(m) => m.values_mut().for_each(|v| values(v, source, target)),
            _ => (),
        }
    }
    if !text.contains("/workspace") && !text.contains("/target") {
        return text;
    }
    if text.starts_with('{')
        && let Ok(mut value) = serde_json::from_str::<Value>(&text)
        && value.get("reason").is_some()
    {
        values(&mut value, &source, &target);
        let mut result = value.to_string();
        if text.ends_with('\n') {
            result.push('\n')
        }
        return result;
    }
    if err {
        rewrite(&text, &source, &target)
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_paths_remain_valid_cargo_json_even_with_unusual_names() {
        let text = r#"{"reason":"compiler-artifact","executable":"/target/debug/demo","filenames":["/workspace/main.rs","/targeted","/another/target/x","path+file:///workspace#demo"]}"#;
        let line = local_paths(
            text.to_owned(),
            Path::new("/target/a \"quote\""),
            Path::new("/my build"),
            false,
        );
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["executable"], "/my build/debug/demo");
        assert_eq!(v["filenames"][0], "/target/a \"quote\"/main.rs");
        assert_eq!(v["filenames"][1], "/targeted");
        assert_eq!(v["filenames"][2], "/another/target/x");
        assert_eq!(
            local_paths(
                "test /target".into(),
                Path::new("/src"),
                Path::new("/dest"),
                false
            ),
            "test /target"
        );
    }
}
