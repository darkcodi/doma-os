//! Run in private homes with two independent Doma states. The installed Cargo
//! front door talks to the real server over TCP. Build doma-build-worker first,
//! or set DOMA_BUILD_WORKER to a matching binary, for the full server tests.

mod registry;

use anyhow::{Context, Result, ensure};
use doma_build_engine::Config;
use doma_build_server::{Service, State};
use registry::{Registry, Version};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use std::fs;
use std::net::TcpListener;
use std::os::unix::fs::symlink;
use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Arc;
use std::thread;
use tempfile::TempDir;

struct Running(std::process::Child);
impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn the_pc_reports_ready_only_after_it_can_accept_a_build_connection() -> Result<()> {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;
    use std::time::Duration;

    let home = tempfile::tempdir()?;
    let socket = home.path().join("notify");
    let notifications = UnixDatagram::bind(&socket)?;
    let mut server = Command::new(env!("CARGO_BIN_EXE_doma-build-server"));
    server
        .env_clear()
        .env("HOME", home.path())
        .env("NOTIFY_SOCKET", &socket)
        .args(["serve", "--listen"]);
    let taken = TcpListener::bind("127.0.0.1:0")?;
    let failed = server.arg(taken.local_addr()?.to_string()).output()?;
    assert!(!failed.status.success());
    let mut fds = [PollFd::new(&notifications, PollFlags::IN)];
    assert_eq!(poll(&mut fds, Some(&Timespec::default()))?, 0);
    drop(taken);
    let mut running = Running(server.stdout(Stdio::piped()).spawn()?);
    notifications.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut message = [0; 64];
    let count = notifications.recv(&mut message)?;
    assert_eq!(&message[..count], b"READY=1");
    let mut address = String::new();
    BufReader::new(running.0.stdout.take().unwrap()).read_line(&mut address)?;
    let laptop = State::new(home.path().join("laptop"), home.path().join("cache"));
    let pc = State::new(
        home.path().join(".local/state/doma/builds"),
        home.path().join("pc-cache"),
    );
    laptop.connect(&address, Some(&pc.pairing_code()?))?;
    Ok(())
}

struct Pair {
    root: TempDir,
    laptop: State,
    pc: State,
    listener: TcpListener,
    server: Arc<Service>,
}

impl Pair {
    fn new(worker: Option<PathBuf>) -> Result<Self> {
        let root = tempfile::tempdir()?;
        let state = |name: &str| {
            State::new(
                root.path().join(name).join("state"),
                root.path().join(name).join("cache"),
            )
        };
        let pc = state("server");
        let laptop = state("laptop");
        let server = Arc::new(Service::new(
            pc.clone(),
            Config {
                worker,
                parallel: 2,
                processors: 2,
                ..Config::default()
            },
        )?);
        let listener = TcpListener::bind("127.0.0.1:0")?;
        symlink(env!("CARGO_BIN_EXE_doma-cargo"), root.path().join("cargo"))?;
        let pair = Self {
            root,
            laptop,
            pc,
            listener,
            server,
        };
        let code = pair.pc.pairing_code()?;
        let address = pair.listener.local_addr()?.to_string();
        pair.served(|| pair.laptop.connect(&address, Some(&code)))?;
        Ok(pair)
    }

    fn served<T>(&self, call: impl FnOnce() -> Result<T>) -> Result<T> {
        self.served_jobs(1, call)
    }

    fn served_jobs<T>(&self, count: usize, call: impl FnOnce() -> Result<T>) -> Result<T> {
        thread::scope(|scope| {
            let task = scope.spawn(|| -> Result<()> {
                let wait = Timespec {
                    tv_sec: 10,
                    tv_nsec: 0,
                };
                let mut fds = [PollFd::new(&self.listener, PollFlags::IN)];
                for _ in 0..count {
                    ensure!(poll(&mut fds, Some(&wait))? > 0, "No client connected.");
                    self.server.handle(self.listener.accept()?.0)?;
                }
                Ok(())
            });
            let result = call()?;
            task.join().unwrap()?;
            Ok(result)
        })
    }

    fn project(&self, name: &str) -> Result<PathBuf> {
        let project = self.root.path().join(name);
        fs::create_dir_all(project.join("src"))?;
        fs::write(
            project.join("Cargo.toml"),
            "[package]\nname='speed'\nversion='0.1.0'\nedition='2024'\n",
        )?;
        fs::write(
            project.join("src/main.rs"),
            r#"
fn main() { println!("{} {}",std::env::var("HOME").unwrap(),std::env::args().nth(1).unwrap_or_default()); }
#[test] fn checks() { assert_eq!(std::env::var("HOME").unwrap(),"/home/build"); }
#[test] fn failed() { panic!("failure inside the server"); }
"#,
        )?;
        Ok(project)
    }

    fn command(&self, project: &Path) -> Command {
        let home = self.root.path().join("laptop");
        let mut command = Command::new(self.root.path().join("cargo"));
        command
            .current_dir(project)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", &home)
            .env("DOMA_BUILD_STATE", home.join("state"))
            .env("DOMA_BUILD_CACHE", home.join("cache"));
        command
    }

    fn cargo(&self, project: &Path, args: &[&str], status: i32) -> Result<Output> {
        let output = self.served(|| Ok(self.command(project).args(args).output()?))?;
        ensure!(
            output.status.code() == Some(status),
            "cargo {args:?} returned {output:?}"
        );
        Ok(output)
    }
}

fn worker() -> Result<PathBuf> {
    let path = std::env::var_os("DOMA_BUILD_WORKER")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_BIN_EXE_doma-build-server")).with_file_name("doma-build-worker")
        });
    path.canonicalize()
        .context("Run cargo build -p doma-build-worker before this test")
}

#[test]
fn an_unreachable_configured_server_never_falls_back_to_local_cargo() -> Result<()> {
    let pair = Pair::new(None)?;
    let mut command = pair.command(&pair.project("offline")?);
    let mut local = pair.command(&pair.root.path().join("offline"));
    let state = pair.laptop.clone();
    drop(pair.listener);
    // If a local Cargo were started despite the lost connection, even the
    // error message would come from this test program.
    let output = command
        .env("DOMA_LOCAL_CARGO", std::env::current_exe()?)
        .arg("build")
        .output()?;
    assert_eq!(output.status.code(), Some(101));
    assert!(String::from_utf8_lossy(&output.stderr).contains("Cannot reach the build server"));
    let report = state.history()?.remove(0);
    assert_eq!(report.status, Some(101));
    // `doma hit` tells it when something turns out to be bad.
    let folder = pair.root.path().join("offline").canonicalize()?;
    assert_eq!(report.folder, Some(folder));
    assert!(!report.by.is_empty(), "nobody has started this");
    let output = local
        .env("DOMA_LOCAL_CARGO", std::env::current_exe()?)
        .env("DOMA_BUILD_LOCAL", "1")
        .args(["build", "--list"])
        .output()?;
    assert!(output.status.success(), "{output:?}");
    Ok(())
}

#[test]
fn the_laptop_queue_only_steps_aside_for_the_pcs_rust_commands() -> Result<()> {
    let pair = Pair::new(None)?;
    let root = pair.root.path();
    let project = pair.project("via-queue")?;
    let line = root.join("queue");
    symlink(std::env::current_exe()?, root.join("no-build"))?;
    let queue = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/queue.sh");
    for (binary, name) in [
        (env!("CARGO_BIN_EXE_doma-build-server"), "doma-build-server"),
        (env!("CARGO_BIN_EXE_doma-cargo"), "doma-cargo"),
    ] {
        symlink(binary, root.join(name))?;
    }
    // Some tools put their own Cargo first. If the queue mistakenly starts
    // it, this test binary will never generate the launcher's error.
    let plain = root.join("plain");
    fs::create_dir(&plain)?;
    symlink(std::env::current_exe()?, plain.join("cargo"))?;
    let mut paths = vec![plain, root.to_owned()];
    paths.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap()));
    let path = std::env::join_paths(paths)?;
    let queued = |name: &str| {
        let mut command = Command::new("bash");
        command
            .env_clear()
            .env("PATH", &path)
            .env("HOME", root.join("laptop"))
            .env("DOMA_BUILD_STATE", root.join("laptop/state"))
            .env("DOMA_BUILD_CACHE", root.join("laptop/cache"))
            .env("DOMA_LOCAL_CARGO", root.join("no-build"))
            .env("DOMA_QUEUE_DIR", &line)
            .current_dir(&project)
            .arg(&queue)
            .arg(name);
        command
    };
    drop(pair.listener);
    let offline = queued("cargo")
        .args(["+stable", "--color=never", "nextest", "run"])
        .output()?;
    assert_eq!(offline.status.code(), Some(101), "{offline:?}");
    assert!(String::from_utf8_lossy(&offline.stderr).contains("Cannot reach the build server"));
    assert!(!line.exists(), "a remote command used a local slot");
    for (i, mut local) in [queued("cargo"), queued("cargo")].into_iter().enumerate() {
        if i == 0 {
            local.args(["fmt", "--list"]);
        } else {
            local.env("DOMA_BUILD_LOCAL", "1").args(["test", "--list"]);
        }
        let result = local.output()?;
        assert!(result.status.success(), "{result:?}");
        assert!(line.exists(), "a local command didn't queue");
        fs::remove_dir_all(&line)?;
    }
    let nested = queued("cargo-nextest")
        .env("DOMA_QUEUE_PLACE", "1")
        .args(["nextest", "run", "--locked"])
        .output()?;
    assert_eq!(nested.status.code(), Some(101), "{nested:?}");
    assert!(String::from_utf8_lossy(&nested.stderr).contains("Cannot reach the build server"));
    fs::write(root.join("laptop/state/remote.json"), "broken settings")?;
    let invalid = queued("cargo").arg("check").output()?;
    assert_eq!(invalid.status.code(), Some(101), "{invalid:?}");
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("settings could not be read"));
    assert!(
        !line.exists(),
        "a broken server setting caused a local build"
    );
    Ok(())
}

#[test]
#[ignore = "requires a built doma-build-worker and Bubblewrap"]
fn builds_return_working_artifacts_and_tests_run_on_the_pc() -> Result<()> {
    let pair = Pair::new(Some(worker()?))?;
    let project = pair.project("project with spaces")?;
    let args = [
        "build",
        "--offline",
        "--target-dir",
        "other output",
        "--message-format=json-render-diagnostics",
    ];
    let first = pair.cargo(&project, &args, 0)?;
    let messages = String::from_utf8(first.stdout)?;
    let executable = project.join("other output/debug/speed");
    let mut seen = false;
    for line in messages.lines() {
        let msg: serde_json::Value = serde_json::from_str(line)?;
        if msg["reason"] == "compiler-artifact" {
            assert_eq!(msg["executable"], executable.to_str().unwrap());
            seen = true;
        }
    }
    assert!(seen && executable.is_file(), "{messages}");
    assert!(project.join("Cargo.lock").is_file());
    assert!(pair.laptop.history()?[0].transfer.downloaded_bytes > 0);
    pair.cargo(&project, &args, 0)?;
    let second = pair.laptop.history()?.remove(0);
    assert_eq!(second.transfer.downloaded_files, 0);
    assert_eq!(second.transfer.uploaded_files, 1, "the new Cargo.lock");
    assert!(second.report.unwrap().units.iter().any(|u| u.fresh));
    pair.cargo(&project, &args, 0)?;
    assert_eq!(pair.laptop.history()?[0].transfer.uploaded_bytes, 0);
    let run = pair.cargo(
        &project,
        &[
            "run",
            "--offline",
            "--target-dir",
            "other output",
            "--",
            "locally",
        ],
        0,
    )?;
    assert_eq!(
        String::from_utf8(run.stdout)?.trim(),
        format!("{} locally", pair.root.path().join("laptop").display())
    );
    let test = pair.cargo(&project, &["test", "--offline"], 101)?;
    assert_eq!(
        pair.laptop.history()?[0].transfer.uploaded_files,
        0,
        "do not send an earlier target folder"
    );
    assert!(
        String::from_utf8_lossy(&test.stdout).contains("failure inside the server")
            || String::from_utf8_lossy(&test.stderr).contains("failure inside the server")
    );
    let report = pair.laptop.history()?.remove(0).report.unwrap();
    assert_eq!(report.tests.len(), 2);
    assert_eq!(report.suites[0].passed, 1);
    assert_eq!(report.suites[0].failed, 1);
    pair.cargo(
        &project,
        &["test", "--offline", "--", "checks", "--exact"],
        0,
    )?;
    assert_eq!(
        pair.laptop.history()?[0]
            .report
            .as_ref()
            .unwrap()
            .tests
            .len(),
        1
    );
    fs::write(project.join("src/main.rs"), "fn main() { wrong(); }")?;
    let failure = pair.cargo(
        &project,
        &["check", "--offline", "--message-format=short"],
        101,
    )?;
    assert!(String::from_utf8_lossy(&failure.stderr).contains("wrong"));
    assert_eq!(pair.pc.history()?.len(), 7);
    Ok(())
}

#[test]
#[ignore = "requires a built doma-build-worker, Bubblewrap and libxkbcommon"]
fn native_programs_use_the_laptops_environment_and_requested_output_folder() -> Result<()> {
    let pair = Pair::new(Some(worker()?))?;
    let project = pair.project("native")?;
    fs::write(
        project.join("src/main.rs"),
        r#"
#[link(name = "xkbcommon")]
unsafe extern "C" { fn xkb_keysym_to_utf32(keysym: u32) -> u32; }
fn main() {
    let letter = unsafe { xkb_keysym_to_utf32(65) };
    println!("{} {}", char::from_u32(letter).unwrap(), std::env::var("HOME").unwrap());
}
"#,
    )?;
    let output = project.join("local programs/debug/speed");
    let args = [
        "build",
        "--offline",
        "--config",
        "build.target-dir='local programs'",
    ];
    let built = pair.cargo(&project, &args, 0)?;
    ensure!(output.is_file(), "Missing {}. {built:?}", output.display());
    let home = pair.root.path().join("laptop");
    let run = Command::new(output)
        .env_clear()
        .env("HOME", &home)
        .output()?;
    ensure!(run.status.success(), "{run:?}");
    assert_eq!(
        String::from_utf8(run.stdout)?.trim(),
        format!("A {}", home.display())
    );
    fs::create_dir(project.join(".cargo"))?;
    fs::write(
        project.join(".cargo/other.toml"),
        "[build]\ntarget-dir = 'by file'\n",
    )?;
    let mut command = pair.command(&project);
    command
        .env("CARGO_BUILD_TARGET_DIR", "by environment")
        .args(["build", "--offline", "--config=.cargo/other.toml"]);
    let file = pair.served(|| Ok(command.output()?))?;
    ensure!(
        file.status.success() && project.join("by file/debug/speed").is_file(),
        "{file:?}"
    );
    let special = pair.served(|| Ok(command.env("CARGO_TARGET_DIR", "preferred").output()?))?;
    ensure!(
        special.status.success() && project.join("preferred/debug/speed").is_file(),
        "{special:?}"
    );
    assert!(!project.join("by environment").exists());
    Ok(())
}

#[test]
#[ignore = "requires a built doma-build-worker and Bubblewrap"]
fn simultaneous_git_worktrees_do_not_see_each_others_edits() -> Result<()> {
    let pair = Pair::new(Some(worker()?))?;
    let source = pair.project("first")?;
    let other = pair.root.path().join("other");
    let git = |args: &[&str]| -> Result<()> {
        let status = Command::new("git")
            .current_dir(&source)
            .env("HOME", pair.root.path())
            .args([
                "-c",
                "user.name=Builder",
                "-c",
                "user.email=builder@example.test",
            ])
            .args(args)
            .output()?;
        ensure!(status.status.success(), "{status:?}");
        Ok(())
    };
    git(&["init", "-q"])?;
    git(&["add", "."])?;
    git(&["commit", "-qm", "first"])?;
    git(&["worktree", "add", "--detach", other.to_str().unwrap()])?;
    fs::write(
        source.join("src/main.rs"),
        "fn main(){println!(\"first\");}",
    )?;
    fs::write(
        other.join("src/main.rs"),
        "fn main(){println!(\"second\");}",
    )?;
    let run = |dir: &Path| -> Result<String> {
        let out = pair.cargo(dir, &["run", "--offline", "--quiet"], 0)?;
        Ok(String::from_utf8(out.stdout)?)
    };
    let (a, b) = thread::scope(|scope| {
        let first = scope.spawn(|| run(&source));
        let second = scope.spawn(|| run(&other));
        (first.join().unwrap(), second.join().unwrap())
    });
    assert_eq!(a?, "first\n");
    assert_eq!(b?, "second\n");
    assert_eq!(pair.pc.history()?.len(), 2);
    Ok(())
}

#[test]
#[ignore = "uses the developer's Doma checkout, its downloaded public dependencies and a built worker"]
fn build_and_test_the_current_doma_checkout() -> Result<()> {
    let pair = Pair::new(Some(worker()?))?;
    let project = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap();
    let output = pair.root.path().join("outputs");
    let target = output.to_str().unwrap();
    let args = [
        "build",
        "--locked",
        "--target-dir",
        target,
        "-p",
        "doma-numbers",
    ];
    pair.cargo(project, &args, 0)?;
    assert!(output.join("debug/libdoma_numbers.rlib").is_file());
    let first = pair.laptop.history()?.remove(0);
    eprintln!(
        "Doma first build {}ms {:?} {:?}",
        first.elapsed_ms,
        first.transfer,
        first
            .report
            .as_ref()
            .map(|r| (&r.toolchain, r.fetch_ms, r.build_ms))
    );
    pair.cargo(project, &args, 0)?;
    let second = pair.laptop.history()?.remove(0);
    eprintln!(
        "Doma warm build {}ms {:?}",
        second.elapsed_ms, second.transfer
    );
    assert_eq!(second.transfer.uploaded_files, 0);
    assert_eq!(second.transfer.downloaded_files, 0);
    let out = pair.cargo(
        project,
        &[
            "test",
            "--locked",
            "--target-dir",
            target,
            "-p",
            "doma-numbers",
            "--lib",
            "roots_are_exact_where_they_can_be",
        ],
        0,
    )?;
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("1 passed")
            || String::from_utf8_lossy(&out.stderr).contains("1 passed"),
        "{out:?}"
    );
    let tests = pair.laptop.history()?.remove(0);
    assert_eq!(tests.report.unwrap().tests.len(), 1);
    Ok(())
}

#[test]
#[ignore = "requires a built doma-build-worker and Bubblewrap"]
fn either_monitor_can_stop_the_remote_test_and_release_the_worktree() -> Result<()> {
    use rustix::process::{Pid, PidfdFlags, pidfd_open};
    use std::io::Read;
    use std::process::Stdio;
    use std::time::{Duration, Instant};
    let pair = Pair::new(Some(worker()?))?;
    let project = pair.project("cancel")?;
    fs::write(
        project.join("src/main.rs"),
        r#"
fn main() {}
#[test] fn wait_for_cancellation() {
    println!("waiting-for-cancel");
    loop { std::thread::park(); }
}
"#,
    )?;
    for monitor in [&pair.laptop, &pair.pc] {
        pair.served(|| {
            let mut child = Running(
                pair.command(&project)
                    .args(["test", "--offline", "--", "--nocapture"])
                    .stdout(Stdio::piped())
                    .spawn()?,
            );
            let pipe = child.0.stdout.as_mut().unwrap();
            let mut out = Vec::new();
            let deadline = Instant::now() + Duration::from_secs(20);
            loop {
                let left = deadline.saturating_duration_since(Instant::now());
                let wait = Timespec::try_from(left)?;
                let mut fds = [PollFd::new(pipe, PollFlags::IN)];
                ensure!(poll(&mut fds, Some(&wait))? > 0, "The test didn't start.");
                let mut buffer = [0; 1024];
                let count = pipe.read(&mut buffer)?;
                ensure!(count > 0, "No signal from the test.");
                out.extend_from_slice(&buffer[..count]);
                if String::from_utf8_lossy(&out).contains("waiting-for-cancel") {
                    break;
                }
            }
            let active = monitor
                .history()?
                .into_iter()
                .find(|job| job.status.is_none())
                .context("no active job")?;
            monitor.cancel(&active.id)?;
            let pid = pidfd_open(
                Pid::from_raw(child.0.id() as i32).unwrap(),
                PidfdFlags::empty(),
            )?;
            let mut fds = [PollFd::new(&pid, PollFlags::IN)];
            ensure!(
                poll(
                    &mut fds,
                    Some(&Timespec {
                        tv_sec: 10,
                        tv_nsec: 0
                    })
                )? > 0,
                "The remote test was not cancelled."
            );
            assert_eq!(child.0.wait()?.code(), Some(130));
            Ok(())
        })?;
        assert_eq!(pair.pc.history()?[0].status, Some(130));
        assert_eq!(pair.laptop.history()?[0].status, Some(130));
    }
    pair.cargo(&project, &["check", "--offline"], 0)?;
    Ok(())
}

#[test]
#[ignore = "requires cargo-nextest, a built doma-build-worker and Bubblewrap"]
fn nextest_reports_individual_times_back_to_the_laptop() -> Result<()> {
    let pair = Pair::new(Some(worker()?))?;
    let project = pair.project("nextest")?;
    fs::write(
        project.join("src/main.rs"),
        r#"
fn main() {}
#[test] fn one() { assert_eq!(std::env::var("HOME").unwrap(),"/home/build"); }
#[test] fn two() { assert!(std::path::Path::new("/workspace/Cargo.toml").exists()); }
"#,
    )?;
    let out = pair.cargo(&project, &["nextest", "run", "--offline"], 0)?;
    assert!(String::from_utf8_lossy(&out.stderr).contains("PASS"));
    let report = pair.laptop.history()?.remove(0).report.unwrap();
    assert_eq!(report.tests.len(), 2);
    assert!(
        report
            .tests
            .iter()
            .all(|test| test.result == "passed" && test.elapsed_ms.is_some())
    );
    fs::write(
        project.join("src/lib.rs"),
        "/// ```\n/// assert_eq!(speed::value(), 7);\n/// ```\npub fn value() -> u8 { 7 }",
    )?;
    let out = pair.cargo(&project, &["test", "--offline"], 0)?;
    assert!(String::from_utf8_lossy(&out.stderr).contains("nextest measures"));
    for monitor in [&pair.pc, &pair.laptop] {
        let mut history = monitor.history()?;
        assert_eq!(history.len(), 2);
        let latest = history.remove(0);
        assert_eq!(latest.args[0], "test");
        let report = latest.report.unwrap();
        assert_eq!(report.tests.len(), 3, "{:?}", report.tests);
        assert!(report.tests.iter().all(|test| test.result == "passed"));
        assert_eq!(
            report
                .tests
                .iter()
                .filter(|test| {
                    matches!(test.name.as_str(), "one" | "two")
                        && test.elapsed_ms.is_some()
                        && !test.observed
                })
                .count(),
            2
        );
        assert!(report.spans.iter().any(|span| span.kind == "doctest"));
    }
    Ok(())
}

#[test]
#[ignore = "requires clippy, a built doma-build-worker and Bubblewrap"]
fn explicit_manifest_lint_and_unrun_test_paths_work_for_tools() -> Result<()> {
    let pair = Pair::new(Some(worker()?))?;
    let project = pair.project("specific")?;
    let manifest = project.join("Cargo.toml");
    let outside = pair.root.path().join("caller");
    fs::create_dir(&outside)?;
    pair.cargo(
        &outside,
        &[
            "clippy",
            "--offline",
            "--manifest-path",
            manifest.to_str().unwrap(),
            "--",
            "-D",
            "warnings",
        ],
        0,
    )?;
    let out = pair.cargo(
        &outside,
        &[
            "test",
            "--no-run",
            "--offline",
            "--manifest-path",
            manifest.to_str().unwrap(),
            "--target-dir",
            "bin",
            "--message-format=json",
        ],
        0,
    )?;
    let lines = String::from_utf8(out.stdout)?;
    let executable = lines
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .find_map(|v| v["executable"].as_str().map(PathBuf::from))
        .context("Missing test executable.")?;
    ensure!(
        executable.starts_with(outside.join("bin")) && executable.is_file(),
        "{lines}"
    );
    Ok(())
}

#[test]
#[ignore = "requires a built doma-build-worker, Bubblewrap and jq"]
fn staging_builds_all_three_programs_on_the_pc_and_runs_the_generators_here() -> Result<()> {
    let pair = Pair::new(Some(worker()?))?;
    let root = pair.root.path();
    let home = root.join("laptop");
    let project = root.join("little Doma");
    let scripts = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests");
    let bin = root.join("bin");
    fs::create_dir(&bin)?;
    symlink(env!("CARGO_BIN_EXE_doma-cargo"), bin.join("doma-cargo"))?;
    symlink(
        env!("CARGO_BIN_EXE_doma-build-server"),
        bin.join("doma-build-server"),
    )?;
    // Deliberately leave the ordinary Cargo in PATH, as in a plain dev shell.
    let mut paths = vec![bin];
    paths.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap()));
    fs::create_dir_all(project.join("tests"))?;
    for name in ["queue.sh", "stage.sh"] {
        fs::copy(scripts.join(name), project.join("tests").join(name))?;
    }
    fs::write(
        project.join("Cargo.toml"),
        "[workspace]\nresolver='3'\nmembers=['apps/desk','crates/tunes','crates/updates']\n",
    )?;
    for (folder, name, extra) in [
        ("apps/desk", "doma-desk", ""),
        ("crates/tunes", "doma-tunes", ""),
        (
            "crates/updates",
            "doma-updates",
            "[features]\nmake=[]\n[[bin]]\nname='doma-catalog'\npath='src/main.rs'\n",
        ),
    ] {
        let package = project.join(folder);
        fs::create_dir_all(package.join("src"))?;
        fs::write(
            package.join("Cargo.toml"),
            format!("[package]\nname='{name}'\nversion='0.1.0'\nedition='2024'\n{extra}"),
        )?;
        fs::write(
            package.join("src/main.rs"),
            r#"
fn main() {
    let destination = std::env::args_os().last().unwrap();
    std::fs::write(destination, std::env::var("HOME").unwrap()).unwrap();
}
"#,
        )?;
    }
    for name in [
        "crates/look/assets/look.toml",
        "crates/profile/tests/data/schema.json",
        "services/session-manager/session.toml",
        "apps/terminal/data/terminal.desktop",
        "apps/notepad/data/notepad.desktop",
        "apps/paint/data/paint.desktop",
        "apps/viewer/data/viewer.desktop",
    ] {
        let file = project.join(name);
        fs::create_dir_all(file.parent().unwrap())?;
        fs::write(file, "")?;
    }
    let stage = root.join("staged");
    let output = pair.served_jobs(3, || {
        let output = Command::new("tests/queue.sh")
            .current_dir(&project)
            .env_clear()
            .env("PATH", std::env::join_paths(paths)?)
            .env("HOME", &home)
            .env("DOMA_BUILD_STATE", home.join("state"))
            .env("DOMA_BUILD_CACHE", home.join("cache"))
            .env("DOMA_QUEUE_DIR", root.join("queue"))
            .arg("tests/stage.sh")
            .arg(root.join("custom target"))
            .arg(&stage)
            .arg("doma-desk")
            .output()?;
        ensure!(output.status.success(), "stage.sh: {output:?}");
        Ok(output)
    })?;
    assert!(stage.join("bin/doma-desk").is_file(), "{output:?}");
    assert!(!root.join("queue").exists());
    for generated in ["sounds", "catalog.bin"] {
        let result = stage.join("share/doma").join(generated);
        assert_eq!(fs::read_to_string(result)?, home.to_string_lossy());
    }
    let history = pair.pc.history()?;
    assert_eq!(history.len(), 3);
    assert!(history.iter().all(|job| job.status == Some(0)));
    Ok(())
}

#[test]
#[ignore = "requires a built doma-build-worker and Bubblewrap"]
fn the_private_server_builds_in_place_once_and_never_uploads_files() -> Result<()> {
    use doma_build_server::Settings;
    use std::time::Duration;

    let temp = tempfile::tempdir()?;
    let home = temp.path();
    let state = State::new(home.join("state"), home.join("cache"));
    fs::create_dir(home.join("state"))?;
    fs::write(
        state.settings_path(),
        serde_json::to_vec(&Settings {
            enabled: true,
            ..Settings::default()
        })?,
    )?;
    let notify = home.join("notify");
    let ready = UnixDatagram::bind(&notify)?;
    ready.set_read_timeout(Some(Duration::from_secs(10)))?;
    let server = Running(
        Command::new(env!("CARGO_BIN_EXE_doma-build-server"))
            .current_dir(home)
            .env("HOME", home)
            .env("DOMA_BUILD_STATE", home.join("state"))
            .env("DOMA_BUILD_CACHE", home.join("cache"))
            .env("DOMA_BUILD_WORKER", worker()?)
            .env("NOTIFY_SOCKET", &notify)
            .args(["serve", "--processors", "2"])
            .spawn()?,
    );
    let mut message = [0; 32];
    let size = ready.recv(&mut message)?;
    assert_eq!(&message[..size], b"READY=1");
    let project = home.join("app");
    fs::create_dir_all(project.join("src"))?;
    fs::write(
        project.join("Cargo.toml"),
        "[package]\nname='myapp'\nversion='1.0.0'\nedition='2024'",
    )?;
    fs::write(project.join(".env"), "private")?;
    fs::write(
        project.join("src/main.rs"),
        r#"
        fn main() { println!("Hello from myapp"); }
        #[test]
        fn private_files_stay_out() {
            assert!(!std::path::Path::new("/workspace/.env").exists());
            assert_eq!(std::env::var("HOME").unwrap(), "/home/build");
        }
    "#,
    )?;
    let run = |args: &[&str]| -> Result<Output> {
        Ok(Command::new(env!("CARGO_BIN_EXE_doma-cargo"))
            .current_dir(&project)
            .env_clear()
            .env("HOME", home)
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("DOMA_BUILD_STATE", home.join("state"))
            .env("DOMA_BUILD_CACHE", home.join("cache"))
            .args(args)
            .output()?)
    };
    for args in [
        ["build", "--offline"],
        ["run", "--offline"],
        ["test", "--offline"],
    ] {
        let output = run(&args)?;
        ensure!(output.status.success(), "{args:?} {output:?}");
        if args[0] == "run" {
            assert_eq!(output.stdout, b"Hello from myapp\n");
            assert!(
                state.history()?[0]
                    .report
                    .as_ref()
                    .unwrap()
                    .units
                    .iter()
                    .any(|unit| unit.fresh)
            );
        }
    }
    assert!(project.join("Cargo.lock").is_file());
    assert!(project.join("target/debug/myapp").is_file());
    assert!(!home.join("state/identity").exists());
    let jobs = state.history()?;
    assert_eq!(jobs.len(), 3);
    for job in jobs {
        assert_eq!(job.status, Some(0));
        assert!(job.report.is_some());
        assert_eq!(
            job.transfer.uploaded_bytes + job.transfer.downloaded_bytes,
            0
        );
        assert_eq!(
            job.transfer.uploaded_files + job.transfer.downloaded_files,
            0
        );
        assert_eq!(job.project_key.len(), 64);
    }
    drop(server);
    let offline = run(&["build"])?;
    assert_eq!(offline.status.code(), Some(101));
    assert!(
        String::from_utf8_lossy(&offline.stderr).contains("Cannot reach the local build server")
    );
    Ok(())
}

/// The sandbox can't see the settings of the computer that asks, so they come with the job.
#[test]
#[ignore = "requires a built doma-build-worker and Bubblewrap"]
fn the_server_chooses_new_versions_by_the_rule_of_the_computer_that_asks() -> Result<()> {
    let registry = Registry::new(&[
        Version("bar", "1.0.0", 100, &[]),
        Version("bar", "1.1.0", 1, &[]),
    ])?;
    let pair = Pair::new(Some(worker()?))?;
    let project = pair.project("young")?;
    let manifest = project.join("Cargo.toml");
    fs::write(
        &manifest,
        format!(
            "{}[dependencies]\nbar = {{ version = \"1\", registry-index = \"{}\" }}\n",
            fs::read_to_string(&manifest)?,
            registry.index()
        ),
    )?;
    // Above the project, as /.cargo/config.toml is.
    fs::create_dir(pair.root.path().join(".cargo"))?;
    fs::write(
        pair.root.path().join(".cargo/config.toml"),
        "[registry]\nglobal-min-publish-age = \"7 days\"\n",
    )?;
    let lock = project.join("Cargo.lock");
    let has =
        |version: &str| -> Result<bool> {
            Ok(fs::read_to_string(&lock)?
                .contains(&format!("name = \"bar\"\nversion = \"{version}\"")))
        };
    pair.cargo(&project, &["check"], 0)?;
    ensure!(has("1.0.0")?, "The server took a young version.");

    // What Cargo itself advises for one command.
    fs::remove_file(&lock)?;
    let output = pair.served(|| {
        Ok(pair
            .command(&project)
            .env("CARGO_RESOLVER_INCOMPATIBLE_PUBLISH_AGE", "allow")
            .arg("check")
            .output()?)
    })?;
    ensure!(output.status.success() && has("1.1.0")?, "{output:?}");

    // A lock file that names it is enough from then on.
    for args in [&["check"][..], &["check", "--locked"]] {
        pair.cargo(&project, args, 0)?;
        ensure!(has("1.1.0")?, "{args:?} chose another version.");
    }
    Ok(())
}
