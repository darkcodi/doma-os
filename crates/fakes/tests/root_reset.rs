//! `nix/modules/root-reset.sh`: how a start puts an empty root in the place of the one before. The disk is a folder, and its
//! subvolumes are folders, too. No file of the owner may get lost whatever happens in between, so the power fails here at every
//! single step, and once more at every step of the start that repairs that.
//!
//! `vm-root-reset` cuts the power on a real disk, at the worst of these steps.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

/// Every program that changes the disk counts as a step. At step `$CUT`, the power fails before it does anything. A subvolume
/// is erased with `rmdir`, because only an empty root may ever go. With `$FULL`, there is no room for a new one.
const STEP: &str = r#"#!/usr/bin/env bash
name=$(basename "$0")
now=$(($(cat "$HERE/steps") + 1)); echo "$now" > "$HERE/steps"
[ "$now" != "${CUT:-}" ] || kill -KILL 0
PATH=$REAL
to=${*: -1}
case "$name $*" in
  "btrfs --quiet subvolume create "*) [ -z "${FULL:-}" ] && mkdir "$to" ;;
  "btrfs --quiet subvolume delete "*) rmdir "$to" ;;
  "btrfs filesystem sync "*) ;;
  fallocate*) echo room > "$to" ;;
  mkdir* | mv* | rm*) "$name" "$@" ;;
  *) echo "odd: $name $*" >&2; exit 9 ;;
esac
"#;

/// In blocks of 4 KiB.
const STAT: &str = r#"#!/usr/bin/env bash
[ "$1 $2 $3" = "--file-system --format %a %S" ] || exit 9
echo $((FREE * 256)) 4096
"#;

/// The same every time, as with an empty battery.
const NOW: &str = "2026-12-31T10-00-00Z";

struct Disk(TempDir);

impl Disk {
    /// As a computer leaves it: a root that was in use, and one from before with this very time in its name.
    fn new() -> Disk {
        let disk = Disk(tempfile::tempdir().unwrap());
        let write = |path: &str, text: &str| {
            let path = disk.at(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, text).unwrap();
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        };
        write("disk/root/home/amber/letter", "now");
        write(&format!("disk/old-roots/{NOW}/home/amber/letter"), "before");
        write("disk/persistent/home/amber/Sample/file", "kept");
        write("disk/nix/store/system", "a system");
        for name in ["btrfs", "fallocate", "mkdir", "mv", "rm"] {
            write(&format!("bin/{name}"), STEP);
        }
        // The disk is there already, and stays.
        for name in ["mount", "umount", "rmdir"] {
            write(&format!("bin/{name}"), "#!/usr/bin/env bash\n");
        }
        write("bin/stat", STAT);
        write("bin/date", &format!("#!/usr/bin/env bash\necho {NOW}\n"));
        disk
    }

    fn at(&self, path: &str) -> PathBuf {
        self.0.path().join(path)
    }

    /// A start. `cut` is the step at which the power fails.
    fn start(&self, cut: Option<usize>, free: u32, full: bool) -> bool {
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../nix/modules/root-reset.sh");
        let text = fs::read_to_string(script).unwrap();
        // The only thing that is different.
        let place = "\ntop=/run/doma-root-reset\n";
        assert_eq!(text.matches(place).count(), 1);
        let here = format!("\ntop={}\n", self.at("disk").display());
        fs::write(self.at("reset"), text.replace(place, &here)).unwrap();
        fs::write(self.at("steps"), "0").unwrap();
        let own = std::env::var("PATH").unwrap();
        let mut command = Command::new("bash");
        command
            .arg(self.at("reset"))
            .arg("/dev/disk")
            .env("HERE", self.0.path())
            .env("REAL", &own)
            .env("PATH", format!("{}:{own}", self.at("bin").display()))
            .env("FREE", free.to_string())
            // The power fails for everything that the script has started, and for nothing else.
            .process_group(0);
        if let Some(cut) = cut {
            command.env("CUT", cut.to_string());
        }
        if full {
            command.env("FULL", "yes");
        }
        let done = command.output().unwrap();
        // A mistake in this test must not look like a power cut.
        let said = String::from_utf8_lossy(&done.stderr).into_owned();
        assert!(!said.contains("odd: "), "{said}");
        done.status.success()
    }

    /// The letters in all previous roots, in the order of their names. Empty roots have none.
    fn letters(&self) -> Vec<String> {
        let roots = fs::read_dir(self.at("disk/old-roots")).unwrap();
        let mut roots: Vec<PathBuf> = roots.map(|root| root.unwrap().path()).collect();
        roots.sort();
        let letter = |root: &PathBuf| fs::read_to_string(root.join("home/amber/letter")).ok();
        roots.iter().filter_map(letter).collect()
    }

    fn is_clean(&self, when: &str) {
        assert_eq!(self.letters(), ["before", "now"], "{when}");
        let root = fs::read_dir(self.at("disk/root")).unwrap();
        assert_eq!(root.count(), 0, "the root isn't empty, {when}");
        assert!(!self.at("disk/root.new").exists(), "{when}");
        let kept = fs::read_to_string(self.at("disk/persistent/home/amber/Sample/file"));
        assert_eq!(kept.unwrap(), "kept", "{when}");
        assert!(self.at("disk/nix/store/system").exists(), "{when}");
    }
}

const PLENTY: u32 = 5000;

#[test]
fn the_power_can_fail_at_every_step_and_again_while_that_is_repaired() {
    let disk = Disk::new();
    assert!(disk.start(None, PLENTY, false));
    disk.is_clean("without a power cut");
    let steps: usize = fs::read_to_string(disk.at("steps"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(steps > 6, "only {steps} steps");
    let cut_at = |first| {
        for second in 1.. {
            let disk = Disk::new();
            assert!(!disk.start(Some(first), PLENTY, false));
            let when = format!("cut before step {first}, and then before step {second}");
            let repaired = disk.start(Some(second), PLENTY, false);
            assert!(repaired || disk.start(None, PLENTY, false), "{when}");
            disk.is_clean(&when);
            if repaired {
                break;
            }
        }
    };
    std::thread::scope(|scope| {
        for first in 1..=steps {
            scope.spawn(move || cut_at(first));
        }
    });
}

#[test]
fn a_disk_that_is_full_starts_with_the_root_from_before() {
    let disk = Disk::new();
    assert!(disk.start(None, PLENTY, false));
    let reserve = disk.at("disk/persistent/doma/reserve");
    assert!(reserve.exists(), "nothing was set aside");
    fs::write(disk.at("disk/root/letter"), "made meanwhile").unwrap();
    // First it gives up what was set aside. If not even that helps, its owner can still make room.
    assert!(disk.start(None, 100, true));
    assert!(!reserve.exists());
    let letter = fs::read_to_string(disk.at("disk/root/letter"));
    assert_eq!(letter.unwrap(), "made meanwhile");
    assert_eq!(disk.letters(), ["before", "now"]);
    // Once there is room again, the next start is a clean one.
    assert!(disk.start(None, PLENTY, false));
    assert!(reserve.exists() && !disk.at("disk/root/letter").exists());

    // Without any root, nobody may believe that all is well.
    let disk = Disk::new();
    fs::rename(disk.at("disk/root"), disk.at("aside")).unwrap();
    assert!(!disk.start(None, 100, true));
}
