//! The most dangerous call of the installer (`crates/installer/src/danger.rs`) with the real programs, disko, LUKS and Btrfs, on
//! disks that exist only in this virtual machine. The disk has an old Linux in a storage pool that this system has open. While
//! somebody looks at those files, nothing is erased. Then it becomes an encrypted disk for Doma, and the other disk stays as it is.
//!
//! `crates/installer/examples/virtual_disks.rs` makes the call. `crates/installer/tests/steps.rs` has everything else that can go
//! wrong, with made-up programs.

use doma_machines::*;

/// The passphrase of that program, as somebody types it when the computer starts.
const PASSPHRASE: &str = r#"-n correct horse $(id) "battery" \n"#;

fn disk(serial: &str) -> String {
    let found = machine().succeed(format!("readlink -f /dev/disk/by-id/virtio-{serial}"));
    found.trim().into()
}

/// How many sectors of a disk were written since the start.
fn written(disk: &str) -> String {
    let name = disk.trim_start_matches("/dev/");
    let counted = machine().succeed(format!("cat /sys/block/{name}/stat"));
    let written = counted.split_whitespace().nth(6);
    written
        .unwrap_or_else(|| panic!("{disk}: {counted}"))
        .into()
}

pub fn test() {
    machine().start();
    machine().wait_for_unit("multi-user.target");
    let (target, other) = (disk("doma-test-target"), disk("doma-test-other"));
    let install = fact("program");

    subtest("An old Linux is on the disk, in a storage pool that this system has open");
    machine().succeed(format!(
        "parted -s {target} mklabel gpt mkpart old 1MiB 9GiB && udevadm settle && \
         pvcreate -ff -y {target}1 && vgcreate fedora {target}1 && lvcreate -y -L 2G -n root fedora && \
         mkfs.ext4 -q /dev/fedora/root && mkdir /old && mount /dev/fedora/root /old && echo mine > /old/letter && sync"
    ));
    let before = written(&other);

    subtest("Nothing is erased while somebody looks at the old files");
    machine().fail(&install);
    // Read from the disk again.
    machine().succeed("umount /old && mount -o ro /dev/fedora/root /old && grep mine /old/letter");
    machine().succeed("umount /old && test -e /dev/mapper/fedora-root");

    subtest("Then it is an encrypted disk with everything that a start looks for");
    let printed = machine().succeed(&install);
    let devices = printed.trim().lines().last().unwrap_or_default();
    let (main, boot) = devices
        .split_once(' ')
        .unwrap_or_else(|| panic!("these aren't two devices: {devices}"));
    machine().succeed("udevadm settle");
    for device in [main, boot] {
        let real = machine().succeed(format!("readlink -f {device}"));
        assert!(real.starts_with(&target), "{device} is {real}");
    }
    // Closed, and nothing is mounted any more.
    machine().fail("test -e /dev/mapper/doma");
    machine().fail(format!(
        "findmnt --noheadings --list --output SOURCE | grep {target}"
    ));
    let version = machine().succeed(format!("cryptsetup luksDump {main} | grep Version:"));
    assert_eq!(version.split_whitespace().nth(1), Some("2"));
    machine().succeed(format!(
        "printf %s {} | cryptsetup open --key-file - {main} doma",
        quote(PASSPHRASE)
    ));
    for (name, file) in [
        ("root", "cleared"),
        ("nix", "system"),
        ("persistent", "kept"),
        ("old-roots", "."),
    ] {
        machine().succeed(format!(
            "mkdir -p /check && mount -o subvol={name} /dev/mapper/doma /check && \
             test -e /check/{file} && test ! -e /check/leftover && umount /check"
        ));
    }
    machine().succeed(format!(
        "mount {boot} /check && test -e /check/kernel && umount /check"
    ));
    assert_eq!(written(&other), before, "the other disk was written to");
}
