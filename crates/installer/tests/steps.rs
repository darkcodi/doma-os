//! The seven steps of docs/INSTALLER.md, from the first check to the restart.

mod common;
#[path = "common/image.rs"]
mod image;

use common::{Computer, stop_when};
use doma_installer::*;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::{Arc, Mutex};

const TB: u64 = 1_000_204_886_016;
const PASSPHRASE: &str = "-n correct horse $(id) \"battery\"";

struct Try {
    computer: Computer,
    installer: Installer,
    /// A folder for what the drive is made of.
    from: tempfile::TempDir,
}

fn quiet() -> Job {
    Job::quiet()
}

fn new(name: &str) -> Wanted {
    Wanted {
        keyboard: None,
        time_zone: "UTC".into(),
        desktop: Desktop::Drive,
        which: Which::New {
            name: name.into(),
            without: Vec::new(),
        },
    }
}

impl Try {
    /// A laptop with one disk, started from an offline drive with somebody else's desktop.
    fn offline() -> Try {
        let it = Try::empty();
        let profile = it.from.path().join("shared");
        image::shared(&profile);
        image::make(&it.computer, &profile, |_| {});
        it
    }

    fn empty() -> Try {
        let computer = Computer::new();
        computer.disk("sda", "Samsung SSD 860", TB);
        computer.started_from("sdb", 4 << 30, 64_000_000_000);
        let installer = Installer::new(computer.places.clone()).unwrap();
        Try {
            computer,
            installer,
            from: tempfile::tempdir().unwrap(),
        }
    }

    fn order(&self, wanted: Wanted) -> Order {
        let plan = self
            .installer
            .plan(&self.computer.find("sda"), true, &quiet())
            .unwrap();
        Order {
            wanted,
            account: Account {
                full_name: "Ana Lindqvist".into(),
                login: "ana".into(),
                password: Secret::new("geheim"),
            },
            plan,
            passphrase: Some(Secret::new(PASSPHRASE)),
            recovery_key: None,
            push: false,
            keys: None,
        }
    }

    /// Steps 1 to 4.
    fn up_to_confirm(&self, wanted: Wanted) -> Confirmed {
        self.installer.check_hardware(&quiet()).unwrap();
        self.installer.verify(&wanted, &quiet()).unwrap();
        self.installer.confirm(self.order(wanted)).unwrap()
    }

    fn untouched(&self) -> bool {
        let (content, size, _) = self.computer.fingerprint("sda");
        size == TB && content.iter().all(|byte| *byte == common::PATTERN)
    }
}

fn read(path: impl AsRef<Path>) -> String {
    let path = path.as_ref();
    fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn mode(path: impl AsRef<Path>) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o777
}

#[test]
fn the_desktop_on_the_drive_offline() {
    let it = Try::offline();
    let offer = it.installer.read_drive(&quiet()).unwrap();
    assert_eq!(offer.missing, 0);
    let offer = offer.offer;
    assert_eq!(
        (offer.name.as_str(), offer.build.as_str(), offer.own),
        ("Animation studio", "1.0", false)
    );
    assert_eq!(
        offer
            .apps
            .iter()
            .map(|app| app.title.as_str())
            .collect::<Vec<_>>(),
        ["Blender", "Firefox"]
    );
    assert_eq!(
        (offer.layouts.as_str(), offer.login, offer.computers.len()),
        ("us", None, 0)
    );

    let wanted = Wanted {
        keyboard: Some("de(nodeadkeys)".into()),
        time_zone: "Europe/Berlin".into(),
        ..new("thinkpad")
    };
    let confirmed = it.up_to_confirm(wanted);
    let said: Arc<Mutex<Vec<Report>>> = Arc::default();
    let hear = said.clone();
    let installed = it
        .installer
        .install(
            confirmed,
            &Job::new(move |report| hear.lock().unwrap().push(report)),
        )
        .unwrap();
    assert_eq!(installed, Installed::default());

    // In order, and the disk changes only once step 5 has begun.
    let said = said.lock().unwrap();
    let steps: Vec<&Report> = said
        .iter()
        .filter(|report| !matches!(report, Report::Progress(_)))
        .collect();
    use doma_installer::Step::*;
    assert_eq!(
        steps,
        [
            &Report::Step(Confirm),
            &Report::Step(Partition),
            &Report::DiskChanged,
            &Report::Step(SetUp),
            &Report::Step(Install)
        ]
    );
    assert!(said.contains(&Report::Progress(Progress {
        text: "Copying firefox-162".into(),
        percent: Some(50)
    })));

    // The disk that was chosen, with the passphrase exactly as typed, which lies nowhere any more.
    let calls = it.computer.calls().join("\n");
    assert!(
        calls.contains("disko --mode destroy,format,mount --yes-wipe-all-disks"),
        "{calls}"
    );
    assert_eq!(it.computer.read("used-key"), PASSPHRASE);
    assert!(!it.computer.places.work.join("passphrase").exists());
    assert!(!calls.contains("horse") && !calls.contains("geheim"));

    // The system is the one for this computer and its new disk.
    let hardware: serde_json::Value =
        serde_json::from_str(&it.computer.read("built-hardware.json")).unwrap();
    assert_eq!(hardware["computer"], "thinkpad");
    let disk = &hardware["hardware"]["disk"][0];
    let layout = it.computer.read("layout.json");
    let id = disk["device"]
        .as_str()
        .unwrap()
        .strip_prefix("/dev/disk/by-uuid/")
        .unwrap();
    assert!(layout.contains(id) && disk["encrypted"] == true);
    let setup: serde_json::Value =
        serde_json::from_str(&it.computer.read("built-setup.json")).unwrap();
    assert_eq!(
        setup["account"],
        serde_json::json!({"name": "ana", "full-name": "Ana Lindqvist"})
    );
    // With the keys that the owner has chosen, for the passphrase, too.
    assert_eq!(setup["system"]["keyboard"], "de(nodeadkeys)");
    assert_eq!(setup["system"]["time-zone"], "Europe/Berlin");
    assert!(
        calls.contains("--system /nix/store/00000000000000000000000000000000-nixos-system-doma")
    );

    // The account, before NixOS makes it.
    let persistent = it.computer.new_disk("persistent");
    let hash = persistent.join("doma/accounts/ana.hash");
    assert!(read(&hash).starts_with("$y$") && mode(&hash) == 0o600);
    assert_eq!(it.computer.read("accounts-at-install"), "ana.hash\n");
    // The entry in the boot menu is named after this number, and has to be known to the updates that come later.
    assert_eq!(
        it.computer.read("machine-id-at-install"),
        read(persistent.join("system/etc/machine-id"))
    );
    assert_eq!(
        read(persistent.join("system/etc/machine-id")).trim().len(),
        32
    );

    // The profile is a repository of the owner's own.
    let home = persistent.join("home/ana");
    assert_eq!(mode(&home), 0o700);
    let toml = read(home.join(".config/doma/hosts/thinkpad/doma.toml"));
    assert!(toml.contains("name = \"ana\"") && toml.contains("blender"));
    assert!(toml.contains("keyboard = \"de(nodeadkeys)\""), "{toml}");
    assert!(toml.contains("time-zone = \"Europe/Berlin\""), "{toml}");
    let own = read(home.join(".config/doma/hosts/thinkpad/hardware.toml"));
    assert!(
        own.contains(id) && own.contains("graphics = [\"i915\"]"),
        "{own}"
    );
    let repository = doma_history::Repository::open(
        &home.join(".config/doma/hosts/thinkpad"),
        doma_history::Options {
            computer: Some("thinkpad".into()),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(repository.versions(0).unwrap()[0].message, "Install Doma");
    assert!(repository.uncommitted().unwrap().is_empty());
    assert_eq!(
        doma_profile::local_profile(
            &home.join(".config/doma"),
            &home.join(".local/state/doma/local.toml")
        )
        .unwrap(),
        home.join(".config/doma/hosts/thinkpad")
    );
    assert_eq!(mode(home.join(".local/state/doma/key")), 0o600);

    // Files of the profile: one in a kept folder, one that every boot has to carry over.
    assert_eq!(read(home.join("Documents/brushes.txt")), "round, flat");
    assert_eq!(
        read(it.computer.new_disk("root/home/ana/tips.txt")),
        "save often"
    );
    let list: serde_json::Value =
        serde_json::from_str(&read(persistent.join("doma/folders/ana.json"))).unwrap();
    assert_eq!(list["carried"], serde_json::json!(["~/tips.txt"]));
    assert_eq!(
        list["folders"],
        // The rest have no entry in that profile. Every Doma keeps them.
        serde_json::json!([
            "~/.config",
            "~/.local/state",
            "~/.ssh",
            "~/Documents",
            "~/Desktop",
            "~/Downloads",
            "~/Music",
            "~/Pictures",
            "~/Projects",
            "~/Videos",
            "~/.local/share",
            "~/.gnupg"
        ])
    );
    assert_eq!(
        (&list["user"], &list["cleared-days"]),
        (&"ana".into(), &7.into())
    );

    // Nothing that the installation left behind shows up as cleared away, and the disk is closed.
    assert!(!it.computer.new_disk("root/etc").exists());
    assert_eq!(
        read(it.computer.new_disk("nix/store/system")),
        "installed\n"
    );
    assert!(!persistent.join(".doma-new").exists());
    assert_eq!(calls.lines().last(), Some("cryptsetup close doma"));
    assert_eq!(fs::read_dir(&it.computer.places.target).unwrap().count(), 0);
}

#[test]
fn a_check_that_was_stopped_before_its_turn_changes_nothing() {
    let it = Try::offline();
    it.installer.check_hardware(&quiet()).unwrap();
    it.installer.verify(&new("thinkpad"), &quiet()).unwrap();
    // The window asked for this one first, but its thread comes late.
    let late = quiet();
    late.stop();
    let error = it.installer.verify(&new("laptop"), &late).unwrap_err();
    assert!(error.is_cancelled());
    assert!(it.installer.confirm(it.order(new("thinkpad"))).is_ok());
}

#[test]
fn no_disk_changes_before_step_5() {
    let it = Try::offline();
    let wanted = new("thinkpad");
    let step = |what: &str| assert!(it.untouched(), "{what} has changed the disk");
    it.installer.check_hardware(&quiet()).unwrap();
    step("check_hardware");
    it.installer.read_drive(&quiet()).unwrap();
    step("read_drive");
    it.installer.verify(&wanted, &quiet()).unwrap();
    step("verify");
    for encrypted in [true, false] {
        it.installer
            .plan(&it.computer.find("sda"), encrypted, &quiet())
            .unwrap();
        step("plan");
    }
    let confirmed = it.installer.confirm(it.order(wanted.clone())).unwrap();
    step("confirm");
    assert_eq!(it.installer.step(), Step::Confirm);
    // The owner closes the window at the last question.
    drop(confirmed);
    step("dropping the order");

    // Stopped after the confirmation, while the system is still worked out.
    let confirmed = it.installer.confirm(it.order(wanted.clone())).unwrap();
    let job = stop_when(|report| *report == Report::Step(Step::Partition));
    assert!(
        it.installer
            .install(confirmed, &job)
            .unwrap_err()
            .is_cancelled()
    );
    step("a stop before step 5");

    // The system can't be built after all.
    it.computer.fail("nix", "error: attribute blendr missing");
    let confirmed = it.installer.confirm(it.order(wanted)).unwrap();
    let error = it.installer.install(confirmed, &quiet()).unwrap_err();
    assert_eq!(
        error.message,
        "Something that this desktop needs isn't on the drive."
    );
    assert_eq!(error.details, "error: attribute blendr missing");
    step("a failed build");

    // None of the programs that write was ever started.
    let harmless = ["nix ", "git "];
    let calls = it.computer.calls();
    assert!(
        calls
            .iter()
            .all(|call| harmless.iter().any(|name| call.starts_with(name))),
        "{calls:?}"
    );
}

#[test]
fn only_one_file_can_write_to_a_device() {
    let words = [
        "\"disko\"",
        "mkfs",
        "wipefs",
        "sgdisk",
        "sfdisk",
        "parted",
        "blkdiscard",
        "\"dd\"",
        "cryptsetup",
        "losetup",
        "\"mount\"",
        "\"umount\"",
        "\"btrfs\"",
        "dmsetup",
        "mdadm",
        "exact_path()",
        "Claim::new",
    ];
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut looked_at = 0;
    for entry in fs::read_dir(source).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap().to_owned();
        let text = read(&path);
        let code = text.split("#[cfg(test)]\nmod tests").next().unwrap();
        let code: Vec<&str> = code
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect();
        for word in words {
            // `usb` hands its claim straight to `danger`, `plan` is data, and `disks` recognizes what is on a disk.
            let allowed = match name.as_str() {
                "danger.rs" => true,
                "usb.rs" => word == "Claim::new",
                "disks.rs" => word == "\"btrfs\"",
                "plan.rs" => matches!(word, "\"btrfs\"" | "exact_path()"),
                _ => false,
            };
            let found = code.iter().find(|line| line.contains(word));
            assert!(allowed || found.is_none(), "{name} has {word}: {found:?}");
        }
        looked_at += 1;
    }
    assert!(looked_at > 15);
}

#[test]
fn every_step_needs_the_ones_before_it() {
    let it = Try::offline();
    let wanted = new("thinkpad");
    let refuse = |order: Order, part: &str| {
        let error = it.installer.confirm(order).unwrap_err();
        assert_eq!(error.kind, Kind::Refused);
        assert!(
            error.message.contains(part) && error.message.contains("No disk has been changed"),
            "{error}"
        );
    };
    refuse(it.order(wanted.clone()), "hardware");
    it.installer.check_hardware(&quiet()).unwrap();
    refuse(it.order(wanted.clone()), "verified");
    it.installer.verify(&wanted, &quiet()).unwrap();
    // Verified for another computer, with other apps.
    refuse(it.order(new("desktop")), "verified");
    refuse(
        Order {
            passphrase: None,
            ..it.order(wanted.clone())
        },
        "passphrase",
    );
    refuse(
        Order {
            passphrase: Some(Secret::new("")),
            ..it.order(wanted.clone())
        },
        "passphrase",
    );
    let mut order = it.order(wanted.clone());
    order.account.password = Secret::new("");
    refuse(order, "password");
    assert!(it.installer.confirm(it.order(wanted.clone())).is_ok());

    it.computer.write("proc/meminfo", "MemTotal: 1000000 kB\n");
    it.installer.check_hardware(&quiet()).unwrap();
    refuse(it.order(wanted), "has to change first");
    assert!(it.untouched());
}

#[test]
fn a_damaged_drive_is_noticed_and_named() {
    let it = Try::offline();
    let path = it.computer.places.drive.join("nix-store.squashfs");
    let mut content = fs::read(&path).unwrap();
    content[1_000_000] ^= 1;
    fs::write(&path, &content).unwrap();
    let error = it.installer.verify(&new("thinkpad"), &quiet()).unwrap_err();
    assert_eq!(error.message, "The system on the drive is damaged.");
    fs::remove_file(&path).unwrap();
    assert!(it.installer.verify(&new("thinkpad"), &quiet()).is_err());
    assert!(it.untouched());
}

#[test]
fn a_drive_list_cant_lead_out_of_the_drive() {
    for (change, part) in [
        (r#""path":"../../etc/passwd""#, "names"),
        (r#""path":"/etc/passwd""#, "names"),
        (r#""path":"""#, "names"),
    ] {
        let it = Try::offline();
        let list = it.computer.places.drive.join("doma/drive.json");
        let text = read(&list).replace(r#""path":"nix-store.squashfs""#, change);
        fs::write(&list, text).unwrap();
        let error = it.installer.verify(&new("thinkpad"), &quiet()).unwrap_err();
        assert!(error.message.contains(part), "{error}");
    }
    let it = Try::offline();
    it.computer.write(
        "iso/doma/drive.json",
        r#"{"doma-drive": 2, "everything": "new"}"#,
    );
    let error = it.installer.read_drive(&quiet()).unwrap_err();
    assert!(error.message.contains("newer version of Doma"), "{error}");
}

#[test]
fn another_disk_than_the_one_that_was_confirmed_stays_as_it_is() {
    let it = Try::offline();
    let confirmed = it.up_to_confirm(new("thinkpad"));
    // The same model in the same place, connected a moment later.
    it.computer.write("sys/block/sda/diskseq", "77\n");
    let error = it.installer.install(confirmed, &quiet()).unwrap_err();
    assert_eq!(error.kind, Kind::Gone);
    assert!(it.untouched());
    assert!(
        !it.computer
            .calls()
            .iter()
            .any(|call| call.starts_with("disko"))
    );

    // And one that somebody has mounted in the meantime.
    let confirmed = it.installer.confirm(it.order(new("thinkpad"))).unwrap();
    it.computer.mount("sda", Path::new("/media/x"), "ext4");
    let error = it.installer.install(confirmed, &quiet()).unwrap_err();
    assert_eq!(error.kind, Kind::Busy);
    assert!(error.fix.contains("eject the drive"), "{error}");
    assert!(it.untouched());
}

/// The live system opens the storage pool of an old Linux by itself, and nothing on the screen could close it.
#[test]
fn what_an_old_system_has_open_on_the_disk_is_closed_first() {
    let it = Try::offline();
    let part = "E:ID_FS_TYPE=LVM2_member\n";
    it.computer.partition("sda", 1, 1 << 20, 400 << 30, part);
    it.computer.partition("sda", 2, 401 << 30, 400 << 30, part);
    it.computer.open(3, "fedora-pool", &["sda1", "sda2"]);
    it.computer.open(4, "fedora-root", &["dm-3"]);
    it.computer.open(5, "-home", &["sda2"]);
    let confirmed = it.up_to_confirm(new("thinkpad"));
    let is_closing = |call: &String| call.starts_with("dmsetup");
    assert!(!it.computer.calls().iter().any(is_closing));
    it.installer.install(confirmed, &quiet()).unwrap();
    let calls = it.computer.calls();
    let closed: Vec<&String> = calls.iter().filter(|call| is_closing(call)).collect();
    assert_eq!(
        closed,
        [
            "dmsetup remove --retry -- fedora-root",
            "dmsetup remove --retry -- fedora-pool",
            "dmsetup remove --retry -- -home"
        ]
    );

    // One that is in use stays open, and the disk stays as it is.
    let it = Try::offline();
    it.computer.partition("sda", 1, 1 << 20, 400 << 30, part);
    it.computer.open(3, "fedora-root", &["sda1"]);
    let confirmed = it.up_to_confirm(new("thinkpad"));
    it.computer.mount("dm-3", Path::new("/old"), "ext4");
    let error = it.installer.install(confirmed, &quiet()).unwrap_err();
    assert_eq!(error.kind, Kind::Busy);
    assert!(it.untouched() && !it.computer.calls().iter().any(is_closing));
}

/// Files for the home folder can be as large as the drive, and until step 5 there is only memory to put them in.
#[test]
fn files_of_the_desktop_wait_for_the_new_disk() {
    let from = tempfile::tempdir().unwrap();
    image::shared(from.path());
    let film = vec![b'f'; 2 << 20];
    image::put(from.path(), "home/Documents/brushes.txt", &film);
    // Included files can also be what the desktop looks like.
    for wallpaper in ["assets/harbor.jpg", "home/Pictures/harbor.jpg"] {
        image::put(from.path(), wallpaper, "a picture");
        let toml = image::SHARED.replace("assets/harbor.jpg", wallpaper);
        image::put(from.path(), "doma.toml", toml);
        let it = Try::empty();
        image::make(&it.computer, from.path(), |_| {});
        let all = |it: &Try| -> u64 {
            let files = walkdir::WalkDir::new(&it.computer.places.work).into_iter();
            files
                .map(|file| file.unwrap().metadata().unwrap())
                .filter(|about| about.is_file())
                .map(|about| about.len())
                .sum()
        };
        it.installer.read_drive(&quiet()).unwrap();
        let confirmed = it.up_to_confirm(new("thinkpad"));
        assert_eq!(all(&it) < 1 << 20, wallpaper.starts_with("assets"));
        it.installer.install(confirmed, &quiet()).unwrap();
        let home = it.computer.new_disk("persistent/home/ana");
        for place in ["Documents", ".config/doma/hosts/thinkpad/home/Documents"] {
            assert!(fs::read(home.join(place).join("brushes.txt")).unwrap() == film);
        }
        assert!(
            home.join(".config/doma/hosts/thinkpad")
                .join(wallpaper)
                .is_file()
        );
    }
}

#[test]
fn after_a_failure_everything_can_be_tried_again() {
    let it = Try::offline();
    let wanted = new("thinkpad");
    let confirmed = it.up_to_confirm(wanted.clone());
    it.computer.fail("nixos-install", "I/O error, dev nvme0n1");
    let error = it.installer.install(confirmed, &quiet()).unwrap_err();
    assert_eq!(error.details, "I/O error, dev nvme0n1");
    assert!(!it.untouched());
    // The disk was let go, and nothing secret stays around.
    let calls = it.computer.calls();
    assert_eq!(
        calls.last().map(String::as_str),
        Some("cryptsetup close doma"),
        "{calls:?}"
    );
    assert_eq!(fs::read_dir(&it.computer.places.target).unwrap().count(), 0);
    assert!(!it.computer.places.work.join("passphrase").exists());

    it.computer.repair("nixos-install");
    let confirmed = it.installer.confirm(it.order(wanted.clone())).unwrap();
    it.installer.install(confirmed, &quiet()).unwrap();

    // Stopped in the middle of step 7, and once more.
    for step in [Step::SetUp, Step::Install] {
        let confirmed = it.installer.confirm(it.order(wanted.clone())).unwrap();
        let job = stop_when(move |report| *report == Report::Step(step));
        assert!(
            it.installer
                .install(confirmed, &job)
                .unwrap_err()
                .is_cancelled()
        );
        assert_eq!(fs::read_dir(&it.computer.places.target).unwrap().count(), 0);
    }
    let confirmed = it.installer.confirm(it.order(wanted)).unwrap();
    it.installer.install(confirmed, &quiet()).unwrap();
}

/// disko writes nothing before its script is ready, and Doma doesn't say that it has.
#[test]
fn a_drive_that_cant_partition_changes_nothing() {
    let it = Try::offline();
    let confirmed = it.up_to_confirm(new("thinkpad"));
    it.computer.fail("disko", "error: sgdisk is missing");
    let job = Job::new(|report| assert_ne!(report, Report::DiskChanged));
    let error = it.installer.install(confirmed, &job).unwrap_err();
    assert_eq!(error.details, "error: sgdisk is missing");
    assert!(it.untouched());
}

#[test]
fn without_encryption_if_the_owner_wants_that() {
    let it = Try::offline();
    let wanted = new("thinkpad");
    it.installer.check_hardware(&quiet()).unwrap();
    it.installer.verify(&wanted, &quiet()).unwrap();
    let plan = it
        .installer
        .plan(&it.computer.find("sda"), false, &quiet())
        .unwrap();
    let order = Order {
        plan,
        passphrase: None,
        ..it.order(wanted)
    };
    it.installer
        .install(it.installer.confirm(order).unwrap(), &quiet())
        .unwrap();
    assert!(!it.computer.read("layout.json").contains("luks"));
    assert!(
        !it.computer
            .calls()
            .iter()
            .any(|call| call.starts_with("cryptsetup"))
    );
}

#[test]
fn a_new_computer_leaves_out_what_was_unticked() {
    let it = Try::offline();
    let which = Which::New {
        name: "thinkpad".into(),
        without: vec!["blender".into()],
    };
    let wanted = Wanted {
        keyboard: None,
        time_zone: "UTC".into(),
        desktop: Desktop::Drive,
        which,
    };
    let confirmed = it.up_to_confirm(wanted);
    it.installer.install(confirmed, &quiet()).unwrap();
    let setup: serde_json::Value =
        serde_json::from_str(&it.computer.read("built-setup.json")).unwrap();
    assert_eq!(setup["software"]["apps"], serde_json::json!(["firefox"]));
}

#[test]
fn names_cant_become_paths() {
    let it = Try::offline();
    for name in ["../../etc", "Thinkpad", "", "a/b"] {
        assert!(it.installer.verify(&new(name), &quiet()).is_err(), "{name}");
    }
    it.installer.check_hardware(&quiet()).unwrap();
    it.installer.verify(&new("thinkpad"), &quiet()).unwrap();
    for login in ["../root", "root", "a b", "Ana"] {
        let mut order = it.order(new("thinkpad"));
        order.account.login = login.into();
        let confirmed = it.installer.confirm(order).unwrap();
        assert!(
            it.installer.install(confirmed, &quiet()).is_err(),
            "{login}"
        );
        assert!(it.untouched());
    }
}

#[test]
fn a_change_of_time_zone_needs_a_new_check() {
    let it = Try::offline();
    it.installer.check_hardware(&quiet()).unwrap();
    let mut wanted = new("thinkpad");
    it.installer.verify(&wanted, &quiet()).unwrap();
    wanted.time_zone = "Europe/Berlin".into();
    assert!(it.installer.confirm(it.order(wanted)).is_err());
    assert!(it.untouched());
}
