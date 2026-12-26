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
            // Sockets have short paths, and the temporary folder of a test run can be deep.
            dir: tempfile::Builder::new()
                .prefix("d")
                .rand_bytes(3)
                .tempdir()
                .unwrap(),
            bus: None,
            more: Vec::new(),
        };
        for folder in ["home/.config", "home/.local/state/doma"] {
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

    /// With a build that virtual screens can use: a compositor that only pretends, and an Explorer that only waits.
    pub fn with_screens() -> Computer {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let mut computer = Computer::empty();
        fs::create_dir(computer.path("build")).unwrap();
        let fake = Path::new(env!("CARGO_BIN_EXE_doma"))
            .with_file_name("examples")
            .join("doma-fake-screen");
        assert!(
            fake.exists(),
            "{} is missing. Run cargo test for the whole package.",
            fake.display()
        );
        // The sandbox shows the folder of the build, and nothing that a link in it leads to.
        let place = computer.path("build/doma-compositor");
        if fs::hard_link(&fake, &place).is_err() {
            fs::copy(&fake, &place).unwrap();
        }
        computer.write("build/doma-explorer", "#!/bin/sh\nexec sleep 1000000\n");
        let files = computer.path("build/doma-explorer");
        fs::set_permissions(&files, fs::Permissions::from_mode(0o755)).unwrap();
        symlink("nowhere", computer.path("build/doma-gone")).unwrap();
        let build = computer.path("build").to_str().unwrap().to_owned();
        computer.more.push(("DOMA_BUILD".into(), build));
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
            .env("XDG_RUNTIME_DIR", self.dir.path())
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

    /// The same in the folder with Doma's source, as the examples in docs/ mean it.
    pub fn in_source(&self, line: &str) -> Answer {
        self.shell(&format!("cd '{}' && {line}", source().display()))
    }

    /// A command line as a person types it. The shell turns `~` into the home folder and does the quotes.
    pub fn shell(&self, line: &str) -> Answer {
        let bin = Path::new(env!("CARGO_BIN_EXE_doma")).parent().unwrap();
        let own = self.more.iter().rfind(|(name, _)| name == "PATH");
        let path = own.map(|(_, path)| path.clone());
        let path = path
            .or_else(|| std::env::var("PATH").ok())
            .unwrap_or_default();
        let mut command = self.clean("sh");
        command
            .env("PATH", format!("{}:{path}", bin.display()))
            .args(["-c", line])
            .stdin(Stdio::null());
        answer(command.output().unwrap())
    }
}

pub fn source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_owned()
}

/// Every command line with `doma` in an example of this page, in order. A line can go on after a backslash.
pub fn examples(page: &str) -> Vec<String> {
    let text = fs::read_to_string(source().join("docs").join(page)).unwrap();
    let mut lines = Vec::new();
    let mut example = false;
    let mut open = String::new();
    for line in text.lines() {
        if line.starts_with("```") {
            example = line == "```sh";
            continue;
        }
        if !example || line.starts_with('#') {
            continue;
        }
        open += line;
        // `&&` at the end of a line goes on, too.
        if line.ends_with('\\') || line.ends_with("&&") {
            open = open.trim_end_matches('\\').to_owned() + " ";
            continue;
        }
        if open.contains("doma ") {
            lines.push(open.trim().to_owned());
        }
        open.clear();
    }
    lines
}

/// A test that fails leaves its screens open. They must not outlive it.
impl Drop for Computer {
    fn drop(&mut self) {
        let screens = fs::read_dir(self.path("doma-screens"));
        for screen in screens.into_iter().flatten().flatten() {
            let name = screen.file_name().into_string().unwrap_or_default();
            let mut command = self.clean(env!("CARGO_BIN_EXE_doma"));
            let _ = command.args(["screen", "destroy", &name]).output();
        }
        // Nobody can write to a frozen snapshot, and therefore not remove it either.
        let frozen = self.path("home/.local/state/doma/snapshots");
        if frozen.is_dir() {
            let _ = self.clean("chmod").args(["-R", "u+w"]).arg(frozen).output();
        }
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
