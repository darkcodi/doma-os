//! A whole computer in one folder: a clean root, persistent storage, previous roots, and somebody named Amber.
//!
//! Where the system allows it, every test runs as root in a user and mount namespace of its own, with real mounts, other
//! people's files and, on Btrfs, real subvolumes. Elsewhere a stand-in remembers what would be mounted.
#![allow(dead_code)]

use doma_folder_helper::disk;
use doma_folder_helper::error::{Error, Result};
use doma_folder_helper::job::{Cancel, NoSteps, Quiet, Step, Steps};
use doma_folder_helper::mounter::{Kernel, Mounter};
use doma_folder_helper::path::HomePath;
use doma_folder_helper::people::Person;
use doma_folder_helper::roots::Clock;
use doma_folder_helper::{Helper, Places};
use jiff::Timestamp;
use rustix::fd::{AsFd, BorrowedFd, OwnedFd};
use rustix::io;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

const WORLD: &str = "DOMA_TEST_WORLD";
const REAL: &str = "DOMA_TEST_REAL";

/// Whether this system lets a normal user make namespaces with more than one user ID in them.
fn namespaces_work() -> bool {
    static WORKS: OnceLock<bool> = OnceLock::new();
    *WORKS.get_or_init(|| {
        // `DOMA_TEST_FAKE_MOUNTS=1` shows what the tests do on a system without namespaces.
        let works = std::env::var_os("DOMA_TEST_FAKE_MOUNTS").is_none()
            && unshare(&["true"]).status().is_ok_and(|s| s.success());
        if !works {
            eprintln!("No user namespaces here, so these tests run without real mounts.");
        }
        works
    })
}

fn unshare(command: &[&str]) -> Command {
    let mut c = Command::new("unshare");
    c.args(["--map-root-user", "--map-auto", "--mount"]);
    // Programs outside see this test's files too, and must not count as programs that use them.
    c.args(["--propagation", "private", "--pid", "--fork"]);
    c.args(["--kill-child", "--mount-proc", "--"]);
    c.args(command);
    c
}

/// Runs a test in a world of its own. `name` is the name of the test function, because the test starts itself again in
/// a namespace.
pub fn world(name: &str, test: impl FnOnce(&World)) {
    if let Some(base) = std::env::var_os(WORLD) {
        let world = World::open(Path::new(&base), std::env::var_os(REAL).is_some());
        test(&world);
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let exe = std::env::current_exe().unwrap();
    let arguments = ["--exact", name, "--nocapture", "--test-threads=1"];
    World::create(dir.path());
    // Without namespaces too, every test has a process of its own. The helper looks for open files in all others.
    if !namespaces_work() {
        let status = Command::new(exe)
            .args(arguments)
            .env(WORLD, dir.path())
            .status();
        assert!(status.unwrap().success(), "see above");
        return;
    }
    let status = unshare(&[&[exe.to_str().unwrap()], &arguments[..]].concat())
        .env(WORLD, dir.path())
        .env(REAL, "1")
        .status()
        .unwrap();
    // The files belong to people who exist only in there.
    let all = format!("rm -rf {}/*", dir.path().display());
    unshare(&["sh", "-c", &all]).status().unwrap();
    assert!(status.success(), "see above");
}

pub struct World {
    pub base: PathBuf,
    /// Real mounts, as root.
    pub real: bool,
    pub mounter: Arc<dyn Mounter>,
    fake: Option<Arc<Fake>>,
    pub clock: Arc<TestClock>,
    pub person: Person,
}

/// Device and inode.
type Key = ((u32, u32), u64);

/// Remembers mounts instead of making them.
#[derive(Default)]
pub struct Fake {
    shown: Mutex<HashMap<Key, OwnedFd>>,
    pub refuse: Mutex<bool>,
}

fn key(fd: impl AsFd) -> io::Result<Key> {
    disk::stat_open(fd).map(|s| (s.device, s.inode))
}

impl Mounter for Fake {
    fn mount(&self, copy: BorrowedFd<'_>, place: BorrowedFd<'_>) -> io::Result<OwnedFd> {
        if *self.refuse.lock().unwrap() {
            return Err(io::Errno::PERM);
        }
        let again = copy.try_clone_to_owned().unwrap();
        self.shown.lock().unwrap().insert(key(place)?, again);
        Ok(place.try_clone_to_owned().unwrap())
    }
    fn unmount(&self, mounted: OwnedFd) -> io::Result<()> {
        self.shown.lock().unwrap().remove(&key(mounted)?);
        Ok(())
    }
    fn seen(&self, place: OwnedFd) -> io::Result<OwnedFd> {
        Ok(match self.shown.lock().unwrap().get(&key(&place)?) {
            Some(copy) => copy.try_clone().unwrap(),
            None => place,
        })
    }
}

/// The time is what the test says. It is in a file, so that a second process has the same one.
pub struct TestClock {
    file: PathBuf,
}

impl TestClock {
    fn read(&self) -> (u32, Timestamp, Timestamp) {
        let text = fs::read_to_string(&self.file).unwrap();
        let mut parts = text.split(' ');
        let mut next = || parts.next().unwrap().to_string();
        (
            next().parse().unwrap(),
            next().parse().unwrap(),
            next().parse().unwrap(),
        )
    }
    fn write(&self, boot: u32, now: Timestamp, booted: Timestamp) {
        fs::write(&self.file, format!("{boot} {now} {booted}")).unwrap();
    }
    /// Another boot, although nothing replaces the root.
    pub fn restart(&self) {
        let (boot, now, _) = self.read();
        let now = now + Duration::from_secs(60);
        self.write(boot + 1, now, now);
    }
    pub fn pass(&self, time: Duration) {
        let (boot, now, booted) = self.read();
        self.write(boot, now + time, booted);
    }
}

impl Clock for TestClock {
    fn now(&self) -> Timestamp {
        self.read().1
    }
    fn uptime(&self) -> Duration {
        let (_, now, booted) = self.read();
        Duration::try_from(now.duration_since(booted)).unwrap()
    }
    fn boot(&self) -> String {
        format!("boot-{}", self.read().0)
    }
}

/// `~/Sample` as a path in the program.
pub fn path(text: &str) -> HomePath {
    HomePath::parse(text).unwrap()
}

impl World {
    /// Makes the parts of the disk. Subvolumes can be made without rights, but not in every kind of sandbox.
    fn create(base: &Path) {
        for part in ["root", "persistent"] {
            subvolume(&base.join(part));
        }
        fs::create_dir(base.join("old-roots")).unwrap();
        fs::set_permissions(base, fs::Permissions::from_mode(0o755)).unwrap();
    }

    pub fn open(base: &Path, real: bool) -> World {
        let base = fs::canonicalize(base).unwrap();
        disk::raise_open_files();
        let fake = (!real).then(Arc::<Fake>::default);
        let clock = Arc::new(TestClock {
            file: base.join("clock"),
        });
        let (uid, gid) = match real {
            true => (1000, 100),
            false => (
                rustix::process::geteuid().as_raw(),
                rustix::process::getegid().as_raw(),
            ),
        };
        let world = World {
            real,
            mounter: match &fake {
                Some(fake) => fake.clone(),
                None => Arc::new(Kernel),
            },
            fake,
            person: Person {
                name: "amber".into(),
                uid,
                gid,
                home: "home/amber".into(),
            },
            clock,
            base,
        };
        if !world.clock.file.exists() {
            let start = "2026-12-24T12:00:00Z".parse().unwrap();
            world.clock.write(1, start, start);
            world.furnish();
        }
        world
    }

    /// What NixOS puts on an empty root before the helper runs.
    fn furnish(&self) {
        let root = self.root();
        fs::create_dir_all(root.join("etc")).unwrap();
        let Person { uid, gid, .. } = self.person;
        let passwd = format!(
            "root:x:0:0::/root:/bin/sh\namber:x:{uid}:{gid}:Amber:/home/amber:/bin/sh\nnoor:x:1001:100::/home/noor:/bin/sh\n"
        );
        fs::write(root.join("etc/passwd"), passwd).unwrap();
        fs::create_dir_all(root.join("home/amber")).unwrap();
        self.give(&root.join("home/amber"));
    }

    /// Starts all over with an empty disk. `in_memory` leaves Btrfs out of it: files are then copied byte by byte.
    pub fn renew(&self, in_memory: bool) {
        self.power_cut();
        for entry in fs::read_dir(&self.base).unwrap() {
            let entry = entry.unwrap().path();
            if entry.is_dir() {
                fs::remove_dir_all(entry).unwrap();
            } else {
                fs::remove_file(entry).unwrap();
            }
        }
        if in_memory && self.real {
            let mounted = Command::new("mount")
                .args(["-t", "tmpfs", "-o", "mode=755", "none"])
                .arg(&self.base)
                .status();
            assert!(mounted.unwrap().success());
        }
        World::create(&self.base);
        let start = "2026-12-24T12:00:00Z".parse().unwrap();
        self.clock.write(1, start, start);
        self.furnish();
    }

    pub fn root(&self) -> PathBuf {
        self.base.join("root")
    }

    pub fn places(&self) -> Places {
        Places {
            root: self.root(),
            persistent: self.base.join("persistent"),
            old_roots: self.base.join("old-roots"),
        }
    }

    pub fn helper(&self) -> Helper {
        self.helper_with(Arc::new(NoSteps))
    }

    pub fn helper_with(&self, steps: Arc<dyn Steps>) -> Helper {
        Helper::new(
            self.places(),
            self.mounter.clone(),
            steps,
            self.clock.clone(),
        )
    }

    /// Makes something Amber's.
    pub fn give(&self, path: &Path) {
        std::os::unix::fs::lchown(path, Some(self.person.uid), Some(self.person.gid)).unwrap();
    }

    /// Where programs find `~/…` right now.
    pub fn at(&self, text: &str) -> PathBuf {
        let relative = text.strip_prefix("~/").unwrap();
        let mut place = self.root().join("home/amber");
        let Some(fake) = &self.fake else {
            return place.join(relative);
        };
        let shown = fake.shown.lock().unwrap();
        for part in std::iter::once("").chain(relative.split('/')) {
            if !part.is_empty() {
                place.push(part);
            }
            let key = disk::open_own(&place).and_then(key);
            if let Ok(copy) = key.map(|key| shown.get(&key))
                && let Some(copy) = copy
            {
                use rustix::fd::AsRawFd;
                let link = format!("/proc/self/fd/{}", copy.as_raw_fd());
                place = fs::read_link(link).unwrap();
            }
        }
        place
    }

    /// Writes a file as Amber would. Folders on the way are hers too.
    pub fn put(&self, text: &str, content: impl AsRef<[u8]>) {
        self.folder(text.rsplit_once('/').unwrap().0);
        let place = self.at(text);
        fs::write(&place, content).unwrap();
        self.give(&place);
    }

    pub fn folder(&self, text: &str) {
        let Some(relative) = text.strip_prefix("~/").filter(|r| !r.is_empty()) else {
            return;
        };
        let mut so_far = String::from("~");
        for part in relative.split('/') {
            so_far = format!("{so_far}/{part}");
            let place = self.at(&so_far);
            if !place.exists() {
                fs::create_dir(&place).unwrap();
                self.give(&place);
            }
        }
    }

    pub fn read(&self, text: &str) -> String {
        fs::read_to_string(self.at(text)).unwrap_or_else(|e| panic!("{text}: {e}"))
    }

    pub fn exists(&self, text: &str) -> bool {
        self.at(text).symlink_metadata().is_ok()
    }

    pub fn keep(&self, text: &str) -> Result<()> {
        self.keep_with(&self.helper(), text)
    }

    pub fn keep_with(&self, helper: &Helper, text: &str) -> Result<()> {
        let cancel = Arc::new(Cancel::new().unwrap());
        helper.keep(&self.person, &path(text), &Quiet, &cancel)
    }

    pub fn set_list(&self, paths: &[&str]) -> Result<()> {
        let paths: Vec<_> = paths.iter().map(|p| path(p)).collect();
        let cancel = Arc::new(Cancel::new().unwrap());
        self.helper()
            .set_list(&self.person, &paths, &Quiet, &cancel)
    }

    /// The folders with a rule.
    pub fn list(&self) -> Vec<String> {
        let list = self.helper().list(&self.person).unwrap();
        list.folders.iter().map(ToString::to_string).collect()
    }

    /// Cuts the power: no program goes on, nothing stays mounted.
    pub fn power_cut(&self) {
        if let Some(fake) = &self.fake {
            fake.shown.lock().unwrap().clear();
            return;
        }
        for mount in self.mounts() {
            rustix::mount::unmount(&mount, rustix::mount::UnmountFlags::DETACH).unwrap();
        }
    }

    /// Everything that is mounted below the root, the last one first.
    pub fn mounts(&self) -> Vec<PathBuf> {
        let list = fs::read_to_string("/proc/self/mountinfo").unwrap();
        let root = self.root();
        let mut mounts: Vec<PathBuf> = list
            .lines()
            .map(|line| line.split(' ').nth(4).unwrap().replace("\\040", " ").into())
            .filter(|place: &PathBuf| place.starts_with(&root) && *place != root)
            .collect();
        mounts.reverse();
        mounts
    }

    /// Starts the computer again: the root before becomes a previous one, and an empty one takes its place.
    pub fn start(&self) {
        let (boot, now, _) = self.clock.read();
        let now = now + Duration::from_secs(60);
        let name = now.to_string().replace(':', "-");
        fs::rename(self.root(), self.base.join("old-roots").join(name)).unwrap();
        subvolume(&self.root());
        self.clock.write(boot + 1, now, now);
        self.furnish();
    }

    /// Restarts the computer and runs what comes before sign-in. Everything has to work.
    pub fn reboot(&self) {
        let problems = self.reboot_with(&self.helper());
        assert!(problems.is_empty(), "{problems:?}");
    }

    pub fn reboot_with(&self, helper: &Helper) -> Vec<Error> {
        self.power_cut();
        self.start();
        helper.boot()
    }

    /// Starts the computer like [`World::start`], with this time on its clock.
    pub fn start_at(&self, time: &str) {
        self.power_cut();
        let (boot, ..) = self.clock.read();
        let name = time.replace(':', "-");
        fs::rename(self.root(), self.base.join("old-roots").join(name)).unwrap();
        subvolume(&self.root());
        let now = time.parse().unwrap();
        self.clock.write(boot + 1, now, now);
        self.furnish();
    }

    /// The newest previous root.
    pub fn previous(&self) -> PathBuf {
        let mut all: Vec<_> = fs::read_dir(self.base.join("old-roots"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        all.sort();
        all.pop().expect("a previous root")
    }

    /// No notes, no copies and no half-written files are left.
    pub fn assert_tidy(&self) {
        let own = [
            self.base.join("persistent/doma/moves"),
            self.root().join("var/lib/doma-folder-helper"),
        ];
        for folder in own {
            let Ok(entries) = fs::read_dir(&folder) else {
                continue;
            };
            for entry in entries {
                let name = entry.unwrap().file_name();
                assert_eq!(name, "root.json", "left in {}", folder.display());
            }
        }
    }

    /// Runs a named test of this program in a process of its own, for one that has to be killed. It shares the mounts.
    pub fn child(&self, test: &str, variables: &[(&str, String)]) -> std::process::ExitStatus {
        let exe = std::env::current_exe().unwrap();
        let output = Command::new(exe)
            .args(["--exact", test, "--nocapture", "--test-threads=1"])
            .env(WORLD, &self.base)
            .envs(variables.iter().map(|(k, v)| (*k, v.as_str())))
            .output()
            .unwrap();
        if !output.status.success() && !is_killed(output.status) {
            panic!("{}", String::from_utf8_lossy(&output.stderr));
        }
        output.status
    }
}

pub fn is_killed(status: std::process::ExitStatus) -> bool {
    use std::os::unix::process::ExitStatusExt;
    status.signal() == Some(9)
}

/// Reports an error at every time it comes to this step.
pub struct FailAt(pub Step);

impl Steps for FailAt {
    fn at(&self, step: Step) -> io::Result<()> {
        match step == self.0 {
            true => Err(io::Errno::NOSPC),
            false => Ok(()),
        }
    }
}

/// A Btrfs subvolume, or a folder where there is no Btrfs.
fn subvolume(path: &Path) {
    let made = Command::new("btrfs")
        .args(["subvolume", "create"])
        .arg(path)
        .output()
        .is_ok_and(|o| o.status.success());
    if !made {
        fs::create_dir(path).unwrap();
    }
}

/// What a person can tell about a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub content: Vec<u8>,
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
    pub modified: (i64, i64),
}

/// Everything in a folder, by path.
pub fn tree(folder: &Path) -> BTreeMap<String, Seen> {
    fn walk(folder: &Path, at: &str, tree: &mut BTreeMap<String, Seen>) {
        let mut names: Vec<_> = fs::read_dir(folder)
            .unwrap_or_else(|e| panic!("{}: {e}", folder.display()))
            .map(|e| e.unwrap().file_name())
            .collect();
        names.sort();
        for name in names {
            let place = folder.join(&name);
            let at = format!("{at}/{}", name.to_string_lossy());
            let meta = place.symlink_metadata().unwrap();
            let content = if meta.is_symlink() {
                use std::os::unix::ffi::OsStringExt;
                fs::read_link(&place).unwrap().into_os_string().into_vec()
            } else if meta.is_file() {
                fs::read(&place).unwrap()
            } else {
                Vec::new()
            };
            tree.insert(
                at.clone(),
                Seen {
                    content,
                    mode: meta.mode(),
                    uid: meta.uid(),
                    gid: meta.gid(),
                    modified: (meta.mtime(), meta.mtime_nsec()),
                },
            );
            if meta.is_dir() {
                walk(&place, &at, tree);
            }
        }
    }
    let mut all = BTreeMap::new();
    walk(folder, "", &mut all);
    all
}
