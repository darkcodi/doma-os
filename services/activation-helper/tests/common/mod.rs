//! A computer in a temporary folder, with stand-ins for Nix, NixOS and systemd, and a system bus of its own.

use doma_activation_helper::flake::{Machine, Passwords};
use doma_bus::{ActivationProxy, types};
use doma_profile::Hardware;
use doma_snapshot::{Snapshot, Source};
use futures_util::StreamExt;
use std::fs;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::os::fd::AsFd;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

/// Nothing here takes a second. This only ends a test that hangs.
pub const DEADLINE: Duration = Duration::from_secs(60);

pub struct Computer {
    folder: tempfile::TempDir,
    bus: Child,
    address: String,
    helper: Option<Child>,
    pub connection: zbus::Connection,
}

impl Drop for Computer {
    fn drop(&mut self) {
        for child in self.helper.iter_mut().chain([&mut self.bus]) {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Computer {
    /// Runs `first`, which is version 2. Version 1 is `zero`, from before.
    pub async fn new() -> Computer {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/common/bin");
        for place in [
            "bin",
            "store",
            "profiles",
            "run/user/1000",
            "state",
            "efivars",
            "entries",
        ] {
            fs::create_dir_all(root.join(place)).unwrap();
        }
        for program in ["nix", "nix-env", "nix-store", "systemctl"] {
            fs::copy(here.join(program), root.join("bin").join(program)).unwrap();
        }
        for part in ["kernel-a", "kernel-b", "modules", "systemd"] {
            fs::write(root.join("store").join(part), "").unwrap();
        }
        let inside = root.join("store/inside");
        fs::create_dir(&inside).unwrap();
        fs::copy(here.join("switcher-inside"), inside.join("switcher")).unwrap();
        for (number, name) in [(1, "zero"), (2, "first")] {
            let system = root
                .join("store")
                .join(format!("{number:032}-nixos-system-{name}"));
            make_system(root, &system, name);
            symlink(&system, root.join(format!("profiles/system-{number}-link"))).unwrap();
        }
        let first = root
            .join("store")
            .join(format!("{:032}-nixos-system-first", 2));
        symlink("system-2-link", root.join("profiles/system")).unwrap();
        symlink(&first, root.join("run/current-system")).unwrap();
        symlink(&first, root.join("run/booted-system")).unwrap();
        make_system(root, &root.join("next"), "next");
        let uid = rustix::process::getuid().as_raw();
        fs::write(
            root.join("system.json"),
            format!(r#"{{"version":1,"owner":"x","uid":{uid}}}"#),
        )
        .unwrap();
        make_profile(&root.join("profile"));

        let (bus, address) = start_bus(root);
        let connection = connect(&address).await;
        Computer {
            folder,
            bus,
            address,
            helper: None,
            connection,
        }
    }

    /// Starts the real program and waits until it has its name.
    pub async fn start(&mut self, idle: u64) {
        let name = doma_bus::ACTIVATION.bus;
        let bus = zbus::fdo::DBusProxy::new(&self.connection).await.unwrap();
        let mut owners = bus
            .receive_name_owner_changed_with_args(&[(0, name)])
            .await
            .unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_doma-activation-helper"));
        for place in ["state", "profiles", "store"] {
            command.arg(format!("--{place}")).arg(self.path(place));
        }
        command
            .arg("--running")
            .arg(self.path("run/current-system"));
        command.arg("--booted").arg(self.path("run/booted-system"));
        command.arg("--users").arg(self.path("run/user"));
        command.arg("--firmware").arg(self.path("efivars"));
        command.arg("--entries").arg(self.path("entries"));
        command.arg("--nix").arg(self.path("bin"));
        command.arg("--systemd").arg(self.path("bin"));
        command.arg("--owner").arg(self.path("system.json"));
        command.args(["--units", "none", "--bus", &self.address]);
        command.args(["--idle", &idle.to_string()]);
        self.helper = Some(command.spawn().unwrap());
        in_time(owners.next()).await.unwrap();
    }

    pub async fn started() -> Computer {
        let mut computer = Computer::new().await;
        computer.start(600).await;
        computer
    }

    /// Ends the program if it runs, and starts another one.
    pub async fn restart(&mut self) {
        if let Some(mut helper) = self.helper.take() {
            helper.kill().unwrap();
            helper.wait().unwrap();
        }
        self.start(600).await;
    }

    /// Waits for the program to end by itself.
    pub async fn ended(&mut self) -> bool {
        let mut helper = self.helper.take().unwrap();
        let waiting = tokio::task::spawn_blocking(move || helper.wait().unwrap().success());
        in_time(waiting).await.unwrap()
    }

    pub async fn proxy(&self) -> ActivationProxy<'static> {
        proxy(&self.connection).await
    }

    /// Another program of the same user.
    pub async fn other_caller(&self) -> zbus::Connection {
        connect(&self.address).await
    }

    pub fn path(&self, place: &str) -> PathBuf {
        self.folder.path().join(place)
    }

    pub fn write(&self, place: &str, text: &str) {
        fs::write(self.path(place), text).unwrap();
    }

    pub fn read(&self, place: &str) -> String {
        fs::read_to_string(self.path(place)).unwrap_or_default()
    }

    /// Freezes the profile as it is now.
    pub fn snapshot(&self) -> Snapshot {
        let source = Source::Folder {
            path: self.path("profile"),
            entry: None,
        };
        doma_snapshot::resolve(&source, None, None, &self.path("snapshots")).unwrap()
    }

    /// Another profile, so that another system comes out.
    pub fn rename_profile(&self, name: &str) {
        let place = self.path("profile/doma.toml");
        let text = fs::read_to_string(&place).unwrap();
        let line = text.lines().find(|line| line.starts_with("name")).unwrap();
        fs::write(&place, text.replace(line, &format!("name = {name:?}"))).unwrap();
    }

    pub async fn prepare(&self, snapshot: &Snapshot) -> zbus::Result<types::Prepared> {
        prepare(&self.connection, snapshot).await
    }

    /// Prepares the profile as it is now, with this content of a stored password.
    pub async fn prepare_with(
        &self,
        snapshot: &Snapshot,
        passwords: &Passwords,
    ) -> zbus::Result<types::Prepared> {
        let folder = File::open(&snapshot.folder).unwrap();
        let hardware = file_with(&machine().to_json().unwrap());
        let passwords = file_with(&passwords.to_json().unwrap());
        let proxy = self.proxy().await;
        let call = proxy.prepare_with_passwords(
            folder.as_fd().into(),
            hardware.as_fd().into(),
            passwords.as_fd().into(),
        );
        let answer = in_time(call).await?;
        Ok(serde_json::from_str(&answer).unwrap())
    }

    /// Makes and activates another version.
    pub async fn new_version(&self, name: &str) {
        self.rename_profile(name);
        let prepared = self.prepare(&self.snapshot()).await.unwrap();
        self.proxy()
            .await
            .switch(&prepared.id, "now")
            .await
            .unwrap();
    }

    /// Starts the computer again, with whatever starts by default.
    pub fn reboot(&self) {
        self.start_with("profiles/system");
    }

    /// The same with the version that somebody has chosen in the boot menu, or that it has fallen back to.
    pub fn reboot_into(&self, number: u64) {
        self.start_with(&format!("profiles/system-{number}-link"));
    }

    fn start_with(&self, link: &str) {
        let system = fs::canonicalize(self.path(link)).unwrap();
        for link in ["run/current-system", "run/booted-system"] {
            fs::remove_file(self.path(link)).unwrap();
            symlink(&system, self.path(link)).unwrap();
        }
        self.start_over();
    }

    /// Starts the computer again, and the boot menu falls back to the version that ran before.
    pub fn reboot_without_success(&self) {
        let booted = fs::read_link(self.path("run/booted-system")).unwrap();
        fs::remove_file(self.path("run/current-system")).unwrap();
        symlink(booted, self.path("run/current-system")).unwrap();
        self.start_over();
    }

    /// What Doma's menu leaves for a start: the number of the commit that somebody has chosen, or nothing.
    pub fn choose(&self, number: Option<u32>) {
        let name = "efivars/DomaVersion-6f0e5b1c-5a0d-4f6b-9d1e-3c2b7a8e4d10";
        _ = fs::remove_file(self.path(name));
        if let Some(number) = number {
            self.write(name, &format!("\u{6}\0\0\0{number}"));
        }
    }

    /// What systemd-boot has for a version, with the tries it has left or has used.
    pub fn entry(&self, number: u64, tries: &str) {
        for old in fs::read_dir(self.path("entries")).unwrap().flatten() {
            if old
                .file_name()
                .to_string_lossy()
                .starts_with(&format!("nixos-{number}abc"))
            {
                fs::remove_file(old.path()).unwrap();
            }
        }
        self.write(
            &format!("entries/nixos-{number}abc{tries}.conf"),
            &format!(
                "title Doma OS\nversion Generation {number} 26.11, built on 2026-12-26\nlinux /k\n"
            ),
        );
    }

    /// The kernel's name for this start can't be changed here, so what the helper has written down is.
    fn start_over(&self) {
        let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap();
        let journal = self.read("state/versions.json");
        self.write(
            "state/versions.json",
            &journal.replace(boot.trim(), "earlier"),
        );
    }

    /// A pipe that a stand-in waits at.
    pub fn pipe(&self, name: &str) -> PathBuf {
        let place = self.path(name);
        let mode = rustix::fs::Mode::from_raw_mode(0o600);
        rustix::fs::mkfifoat(rustix::fs::CWD, &place, mode).unwrap();
        place
    }

    /// What was called so far, without the calls for the list of versions.
    pub fn calls(&self) -> Vec<String> {
        self.read("calls").lines().map(str::to_owned).collect()
    }

    /// The name of the system that runs.
    pub fn running(&self) -> String {
        self.read("run/current-system/name")
    }

    /// The name of the system that starts by default.
    pub fn starts_with(&self) -> String {
        self.read("profiles/system/name")
    }

    pub async fn versions(&self) -> Vec<types::Generation> {
        let list = self.proxy().await.generations().await.unwrap();
        serde_json::from_str(&list).unwrap()
    }

    pub async fn numbers(&self) -> Vec<u64> {
        let versions = self.versions().await;
        versions.iter().map(|version| version.number).collect()
    }
}

pub async fn proxy(connection: &zbus::Connection) -> ActivationProxy<'static> {
    ActivationProxy::new(connection).await.unwrap()
}

pub async fn prepare(
    connection: &zbus::Connection,
    snapshot: &Snapshot,
) -> zbus::Result<types::Prepared> {
    let folder = File::open(&snapshot.folder).unwrap();
    prepare_open(connection, &folder).await
}

pub async fn prepare_open(
    connection: &zbus::Connection,
    snapshot: &File,
) -> zbus::Result<types::Prepared> {
    let hardware = file_with(&machine().to_json().unwrap());
    let proxy = proxy(connection).await;
    let call = proxy.prepare(snapshot.as_fd().into(), hardware.as_fd().into());
    let answer = in_time(call).await?;
    Ok(serde_json::from_str(&answer).unwrap())
}

fn file_with(text: &[u8]) -> File {
    let mut file = tempfile::tempfile().unwrap();
    std::io::Write::write_all(&mut file, text).unwrap();
    file
}

pub fn machine() -> Machine {
    Machine {
        computer: "thinkpad".into(),
        hardware: Hardware {
            platform: "x86_64-linux".into(),
            ..Hardware::default()
        },
    }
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

fn make_system(root: &Path, system: &Path, name: &str) {
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/common/bin");
    fs::create_dir_all(system.join("bin")).unwrap();
    let store = root.join("store");
    symlink(store.join("kernel-a"), system.join("kernel")).unwrap();
    symlink(store.join("modules"), system.join("kernel-modules")).unwrap();
    symlink(store.join("systemd"), system.join("systemd")).unwrap();
    symlink(
        store.join("inside/switcher"),
        system.join("bin/.switch-to-configuration-wrapped"),
    )
    .unwrap();
    let switcher = "switch-to-configuration";
    fs::copy(here.join(switcher), system.join("bin").join(switcher)).unwrap();
    for (file, text) in [
        ("name", name),
        ("kernel-params", "quiet"),
        ("init-interface-version", "systemd 2"),
        ("switch-inhibitors", "{}"),
    ] {
        fs::write(system.join(file), text).unwrap();
    }
}

fn make_profile(folder: &Path) {
    let hash = "sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
    let input = |owner: &str, repo: &str| {
        serde_json::json!({
            "locked": {"lastModified": 1, "narHash": hash, "owner": owner, "repo": repo, "rev": "1".repeat(40), "type": "github"},
            "original": {"owner": owner, "repo": repo, "type": "github"},
        })
    };
    let lock = serde_json::json!({
        "nodes": {"doma": input("darkcodi", "doma"), "root": {"inputs": {"doma": "doma"}}},
        "root": "root",
        "version": 7,
    });
    fs::create_dir(folder).unwrap();
    fs::write(folder.join("flake.lock"), lock.to_string()).unwrap();
    let toml =
        "schema = 1\nname = \"Test\"\nbuild = \"1.0\"\n\n[software]\napps = [\n  \"firefox\",\n]\n";
    fs::write(folder.join("doma.toml"), toml).unwrap();
}

/// A bus as strict as the real one: only what `data/os.doma.Activation.conf` allows gets through.
fn start_bus(root: &Path) -> (Child, String) {
    let policy = Path::new(env!("CARGO_MANIFEST_DIR")).join("data/os.doma.Activation.conf");
    // Root owns the name there. Here it is whoever runs the tests.
    let uid = rustix::process::getuid().as_raw();
    let policy = fs::read_to_string(policy)
        .unwrap()
        .replace("user=\"root\"", &format!("user=\"{uid}\""));
    fs::write(root.join("policy.conf"), policy).unwrap();
    let config = format!(
        r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <listen>unix:path={}/bus</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow user="*"/>
    <deny own="*"/>
    <deny send_type="method_call"/>
    <allow send_type="signal"/>
    <allow send_requested_reply="true" send_type="method_return"/>
    <allow send_requested_reply="true" send_type="error"/>
    <allow receive_type="method_call"/>
    <allow receive_type="method_return"/>
    <allow receive_type="error"/>
    <allow receive_type="signal"/>
    <allow send_destination="org.freedesktop.DBus"/>
  </policy>
  <include>{}/policy.conf</include>
</busconfig>"#,
        root.display(),
        root.display()
    );
    let place = root.join("bus.conf");
    fs::write(&place, config).unwrap();
    let mut bus = Command::new("dbus-daemon")
        .arg("--config-file")
        .arg(&place)
        .args(["--nofork", "--print-address"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut address = String::new();
    let mut lines = BufReader::new(bus.stdout.take().unwrap());
    lines.read_line(&mut address).unwrap();
    (bus, address.trim().to_owned())
}

async fn connect(address: &str) -> zbus::Connection {
    let builder = zbus::connection::Builder::address(address);
    builder.build().await.unwrap()
}
