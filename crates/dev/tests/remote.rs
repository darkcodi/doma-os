//! A real agent task with a separate, paired build server on loopback.

mod common;

use common::{FIXED, Project, write};
use doma_build_server::{Service, State};
use doma_dev::{Cancel, ShellOptions};
use rustix::event::{PollFd, PollFlags, poll};
use std::env;
use std::net::TcpListener;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process::Command;
use std::thread;

#[test]
#[ignore = "build doma-build-worker and doma-build-server first; requires Bubblewrap and nextest"]
fn a_private_task_can_build_and_test_on_the_pc() {
    // The two computers have private homes, and none of the other tests
    // inherit our configuration. Both service and task die with this process.
    if env::var_os("DOMA_TEST_PAIRED_TASK").is_none() {
        let home = tempfile::tempdir().unwrap();
        let exe = env::current_exe().unwrap();
        let bin = std::path::Path::new(env!("CARGO_BIN_EXE_doma-slot"))
            .parent()
            .unwrap();
        let mut paths = vec![bin.to_owned()];
        paths.extend(env::split_paths(&env::var_os("PATH").unwrap()));
        let status = Command::new(&exe)
            .args([
                "--ignored",
                "--nocapture",
                "--exact",
                "a_private_task_can_build_and_test_on_the_pc",
            ])
            .env_clear()
            .env("DOMA_TEST_PAIRED_TASK", "1")
            .env("PATH", env::join_paths(paths).unwrap())
            .env("HOME", home.path())
            .env("DOMA_BUILD_STATE", home.path().join("laptop"))
            .env("DOMA_BUILD_CACHE", home.path().join("cache"))
            .env("DOMA_BUILD_WORKER", bin.join("doma-build-worker"))
            .status()
            .unwrap();
        assert!(status.success(), "{status}");
        return;
    }

    let home = PathBuf::from(env::var_os("HOME").unwrap());
    let laptop = State::discover().unwrap();
    let pc = State::new(home.join("pc"), home.join("pc-cache"));
    let server = Service::new(pc.clone(), Default::default()).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let (end, stop) = UnixStream::pair().unwrap();
    thread::scope(|scope| {
        scope.spawn(|| {
            let mut fds = [
                PollFd::new(&end, PollFlags::IN),
                PollFd::new(&listener, PollFlags::IN),
            ];
            loop {
                poll(&mut fds, None).unwrap();
                if !fds[0].revents().is_empty() {
                    return;
                }
                let (socket, _) = listener.accept().unwrap();
                server.handle(socket).unwrap();
            }
        });
        let _until_done = stop;
        laptop
            .connect(&address, Some(&pc.pairing_code().unwrap()))
            .unwrap();
        let mut project = Project::new();
        project.engine = doma_dev::Engine::from_environment().unwrap();
        let before = project.owner_state();
        let task = project.start("remote", Some("explorer.persistence"));
        let baseline = task.baseline.as_ref().unwrap();
        assert_eq!(
            baseline.failure.as_ref().unwrap().actual.as_deref(),
            Some("temporary"),
            "{baseline:?}"
        );

        let schema = "crates/schema/src/lib.rs";
        let broken = "apps/greeter/src/main.rs";
        write(
            &task.worktree.join(broken),
            "this shouldn't be in the frozen tree",
        );
        write(
            &task.worktree.join(schema),
            &format!(
                r#"{FIXED}
#[test]
fn on_the_pc() {{
    assert_eq!(std::env::var("HOME").unwrap(), "/home/build");
    assert!(std::env::var_os("DOMA_BUILD_CHANNEL").is_none());
}}
"#
            ),
        );
        // Neither an ignored file nor an unselected private file is in the
        // frozen source. Selecting one explicitly must not silently drop it.
        write(&task.worktree.join("local.secret"), "ignored");
        write(&task.worktree.join(".env"), "private");
        let checked = project.check(&task, &[schema], &[broken]);
        assert!(checked.passed, "{checked:?}");
        assert!(checked.left_out.contains(&format!("{broken} (excluded)")));
        assert!(
            checked
                .left_out
                .iter()
                .any(|file| file.starts_with(".env "))
        );
        assert!(checked.tests.passed > 0);
        assert_eq!(project.owner_state(), before);
        let results = laptop.history().unwrap();
        assert!(results.iter().all(|r| r.status == Some(0)), "{results:?}");
        assert!(
            results
                .iter()
                .all(|r| r.project == "doma" && r.branch == task.branch && r.commit == task.base),
            "{results:?}"
        );
        assert!(
            results.iter().any(|r| r.args[0] == "nextest"
                && r.report
                    .as_ref()
                    .is_some_and(|r| r.tests.iter().any(|t| t.name == "on_the_pc"))),
            "{results:?}"
        );
        let error = project
            .engine
            .check(
                &task,
                &common::options(&[schema, ".env"], &[broken]),
                &mut |_| {},
                &Cancel::new(),
            )
            .unwrap_err();
        assert!(
            error
                .to_string()
                .contains(".env is excluded from remote builds"),
            "{error}"
        );
        assert_eq!(laptop.history().unwrap().len(), results.len());
        // A returned executable runs in the original task. Its own Cargo
        // commands still go to the PC, and it sees no pairing credentials.
        let key = home.join("laptop/identity");
        assert!(key.is_file());
        write(
            &task.worktree.join("apps/explorer/src/main.rs"),
            r#"
fn main() {
    assert_eq!(std::env::var("HOME").unwrap(), "/home/doma");
    assert!(!std::path::Path::new(&std::env::args_os().nth(1).unwrap()).exists());
    let checked = std::process::Command::new("cargo")
        .args(["check", "--locked", "--quiet", "-p", "schema"])
        .status().unwrap();
    assert!(checked.success());
    println!("{}", schema::state());
}
"#,
        );
        let shell = ShellOptions {
            seconds: Some(60),
            command: vec!["sh".into(), "-ec".into(), r#"
                test "$HOME" = /home/doma
                test -S "$DOMA_BUILD_CHANNEL"
                test -z "$DOMA_BUILD_STATE"
                test -z "$DOMA_BUILD_WORKER"
                test "$(cargo run --locked --quiet -p explorer --target-dir /doma/target/elsewhere -- "$0")" = inherited
                test -x /doma/target/elsewhere/debug/explorer
                DOMA_BUILD_LOCAL=1 cargo check --quiet --locked -p schema
            "#.into(), key.to_string_lossy().into_owned()],
            ..ShellOptions::default()
        };
        let status = project.engine.shell(&task, &shell, &Cancel::new()).unwrap();
        assert!(status.success(), "{status}");
        assert_eq!(laptop.history().unwrap().len(), results.len() + 2);
        let completed = pc.history().unwrap();
        assert_eq!(completed.len(), results.len() + 2);
        assert_eq!(completed[0].args[0], "check");
        assert_eq!(completed[1].args[0], "run");
    });
}
