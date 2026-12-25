//! A virtual screen without a screen: a home folder and a bus of its own, which starts `doma-fake` when somebody calls. The
//! service files are the ones in `data/`.

// Each file of tests uses its own part of this.
#![allow(dead_code)]

use doma_bus::{ActivationProxy, ConfirmProxy, FoldersProxy, types};
use serde_json::Value;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::Duration;

/// Nothing here takes a second. This only ends a test that hangs.
pub const DEADLINE: Duration = Duration::from_secs(60);
pub const PROGRAM: &str = env!("CARGO_BIN_EXE_doma-fake");

pub struct Screen {
    folder: tempfile::TempDir,
    pub bus: Child,
    pub connection: zbus::Connection,
}

impl Drop for Screen {
    fn drop(&mut self) {
        let _ = self.bus.kill();
        let _ = self.bus.wait();
    }
}

impl Screen {
    pub async fn new() -> Screen {
        Screen::with(&[]).await
    }

    /// With these variables in the environment, too.
    pub async fn with(more: &[(&str, &str)]) -> Screen {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        for name in ["home", "persistent", "services"] {
            fs::create_dir(root.join(name)).unwrap();
        }
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("data");
        for entry in fs::read_dir(data).unwrap().flatten() {
            let text = fs::read_to_string(entry.path()).unwrap();
            assert!(text.contains("\nExec=doma-fake "), "{text}");
            let text = text.replace("Exec=doma-fake", &format!("Exec={PROGRAM}"));
            fs::write(root.join("services").join(entry.file_name()), text).unwrap();
        }
        let address = format!("unix:path={}/bus", root.display());
        fs::write(
            root.join("bus.conf"),
            format!(
                "<busconfig><type>session</type><listen>{address}</listen>\
                 <servicedir>{}/services</servicedir><policy context=\"default\">\
                 <allow send_destination=\"*\"/><allow receive_sender=\"*\"/><allow own=\"*\"/>\
                 </policy></busconfig>",
                root.display()
            ),
        )
        .unwrap();
        let mut bus = in_a_screen(root, "dbus-daemon")
            .arg(format!("--config-file={}/bus.conf", root.display()))
            .args(["--nofork", "--print-address"])
            .envs(more.iter().copied())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("these tests need dbus-daemon");
        let mut line = String::new();
        BufReader::new(bus.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let builder = zbus::connection::Builder::address(address.as_str());
        Screen {
            connection: builder.build().await.unwrap(),
            folder,
            bus,
        }
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.folder.path().join(name)
    }

    pub fn home(&self, name: &str) -> PathBuf {
        self.path("home").join(name)
    }

    pub fn write(&self, name: &str, text: &str) {
        let path = self.path(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    /// Says how the stand-ins should behave from now on.
    pub fn wish(&self, text: &str) {
        self.write("home/.local/state/doma/fake.toml", text);
    }

    /// Everything they were asked so far.
    pub fn calls(&self) -> Vec<Value> {
        fs::read_to_string(self.home(".local/state/doma/fake-calls.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    pub async fn activation(&self) -> ActivationProxy<'static> {
        ActivationProxy::new(&self.connection).await.unwrap()
    }

    pub async fn folders(&self) -> FoldersProxy<'static> {
        FoldersProxy::new(&self.connection).await.unwrap()
    }

    pub async fn confirm(&self) -> ConfirmProxy<'static> {
        ConfirmProxy::new(&self.connection).await.unwrap()
    }

    pub async fn generations(&self) -> Vec<types::Generation> {
        let list = self.activation().await.generations().await.unwrap();
        serde_json::from_str(&list).unwrap()
    }
}

/// A program with the environment of a screen in this folder, and nothing of the owner's.
pub fn in_a_screen(root: &Path, program: &str) -> Command {
    let address = format!("unix:path={}/bus", root.display());
    let mut command = Command::new(program);
    command
        .env_clear()
        .env("PATH", "/run/current-system/sw/bin:/usr/bin:/bin")
        .env("USER", "amber")
        .env("HOME", root.join("home"))
        .env("DOMA_PERSISTENT", root.join("persistent"))
        .env("DOMA_SCREEN", "test")
        .env("DBUS_SESSION_BUS_ADDRESS", &address)
        .env("DBUS_SYSTEM_BUS_ADDRESS", &address);
    if let Some(path) = std::env::var_os("PATH") {
        command.env("PATH", path);
    }
    command
}

pub fn text(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// The name of an error on the bus without its beginning, and its text.
pub fn error<T: std::fmt::Debug>(result: zbus::Result<T>) -> (String, String) {
    match result.unwrap_err() {
        zbus::Error::MethodError(name, text, _) => {
            let name = name.to_string();
            let name = name.strip_prefix("os.doma.Error.").unwrap_or(&name);
            (name.to_owned(), text.unwrap_or_default())
        }
        other => panic!("{other}"),
    }
}

pub async fn in_time<F: Future>(work: F) -> F::Output {
    tokio::time::timeout(DEADLINE, work).await.expect("in time")
}
