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
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub(crate) enum Route {
    Local,
    Direct(Server),
    Task(PathBuf),
    /// Out of the room of an app.
    Room {
        socket: UnixStream,
        offline: bool,
    },
}

/// Whose command this is, by the programs that have started it. Empty if nobody can tell, such as in a sandbox.
fn started_by() -> String {
    let own = i32::try_from(std::process::id()).unwrap_or_default();
    match doma_who::Reader::default().of_pid(own) {
        Some(chain) if chain.typed() => "you".into(),
        Some(chain) if chain.programs.len() > 1 => {
            let name = chain.asker().people();
            name.chars().filter(|c| !c.is_control()).take(60).collect()
        }
        _ => String::new(),
    }
}

pub(crate) fn build(state: &State, route: &Route, call: Call) -> Result<i32> {
    let cwd = env::current_dir()?;
    let mut recorder = Recorder::start(
        state,
        Record {
            client: computer(),
            server: match route {
                Route::Local => computer(),
                Route::Direct(server) => server.name.clone(),
                Route::Task(_) | Route::Room { .. } => "Build server".to_owned(),
            },
            server_id: match route {
                Route::Local => "local".into(),
                Route::Direct(server) => server.key.clone(),
                // A sandbox has a single channel. The outside coordinator,
                // which owns the real history, uses the paired computer's key.
                Route::Task(_) | Route::Room { .. } => "task".into(),
            },
            project: cwd
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            args: call.display.clone(),
            by: started_by(),
            folder: Some(cwd.clone()),
            stage: "Connecting".into(),
            ..Record::default()
        },
    )?;
    let stop = Cancellation::default();
    let result = send(state, route, &call, &cwd, &mut recorder, &stop);
    if matches!(route, Route::Room { offline: true, .. })
        && !matches!(result, Ok((0, ..)))
        && !stop.cancelled()
    {
        eprintln!(
            "note: The build server downloads nothing for this app, because the app may not use every address. \
            If a package is missing, build once in Terminal."
        );
    }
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
    call: &Call,
    cwd: &Path,
    record: &mut Recorder,
    stop: &Cancellation,
) -> Result<(i32, PathBuf, Vec<PathBuf>)> {
    let server = match route {
        Route::Local => return crate::local::build(state, call, cwd, record, stop),
        Route::Task(path) => return exchange(state, call, cwd, record, || Guest::connect(path)),
        Route::Room { socket, .. } => {
            let socket = socket.try_clone()?;
            return exchange(state, call, cwd, record, || Ok(Guest::new(socket)));
        }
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
    call: &Call,
    cwd: &Path,
    record: &mut Recorder,
    local: bool,
    queued: Option<(&Source, &Request)>,
) -> Result<(Source, Request, PathBuf)> {
    record.stage("Finding changes")?;
    let start = Instant::now();
    let source = files::retry_changed(|| {
        Source::scan(
            state,
            cwd,
            call.manifest.as_deref(),
            call.target.as_deref(),
            &call.args,
        )
    })?;
    let args = call.prepared_args(&source);
    let previous = state.cache.join("sent").join(&source.key);
    let changes = if local {
        Changes::default()
    } else {
        private(previous.parent().unwrap())?;
        Changes::new(&previous, &source.files)?
    };
    let scan_ms = record.record.transfer.scan_ms + start.elapsed().as_millis() as u64;
    let request = Request {
        scan_ms,
        args,
        display: record.record.args.clone(),
        env: cargo::environment(),
        young: crate::young::rule(),
        toolchain: call.toolchain.clone().or_else(|| source.toolchain.clone()),
        explicit_toolchain: call.explicit_toolchain,
        interactive: stderr().is_terminal(),
        changes,
        ..request_of(&source)
    };
    if let Some((first, original)) = queued {
        original.check_refresh(&request)?;
        ensure!(
            first.base == source.base
                && first.target == source.target
                && first.manifest == source.manifest,
            "The build directories changed while waiting for the worktree. Try again."
        );
    }
    record.record.project = source.project.clone();
    record.record.project_key = source.workspace_key.clone();
    record.record.branch = source.branch.clone();
    record.record.commit = source.commit.clone();
    record.record.transfer.scan_ms = scan_ms;
    record.record.transfer.files = source.files.len() as u64;
    record.record.transfer.source_bytes = source.bytes;
    record.stage(if local {
        "Preparing the worktree"
    } else {
        "Sending changes"
    })?;
    Ok((source, request, previous))
}

/// What a request says about the project itself.
pub(crate) fn request_of(source: &Source) -> Request {
    Request {
        live_usage: true,
        refresh: true,
        project: source.project.clone(),
        client: computer(),
        branch: source.branch.clone(),
        commit: source.commit.clone(),
        key: source.key.clone(),
        workspace_key: source.workspace_key.clone(),
        tools_key: source.tools_key.clone(),
        place: source.place.clone(),
        cwd: source.working.clone(),
        scan_ms: 0,
        args: vec![],
        display: vec![],
        env: Default::default(),
        young: Default::default(),
        toolchain: source.toolchain.clone(),
        explicit_toolchain: false,
        interactive: false,
        changes: Changes::default(),
    }
}

fn exchange<L: Link>(
    state: &State,
    call: &Call,
    cwd: &Path,
    record: &mut Recorder,
    connection: impl FnOnce() -> Result<L>,
) -> Result<(i32, PathBuf, Vec<PathBuf>)> {
    let (mut source, mut request, previous) = describe(state, call, cwd, record, false, None)?;
    // No task-channel slot or handshake timeout while scanning a large tree.
    let mut wire = connection()?;
    wire.begin(&request)?;
    request.changes = Changes::default();
    let mut refreshed = false;
    let mut ready = false;
    let mut uploaded = false;
    let mut artifacts = None;
    loop {
        let message: Message = wire
            .reply()
            .context("Lost contact with the build server.")?;
        match message {
            Message::Refresh if !refreshed && !uploaded => {
                let (next, update, _) =
                    describe(state, call, cwd, record, false, Some((&source, &request)))?;
                wire.begin(&update)?;
                source = next;
                refreshed = true;
            }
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
            Message::Stage(stage) if ready || stage == "Waiting for the worktree" => {
                record.stage(&stage)?
            }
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
    use crate::{Service, Settings, store::Store};
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    use rustix::fs::inotify;
    use std::fs;
    use std::net::TcpListener;
    use std::os::unix::net::UnixStream;
    use std::thread;

    #[test]
    fn queued_local_build_refreshes_the_whole_worktree() -> Result<()> {
        edit_while_queued(true, false)
    }

    #[test]
    fn queued_remote_build_refreshes_the_whole_worktree() -> Result<()> {
        edit_while_queued(false, false)
    }

    #[test]
    #[ignore = "requires server tools installed outside the build sandbox"]
    fn queued_tool_queries_finish_once_on_both_routes() -> Result<()> {
        edit_while_queued(true, true)?;
        edit_while_queued(false, true)
    }

    fn edit_while_queued(local: bool, installed_tools: bool) -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let pc = State::new(root.join("server"), root.join("store"));
        let service = Service::new(pc.clone(), Default::default())?;
        let laptop = State::new(root.join("client"), root.join("cache"));
        let state = if local { &pc } else { &laptop };
        let project = root.join("example");
        fs::create_dir(&project)?;
        fs::write(
            project.join("Cargo.toml"),
            "[package]\nname='sample'\nversion='0.1.0'\n",
        )?;
        fs::write(project.join("changed"), "before")?;
        fs::write(project.join("removed"), "before")?;
        let old = Source::scan(state, &project, None, None, &[])?;
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let (route, peer) = if local {
            fs::write(
                pc.settings_path(),
                serde_json::to_vec(&Settings {
                    enabled: true,
                    ..Settings::default()
                })?,
            )?;
            (Route::Local, files::digest(&b"local"[..])?)
        } else {
            let code = pc.pairing_code()?;
            let server = thread::scope(|scope| -> Result<_> {
                let task = scope.spawn(|| service.handle(listener.accept()?.0));
                let server = state.connect(&listener.local_addr()?.to_string(), Some(&code))?;
                task.join().unwrap()?;
                Ok(server)
            })?;
            let pin = fs::read_dir(pc.root.join("computers"))?.next().unwrap()?;
            (
                Route::Direct(server),
                pin.file_name().into_string().unwrap(),
            )
        };
        let local_listener = local.then(|| pc.local_listener()).transpose()?;
        let (socket, _other) = UnixStream::pair()?;
        let held = Store::acquire(&pc, &peer, &old.key, &socket, || unreachable!())?;
        let view = held.source.clone();
        let mut record = Recorder::start(state, Record::default())?;
        let id = record.record.id.clone();
        let watch = inotify::init(inotify::CreateFlags::CLOEXEC)?;
        inotify::add_watch(&watch, state.history_dir(), inotify::WatchFlags::MOVED_TO)?;
        // A tool query uses the ordinary lease, source view and report but
        // doesn't start another compiler or require a nested sandbox.
        let call = Call {
            args: vec!["--doma-tools".into()],
            display: vec!["--doma-tools".into()],
            toolchain: None,
            explicit_toolchain: false,
            manifest: None,
            target: None,
            run: None,
        };
        thread::scope(|scope| -> Result<()> {
            let server = scope.spawn(|| match &local_listener {
                Some(socket) => service.handle_local(socket.accept()?.0),
                None => service.handle(listener.accept()?.0),
            });
            let edit = scope.spawn(|| -> Result<()> {
                let lease = held;
                let until = Instant::now() + Duration::from_secs(10);
                while state.record(&id)?.unwrap().stage != "Waiting for the worktree" {
                    let mut fds = [PollFd::new(&watch, PollFlags::IN)];
                    let left = Timespec::try_from(until.saturating_duration_since(Instant::now()))?;
                    ensure!(poll(&mut fds, Some(&left))? > 0, "The job never queued.");
                    rustix::io::read(&watch, &mut [0; 4096])?;
                }
                fs::write(project.join("changed"), "after!")?;
                fs::remove_file(project.join("removed"))?;
                fs::write(project.join("added"), "new")?;
                if !installed_tools {
                    // This edit must reach the server's project validation.
                    // The ordinary test needs no second installed toolchain.
                    fs::write(project.join("Cargo.toml"),
                        "[package]\nname='sample'\nversion='0.1.0'\n[package.metadata.doma]\nbackend='unknown'\n")?;
                }
                // The pre-queue description cannot be copied any more.
                assert!(
                    lease
                        .prepare_view(&old.files, Some(&File::open(&project)?))
                        .is_err()
                );
                Ok(())
            });
            let result = send(
                state,
                &route,
                &call,
                &project,
                &mut record,
                &Cancellation::default(),
            );
            edit.join().unwrap()?;
            let served = server.join().unwrap();
            if installed_tools {
                assert_eq!(result?.0, 0);
                served?;
            } else {
                let error = result.unwrap_err();
                assert!(
                    error
                        .to_string()
                        .contains("Invalid build settings in Cargo.toml"),
                    "{error:#}"
                );
                assert!(served.is_err());
            }
            Ok(())
        })?;
        record.finish(if installed_tools { 0 } else { 101 })?;
        assert_eq!(fs::read_to_string(view.join("changed"))?, "after!");
        assert_eq!(fs::read_to_string(view.join("added"))?, "new");
        assert!(!view.join("removed").exists());
        let fresh = Source::scan(state, &project, None, None, &[])?;
        assert_eq!(record.record.transfer.source_bytes, fresh.bytes);
        assert_eq!(record.record.transfer.files, fresh.files.len() as u64);
        assert_eq!(
            record.record.transfer.uploaded_files,
            if local { 0 } else { 3 }
        );
        assert_eq!(pc.history()?.len(), 1);
        assert_eq!(state.history()?.len(), 1);
        Ok(())
    }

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
