//! The program as systemd starts it: with `/` as its root, previous roots that are mounted read-only, and nothing of
//! this test in its process. It runs in a small system of its own, made from the programs of this computer.

mod common;

use common::{World, world};
use doma_folder_helper::job::Step;
use std::fs;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};

const PROGRAM: &str = env!("CARGO_BIN_EXE_doma-folder-helper");

fn run(command: &mut Command) {
    let status = command.status().unwrap();
    assert!(status.success(), "{command:?}: {status}");
}

/// Puts everything into the root that the program needs to run there.
fn equip(w: &World) {
    let root = w.root();
    for (from, to) in [
        ("/usr", "usr"),
        ("/lib", "lib"),
        ("/lib64", "lib64"),
        ("/nix", "nix"),
        (w.base.join("persistent").to_str().unwrap(), "persistent"),
        (
            w.base.join("old-roots").to_str().unwrap(),
            "run/doma/old-roots",
        ),
    ] {
        if !fs::exists(from).unwrap() {
            continue;
        }
        let to = root.join(to);
        fs::create_dir_all(&to).unwrap();
        run(Command::new("mount").arg("--bind").arg(from).arg(&to));
    }
    let old = root.join("run/doma/old-roots");
    run(Command::new("mount")
        .args(["-o", "remount,bind,ro"])
        .arg(&old));
    assert!(fs::write(old.join("x"), "").is_err(), "read-only");
    fs::create_dir_all(root.join("proc")).unwrap();
    fs::write(root.join("helper"), "").unwrap();
    run(Command::new("mount")
        .arg("--bind")
        .arg(PROGRAM)
        .arg(root.join("helper")));
}

/// Runs the program in that root, as the first process there.
fn program(w: &World, options: &[&str]) -> Command {
    let mut command = Command::new("unshare");
    command
        .args(["--pid", "--fork", "--kill-child", "sh", "-c"])
        .arg(r#"mount -t proc proc "$0/proc" && exec chroot "$0" /helper "$@""#)
        .arg(w.root())
        .args(options);
    command
}

fn boot(w: &World) {
    w.power_cut();
    w.start();
    equip(w);
    let output = program(w, &["--boot"]).output().unwrap();
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{said}");
}

/// A bus for the program and `busctl`, which speaks for somebody who has never heard of our libraries.
struct Bus(Child, String);

impl Bus {
    fn start(w: &World) -> Bus {
        let address = format!(
            "unix:abstract=doma-program-{}",
            w.base.file_name().unwrap().display()
        );
        // Without the folders of a session, or the services of this computer could start here.
        let config = w.base.join("bus.conf");
        let text = format!(
            r#"<busconfig><listen>{address}</listen><auth>EXTERNAL</auth><policy context="default">
            <allow user="*"/><allow own="*"/><allow send_destination="*"/><allow receive_sender="*"/>
            </policy></busconfig>"#
        );
        fs::write(&config, text).unwrap();
        let mut daemon = Command::new("dbus-daemon")
            .args(["--nofork", "--print-address"])
            .arg(format!("--config-file={}", config.display()))
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(daemon.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        Bus(daemon, address)
    }

    /// Asks as root, which means the owner of the computer.
    fn ask(&self, method: &str, arguments: &[&str]) -> Command {
        let mut command = Command::new("busctl");
        command
            .arg(format!("--address={}", self.1))
            .args(["--timeout=60", "call", "os.doma.Folders"])
            .args(["/os/doma/Folders", "os.doma.Folders1", method])
            .args(arguments);
        command
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn serve(w: &World, bus: &Bus, options: &[&str]) -> (Child, impl Iterator<Item = String> + use<>) {
    let mut child = program(w, options)
        .env("DBUS_SYSTEM_BUS_ADDRESS", &bus.1)
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let said = BufReader::new(child.stderr.take().unwrap());
    // Waits until the name has an owner. `busctl` watches the bus and ends by itself.
    let monitor = Command::new("gdbus")
        .args([
            "wait",
            "--address",
            &bus.1,
            "--timeout",
            "30",
            "os.doma.Folders",
        ])
        .status();
    assert!(monitor.unwrap().success(), "the helper is on the bus");
    (child, said.lines().map(Result::unwrap))
}

fn own(w: &World) {
    let doma = w.root().join("etc/doma");
    fs::create_dir_all(&doma).unwrap();
    fs::write(
        doma.join("system.json"),
        r#"{"version":1,"owner":"amber","uid":1000}"#,
    )
    .unwrap();
}

#[test]
fn keeps_a_folder_from_boot_to_boot() {
    world("keeps_a_folder_from_boot_to_boot", |w| {
        if !w.real {
            return;
        }
        boot(w);
        own(w);
        w.put("~/Sample/a", "a");
        w.put("~/Scratch/b", "b");
        let bus = Bus::start(w);
        let (mut helper, _said) = serve(w, &bus, &[]);
        run(&mut bus.ask("Keep", &["s", "~/Sample"]));
        let list = bus.ask("List", &[]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&list.stdout), "as 1 \"~/Sample\"\n");
        let refused = bus.ask("Keep", &["s", "~/../root"]).output().unwrap();
        assert!(!refused.status.success());
        assert!(w.mounts().iter().any(|m| m.ends_with("home/amber/Sample")));
        helper.kill().unwrap();
        helper.wait().unwrap();

        boot(w);
        own(w);
        assert_eq!(w.read("~/Sample/a"), "a");
        assert!(!w.exists("~/Scratch"));
        // The previous roots are read-only for everybody, and the helper erases in them all the same.
        let (mut helper, _said) = serve(w, &bus, &[]);
        let cleared = bus.ask("Cleared", &["s", "~/"]).output().unwrap();
        let cleared = String::from_utf8_lossy(&cleared.stdout).into_owned();
        assert!(cleared.contains("~/Scratch"), "{cleared}");
        // The program looks at the real clock, and this computer may have been running for weeks.
        run(&mut bus.ask("Tidy", &["u", "3650"]));
        assert_eq!(fs::read_dir(w.base.join("old-roots")).unwrap().count(), 2);
        run(&mut bus.ask("Tidy", &["u", "0"]));
        assert_eq!(fs::read_dir(w.base.join("old-roots")).unwrap().count(), 0);
        helper.kill().unwrap();
        helper.wait().unwrap();
    });
}

#[test]
fn stops_where_a_test_wants_to_cut_the_power() {
    world("stops_where_a_test_wants_to_cut_the_power", |w| {
        let steps = Command::new(PROGRAM).arg("--list-steps").output().unwrap();
        let steps = String::from_utf8(steps.stdout).unwrap();
        assert_eq!(steps.lines().count(), Step::ALL.len());
        if !w.real {
            return;
        }
        for step in ["noted", "copied", "switching", "mounted", "listed"] {
            w.renew(false);
            equip(w);
            own(w);
            w.put("~/Sample/a", "a");
            let bus = Bus::start(w);
            let (mut helper, mut said) = serve(w, &bus, &["--pause-at", step]);
            let mut asking = bus.ask("Keep", &["s", "~/Sample"]).spawn().unwrap();
            let paused = format!("doma-folder-helper: paused at {step}");
            assert!(said.any(|line| line == paused), "{step}");
            helper.kill().unwrap();
            helper.wait().unwrap();
            asking.kill().unwrap();
            asking.wait().unwrap();
            boot(w);
            assert_eq!(w.read("~/Sample/a"), "a", "{step}");
            assert_eq!(w.list(), ["~/Sample"], "{step}");
            w.assert_tidy();
        }
    });
}

#[test]
fn says_what_is_wrong_when_started_by_hand() {
    if rustix::process::geteuid().is_root() {
        return;
    }
    let output = Command::new(PROGRAM).output().unwrap();
    assert!(!output.status.success());
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(said.contains("has to run as root"), "{said}");
}
