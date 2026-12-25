//! A home folder of its own for every test. Nothing here can reach the owner's session or files.

// Every test file uses another part of this.
#![allow(dead_code)]

use serde_json::Value;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use tempfile::TempDir;

/// The profile of docs/PROFILES.md, for two computers.
pub const STUDIO: &str = r#"# The studio.
schema = 1
name = "Animation studio"
build = "1.0"

[software]
apps = [
  "firefox",  # the web
]

[keep]
folders = [
  "~/Documents",
]

[system]
time-zone = "Europe/Lisbon"
"#;

pub struct Computer {
    pub dir: TempDir,
    /// The address of a bus, if there is one.
    pub bus: Option<Bus>,
    pub more: Vec<(String, String)>,
}

pub struct Answer {
    pub exit: i32,
    pub out: String,
    pub err: String,
}

impl Computer {
    pub fn empty() -> Computer {
        let computer = Computer {
            dir: tempfile::tempdir().unwrap(),
            bus: None,
            more: Vec::new(),
        };
        for folder in ["home/.config", "run", "home/.local/state/doma"] {
            fs::create_dir_all(computer.path(folder)).unwrap();
        }
        computer.write(
            "home/.local/state/doma/local.toml",
            "computer = \"desktop\"\n",
        );
        computer
    }

    /// With the profile in it, as a repository with one version.
    pub fn with_profile() -> Computer {
        let computer = Computer::empty();
        computer.write("home/.config/doma/doma.toml", STUDIO);
        computer.git(&["init", "--quiet", "--initial-branch=main"]);
        computer.git(&["add", "--all"]);
        computer.git(&["commit", "--quiet", "--message", "Start"]);
        computer
    }

    pub fn path(&self, path: &str) -> PathBuf {
        self.dir.path().join(path)
    }

    pub fn home(&self) -> PathBuf {
        self.path("home")
    }

    pub fn write(&self, path: &str, text: &str) {
        let path = self.path(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    pub fn read(&self, path: &str) -> String {
        fs::read_to_string(self.path(path)).unwrap()
    }

    pub fn profile(&self) -> String {
        self.read("home/.config/doma/doma.toml")
    }

    /// Git in the profile, as the owner might use it by hand.
    pub fn git(&self, arguments: &[&str]) -> String {
        let output = self
            .clean("git")
            .current_dir(self.path("home/.config/doma"))
            .args([
                "-c",
                "user.name=Amber",
                "-c",
                "user.email=amber@example.org",
            ])
            .args(arguments)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    }

    /// A program with nothing of the owner's around it.
    pub fn clean(&self, program: impl AsRef<Path>) -> Command {
        let mut command = Command::new(program.as_ref());
        command
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", self.home())
            .env("XDG_RUNTIME_DIR", self.path("run"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("LC_ALL", "C.UTF-8")
            .env("DBUS_SESSION_BUS_ADDRESS", self.address())
            .env("DBUS_SYSTEM_BUS_ADDRESS", self.address())
            .envs(self.more.iter().map(|(name, value)| (name, value)))
            .current_dir(self.home());
        command
    }

    fn address(&self) -> String {
        match &self.bus {
            Some(bus) => bus.address.clone(),
            None => format!("unix:path={}", self.path("no-bus").display()),
        }
    }

    pub fn doma(&self, arguments: &[&str]) -> Answer {
        let mut command = self.clean(env!("CARGO_BIN_EXE_doma"));
        answer(
            command
                .args(arguments)
                .stdin(Stdio::null())
                .output()
                .unwrap(),
        )
    }

    pub fn doma_reading(&self, input: &str, arguments: &[&str]) -> Answer {
        let mut command = self.clean(env!("CARGO_BIN_EXE_doma"));
        let mut child = command
            .args(arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        answer(child.wait_with_output().unwrap())
    }

    /// A command line as a person types it. The shell turns `~` into the home folder and does the quotes.
    pub fn shell(&self, line: &str) -> Answer {
        let bin = Path::new(env!("CARGO_BIN_EXE_doma")).parent().unwrap();
        let path = std::env::var("PATH").unwrap_or_default();
        let mut command = self.clean("sh");
        command
            .env("PATH", format!("{}:{path}", bin.display()))
            .args(["-c", line])
            .stdin(Stdio::null());
        answer(command.output().unwrap())
    }
}

fn answer(output: Output) -> Answer {
    Answer {
        exit: output.status.code().unwrap_or(-1),
        out: String::from_utf8(output.stdout).unwrap(),
        err: String::from_utf8(output.stderr).unwrap(),
    }
}

impl Answer {
    pub fn ok(self) -> Answer {
        assert_eq!(self.exit, 0, "stdout: {}\nstderr: {}", self.out, self.err);
        self
    }

    pub fn json(&self) -> Value {
        serde_json::from_str(&self.out)
            .unwrap_or_else(|e| panic!("{e}: {}\nstderr: {}", self.out, self.err))
    }

    pub fn error(&self) -> String {
        self.json()["error"]["code"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    }
}

/// A bus with nobody on it. Ends with the test.
pub struct Bus {
    pub address: String,
    daemon: Child,
}

impl Bus {
    pub fn started(folder: &Path) -> Bus {
        use std::io::{BufRead, BufReader};
        let config = folder.join("bus.conf");
        let text = format!(
            "<!DOCTYPE busconfig PUBLIC \"-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN\"\n \"http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd\">\n<busconfig><type>session</type><listen>unix:path={}/bus</listen><auth>EXTERNAL</auth><policy context=\"default\"><allow send_destination=\"*\" eavesdrop=\"true\"/><allow eavesdrop=\"true\"/><allow own=\"*\"/></policy></busconfig>",
            folder.display()
        );
        fs::write(&config, text).unwrap();
        let mut daemon = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", config.display()))
            .args(["--nofork", "--print-address"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("these tests need dbus-daemon");
        let mut address = String::new();
        let mut out = BufReader::new(daemon.stdout.take().unwrap());
        out.read_line(&mut address).unwrap();
        Bus {
            address: address.trim().to_owned(),
            daemon,
        }
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}
