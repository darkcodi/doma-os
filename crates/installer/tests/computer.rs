//! Step 1 and the list of disks: what Doma sees on a computer.

mod common;

use common::Computer;
use doma_installer::disks::{self, Refusal};
use doma_installer::hardware::{self, Verdict};
use doma_installer::usb;
use doma_installer::{Installer, Job, Step};
use std::path::Path;

const TB: u64 = 1_000_204_886_016;
const GB: u64 = 1_000_000_000;

fn check(computer: &Computer) -> hardware::Computer {
    hardware::check(
        &computer.places,
        &disks::list(&computer.places).unwrap(),
        &Job::quiet(),
    )
    .unwrap()
}

fn verdict(found: &hardware::Computer, key: &str) -> (String, Verdict) {
    let check = found
        .checks
        .iter()
        .find(|check| check.key == key)
        .unwrap_or_else(|| panic!("no {key}"));
    // Whatever isn't fine says what to do.
    assert_eq!(
        check.verdict == Verdict::Fine,
        check.fix.is_empty(),
        "{check:?}"
    );
    (check.found.clone(), check.verdict)
}

#[test]
fn a_laptop_that_doma_supports() {
    let computer = Computer::new();
    computer.disk("sda", "Samsung SSD 860", TB);
    let found = check(&computer);
    assert_eq!(found.model, "Lenovo ThinkPad T460s");
    assert_eq!(verdict(&found, "start"), ("UEFI".into(), Verdict::Fine));
    assert_eq!(
        verdict(&found, "secure-boot"),
        ("Off".into(), Verdict::Fine)
    );
    assert_eq!(
        verdict(&found, "processor"),
        ("Intel Core i5-6300U, 64 bit".into(), Verdict::Fine)
    );
    assert_eq!(verdict(&found, "memory"), ("12 GB".into(), Verdict::Fine));
    assert_eq!(
        verdict(&found, "graphics"),
        ("Intel HD Graphics 520".into(), Verdict::Fine)
    );
    assert_eq!(
        verdict(&found, "disk"),
        ("1 that Doma fits on".into(), Verdict::Fine)
    );
    assert_eq!(found.obstacle(), None);

    let hardware = found.hardware;
    assert_eq!(hardware.microcode.as_deref(), Some("intel"));
    assert_eq!(hardware.kernel_modules, ["kvm-intel"]);
    assert_eq!(hardware.initrd_modules, ["xhci_pci"]);
    assert_eq!(hardware.graphics, ["i915"]);
    assert!(hardware.firmware && hardware.disks.is_empty() && hardware.displays.is_empty());
}

#[test]
fn what_stops_an_installation_says_what_to_do() {
    let computer = Computer::new();
    computer.write(
        "sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c",
        "\x06\0\0\0\x01",
    );
    computer.write("proc/meminfo", "MemTotal: 1000000 kB\n");
    let found = check(&computer);
    assert_eq!(
        verdict(&found, "secure-boot"),
        ("On".into(), Verdict::Stops)
    );
    assert_eq!(verdict(&found, "memory").1, Verdict::Stops);
    assert_eq!(verdict(&found, "disk").1, Verdict::Stops);
    std::fs::remove_dir_all(computer.path("sys/firmware/efi")).unwrap();
    assert_eq!(
        verdict(&check(&computer), "start"),
        ("BIOS".into(), Verdict::Stops)
    );
}

#[test]
fn a_second_graphics_chip_stays_unused_and_a_lonely_nvidia_gets_a_warning() {
    let computer = Computer::new();
    computer.pci(
        "0000:01:00.0",
        "0x030200",
        "0x10de",
        "GM108M [GeForce 930M]",
        Some("nouveau"),
    );
    let found = check(&computer);
    assert_eq!(verdict(&found, "graphics").1, Verdict::Fine);
    assert_eq!(
        verdict(&found, "graphics-2"),
        ("NVIDIA GeForce 930M".into(), Verdict::Careful)
    );
    assert_eq!(found.hardware.graphics, ["i915"]);

    std::fs::remove_dir_all(computer.path("sys/bus/pci/devices/0000:00:02.0")).unwrap();
    let found = check(&computer);
    assert_eq!(verdict(&found, "graphics").1, Verdict::Careful);
    assert_eq!(found.hardware.graphics, ["nouveau"]);
}

#[test]
fn a_virtual_machine_needs_no_firmware() {
    let computer = Computer::new();
    let text = computer.read("proc/cpuinfo").replace("vmx", "hypervisor");
    computer.write("proc/cpuinfo", text);
    std::fs::remove_dir_all(computer.path("sys/bus/pci/devices/0000:00:02.0")).unwrap();
    computer.pci(
        "0000:00:02.0",
        "0x038000",
        "0x1af4",
        "Virtio GPU",
        Some("virtio_pci"),
    );
    let hardware = check(&computer).hardware;
    assert_eq!(hardware.graphics, ["virtio_gpu"]);
    assert!(
        !hardware.firmware && hardware.microcode.is_none() && hardware.kernel_modules.is_empty()
    );
}

#[test]
fn disks_are_named_as_on_their_label_and_show_what_is_on_them() {
    let computer = Computer::new();
    computer.disk("sda", "Samsung SSD 860", TB);
    let esp = "E:ID_FS_TYPE=vfat\nE:ID_PART_ENTRY_TYPE=c12a7328-f81f-11d2-ba4b-00a0c93ec93b\n";
    computer.partition("sda", 1, 1 << 20, 100_000_000, esp);
    let windows = "E:ID_FS_TYPE=ntfs\nE:ID_PART_ENTRY_TYPE=ebd0a0a2-b9e5-4433-87c0-68b6b72699c7\n";
    computer.partition("sda", 2, 101 << 20, 600 * GB, windows);
    computer.partition(
        "sda",
        3,
        700 * GB,
        100 * GB,
        "E:ID_FS_TYPE=ext4\nE:ID_FS_LABEL_ENC=My\\x20photos\n",
    );
    let disk = computer.find("sda");
    assert_eq!(disk.model, "Samsung SSD 860");
    assert_eq!(disk.id, "/dev/disk/by-id/ata-Samsung_SSD_860_S1");
    let shown: Vec<(&str, &str, bool)> = disk
        .parts
        .iter()
        .map(|part| (part.name.as_str(), part.detail.as_str(), part.free))
        .collect();
    assert_eq!(
        shown,
        [
            ("Start files", "", false),
            ("Windows", "", false),
            ("Free", "", true),
            ("My photos", "Linux", false),
            ("Free", "", true)
        ]
    );
    assert_eq!(computer.disk("sdb", "Empty", TB).parts[0].name, "Free");
}

#[test]
fn disks_that_are_no_choice_say_why() {
    let computer = Computer::new();
    computer.disk("sda", "Good", TB);
    computer.disk("sdb", "Small", 16 * GB);
    computer.disk("sdc", "Locked", TB);
    computer.write("sys/block/sdc/ro", "1\n");
    computer.started_from("sdd", 4 << 30, 64 * GB);
    computer.disk("sde", "Mounted", TB);
    computer.partition("sde", 1, 1 << 20, 100 * GB, "E:ID_FS_TYPE=ext4\n");
    computer.mount("sde1", Path::new("/media/x y"), "ext4");
    // Btrfs hides the number of its device.
    computer.disk("sdf", "Btrfs", TB);
    computer.partition("sdf", 1, 1 << 20, 100 * GB, "E:ID_FS_TYPE=btrfs\n");
    computer.mount("sdf1", Path::new("/media/b"), "btrfs");
    // An empty card reader, and things that aren't disks.
    computer.disk("sdg", "Reader", 1 << 21);
    computer.write("sys/block/sdg/size", "0\n");
    for name in ["loop0", "zram0", "dm-0", "sr0"] {
        computer.write(&format!("sys/block/{name}/size"), "4000000000\n");
        computer.write(&format!("sys/block/{name}/dev"), "7:0\n");
        computer.write(&format!("sys/block/{name}/diskseq"), "99\n");
    }
    let list = disks::list(&computer.places).unwrap();
    let mut found: Vec<(&str, Option<Refusal>)> = list
        .iter()
        .map(|disk| (disk.model.as_str(), disk.refused))
        .collect();
    assert_eq!(found[0], ("Good", None), "what can be chosen comes first");
    found.sort_by_key(|(name, _)| *name);
    assert_eq!(
        found,
        [
            ("Btrfs", Some(Refusal::InUse)),
            ("Good", None),
            ("Locked", Some(Refusal::WriteProtected)),
            ("Mounted", Some(Refusal::InUse)),
            ("SanDisk Extreme", Some(Refusal::StartedFromIt)),
            ("Small", Some(Refusal::TooSmall)),
        ]
    );
    assert_eq!(Refusal::TooSmall.to_string(), "Too small. Doma needs 40 GB");
}

#[test]
fn images_can_only_go_to_drives_that_can_be_pulled_out() {
    let computer = Computer::new();
    computer.disk("sda", "Inside", TB);
    computer.started_from("sdb", 4 << 30, 64 * GB);
    computer.disk("sdc", "Stick", 16 * GB);
    computer.write("sys/block/sdc/removable", "1\n");
    let drives = usb::drives(&computer.places).unwrap();
    assert_eq!(
        drives
            .iter()
            .map(|drive| drive.model.as_str())
            .collect::<Vec<_>>(),
        ["Stick"]
    );
}

#[test]
fn looking_changes_nothing() {
    let computer = Computer::new();
    let disk = computer.disk("sda", "Samsung SSD 860", TB);
    let before = computer.fingerprint("sda");
    let installer = Installer::new(computer.places.clone()).unwrap();
    installer.check_hardware(&Job::quiet()).unwrap();
    installer.disks(&Job::quiet()).unwrap();
    assert_eq!(installer.step(), Step::Verify);
    assert_eq!(disk, computer.find("sda"));
    assert!(before == computer.fingerprint("sda"));
    assert!(computer.calls().is_empty());
}
