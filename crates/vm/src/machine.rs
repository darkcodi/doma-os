//! The command that runs the machine: crosvm in a sandbox that has nothing but what the machine is made of.
//!
//! Two walls stand around the app. The first one is the machine with a kernel of its own. If the app gets out of that, it is in
//! crosvm, and that runs in a sandbox of bubblewrap: without the owner's files, without a network, without other programs, and
//! without the desktop's own socket. **Nothing of the owner may ever be added here.**

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::io;
use std::os::fd::RawFd;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::{Guest, SHARED};

/// Where the sandbox has what the machine may read.
const INSIDE: &str = "/shared";
const KERNEL: &str = "/kernel";
const PARCEL: &str = "/parcel";
/// In a folder of its own, because crosvm gives its graphics device the folder around it.
const DOOR: &str = "/door/wayland";

/// How the kernel starts quickly and with little memory. Nothing is attached that has to be looked for, its timers are known to be
/// good, a machine with one app needs no large tables, and no device in it needs a copy of what it reads.
const QUICKLY: &str = "tsc=reliable no_timer_check cryptomgr.notests random.trust_cpu=on drm_kms_helper.fbdev_emulation=0 swiotlb=noforce thash_entries=1024 uhash_entries=256 dhash_entries=8192 ihash_entries=8192 reboot=k panic=-1";

#[derive(Debug)]
pub struct Machine<'a> {
    pub guest: &'a Guest,
    /// More of the Nix store that the machine may read: the tree with everything it needs.
    pub store: &'a [PathBuf],
    /// The folder of the app, which the machine has as `/app`.
    pub app: Option<&'a Path>,
    /// The `usr` of the usual Linux and that of a package, which is put above it.
    pub usr: Option<(&'a Path, &'a Path)>,
    /// What the kernel starts with, see [`crate::Parcel`].
    pub parcel: &'a Path,
    /// The socket for the windows. It has to be one of a security context, so that the desktop knows whose windows these are.
    pub wayland: &'a Path,
    /// In MiB. The computer only gives what the machine really uses.
    pub memory: u64,
    pub processors: usize,
    /// The other end of the cable. Without it, the machine has no network at all.
    pub network: Option<RawFd>,
    /// The kernel says on a serial port what it does. Takes a second longer.
    pub kernel_talks: bool,
    /// More words for the kernel, for measurements.
    pub params: &'a str,
}

impl Machine<'_> {
    pub fn command(&self) -> io::Result<Command> {
        let mut command = Command::new(&self.guest.bwrap);
        command.args(self.sandbox()?);
        command
            .arg("--")
            .arg(&self.guest.crosvm)
            .args(self.crosvm());
        command.env_clear();
        Ok(command)
    }

    fn sandbox(&self) -> io::Result<Vec<OsString>> {
        let mut all = Arguments::default();
        all.add([
            "--unshare-user",
            "--unshare-pid",
            "--unshare-ipc",
            "--unshare-uts",
            "--unshare-cgroup-try",
        ]);
        // With a network, it is in a namespace already that has nothing but the cable.
        if self.network.is_none() {
            all.add(["--unshare-net"]);
        }
        all.add(["--die-with-parent", "--new-session", "--cap-drop", "ALL"]);
        all.add([
            "--hostname",
            "vm",
            "--proc",
            "/proc",
            "--dev",
            "/dev",
            "--tmpfs",
            "/tmp",
            "--dir",
            "/empty",
        ]);
        // Its sandboxes for the devices want these to be there. What is in them only matters with a graphics card.
        all.add([
            "--dir",
            "/sys/dev/char",
            "--dir",
            "/sys/devices",
            "--dir",
            "/dev/dri",
        ]);
        all.add(["--dev-bind", "/dev/kvm", "/dev/kvm"]);
        for path in Guest::list(&self.guest.outside)? {
            all.read(&path, &path);
        }
        // Without this, only the first user in the machine could look into them.
        for folder in [INSIDE, "/shared/nix", "/shared/nix/store"] {
            all.add(["--perms", "0755", "--dir", folder]);
        }
        let below = |path: &Path| Path::new(INSIDE).join(path.strip_prefix("/").unwrap_or(path));
        let inside = Guest::list(&self.guest.closure)?;
        let inside: BTreeSet<&PathBuf> = inside.iter().chain(self.store).collect();
        for path in inside {
            all.read(path, &below(path));
        }
        if let Some(app) = self.app {
            all.read(app, &below(Path::new("/app")));
        }
        if let Some((usual, own)) = self.usr {
            all.add([OsStr::new("--overlay-src"), usual.as_os_str()]);
            all.add([OsStr::new("--overlay-src"), own.as_os_str()]);
            all.add([
                OsStr::new("--ro-overlay"),
                below(Path::new("/usr")).as_os_str(),
            ]);
        }
        all.read(&self.guest.kernel, Path::new(KERNEL));
        all.read(self.parcel, Path::new(PARCEL));
        all.add([
            OsStr::new("--bind"),
            self.wayland.as_os_str(),
            OsStr::new(DOOR),
        ]);
        all.add(["--remount-ro", "/", "--chdir", "/"]);
        Ok(all.0)
    }

    fn crosvm(&self) -> Vec<OsString> {
        let mut all = Arguments::default();
        all.add([
            "--no-syslog",
            "--log-level",
            // These parts only complain that nobody shows a whole screen of the machine, which nobody wants.
            "warn,gpu_display=off,devices::virtio::gpu=off,devices::virtio::virtio_pci_device=off",
            "run",
            "--pivot-root",
            "/empty",
        ]);
        all.add(["--no-usb", "--no-rtc", "--no-balloon"]);
        all.add(["--cpus", &self.processors.to_string()]);
        all.add(["--mem", &format!("size={}", self.memory)]);
        all.add(["--serial", "type=stdout,hardware=virtio-console,num=1"]);
        // Nothing changes while the machine runs, so it may remember everything it has read.
        let shared = format!("{INSIDE}:{SHARED}:type=fs:cache=always:timeout=3600:posix_acl=false");
        all.add(["--shared-dir", &shared]);
        all.add(["--gpu", "backend=2d,context-types=cross-domain"]);
        all.add(["--wayland-sock", DOOR]);
        if let Some(cable) = self.network {
            all.add(["--net", &format!("tap-fd={cable}")]);
        }
        if self.kernel_talks {
            all.add(["--serial", "type=stdout,hardware=serial,num=1,console"]);
            all.add(["--params", "ignore_loglevel"]);
        } else {
            all.add(["--params", "quiet 8250.nr_uarts=0"]);
        }
        all.add([
            "--initrd",
            PARCEL,
            "--params",
            QUICKLY,
            "--params",
            self.params,
            KERNEL,
        ]);
        all.0
    }
}

#[derive(Default)]
struct Arguments(Vec<OsString>);

impl Arguments {
    fn add<const N: usize, W: AsRef<OsStr>>(&mut self, words: [W; N]) {
        self.0.extend(words.map(|word| word.as_ref().to_owned()));
    }

    fn read(&mut self, from: &Path, to: &Path) {
        self.add([OsStr::new("--ro-bind"), from.as_os_str(), to.as_os_str()]);
    }
}

/// How much memory the machine may use, in MiB, on a computer with this much in all and this much left. `None` if that isn't enough.
pub fn memory(all: u64, left: u64) -> Option<u64> {
    const LEAST: u64 = 1024;
    let most = (all / 2).min(4096);
    let fits = most.min(left.saturating_sub(512));
    (fits >= LEAST).then_some(fits)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guest(folder: &Path) -> Guest {
        let list = |name: &str, paths: &str| {
            let path = folder.join(name);
            std::fs::write(&path, paths).unwrap();
            path
        };
        Guest {
            crosvm: "/nix/store/a-crosvm/bin/crosvm".into(),
            bwrap: "/nix/store/b-bwrap/bin/bwrap".into(),
            kernel: "/nix/store/k-kernel/vmlinux".into(),
            modules: vec![],
            network_modules: vec![],
            proxy: "/nix/store/p-proxy/bin/proxy".into(),
            xwayland: "/nix/store/x-xwayland/bin/Xwayland".into(),
            env: Default::default(),
            links: Default::default(),
            closure: list("inside", "/nix/store/p-proxy\n"),
            outside: list("outside", "/nix/store/a-crosvm\n"),
        }
    }

    fn words(network: Option<RawFd>) -> Vec<String> {
        let folder = tempfile::tempdir().unwrap();
        let machine = Machine {
            guest: &guest(folder.path()),
            store: &["/nix/store/t-tree".into(), "/nix/store/p-proxy".into()],
            usr: Some((
                Path::new("/nix/store/t-tree/usr"),
                Path::new("/tmp/app/usr"),
            )),
            app: Some(Path::new("/tmp/app")),
            parcel: Path::new("/tmp/parcel"),
            wayland: Path::new("/tmp/socket"),
            memory: 2048,
            processors: 2,
            network,
            kernel_talks: false,
            params: "",
        };
        let command = machine.command().unwrap();
        command
            .get_args()
            .map(|word| word.to_string_lossy().into_owned())
            .collect()
    }

    fn has(words: &[String], wanted: &[&str]) -> bool {
        words.windows(wanted.len()).any(|there| there == wanted)
    }

    #[test]
    fn the_machine_reads_only_what_it_is_made_of_and_the_app() {
        let words = words(None);
        assert!(has(
            &words,
            &["--ro-bind", "/nix/store/t-tree", "/shared/nix/store/t-tree"]
        ));
        assert!(has(&words, &["--ro-bind", "/tmp/app", "/shared/app"]));
        assert!(has(
            &words,
            &["--ro-bind", "/nix/store/a-crosvm", "/nix/store/a-crosvm"]
        ));
        // The program that runs it isn't for the machine itself.
        assert!(!words.contains(&"/shared/nix/store/a-crosvm".to_owned()));
        let writable: Vec<_> = words.windows(3).filter(|w| w[0] == "--bind").collect();
        assert_eq!(writable, [["--bind", "/tmp/socket", "/door/wayland"]]);
        let devices: Vec<_> = words
            .windows(3)
            .filter(|w| w[0].starts_with("--dev-bind"))
            .collect();
        assert_eq!(devices, [["--dev-bind", "/dev/kvm", "/dev/kvm"]]);
    }

    #[test]
    fn a_package_lies_above_the_usual_linux() {
        let words = words(None);
        let (usual, own) = ("/nix/store/t-tree/usr", "/tmp/app/usr");
        let wanted = [
            "--overlay-src",
            usual,
            "--overlay-src",
            own,
            "--ro-overlay",
            "/shared/usr",
        ];
        assert!(has(&words, &wanted));
        let twice = words
            .iter()
            .filter(|word| *word == "/shared/nix/store/p-proxy")
            .count();
        assert_eq!(twice, 1);
    }

    #[test]
    fn nothing_of_the_owner_is_ever_in_it() {
        for words in [words(None), words(Some(9))] {
            for part in [
                "/home",
                "/root",
                "/run/",
                "/persistent",
                "/etc",
                "bus",
                "pipewire",
            ] {
                assert!(
                    !words.iter().any(|word| word.contains(part)),
                    "{part} in {words:?}"
                );
            }
            for wall in ["--unshare-user", "--unshare-pid", "--unshare-ipc"] {
                assert!(words.contains(&wall.to_owned()));
            }
            // The whole store says which programs somebody has.
            assert!(!has(&words, &["--ro-bind", "/nix/store"]));
        }
    }

    #[test]
    fn the_environment_of_the_desktop_stays_outside() {
        let folder = tempfile::tempdir().unwrap();
        let guest = guest(folder.path());
        let machine = Machine {
            guest: &guest,
            store: &[],
            usr: None,
            app: None,
            parcel: Path::new("/tmp/parcel"),
            wayland: Path::new("/tmp/socket"),
            memory: 2048,
            processors: 2,
            network: None,
            kernel_talks: false,
            params: "",
        };
        assert_eq!(machine.command().unwrap().get_envs().count(), 0);
    }

    #[test]
    fn there_is_no_network_unless_somebody_wants_one() {
        assert!(!words(None).contains(&"--net".to_owned()));
        assert!(words(None).contains(&"--unshare-net".to_owned()));
        assert!(has(&words(Some(9)), &["--net", "tap-fd=9"]));
    }

    #[test]
    fn a_small_computer_gives_less_and_a_full_one_nothing() {
        assert_eq!(memory(64_000, 50_000), Some(4096));
        assert_eq!(memory(8000, 6000), Some(4000));
        assert_eq!(memory(8000, 2000), Some(1488));
        assert_eq!(memory(8000, 1200), None);
        assert_eq!(memory(1500, 1400), None);
    }
}
