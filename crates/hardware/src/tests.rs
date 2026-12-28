use super::*;
use fake::{edid, link, write};

fn computer(files: &[(&str, &str)]) -> (tempfile::TempDir, Machine) {
    let root = tempfile::tempdir().unwrap();
    for (path, text) in files {
        match text.strip_prefix("-> ") {
            Some(to) => link(root.path(), path, to).unwrap(),
            None => write(root.path(), path, text).unwrap(),
        }
    }
    let machine = Machine::at(&Files::new(root.path()), &|_| None);
    (root, machine)
}

#[test]
fn a_laptop_says_what_is_built_into_it() {
    let root = tempfile::tempdir().unwrap();
    let machine = fake::machine(root.path()).unwrap();
    let battery = |health, cycles| Battery {
        health: Some(health),
        cycles,
    };
    let adapter = |name: &str, wireless| Adapter {
        name: name.into(),
        wireless,
    };
    let expected = Machine {
        model: "Lenovo ThinkPad T460s".into(),
        processor: "Intel Core i5-6300U".into(),
        cores: 2,
        // 4 are soldered in, and 16 are in the slot.
        memory: 20 << 30,
        memory_kind: "DDR4".into(),
        disks: vec![Disk {
            name: "SAMSUNG MZNTY256HDHP-000L7".into(),
            size: 256_060_514_304,
            free: Some(118_000_000_000),
        }],
        cards: vec!["Intel HD Graphics 520".into()],
        displays: vec![Display {
            name: String::new(),
            built_in: true,
            inches: machine.displays[0].inches,
            pixels: Some((1920, 1080)),
        }],
        network: vec![
            adapter("Intel Wireless 8260", true),
            adapter("Intel Ethernet Connection I219-LM", false),
        ],
        sound: vec!["Realtek ALC293".into()],
        batteries: vec![battery(84, Some(412)), battery(80, None)],
        up: Some(Duration::from_secs_f64(17545.21)),
        host: "thinkpad".into(),
        nixos: "26.05".into(),
    };
    assert_eq!(machine, expected);
    assert_eq!(
        format!("{:.1}", machine.displays[0].inches.unwrap()),
        "14.0"
    );
}

#[test]
fn a_computer_that_says_nothing_is_no_problem() {
    let (_root, machine) = computer(&[]);
    assert!(machine.cores > 0);
    let empty = Machine {
        cores: machine.cores,
        ..Machine::default()
    };
    assert_eq!(machine, empty);
}

#[test]
fn a_computer_from_parts_is_called_like_its_board() {
    let dmi = "sys/class/dmi/id";
    let (_root, machine) = computer(&[
        (&format!("{dmi}/sys_vendor"), "System manufacturer"),
        (&format!("{dmi}/product_name"), "System Product Name"),
        (&format!("{dmi}/board_vendor"), "ASUSTeK COMPUTER INC."),
        (&format!("{dmi}/board_name"), "PRIME X570-P"),
    ]);
    assert_eq!(machine.model, "ASUSTeK PRIME X570-P");
}

#[test]
fn what_somebody_plugged_in_is_not_a_part_of_the_computer() {
    let usb = "sys/devices/pci0000:00/0000:00:14.0/usb1/1-2";
    let (_root, machine) = computer(&[
        (&format!("{usb}/block/sdb/size"), "1000"),
        ("sys/block/sdb", &format!("-> {usb}/block/sdb")),
        (
            "proc/asound/cards",
            " 1 [Mini  ]: USB-Audio - A microphone\n",
        ),
        ("sys/class/power_supply/hid-1-battery/type", "Battery"),
        ("sys/class/power_supply/hid-1-battery/scope", "Device"),
    ]);
    assert_eq!(machine.disks, []);
    assert_eq!(machine.sound, [""; 0]);
    assert_eq!(machine.batteries, []);
}

#[test]
fn a_display_says_its_name_and_its_size() {
    let root = tempfile::tempdir().unwrap();
    let at = "sys/class/drm/card0-DP-1";
    write(root.path(), &format!("{at}/status"), "connected\n").unwrap();
    write(
        root.path(),
        &format!("{at}/edid"),
        edid(597, 336, "DELL U2720Q"),
    )
    .unwrap();
    let files = Files::new(root.path());
    let display = displays::read(&files, "card0-DP-1");
    assert_eq!(
        (display.name.as_str(), display.built_in),
        ("DELL U2720Q", false)
    );
    assert_eq!(format!("{:.0}", display.inches.unwrap()), "27");
    // Whatever is in there, it is no reason to stop.
    for broken in [&[][..], &[255; 60], &[255; 128], &[0; 128]] {
        write(root.path(), &format!("{at}/edid"), broken).unwrap();
        displays::read(&files, "card0-DP-1");
    }
}

#[test]
fn without_sys_the_processor_still_says_its_cores() {
    let cpu = "model name\t: AMD Ryzen 7 7700X 8-Core Processor\nsiblings\t: 16\ncpu cores\t: 8\n";
    let (_root, machine) = computer(&[("proc/cpuinfo", cpu)]);
    assert_eq!(
        (machine.processor.as_str(), machine.cores),
        ("AMD Ryzen 7 7700X", 8)
    );
}

#[test]
fn memory_is_the_number_on_the_box() {
    for (kib, gb) in [
        (65_715_508, 64),
        (32_768_000, 32),
        (20_333_436, 20),
        (7_987_000, 8),
        (24_500_000, 24),
        (2_030_000, 2),
    ] {
        assert_eq!(memory_as_sold(kib * 1024), gb);
    }
}

#[test]
fn the_disk_behind_a_folder_is_found_through_its_encryption() {
    let root = tempfile::tempdir().unwrap();
    let files = fake::thinkpad(root.path()).unwrap();
    for folder in ["/", "/nix/store", "/home/ana"] {
        let disk = disk_behind(&files, Path::new(folder)).unwrap();
        assert_eq!(disk.id, "sda");
        assert_eq!(disk.name, "SAMSUNG MZNTY256HDHP-000L7");
    }
    assert_eq!(disk_behind(&files, Path::new("/sys/class")), None);
}
