//! `nix/boot-menu/install.sh`: how the menu before the start gets onto the partition that a computer starts from, and away
//! from there. The partition is a folder, and the firmware with its list is a file. A computer has to start whatever
//! happens in between, so the power fails here at every single step.

use doma_activation_helper::change::Changer;
use doma_activation_helper::names::{self, Offers};
use doma_activation_helper::places::{Places, Units};
use doma_boot_menu::entries::{Entry, sort};
use doma_boot_menu::menu::Menu;
use doma_boot_menu::names::Notes;
use doma_boot_menu::trust::State;
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

/// Every program that changes something counts as a step. At step `$CUT`, the power fails: before it does anything, or for
/// `cp` in the middle. On a full partition, `cp` writes a part and then fails.
const STEP: &str = r#"#!/usr/bin/env bash
name=$(basename "$0")
step() {
  now=$(($(cat "$HERE/steps") + 1)); echo "$now" > "$HERE/steps"
  [ "$now" != "${CUT:-}" ] || cut=yes
}
real() { PATH=$REAL command "$name" "$@"; }
to=${*: -1}
case $to in "$HERE/work"*) real "$@"; exit ;; esac
step
case $name in
  cp)
    if [ -n "${cut:-}" ] || { [ -n "${FULL:-}" ] && [[ $to = *"$FULL"* ]]; }; then
      head --bytes=$(($(stat --format=%s "$1") / 2)) "$1" > "$to"
      [ -z "${cut:-}" ] || kill -KILL 0
      echo "cp: error writing '$to': No space left on device" >&2
      exit 1
    fi
    # Files that come while the script runs.
    if [ -d "$HERE/meanwhile" ]; then
      PATH=$REAL command mv "$HERE/meanwhile"/* "$HERE"
      PATH=$REAL command rmdir "$HERE/meanwhile"
    fi ;;
esac
[ -z "${cut:-}" ] || kill -KILL 0
real "$@"
"#;

/// The list is one line for the order and one for each entry, as efibootmgr prints them.
const EFIBOOTMGR: &str = r#"#!/usr/bin/env bash
set -euo pipefail
list=$HERE/firmware
[ $# -gt 0 ] || { cat "$list"; exit; }
now=$(($(cat "$HERE/steps") + 1)); echo "$now" > "$HERE/steps"
[ "$now" != "${CUT:-}" ] || kill -KILL 0
[ -z "${REFUSES:-}" ] || { echo "Could not prepare Boot variable: No space left on device" >&2; exit 5; }
case "$2" in
  --create-only)
    [ "$1 $3 $4 $5 $6 $7 $8 $9 ${10}" = '--quiet --label Doma --loader \EFI\doma\menu.efi --disk /dev/sda --part 1' ]
    printf 'Boot0007* Doma\tHD(1,GPT,%s,0x800,0x200000)/\\EFI\\doma\\menu.efi\n' "$(cat "$HERE/id")" >> "$list" ;;
  --bootorder) sed -i "s/^BootOrder: .*/BootOrder: $3/" "$list" ;;
  --delete-bootnum)
    [ "$3" = --bootnum ]
    order=$(sed -n 's/^BootOrder: //p' "$list" | tr , '\n' | { grep -v "^$4\$" || true; } | paste --serial --delimiters=,)
    sed -i -e "/^Boot$4/d" -e "s/^BootOrder: .*/BootOrder: $order/" "$list" ;;
  *) echo "odd: $*" >&2; exit 9 ;;
esac
"#;

const ID: &str = "1b2c3d4e-0000-4000-8000-00000000aaaa";

struct Computer {
    here: TempDir,
}

/// What is there: files of the partition by their path, and the list of the firmware.
type Files = BTreeMap<String, Vec<u8>>;

impl Computer {
    /// One with systemd-boot, and files and entries of others.
    fn new() -> Computer {
        let computer = Computer {
            here: tempfile::tempdir().unwrap(),
        };
        let write = |path: &str, text: &str| {
            let path = computer.at(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        for (path, text) in [
            ("boot/EFI/systemd/systemd-bootx64.efi", "systemd-boot"),
            ("boot/EFI/BOOT/BOOTX64.EFI", "systemd-boot"),
            ("boot/EFI/nixos/kernel.efi", "a kernel"),
            ("boot/EFI/doma.txt", "somebody else's"),
            ("boot/loader/entries/nixos-1.conf", "a version"),
            ("menu-1.efi", &"the first menu\n".repeat(500)),
            ("menu-2.efi", &"the second menu\n".repeat(700)),
            ("notes", "scale 150\nwait 1000\n"),
            ("versions", "version 1 2026-12-19 18:20 Harbor\n"),
            ("id", ID),
            ("work/x", ""),
        ] {
            write(path, text);
        }
        computer.firmware(
            &["0003", "0001", "0002"],
            &[("0001", "\\EFI\\systemd\\systemd-bootx64.efi", ID)],
        );
        let answers = |answer: &str| format!("#!/usr/bin/env bash\n{answer}\n");
        for name in ["cp", "mv", "rm", "rmdir", "mkdir", "sync"] {
            write(&format!("bin/{name}"), STEP);
        }
        write("bin/efibootmgr", EFIBOOTMGR);
        write("bin/findmnt", &answers("echo /dev/sda1"));
        write("bin/blkid", &answers("cat \"$HERE/id\""));
        // While Doma is being installed, nobody but the kernel knows anything about the disk.
        write("bin/lsblk", &answers("exit 1"));
        write("sys/devices/pci/sda/sda1/partition", "1");
        fs::create_dir_all(computer.at("sys/class/block")).unwrap();
        let link = computer.at("sys/class/block/sda1");
        std::os::unix::fs::symlink("../../devices/pci/sda/sda1", link).unwrap();
        for file in fs::read_dir(computer.at("bin")).unwrap() {
            let path = file.unwrap().path();
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
        }
        computer
    }

    fn at(&self, path: &str) -> PathBuf {
        self.here.path().join(path)
    }

    /// What the firmware has: a drive of its own, a network card, and these.
    fn firmware(&self, order: &[&str], entries: &[(&str, &str, &str)]) {
        let mut list = format!(
            "BootCurrent: 0001\nTimeout: 1 seconds\nBootOrder: {}\n",
            order.join(",")
        );
        for (number, path, id) in entries {
            list += &format!(
                "Boot{number}* Linux Boot Manager\tHD(1,GPT,{id},0x800,0x200000)/{path}\n"
            );
        }
        list += "Boot0002* UEFI: Network\tBBS(131,,0x0)\nBoot0003* USB HDD\tBBS(130,,0x0)\n";
        fs::write(self.at("firmware"), list).unwrap();
    }

    fn command(&self, arguments: &[&str]) -> Command {
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../nix/boot-menu/install.sh");
        let own = std::env::var("PATH").unwrap();
        fs::write(self.at("steps"), "0").unwrap();
        let mut command = Command::new("bash");
        // As `writeShellApplication` does it.
        command
            .args(["-o", "errexit", "-o", "nounset", "-o", "pipefail"])
            .arg(script)
            .args(arguments)
            .current_dir(self.here.path())
            .env("HERE", self.here.path())
            .env("REAL", &own)
            .env("PATH", format!("{}:{own}", self.at("bin").display()))
            .env("TMPDIR", self.at("work"))
            .env("DOMA_VERSIONS", self.at("versions"))
            .env("DOMA_SYS", self.at("sys"))
            // The power fails for everything that the script has started, and for nothing else.
            .process_group(0);
        command
    }

    fn arguments<'a>(&self, what: &'a str, menu: &'a str) -> Vec<&'a str> {
        match what {
            "install" => vec!["install", "boot", "notes", menu],
            "names" => vec!["names", "boot", "notes"],
            _ => vec!["remove", "boot"],
        }
    }

    fn run(&self, what: &str, menu: &str) {
        let done = self.command(&self.arguments(what, menu)).output().unwrap();
        assert!(
            done.status.success(),
            "{what}: {}",
            String::from_utf8_lossy(&done.stderr)
        );
    }

    /// Whether it has got to its end before the power failed.
    fn run_until(&self, step: usize, what: &str, menu: &str) -> bool {
        let mut command = self.command(&self.arguments(what, menu));
        let done = command.env("CUT", step.to_string()).output().unwrap();
        done.status.success()
    }

    fn files(&self) -> Files {
        fn add(folder: &Path, root: &Path, files: &mut Files) {
            for entry in fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    add(&path, root, files);
                } else {
                    let name = path.strip_prefix(root).unwrap().display().to_string();
                    files.insert(name, fs::read(&path).unwrap());
                }
            }
        }
        let mut files = Files::new();
        add(&self.at("boot"), &self.at("boot"), &mut files);
        files.insert(
            "the firmware".into(),
            fs::read(self.at("firmware")).unwrap(),
        );
        files
    }

    fn order(&self) -> Vec<String> {
        let list = fs::read_to_string(self.at("firmware")).unwrap();
        let order = list
            .lines()
            .find_map(|line| line.strip_prefix("BootOrder: "));
        order.unwrap().split(',').map(str::to_owned).collect()
    }

    /// Whatever has happened: the computer starts, and nothing of anybody else has changed.
    fn starts(&self, before: &Files, when: &str) {
        let now = self.files();
        for (name, content) in before.iter().filter(|(name, _)| is_of_others(name)) {
            assert_eq!(now.get(name), Some(content), "{name}, {when}");
        }
        for name in now.keys().filter(|name| is_of_others(name)) {
            assert!(before.contains_key(name), "{name} is new, {when}");
        }
        let order = self.order();
        let others: Vec<&String> = order.iter().filter(|number| *number != "0007").collect();
        assert_eq!(others, ["0003", "0001", "0002"], "{when}");
        if let Some(own) = order.iter().position(|number| number == "0007") {
            assert_eq!(
                order[own + 1],
                "0001",
                "systemd-boot comes right after it, {when}"
            );
            assert!(
                now.contains_key("EFI/doma/menu.efi"),
                "an entry that leads nowhere, {when}"
            );
        }
        // A file is the old one or the new one.
        let whole = |name: &str, all: &[Vec<u8>]| {
            if let Some(there) = now.get(name) {
                assert!(all.contains(there), "a part of {name}, {when}");
            }
        };
        let menus = ["menu-1.efi", "menu-2.efi"].map(|menu| fs::read(self.at(menu)).unwrap());
        whole("EFI/doma/menu.efi", &menus);
        if let Some(state) = now.get("EFI/doma/state") {
            assert_eq!(state.len(), 512, "{when}");
        }
        if let Some(names) = now.get("EFI/doma/menu.conf") {
            assert!(
                names.ends_with(b" Harbor\n") || names.ends_with(b" Terminal\n"),
                "{when}"
            );
        }
    }
}

fn is_of_others(name: &str) -> bool {
    !name.starts_with("EFI/doma/") && name != "the firmware"
}

#[test]
fn it_goes_right_before_systemd_boot_and_away_again() {
    let computer = Computer::new();
    let before = computer.files();
    computer.run("install", "menu-1.efi");
    computer.starts(&before, "installed");
    assert_eq!(computer.order(), ["0003", "0007", "0001", "0002"]);
    let after = computer.files();
    assert_eq!(
        after["EFI/doma/menu.efi"],
        fs::read(computer.at("menu-1.efi")).unwrap()
    );
    assert_eq!(
        String::from_utf8_lossy(&after["EFI/doma/menu.conf"]),
        "scale 150\nwait 1000\nversion 1 2026-12-19 18:20 Harbor\n"
    );

    // Every new version of the system does it again. What the menu has noted stays, and nothing is written.
    let noted = [b"stuck 1\n".as_slice(), &[b'\n'; 504]].concat();
    fs::write(computer.at("boot/EFI/doma/state"), &noted).unwrap();
    let list = fs::read(computer.at("firmware")).unwrap();
    computer.run("install", "menu-1.efi");
    assert_eq!(computer.files()["EFI/doma/state"], noted);
    assert_eq!(fs::read(computer.at("firmware")).unwrap(), list);
    // Another menu gets a new chance.
    computer.run("install", "menu-2.efi");
    assert_eq!(computer.files()["EFI/doma/state"], [b'\n'; 512]);

    computer.run("remove", "");
    assert!(
        computer.files() == before,
        "something is left, or gone: {:?}",
        computer.files().keys()
    );
    assert!(!computer.at("boot/EFI/doma").exists());
    // Where there is nothing to take away, nothing happens.
    computer.run("remove", "");
    assert!(computer.files() == before);
}

#[test]
fn the_power_can_fail_at_every_step() {
    let mut steps = 0;
    for (what, prepare) in [
        ("install", None),
        ("install", Some("menu-1.efi")),
        ("names", Some("menu-2.efi")),
        ("remove", Some("menu-2.efi")),
    ] {
        for step in 1.. {
            assert!(step < 100);
            let computer = Computer::new();
            let before = computer.files();
            if let Some(menu) = prepare {
                computer.run("install", menu);
            }
            let line = "here 5\ncommit 5 2 2026-12-20 09:12 Blender\nversion 2 2026-12-20 09:12 Terminal\n";
            fs::write(computer.at("versions"), line).unwrap();
            let when = format!("{what} after {prepare:?}, step {step}");
            let ended = computer.run_until(step, what, "menu-2.efi");
            computer.starts(&before, &when);
            // And the next time, everything is as it would have been.
            computer.run(what, "menu-2.efi");
            computer.starts(&before, &when);
            let again = computer.files();
            if what == "remove" {
                assert!(again == before, "{when}: {:?}", again.keys());
            } else {
                assert_eq!(computer.order(), ["0003", "0007", "0001", "0002"], "{when}");
                assert_eq!(
                    again["EFI/doma/menu.efi"],
                    fs::read(computer.at("menu-2.efi")).unwrap()
                );
                assert!(
                    again["EFI/doma/menu.conf"].ends_with(line.as_bytes()),
                    "{when}"
                );
                assert_eq!(again.len(), before.len() + 3, "{when}: {:?}", again.keys());
            }
            if ended {
                break;
            }
            steps += 1;
        }
    }
    assert!(steps > 25, "only {steps} steps");
}

#[test]
fn a_full_partition_keeps_what_it_has() {
    for full in ["state", "menu.conf", "menu.efi"] {
        // The first time: the firmware never hears of it.
        let computer = Computer::new();
        let before = computer.files();
        let install = ["install", "boot", "notes", "menu-2.efi"];
        let run = || {
            let done = computer
                .command(&install)
                .env("FULL", full)
                .output()
                .unwrap();
            assert!(!done.status.success());
            let said = String::from_utf8(done.stderr).unwrap();
            assert!(
                said.contains("couldn't be written, so it stays as it was"),
                "{said}"
            );
        };
        run();
        computer.starts(&before, full);
        assert_eq!(computer.order(), ["0003", "0001", "0002"], "{full}");
        // An update: the menu from before goes on.
        computer.run("install", "menu-1.efi");
        let noted = [b"stuck 1\n".as_slice(), &[b'\n'; 504]].concat();
        fs::write(computer.at("boot/EFI/doma/state"), noted).unwrap();
        fs::write(computer.at("notes"), "wait 2000\n").unwrap();
        run();
        computer.starts(&before, full);
        let now = computer.files();
        assert_eq!(
            now["EFI/doma/menu.efi"],
            fs::read(computer.at("menu-1.efi")).unwrap(),
            "{full}"
        );
        assert!(
            !now.keys().any(|name| name.ends_with(".new")),
            "{full}: {:?}",
            now.keys()
        );
        assert_eq!(computer.order(), ["0003", "0007", "0001", "0002"], "{full}");
    }
}

#[test]
fn what_a_power_cut_has_left_goes_also_if_nothing_is_to_be_replaced() {
    let computer = Computer::new();
    computer.run("install", "menu-1.efi");
    let whole = computer.files();
    fs::write(computer.at("boot/EFI/doma/menu.efi.new"), "half of another").unwrap();
    computer.run("install", "menu-1.efi");
    assert_eq!(computer.files(), whole);
}

#[test]
fn a_firmware_with_a_mind_of_its_own() {
    let install = ["install", "boot", "notes", "menu-1.efi"];
    let doma = "\\EFI\\doma\\menu.efi";
    let systemd_boot = "\\EFI\\systemd\\systemd-bootx64.efi";
    let other = "1b2c3d4e-0000-4000-8000-00000000bbbb";

    // It has forgotten systemd-boot, or never knew it. Then it starts what is at the usual place, as before.
    let computer = Computer::new();
    computer.firmware(&["0003", "0002"], &[]);
    computer.run("install", "menu-1.efi");
    assert_eq!(computer.order(), ["0003", "0002"]);
    // The one it has is on another disk.
    computer.firmware(&["0003", "0001", "0002"], &[("0001", systemd_boot, other)]);
    computer.run("install", "menu-1.efi");
    assert_eq!(computer.order(), ["0003", "0001", "0002"]);

    // There is no room for another entry.
    let computer = Computer::new();
    let before = computer.files();
    let refused = computer
        .command(&install)
        .env("REFUSES", "yes")
        .output()
        .unwrap();
    assert!(!refused.status.success());
    computer.starts(&before, "refused");

    // It has another order after each start, or only kept the entry. The menu of another disk stays as it is.
    let entries = [
        ("0001", "\\EFI\\SYSTEMD\\SYSTEMD-BOOTX64.EFI", ID),
        ("0007", doma, ID),
        ("0008", doma, other),
    ];
    for order in [
        &["0001", "0003", "0002", "0007"][..],
        &["0001", "0003", "0002"],
    ] {
        computer.firmware(order, &entries);
        computer.run("install", "menu-1.efi");
        assert_eq!(computer.order(), ["0007", "0001", "0003", "0002"]);
    }
    computer.run("remove", "");
    let list = fs::read_to_string(computer.at("firmware")).unwrap();
    assert!(
        !list.contains("Boot0007") && list.contains("Boot0008"),
        "{list}"
    );

    // The owner has turned it off there.
    computer.firmware(&["0001", "0007"], &entries);
    let list = fs::read_to_string(computer.at("firmware"))
        .unwrap()
        .replace("Boot0007*", "Boot0007 ");
    fs::write(computer.at("firmware"), &list).unwrap();
    computer.run("install", "menu-1.efi");
    assert_eq!(fs::read_to_string(computer.at("firmware")).unwrap(), list);
}

#[test]
fn only_a_partition_with_systemd_boot_and_only_lines_about_versions() {
    let computer = Computer::new();
    fs::remove_file(computer.at("versions")).unwrap();
    computer.run("names", "");
    assert!(
        !computer.at("boot/EFI/doma").exists(),
        "there is no menu that needs names"
    );
    computer.run("install", "menu-1.efi");
    let conf = || fs::read_to_string(computer.at("boot/EFI/doma/menu.conf")).unwrap();
    assert_eq!(conf(), "scale 150\nwait 1000\n");
    // Whoever has written them: an earlier helper knows nothing about commits.
    let commits = "here 57\ncommit 57 1 2026-12-20 09:12 Blender\n";
    for commits in ["", commits] {
        let versions = "version 1 2026-12-19 18:20 Harbor\n";
        let odd = format!(
            "scale 300\n{versions}{commits}wait 9\nherewith 9\ncommitted 9\n here 9\n{}",
            "x".repeat(200_000)
        );
        fs::write(computer.at("versions"), odd).unwrap();
        computer.run("names", "");
        assert_eq!(conf(), format!("scale 150\nwait 1000\n{commits}{versions}"));
    }

    // More than there is room for, also with a letter that isn't whole at the end. The commits are what counts.
    let long = "ä".repeat(100);
    let versions: String = (0..400)
        .map(|number| format!("version {number} 2026-12-19 18:20 {long}\n"))
        .collect();
    let commits: String = (0..100)
        .map(|number| format!("commit {number} 1 2026-12-19 18:20 {long}\n"))
        .collect();
    fs::write(
        computer.at("versions"),
        format!("{versions}here 7\n{commits}\u{0}"),
    )
    .unwrap();
    computer.run("names", "");
    let content = fs::read(computer.at("boot/EFI/doma/menu.conf")).unwrap();
    assert!(content.len() <= 60_100, "{}", content.len());
    let notes = Notes::read(&String::from_utf8_lossy(&content));
    assert_eq!((notes.commits.len(), notes.here), (100, Some(7)));
    assert!(notes.versions.len() > 100);

    fs::remove_dir_all(computer.at("boot/EFI/systemd")).unwrap();
    computer.run("remove", "");
    let before = computer.files();
    let done = computer
        .command(&["install", "boot", "notes", "menu-1.efi"])
        .output()
        .unwrap();
    assert!(!done.status.success());
    assert!(computer.files() == before);
}

/// systemd doesn't see that the list changes while the script runs. It only looks whether a file is there, each time when the
/// script has ended.
#[test]
fn a_list_that_comes_in_the_meantime_gets_its_turn() {
    let module = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../nix/modules/boot-menu.nix");
    let module = fs::read_to_string(module).unwrap();
    let changed = names::changed(&Places::default());
    let waits_for = format!("PathExists = \"{}\";", changed.display());
    assert!(module.contains(&waits_for), "nothing has {waits_for}");

    let computer = Computer::new();
    computer.run("install", "menu-1.efi");
    let changed = computer.at("versions-changed");
    let second = "version 2 2026-12-20 09:12 Terminal\n";
    fs::create_dir(computer.at("meanwhile")).unwrap();
    fs::write(computer.at("meanwhile/versions"), second).unwrap();
    fs::write(computer.at("meanwhile/versions-changed"), "").unwrap();
    let first = "version 2 2026-12-20 09:12 Printing\n";
    fs::write(computer.at("versions"), first).unwrap();
    fs::write(&changed, "").unwrap();
    // They come with the first copy to the partition, and by then the list has been read.
    let conf = || fs::read_to_string(computer.at("boot/EFI/doma/menu.conf")).unwrap();
    computer.run("names", "");
    assert!(conf().ends_with(first) && !computer.at("meanwhile").exists());
    assert!(changed.exists(), "nobody would look at the second list");
    computer.run("names", "");
    assert!(conf().ends_with(second), "{}", conf());
    assert!(!changed.exists(), "it would never end");
}

/// The whole way of a commit: the helper writes it down, the script takes it to the partition, and the menu reads it there.
#[test]
fn a_commit_gets_from_the_helper_to_the_menu() {
    let computer = Computer::new();
    let store = |number: u32| computer.at(&format!("store/{number:032}-nixos-system-thinkpad"));
    let places = Places {
        state: computer.at("state"),
        profiles: computer.at("profiles"),
        store: computer.at("store"),
        running: computer.at("run/current-system"),
        booted: computer.at("run/booted-system"),
        firmware: computer.at("efivars"),
        entries: computer.at("boot/loader/entries"),
        units: Units::None,
        ..Places::default()
    };
    for folder in [&places.state, &places.profiles, &computer.at("run")] {
        fs::create_dir_all(folder).unwrap();
    }
    // Versions 1 and 3 are the same system. It runs, and nothing runs that could change that.
    for (number, system) in [(1, 1), (2, 2), (3, 1)] {
        fs::create_dir_all(store(system)).unwrap();
        let link = places.profiles.join(format!("system-{number}-link"));
        std::os::unix::fs::symlink(store(system), link).unwrap();
        let entry = format!(
            "title Doma OS\nversion Generation {number} 26.11, built on 2026-12-26\nlinux /EFI/nixos/kernel.efi\n\
             options init={}/init quiet\nsort-key nixos\n",
            store(system).display()
        );
        fs::write(places.entries.join(format!("nixos-{number}.conf")), entry).unwrap();
    }
    std::os::unix::fs::symlink("system-3-link", places.profile()).unwrap();
    for link in [&places.running, &places.booted] {
        std::os::unix::fs::symlink(store(1), link).unwrap();
    }

    let system = |number| store(number).display().to_string();
    let hostile = "Harbor\nhere 1\ncommit 9 1 2026-01-01 00:00 Mine\r\nscale 300\u{0}\u{1b}[2J\u{202e}gpj.exe";
    let versions = vec![
        (
            0,
            1_798_000_000,
            String::new(),
            "Not committed yet".to_owned(),
        ),
        (57, 1_797_990_000, system(1), "Add Blender".to_owned()),
        (56, 1_797_980_000, system(2), hostile.to_owned()),
        (55, 1_797_970_000, system(1), "🎉".to_owned()),
        (
            54,
            1_797_960_000,
            system(3),
            "Not on the disk any more".to_owned(),
        ),
    ];
    let changer = Changer::new(&places);
    changer.say_names(&[(2, "Printing".to_owned())]).unwrap();
    changer.offer(&Offers::new(&places, 0, versions)).unwrap();
    fs::rename(places.state.join("versions"), computer.at("versions")).unwrap();
    computer.run("install", "menu-1.efi");

    let conf = fs::read_to_string(computer.at("boot/EFI/doma/menu.conf")).unwrap();
    // Where a system is in the store is nothing for a partition that anybody can read.
    assert!(!conf.contains("store"), "{conf}");
    let notes = Notes::read(&conf);
    assert_eq!((notes.scale, notes.wait), (Some(150), 1000));
    let mut entries: Vec<Entry> = (1..4)
        .map(|number| {
            let name = format!("nixos-{number}.conf");
            let content = fs::read_to_string(places.entries.join(&name)).unwrap();
            Entry::read(&name, &content).unwrap()
        })
        .collect();
    sort(&mut entries);
    let menu = Menu::new(&entries, 0, &State::default(), &notes, |letter| {
        letter.is_ascii()
    });
    let lines: Vec<_> = menu
        .versions
        .iter()
        .map(|one| (one.commit, &*one.id, &*one.words))
        .collect();
    let harbor = "Harbor here 1 commit 9 1 2026-01-01 00:00 Mine scale 300 [2Jgpj.exe";
    assert_eq!(
        lines,
        [
            (Some(0), "nixos-3.conf", "Not committed yet"),
            (Some(57), "nixos-3.conf", "Add Blender"),
            (Some(56), "nixos-2.conf", harbor),
            (Some(55), "nixos-3.conf", "Version 55"),
        ]
    );
    assert_eq!(menu.default, 0);
}

/// The menu leaves the number of a commit in the firmware, and the system reads it. Neither knows the other one's code.
#[test]
fn both_sides_know_the_same_variable() {
    let read = |path: &str| {
        fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join(path),
        )
        .unwrap()
    };
    let menu = read("crates/boot-menu/src/firmware.rs");
    let part = |begin: &str| {
        let rest = menu.split_once(begin).unwrap().1;
        rest.split('"').next().unwrap().to_owned()
    };
    let vendor = part("const DOMA: VariableVendor = VariableVendor(guid!(\"");
    let name = part("const VERSION: &CStr16 = cstr16!(\"");
    let firmware = tempfile::tempdir().unwrap();
    fs::write(
        firmware.path().join(format!("{name}-{vendor}")),
        b"\x06\0\0\x0057",
    )
    .unwrap();
    assert_eq!(
        doma_activation_helper::journal::chosen(firmware.path()),
        Some(57)
    );
}

// --- The versions on the list of systemd-boot

const VERSION: &str = "26.11.20261227.6aa7bc2";

/// As the builder of NixOS writes it, without an end of the last line.
fn sentence(number: u32) -> String {
    format!(
        "title Doma OS\nversion Generation {number} Doma OS Zokor {VERSION} (Linux 6.18.71), built on 2026-12-27\n\
         linux /EFI/nixos/kernel.efi\ninitrd /EFI/nixos/initrd.efi\n\
         options init=/nix/store/{number}-nixos-system/init quiet\nmachine-id 1b2c\nsort-key nixos"
    )
}

fn short(number: u32) -> String {
    let line = format!("version Generation{number}-{VERSION}\n# version ");
    sentence(number).replacen("version ", &line, 1)
}

/// The name that the builder gives a file.
fn name_of(content: &str, tries: &str) -> String {
    use std::io::Write;
    let mut sum = Command::new("sha256sum")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut text = sum.stdin.take().unwrap();
    text.write_all(content.as_bytes()).unwrap();
    drop(text);
    let said = String::from_utf8(sum.wait_with_output().unwrap().stdout).unwrap();
    format!("loader/entries/nixos-{}{tries}.conf", &said[..64])
}

/// A good version, one that was never started, one that failed once, and those that nobody may touch.
fn with_versions() -> (Computer, Files, Files) {
    let computer = Computer::new();
    let put = |name: &str, text: &str| {
        fs::write(computer.at("boot").join(name), text).unwrap();
    };
    for name in ["windows.conf", "nixos-mine.conf", "doma.conf"] {
        put(&format!("loader/entries/{name}"), &sentence(7));
    }
    // One that somebody has changed, and one that says something else.
    put(&name_of("something", ""), &sentence(8));
    let strange = "title Doma OS\nversion 12 of mine\nlinux /k";
    put(&name_of(strange, "+3"), strange);
    let mut after = computer.files();
    for (number, tries) in [(9, ""), (10, "+3"), (19, "+2-1")] {
        let name = name_of(&sentence(number), tries);
        put(&name, &sentence(number));
        after.insert(name, short(number).into());
    }
    let before = computer.files();
    (computer, before, after)
}

#[test]
fn a_version_is_one_and_the_builder_gets_its_own_files_back() {
    let (computer, before, after) = with_versions();
    let run = |what: &str| {
        let done = computer.command(&[what, "boot"]).output().unwrap();
        String::from_utf8(done.stderr).unwrap()
    };
    let said = run("versions");
    assert!(computer.files() == after, "{said}");
    assert_eq!(said.matches("It stays as it is").count(), 2, "{said}");
    // Again, because every activation does it.
    run("versions");
    assert!(computer.files() == after);
    assert_eq!(run("sentences"), "");
    assert!(computer.files() == before);
    run("sentences");
    assert!(computer.files() == before);
}

#[test]
fn the_power_can_fail_at_every_step_of_changing_a_version() {
    for what in ["versions", "sentences"] {
        for step in 1.. {
            assert!(step < 100);
            let (computer, before, after) = with_versions();
            if what == "sentences" {
                computer.command(&["versions", "boot"]).output().unwrap();
            }
            let mut command = computer.command(&[what, "boot"]);
            let done = command.env("CUT", step.to_string()).output().unwrap();
            let when = format!("{what}, step {step}");
            let now = computer.files();
            for (name, old) in &before {
                let there = now.get(name).unwrap_or_else(|| panic!("{name}, {when}"));
                assert!(there == old || *there == after[name], "{name}, {when}");
            }
            // What is new has a name that nobody reads.
            let mut new = now.keys().filter(|name| !before.contains_key(*name));
            assert!(new.all(|name| name.ends_with(".conf.new")), "{when}");
            computer.command(&[what, "boot"]).output().unwrap();
            let wanted = if what == "versions" { &after } else { &before };
            assert!(computer.files() == *wanted, "{when}");
            // 0 or 1 is its own end, because of the two that stay as they are.
            if done.status.code().is_some() {
                assert!(step > 12, "only {step} steps");
                break;
            }
        }
    }
}

#[test]
fn without_room_a_version_keeps_its_sentence_and_the_others_go_on() {
    let (computer, before, after) = with_versions();
    let full = name_of(&sentence(10), "+3");
    let mut command = computer.command(&["versions", "boot"]);
    let done = command.env("FULL", &full).output().unwrap();
    assert!(!done.status.success());
    let mut wanted = after;
    wanted.insert(full.clone(), before[&full].clone());
    assert!(computer.files() == wanted);
}
