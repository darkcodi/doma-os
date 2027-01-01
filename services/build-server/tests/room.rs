//! The launcher in the room of an app, where the only Cargo in `PATH` is a stand-in that becomes the launcher again.

use anyhow::{Result, ensure};
use doma_build_engine::Config;
use doma_build_server::{Service, Settings, State};
use std::fs;
use std::io::Write;
use std::os::fd::OwnedFd;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::thread;

/// Like `services/room/src/bin/doma-outside.rs`. It refuses a second round, so a loop fails at once.
const STAND_IN: &str = r#"#!/bin/sh
case ${0##*/} in
  cargo)
    [ ! -e "$ROOM/asked" ] || { echo "a loop" >&2; exit 99; }
    : > "$ROOM/asked"
    exec "$LAUNCHER" "$@" ;;
  rustup)
    echo "$*" > "$ROOM/rustup"
    echo "$ROOM/toolchains/made-up/bin/cargo" ;;
esac
"#;
const CARGO: &str = "#!/bin/sh\necho \"$RUSTUP_TOOLCHAIN: $*\"\n";

fn script(path: &Path, text: &str) -> Result<()> {
    fs::create_dir_all(path.parent().unwrap())?;
    fs::write(path, text)?;
    Ok(fs::set_permissions(
        path,
        fs::Permissions::from_mode(0o755),
    )?)
}

#[test]
fn a_room_has_the_real_cargo_and_no_loop() -> Result<()> {
    let root = tempfile::tempdir()?;
    let room = root.path();
    let stand_in = room.join("programs/doma-outside");
    script(&stand_in, STAND_IN)?;
    script(&room.join("toolchains/made-up/bin/cargo"), CARGO)?;
    let last = room.join("last");
    fs::create_dir(&last)?;
    symlink(&stand_in, last.join("cargo"))?;
    symlink(&stand_in, last.join("rustup"))?;
    let cargo = |args: &[&str]| -> Result<Output> {
        let _ = fs::remove_file(room.join("asked"));
        Ok(Command::new(last.join("cargo"))
            .args(args)
            .env_clear()
            .env("PATH", &last)
            .env("HOME", room)
            .env("ROOM", room)
            .env("DOMA_ROOM_BUILDS", room.join("none"))
            .env("LAUNCHER", env!("CARGO_BIN_EXE_doma-cargo"))
            .current_dir(room)
            .output()?)
    };
    for (args, rustup, said, warns) in [
        (
            &["--version"][..],
            "which cargo\n",
            "made-up: --version\n",
            false,
        ),
        (
            &["+made-up", "fmt"],
            "which --toolchain made-up cargo\n",
            "made-up: fmt\n",
            false,
        ),
        // The choice of a build server doesn't show in a room, so nobody may take this for a build there.
        (&["check"], "which cargo\n", "made-up: check\n", true),
    ] {
        let output = cargo(args)?;
        ensure!(output.status.success(), "{args:?}: {output:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout), said);
        assert_eq!(fs::read_to_string(room.join("rustup"))?, rustup);
        let warning = String::from_utf8_lossy(&output.stderr).contains("without the build server");
        assert_eq!(warning, warns, "{output:?}");
    }

    fs::remove_file(last.join("rustup"))?;
    let output = cargo(&["--version"])?;
    assert_eq!(output.status.code(), Some(101), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stderr).contains("No local Cargo"));
    Ok(())
}

/// Stands in for `doma-room`, which gives each connection to a process of its own.
fn outside(listener: &UnixListener, home: &Path, more: &[&str]) -> Result<()> {
    let line = OwnedFd::from(listener.accept()?.0);
    let status = Command::new(env!("CARGO_BIN_EXE_doma-build-server"))
        .args(["for-room", "--app", "film", "--name", "Film"])
        .args(more)
        .env_clear()
        .env("HOME", home)
        .env("DOMA_BUILD_STATE", home.join("state"))
        .env("DOMA_BUILD_CACHE", home.join("cache"))
        .current_dir("/")
        .stdin(line)
        .status()?;
    ensure!(status.success(), "{status}");
    Ok(())
}

/// An app with a project, and the owner's Build server, which is off.
struct Film {
    root: tempfile::TempDir,
    state: State,
    listener: UnixListener,
}

impl Film {
    fn new() -> Result<Self> {
        let root = tempfile::tempdir()?;
        let owner = root.path().join("owner");
        let film = Self {
            state: State::new(owner.join("state"), owner.join("cache")),
            listener: UnixListener::bind(root.path().join("build.sock"))?,
            root,
        };
        fs::create_dir_all(film.at("room/hello/src"))?;
        fs::write(
            film.at("room/hello/Cargo.toml"),
            "[package]\nname='hello'\nversion='0.1.0'\nedition='2024'\n",
        )?;
        fs::write(
            film.at("room/hello/src/main.rs"),
            "fn main() { println!(\"hello {}\", std::env::args().nth(1).unwrap()); }",
        )?;
        script(&film.at("plain/cargo"), "#!/bin/sh\necho \"plain $*\"\n")?;
        Ok(film)
    }

    fn at(&self, name: &str) -> PathBuf {
        self.root.path().join(name)
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_doma-cargo"));
        command
            .args(args)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", self.at("room"))
            .env("DOMA_LOCAL_CARGO", self.at("plain/cargo"))
            .env("DOMA_ROOM_BUILDS", self.at("build.sock"))
            .current_dir(self.at("room/hello"));
        command
    }

    fn cargo(&self, args: &[&str]) -> Result<Output> {
        thread::scope(|scope| {
            let room = scope.spawn(|| outside(&self.listener, &self.at("owner"), &["--offline"]));
            let output = self.command(args).output()?;
            room.join().unwrap()?;
            Ok(output)
        })
    }
}

#[test]
fn ordinary_cargo_builds_in_a_room_only_if_the_owner_uses_it() -> Result<()> {
    let film = Film::new()?;
    let output = film.cargo(&["check"])?;
    assert_eq!(String::from_utf8_lossy(&output.stdout), "plain check\n");
    // A no, and nobody there at all.
    for answer in [Some(2), None] {
        let output = thread::scope(|scope| -> Result<Output> {
            scope.spawn(|| -> Result<()> {
                let mut line = film.listener.accept()?.0;
                if let Some(answer) = answer {
                    line.write_all(&[answer])?;
                }
                Ok(())
            });
            Ok(film.command(&["check"]).output()?)
        })?;
        assert_eq!(output.status.code(), Some(101), "{output:?}");
        assert!(output.stdout.is_empty(), "{output:?}");
    }
    Ok(())
}

#[test]
#[ignore = "requires a built doma-build-worker and Bubblewrap"]
fn an_app_builds_in_its_room_with_the_local_build_server() -> Result<()> {
    let film = Film::new()?;
    let state = film.state.clone();
    fs::create_dir_all(film.at("owner/state"))?;
    fs::write(
        state.settings_path(),
        serde_json::to_vec(&Settings {
            enabled: true,
            ..Settings::default()
        })?,
    )?;
    let worker = Path::new(env!("CARGO_BIN_EXE_doma-build-server"));
    let worker = std::env::var_os("DOMA_BUILD_WORKER")
        .map_or_else(|| worker.with_file_name("doma-build-worker"), Into::into);
    let config = Config {
        worker: Some(worker.canonicalize()?),
        parallel: 1,
        processors: 2,
        ..Config::default()
    };
    let service = Service::new(state.clone(), config)?;
    let local = state.local_listener()?;
    // Ends with this process.
    thread::spawn(move || service.serve_on(None, Some(local)));
    let output = film.cargo(&["run", "--", "there"])?;
    ensure!(output.status.success(), "{output:?}");
    assert_eq!(String::from_utf8_lossy(&output.stdout), "hello there\n");
    assert!(film.at("room/hello/target/debug/hello").is_file());
    let history = state.history()?;
    assert_eq!(history.len(), 1, "one report for one build");
    assert_eq!(history[0].by, "Film");
    assert_eq!(history[0].status, Some(0));
    Ok(())
}
