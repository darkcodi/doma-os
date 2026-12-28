//! Doma's menu with the versions, which the firmware starts before systemd-boot (`crates/boot-menu`): it comes with an update,
//! somebody chooses a version, nobody does, a version doesn't start, and it is turned off again. And everything that can go
//! wrong with it on the way. Whatever happens, the computer starts by itself.

use doma_machines::updates::*;
use doma_machines::*;
use std::thread::sleep;

/// A panel as in many laptops.
const DISPLAY: &str = "-device VGA,edid=on,xres=1920,yres=1080";
const DESK: Color = [0x3a, 0x6e, 0xa5];
const FACE: Color = [0xd4, 0xd0, 0xc8];
const BLACK: Color = [0; 3];
const MENU: &str = "/boot/EFI/doma/menu.efi";

/// What the versions are called in History, and when each was made.
const NAMES: [(&str, &str); 6] = [
    ("Harbor", "2026-12-19 18:20"),
    ("System update", "2026-12-20 09:12"),
    ("Firefox and printing", "2026-12-21 21:40"),
    ("Set up my animation tools", "2026-12-23 19:33"),
    ("Warmer night light", "2026-12-24 11:02"),
    ("Remote sign-in", "2026-12-26 14:05"),
];

/// What is on the display, by a few places that only one of them has in this color. The menu is only known at 150%.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shows {
    /// The dialog with the houses at night.
    Houses,
    /// The same at 100%, as the splash has it.
    SmallHouses,
    /// The menu, below the houses.
    Menu,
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
    match (at(670, 740), at(670, 890)) {
        _ if ground == (BLACK, BLACK) => match picture.colors().len() {
            1 => Shows::Black,
            _ => Shows::Text,
        },
        _ if ground != (DESK, DESK) => Shows::Other,
        (_, FACE) => Shows::Menu,
        (FACE, _) => Shows::Houses,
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

/// What the firmware has on its list, in its order.
fn firmware() -> Vec<String> {
    let list = machine().succeed("efibootmgr");
    let line = |begin: &str| list.lines().find_map(|line| line.strip_prefix(begin));
    let order = line("BootOrder: ").unwrap_or_default();
    order
        .split(',')
        .filter_map(|number| line(&format!("Boot{number}* ")))
        .map(|entry| entry.split('\t').next().unwrap_or_default().into())
        .collect()
}

/// Everything on the partition that the menu has nothing to do with, and that no start changes.
fn of_others() -> String {
    machine().succeed(
        "cd /boot && find . -type f ! -path './EFI/doma/*' ! -path './EFI/nixos/*' ! -path './loader/*' -exec sha256sum {} + | sort -k 2",
    )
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

/// Switches the computer off and on, with this display or none.
fn off_and_on(options: &str) {
    machine().shutdown();
    qemu_options(Some(options));
    machine().start_and_let_it_restart();
}

pub fn test() {
    let (good, bad, newer) = (fact("good"), fact("bad"), fact("newer"));
    let install_menu = || machine().succeed(fact("install"));
    // The same menu, but it does what `trouble` says.
    let mut words: Vec<String> = fact("install").split(' ').map(str::to_owned).collect();
    *words.last_mut().unwrap() = fact("breakable");
    let install_breakable = words.join(" ");

    qemu_options(Some(DISPLAY));
    first_version_proves_itself();

    subtest("A computer without the menu, as the installer left it before there was any");
    machine()
        .succeed("bootctl install && mkdir /boot/EFI/other && echo theirs > /boot/EFI/other/file");
    let (list_before, others_before) = (firmware(), of_others());
    assert_eq!(list_before[0], "Linux Boot Manager");
    assert!(
        others_before.contains("EFI/BOOT/BOOTX64.EFI"),
        "{others_before}"
    );
    machine().fail("ls /boot/EFI/doma");
    install(&good);
    machine().fail("ls /boot/EFI/doma");

    subtest("What shows today: the menu of systemd-boot");
    machine().succeed("bootctl set-timeout-oneshot 60");
    restart();
    wait_for(Shows::Text);
    sleep(Duration::from_secs(2));
    machine().screenshot("menu-today");
    machine().send_key("ret");
    runs();

    subtest("An update brings the menu, right before systemd-boot, which stays as it is");
    for system in [&newer, &good, &newer, &good, &newer] {
        install(system);
    }
    prove_all();
    let with_menu = [&["Doma".to_owned()], &list_before[..]].concat();
    assert_eq!(firmware(), with_menu);
    assert_eq!(of_others(), others_before);
    restart();
    assert_eq!(runs(), 6);
    assert_eq!(began_with(), "Doma");

    subtest(
        "The names of History come to the menu as soon as there are any, and nothing else that is private",
    );
    for (number, (_, made)) in (1..).zip(NAMES) {
        machine().succeed(format!(
            "touch --no-dereference --date='{made}' {PROFILE}-{number}-link"
        ));
    }
    let mut names = vec![NAMES.len().to_string()];
    for (number, (name, _)) in (1..).zip(NAMES) {
        names.extend([number.to_string(), name.to_owned()]);
    }
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    activation("NameVersions", "a(ts)", &names);
    machine().wait_until_succeeds_within(
        "grep -x 'version 6 2026-12-26 14:05 Remote sign-in' /boot/EFI/doma/menu.conf",
        PATIENCE,
    );
    let conf = machine().succeed("cat /boot/EFI/doma/menu.conf");
    machine().log(&conf);
    let ours = |line: &str| {
        ["wait ", "scale ", "version "]
            .iter()
            .any(|word| line.starts_with(word))
            || line.is_empty()
    };
    assert!(conf.lines().all(ours), "{conf}");
    let owner = machine().succeed("cat /etc/hostname") + "\namber";
    for private in owner.split_whitespace() {
        assert!(!conf.contains(private), "{private} is in {conf}");
        machine().fail(format!("grep --word-regexp {private} /boot/EFI/doma/state"));
    }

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
    let nothing_is_left = || {
        // Nothing that was said to systemd-boot is left for the next start.
        machine().succeed(
            "! ls /sys/firmware/efi/efivars | grep -E 'LoaderEntryOneShot|LoaderConfigTimeout'",
        );
    };
    nothing_is_left();
    log(&machine().succeed("systemd-analyze time"));

    subtest("Space opens it");
    // With its size again.
    install_menu();
    restart();
    wait_for(Shows::Houses);
    settled("menu-quiet");
    machine().send_key("spc");
    wait_for(Shows::Menu);
    settled("menu");

    subtest("The oldest version starts, and only this one time");
    machine().send_key("end");
    machine().send_key("up");
    machine().send_key("down");
    sleep(Duration::from_secs(1));
    machine().screenshot("menu-chosen");
    machine().send_key("ret");
    assert_eq!(runs(), 1);
    assert_eq!(running(), good);
    nothing_is_left();
    restart();
    assert_eq!(runs(), 6);
    assert_eq!(running(), newer);

    subtest("Back to a version that doesn't know the menu, as from History, and forward again");
    go_to(1, "next-boot");
    restart();
    // Versions 1, 3 and 5 are the same system, and NixOS takes the last of them.
    assert_eq!((runs(), running()), (5, good.clone()));
    assert_eq!(began_with(), "Doma");
    go_to(6, "next-boot");
    restart();
    assert_eq!((runs(), running()), (6, newer.clone()));
    assert_eq!(firmware(), with_menu);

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
            wait_for(Shows::Menu);
            settled(picture);
        }
        machine().reconnect();
        assert_eq!(running(), bad, "with {counter}");
        tries_are(&[&others[..], &[(7, counter)]].concat());
        machine().wait_for_console_text("The greeter didn't start with this version", PATIENCE);
    }
    wait_for(Shows::Menu);
    settled("menu-trouble");
    machine().reconnect();
    started_after(3);
    assert_eq!(running(), newer);
    tries_are(&[&others[..], &[(7, "+0-3")]].concat());
    // It has been said once, and that version isn't chosen again.
    restart();
    assert_eq!(runs(), 6);

    subtest("A version whose kernel is broken gives way, too");
    machine().succeed(
        "head --bytes=1M /dev/urandom > /boot/EFI/nixos/broken.efi && cd /boot/loader/entries && sed -e 's/Generation6/Generation8/' -e 's/Generation 6/Generation 8/' -e 's#^linux .*#linux /EFI/nixos/broken.efi#' \
         \"$(grep -l 'Generation 6 ' *.conf)\" > nixos-broken+1.conf",
    );
    restart();
    machine().reconnect();
    started_after(0);
    assert_eq!(running(), newer);
    machine()
        .succeed("cd /boot/loader/entries && ls nixos-broken+0-1.conf && rm nixos-broken+0-1.conf");

    subtest("Without the menu, and with a broken one, the computer starts as before");
    for breaks in [
        format!("rm {MENU}"),
        format!("truncate --size=100000 {MENU}"),
        format!("head --bytes=300000 /dev/urandom > {MENU}"),
        "rm /boot/EFI/doma/state".into(),
        "head --bytes=60000 /dev/urandom > /boot/EFI/doma/menu.conf".into(),
        "rm /boot/EFI/doma/menu.conf".into(),
    ] {
        machine().succeed(&breaks);
        restart();
        assert_eq!(runs(), 6, "after {breaks}");
        install_menu();
    }

    subtest("A menu that ends in the middle hands over to systemd-boot at once");
    machine().succeed(&install_breakable);
    machine().succeed("echo panic > /boot/EFI/doma/trouble");
    restart();
    assert_eq!(runs(), 6);
    assert_eq!(began_with(), "Doma");
    assert!(state().starts_with("stuck 1"), "{}", state());
    restart();
    assert_eq!(runs(), 6);
    assert!(state().starts_with("stuck 1 rested"), "{}", state());

    subtest(
        "One that hangs is ended by the watchdog. The next start goes without it, and after another one, all do",
    );
    machine().succeed(format!("echo hang > /boot/EFI/doma/trouble; truncate --size=0 /boot/EFI/doma/state; {install_breakable}"));
    for stuck in ["stuck 1 rested", "stuck 2", "stuck 2"] {
        restart();
        let begin = Instant::now();
        assert_eq!(runs(), 6);
        machine().log(&format!(
            "back after {:.0} s without anybody",
            begin.elapsed().as_secs_f32()
        ));
        assert!(state().starts_with(stuck), "{} instead of {stuck}", state());
    }

    subtest(
        "Once the processor stops, somebody has to switch the computer off, and then it starts",
    );
    machine().succeed(format!("echo crash > /boot/EFI/doma/trouble; truncate --size=0 /boot/EFI/doma/state; {install_breakable}"));
    restart();
    sleep(Duration::from_secs(30));
    machine().crash();
    machine().start_and_let_it_restart();
    assert_eq!(runs(), 6);
    assert!(state().starts_with("stuck 1 rested"), "{}", state());

    subtest("Another menu is back at once");
    machine().succeed("rm /boot/EFI/doma/trouble");
    install_menu();
    restart();
    wait_for(Shows::Houses);
    assert_eq!(runs(), 6);
    assert!(state().starts_with("stuck 0"), "{}", state());

    subtest("Without a display and without a keyboard");
    off_and_on("-vga none -machine i8042=off");
    assert_eq!(runs(), 6);
    assert!(state().starts_with("stuck 0"), "{}", state());
    off_and_on(DISPLAY);
    assert_eq!(runs(), 6);

    subtest("A partition without room for another menu keeps the one it has");
    machine().succeed("dd if=/dev/zero of=/boot/filler bs=64K 2> /dev/null || true; sync; truncate --size=-128K /boot/filler; sync; df /boot >&2");
    let said = machine().fail(format!("{install_breakable} 2>&1"));
    assert!(said.contains("so it stays as it was"), "{said}");
    machine().succeed(format!(
        "cmp {MENU} {}",
        fact("install").split(' ').next_back().unwrap()
    ));
    machine().fail("ls /boot/EFI/doma/*.new");
    restart();
    wait_for(Shows::Houses);
    assert_eq!(runs(), 6);
    machine().succeed("rm /boot/filler");

    subtest("The power fails while the menu is replaced, again and again");
    let either = [
        fact("install").split(' ').next_back().unwrap().to_owned(),
        fact("breakable"),
    ];
    for wait in [0, 30, 70, 110, 160] {
        machine().succeed(format!(
            "systemd-run --quiet --setenv=PATH=\"$PATH\" bash -c 'while {install_breakable} && {}; do echo again >> /run/rounds; done'",
            fact("install")
        ));
        // It really is replaced all the time, and stops at another place each time.
        machine().wait_until_succeeds_within("test $(wc -l < /run/rounds) -ge 3", PATIENCE);
        sleep(Duration::from_millis(wait));
        machine().crash();
        machine().start_and_let_it_restart();
        assert_eq!(runs(), 6);
        assert_eq!(firmware(), with_menu);
        machine().log(&machine().succeed("ls -l /boot/EFI/doma"));
        machine().succeed(format!(
            "cmp {MENU} {} || cmp {MENU} {}",
            either[0], either[1]
        ));
        assert_eq!(of_others(), others_before);
    }
    install_menu();
    machine().fail("ls /boot/EFI/doma/*.new");

    subtest(
        "A firmware that has its own order, or forgets everything, starts systemd-boot as before",
    );
    machine().succeed(
        "order=$(efibootmgr | sed -n 's/^BootOrder: //p') && own=${order%%,*} && efibootmgr --quiet --bootorder \"${order#*,},$own\"",
    );
    restart();
    assert_eq!(runs(), 6);
    assert_eq!(began_with(), "Linux Boot Manager");
    machine().succeed(
        "for one in $(efibootmgr | grep -iE 'doma|systemd-boot' | sed 's/^Boot\\(....\\).*/\\1/'); do efibootmgr --quiet --delete-bootnum --bootnum $one; done",
    );
    restart();
    assert_eq!(runs(), 6);
    assert!(
        !firmware()
            .iter()
            .any(|name| name == "Doma" || name == "Linux Boot Manager")
    );
    // Nothing to put it before.
    install_menu();
    assert!(!firmware().contains(&"Doma".into()));
    machine().succeed("bootctl install");
    install_menu();
    assert_eq!(firmware()[..2], with_menu[..2]);

    subtest("Turned off, everything goes that it has brought, and nothing else");
    install(&fact("off"));
    let left = firmware();
    assert!(!left.contains(&"Doma".into()), "{left:?}");
    assert_eq!(left[0], "Linux Boot Manager");
    assert_eq!(of_others(), others_before);
    let names =
        machine().succeed("find /boot -iname '*doma*'; efibootmgr | grep -i 'doma' || true");
    assert_eq!(names.trim(), "");
    restart();
    runs();
    assert_eq!(running(), fact("off"));
    assert_eq!(began_with(), "Linux Boot Manager");
    nothing_is_left();
}
