//! From another Linux to Doma without a USB drive (docs/INSTALLER.md, "Without a USB drive"), on a laptop with 8 GB of memory.
//! The other Linux keeps its files on the only disk. Trying Doma leaves them there, and installing replaces them.

use doma_machines::installer::*;
use doma_machines::*;
use std::time::Duration;

const OF_THE_DISK: &str = "open sesame";
/// Mounts the image in the other Linux.
const MOUNT: &str = "mkdir -p /drive && mount -o ro,loop";

/// What the owner types into the other Linux.
fn with_the_script(choice: &str) {
    machine().succeed(format!("{MOUNT} {}/doma.iso /drive", fact("image")));
    machine().send_command(&format!(
        "echo | bash /drive/start-from-linux.sh {choice} >&2 &"
    ));
    doma_comes();
}

/// What Try Doma does after the password. Its window is gone, because its person was signed out.
fn with_the_app() {
    let app = fact("app");
    let image = format!("{app}/doma-0.0.0.iso");
    let order =
        format!(r#"{{"start":{{"has_saved":true,"clicked_start":true,"image":"{image}"}}}}"#);
    // A process that ends soon plays the session.
    let go = r#"{"go":{"signed-out":{"leader":%s}}}"#;
    machine().send_command(&format!(
        "sleep 20 & printf '{order}\\n{go}\\n' $! | {app}/doma-try --start >&2 &"
    ));
    doma_comes();
}

/// Everything from here on is Doma's live desktop.
fn doma_comes() {
    // It reads the whole image first: four minutes on an idle computer, and more than ten while others build on it. The start
    // itself is quick.
    let reads = Duration::from_secs(25 * 60);
    machine().wait_for_console_text("Starting new kernel", reads);
    machine().reconnect();
    desktop_is_up(VISITOR);
    wait_for_window_of(VISITOR, "taskbar");
    machine().succeed("test -e /iso/nix-store.squashfs");
    let room = machine().succeed("free --mega; losetup --list; df -h / /run /nix/.rw-store");
    machine().log(&room);
    // The installer writes the boot entry there.
    machine().succeed("ls /sys/firmware/efi/efivars | grep -q BootOrder");
}

fn files_of_the_other_linux() -> Vec<String> {
    let listed = machine().succeed("ls /var/tmp");
    listed.split_whitespace().map(String::from).collect()
}

pub fn test() {
    let installed = machine_named("machine");
    at(&machine_named("linux"));

    subtest("Another Linux has its files on the disk");
    machine().start();
    machine().wait_for_unit("multi-user.target");
    machine().succeed(
        "mkfs.ext4 -q /dev/vda && mount /dev/vda /var/tmp && echo mine > /var/tmp/letter.txt && sync",
    );

    subtest("It says what is wrong, and changes nothing");
    machine().succeed(format!("{MOUNT} {}/doma.iso /drive", fact("image")));
    let said = machine().fail("runuser -u nobody -- bash /drive/start-from-linux.sh 2>&1");
    assert!(said.contains("sudo"), "{said}");
    let said = machine().fail("bash /drive/start-from-linux.sh everything 2>&1");
    assert!(said.contains("Usage"), "{said}");
    let said = machine().fail("TMPDIR=/run bash /drive/start-from-linux.sh 2>&1 < /dev/null");
    assert!(said.contains("MB left"), "{said}");
    assert_eq!(files_of_the_other_linux(), ["letter.txt", "lost+found"]);
    machine().succeed("umount /drive");

    subtest("Try Doma from memory with the app, and the disk keeps everything");
    with_the_app();
    photo("01-try");
    disk_is_untouched();
    machine().crash();
    machine().start();
    machine().wait_for_unit("multi-user.target");
    machine().succeed("mount /dev/vda /var/tmp");
    assert_eq!(files_of_the_other_linux(), ["letter.txt", "lost+found"]);
    assert_eq!(machine().succeed("cat /var/tmp/letter.txt"), "mine\n");

    with_the_script("install");
    install_doma(&fact("passphrase"), OF_THE_DISK);

    subtest("The computer starts Doma from its disk");
    at(&installed);
    machine().start();
    asked_for_passphrase();
    open_the_disk(OF_THE_DISK);
    first_sign_in();
    photo("08-signed-in");
    let kinds = machine().succeed("lsblk --noheadings --output FSTYPE /dev/vda");
    assert!(kinds.contains("crypto_LUKS"), "{kinds}");
    assert_eq!(
        amber("cat Documents/tips.txt Documents/private.txt"),
        "save often\na letter only for me\n"
    );
    let failed = machine().succeed("systemctl list-units --failed --no-legend --plain");
    assert_eq!(failed.trim(), "");
}
