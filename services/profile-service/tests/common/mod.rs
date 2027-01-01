//! A computer in a temporary folder: a home folder, a message bus of its own, the real service, and stand-ins for the
//! helpers, the confirmation prompt and Nix.
//!
//! The running system is a folder in a store of its own, and so are the sets of apps that the stand-in for Nix makes. The first
//! system says nothing about what it was made from, as on a virtual screen: the profile counts as active that is there at the
//! first look. Those that the stand-in for the activation helper makes say everything.

// Every test file uses another part of this.
#![allow(dead_code)]

use doma_bus::types::{Applied, Ask, Folder, Job, JobState};
use doma_bus::{ProfileProxy, types};
use doma_profile::{Change, Profile, Setup};
use doma_profile_service::builds;
use doma_profile_service::places::Places;
use doma_profile_service::service::Loaded;
use futures_util::StreamExt;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{Notify, mpsc};
use zbus::object_server::SignalEmitter;

#[path = "../../../../crates/fakes/tests/common/ends.rs"]
pub mod ends;
use ends::{Bus, Gate, Temporary};

/// Nothing here takes this long, also not while others keep the disk busy, which Git and the service wait for again and again. It
/// only ends a test that hangs.
pub const DEADLINE: Duration = Duration::from_secs(300);

/// The profile that most tests start with.
pub const PROFILE: &str = r#"# My profile.
schema = 1
name = "Animation studio"
build = "1.0"

[software]
apps = [
  "firefox", # the browser
]

[keep]
folders = [
  "~/Documents",
  "~/.config",
]
"#;

pub struct Computer {
    bus: Bus,
    pub folder: Temporary,
    /// Where the stand-in for Nix waits.
    gates: Mutex<Vec<Arc<Gate>>>,
    service: Option<Child>,
    /// The folder with the sockets of Doma Keys, for the next start of the service. Without it, there is none.
    pub keys: Option<PathBuf>,
    /// The connection of the test. It is none of Doma's own programs, so the service asks before anything big.
    pub connection: zbus::Connection,
    /// The owner agrees to everything, as long as no other [`Prompt`] is there.
    agrees: zbus::Connection,
}

impl Drop for Computer {
    fn drop(&mut self) {
        if let Some(service) = &mut self.service {
            let _ = service.kill();
            let _ = service.wait();
        }
    }
}

/// Which apps are a part of a system.
const NEEDS: &str = include_str!("../../../../crates/profile/src/needs-system.txt");

/// As `nix/from-folder.nix` says which passwords a system has.
pub fn sha256(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// The hash of a name in a store.
fn hash(text: &str) -> String {
    let hash = hex::encode(Sha256::digest(text));
    hash[..32].replace('e', "f")
}

/// Puts a link in the place of another one, or of nothing.
fn relink(to: &Path, link: &Path) {
    let _ = fs::remove_file(link);
    symlink(to, link).unwrap();
}

/// Which nixpkgs a profile or a snapshot names, for the stand-in for Nix.
fn revision(folder: &Path) -> String {
    let lock = fs::read(folder.join("flake.lock")).unwrap_or_default();
    let lock: serde_json::Value = serde_json::from_slice(&lock).unwrap_or_default();
    let revision = &lock["nodes"]["nixpkgs"]["locked"]["rev"];
    revision.as_str().unwrap_or("none").to_owned()
}

/// A `flake.lock` that names this nixpkgs.
pub fn lock(revision: char) -> String {
    let revision = revision.to_string().repeat(40);
    let input = |owner: &str, repo: &str| {
        serde_json::json!({
            "original": {"type": "github", "owner": owner, "repo": repo},
            "locked": {
                "type": "github", "owner": owner, "repo": repo, "rev": revision,
                "narHash": "sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
            },
        })
    };
    let mut doma = input("darkcodi", "doma-os");
    doma["inputs"] = serde_json::json!({"nixpkgs": "nixpkgs"});
    let nodes = serde_json::json!({
        "doma": doma,
        "nixpkgs": input("NixOS", "nixpkgs"),
        "root": {"inputs": {"doma": "doma"}},
    });
    serde_json::json!({"nodes": nodes, "root": "root", "version": 7}).to_string()
}

/// Gives a system the file that makes sets for it.
fn give_maker(root: &Path, system: &Path, revision: &str) -> PathBuf {
    let revision = format!("{revision}\n");
    let maker = format!("store/{}-make-apps.nix", hash(&revision));
    let maker = root.join(maker);
    fs::write(&maker, revision).unwrap();
    relink(&maker, &system.join("doma/make-apps.nix"));
    relink(
        &root.join("nix/needs"),
        &system.join("doma/needs-system.txt"),
    );
    maker
}

impl Computer {
    /// Without a profile, and without the service.
    pub async fn empty() -> Computer {
        let folder = Temporary::new();
        let root = folder.path();
        let first = root.join(format!("store/{}-nixos-system-first", hash("first")));
        for place in ["home/.config", "run", "bin", "apps/amber", "nix"] {
            fs::create_dir_all(root.join(place)).unwrap();
        }
        for place in ["here", "fails", "lacks", "hold", "services", "kill"] {
            fs::create_dir(root.join("nix").join(place)).unwrap();
        }
        fs::create_dir_all(first.join("doma")).unwrap();
        symlink(&first, root.join("system")).unwrap();
        fs::write(root.join("nix/needs"), NEEDS).unwrap();
        // A test can put another one into `bin`, which leaves the rest to this one. `cp` writes them, because a program that this
        // process has open for writing can't be started.
        let nix = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/common/bin/nix");
        for place in ["bin", "nix"] {
            let mut copy = Command::new("cp");
            let copied = copy.arg(&nix).arg(root.join(place)).status();
            assert!(copied.unwrap().success());
        }
        // Until the first start of the service, nobody knows which one it is.
        fs::write(first.join("doma/make-apps.nix"), "").unwrap();
        let bus = start_bus(root);
        let connection = connect(&bus.address).await;
        let agrees = connect(&bus.address).await;
        Prompt::new("yes").serve(&agrees).await;
        let computer = Computer {
            bus,
            folder,
            gates: Mutex::default(),
            service: None,
            keys: None,
            connection,
            agrees,
        };
        computer.write(".local/state/doma/local.toml", "computer = \"desktop\"\n");
        computer
    }

    /// With this `doma.toml`, and the service.
    pub async fn with(text: &str) -> Computer {
        let mut computer = Computer::empty().await;
        computer.write(".config/doma/doma.toml", text);
        computer.start().await;
        computer
    }

    /// The running system is from before there were sets of apps. It has all of them in it.
    pub fn is_older(&self) {
        fs::remove_file(self.outside("system/doma/make-apps.nix")).unwrap();
    }

    /// The running system says what it was made from, as that of an installation does. It names the same versions as the profile
    /// that begins with it, in other words than its snapshot. Only for a computer without the service.
    pub fn is_installed(&self) {
        let (profile, doma) = (self.home(".config/doma"), self.outside("system/doma"));
        fs::write(profile.join("flake.lock"), lock('1')).unwrap();
        fs::write(doma.join("flake.lock"), lock('1')).unwrap();
        let setup = Profile::load(&profile, None).unwrap().setup(None).unwrap();
        fs::write(doma.join("setup.json"), serde_json::to_vec(&setup).unwrap()).unwrap();
        let snapshot = serde_json::json!({
            "id": "sha256-installation",
            "files": {"flake.lock": {"sha256": "that of the image"}},
        });
        fs::write(doma.join("snapshot.json"), snapshot.to_string()).unwrap();
        let platform = format!("{}-linux", std::env::consts::ARCH);
        let hardware =
            serde_json::json!({"computer": "desktop", "hardware": {"platform": platform}});
        fs::write(doma.join("hardware.json"), hardware.to_string()).unwrap();
    }

    /// The system of the present profile is noted as Doma 0.2.1 did it: by all apps of the profile, although it leaves them out.
    pub fn notes_it_like_an_older_one(&self) {
        let places = Places {
            home: self.home(""),
            profile: self.home(".config/doma"),
            state: self.home(".local/state/doma"),
            system: self.outside("system"),
            about: self.outside("system.json"),
            greeter: self.outside("greeter"),
            firefox: None,
            programs: self.outside("build/bin"),
            apps: self.outside("apps/amber"),
            profiles: self.outside("profiles"),
            firmware: self.outside("efivars"),
        };
        let loaded = Loaded::read(&places).unwrap().unwrap();
        let machine = builds::machine(&places, &loaded);
        let keys = builds::keys(&places, &places.profile, &loaded.setup, &machine).unwrap();
        fs::remove_file(self.outside("system/doma/passwords.json")).unwrap();
        let path = ".local/state/doma/systems.json";
        let mut systems: serde_json::Value = serde_json::from_str(&self.read(path)).unwrap();
        let noted = systems.as_object_mut().unwrap();
        let ready = noted.remove(&keys.apart).unwrap();
        noted.insert(keys.inside, ready);
        self.write(path, systems.to_string());
    }

    /// At the first start, the apps of the profile are there, as after an installation.
    fn install(&self) {
        let maker = self.outside("system/doma/make-apps.nix");
        if !fs::read(&maker).is_ok_and(|text| text.is_empty()) {
            return;
        }
        let profile = Profile::load(&self.home(".config/doma"), None);
        let known = profile.and_then(|profile| {
            let known = profile.computers().contains(&"desktop".to_owned());
            profile.setup(known.then_some("desktop"))
        });
        match known {
            Ok(setup) => self.has_apps(&setup.software.apps),
            Err(_) => drop(self.give_maker()),
        }
    }

    fn give_maker(&self) -> PathBuf {
        let system = self.outside("system").canonicalize().unwrap();
        let revision = revision(&self.home(".config/doma"));
        give_maker(self.folder.path(), &system, &revision)
    }

    /// From now on, the system is one for the nixpkgs that the profile names. Nobody has switched to it.
    pub fn runs_another(&self) {
        drop(self.give_maker());
        // What was noted as active counts no more.
        fs::remove_file(self.home(".local/state/doma/running.json")).unwrap();
    }

    /// Lets a set with these apps count, as whoever has installed the computer did.
    pub fn has_apps(&self, apps: &[String]) {
        let maker = self.give_maker();
        self.make_set(&maker, apps);
        let set = self.root_of(&maker, apps).canonicalize().unwrap();
        relink(&set, &self.outside("apps/amber/profile"));
        fs::remove_file(self.nix("calls")).unwrap();
    }

    /// The link that keeps a set.
    pub fn root_of(&self, maker: &Path, apps: &[String]) -> PathBuf {
        let key = doma_profile_service::sets::key(maker, apps);
        self.outside("apps/amber/doma").join(key)
    }

    /// Has Nix make a set, as somebody else would.
    pub fn make_set(&self, maker: &Path, apps: &[String]) {
        let root = self.root_of(maker, apps);
        fs::create_dir_all(root.parent().unwrap()).unwrap();
        let nix = |arguments: &[&str]| {
            let mut nix = Command::new(self.nix("nix"));
            let output = nix.args(arguments).output().unwrap();
            assert!(output.status.success(), "{output:?}");
            output.stdout
        };
        let apps = serde_json::to_string(apps).unwrap();
        let maker = maker.to_str().unwrap();
        let plan = nix(&[
            "eval", "--json", "--file", maker, "--argstr", "apps", &apps, "drvPath",
        ]);
        let plan: String = serde_json::from_slice(&plan).unwrap();
        let root = root.to_str().unwrap();
        nix(&[
            "build",
            "--json",
            "--out-link",
            root,
            &format!("{plan}^out"),
        ]);
    }

    /// The file that makes sets for the running system.
    pub fn maker(&self) -> PathBuf {
        let maker = self.outside("system/doma/make-apps.nix");
        maker.canonicalize().unwrap()
    }

    /// The confirmation prompt isn't there any more.
    pub async fn nobody_asks(&self) {
        let name = doma_bus::CONFIRM.bus;
        self.agrees.release_name(name).await.unwrap();
    }

    /// Something that the stand-in for Nix looks at.
    pub fn nix(&self, name: &str) -> PathBuf {
        self.outside("nix").join(name)
    }

    /// What the stand-in for Nix was asked since the last time that a test wanted to know.
    pub fn asked_nix(&self) -> Vec<String> {
        let calls = self.nix("calls");
        let text = fs::read_to_string(&calls).unwrap_or_default();
        let _ = fs::remove_file(calls);
        text.lines().map(str::to_owned).collect()
    }

    /// The download of an app waits until the returned function is called.
    pub fn hold(&self, app: &str) -> impl FnOnce() + use<> {
        let gate = Arc::new(Gate::at(self.nix("hold").join(app)));
        self.gates.lock().unwrap().push(Arc::clone(&gate));
        move || gate.lets_go()
    }

    /// The process that makes a set right now, by its folder in `/proc`. Nobody says so if there is no job for it.
    pub fn nix_builds(&self) -> Option<PathBuf> {
        let store = self.outside("store").display().to_string();
        let mut processes = fs::read_dir("/proc").unwrap().flatten();
        let found = processes.find(|process| {
            let line = fs::read(process.path().join("cmdline")).unwrap_or_default();
            let line = String::from_utf8_lossy(&line);
            line.contains(&store) && line.contains("-doma-apps.drv^out")
        });
        found.map(|process| process.path())
    }

    /// The set that counts.
    pub fn set(&self) -> PathBuf {
        self.outside("apps/amber/profile").canonicalize().unwrap()
    }

    /// The apps that a session finds. Each of them really is in the folder that the link leads to.
    pub fn apps(&self) -> Vec<String> {
        let programs = fs::read_dir(self.outside("apps/amber/profile/bin"));
        let programs = programs.into_iter().flatten();
        let mut names: Vec<String> = programs
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    /// Waits until nothing is on its way any more, and returns the apps that a session finds.
    pub async fn settled(&self) -> Vec<String> {
        let is_on_its_way = |one: &types::Pending| one.state == types::PendingState::Building;
        self.status_until(|status| !status.pending.iter().any(is_on_its_way))
            .await;
        self.apps()
    }

    /// Turns the computer off and on again: whatever starts by default runs then.
    pub async fn restart(&mut self, helper: &Activation) {
        self.stop().await;
        helper.restart();
        let systems = self.home(".local/state/doma/systems.json");
        if let Ok(text) = fs::read_to_string(&systems) {
            let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap();
            fs::write(systems, text.replace(boot.trim(), "another-start")).unwrap();
        }
        self.start().await;
    }

    /// The same with the menu before the start and with what runs before anybody can sign in. `system` is the generation that
    /// starts, if it isn't the usual one, and `number` the version that somebody has chosen.
    pub async fn starts_with(
        &mut self,
        helper: &Activation,
        system: Option<u64>,
        number: Option<u32>,
    ) {
        self.is_started(helper, system, number, "unlimited").await;
        self.start().await;
    }

    /// The same, and nobody has signed in yet. `most` is how large the files can get that are written now, as for `ulimit`.
    pub async fn is_started(
        &mut self,
        helper: &Activation,
        system: Option<u64>,
        number: Option<u32>,
        most: &str,
    ) {
        self.stop().await;
        helper.starts(system);
        let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap();
        for name in ["systems.json", "arrival.json", "versions.json"] {
            let file = self.home(".local/state/doma").join(name);
            if let Ok(text) = fs::read_to_string(&file) {
                fs::write(file, text.replace(boot.trim(), "another-start")).unwrap();
            }
        }
        let firmware = self.outside("efivars");
        let _ = fs::remove_dir_all(&firmware);
        fs::create_dir(&firmware).unwrap();
        if let Some(number) = number {
            let name = "DomaVersion-6f0e5b1c-5a0d-4f6b-9d1e-3c2b7a8e4d10";
            let bytes = [&[6, 0, 0, 0], number.to_string().as_bytes()].concat();
            fs::write(firmware.join(name), bytes).unwrap();
        }
        let mut arrives = self.command(most);
        arrives
            .args(["arrive", "--patience"])
            .arg(DEADLINE.as_secs().to_string());
        assert!(arrives.status().unwrap().success());
    }

    /// Starts the real program and waits until it has its name.
    pub async fn start(&mut self) {
        self.install();
        let name = doma_bus::PROFILE.bus;
        let bus = zbus::fdo::DBusProxy::new(&self.connection).await.unwrap();
        let mut owners = bus
            .receive_name_owner_changed_with_args(&[(0, name)])
            .await
            .unwrap();
        self.service = Some(self.command("unlimited").spawn().unwrap());
        // The end of the one before may only be told now.
        while in_time(owners.next())
            .await
            .unwrap()
            .args()
            .unwrap()
            .new_owner
            .is_none()
        {}
    }

    fn command(&self, most: &str) -> Command {
        // With the signal ignored, a write beyond the limit of [`Computer::disk_is_full`] fails like one to a full disk.
        let mut command = Command::new("sh");
        // Stand-ins of a test come first.
        let mut path = self.outside("bin").into_os_string();
        path.push(":");
        path.push(std::env::var_os("PATH").unwrap());
        command
            .arg("-c")
            .arg(format!(
                "trap '' XFSZ; ulimit -f {most}; exec \"$0\" \"$@\""
            ))
            .arg(match self.outside("programs/doma-profile-service") {
                // A test has windows of Doma beside the service, which it believes.
                own if own.exists() => own,
                _ => env!("CARGO_BIN_EXE_doma-profile-service").into(),
            })
            .env_clear()
            .env("PATH", path)
            .env("HOME", self.home(""))
            .env("USER", "amber")
            .env("DOMA_SCREEN", "test")
            .env("DOMA_PERSISTENT", self.folder.path().join("persistent"))
            .env("DOMA_STORE", self.outside("store"))
            .env("DOMA_APPS", self.outside("apps/amber"))
            .env(
                "DOMA_LOG",
                std::env::var("DOMA_LOG").unwrap_or("warn".into()),
            )
            .env("DBUS_SESSION_BUS_ADDRESS", &self.bus.address)
            .env("DBUS_SYSTEM_BUS_ADDRESS", &self.bus.address)
            .arg("--system")
            .arg(self.folder.path().join("system"))
            .arg("--about")
            .arg(self.folder.path().join("system.json"));
        if let Some(keys) = &self.keys {
            command.env("DOMA_KEYS", keys);
        }
        command
    }

    /// Waits until the service ends by itself.
    pub async fn ends(&mut self) -> std::process::ExitStatus {
        let mut service = self.service.take().unwrap();
        in_time(tokio::task::spawn_blocking(move || service.wait()))
            .await
            .unwrap()
            .unwrap()
    }

    /// Waits until somebody has killed the service.
    pub async fn dies(&mut self) {
        use std::os::unix::process::ExitStatusExt;
        assert_eq!(self.ends().await.signal(), Some(9));
    }

    pub async fn stop(&mut self) {
        if let Some(mut service) = self.service.take() {
            service.kill().unwrap();
            service.wait().unwrap();
        }
    }

    pub fn pid(&self) -> u32 {
        self.service.as_ref().unwrap().id()
    }

    /// From now on, the service and the programs that it starts can't write a byte to any file, or they can again.
    pub fn disk_is_full(&self, full: bool) {
        use rustix::process::{Pid, Resource, Rlimit, prlimit};
        let limit = Rlimit {
            current: full.then_some(0),
            maximum: None,
        };
        let pid = Pid::from_raw(self.pid().try_into().unwrap());
        prlimit(pid, Resource::Fsize, limit).unwrap();
    }

    /// Stores a password, as Control Panel does.
    pub async fn set_secret(&self, name: &str, value: &[u8]) {
        use std::io::Write;
        let (reader, mut writer) = std::io::pipe().unwrap();
        writer.write_all(value).unwrap();
        drop(writer);
        let value = zbus::Fd::from(std::os::fd::OwnedFd::from(reader));
        let service = doma_bus::PROFILE;
        let body = (name, value);
        let done = self.connection.call_method(
            Some(service.bus),
            service.path,
            Some(service.interface),
            "SetSecret",
            &body,
        );
        in_time(done).await.unwrap();
    }

    /// Gives the profile a recovery key, which lets this computer in as well.
    pub async fn set_up_secrets(&self) -> doma_secrets::RecoveryKey {
        let key = doma_secrets::RecoveryKey::generate();
        self.type_recovery_key("SetRecoveryKey", &key).await;
        key
    }

    /// `SetRecoveryKey` or `Recover`, with an owner who agrees.
    pub async fn type_recovery_key(&self, method: &str, key: &doma_secrets::RecoveryKey) {
        use std::io::Write;
        let (_prompt, _bus) = Prompt::on(self, "yes").await;
        let (reader, mut writer) = std::io::pipe().unwrap();
        writer.write_all(key.words().as_bytes()).unwrap();
        drop(writer);
        let words = zbus::Fd::from(std::os::fd::OwnedFd::from(reader));
        let name = doma_bus::PROFILE;
        let done = self.connection.call_method(
            Some(name.bus),
            name.path,
            Some(name.interface),
            method,
            &words,
        );
        in_time(done).await.unwrap();
    }

    /// Where the bus is.
    pub fn address(&self) -> &str {
        &self.bus.address
    }

    /// Another program of the same user.
    pub async fn other(&self) -> zbus::Connection {
        connect(&self.bus.address).await
    }

    pub async fn proxy(&self) -> ProfileProxy<'static> {
        ProfileProxy::new(&self.connection).await.unwrap()
    }

    /// A path in the home folder.
    pub fn home(&self, path: &str) -> PathBuf {
        self.folder.path().join("home").join(path)
    }

    /// A path next to the home folder.
    pub fn outside(&self, path: &str) -> PathBuf {
        self.folder.path().join(path)
    }

    pub fn write(&self, path: &str, text: impl AsRef<[u8]>) {
        let path = self.home(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    pub fn read(&self, path: &str) -> String {
        fs::read_to_string(self.home(path)).unwrap()
    }

    pub fn doma_toml(&self) -> String {
        self.read(".config/doma/doma.toml")
    }

    pub async fn setup(&self) -> Setup {
        let setup = in_time(self.proxy().await.setup()).await.unwrap();
        serde_json::from_str(&setup).unwrap()
    }

    pub async fn apply(&self, changes: &[Change]) -> zbus::Result<Applied> {
        let changes = serde_json::to_string(changes).unwrap();
        let applied = in_time(self.proxy().await.apply(&changes)).await?;
        Ok(serde_json::from_str(&applied).unwrap())
    }

    pub async fn about(&self, folder: &str) -> Folder {
        let folder = in_time(self.proxy().await.folder(folder)).await.unwrap();
        serde_json::from_str(&folder).unwrap()
    }

    pub async fn status(&self) -> types::Status {
        let status = in_time(self.proxy().await.status()).await.unwrap();
        serde_json::from_str(&status).unwrap()
    }

    /// The status once it says what the test waits for.
    pub async fn status_until(&self, fits: impl Fn(&types::Status) -> bool) -> types::Status {
        let mut listener = self.listen().await;
        loop {
            let status = self.status().await;
            if fits(&status) {
                return status;
            }
            while listener.next().await != Signal::Status {}
        }
    }

    /// Makes everything that is there the first version.
    pub fn commit_by_hand(&self) {
        if !self.home(".config/doma/.git").exists() {
            self.git(&["init", "--quiet", "--initial-branch", "main"]);
        }
        self.git(&["add", "--all"]);
        self.git(&["commit", "--quiet", "--message", "Start"]);
    }

    pub async fn listen(&self) -> Listener {
        Listener::on(&self.connection).await
    }

    /// Runs Git in the profile.
    pub fn git(&self, arguments: &[&str]) -> String {
        git(&self.home(".config/doma"), arguments)
    }
}

pub fn git(folder: &Path, arguments: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(folder)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args([
            "-c",
            "user.name=Amber",
            "-c",
            "user.email=amber@example.org",
        ])
        .args(arguments)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {arguments:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// Hears everything the service says.
pub struct Listener {
    signals: mpsc::UnboundedReceiver<Signal>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Signal {
    Changed(Vec<String>),
    Status,
    Job(Job),
}

impl Listener {
    pub async fn on(connection: &zbus::Connection) -> Listener {
        let (send, signals) = mpsc::unbounded_channel();
        let rule = zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .interface(doma_bus::PROFILE.interface)
            .build()
            .unwrap();
        // One stream for all of them keeps their order.
        let mut stream =
            zbus::MessageStream::for_match_rule(rule, connection, std::num::NonZero::new(1000))
                .await
                .unwrap();
        tokio::spawn(async move {
            while let Some(Ok(message)) = stream.next().await {
                let header = message.header();
                let signal = match header.member().unwrap().as_str() {
                    "Changed" => Signal::Changed(message.body().deserialize().unwrap()),
                    "StatusChanged" => Signal::Status,
                    "JobChanged" => {
                        let job: String = message.body().deserialize().unwrap();
                        Signal::Job(serde_json::from_str(&job).unwrap())
                    }
                    other => panic!("{other}"),
                };
                if send.send(signal).is_err() {
                    return;
                }
            }
        });
        Listener { signals }
    }

    pub async fn next(&mut self) -> Signal {
        in_time(self.signals.recv()).await.unwrap()
    }

    /// The same, whatever jobs say meanwhile.
    pub async fn next_but_jobs(&mut self) -> Signal {
        loop {
            match self.next().await {
                Signal::Job(_) => {}
                signal => return signal,
            }
        }
    }

    /// The next time that settings change.
    pub async fn changed(&mut self) -> Vec<String> {
        loop {
            if let Signal::Changed(keys) = self.next().await {
                return keys;
            }
        }
    }

    /// Everything a job says from now on, until it has ended.
    pub async fn all_of(&mut self, id: &str) -> Vec<Job> {
        let mut said = Vec::new();
        loop {
            if let Signal::Job(job) = self.next().await
                && job.id == id
            {
                let ended = matches!(
                    job.state,
                    JobState::Done | JobState::Failed | JobState::Cancelled
                );
                said.push(job);
                if ended {
                    return said;
                }
            }
        }
    }

    /// How a job ended.
    pub async fn end_of(&mut self, id: &str) -> Job {
        self.all_of(id).await.pop().unwrap()
    }

    /// The first word of a job in this state.
    pub async fn until(&mut self, id: &str, state: JobState) -> Job {
        loop {
            if let Signal::Job(job) = self.next().await
                && job.id == id
                && job.state == state
            {
                return job;
            }
        }
    }
}

/// The folder helper as the service sees it. It moves nothing, and does what the test says.
#[derive(Clone, Default)]
pub struct Helper {
    pub list: Arc<Mutex<Vec<String>>>,
    pub carried: Arc<Mutex<Vec<String>>>,
    /// What was asked, in order.
    pub calls: Arc<Mutex<Vec<String>>>,
    /// If set, `Keep` says that it waits for a program, and goes on after this rings.
    pub wait: Arc<Mutex<Option<Arc<Notify>>>>,
    pub holders: Option<String>,
    pub fails: Arc<Mutex<Option<String>>>,
    /// Rings after each call that changes something.
    pub asked: Arc<Notify>,
}

impl Helper {
    fn note(&self, call: String) {
        self.calls.lock().unwrap().push(call);
        self.asked.notify_one();
    }

    /// Serves it on the bus of this computer.
    pub async fn on(&self, computer: &Computer) -> zbus::Connection {
        let connection = computer.other().await;
        let name = doma_bus::FOLDERS;
        connection
            .object_server()
            .at(name.path, self.clone())
            .await
            .unwrap();
        connection.request_name(name.bus).await.unwrap();
        connection
    }

    /// Waits until a call has been made that fits.
    pub async fn until(&self, call: &str) {
        in_time(async {
            while !self.calls.lock().unwrap().iter().any(|c| c == call) {
                self.asked.notified().await;
            }
        })
        .await;
    }
}

#[zbus::interface(name = "os.doma.Folders1")]
impl Helper {
    async fn keep(
        &self,
        path: String,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> Result<(), doma_bus::Error> {
        // Just like the root helper, send private progress only to the profile service.
        let emitter = emitter.set_destination(header.sender().unwrap().to_owned().into());
        self.note(format!("keep {path}"));
        Self::moving(
            &emitter,
            path.clone(),
            "copying".into(),
            50,
            200,
            String::new(),
        )
        .await?;
        let wait = self.wait.lock().unwrap().clone();
        if let Some(wait) = wait {
            Self::moving(
                &emitter,
                path.clone(),
                "waiting".into(),
                0,
                0,
                self.holders.clone().unwrap_or_else(|| "Blender".into()),
            )
            .await?;
            wait.notified().await;
        }
        if let Some(why) = self.fails.lock().unwrap().clone() {
            return Err(doma_bus::Error::Failed(why));
        }
        self.list.lock().unwrap().push(path);
        Ok(())
    }

    async fn stop_keeping(&self, path: String) {
        self.list.lock().unwrap().retain(|folder| *folder != path);
        self.note(format!("stop {path}"));
    }

    async fn set_list(&self, paths: Vec<String>) {
        *self.list.lock().unwrap() = paths.clone();
        self.note(format!("list {}", paths.join(" ")));
    }

    async fn list(&self) -> Vec<String> {
        self.list.lock().unwrap().clone()
    }

    async fn set_carried_files(
        &self,
        mut paths: Vec<String>,
        regular: Vec<String>,
    ) -> Result<(), doma_bus::Error> {
        if !regular.is_empty()
            && let Some(why) = self.fails.lock().unwrap().clone()
        {
            return Err(doma_bus::Error::Failed(why));
        }
        paths.extend(regular);
        self.set_carried(paths).await;
        Ok(())
    }

    async fn set_carried(&self, paths: Vec<String>) {
        *self.carried.lock().unwrap() = paths.clone();
        // Without what comes along on every computer.
        let always = doma_profile::Keep::default().comes_along();
        let own: Vec<&str> = paths
            .iter()
            .filter(|path| !always.contains(path))
            .map(String::as_str)
            .collect();
        self.note(format!("carried {}", own.join(" ")));
    }

    async fn tidy(&self, days: u32) {
        self.note(format!("tidy {days}"));
    }

    #[zbus(signal)]
    async fn moving(
        emitter: &SignalEmitter<'_>,
        path: String,
        phase: String,
        done: u64,
        total: u64,
        detail: String,
    ) -> zbus::Result<()>;
}

/// The activation helper. It builds nothing, and says what the test wants.
#[derive(Clone, Default)]
pub struct Activation {
    /// Snapshots and what was done with them, in order.
    pub calls: Arc<Mutex<Vec<String>>>,
    /// If set, `Prepare` waits for this after it has told how far it is, and `SwitchAgain` before it does anything.
    pub wait: Arc<Mutex<Option<Arc<Notify>>>>,
    /// If set, the answers to `GoTo` and `SwitchAgain` wait for this. Everything has happened by then.
    pub answers: Arc<Mutex<Option<Arc<Notify>>>>,
    pub fails: Arc<Mutex<Option<String>>>,
    pub switch_fails: Arc<Mutex<Option<String>>>,
    /// The days of each call to clear away old versions.
    pub tidied: Arc<Mutex<Vec<u32>>>,
    pub changed: Arc<Notify>,
    pub needs_restart: Arc<Mutex<bool>>,
    /// Why. `None` is an older helper, which doesn't say.
    pub reasons: Arc<Mutex<Option<Vec<String>>>>,
    /// The stored passwords that came along with each build that had any.
    pub passwords: Arc<Mutex<Vec<serde_json::Value>>>,
    /// What the versions are called, as it was said last, and a ring for each time.
    pub names: Arc<Mutex<Vec<(u64, String)>>>,
    pub named: Arc<Notify>,
    /// What the menu before the start has to offer, each time that it was said, and which sets had a root at that moment.
    pub offers: Arc<Mutex<Vec<Offered>>>,
    pub offered: Arc<Notify>,
    pub offers_fail: Arc<Mutex<bool>>,
    /// If set, this is the helper of Doma 0.2.1, which knows nothing about versions of the profile. The last `here` that somebody
    /// has tried to tell it.
    pub older: Arc<Mutex<Option<u32>>>,
    prepared: Arc<Mutex<Vec<types::Prepared>>>,
    pub generations: Arc<Mutex<Vec<types::Generation>>>,
    /// Where the systems are made.
    root: Arc<Mutex<PathBuf>>,
    /// What the next systems have in `sw`.
    pub packages: Arc<Mutex<Option<PathBuf>>>,
    /// The next systems are from a Doma that has the apps in them.
    pub makes_older: Arc<Mutex<bool>>,
    /// The number of the generation that starts by default.
    default: Arc<Mutex<Option<u64>>>,
    /// It has forgotten what it made ready until now, and what it makes from the same is another system.
    pub has_forgotten: Arc<Mutex<bool>>,
}

/// `OfferVersions`: `here`, and number, name and system of each version.
#[derive(Debug, Clone, PartialEq)]
pub struct Offered {
    pub here: u32,
    pub versions: Vec<(u32, String, String)>,
    pub roots: usize,
}

impl Activation {
    /// The names of the versions that the menu has, each with its number, and the number that a start without a choice leads to.
    pub fn menu(&self) -> (u32, Vec<(u32, String)>) {
        let offers = self.offers.lock().unwrap();
        let Some(last) = offers.last() else {
            return (0, Vec::new());
        };
        let versions = last.versions.iter();
        let versions = versions.map(|(number, name, _)| (*number, name.clone()));
        (last.here, versions.collect())
    }

    /// Waits until the menu has heard something once more.
    pub async fn hears_more_than(&self, times: usize) {
        in_time(async {
            while self.offers.lock().unwrap().len() <= times {
                self.offered.notified().await;
            }
        })
        .await;
    }

    /// Waits until the menu has just that.
    pub async fn menu_is(&self, here: u32, versions: &[(u32, &str)]) {
        let is_it = || {
            let (now, list) = self.menu();
            now == here
                && list
                    .iter()
                    .map(|(number, name)| (*number, &**name))
                    .eq(versions.iter().copied())
        };
        let heard = async {
            while !is_it() {
                self.offered.notified().await;
            }
        };
        let done = tokio::time::timeout(DEADLINE, heard).await;
        assert!(
            done.is_ok(),
            "{:?} instead of {here}, {versions:?}",
            self.menu()
        );
    }

    /// Serves it on the bus of this computer. If another one is there, it follows when that ends.
    pub async fn on(&self, computer: &Computer) -> zbus::Connection {
        *self.root.lock().unwrap() = computer.folder.path().to_owned();
        if computer.outside("system/doma/setup.json").exists() && self.calls().is_empty() {
            let system = computer.outside("system").canonicalize().unwrap();
            self.numbers(system.display().to_string(), "sha256-installation".into());
            self.runs(1);
        }
        let connection = computer.other().await;
        let name = doma_bus::ACTIVATION;
        connection
            .object_server()
            .at(name.path, self.clone())
            .await
            .unwrap();
        let name = connection.request_name_with_flags(name.bus, Default::default());
        name.await.unwrap();
        connection
    }

    pub fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }

    /// What it has made ready last.
    pub fn newest(&self) -> types::Prepared {
        self.prepared.lock().unwrap().last().unwrap().clone()
    }

    /// `Prepare` and `SwitchAgain` wait until the returned function is called.
    pub fn holds(&self) -> impl FnOnce() + use<> {
        Activation::hold(&self.wait)
    }

    /// The same for the answers to `GoTo` and `SwitchAgain`.
    pub fn holds_answers(&self) -> impl FnOnce() + use<> {
        Activation::hold(&self.answers)
    }

    /// Waits until this was called.
    pub async fn is_called(&self, call: &'static str) {
        let calls = Arc::clone(&self.calls);
        let is_it = move || calls.lock().unwrap().iter().any(|one| one == call);
        let waits = tokio::task::spawn_blocking(move || kill_when(is_it, 0));
        waits.await.unwrap();
    }

    fn hold(slot: &Arc<Mutex<Option<Arc<Notify>>>>) -> impl FnOnce() + use<> {
        let (wait, slot) = (Arc::new(Notify::new()), Arc::clone(slot));
        *slot.lock().unwrap() = Some(Arc::clone(&wait));
        move || {
            *slot.lock().unwrap() = None;
            wait.notify_one();
        }
    }

    /// Makes a system from a snapshot, as the Doma build in it would.
    fn make(&self, id: &str, snapshot: &Path, hardware: &[u8]) -> PathBuf {
        let root = self.root.lock().unwrap().clone();
        let how = match *self.has_forgotten.lock().unwrap() {
            true => "anew",
            false => "",
        };
        let secrets = root.join("home/.config/doma/secrets");
        let passwords: BTreeMap<String, String> = fs::read_dir(secrets)
            .into_iter()
            .flatten()
            .filter_map(|file| {
                let path = file.unwrap().path();
                let is_one = path.extension().is_some_and(|ending| ending == "age");
                let name = path.file_stem().unwrap().to_str().unwrap().to_owned();
                is_one.then(|| (name, sha256(&fs::read(path).unwrap())))
            })
            .collect();
        let name = hash(&format!("{id}{how}{passwords:?}"));
        let system = root.join(format!("store/{name}-nixos-system-desktop"));
        if system.exists() {
            return system;
        }
        let doma = system.join("doma");
        fs::create_dir_all(&doma).unwrap();
        for name in ["setup.json", "snapshot.json", "flake.lock"] {
            if snapshot.join(name).exists() {
                fs::copy(snapshot.join(name), doma.join(name)).unwrap();
            }
        }
        fs::write(doma.join("hardware.json"), hardware).unwrap();
        let passwords = serde_json::to_vec(&passwords).unwrap();
        fs::write(doma.join("passwords.json"), passwords).unwrap();
        if !*self.makes_older.lock().unwrap() {
            give_maker(&root, &system, &revision(snapshot));
        }
        if *self.needs_restart.lock().unwrap() {
            fs::write(system.join("kernel"), id).unwrap();
        }
        if let Some(packages) = &*self.packages.lock().unwrap() {
            symlink(packages, system.join("sw")).unwrap();
        }
        system
    }

    /// Gives a system a new number, and lets it start by default. Returns the number.
    fn numbers(&self, system: String, snapshot: String) -> u64 {
        let number = {
            let mut generations = self.generations.lock().unwrap();
            let number = generations.first().map_or(1, |newest| newest.number + 1);
            let generation = types::Generation {
                number,
                system,
                snapshot: Some(snapshot),
                time: "2026-12-24T14:05:00+01:00".into(),
                current: false,
                booted: false,
            };
            generations.insert(0, generation);
            number
        };
        self.starts_next(number);
        number
    }

    fn make_newest(
        &self,
        system: String,
        snapshot: String,
        when: &str,
    ) -> Result<(), doma_bus::Error> {
        if let Some(why) = self.switch_fails.lock().unwrap().take() {
            return Err(doma_bus::Error::Failed(why));
        }
        let number = self.numbers(system, snapshot);
        if when == "now" {
            self.run(number);
        }
        Ok(())
    }

    /// Lets a generation run.
    fn run(&self, number: u64) {
        let mut generations = self.generations.lock().unwrap();
        for known in generations.iter_mut() {
            known.current = known.number == number;
            if known.current && Path::new(&known.system).exists() {
                let link = self.root.lock().unwrap().join("system");
                relink(Path::new(&known.system), &link);
            }
        }
    }

    /// The links beside the system profile, as NixOS has them.
    fn starts_next(&self, number: u64) {
        *self.default.lock().unwrap() = Some(number);
        let profiles = self.root.lock().unwrap().join("profiles");
        fs::create_dir_all(&profiles).unwrap();
        for known in &*self.generations.lock().unwrap() {
            let link = profiles.join(format!("system-{}-link", known.number));
            relink(Path::new(&known.system), &link);
        }
        relink(
            Path::new(&format!("system-{number}-link")),
            &profiles.join("system"),
        );
    }

    /// The computer was started with this one, and runs it.
    pub fn runs(&self, number: u64) {
        self.starts(Some(number));
    }

    /// Whatever starts by default, or this one because somebody has chosen it, runs after another start.
    fn starts(&self, number: Option<u64>) {
        let number = number.or(*self.default.lock().unwrap()).unwrap();
        self.run(number);
        let root = self.root.lock().unwrap().clone();
        let booted = root.join("system").canonicalize().unwrap();
        relink(&booted, &root.join("booted-system"));
    }

    fn restart(&self) {
        if let Some(number) = *self.default.lock().unwrap() {
            self.run(number);
        }
    }
}

#[zbus::interface(name = "os.doma.Activation1")]
impl Activation {
    async fn prepare(
        &self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
        snapshot: zbus::OwnedFd,
        hardware: zbus::OwnedFd,
    ) -> Result<String, doma_bus::Error> {
        use doma_activation_helper::{flake::Machine, helper::prepared_id};
        use std::os::fd::AsRawFd;
        let folder = fs::read_link(format!("/proc/self/fd/{}", snapshot.as_raw_fd())).unwrap();
        let snapshot = folder.file_name().unwrap().to_str().unwrap().to_owned();
        assert!(folder.join("setup.json").exists());
        let hardware = fs::read(format!("/proc/self/fd/{}", hardware.as_raw_fd())).unwrap();
        let id = prepared_id(&snapshot, &Machine::from_json(&hardware).unwrap()).unwrap();
        self.calls.lock().unwrap().push("prepare".into());
        Self::preparing(&emitter, id.clone(), "Building Blender".into(), 40).await?;
        let wait = self.wait.lock().unwrap().clone();
        if let Some(wait) = wait {
            wait.notified().await;
        }
        if let Some(why) = self.fails.lock().unwrap().clone() {
            return Err(doma_bus::Error::BuildFailed(why));
        }
        let reasons = self.reasons.lock().unwrap().clone();
        let older = reasons.is_none();
        let prepared = types::Prepared {
            system: self.make(&id, &folder, &hardware).display().to_string(),
            id,
            snapshot,
            needs_restart: *self.needs_restart.lock().unwrap(),
            restarts: Vec::new(),
            reasons: reasons.unwrap_or_default(),
        };
        let mut text = serde_json::to_value(&prepared).unwrap();
        if older {
            text.as_object_mut().unwrap().remove("reasons");
        }
        let text = text.to_string();
        self.prepared.lock().unwrap().push(prepared);
        Ok(text)
    }

    async fn prepare_with_passwords(
        &self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
        snapshot: zbus::OwnedFd,
        hardware: zbus::OwnedFd,
        passwords: zbus::OwnedFd,
    ) -> Result<String, doma_bus::Error> {
        use std::os::fd::AsRawFd;
        let text = fs::read(format!("/proc/self/fd/{}", passwords.as_raw_fd())).unwrap();
        let passwords = doma_activation_helper::flake::Passwords::from_json(&text).unwrap();
        assert!(!passwords.is_empty());
        let list: serde_json::Value = serde_json::from_slice(&text).unwrap();
        self.passwords.lock().unwrap().push(list);
        self.prepare(emitter, snapshot, hardware).await
    }

    async fn switch(&self, prepared: String, when: String) -> Result<(), doma_bus::Error> {
        self.calls.lock().unwrap().push(format!("switch {when}"));
        let found = self
            .prepared
            .lock()
            .unwrap()
            .iter()
            .rfind(|p| p.id == prepared)
            .cloned();
        let found = found.ok_or_else(|| doma_bus::Error::NotFound("Never prepared.".into()))?;
        self.make_newest(found.system, found.snapshot, &when)
    }

    async fn switch_again(&self, generation: u64, when: String) -> Result<(), doma_bus::Error> {
        if self.older.lock().unwrap().is_some() {
            let unknown = zbus::fdo::Error::UnknownMethod("SwitchAgain".into());
            return Err(zbus::Error::from(unknown).into());
        }
        doma_activation_helper::change::When::parse(&when)?;
        let call = format!("switch again {generation} {when}");
        self.calls.lock().unwrap().push(call);
        let wait = self.wait.lock().unwrap().clone();
        if let Some(wait) = wait {
            wait.notified().await;
        }
        let known = self.generations.lock().unwrap().clone();
        let found = known.into_iter().find(|one| one.number == generation);
        let found = found.ok_or_else(|| doma_bus::Error::NotFound("It is gone.".into()))?;
        self.make_newest(found.system, found.snapshot.unwrap(), &when)?;
        let wait = self.answers.lock().unwrap().clone();
        if let Some(wait) = wait {
            wait.notified().await;
        }
        Ok(())
    }

    async fn generations(&self) -> String {
        serde_json::to_string(&*self.generations.lock().unwrap()).unwrap()
    }

    async fn tidy(&self, days: u32) -> u32 {
        self.tidied.lock().unwrap().push(days);
        self.changed.notify_one();
        0
    }

    async fn name_versions(&self, names: Vec<(u64, String)>) {
        *self.names.lock().unwrap() = names;
        self.named.notify_one();
    }

    async fn offer_versions(
        &self,
        here: u32,
        versions: Vec<(u32, i64, String, String)>,
    ) -> zbus::fdo::Result<()> {
        if let Some(told) = &mut *self.older.lock().unwrap() {
            *told = here;
            self.offered.notify_one();
            return Err(zbus::fdo::Error::UnknownMethod("OfferVersions".into()));
        }
        if *self.offers_fail.lock().unwrap() {
            return Err(zbus::fdo::Error::Failed("The disk is full.".into()));
        }
        let roots = self.root.lock().unwrap().join("apps/amber/doma");
        let offered = Offered {
            here,
            versions: versions
                .into_iter()
                .map(|(number, _, system, name)| (number, name, system))
                .collect(),
            roots: fs::read_dir(roots).map_or(0, Iterator::count),
        };
        self.offers.lock().unwrap().push(offered);
        self.offered.notify_one();
        Ok(())
    }

    async fn service(&self, name: String, act: String) {
        let call = format!("service {name} {act}");
        self.calls.lock().unwrap().push(call);
    }

    async fn go_to(&self, generation: u64, when: String) {
        self.starts_next(generation);
        if when == "now" {
            self.run(generation);
        }
        let call = format!("go to {generation} {when}");
        self.calls.lock().unwrap().push(call);
        let wait = self.answers.lock().unwrap().clone();
        if let Some(wait) = wait {
            wait.notified().await;
        }
    }

    #[zbus(signal)]
    async fn preparing(
        emitter: &SignalEmitter<'_>,
        prepared: String,
        text: String,
        percent: i32,
    ) -> zbus::Result<()>;
}

/// NetworkManager, as far as the service asks it.
pub struct Network {
    metered: Arc<AtomicU32>,
    bus: zbus::Connection,
}

struct NetworkManager(Arc<AtomicU32>);

#[zbus::interface(name = "org.freedesktop.NetworkManager")]
impl NetworkManager {
    #[zbus(property)]
    fn state(&self) -> u32 {
        70
    }

    #[zbus(property)]
    fn metered(&self) -> u32 {
        self.0.load(Ordering::Relaxed)
    }
}

impl Network {
    const NAME: &str = "org.freedesktop.NetworkManager";
    const PLACE: &str = "/org/freedesktop/NetworkManager";

    pub async fn on(computer: &Computer) -> Network {
        let (metered, bus) = (Arc::new(AtomicU32::new(4)), computer.other().await);
        let its = NetworkManager(Arc::clone(&metered));
        bus.object_server().at(Self::PLACE, its).await.unwrap();
        bus.request_name(Self::NAME).await.unwrap();
        Network { metered, bus }
    }

    /// Whether every byte costs money, as far as anybody can tell.
    pub fn costs(&self, money: bool) {
        self.metered
            .store(if money { 3 } else { 4 }, Ordering::Relaxed);
    }

    /// Tells everybody that there is a way to the internet.
    pub async fn connected(&self) {
        let told = self.bus.emit_signal(
            None::<&str>,
            Self::PLACE,
            Self::NAME,
            "StateChanged",
            &70_u32,
        );
        told.await.unwrap();
    }
}

/// The confirmation prompt, with an owner who has made up their mind.
#[derive(Clone)]
pub struct Prompt {
    pub answer: Arc<Mutex<&'static str>>,
    pub asked: Arc<Mutex<Vec<Ask>>>,
}

impl Prompt {
    fn new(answer: &'static str) -> Prompt {
        Prompt {
            answer: Arc::new(Mutex::new(answer)),
            asked: Arc::default(),
        }
    }

    pub async fn on(computer: &Computer, answer: &'static str) -> (Prompt, zbus::Connection) {
        let prompt = Prompt::new(answer);
        let connection = computer.other().await;
        prompt.serve(&connection).await;
        (prompt, connection)
    }

    /// Takes the place of the one before.
    async fn serve(&self, connection: &zbus::Connection) {
        use zbus::fdo::RequestNameFlags;
        let name = doma_bus::CONFIRM;
        let server = connection.object_server();
        server.at(name.path, self.clone()).await.unwrap();
        let flags = RequestNameFlags::ALLOW_REPLACEMENT | RequestNameFlags::REPLACE_EXISTING;
        let name = connection.request_name_with_flags(name.bus, flags);
        name.await.unwrap();
    }

    pub fn asked(&self) -> Vec<Ask> {
        self.asked.lock().unwrap().clone()
    }
}

#[zbus::interface(name = "os.doma.Confirm1")]
impl Prompt {
    async fn ask(&self, ask: String) -> String {
        let ask = serde_json::from_str(&ask).unwrap();
        self.asked.lock().unwrap().push(ask);
        (*self.answer.lock().unwrap()).to_owned()
    }
}

/// Returns as soon as something is true on the disk, and a little later in later rounds, so that a kill hits another step
/// each time. The service tells nobody about these moments, so this has to look.
pub fn kill_when(what: impl Fn() -> bool, round: u64) {
    let until = std::time::Instant::now() + DEADLINE;
    while !what() {
        assert!(std::time::Instant::now() < until, "it never happened");
        std::thread::sleep(Duration::from_micros(50));
    }
    std::thread::sleep(Duration::from_micros(round * 700));
}

/// The part of a snapshot's name that says which desktop it is. The rest is about the files that came along.
pub fn id(snapshot: &str) -> &str {
    snapshot.split('+').next().unwrap()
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

pub async fn connect(address: &str) -> zbus::Connection {
    let builder = zbus::connection::Builder::address(address);
    builder.build().await.unwrap()
}

/// A bus with nobody on it, and which can't start anybody.
fn start_bus(root: &Path) -> Bus {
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
    let file = root.join("bus.conf");
    fs::write(&file, config).unwrap();
    Bus::start(&file, |_| {})
}
