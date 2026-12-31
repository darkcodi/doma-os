use super::*;
use crate::wire::First;
use crate::{Service, Settings};
use doma_build_engine::{Artifact, Event, Outcome, Span, Unit};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::fs::inotify;
use std::fs;
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::fs::{MetadataExt, symlink};
use std::thread;

fn state(root: &Path, name: &str) -> State {
    State::new(root.join(name), root.join(name).join("cache"))
}

fn configured_server(state: &State) -> Result<Service> {
    private(&state.root)?;
    fs::write(
        state.settings_path(),
        serde_json::to_vec(&Settings {
            enabled: true,
            incoming: true,
            ..Default::default()
        })?,
    )?;
    Service::new(state.clone(), Default::default())
}

fn server(state: &State) -> Result<Service> {
    let mut service = configured_server(state)?;
    service.folder_worker = Box::new(|_, store, _, plan, stop, emit| {
        ensure!(!stop.cancelled());
        ensure!(fs::read(store.source.join("apps/editor/src/main.rs"))? == b"unsaved");
        ensure!(!store.source.join("apps/editor/src/.env").exists());
        emit(Event::Stage("Building".into()))?;
        emit(Event::Stderr(b"Cargo diagnostics\n".to_vec()))?;
        let mut artifacts = vec![];
        let mut units = vec![];
        fs::create_dir_all(store.target.join("debug"))?;
        for name in &plan.outputs {
            let relative = Path::new("debug").join(name);
            let file = store.target.join(&relative);
            let fresh = file.exists();
            if !fresh {
                fs::write(&file, name)?;
                fs::set_permissions(&file, fs::Permissions::from_mode(0o755))?;
            }
            artifacts.push(Artifact {
                relative,
                source: None,
                executable: name != recipe::LIBRARY,
                debug_assertions: Some(false),
            });
            units.push(Unit {
                name: name.clone(),
                kind: "bin".into(),
                fresh,
                ..Default::default()
            });
        }
        Ok(Outcome {
            report: Report {
                cpu_ms: 29,
                peak_kib: 4096,
                processors: 2,
                units,
                backend: "Cranelift".into(),
                linker: "mold".into(),
                spans: vec![Span {
                    kind: "cargo".into(),
                    name: "Cargo".into(),
                    cpu_ms: 29,
                    peak_kib: 4096,
                    ..Default::default()
                }],
                ..Default::default()
            },
            artifacts,
            locks: vec![],
        })
    });
    Ok(service)
}

// Inspect both histories before letting the fake worker finish. In local mode
// only the client has a recorder. The paired server saves each event before
// sending it, so waiting for the client's file also covers the server.
fn live_server(pc: &State, client: &State) -> Result<Service> {
    let mut service = server(pc)?;
    let build = service.folder_worker;
    let (pc, client) = (pc.clone(), client.clone());
    service.folder_worker = Box::new(move |service, store, peer, plan, stop, emit| {
        let watch = inotify::init(inotify::CreateFlags::CLOEXEC)?;
        inotify::add_watch(&watch, client.history_dir(), inotify::WatchFlags::MOVED_TO)?;
        let sample = Usage {
            cpu_hundredths: Some(12_345),
            memory_bytes: Some(384 << 20),
        };
        emit(Event::Stage("Building Doma programs".into()))?;
        emit(Event::Usage(Some(sample)))?;
        emit(Event::Stage("Building · 118 of 301 crates".into()))?;
        let until = Instant::now() + Duration::from_secs(5);
        while !client.running()?.iter().any(|r| r.progress().is_some()) {
            let mut fds = [PollFd::new(&watch, PollFlags::IN)];
            let left = Timespec::try_from(until.saturating_duration_since(Instant::now()))?;
            ensure!(poll(&mut fds, Some(&left))? > 0, "Missing Folder progress.");
            rustix::io::read(&watch, &mut [0; 4096])?;
        }
        for machine in [&client, &pc] {
            let running = machine.running()?;
            assert_eq!(running.len(), 1);
            let job = &running[0];
            assert_eq!(job.progress(), Some(("Compiling", 118, 301)));
            assert_eq!(job.current_usage(), Some(sample));
            assert!(job.usage_expires_in().is_some());
            assert_eq!(crate::usage_totals(&running)[0].usage, sample);
        }
        emit(Event::Usage(None))?;
        build(service, store, peer, plan, stop, emit)
    });
    Ok(service)
}

fn source(root: &Path) -> Result<PathBuf> {
    let path = root.join("frozen");
    for top in ["apps/editor/src", "cli", "compositor", "crates", "services"] {
        fs::create_dir_all(path.join(top))?;
    }
    for name in [
        "Cargo.toml",
        "Cargo.lock",
        "rust-toolchain.toml",
        "flake.lock",
    ] {
        fs::write(path.join(name), name)?;
    }
    fs::write(path.join("apps/editor/src/main.rs"), b"unsaved")?;
    fs::write(path.join("apps/editor/src/.env"), b"private")?;
    Ok(path)
}

fn plan() -> Plan {
    Plan {
        system: "x86_64-linux".into(),
        heic: true,
        outputs: recipe::PROGRAMS.iter().map(|s| s.to_string()).collect(),
    }
}

fn check_result(mut file: File) -> Result<()> {
    assert_eq!(file.metadata()?.nlink(), 0);
    assert!(file.write_all(b"changed").is_err());
    let mut read = || -> Result<Vec<u8>> {
        let mut size = [0; 8];
        file.read_exact(&mut size)?;
        let mut bytes = vec![0; u64::from_be_bytes(size) as usize];
        file.read_exact(&mut bytes)?;
        Ok(bytes)
    };
    let list: Vec<serde_json::Value> = serde_json::from_slice(&read()?)?;
    assert_eq!(list.len(), recipe::PROGRAMS.len());
    for (item, &program) in list.iter().zip(recipe::PROGRAMS) {
        assert_eq!(item["name"], program);
        assert_eq!(item["size"], program.len());
        assert_eq!(item["sha256"], files::digest(program.as_bytes())?);
        assert_eq!(read()?, program.as_bytes());
    }
    assert_eq!(file.read(&mut [0])?, 0);
    Ok(())
}

fn pair_for_two_builds(
    laptop: &State,
    service: Service,
) -> Result<(Builder, thread::JoinHandle<Result<()>>)> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let address = listener.local_addr()?.to_string();
    let invitation = service.state.pairing_code()?;
    let serving = thread::spawn(move || -> Result<()> {
        for _ in 0..3 {
            service.handle(listener.accept()?.0)?;
        }
        Ok(())
    });
    laptop.connect(&address, Some(&invitation))?;
    Ok((laptop.folder_builder()?.unwrap(), serving))
}

#[test]
fn paired_folder_cargo_reuses_source_and_executables_and_reports_both_sides() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let source = source(dir.path())?;
    let laptop = state(dir.path(), "laptop");
    let pc = state(dir.path(), "pc");
    let (builder, serving) = pair_for_two_builds(&laptop, live_server(&pc, &laptop)?)?;
    for _ in 0..2 {
        check_result(builder.build(&source, &plan())?)?;
    }
    serving.join().unwrap()?;
    for machine in [&pc, &laptop] {
        let jobs = machine.history()?;
        assert_eq!(jobs.len(), 2);
        assert!(
            jobs.iter()
                .all(|job| job.usage.is_none() && job.progress().is_none())
        );
        assert!(jobs.iter().all(|j| j.status == Some(0)));
        assert!(jobs.iter().any(|j| j.transfer.uploaded_bytes != 0));
        let second = jobs
            .iter()
            .find(|j| j.transfer.uploaded_bytes == 0)
            .unwrap();
        let report = second.report.as_ref().unwrap();
        assert!(report.units[0].fresh);
        assert_eq!(second.transfer.downloaded_bytes, 0);
        assert_eq!(second.transfer.downloaded_files, 0);
        assert!(
            jobs.iter()
                .any(|j| j.transfer.downloaded_files == recipe::PROGRAMS.len() as u64)
        );
        assert_eq!(report.linker, "mold");
        assert_eq!(report.backend, "Cranelift");
        assert!(machine.log(&second.id)?.contains("Cargo diagnostics"));
        assert_eq!(report.cpu_ms, 29);
        assert_eq!(report.spans.len(), 1);
        assert_eq!(report.spans[0].name, "Cargo");
        assert_eq!(report.spans[0].cpu_ms, 29);
        assert!(machine.running()?.is_empty());
    }
    // A dead connection is an error. A changed route invalidates this
    // builder, even if the new destination also supports Folder builds.
    assert!(builder.build(&source, &plan()).is_err());
    assert!(laptop.history()?.iter().any(|j| j.status == Some(101)));
    laptop.disconnect()?;
    assert!(laptop.folder_builder()?.is_none());
    assert!(builder.build(&source, &plan()).is_err());
    Ok(())
}

#[test]
fn local_folder_cargo_build_has_one_record_and_the_installed_recipe() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let state = state(dir.path(), "pc");
    assert!(state.folder_builder()?.is_none());
    let service = live_server(&state, &state)?;
    let listener = state.local_listener()?;
    let serving =
        thread::spawn(move || -> Result<()> { service.handle_local(listener.accept()?.0) });
    let builder = state.folder_builder()?.unwrap();
    check_result(builder.build(&source(dir.path())?, &plan())?)?;
    serving.join().unwrap()?;
    let jobs = state.history()?;
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].status, Some(0));
    assert_eq!(jobs[0].args, [TASK]);
    assert_eq!(jobs[0].usage, None);
    assert_eq!(jobs[0].progress(), None);
    assert_eq!(jobs[0].server_id, "local");
    assert_eq!(jobs[0].transfer.downloaded_bytes, 0);
    assert_eq!(jobs[0].transfer.downloaded_files, 0);
    assert!(!state.cache.join("folder-programs-v3").exists());
    let report = jobs[0].report.as_ref().unwrap();
    assert!(!report.units[0].fresh);
    assert_eq!(report.spans.len(), 1);
    assert_eq!(report.spans[0].name, "Cargo");
    assert_eq!(report.spans[0].peak_kib, 4096);
    Ok(())
}

#[test]
fn local_handoff_checks_bytes_and_refuses_replaced_directories() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let state = state(tmp.path(), "pc");
    let _server = server(&state)?;
    let builder = state.folder_builder()?.unwrap();
    let key = client_key("local")?;
    let target = state
        .cache
        .join(crate::store::Store::target_path(&key, &key)?);
    let debug = target.join("debug");
    fs::create_dir_all(&debug)?;
    let program = debug.join("doma");
    fs::write(&program, b"good")?;
    let plan = Plan {
        outputs: vec!["doma".into()],
        ..plan()
    };
    let files = Manifest::from([(
        PathBuf::from("debug/doma"),
        files::Item::File {
            hash: files::digest(b"good".as_slice())?,
            execute: true,
            size: 4,
        },
    )]);
    let read = || {
        let mut wire = std::io::Cursor::new(vec![]);
        let mut job = Recorder::start(&state, record(computer(), None))?;
        let result = outputs::read(
            &mut wire,
            &plan,
            &files,
            &builder,
            &Cancellation::default(),
            &mut job,
        );
        assert_eq!(
            job.record.progress(),
            Some(("Returning files", u64::from(result.is_ok()), 1))
        );
        result
    };
    let mut handoff = read()?;
    fs::write(&program, b"evil")?;
    let mut bytes = vec![];
    handoff.read_to_end(&mut bytes)?;
    assert!(bytes.ends_with(b"good"));
    assert!(read().is_err());
    fs::write(&program, b"good and extra")?;
    assert!(read().is_err());
    fs::write(&program, b"good")?;
    let other = tmp.path().join("other");
    fs::rename(&debug, &other)?;
    symlink(&other, &debug)?;
    assert!(read().is_err());
    Ok(())
}

#[test]
fn folder_keeps_the_report_but_rejects_code_with_compiler_traps() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let state = state(dir.path(), "pc");
    let mut service = server(&state)?;
    let worker = service.folder_worker;
    service.folder_worker = Box::new(move |service, store, peer, plan, stop, emit| {
        emit(Event::Stderr(
            b"warning: unsupported x86 llvm intrinsic llvm.x86.aesni.aesdec.256; replacing with trap\n".to_vec(),
        ))?;
        worker(service, store, peer, plan, stop, emit)
    });
    let listener = state.local_listener()?;
    let serving =
        thread::spawn(move || -> Result<()> { service.handle_local(listener.accept()?.0) });
    let builder = state.folder_builder()?.unwrap();
    let error = builder.build(&source(dir.path())?, &plan()).unwrap_err();
    assert!(serving.join().unwrap().is_err());
    assert_eq!(error.to_string(), recipe::TRAP_ERROR);
    let job = state.history()?.pop().unwrap();
    assert_eq!(job.status, Some(101));
    assert_eq!(job.report.unwrap().cpu_ms, 29);
    assert_eq!(job.transfer.downloaded_files, 0);
    assert!(state.log(&job.id)?.contains("replacing with trap"));
    Ok(())
}

#[test]
fn folder_rejects_private_inputs_links_foreign_results_and_unpaired_addresses() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let state = state(dir.path(), "pc");
    private(&state.root)?;
    fs::write(
        state.settings_path(),
        serde_json::to_vec(&Settings {
            enabled: true,
            mode: BuildMode::Remote,
            ..Default::default()
        })?,
    )?;
    assert!(state.folder_builder().is_err());
    let root = source(dir.path())?;
    for name in [
        "hardware.toml",
        "nix/package.nix",
        "profiles/me/doma.toml",
        "apps/editor/credentials.toml",
        "apps/editor/src/token.key",
        "apps/editor/src/.ssh/private.rs",
        "apps/editor/src/target/private.rs",
        "apps/editor/src/random.json",
        "services/editor/src/.git/config",
        "crates/profile/tests/data/everything/hardware.toml",
    ] {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(path, "private")?;
    }
    let files = snapshot(&root)?;
    assert_eq!(files.len(), 5);
    let mut invalid = files.clone();
    invalid.insert(
        "hardware.toml".into(),
        files[Path::new("Cargo.toml")].clone(),
    );
    assert!(inputs::validate(&invalid).is_err());
    symlink("/etc/passwd", root.join("apps/editor/src/stolen.rs"))?;
    assert!(snapshot(&root).is_err());
    let mut bad = plan();
    bad.outputs[0].push_str("/../escape");
    assert!(bad.validate().is_err());
    let mut bad = plan();
    bad.outputs.push(bad.outputs[0].clone());
    assert!(bad.validate().is_err());
    let mut bad = plan();
    bad.outputs.pop();
    assert!(bad.validate().is_err());
    let mut bad = plan();
    bad.outputs[0] = "/nix/store/00000000000000000000000000000000-doma".into();
    assert!(bad.validate().is_err());
    Ok(())
}

#[test]
fn folder_cargo_rejects_stale_debug_missing_and_linked_outputs() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path().join("debug");
    fs::create_dir(&dir)?;
    fs::write(dir.join("doma"), b"stale")?;
    let plan = Plan {
        outputs: vec!["doma".into()],
        ..plan()
    };
    let root = tmp.path();
    let check = |artifacts: &[Artifact]| outputs::manifest(&plan, root, root, artifacts);
    assert!(check(&[]).is_err());
    let mut artifact = Artifact {
        relative: "debug/doma".into(),
        executable: true,
        source: None,
        debug_assertions: Some(true),
    };
    assert!(check(std::slice::from_ref(&artifact)).is_err());
    artifact.debug_assertions = None;
    assert!(check(std::slice::from_ref(&artifact)).is_err());
    artifact.debug_assertions = Some(false);
    fs::set_permissions(dir.join("doma"), fs::Permissions::from_mode(0o755))?;
    check(std::slice::from_ref(&artifact))?;
    artifact.executable = false;
    assert!(check(std::slice::from_ref(&artifact)).is_err());
    artifact.executable = true;
    fs::remove_file(dir.join("doma"))?;
    assert!(check(std::slice::from_ref(&artifact)).is_err());
    symlink("/etc/passwd", dir.join("doma"))?;
    assert!(check(&[artifact]).is_err());
    Ok(())
}

#[test]
fn folder_cargo_response_must_match_this_snapshot_and_arrive_whole() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let state = state(dir.path(), "pc");
    let _service = server(&state)?;
    let listener = state.local_listener()?;
    let serving = thread::spawn(move || -> Result<()> {
        for wrong_request in [true, false] {
            let mut stream = listener.accept()?.0;
            assert!(matches!(
                crate::wire::first::<Request>(&mut stream)?,
                First::Folder
            ));
            send(&mut stream, &Reply::Ready)?;
            let request: Request = receive(&mut stream)?;
            send(&mut stream, &Reply::Missing(vec![]))?;
            send(&mut stream, &Reply::Report(Box::default()))?;
            let files = request
                .plan
                .outputs
                .iter()
                .map(|name| {
                    (
                        Path::new("debug").join(name),
                        files::Item::File {
                            size: 1,
                            hash: "0".repeat(64),
                            execute: true,
                        },
                    )
                })
                .collect();
            send(
                &mut stream,
                &Reply::Programs {
                    request: if wrong_request {
                        "another request".into()
                    } else {
                        request.id()?
                    },
                    files,
                },
            )?;
            if !wrong_request {
                let wanted: Vec<PathBuf> = receive(&mut stream)?;
                assert!(wanted.is_empty());
            }
        }
        Ok(())
    });
    let builder = state.folder_builder()?.unwrap();
    let source = source(dir.path())?;
    let error = builder.build(&source, &plan()).unwrap_err();
    assert!(
        error.to_string().contains("different Folder update"),
        "{error:#}"
    );
    assert!(builder.build(&source, &plan()).is_err());
    serving.join().unwrap()?;
    assert!(state.history()?.iter().all(|j| j.status == Some(101)));
    Ok(())
}

#[test]
fn cancelling_install_interrupts_a_queued_folder_job() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let state = state(dir.path(), "pc");
    let _service = server(&state)?;
    let listener = state.local_listener()?;
    let (cancel, end) = UnixStream::pair()?;
    let serving = thread::spawn(move || -> Result<()> {
        let mut stream = listener.accept()?.0;
        stream.set_read_timeout(Some(Duration::from_secs(3)))?;
        assert!(matches!(
            crate::wire::first::<Request>(&mut stream)?,
            First::Folder
        ));
        send(&mut stream, &Reply::Ready)?;
        let _: Request = receive(&mut stream)?;
        send(
            &mut stream,
            &Reply::Stage("Waiting for the build server".into()),
        )?;
        drop(end);
        assert_eq!(stream.read(&mut [0])?, 0);
        Ok(())
    });
    let builder = state.folder_builder()?.unwrap();
    let error = builder
        .build_cancellable(&source(dir.path())?, &plan(), cancel)
        .unwrap_err();
    assert!(error.to_string().contains("cancelled"), "{error:#}");
    serving.join().unwrap()?;
    assert_eq!(state.history()?[0].status, Some(130));
    assert!(state.running()?.is_empty());
    Ok(())
}

#[test]
fn folder_cargo_refuses_old_peers_before_disclosing_source_or_retrying() -> Result<()> {
    let (client, mut server) = UnixStream::pair()?;
    server.shutdown(std::net::Shutdown::Write)?;
    let error = connect(|| Ok((client, ()))).unwrap_err();
    assert_eq!(error.to_string(), INCOMPATIBLE);
    let mut bytes = Vec::new();
    server.read_to_end(&mut bytes)?;
    assert_eq!(bytes, V3);
    for header in [0xffff_ff01u32, 0xffff_ff02] {
        assert!(crate::wire::first::<String>(&mut header.to_be_bytes().as_slice()).is_err());
    }
    let mut bytes = Vec::new();
    send(&mut bytes, &"regular Cargo")?;
    assert_eq!(
        crate::wire::first::<String>(&mut bytes.as_slice())?,
        First::Cargo("regular Cargo".into())
    );
    Ok(())
}

#[test]
fn folder_refuses_cached_intrinsic_traps_without_diagnostics() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let state = state(dir.path(), "pc");
    let mut service = server(&state)?;
    let worker = service.folder_worker;
    service.folder_worker = Box::new(move |service, store, peer, plan, stop, emit| {
        let result = worker(service, store, peer, plan, stop, emit)?;
        fs::write(
            store.target.join("debug/doma-profile-service"),
            b"\0llvm.x86.avx2.psll.q is not yet supported.\n",
        )?;
        Ok(result)
    });
    let listener = state.local_listener()?;
    let serving = thread::spawn(move || -> Result<()> {
        for _ in 0..2 {
            assert!(service.handle_local(listener.accept()?.0).is_err());
        }
        Ok(())
    });
    let builder = state.folder_builder()?.unwrap();
    let source = source(dir.path())?;
    for _ in 0..2 {
        let error = builder.build(&source, &plan()).unwrap_err().to_string();
        assert!(error.contains("doma-profile-service"), "{error}");
        assert!(error.contains("llvm.x86.avx2.psll.q"), "{error}");
    }
    serving.join().unwrap()?;
    let jobs = state.history()?;
    assert!(jobs.iter().all(|job| job.status == Some(101)));
    assert!(
        jobs.iter()
            .any(|job| job.report.as_ref().unwrap().units[0].fresh)
    );
    Ok(())
}
