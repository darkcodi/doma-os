use super::*;
use crate::{Service, Settings};
use std::fs;
use std::net::TcpListener;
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
    service.folder_worker = |source, cache, plan, output, threads, stop, stage| {
        ensure!(threads > 0 && !stop.cancelled());
        ensure!(fs::read(source.join("apps/editor/src/main.rs"))? == b"unsaved");
        ensure!(!source.join("apps/editor/src/.env").exists());
        stage("Checking finished programs")?;
        fs::write(output.join("paths.json"), "{}")?;
        fs::write(output.join(format!("{}.nar", "a".repeat(32))), b"program")?;
        let reused = if cache.join("ready").exists() {
            plan.outputs.clone()
        } else {
            vec![]
        };
        fs::write(cache.join("ready"), [])?;
        Ok(Work {
            reused,
            cpu_ms: Some(29),
            peak_kib: 4096,
        })
    };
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
        outputs: vec![format!("/nix/store/{}-doma-editor", "a".repeat(32))],
    }
}

fn check_result(mut file: File) -> Result<()> {
    assert_eq!(file.metadata()?.nlink(), 0);
    assert!(file.write_all(b"changed").is_err());
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    assert_eq!(bytes, b"\0\0\0\0\0\0\0\x02{}\0\0\0\0\0\0\0\x07program");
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
fn paired_folder_builds_reuse_only_the_frozen_inputs_and_report_on_both_computers() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let source = source(dir.path())?;
    let laptop = state(dir.path(), "laptop");
    let pc = state(dir.path(), "pc");
    let (builder, serving) = pair_for_two_builds(&laptop, server(&pc)?)?;
    for _ in 0..2 {
        check_result(builder.build(&source, &plan())?)?;
    }
    serving.join().unwrap()?;
    for machine in [&pc, &laptop] {
        let jobs = machine.history()?;
        assert_eq!(jobs.len(), 2);
        assert!(
            jobs.iter()
                .all(|j| j.status == Some(0) && j.transfer.downloaded_bytes == 25)
        );
        assert!(jobs.iter().any(|j| j.transfer.uploaded_bytes != 0));
        let second = jobs
            .iter()
            .find(|j| j.transfer.uploaded_bytes == 0)
            .unwrap();
        let report = second.report.as_ref().unwrap();
        assert!(report.units[0].fresh);
        assert_eq!(report.cpu_ms, 29);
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

fn identity_nar(mut file: File, path: &str) -> Result<Vec<u8>> {
    assert_eq!(file.metadata()?.nlink(), 0);
    assert!(file.write_all(b"changed").is_err());
    let mut size = [0; 8];
    file.read_exact(&mut size)?;
    let info: serde_json::Value = serde_json::from_reader((&file).take(u64::from_be_bytes(size)))?;
    assert_eq!(info.as_object().unwrap().len(), 1);
    assert_eq!(info[path]["references"], serde_json::json!([]));
    file.read_exact(&mut size)?;
    let mut nar = Vec::new();
    file.read_to_end(&mut nar)?;
    assert_eq!(u64::from_be_bytes(size), nar.len() as u64);
    assert_eq!(info[path]["narSize"], nar.len());
    assert!(nar.starts_with(b"\r\0\0\0\0\0\0\0nix-archive-1"));
    Ok(nar)
}

// Use the installed worker and the independent plan for its source. Editing
// Calculator changes its program, but leaves the desktop's identity alone.
#[test]
#[ignore = "needs a configured Folder builder and DOMA_TEST_FOLDER_PLAN"]
fn paired_worker_reuses_the_folder_base_after_an_app_edit() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let laptop = state(dir.path(), "laptop");
    let pc = state(dir.path(), "pc");
    let installed = PathBuf::from(std::env::var("DOMA_FOLDER_SOURCE")?);
    let mut plan: Plan =
        serde_json::from_reader(File::open(std::env::var("DOMA_TEST_FOLDER_PLAN")?)?)?;
    plan.outputs.retain(|p| p.ends_with("-doma-folder-base"));
    assert_eq!(plan.outputs.len(), 1);

    let files = snapshot(&installed)?;
    let root = File::open(installed)?;
    let id = "a".repeat(64);
    let frozen = crate::store::Store::acquire(&laptop, &id, &id, &root, || Ok(()))?;
    frozen.prepare_view(&files, Some(&root))?;
    let (builder, serving) = pair_for_two_builds(&laptop, configured_server(&pc)?)?;
    let build = || identity_nar(builder.build(&frozen.source, &plan)?, &plan.outputs[0]);
    let first = build()?;
    let edit = b"\n// A local edit to Calculator.\n";
    File::options()
        .append(true)
        .open(frozen.source.join("apps/calculator/src/main.rs"))?
        .write_all(edit)?;
    for path in ["hardware.toml", "profile.toml", "apps/calculator/src/.env"] {
        fs::write(frozen.source.join(path), "private")?;
    }
    assert_eq!(build()?, first);
    serving.join().unwrap()?;

    let remote = laptop.remote()?.unwrap();
    for (machine, server_id) in [(&laptop, remote.key.as_str()), (&pc, "local")] {
        let mut jobs = machine.history()?;
        assert_eq!(jobs.len(), 2);
        jobs.sort_by_key(|j| j.started_ms);
        assert!(jobs[0].transfer.uploaded_files > 1);
        assert_eq!(jobs[1].transfer.uploaded_files, 1);
        assert_eq!(
            jobs[1].transfer.source_bytes,
            jobs[0].transfer.source_bytes + edit.len() as u64
        );
        for (attempt, job) in jobs.iter().enumerate() {
            assert_eq!(job.server_id, server_id);
            assert_eq!(job.status, Some(0));
            assert_eq!(job.transfer.files, files.len() as u64);
            assert_eq!(job.transfer.downloaded_files, 2);
            assert!(job.transfer.downloaded_bytes > first.len() as u64);
            let units = &job.report.as_ref().unwrap().units;
            assert_eq!(units.len(), 1);
            assert_eq!(units[0].name, "doma-folder-base");
            assert_eq!(units[0].fresh, attempt == 1);
        }
        assert!(machine.running()?.is_empty());
    }
    Ok(())
}

#[test]
fn local_folder_build_has_one_record_and_cannot_turn_into_a_cargo_job() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let state = state(dir.path(), "pc");
    assert!(state.folder_builder()?.is_none());
    let service = server(&state)?;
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
    assert_eq!(jobs[0].server_id, "local");
    assert!(!jobs[0].report.as_ref().unwrap().units[0].fresh);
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
    for mut bytes in [
        &u64::MAX.to_be_bytes()[..],
        b"\0\0\0\0\0\0\0\x08short",
        b"\0\0\0\0\0\0\0\x01{",
    ] {
        assert!(outputs::read(&mut bytes, &plan(), dir.path()).is_err());
    }
    Ok(())
}

#[test]
fn folder_response_must_match_this_snapshot_and_arrive_whole() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let state = state(dir.path(), "pc");
    let _service = server(&state)?;
    let listener = state.local_listener()?;
    let serving = thread::spawn(move || -> Result<()> {
        for wrong_request in [true, false] {
            let mut stream = listener.accept()?.0;
            assert!(crate::wire::first::<Request>(&mut stream)?.is_none());
            send(&mut stream, &Reply::Ready)?;
            let request: Request = receive(&mut stream)?;
            send(&mut stream, &Reply::Missing(vec![]))?;
            send(
                &mut stream,
                &Reply::Programs {
                    request: if wrong_request {
                        "another request".into()
                    } else {
                        request.id()?
                    },
                    built: Built {
                        reused: vec![],
                        processors: 1,
                        queued_ms: 0,
                        build_ms: 1,
                        cpu_ms: None,
                        peak_kib: 0,
                    },
                },
            )?;
            if !wrong_request {
                stream.write_all(b"\0\0\0\0\0\0\0\x02{}\0\0\0\0\0\0\0\x01x")?;
                assert!(receive::<bool>(&mut stream)?);
                send(
                    &mut stream,
                    &Reply::Done {
                        digest: "bad".into(),
                        transfer: Transfer::default(),
                    },
                )?;
            }
        }
        Ok(())
    });
    let builder = state.folder_builder()?.unwrap();
    let source = source(dir.path())?;
    for message in ["different Folder update", "changed during transfer"] {
        let error = builder.build(&source, &plan()).unwrap_err();
        assert!(error.to_string().contains(message), "{error:#}");
    }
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
        assert!(crate::wire::first::<Request>(&mut stream)?.is_none());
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
fn an_older_server_refuses_the_folder_header_before_receiving_any_source() -> Result<()> {
    let (mut client, mut server) = UnixStream::pair()?;
    let serving = thread::spawn(move || -> Result<()> {
        server.set_read_timeout(Some(Duration::from_secs(3)))?;
        let error = receive::<crate::protocol::Request>(&mut server)
            .err()
            .unwrap();
        assert!(error.to_string().contains("too much data"));
        server.shutdown(std::net::Shutdown::Write)?;
        assert_eq!(server.read(&mut [0])?, 0);
        Ok(())
    });
    assert_eq!(
        handshake(&mut client).unwrap_err().to_string(),
        INCOMPATIBLE
    );
    drop(client);
    serving.join().unwrap()?;
    for message in ["short".to_owned(), "long".repeat(2048)] {
        let mut bytes = Vec::new();
        send(&mut bytes, &message)?;
        assert_eq!(
            crate::wire::first::<String>(&mut bytes.as_slice())?,
            Some(message)
        );
    }
    Ok(())
}
