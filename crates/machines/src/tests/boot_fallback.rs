//! A computer starts by itself, also if Doma's menu before the start is broken (`crates/boot-menu`). One start here has as much
//! trouble as fits into it: what isn't a program, a menu that ends in the middle, and a version with a broken kernel. Each of
//! them alone would leave a computer that doesn't start.
//!
//! A menu that hangs is in `boot_hang.rs`. When the menu stays away and when it comes back is tested in
//! `crates/boot-menu/src/trust.rs`, and that the script puts it right before systemd-boot in `crates/fakes/tests/boot_menu.rs`.

use doma_machines::menu::*;
use doma_machines::*;

pub fn test() {
    has_a_menu_with("panic");

    subtest("What isn't a program comes first, as if the menu were damaged");
    // The firmware tries it, and goes on with the next on its list.
    machine().succeed(
        "head --bytes=300000 /dev/urandom > /boot/EFI/broken.efi && \
         partition=$(findmnt --noheadings --types vfat --output SOURCE --mountpoint /boot) && \
         efibootmgr --quiet --create --label Broken --loader '\\EFI\\broken.efi' \
           --disk /dev/$(lsblk --noheadings --nodeps --output PKNAME $partition) \
           --part $(cat /sys/class/block/$(basename $partition)/partition)",
    );
    assert_eq!(firmware()[..3], ["Broken", "Doma", "Linux Boot Manager"]);

    subtest("The version that starts by default has a broken kernel, and one try left");
    machine().succeed(
        "head --bytes=1M /dev/urandom > /boot/EFI/nixos/broken.efi && cd /boot/loader && \
         sed 's#^linux .*#linux /EFI/nixos/broken.efi#' entries/nixos-*.conf > entries/nixos-broken+1.conf && \
         sed -i 's/^preferred .*/preferred nixos-broken.conf/' loader.conf && grep -x 'preferred nixos-broken.conf' loader.conf",
    );

    subtest("The computer starts all the same");
    restart_into_the_firmware();
    machine().reconnect();
    // Only the start that works gets as far as to make a root.
    started();
    assert_eq!(running(), fact("good"));
    // The firmware has seen the first one, and has gone on to the menu.
    assert_eq!(began_with(), "Doma");
    // The menu got stuck once, and still led to systemd-boot. That has started the computer again because of the kernel, and
    // this time, the menu stayed away.
    let state = menu_state();
    assert!(state.starts_with("stuck 1 rested"), "{state}");
    machine().succeed("ls /boot/loader/entries/nixos-broken+0-1.conf");
}
