//! The real service on a bus of its own, with a stand-in for the window. Nobody is root here, so whoever runs the tests may ask.
//! `vm-guard` has the real `sudo`, polkit and window.

// Each test uses its own part.
#![allow(dead_code)]

use doma_guard::{Entry, Guard, Verdict};
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

#[path = "../../../../crates/fakes/tests/common/ends.rs"]
mod ends;
use ends::{Bus, Gate, Temporary};

/// In place of the words for the service: the test starts it itself.
pub const NOT_YET: &str = "not yet";

/// Nothing here takes this long. It only ends a test that hangs.
const DEADLINE: Duration = Duration::from_secs(60);

/// Says what it was asked, waits, and gives the answer that the test wants.
const WINDOW: &str = r#"#!/bin/sh
here=${0%/*}
{ echo "$1"; cat; } > "$here/new" && mv "$here/new" "$here/asked"
read -r answer < "$here/window" || exit 1
echo "{\"answer\":\"$answer\"}"
"#;

pub struct Computer {
    pub folder: Temporary,
    pub service: Option<Child>,
    /// Another home folder for the service.
    pub home: Option<PathBuf>,
    connection: zbus::Connection,
    pub window: Gate,
    pub guard: Guard,
    pub address: String,
    _bus: Bus,
}

impl Drop for Computer {
    fn drop(&mut self) {
        if let Some(service) = &mut self.service {
            let _ = service.kill();
            let _ = service.wait();
        }
    }
}

impl Computer {
    pub async fn new(more: &[&str]) -> Computer {
        let folder = Temporary::new();
        let root = folder.path();
        let config = format!(
            r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:path={}/bus</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>"#,
            root.display()
        );
        fs::write(root.join("bus.conf"), config).unwrap();
        fs::write(root.join("question"), WINDOW).unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(root.join("question"), fs::Permissions::from_mode(0o755)).unwrap();
        let window = Gate::at(root.join("window"));
        let bus = Bus::start(&root.join("bus.conf"), |_| {});
        let builder = zbus::connection::Builder::address(bus.address.as_str());
        let connection = builder.build().await.unwrap();
        let mut computer = Computer {
            folder,
            service: None,
            home: None,
            window,
            guard: Guard::on(&connection).await.unwrap(),
            address: bus.address.clone(),
            connection,
            _bus: bus,
        };
        if !more.contains(&NOT_YET) {
            computer.start(more).await;
        }
        computer
    }

    /// Starts the service, and returns once it has its name.
    pub async fn start(&mut self, more: &[&str]) {
        let known = zbus::fdo::DBusProxy::new(&self.connection).await.unwrap();
        let name = doma_bus::GUARD.bus;
        let mut came = known
            .receive_name_owner_changed_with_args(&[(0, name)])
            .await
            .unwrap();
        let mut service = Command::new(env!("CARGO_BIN_EXE_doma-guard-service"));
        if let Some(home) = &self.home {
            service.env("HOME", home);
        }
        let service = service
            .args(["--for-myself", "--bus", &self.address])
            .arg("--socket")
            .arg(self.path("root.sock"))
            .arg("--proofs")
            .arg(self.path("proof.sock"))
            .arg("--state")
            .arg(self.folder.path())
            .arg("--window")
            .arg(self.path("question"))
            .args(more)
            .spawn();
        self.service = Some(service.unwrap());
        soon("the service", futures_util::StreamExt::next(&mut came)).await;
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.folder.path().join(name)
    }

    /// A program that wants to be root, as a process of its own.
    pub fn wants_root(&self, words: &[&str]) -> Asking {
        let mut program = Command::new(std::env::current_exe().unwrap());
        program
            .args(["--exact", "acts", "--nocapture"])
            .env("DOMA_TEST_SOCKET", self.path("root.sock"))
            .env("DOMA_TEST_WORDS", words.join(" "))
            .stdout(Stdio::piped());
        Asking(program.spawn().unwrap())
    }

    /// Waits for the window, and returns its kind and the question.
    pub async fn shows(&self) -> (String, serde_json::Value) {
        soon("the window", self.window.reached()).await;
        let text = fs::read_to_string(self.path("asked")).unwrap();
        let (kind, question) = text.split_once('\n').unwrap();
        (kind.into(), serde_json::from_str(question).unwrap())
    }

    pub fn clicks(&self, answer: &str) {
        fs::write(self.path("window"), format!("{answer}\n")).unwrap();
    }

    pub async fn log(&self) -> Vec<Entry> {
        self.guard.log(None).await.unwrap()
    }
}

pub async fn soon<T>(what: &str, wait: impl Future<Output = T>) -> T {
    let done = tokio::time::timeout(DEADLINE, wait).await;
    done.unwrap_or_else(|_| panic!("never happened: {what}"))
}

pub struct Asking(pub Child);

impl Asking {
    /// What it was told, or what went wrong.
    pub async fn answer(mut self) -> Result<Verdict, String> {
        let said = self.0.stdout.take().unwrap();
        let read = tokio::task::spawn_blocking(move || {
            let mut lines = BufReader::new(said).lines().map(Result::unwrap);
            lines.find_map(|line| Some(line.split_once("verdict ")?.1.to_owned()))
        });
        let line = soon("an answer", read).await.unwrap().unwrap();
        let _ = self.0.wait();
        serde_json::from_str(&line).map_err(|_| line)
    }

    pub fn kill(&mut self) {
        self.0.kill().unwrap();
        self.0.wait().unwrap();
    }
}
