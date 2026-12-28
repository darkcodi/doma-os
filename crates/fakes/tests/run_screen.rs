//! `tests/run-screen.sh`: what it says about a session, and that nothing of one is left. The session manager is a small
//! script here, because the real one has tests of its own.

mod common;

use common::DEADLINE;
use rustix::process::{Pid, Signal, kill_process};
use serde_json::Value;
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Instant;

/// Says that it is ready, starts a program that wants to stay, and ends when it is told to.
const MANAGER: &str = r#"#!/bin/sh
folder=$2
echo "starting in $folder"
setsid sleep 1000 &
trap 'echo saved; exit 0' TERM
echo '{"bus":"unix:path=/nowhere","screen":"/screen.sock","pid":1}' >&3
while :; do sleep 1000 & wait $!; done
"#;

/// Ends with the test, also if that fails.
struct Script(Child);

impl Drop for Script {
    fn drop(&mut self) {
        if let Ok(None) = self.0.try_wait() {
            let _ = kill_process(Pid::from_child(&self.0), Signal::TERM);
            let _ = self.0.wait();
        }
    }
}

struct Stage {
    folder: tempfile::TempDir,
    /// Whether bubblewrap may be used.
    sandbox: bool,
}

impl Stage {
    fn new(manager: &str) -> Stage {
        // The path of a socket has to fit, or the script takes another folder than ours.
        let folder = tempfile::tempdir_in("/tmp").unwrap();
        for name in ["stage/bin", "tools", "tmp"] {
            fs::create_dir_all(folder.path().join(name)).unwrap();
        }
        let stage = Stage {
            folder,
            sandbox: true,
        };
        stage.program("stage/bin/doma-session-manager", manager);
        fs::copy(common::PROGRAM, stage.path("stage/bin/doma-fake")).unwrap();
        stage
    }

    fn path(&self, name: &str) -> PathBuf {
        self.folder.path().join(name)
    }

    fn program(&self, name: &str, text: &str) {
        let path = self.path(name);
        fs::write(&path, text).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn start(&self, arguments: &[&str]) -> Script {
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/run-screen.sh");
        let mut command = Command::new("env");
        if !self.sandbox {
            self.program("tools/bwrap", "#!/bin/sh\nexit 1\n");
        }
        let path = std::env::var("PATH").unwrap_or_default();
        let script = command
            // Whoever runs the tests in the background has Ctrl+C ignored, and a shell can't undo that.
            .args(["--default-signal=INT", "bash"])
            .arg(script)
            .arg(self.path("stage"))
            .args(arguments)
            .env("PATH", format!("{}:{path}", self.path("tools").display()))
            .env("TMPDIR", self.path("tmp"))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("this test needs bash");
        Script(script)
    }

    /// No file of a session is left, and no process that belongs to one.
    fn check_empty(&self) {
        let left: Vec<_> = fs::read_dir(self.path("tmp")).unwrap().flatten().collect();
        assert!(left.is_empty(), "{left:?}");
        let ours = format!("HOME={}", self.path("tmp").display());
        // Whoever was killed may need a moment to be gone.
        let since = Instant::now();
        while !processes_with(&ours).is_empty() {
            assert!(since.elapsed() < DEADLINE, "{:?}", processes_with(&ours));
            std::thread::yield_now();
        }
    }
}

fn processes_with(variable: &str) -> Vec<String> {
    let entries = fs::read_dir("/proc").unwrap().flatten();
    entries
        .filter(|entry| {
            fs::read(entry.path().join("environ")).is_ok_and(|text| {
                text.split(|b| *b == 0)
                    .any(|v| v.starts_with(variable.as_bytes()))
            })
        })
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect()
}

/// The line that says where everything is.
fn ready(script: &mut Script) -> Value {
    let mut line = String::new();
    BufReader::new(script.0.stdout.as_mut().unwrap())
        .read_line(&mut line)
        .unwrap();
    serde_json::from_str(&line).unwrap_or_else(|_| panic!("{line}{}", said(script)))
}

fn said(Script(script): &mut Script) -> String {
    let mut text = String::new();
    script
        .stderr
        .as_mut()
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    text
}

#[test]
fn a_session_runs_until_somebody_stops_it() {
    for (sandbox, signal, code) in [
        (true, Signal::TERM, 143),
        (true, Signal::INT, 130),
        (false, Signal::TERM, 143),
    ] {
        let mut stage = Stage::new(MANAGER);
        stage.sandbox = sandbox;
        let mut script = stage.start(&[]);
        let ready = ready(&mut script);
        assert_eq!(ready["bus"], "unix:path=/nowhere");
        let home = PathBuf::from(ready["home"].as_str().unwrap());
        assert!(home.starts_with(stage.path("tmp")));
        // The fixture, unless another one is named.
        assert!(home.join("Sample/Projects").is_dir());
        assert!(home.join(".config/doma/doma.toml").is_file());
        let log = fs::read_to_string(ready["log"].as_str().unwrap()).unwrap();
        assert!(log.contains("starting in"), "{log}");
        assert!(!processes_with(&format!("HOME={}", home.display())).is_empty());

        kill_process(Pid::from_child(&script.0), signal).unwrap();
        assert_eq!(
            script.0.wait().unwrap().code(),
            Some(code),
            "{}",
            said(&mut script)
        );
        stage.check_empty();
    }
}

#[test]
fn a_command_runs_in_the_session_and_ends_it() {
    let stage = Stage::new(MANAGER);
    let show = "echo $WAYLAND_DISPLAY $DBUS_SESSION_BUS_ADDRESS $DOMA_SCREEN_SOCKET; ls ~; command -v doma-fake; \
                ls $DOMA_APPS/profile/share/applications; exit 7";
    let mut script = stage.start(&["--fixture", "changes", "--", "sh", "-c", show]);
    let mut text = String::new();
    script
        .0
        .stdout
        .as_mut()
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    assert_eq!(
        script.0.wait().unwrap().code(),
        Some(7),
        "{}",
        said(&mut script)
    );
    let lines: Vec<_> = text.lines().collect();
    assert_eq!(lines[0], "wayland-doma-0 unix:path=/nowhere /screen.sock");
    assert_eq!(lines[1..3], ["Documents", "elsewhere.sh"]);
    assert_eq!(
        Path::new(lines[3]),
        stage.path("stage/bin/doma-fake").canonicalize().unwrap()
    );
    // The apps of its profile are there from the start.
    assert_eq!(lines[4..], ["firefox.desktop"]);
    stage.check_empty();
}

#[test]
fn a_session_that_doesnt_start_says_why() {
    let stage = Stage::new("#!/bin/sh\necho 'No display is connected.'\nexit 3\n");
    let mut script = stage.start(&["--", "true"]);
    assert_eq!(script.0.wait().unwrap().code(), Some(1));
    let said = said(&mut script);
    assert!(
        said.contains("ended with 3") && said.contains("No display is connected."),
        "{said}"
    );
    stage.check_empty();
}

#[test]
fn a_session_can_end_by_itself_and_leave_its_files() {
    let ready = "echo '{\"bus\":\"x\",\"screen\":\"y\"}' >&3";
    let stage = Stage::new(&format!("#!/bin/sh\necho working\n{ready}\n"));
    let mut script = stage.start(&["--keep"]);
    assert_eq!(script.0.wait().unwrap().code(), Some(0));
    let said = said(&mut script);
    let folder = said
        .lines()
        .find_map(|line| line.strip_prefix("Its files are in "))
        .unwrap();
    assert_eq!(
        fs::read_to_string(Path::new(folder).join("log")).unwrap(),
        "working\n"
    );
}

#[test]
fn mistakes_are_named_before_anything_starts() {
    let stage = Stage::new(MANAGER);
    let mut script = stage.start(&["--fixture", "nothing"]);
    assert_eq!(script.0.wait().unwrap().code(), Some(1));
    assert!(said(&mut script).contains("temporary-home"));
    fs::remove_file(stage.path("stage/bin/doma-session-manager")).unwrap();
    let mut script = stage.start(&[]);
    assert_eq!(script.0.wait().unwrap().code(), Some(1));
    assert!(said(&mut script).contains("tests/stage.sh"));
    stage.check_empty();
}
