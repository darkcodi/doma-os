//! Acceptance test 8 in docs/TESTING.md, "Install offline": from an image on a USB drive to a computer with its own Doma. The
//! computer has an empty disk, no network adapter and nothing of this computer's Nix store. Its owner tries Doma, clicks
//! through the installer, restarts without the drive, and signs in.

use doma_machines::installer::*;
use doma_machines::*;

const OF_THE_DISK: &str = "open sesame";
/// The wallpaper: its upper and its lower half.
const WALLPAPER: [[u8; 3]; 2] = [[200, 80, 40], [30, 110, 90]];
/// The marked line of the boot menu. Nothing else there has this blue.
const MARK: [u8; 3] = [0x0a, 0x24, 0x6a];

/// The drive is in the computer from its next start on.
fn plug_in() {
    let image = fact("image");
    qemu_options(Some(&format!(
        "-device qemu-xhci,id=ports -drive if=none,id=stick,format=raw,readonly=on,file={image}/doma.iso \
         -device usb-storage,bus=ports.0,drive=stick,removable=on,bootindex=1"
    )));
}

/// How far down the marked line of the boot menu is.
fn marked() -> Option<usize> {
    let picture = machine().pixels();
    (0..picture.height).find(|row| picture.at(picture.width / 2, *row) == MARK)
}

/// Waits until a line below this one is marked. The menu goes on by itself after ten seconds, and reading text from a picture
/// takes longer than that.
fn wait_for_mark(below: Option<usize>) -> Option<usize> {
    let mut row = None;
    let problem = format!("no boot menu, or its mark stays at {below:?}");
    wait_until(SOON, &problem, || {
        row = marked();
        row > below
    });
    row
}

fn start_live(choice: &str) {
    machine().start();
    let first = wait_for_mark(None);
    if choice == "Install Doma" {
        machine().send_key("down");
        wait_for_mark(first);
    }
    let word = choice.split(' ').next().unwrap_or(choice);
    machine().screenshot(&format!("menu-{}", word.to_lowercase()));
    machine().send_key("ret");
    desktop_is_up(VISITOR);
    wait_for_window_of(VISITOR, "taskbar");
    assert_eq!(machine().succeed("ls /sys/class/net").trim(), "lo");
}

/// The wallpaper comes after the taskbar, on a busy computer some seconds later. Until then, the text of the start shows.
fn wallpaper_is_there() {
    let mut said = String::new();
    wait_until(SOON, "the wallpaper isn't there", || {
        screen_settles();
        let picture = machine().pixels();
        let some: Vec<_> = picture.pixels().step_by(97).collect();
        let alike = WALLPAPER.map(|color| {
            let is_alike =
                |pixel: &&[u8; 3]| pixel.iter().zip(color).all(|(a, b)| a.abs_diff(b) < 8);
            some.iter().filter(is_alike).count()
        });
        let now = format!("{alike:?} of {} pixels are {WALLPAPER:?}", some.len());
        if now != said {
            machine().log(&now);
            said = now;
        }
        alike.iter().all(|alike| alike * 5 > some.len())
    });
}

/// Where sessions of this person look for them.
fn programs_are_there(user: &str) {
    for program in ["hello", "foot"] {
        let place = format!("/etc/profiles/per-user/{user}/bin/{program}");
        let found = machine().succeed(format!("readlink -f {place}"));
        assert_eq!(found.trim(), format!("{}/bin/{program}", fact(program)));
    }
}

pub fn test() {
    plug_in();

    subtest("Try Doma shows the desktop, and leaves the disk alone");
    start_live("Try Doma");
    wallpaper_is_there();
    photo("01-try");
    programs_are_there(VISITOR);
    disk_is_untouched();
    machine().crash();

    start_live("Install Doma");
    install_doma(OF_THE_DISK);

    subtest("Without the drive, the computer asks for the passphrase and starts from its disk");
    qemu_options(None);
    machine().start();
    asked_for_passphrase();
    machine().screenshot("08-passphrase");
    open_the_disk(OF_THE_DISK);
    first_sign_in();
    wallpaper_is_there();
    photo("09-signed-in");

    subtest("Everything is as on the computer that made the image");
    machine().succeed("test ! -e /iso");
    let kinds = machine().succeed("lsblk --noheadings --output FSTYPE /dev/vda");
    assert!(kinds.contains("crypto_LUKS"), "{kinds}");
    programs_are_there("amber");
    let said = amber(format!("{APPS}/bin/hello"));
    assert!(said.contains("Hello, world!"), "{said}");
    machine().succeed("systemctl is-active cups.socket");
    assert_eq!(amber("cat Documents/tips.txt"), "save often\n");
    let sum = amber("sha256sum .config/doma/hosts/*/assets/two-colors.png");
    assert_eq!(sum.split(' ').next(), Some(&*fact("colors")));
    assert_eq!(
        amber("git -C .config/doma log --format=%s").trim(),
        "Install Doma"
    );
    subtest("It has started with the menu, which has the name of this version by now");
    machine().log(&machine().succeed(
        "ls -l /boot/EFI /boot/EFI/doma /tmp; efibootmgr; cat /boot/EFI/doma/menu.conf || true",
    ));
    assert_eq!(began_with(), "Doma");
    machine().wait_until_succeeds_within(
        "grep -E '^version 1 .* Install Doma$' /boot/EFI/doma/menu.conf",
        PATIENCE,
    );
    let failed = machine().succeed("systemctl list-units --failed --no-legend --plain");
    assert_eq!(failed.trim(), "");

    subtest("Without a network, apps come and go, and the system stays as it is");
    let system = running();
    // Its files are on the disk, because every system has it. Most others have a manual as well, and systems leave that out.
    machine().fail(format!("test -e {APPS}/bin/time"));
    write_apps(&["hello", "time"]);
    has_program("time", true, APP);
    has_program("foot", false, APP);
    has_apps(&["hello", "time"], APP);
    write_apps(&["hello", "foot"]);
    has_program("time", false, APP);
    has_program("foot", true, APP);
    programs_are_there("amber");
    has_apps(&["hello", "foot"], APP);
    assert_eq!(running(), system);
}
