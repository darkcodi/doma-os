//! Doma's menu with the versions, which the firmware starts before systemd-boot (`crates/boot-menu`): somebody chooses one,
//! nobody does, a version doesn't start, and the menu itself is broken. Whatever happens, the computer starts.

use doma_machines::updates::*;
use doma_machines::*;
use std::thread::sleep;

/// A panel as in many laptops.
const DISPLAY: &str = "-device VGA,edid=on,xres=1920,yres=1080";
const DESK: Color = [0x3a, 0x6e, 0xa5];
const FACE: Color = [0xd4, 0xd0, 0xc8];
const BLACK: Color = [0; 3];
const MENU: &str = "/boot/EFI/doma/menu.efi";

/// What a computer with these names in History writes down.
const WORDS: &str = "version 1 2026-12-19 18:20 Harbor
version 2 2026-12-20 09:12 System update
version 3 2026-12-21 21:40 Firefox and printing
version 4 2026-12-23 19:33 Set up my animation tools
version 5 2026-12-24 11:02 Warmer night light
version 6 2026-12-26 14:05 Remote sign-in
version 7 2026-12-26 17:48 System update
version 8 2026-12-26 18:02 Another greeter
";

/// What is on the display, by a few places that only one of them has in this color. The menus are only known at 150%.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shows {
    /// The dialog with the houses at night.
    Houses,
    /// The same at 100%, as the splash has it.
    SmallHouses,
    /// The menu, in one of the three looks.
    HousesMenu,
    WindowMenu,
    WholeMenu,
    /// White or grey letters on black.
    Text,
    Black,
    Other,
}

fn display(picture: &Picture) -> Shows {
    if (picture.width, picture.height) != (1920, 1080) {
        return Shows::Other;
    }
    let at = |x, y| picture.at(x, y);
    let ground = (at(4, 1000), at(1915, 1000));
    match (at(670, 740), at(670, 890), at(610, 760), at(4, 1075)) {
        _ if ground == (BLACK, BLACK) => match picture.colors().len() {
            1 => Shows::Black,
            _ => Shows::Text,
        },
        _ if ground != (DESK, DESK) => Shows::Other,
        (_, _, _, FACE) => Shows::WholeMenu,
        (_, FACE, _, _) => Shows::HousesMenu,
        (_, _, FACE, _) => Shows::WindowMenu,
        (FACE, _, _, _) => Shows::Houses,
        _ if at(770, 660) == FACE => Shows::SmallHouses,
        _ => Shows::Other,
    }
}

fn wait_for(wanted: Shows) {
    let mut last = None;
    wait_until(PATIENCE, &format!("{wanted:?} doesn't show"), || {
        let Some(picture) = machine().try_pixels() else {
            return false;
        };
        let now = display(&picture);
        if Some(now) != last {
            machine().log(&format!("the display shows {now:?}, {picture:?}"));
            last = Some(now);
        }
        now == wanted
    });
}

/// The last picture stays until the firmware begins, and it can be the one that a test waits for.
fn restart() {
    machine().send_command("sync; systemctl --no-block reboot");
    wait_until(PATIENCE, "the computer doesn't restart", || {
        let picture = machine().try_pixels();
        picture.is_some_and(|picture| matches!(display(&picture), Shows::Black | Shows::Text))
    });
}

/// Waits until the computer can be used, and says which version it is.
fn runs() -> u32 {
    machine().reconnect();
    started_after(0);
    // systemd-boot has written down what it has started.
    let entry = "tail -c +5 /sys/firmware/efi/efivars/LoaderEntrySelected-4a67b082-0a4c-41cf-b6c7-440b29bb8c4f";
    let entry = machine().succeed(format!("{entry} | tr -d '\\0'"));
    let menu = boot_menu();
    let found = menu
        .iter()
        .find(|(_, (id, _))| entry.trim() == format!("{id}.conf"));
    *found
        .unwrap_or_else(|| panic!("{entry} isn't one of {menu:?}"))
        .0
}

/// What the menu has written down about itself.
fn state() -> String {
    let state = machine().succeed("cat /boot/EFI/doma/state");
    state.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// All of them are good, as if each had been started once.
fn prove_all() {
    machine().succeed(
        "cd /boot/loader/entries && for one in *+*.conf; do [ ! -e \"$one\" ] || mv \"$one\" \"${one%%+*}.conf\"; done; sync",
    );
}

/// Keeps a picture, once the firmware has drawn all of it.
fn settled(name: &str) {
    let mut before = machine().pixels();
    wait_until(PATIENCE, "the picture doesn't come to rest", || {
        sleep(Duration::from_millis(100));
        let now = machine().pixels();
        let rests = now == before;
        before = now;
        rests
    });
    machine().save(&before, name);
}

/// Everything that shows until the dialog goes, each picture once.
fn film() -> Vec<Picture> {
    let begin = Instant::now();
    let mut pictures: Vec<Picture> = Vec::new();
    let mut houses = false;
    while begin.elapsed() < Duration::from_secs(40) {
        let Some(now) = machine().try_pixels() else {
            continue;
        };
        let shows = display(&now);
        // While a driver takes over the display, it has another size for a moment.
        // Behind Plymouth is only what stands in for the greeter, and that draws nothing.
        if houses && shows == Shows::Black && pictures.iter().any(is_plymouth) {
            break;
        }
        houses |= shows == Shows::SmallHouses;
        if pictures.last() != Some(&now) {
            let seconds = begin.elapsed().as_secs_f32();
            machine().log(&format!("{seconds:6.2} s: {shows:?}, {now:?}"));
            pictures.push(now);
            if pictures.len() <= 40 {
                let name = format!("start-{:02}", pictures.len());
                machine().save(&pictures[pictures.len() - 1], &name);
            }
        }
        sleep(Duration::from_millis(20));
    }
    pictures
}

/// The dialog of the splash at 100%.
const DIALOG: [usize; 4] = [758, 401, 404, 279];

/// Only this one names the keyboard, on a small sign in the color of a title bar.
fn is_plymouth(picture: &Picture) -> bool {
    display(picture) == Shows::SmallHouses
        && picture.at(DIALOG[0] + 21, DIALOG[1] + 244) == [0x0a, 0x24, 0x6a]
}

/// The title, the houses and the line below them, which the menu and the splash both have.
fn head(picture: &Picture) -> Picture {
    let [x, y, width, _] = DIALOG;
    picture.part(x, y, width, 119)
}

fn far(one: &Picture, other: &Picture) -> u8 {
    let bytes = one.bytes.iter().zip(&other.bytes);
    bytes
        .map(|(one, other)| one.abs_diff(*other))
        .max()
        .unwrap_or(0)
}

pub fn test() {
    let (good, bad, newer) = (fact("good"), fact("bad"), fact("newer"));
    qemu_options(Some(DISPLAY));
    first_version_proves_itself();

    subtest("Six versions, with the names that History has for them");
    machine().write_file("/var/lib/doma/activation/versions", WORDS.as_bytes());
    for system in [&newer, &good, &newer, &good, &newer] {
        install(system);
    }
    prove_all();
    let words = machine().succeed("cat /boot/EFI/doma/menu.conf");
    assert!(
        words.contains("Remote sign-in") && words.contains("computer vm"),
        "{words}"
    );

    subtest("What shows today: the menu of systemd-boot");
    machine().succeed("bootctl set-timeout-oneshot 60");
    restart();
    wait_for(Shows::Text);
    sleep(Duration::from_secs(2));
    machine().screenshot("menu-today");
    machine().send_key("ret");
    assert_eq!(runs(), 6);

    subtest("Doma's menu goes before it, and systemd-boot stays on the list of the firmware");
    // What an installed computer has, and the disk of a test was made without a firmware.
    machine().succeed("bootctl install");
    // Twice, because every new version does it again.
    for _ in 0..2 {
        machine().succeed(format!("{} --register", fact("install")));
    }
    let list = machine().succeed("efibootmgr");
    machine().log(&list);
    let order = list
        .lines()
        .find_map(|line| line.strip_prefix("BootOrder: "))
        .unwrap_or_default();
    let names: Vec<&str> = order
        .split(',')
        .filter_map(|number| {
            list.lines()
                .find_map(|line| line.strip_prefix(&format!("Boot{number}* ")))
        })
        .map(|line| line.split('\t').next().unwrap_or_default())
        .collect();
    assert_eq!(names[..2], ["Doma", "Linux Boot Manager"], "{list}");

    subtest("Without a key, the newest version starts, and the picture stays");
    // As large as Plymouth has it, which only asks the display.
    machine().succeed("sed -i '/^scale /d' /boot/EFI/doma/menu.conf");
    restart();
    let pictures = film();
    assert_eq!(runs(), 6);
    let now = state();
    assert!(now.starts_with("stuck 0 last nixos-"), "{now}");
    machine().log(&format!("the menu says: {now}"));
    let first = pictures
        .iter()
        .position(|picture| display(picture) == Shows::SmallHouses);
    let splash = pictures.iter().position(is_plymouth);
    let (first, splash) = (first.expect("no menu"), splash.expect("no splash"));
    let away = far(&head(&pictures[first]), &head(&pictures[splash]));
    assert!(
        away <= 2,
        "the splash has other houses than the menu: a color is {away} away"
    );
    let between = pictures[first..splash]
        .iter()
        .filter(|picture| display(picture) != Shows::SmallHouses);
    log(&format!(
        "{} other pictures between the menu and the splash",
        between.count()
    ));
    // Nothing that was said to systemd-boot is left for the next start.
    machine().succeed(
        "! ls /sys/firmware/efi/efivars | grep -E 'LoaderEntryOneShot|LoaderConfigTimeout'",
    );
    log(&machine().succeed("systemd-analyze time"));

    // With its size again.
    machine().succeed(fact("install"));
    for (look, shows) in [
        ("window", Shows::WindowMenu),
        ("whole", Shows::WholeMenu),
        ("houses", Shows::HousesMenu),
    ] {
        subtest(format!("Space opens it: {look}"));
        machine().succeed(format!(
            "sed -i 's/^look .*/look {look}/' /boot/EFI/doma/menu.conf"
        ));
        restart();
        wait_for(Shows::Houses);
        settled("menu-quiet");
        machine().send_key("spc");
        wait_for(shows);
        settled(&format!("menu-{look}"));
        if look == "houses" {
            break;
        }
        machine().send_key("ret");
        assert_eq!(runs(), 6);
    }

    subtest("The oldest version starts, and only this one time");
    machine().send_key("end");
    machine().send_key("up");
    machine().send_key("down");
    sleep(Duration::from_secs(1));
    machine().screenshot("menu-chosen");
    machine().send_key("ret");
    assert_eq!(runs(), 1);
    assert_eq!(running(), good);
    restart();
    assert_eq!(runs(), 6);
    assert_eq!(running(), newer);

    subtest(
        "A version without a greeter has its three tries behind the menu, too, and then gives way",
    );
    install(&bad);
    let others: Vec<(u32, &str)> = (1..7).map(|number| (number, "")).collect();
    tries_are(&[&others[..], &[(7, "+3")]].concat());
    restart();
    for (counter, picture) in [("+2-1", ""), ("+1-2", "menu-again"), ("+0-3", "")] {
        if !picture.is_empty() {
            // After a start that failed, it opens by itself, and goes on by itself.
            wait_for(Shows::HousesMenu);
            settled(picture);
        }
        machine().reconnect();
        assert_eq!(running(), bad, "with {counter}");
        tries_are(&[&others[..], &[(7, counter)]].concat());
        machine().wait_for_console_text("The greeter didn't start with this version", PATIENCE);
    }
    wait_for(Shows::HousesMenu);
    settled("menu-trouble");
    machine().reconnect();
    started_after(3);
    assert_eq!(running(), newer);
    tries_are(&[&others[..], &[(7, "+0-3")]].concat());
    // It has been said once.
    restart();
    assert_eq!(runs(), 6);

    subtest("A version whose kernel is broken gives way, too");
    machine().succeed(
        "head --bytes=1M /dev/urandom > /boot/EFI/nixos/broken.efi && cd /boot/loader/entries && sed -e 's/Generation 6/Generation 8/' -e 's#^linux .*#linux /EFI/nixos/broken.efi#' \
         \"$(grep -l 'Generation 6 ' *.conf)\" > nixos-broken+1.conf",
    );
    restart();
    machine().reconnect();
    started_after(0);
    assert_eq!(running(), newer);
    machine()
        .succeed("cd /boot/loader/entries && ls nixos-broken+0-1.conf && rm nixos-broken+0-1.conf");

    subtest("Without the menu, and with a broken one, the computer starts as before");
    let install_menu = || machine().succeed(fact("install"));
    for breaks in [
        format!("rm {MENU}"),
        format!("truncate --size=100000 {MENU}"),
        format!("head --bytes=300000 /dev/urandom > {MENU}"),
    ] {
        machine().succeed(&breaks);
        restart();
        assert_eq!(runs(), 6, "after {breaks}");
    }
    install_menu();

    subtest("A menu that ends in the middle hands over to systemd-boot");
    machine().copy_to(fact("breakable").as_ref(), MENU);
    machine().succeed("echo panic > /boot/EFI/doma/trouble");
    restart();
    assert_eq!(runs(), 6);
    assert!(state().starts_with("stuck 1"), "{}", state());

    subtest("One that hangs is ended by the watchdog, and then stays away");
    machine().succeed("echo hang > /boot/EFI/doma/trouble");
    restart();
    let begin = Instant::now();
    assert_eq!(runs(), 6);
    machine().log(&format!(
        "back after {:.0} s without anybody",
        begin.elapsed().as_secs_f32()
    ));
    assert!(state().starts_with("stuck 2"), "{}", state());
    restart();
    assert_eq!(runs(), 6);

    subtest("Once it is installed again, it is back");
    install_menu();
    machine().succeed("rm /boot/EFI/doma/trouble");
    restart();
    wait_for(Shows::Houses);
    assert_eq!(runs(), 6);
    assert!(state().starts_with("stuck 0"), "{}", state());
}
