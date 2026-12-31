//! Doma's menu with the versions, which the firmware starts before systemd-boot (`crates/boot-menu`): an update brings it,
//! somebody chooses an older version for one start, and after that the newest one starts without anybody.
//!
//! What happens if the menu is broken is in `boot_fallback.rs`. How it gets onto the disk, whatever goes wrong on the way, is in
//! `crates/fakes/tests/boot_menu.rs`, and what it shows is tested in `crates/boot-menu`.

use doma_machines::menu::*;
use doma_machines::updates::*;
use doma_machines::*;

/// A panel as in many laptops.
const DISPLAY: &str = "-device VGA,edid=on,xres=1920,yres=1080";

/// Everything on the partition that the menu has nothing to do with, and that no update changes.
fn of_others() -> String {
    machine().succeed(
        "cd /boot && find . -type f ! -path './EFI/doma/*' ! -path './EFI/nixos/*' ! -path './loader/*' -exec sha256sum {} + | sort -k 2",
    )
}

/// The start is over: what was said to systemd-boot is gone, so the next one is a start like any other.
fn nothing_is_left() {
    machine().succeed(
        "! ls /sys/firmware/efi/efivars | grep -E 'LoaderEntryOneShot|LoaderConfigTimeout'",
    );
}

pub fn test() {
    let (good, newer) = (fact("good"), fact("newer"));
    qemu_options(Some(DISPLAY));
    machine().start_and_let_it_restart();
    started_after(1);
    assert_eq!(running(), good);
    all_marked_good();

    subtest("An update brings the menu, right before systemd-boot, which stays as it is");
    machine()
        .succeed("bootctl install && mkdir /boot/EFI/other && echo theirs > /boot/EFI/other/file");
    let (list, others) = (firmware(), of_others());
    assert_eq!(list[0], "Linux Boot Manager");
    assert!(others.contains("EFI/BOOT/BOOTX64.EFI"), "{others}");
    machine().fail("ls /boot/EFI/doma");
    install(&newer, "next-boot");
    assert_eq!(firmware(), [&["Doma".to_owned()], &list[..]].concat());
    assert_eq!(of_others(), others);

    subtest("Space opens it, and the older version starts");
    restart_into_the_firmware();
    wait_for(Shows::Houses(150));
    machine().send_key("spc");
    wait_for(Shows::Menu(150));
    // From the newest one, which would start by itself.
    machine().send_key("down");
    settled("menu");
    machine().send_key("ret");
    machine().reconnect();
    started();
    assert_eq!((began_with().as_str(), running()), ("Doma", good));
    nothing_is_left();

    subtest("Without a key, the newest one starts, so that was for one time only");
    restart_into_the_firmware();
    machine().reconnect();
    started();
    assert_eq!((began_with().as_str(), running()), ("Doma", newer));
    nothing_is_left();
    let state = menu_state();
    assert!(state.starts_with("stuck 0 last nixos-"), "{state}");
}
