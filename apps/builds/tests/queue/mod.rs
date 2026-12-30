//! One isolated history directory, with the same jobs a live reader sees.
use super::{change, open, private, sample, screenshot, write};
use doma_build_server::{BuildMode, Record, Settings, State, Usage};
use doma_toolkit::{Carried, MouseButton};
use std::fs;

fn active(id: usize, args: &str, stage: &str, age: u64) -> Record {
    let mut job = sample(id);
    job.args = args.split_whitespace().map(str::to_owned).collect();
    job.stage = stage.into();
    job.status = None;
    job.report = None;
    job.server_id = "local".into();
    job.owner_pid = std::process::id();
    let stat = fs::read_to_string("/proc/self/stat").unwrap();
    job.owner_start = stat
        .rsplit_once(") ")
        .unwrap()
        .1
        .split_ascii_whitespace()
        .nth(19)
        .unwrap()
        .parse()
        .ok();
    job.started_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
        - age;
    job.transfer.download_ms = 0;
    job
}

fn id(i: usize) -> String {
    format!("builds.job.{i:032x}")
}

fn busy(state: &State) {
    change(
        state,
        &Settings {
            enabled: true,
            incoming: true,
            mode: BuildMode::Local,
            ..Settings::default()
        },
    )
    .unwrap();
    let jobs = [
        (
            "doma-os",
            "mail-drafts",
            "test -p doma-mail --lib",
            "Building · 12 of 47 crates",
            9000,
            Some((9925, 512)),
        ),
        (
            "doma-os",
            "panel-layout",
            "build -p doma-settings --release",
            "Building · 39 of 52 crates",
            26000,
            Some((21325, 1536)),
        ),
        (
            "doma-os",
            "file-names",
            "test -p doma-explorer --test model",
            "Testing · 18 of 26 tests",
            43000,
            Some((8750, 384)),
        ),
        (
            "atlas",
            "map-labels",
            "build -p atlas-view",
            "Linking",
            67000,
            Some((0, 128)),
        ),
        (
            "doma-os",
            "printer-queue",
            "build -p doma-printers",
            "Waiting for the worktree",
            3000,
            None,
        ),
        (
            "doma-os",
            "profile-sync",
            "test -p doma-profile --lib",
            "Waiting for the build server",
            6000,
            None,
        ),
    ];
    for (i, (project, branch, args, phase, age, usage)) in jobs.iter().enumerate() {
        let mut job = active(i, args, phase, *age);
        job.project = project.to_string();
        job.branch = branch.to_string();
        job.usage = usage.map(|(cpu, ram)| Usage {
            cpu_hundredths: Some(cpu),
            memory_bytes: Some(ram << 20),
        });
        write(state, &job);
    }
    for (i, (branch, args, status)) in [
        ("search-paths", "test -p doma-search --lib", 101),
        ("main", "build -p atlas-core", 0),
        ("print-preview", "test -p doma-print --no-run", 0),
        ("main", "check -p doma-toolkit", 0),
        ("mail-drafts", "build -p doma-mail", 101),
        ("map-labels", "clippy -p atlas-view", 0),
        ("profile-sync", "test -p doma-profile --lib", 0),
    ]
    .into_iter()
    .enumerate()
    {
        let mut job = sample(i + 6);
        job.project = if args.contains("atlas-") {
            "atlas"
        } else {
            "doma-os"
        }
        .into();
        job.args = args.split_whitespace().map(str::to_owned).collect();
        job.branch = branch.into();
        job.status = Some(status);
        job.report = None;
        job.elapsed_ms = [20140, 13390, 19730, 17650, 28270, 4020, 8710][i];
        write(state, &job);
    }
}

#[test]
fn a_folder_build_shows_packages_and_live_readings_until_transfer() {
    let (_dir, state) = private();
    let mut job = active(1, "", "Building · 118 of 301 packages", 0);
    job.args = vec![doma_build_server::folder::TASK.into()];
    job.usage = Some(Usage {
        cpu_hundredths: Some(17250),
        memory_bytes: Some(384 << 20),
    });
    write(&state, &job);
    let mut app = open(&state, &[]);
    app.resize("main", 980., 668.);
    let bar = format!("builds.progress.{}", job.id);
    let cpu = format!("builds.cpu.{}", job.id);
    let ram = format!("builds.ram.{}", job.id);
    assert!(app.has(&bar));
    assert!(
        app.node(&id(1))
            .value
            .unwrap()
            .starts_with("Install from a folder, Building 118 of 301")
    );
    assert_eq!(app.node(&cpu).name, "172.50%");
    assert_eq!(app.node(&ram).name, "384.0 MiB");
    job.stage = "Returning files".into();
    job.usage = None;
    write(&state, &job);
    app.wait_until("the programs are on their way", |app| !app.has(&bar));
    assert_eq!(app.node(&cpu).name, "—");
    assert_eq!(app.node(&ram).name, "—");
}

#[test]
fn live_jobs_stay_above_independently_scrolling_history() {
    let (_dir, state) = private();
    busy(&state);
    let mut app = open(&state, &[]);
    app.resize("main", 980., 668.);
    screenshot(&mut app, "queue");
    assert_eq!(app.node("builds.running").name, "4 running, 2 waiting");
    assert_eq!(app.node("builds.failures").name, "2 failed");
    assert!(app.node("builds.total.0").name.contains("400.00%"));
    assert!(app.node("builds.total.0").name.contains("2.5 GiB"));
    assert_eq!(app.node(&format!("builds.cpu.{:032x}", 3)).name, "0.00%");
    assert_eq!(app.node(&format!("builds.ram.{:032x}", 4)).name, "—");
    assert!(!app.has(&format!("builds.cpu.{:032x}", 6)));
    assert!(app.has(&format!("builds.progress.{:032x}", 0)));
    assert!(!app.has(&format!("builds.progress.{:032x}", 3)));
    assert!(
        app.node(&id(0))
            .value
            .unwrap()
            .starts_with("Test, Compiling 12 of 47")
    );
    assert!(
        app.node(&id(8))
            .value
            .unwrap()
            .starts_with("Build tests, Finished")
    );
    assert!(app.node(&id(0)).selected);
    app.click("builds.live.column.cpu");
    assert!(app.node(&id(3)).bounds.y < app.node(&id(0)).bounds.y);
    assert!(app.node(&id(1)).bounds.y < app.node(&id(4)).bounds.y);
    app.click("builds.history.column.status");
    assert!(app.node(&id(10)).bounds.y < app.node(&id(7)).bounds.y);
    assert!(app.node(&id(0)).selected);
    app.click("builds.copy");
    assert_eq!(
        app.copied(),
        Some(&Carried::text("cargo test -p doma-mail --lib"))
    );
    app.resize("main", 546., 360.);
    assert!(app.has("builds.live.column.cpu"));
    assert!(app.has("builds.live.column.ram"));
    let before = app.node("builds.live").bounds;
    app.scroll("builds.history", 70.);
    assert_eq!(app.node("builds.live").bounds, before);
    app.set_scale(2.);
    screenshot(&mut app, "queue-small");
}

#[test]
fn a_finished_job_keeps_its_selection_and_never_opens_the_replacement() {
    let (_dir, state) = private();
    busy(&state);
    let mut app = open(&state, &[]);
    app.resize("main", 980., 668.);
    let job = id(0);
    app.click(&job);
    let mut selected = state.record(&format!("{:032x}", 0)).unwrap().unwrap();
    selected.status = Some(101);
    write(&state, &selected);
    app.wait_until("selected job moved to history", |app| {
        app.node("builds.stop").disabled
    });
    // Same location and click time as the original press.
    app.press_button(MouseButton::Left);
    app.release_button(MouseButton::Left);
    assert!(app.has("builds.command"));
    assert!(app.node(&job).selected);
    app.click("builds.copy");
    assert_eq!(
        app.copied(),
        Some(&Carried::text("cargo test -p doma-mail --lib"))
    );
    app.click(&id(1));
    assert!(!app.node("builds.stop").disabled);
    app.right_click(&id(7));
    assert!(
        app.open_menu()
            .iter()
            .any(|item| item.id == "builds.stop" && item.disabled)
    );
    app.press("Escape");
    app.double_click(&id(1));
    app.wait();
    assert!(app.has("builds.output") || app.has("builds.output-empty"));
}

#[test]
fn live_totals_separate_servers_and_show_missing_or_expired_readings() {
    let (_dir, state) = private();
    let mut a = active(0, "test", "Testing", 5000);
    a.usage = Some(Usage {
        cpu_hundredths: Some(10000),
        memory_bytes: Some(1 << 30),
    });
    let mut b = active(1, "build", "Building", 7000);
    b.usage = Some(Usage {
        cpu_hundredths: None,
        memory_bytes: Some(1 << 30),
    });
    let mut c = active(2, "check", "Building", 9000);
    c.server_id = "other".into();
    c.server = "laptop".into();
    c.usage = Some(Usage {
        cpu_hundredths: Some(7500),
        memory_bytes: None,
    });
    for r in [&a, &b, &c] {
        write(&state, r);
    }
    let mut app = open(&state, &[]);
    let first = app.node("builds.total.0").name;
    let second = app.node("builds.total.1").name;
    assert!(
        first.contains("studio") && first.contains("100.00% (1 of 2)") && first.contains("2.0 GiB"),
        "{first}"
    );
    assert!(
        second.contains("laptop") && second.contains("75.00%") && second.contains("Unavailable"),
        "{second}"
    );
    a.usage_updated_ms = Some(1);
    write(&state, &a);
    app.wait_until("old readings have expired", |app| {
        app.node("builds.total.0").name.contains("Unavailable")
    });
    assert_eq!(
        app.node(&format!("builds.cpu.{}", a.id)).name,
        "Unavailable"
    );
    assert!(app.node("builds.total.0").name.contains("1.0 GiB (1 of 2)"));
}

#[test]
fn a_closed_marker_rereads_a_job_even_without_a_new_report() {
    let (_dir, state) = private();
    let mut job = active(0, "test", "Testing", 5000);
    // The process owns an open marker until it exits. Give the report the
    // PID and start time of a child still waiting for its input to close.
    let mut child = std::process::Command::new("cat")
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    job.owner_pid = child.id();
    let stat = fs::read_to_string(format!("/proc/{}/stat", job.owner_pid)).unwrap();
    job.owner_start = stat
        .rsplit_once(") ")
        .unwrap()
        .1
        .split_ascii_whitespace()
        .nth(19)
        .unwrap()
        .parse()
        .ok();
    write(&state, &job);
    let mut app = open(&state, &[]);
    let file = fs::File::create_new(state.history_dir().join("running").join(&job.id)).unwrap();
    assert!(!app.node("builds.stop").disabled);
    drop(child.stdin.take());
    child.wait().unwrap();
    drop(file);
    app.wait_until("the launcher disappeared", |app| {
        app.node("builds.status").name.contains("Interrupted")
    });
    assert!(!app.has("builds.live"));
}
