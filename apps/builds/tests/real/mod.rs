//! The regular tests use small, repeatable reports for screenshots. This one
//! drives the same controls with measurements from an actual Cargo process.
//! Build doma-cargo and doma-build-worker together before running this test.

use super::{open, private, screenshot};
use anyhow::{Context, Result, ensure};
use doma_build_engine::Config;
use doma_build_server::{Service, State};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use std::fs;
use std::io::Read;
use std::net::TcpListener;
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

struct Running(Child);
impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn serve(server: &Service, socket: &TcpListener, run: impl FnOnce() -> Result<()>) -> Result<()> {
    thread::scope(|scope| {
        let service = scope.spawn(|| -> Result<()> {
            let mut fds = [PollFd::new(socket, PollFlags::IN)];
            ensure!(
                poll(
                    &mut fds,
                    Some(&Timespec::try_from(Duration::from_secs(10))?)
                )? > 0,
                "The client never connected"
            );
            server.handle(socket.accept()?.0)
        });
        run()?;
        service.join().unwrap()
    })
}

fn cancel(mut command: Command, state: &State) -> Result<()> {
    let mut child = Running(
        command
            .args(["test", "--offline", "--", "--nocapture"])
            .stdout(Stdio::piped())
            .spawn()?,
    );
    let pipe = child.0.stdout.as_mut().unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut text = Vec::new();
    while !String::from_utf8_lossy(&text).contains("Ready for cancellation") {
        let wait = Timespec::try_from(deadline.saturating_duration_since(Instant::now()))?;
        let mut fds = [PollFd::new(pipe, PollFlags::IN)];
        ensure!(poll(&mut fds, Some(&wait))? > 0, "The test never started");
        let mut bytes = [0; 1024];
        let n = pipe.read(&mut bytes)?;
        ensure!(n > 0, "The test ended too early");
        text.extend_from_slice(&bytes[..n]);
    }
    let mut app = open(state, &[]);
    assert!(!app.node("builds.stop").disabled);
    screenshot(&mut app, "live-running");
    app.click("builds.stop");
    app.wait_until("the monitor to see the cancellation", |app| {
        app.node("builds.status").name.starts_with("Cancelled")
    });
    assert!(app.node("builds.stop").disabled);
    screenshot(&mut app, "live-cancelled");
    assert_eq!(child.0.wait()?.code(), Some(130));
    Ok(())
}

#[test]
#[ignore = "requires Bubblewrap, DOMA_BUILD_WORKER and the adjoining doma-cargo"]
fn cargo_test_results_and_cancellation_through_the_monitor() -> Result<()> {
    let worker =
        PathBuf::from(std::env::var_os("DOMA_BUILD_WORKER").context("Set DOMA_BUILD_WORKER")?)
            .canonicalize()?;
    let (home, laptop) = private();
    let (_host, pc) = private();
    let socket = TcpListener::bind("127.0.0.1:0")?;
    symlink(
        worker.with_file_name("doma-cargo"),
        home.path().join("cargo"),
    )?;
    let service = Service::new(
        pc.clone(),
        Config {
            worker: Some(worker),
            processors: 2,
            ..Config::default()
        },
    )?;
    serve(&service, &socket, || {
        laptop.connect(&socket.local_addr()?.to_string(), Some(&pc.pairing_code()?))?;
        Ok(())
    })?;
    let project = home.path().join("calculator");
    fs::create_dir_all(project.join("src"))?;
    fs::write(
        project.join("Cargo.toml"),
        "[package]\nname='calculator'\nversion='0.1.0'\nedition='2024'\n",
    )?;
    let source = project.join("src/main.rs");
    fs::write(
        &source,
        r#"
fn main() {}
fn double(n: u32) -> u32 { n + n }
#[test] fn zero() { assert_eq!(double(0), 0); }
#[test] fn large_number() { assert_eq!(double(1200), 2400); }
#[test] fn small_number() { assert_eq!(double(1), 3); }
"#,
    )?;
    let command = || {
        let mut command = Command::new(home.path().join("cargo"));
        command
            .current_dir(&project)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", home.path())
            .env("DOMA_BUILD_STATE", home.path().join("state"))
            .env("DOMA_BUILD_CACHE", home.path().join("cache"));
        command
    };
    for (verb, code) in [("build", 0), ("build", 0), ("test", 101)] {
        serve(&service, &socket, || {
            let result = command().args([verb, "--offline"]).output()?;
            ensure!(
                result.status.code() == Some(code),
                "Cargo returned {result:?}"
            );
            Ok(())
        })?;
    }
    let mut app = open(&laptop, &[]);
    assert!(app.node("builds.status").name.starts_with("Failed"));
    screenshot(&mut app, "live-overview");
    app.click("builds.page.tests");
    assert!(app.node("builds.summary").name.contains("2 passed"));
    assert!(app.node("builds.summary").name.contains("1 failed"));
    screenshot(&mut app, "live-tests");
    app.click("builds.page.timeline");
    screenshot(&mut app, "live-timeline");
    app.click("builds.page.output");
    app.wait();
    screenshot(&mut app, "live-failure");
    app.click(&format!("builds.job.{}", laptop.history()?[1].id));
    app.click("builds.compare");
    screenshot(&mut app, "live-compare");
    drop(app);
    fs::write(
        source,
        r#"
fn main() {}
#[test] fn wait_for_cancel() {
    println!("Ready for cancellation");
    let (_tx, rx) = std::sync::mpsc::channel::<()>();
    let _ = rx.recv_timeout(std::time::Duration::from_secs(60));
}
"#,
    )?;
    serve(&service, &socket, || cancel(command(), &laptop))?;
    assert_eq!(pc.history()?[0].status, Some(130));
    Ok(())
}
