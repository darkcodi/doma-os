//! From another Linux to Doma without a USB drive (docs/INSTALLER.md, "Without a USB drive"): the part of Try Doma that runs with
//! all rights puts an image into memory and hands the computer over. The other Linux keeps its files on the only disk, and
//! nothing touches them.
//!
//! The image has no desktop, because a real one takes minutes to load. `install.rs` starts one from a drive, and everything that
//! Try Doma decides before is in `apps/try/tests`.

use doma_machines::installer::disk_is_untouched;
use doma_machines::*;

pub fn test() {
    machine().start();
    machine().wait_for_unit("multi-user.target");
    machine().succeed(
        "mkfs.ext4 -q /dev/vda && mount /dev/vda /var/tmp && echo mine > /var/tmp/letter.txt && sync",
    );

    subtest("Try Doma puts the image into memory and hands the computer over");
    let app = fact("app");
    let order = format!(
        r#"{{"start":{{"has_saved":true,"clicked_start":true,"image":"{app}/doma-0.0.0.iso"}}}}"#
    );
    // It stops if whoever asked is gone, so this one stays until the end.
    machine().send_command(&format!(
        r#"{{ printf '%s\n' '{order}' '{{"go":"now"}}'; sleep infinity; }} | {app}/doma-try --start >&2 &"#
    ));
    machine().wait_for_console_text("Starting new kernel", PATIENCE);
    machine().reconnect();

    subtest("The other system runs from memory, and the disk has everything");
    let backing = machine().succeed("losetup --list --noheadings --output BACK-FILE");
    assert!(backing.contains("/doma.iso"), "{backing}");
    machine().succeed("test -e /iso/nix-store.squashfs");
    machine().wait_for_file("/dev/vda", SOON);
    // The installer writes the boot entry there.
    machine().succeed("ls /sys/firmware/efi/efivars | grep -q BootOrder");
    disk_is_untouched();
    let letter = machine().succeed(
        "mkdir -p /old && mount -t ext4 -o ro,noload /dev/vda /old && cat /old/letter.txt",
    );
    assert_eq!(letter, "mine\n");
}
