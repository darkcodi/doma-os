//! A private server and real history files, with a stand-in only for the user
//! service manager. DOMA_PICTURES=folder saves the actual toolkit windows.

mod queue;
mod real;
mod tools;

use doma_build_engine::{Config, Report, Span, Suite, Test, Unit};
use doma_build_server::{BuildMode, Record, Service, Settings, State, Transfer};
use doma_builds::{APP, Monitor};
use doma_toolkit::{Carried, Harness};
use std::fs;
use tempfile::TempDir;

type Window = Harness<Monitor>;

fn private() -> (TempDir, State) {
    let dir = tempfile::tempdir().unwrap();
    let state = State::new(dir.path().join("state"), dir.path().join("cache"));
    state.history().unwrap();
    (dir, state)
}

fn change(state: &State, settings: &Settings) -> anyhow::Result<()> {
    settings.validate()?;
    let temp = state.settings_path().with_extension("tmp");
    fs::write(&temp, serde_json::to_vec(settings)?)?;
    fs::rename(&temp, state.settings_path())?;
    Ok(())
}

fn open(state: &State, args: &[&str]) -> Window {
    let state = state.clone();
    let mut app = Harness::with(
        APP,
        1.0,
        serde_json::Value::Null,
        args.iter().map(|s| s.to_string()).collect(),
        move |start, cx| Monitor::with(start, cx, Ok(state.clone()), change),
    );
    app.wait();
    app
}

fn screenshot(app: &mut Window, name: &str) {
    if let Some(dir) = std::env::var_os("DOMA_PICTURES") {
        app.save_picture(std::path::Path::new(&dir).join(format!("builds-{name}.png")))
            .unwrap();
    }
}

fn write(state: &State, item: &Record) {
    let folder = state.history_dir();
    let path = folder.join(format!("{}.json", item.id));
    let temp = folder.join("new");
    fs::write(&temp, serde_json::to_vec(item).unwrap()).unwrap();
    fs::rename(temp, path).unwrap();
}

fn sample(n: usize) -> Record {
    let mut report = Report {
        status: 0,
        elapsed_ms: 9136,
        queued_ms: 850,
        fetch_ms: 320,
        build_ms: 7966,
        cpu_ms: 36955,
        peak_kib: 385477,
        processors: 12,
        linker: "mold 3.0".into(),
        backend: "Cranelift".into(),
        backend_source: "project".into(),
        package_backends: [("vello_cpu".into(), doma_build_server::Backend::Llvm)].into(),
        toolchain: "rustc 1.100.1 (20ddd0171 2026-11-25)".into(),
        downloads: vec!["jiff 1.1.1".into(), "serde 1.0.228".into()],
        seeded_bytes: 946318,
        cache_hits: 21,
        cache_misses: 3,
        cache_bypasses: 2,
        ..Report::default()
    };
    let times = [
        ("fetch", "cargo", 850, 320),
        ("cargo", "test", 1170, 7966),
        ("rustc", "doma_look", 1170, 2414),
        ("rustc", "doma_desktop", 1260, 1717),
        ("rustc", "doma_bus", 1360, 1340),
        ("rustc", "doma_numbers", 1580, 2814),
        ("rustc", "doma_toolkit", 3657, 2210),
        ("rustc", "doma_calculator", 6102, 1600),
        ("link", "doma_calculator", 7190, 467),
        ("test", "window", 7800, 1192),
    ];
    for (kind, name, start_ms, elapsed_ms) in times {
        report.spans.push(Span {
            kind: kind.into(),
            name: name.into(),
            start_ms,
            elapsed_ms,
            cpu_ms: elapsed_ms * 2,
            peak_kib: elapsed_ms * 30,
            status: 0,
        });
        if kind == "rustc" {
            report.units.push(Unit {
                name: name.into(),
                package: format!("path+file:///workspace/crates/{name}#0.2.5"),
                kind: "lib".into(),
                features: vec!["default".into()],
                fresh: false,
            });
        }
    }
    for name in ["jiff", "serde", "serde_json", "tokio", "wayland-client"] {
        report.units.push(Unit {
            name: name.into(),
            package: name.into(),
            kind: "lib".into(),
            fresh: true,
            ..Unit::default()
        });
    }
    let cases = [
        "add_and_subtract",
        "copy_the_result",
        "multiply",
        "paste_a_number",
        "divide_by_zero",
        "use_the_number_keys",
        "decimal_point",
    ];
    for (i, case) in cases.into_iter().enumerate() {
        report.tests.push(Test {
            name: case.into(),
            suite: "window".into(),
            result: "passed".into(),
            elapsed_ms: Some((i as u64 + 1) * 57),
            observed: false,
        });
    }
    report.suites.push(Suite {
        name: "window".into(),
        passed: 7,
        filtered: 3,
        elapsed_ms: Some(1192),
        ..Suite::default()
    });
    let mut item = Record {
        id: format!("{n:032x}"),
        project: "doma-os".into(),
        branch: "main".into(),
        commit: "f44acd5acb12da78".into(),
        client: "thinkpad".into(),
        server: "studio".into(),
        args: vec!["test".into(), "-p".into(), "doma-calculator".into()],
        started_ms: 1798570054000 - 125000 * n as u64,
        elapsed_ms: 10_746,
        stage: "Finished".into(),
        status: Some(0),
        transfer: Transfer {
            scan_ms: 113,
            upload_ms: 213,
            prepare_ms: 228,
            download_ms: 1056,
            files: 2974,
            source_bytes: 32_806_900,
            uploaded_files: 5,
            uploaded_bytes: 20_890,
            downloaded_files: 3,
            downloaded_bytes: 7_543_102,
        },
        report: Some(report),
        ..Record::default()
    };
    match n {
        0 => {}
        1 => {
            item.branch = "mail".into();
            item.args = vec!["check".into(), "-p".into(), "doma-mail".into()];
            item.elapsed_ms = 3104;
        }
        2 => {
            item.project = "wallpaper".into();
            item.args = vec!["build".into()];
            item.status = Some(101);
            item.elapsed_ms = 1208;
        }
        3 => {
            item.elapsed_ms = 5246;
            let r = item.report.as_mut().unwrap();
            r.build_ms = 2466;
            r.cache_hits = 26;
            r.cache_misses = 0;
        }
        4 => {
            item.branch = "new-icons".into();
            item.args = vec!["clippy".into(), "-p".into(), "doma-look".into()];
            item.elapsed_ms = 804;
        }
        _ => {
            item.project = "reader".into();
            item.args = vec!["run".into(), "--release".into()];
            item.elapsed_ms = 42571;
        }
    }
    item
}

fn populate(state: &State) {
    for n in 0..6 {
        let item = sample(n);
        write(state, &item);
        fs::write(state.history_dir().join(format!("{}.log",item.id)), "   Compiling doma-calculator v0.2.5\n    Finished test profile in 7.97s\n     Running tests/window.rs\ntest add_and_subtract ... ok\ntest copy_the_result ... ok\ntest multiply ... ok\ntest paste_a_number ... ok\ntest divide_by_zero ... ok\ntest use_the_number_keys ... ok\ntest decimal_point ... ok\n\ntest result: ok. 7 passed, 0 failed, 0 ignored\n").unwrap();
    }
}

#[test]
fn older_folder_timelines_show_only_recorded_step_durations() {
    let (_dir, state) = private();
    let item = Record {
        args: vec![doma_build_server::folder::TASK.into()],
        elapsed_ms: 2_375_245,
        transfer: Transfer {
            scan_ms: 48,
            upload_ms: 177,
            prepare_ms: 355,
            download_ms: 2189,
            files: 2690,
            downloaded_files: 54,
            ..Transfer::default()
        },
        report: Some(Report {
            elapsed_ms: 2_372_411,
            build_ms: 2_372_411,
            cpu_ms: 840,
            peak_kib: 20_028,
            units: vec![Unit {
                name: "doma-calculator".into(),
                kind: "Program".into(),
                ..Unit::default()
            }],
            ..Report::default()
        }),
        ..sample(0)
    };
    write(&state, &item);
    let mut app = open(&state, &[]);
    app.click("builds.page.timeline");
    assert_eq!(
        app.node("builds.summary").name,
        "Step durations · 39m 35s total"
    );
    for (i, (name, time)) in [
        ("Find changes", "48 ms"),
        ("Send source", "177 ms"),
        ("Prepare files", "355 ms"),
        ("In queue", "0 ms"),
        ("Build programs", "39m 32s"),
        ("Return files", "2.19 s"),
    ]
    .into_iter()
    .enumerate()
    {
        let row = app.node(&format!("builds.detail.{i}"));
        assert_eq!(row.name, name);
        assert_eq!(row.value, Some(format!("—  —  {time}  —  —  —")));
        assert!(!app.has(&format!("builds.range.{i}")));
    }
    assert!(!app.has("builds.detail.6"));
    app.click("builds.detail.4");
    app.click("builds.copy-row");
    assert_eq!(
        app.copied(),
        Some(&Carried::text("Build programs\t—\t—\t39m 32s\t—\t—\t—"))
    );
}

#[test]
fn folder_timelines_show_overlapping_commands_and_package_builds() {
    let (_dir, state) = private();
    let item = Record {
        args: vec![doma_build_server::folder::TASK.into()],
        report: Some(Report {
            queued_ms: 100,
            build_ms: 4900,
            elapsed_ms: 5000,
            spans: vec![
                Span {
                    kind: "Nix".into(),
                    name: "nix build".into(),
                    start_ms: 100,
                    elapsed_ms: 4200,
                    cpu_ms: 2300,
                    peak_kib: 4096,
                    ..Span::default()
                },
                Span {
                    kind: "Build".into(),
                    name: "doma-calculator".into(),
                    start_ms: 350,
                    elapsed_ms: 1700,
                    ..Span::default()
                },
                Span {
                    kind: "Nix".into(),
                    name: "nix store gc".into(),
                    start_ms: 4400,
                    elapsed_ms: 500,
                    ..Span::default()
                },
            ],
            ..Report::default()
        }),
        ..sample(0)
    };
    write(&state, &item);
    let mut app = open(&state, &[]);
    app.click("builds.page.timeline");
    assert!(
        app.node("builds.summary")
            .name
            .contains("5.00 s on the server")
    );
    assert_eq!(app.node("builds.detail.0").name, "nix build");
    assert_eq!(app.node("builds.range.0").name, "4.20 s after 100 ms");
    assert_eq!(
        app.node("builds.detail.0").value.as_deref(),
        Some("100 ms  4.30 s  4.20 s  2.30 s  4.0 MiB  0")
    );
    assert_eq!(app.node("builds.detail.1").name, "Build · doma-calculator");
    assert_eq!(app.node("builds.range.1").name, "1.70 s after 350 ms");
    assert_eq!(
        app.node("builds.detail.1").value.as_deref(),
        Some("350 ms  2.05 s  1.70 s  —  —  —")
    );
    assert_eq!(
        app.node("builds.detail.2").value.as_deref(),
        Some("4.40 s  4.90 s  500 ms  —  —  0")
    );
    app.click("builds.filter");
    app.type_text("calculator");
    assert!(app.has("builds.detail.1"));
    assert!(!app.has("builds.detail.0"));
}

#[test]
fn choose_a_build_and_follow_its_work() {
    let (_dir, state) = private();
    populate(&state);
    let mut app = open(&state, &[]);
    assert_eq!(app.node("builds.count").name, "6 jobs");
    assert!(app.node("builds.stop").disabled);
    assert_eq!(app.node("builds.duration").name, "10.75 s");
    assert!(app.has("builds.overrides"));
    screenshot(&mut app, "overview");
    app.click("builds.copy");
    assert_eq!(
        app.copied(),
        Some(&Carried::text("cargo test -p doma-calculator"))
    );
    app.click("builds.page.timeline");
    screenshot(&mut app, "timeline");
    assert!(app.node("builds.summary").name.contains("10 processes"));
    app.click("builds.detail.3");
    app.click("builds.copy-row");
    assert!(app.copied().is_some());
    app.click("builds.page.crates");
    screenshot(&mut app, "crates");
    app.click("builds.filter");
    app.type_text("numbers");
    assert!(app.has("builds.detail.3"));
    assert!(!app.has("builds.detail.2"));
    app.click("builds.page.tests");
    screenshot(&mut app, "tests");
    assert!(app.node("builds.summary").name.contains("7 passed"));
    app.click("builds.suites");
    assert_eq!(app.node("builds.detail.0").name, "window");
    app.click("builds.page.transfers");
    screenshot(&mut app, "transfers");
    assert!(app.node("builds.summary").name.contains("5 of 2974"));
    assert_eq!(app.node("builds.detail.1").name, "Uploaded");
    assert_eq!(
        app.node("builds.detail.1").value.as_deref(),
        Some("0.213  20890  5")
    );
    assert_eq!(app.node("builds.detail.5").name, "Downloaded");
    assert_eq!(
        app.node("builds.detail.5").value.as_deref(),
        Some("1.056  7543102  3")
    );
    app.click("builds.page.output");
    app.wait();
    screenshot(&mut app, "output");
    assert!(app.has("builds.output"));
    app.click("builds.page.compare");
    screenshot(&mut app, "compare");
    assert!(app.node("builds.summary").name.contains("5.50 s longer"));
    app.click(&format!("builds.job.{}", sample(1).id));
    app.click("builds.page.overview");
    assert_eq!(app.node("builds.duration").name, "3.10 s");
    app.click("builds.history.column.time");
    assert_eq!(app.node("builds.duration").name, "3.10 s");
    app.resize("main", 546.0, 360.0);
    screenshot(&mut app, "small");
    for tab in [
        "timeline",
        "crates",
        "tests",
        "transfers",
        "output",
        "compare",
    ] {
        app.click(&format!("builds.page.{tab}"));
        app.wait();
    }
}

#[test]
fn control_panel_and_the_monitor_share_one_server_setting() {
    let (_dir, state) = private();
    let mut app = open(&state, &["--settings"]);
    assert_eq!(app.active_window(), "builds.settings");
    assert_eq!(app.windows().len(), 1);
    assert!(app.node("builds.invite").disabled);
    screenshot(&mut app, "settings-off");
    assert!(app.node("builds.add-server").disabled);
    app.click("builds.master");
    app.wait();
    assert!(state.enabled());
    assert_eq!(state.settings().unwrap().mode, BuildMode::Local);
    assert!(!state.settings().unwrap().incoming);
    assert!(app.node("builds.invite").disabled);
    assert!(app.node("builds.remote").disabled);
    app.click("builds.enable");
    app.wait();
    assert!(state.settings().unwrap().incoming);
    assert!(!app.node("builds.invite").disabled);
    screenshot(&mut app, "settings");
    app.click("builds.invite");
    app.wait();
    assert!(app.has("builds.invitation"));
    app.pass(std::time::Duration::from_secs(601));
    assert!(!app.has("builds.invitation"));
    app.click("builds.add-server");
    assert!(app.node("builds.connect").disabled);
    app.type_text("100.101.102.103");
    assert!(app.node("builds.connect").disabled);
    screenshot(&mut app, "add");
    app.click("builds.code");
    app.type_text("one-time-code");
    assert!(!app.node("builds.connect").disabled);
    app.press("Escape");
    app.click("builds.master");
    app.wait();
    assert!(!state.enabled());
    app.click("builds.monitor");
    assert_eq!(app.active_window(), "main");
    screenshot(&mut app, "empty");
    app.click("builds.setup");
    app.click("builds.master");
    app.wait();
    app.click("builds.add-server");
    app.type_text("bad address");
    app.click("builds.code");
    app.type_text("one-time-code");
    app.press("Return");
    app.wait();
    assert!(app.node("builds.error.more").name.contains("IP address"));
    app.click("builds.ok");
    app.click("builds.back");
    app.click("builds.done");
    assert_eq!(app.active_window(), "main");
}

#[test]
fn connecting_and_removing_a_real_local_build_server() {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    let (_dir, state) = private();
    let (_server_dir, remote) = private();
    let server = Service::new(remote.clone(), Config::default()).unwrap();
    let code = remote.pairing_code().unwrap();
    let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = socket.local_addr().unwrap().to_string();
    // Pairing from Normal won't ask a real service manager to stop a local server.
    change(
        &state,
        &Settings {
            enabled: true,
            mode: BuildMode::Normal,
            ..Settings::default()
        },
    )
    .unwrap();
    let mut app = open(&state, &["--settings"]);
    app.click("builds.add-server");
    app.type_text(&address);
    app.click("builds.code");
    app.type_text(&code);
    app.click("builds.connect");
    let mut fds = [PollFd::new(&socket, PollFlags::IN)];
    let limit = Timespec {
        tv_sec: 10,
        tv_nsec: 0,
    };
    assert!(poll(&mut fds, Some(&limit)).unwrap() > 0);
    server.handle(socket.accept().unwrap().0).unwrap();
    app.wait();
    assert_eq!(
        state.remote().unwrap().unwrap().address.to_string(),
        address
    );
    assert!(app.node("builds.server").name.contains(&address));
    assert_eq!(state.settings().unwrap().mode, BuildMode::Remote);
    app.click("builds.local");
    app.wait();
    assert!(app.node("builds.remove").disabled);
    assert!(app.node("builds.add-server").disabled);
    assert!(state.remote().unwrap().is_some());
    app.click("builds.remote");
    app.wait();
    app.click("builds.remove");
    app.wait();
    assert!(state.remote().unwrap().is_none());
    assert!(!app.has("builds.remove"));
}

#[test]
fn directory_events_update_one_job_and_preserve_the_selection() {
    let (_dir, state) = private();
    let mut app = open(&state, &[]);
    let mut item = sample(0);
    item.status = None;
    item.stage = "Compiling".into();
    item.report = None;
    item.owner_pid = std::process::id();
    let stat = fs::read_to_string("/proc/self/stat").unwrap();
    item.owner_start = stat
        .rsplit_once(") ")
        .unwrap()
        .1
        .split_ascii_whitespace()
        .nth(19)
        .unwrap()
        .parse()
        .ok();
    item.started_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
        - 300;
    write(&state, &item);
    app.wait_until("the new build", |app| app.has("builds.status"));
    assert!(app.node("builds.status").name.contains("Compiling"));
    assert!(!app.node("builds.stop").disabled);
    let mut other = sample(1);
    other.started_ms = item.started_ms + 2;
    write(&state, &other);
    app.wait_until("both builds", |app| {
        app.node("builds.count").name == "2 jobs"
    });
    assert!(app.node("builds.status").name.contains("Compiling"));
    app.click("builds.stop");
    app.wait();
    assert!(
        app.node("builds.error.more")
            .name
            .contains("no longer running")
    );
    app.click("builds.ok");
    item.status = Some(101);
    write(&state, &item);
    app.wait_until("the final status", |app| {
        app.node("builds.status").name.contains("101")
    });
    assert!(app.node("builds.stop").disabled);
    app.click("builds.page.timeline");
    assert!(app.has("builds.no-report"));
}

fn catalog(state: &State, project: &doma_build_server::ToolProject) {
    let dir = state
        .settings_path()
        .parent()
        .unwrap()
        .join("tool-projects");
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join(format!("{}.json", project.key));
    let temp = file.with_extension("tmp");
    fs::write(&temp, serde_json::to_vec(project).unwrap()).unwrap();
    fs::rename(temp, file).unwrap();
}

#[test]
fn limit_changes_are_applied_together_and_permissions_stay_with_one_project() {
    let (_dir, state) = private();
    let mut app = open(&state, &["--settings"]);
    app.click("builds.properties.2");
    app.click("limits.parallel");
    app.press("Up");
    app.click("limits.cpu");
    app.press("Down");
    app.click("limits.memory");
    app.press("Down");
    app.click("limits.cache");
    app.press("Up");
    app.click("limits.history");
    app.press("Up");
    assert_eq!(state.settings().unwrap().limits.parallel, 0);
    screenshot(&mut app, "limits");
    app.click("limits.apply");
    app.wait();
    let limits = state.settings().unwrap().limits;
    assert_eq!(limits.parallel, 1);
    assert_eq!((limits.cpu_percent, limits.memory_percent), (89, 54));
    assert_eq!((limits.cache_gib, limits.history), (17, 301));
    assert!(app.node("limits.apply").disabled);
    app.click("builds.properties.3");
    assert!(app.has("limits.empty"));
    for key in ["a", "b"] {
        catalog(
            &state,
            &doma_build_server::ToolProject {
                key: key.repeat(64),
                name: "demo".into(),
                ..Default::default()
            },
        );
    }
    app.wait_until("the new projects", |a| a.has("limits.project"));
    assert!(app.node("limits.network").disabled);
    app.click("limits.project");
    app.click("limits.project.0");
    app.click("limits.network");
    app.wait();
    app.click("limits.fuse");
    app.wait();
    screenshot(&mut app, "permissions");
    let saved = state.settings().unwrap();
    let first = saved.projects[&"a".repeat(64)];
    assert!(first.network && first.fuse && !first.kvm);
    assert_eq!(saved.projects.len(), 1);
    app.click("limits.project");
    app.click("limits.project.1");
    app.click("limits.kvm");
    app.wait();
    let second = state.settings().unwrap().projects[&"b".repeat(64)];
    assert!(second.kvm && !second.network && !second.fuse);
    app.click("limits.kvm");
    app.wait();
    assert_eq!(state.settings().unwrap().projects, saved.projects);
}

#[test]
fn a_restored_remote_address_is_prefilled_but_a_pairing_code_is_still_required() {
    let (_dir, state) = private();
    state
        .restore_profile(
            &doma_profile::BuildServerSettings {
                enabled: true,
                mode: doma_profile::BuildMode::Remote,
                remote: Some("100.64.11.10:42173".parse().unwrap()),
                ..Default::default()
            },
            None,
            false,
        )
        .unwrap();
    let mut app = open(&state, &["--settings"]);
    assert_eq!(app.node("builds.server").name, "100.64.11.10  (pair again)");
    assert!(app.node("builds.remote").disabled);
    assert!(state.remote().unwrap().is_none());
    app.click("builds.add-server");
    assert_eq!(app.node("builds.ip").value.as_deref(), Some("100.64.11.10"));
    assert!(app.node("builds.connect").disabled);
    app.click("builds.code");
    app.type_text("one-time-code");
    assert!(!app.node("builds.connect").disabled);
}
