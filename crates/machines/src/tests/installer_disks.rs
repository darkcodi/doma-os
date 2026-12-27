//! The dangerous calls of the installer (`crates/installer/src/danger.rs`) with the real programs: disko, LUKS, Btrfs, loop
//! devices and a USB drive, on disks that exist only in this virtual machine.
//!
//! `crates/installer/examples/virtual_disks.rs` makes the calls, and here is what has to be true after each of them.

use doma_machines::*;

/// The passphrase of that program, as somebody types it when the computer starts.
const PASSPHRASE: &str = r#"-n correct horse $(id) "battery" \n"#;

/// Makes a call. Returns the last line that it printed.
fn run(words: &str) -> String {
    let printed = machine().succeed(format!("{} {words}", fact("program")));
    printed.trim().lines().last().unwrap_or_default().into()
}

/// The same for a call that has to say no.
fn refuses(words: &str) {
    machine().fail(format!("{} {words}", fact("program")));
}

fn disk(serial: &str) -> String {
    let found = machine().succeed(format!("readlink -f /dev/disk/by-id/virtio-{serial}"));
    found.trim().into()
}

/// What `install` has left on the disk `target`. `devices` are its large partition and the one to start from.
fn check(target: &str, devices: &str, encrypted: bool) {
    let (main, boot) = devices
        .split_once(' ')
        .unwrap_or_else(|| panic!("these aren't two devices: {devices}"));
    machine().succeed("udevadm settle");
    for device in [main, boot] {
        let real = machine().succeed(format!("readlink -f {device}"));
        assert!(real.starts_with(target), "{device} is {real}");
    }
    // Closed, and nothing is mounted any more.
    machine().fail("test -e /dev/mapper/doma");
    machine().fail(format!(
        "findmnt --noheadings --list --output SOURCE | grep {target}"
    ));
    let mut files = main;
    if encrypted {
        let version = machine().succeed(format!("cryptsetup luksDump {main} | grep Version:"));
        assert_eq!(version.split_whitespace().nth(1), Some("2"));
        machine().succeed(format!(
            "printf %s {} | cryptsetup open --key-file - {main} doma",
            quote(PASSPHRASE)
        ));
        files = "/dev/mapper/doma";
    }
    for (name, file) in [
        ("root", "cleared"),
        ("nix", "system"),
        ("persistent", "kept"),
        ("old-roots", "."),
    ] {
        machine().succeed(format!(
            "mkdir -p /check && mount -o subvol={name} {files} /check && test -e /check/{file}"
        ));
        machine().fail("test -e /check/leftover");
        machine().succeed("umount /check");
    }
    machine().succeed(format!(
        "mount {boot} /check && test -e /check/kernel && umount /check"
    ));
    if encrypted {
        machine().succeed("cryptsetup close doma");
    }
}

pub fn test() {
    machine().start();
    machine().wait_for_unit("multi-user.target");
    let (target, usb) = (disk("doma-test-target"), disk("doma-test-usb"));
    let image_is_there = format!("cmp -n $(stat -c %s /tmp/doma.iso) /tmp/doma.iso {usb}");
    let one_partition =
        format!("parted -s {target} mklabel gpt mkpart old 1MiB 9GiB && udevadm settle");

    subtest("An image goes to the drive byte for byte");
    machine().succeed("mkdir /tmp/image /iso; head -c 20M /dev/urandom > /tmp/image/system");
    machine().succeed("xorriso -as mkisofs -quiet -V DOMA -o /tmp/doma.iso /tmp/image");
    run("write-image /tmp/doma.iso");
    machine().succeed(&image_is_there);
    // A drive that somebody uses is left alone.
    machine().succeed(format!("mount -o ro {usb} /iso"));
    refuses("write-image /tmp/doma.iso");

    subtest("Downloads go behind the image, and are still there later");
    let room = run("make-room 500000000");
    machine().succeed(format!("echo part > {room}/part"));
    machine().succeed(format!("umount {room}"));
    // The loop device went away together with the mount.
    machine().succeed(r#"test -z "$(losetup --list --noheadings)""#);
    run("make-room 500000000");
    machine().succeed(format!("grep part {room}/part"));
    machine().succeed(format!("umount {room}"));
    machine().succeed(&image_is_there);
    refuses("make-room 5000000000");

    subtest("Encrypted, on a disk with somebody's files");
    machine().succeed(&one_partition);
    machine().succeed(format!("mkfs.ext4 -q {target}1"));
    machine().succeed(format!("mkdir -p /check && mount {target}1 /check"));
    // Not while it is in use.
    refuses("install encrypted");
    machine().succeed("umount /check");
    check(&target, &run("install encrypted"), true);

    subtest("Again after an attempt that broke off in the middle");
    run("break-off");
    machine().succeed("findmnt /run/doma-target/persistent");
    machine().succeed("test -e /dev/mapper/doma");
    check(&target, &run("install encrypted"), true);

    subtest("Without encryption");
    check(&target, &run("install open"), false);
    machine().succeed("test ! -e /run/doma-installer/passphrase");

    subtest("Over an old Linux whose storage pool this system has opened by itself");
    machine().succeed(format!("wipefs -a {target}* && {one_partition}"));
    machine().succeed(format!(
        "pvcreate -ff -y {target}1 && vgcreate fedora {target}1 && lvcreate -y -L 2G -n root fedora"
    ));
    machine().succeed("mkfs.ext4 -q /dev/fedora/root && sync");
    machine().shutdown();
    machine().start();
    machine().wait_for_unit("multi-user.target");
    let target = disk("doma-test-target");
    machine().wait_until_succeeds("test -e /dev/mapper/fedora-root");
    // Not while somebody looks at their old files.
    machine().succeed("mkdir -p /check && mount /dev/mapper/fedora-root /check");
    refuses("install encrypted");
    machine().succeed("umount /check && test -e /dev/mapper/fedora-root");
    check(&target, &run("install encrypted"), true);
}
