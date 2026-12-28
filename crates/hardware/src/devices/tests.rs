use super::*;
use crate::fake::{self, link, usb, write};
use std::path::Path;

const WIFI: &str = "sys/devices/pci0000:00/0000:00:1c.2/0000:04:00.0";
const FINGERS: &str = "1-9";

struct Laptop {
    root: tempfile::TempDir,
    files: Files,
    beside: Beside,
}

impl Laptop {
    fn new() -> Laptop {
        let root = tempfile::tempdir().unwrap();
        let files = fake::thinkpad(root.path()).unwrap();
        Laptop {
            root,
            files,
            beside: fake::beside(),
        }
    }

    fn at(&self) -> &Path {
        self.root.path()
    }

    fn say(&self, path: &str, text: &str) {
        write(self.at(), path, text).unwrap();
    }

    fn forget(&self, path: &str) {
        std::fs::remove_file(self.at().join(path)).unwrap();
    }

    fn read(&self) -> Devices {
        Devices::read(&self.files, &self.beside)
    }
}

fn names(all: &Devices, group: Group) -> Vec<&str> {
    let within = all.all.iter().filter(|device| device.group == group);
    within.map(|device| device.name.as_str()).collect()
}

#[test]
fn a_laptop_has_these_devices() {
    let all = Laptop::new().read();
    assert_eq!(all.computer.name, "Lenovo ThinkPad T460s");
    for (group, expected) in [
        (
            Group::Batteries,
            &["Battery 1", "Battery 2", "Power adapter"][..],
        ),
        (Group::Bluetooth, &["Intel Bluetooth wireless interface"]),
        (Group::Cameras, &["Chicony Integrated Camera"]),
        (Group::Cards, &["Realtek RTS525A PCI Express Card Reader"]),
        (Group::Disks, &["SAMSUNG MZNTY256HDHP-000L7"]),
        (Group::Graphics, &["Intel HD Graphics 520"]),
        (Group::Displays, &["Built-in display"]),
        (
            Group::Fingerprint,
            &["Validity VFS7500 Touch Fingerprint Sensor"],
        ),
        (Group::Keyboards, &["Built-in keyboard"]),
        (Group::Pointing, &["Synaptics touchpad", "TrackPoint"]),
        (
            Group::Network,
            &["Intel Ethernet Connection I219-LM", "Intel Wireless 8260"],
        ),
        (Group::Processors, &["Intel Core i5-6300U"]),
        (Group::SmartCards, &["Generic EMV Smartcard Reader"]),
        (Group::Sound, &["Intel Sunrise Point-LP HD Audio"]),
        (Group::Storage, &["Intel Sunrise Point-LP SATA Controller"]),
        (
            Group::Usb,
            &["Intel Sunrise Point-LP USB 3.0 xHCI Controller"],
        ),
        (Group::Others, &[]),
    ] {
        assert_eq!(names(&all, group), expected, "{group:?}");
    }
    let wrong: Vec<_> = all
        .problems()
        .map(|device| (device.id.as_str(), device.problem()))
        .collect();
    let never = Problem::NoFingerprints { never: true };
    assert_eq!(wrong, [(FINGERS, Some(&never))]);
}

#[test]
fn a_device_knows_its_driver_and_its_firmware() {
    let all = Laptop::new().read();
    let wifi = all.get("0000:04:00.0").unwrap();
    assert_eq!(wifi.state, State::Works);
    let driver = wifi.driver.as_ref().unwrap();
    assert_eq!(driver.module.as_deref(), Some("iwlwifi"));
    let file = "/run/booted-system/kernel-modules/lib/modules/6.18.2/kernel/drivers/net/wireless/intel/iwlwifi/iwlwifi.ko.xz";
    assert_eq!(driver.file.as_deref(), Some(file));
    assert_eq!(driver.firmware, ["8000C-36.ucode"]);
    assert_eq!(
        driver.firmware_version.as_deref(),
        Some("36.ca7b901d.0 8000C-36.ucode")
    );
    assert_eq!(
        wifi.place,
        Place::Pci {
            bus: 4,
            device: 0,
            function: 0
        }
    );
    assert_eq!(Fact::of(wifi, "Hardware ID"), "PCI 8086:24f3");
    assert_eq!(Fact::of(wifi, "Interface"), "wlp4s0");
    // The controller for USB is a part of the kernel.
    let usb = all.get("0000:00:14.0").unwrap().driver.as_ref().unwrap();
    assert_eq!((usb.name.as_str(), &usb.module), ("xhci_hcd", &None));
    // These have none, and that is as it should be.
    for id in ["0000:00:1f.2", "1-3"] {
        assert_eq!(all.get(id).unwrap().state, State::Alone, "{id}");
    }
}

#[test]
fn what_belongs_to_one_device_only_is_marked() {
    let all = Laptop::new().read();
    let private: Vec<&str> = std::iter::once(&all.computer)
        .chain(&all.all)
        .flat_map(|device| &device.facts)
        .filter(|fact| fact.private)
        .map(|fact| fact.value.as_str())
        .collect();
    for own in [
        "00:28:f8:12:34:56",
        "54:ee:75:12:34:56",
        "d2a5eb7c5c1f",
        "5412",
    ] {
        assert!(private.contains(&own), "{own}");
    }
}

#[test]
fn a_device_hangs_on_what_it_is_plugged_into() {
    let all = Laptop::new().read();
    let above = |id: &str| all.get(id).unwrap().above.as_deref();
    assert_eq!(above("0000:04:00.0"), Some("0000:00:1c.2"));
    assert_eq!(above("1-9"), Some("0000:00:14.0"));
    assert_eq!(above("sda"), Some("0000:00:17.0"));
    assert_eq!(above("card1-eDP-1"), Some("0000:00:02.0"));
    assert_eq!(above("0000:00:02.0"), None);
    assert!(all.below(Some("0000:00:14.0")).count() >= 4);
}

#[test]
fn it_says_why_a_device_has_no_driver() {
    let laptop = Laptop::new();
    let why = |laptop: &Laptop| {
        let all = laptop.read();
        all.get("0000:04:00.0").unwrap().problem().cloned()
    };
    laptop.forget(&format!("{WIFI}/driver"));
    let driver = || "iwlwifi".to_string();
    assert_eq!(
        why(&laptop),
        Some(Problem::Failed {
            driver: driver(),
            error: None
        })
    );

    let mut laptop = laptop;
    let log = "iwlwifi 0000:04:00.0: probe with driver iwlwifi failed with error -110\n";
    laptop.beside.log = Some(log.into());
    assert_eq!(
        why(&laptop),
        Some(Problem::Failed {
            driver: driver(),
            error: Some(110)
        })
    );

    std::fs::remove_dir_all(laptop.at().join("sys/module/iwlwifi")).unwrap();
    assert_eq!(why(&laptop), Some(Problem::NotLoaded { driver: driver() }));

    laptop.say(
        &format!("{WIFI}/modalias"),
        "pci:v00001234d00005678sv00000000sd00000000bc02sc80i00\n",
    );
    assert_eq!(why(&laptop), Some(Problem::NoDriver));
}

#[test]
fn firmware_is_missing_only_if_no_other_file_did() {
    let mut laptop = Laptop::new();
    let missing = "iwlwifi 0000:04:00.0: Direct firmware load for iwlwifi-8000C-36.ucode failed with error -2\n";
    let state = |laptop: &Laptop| laptop.read().get("0000:04:00.0").unwrap().state.clone();
    laptop.beside.log = Some(missing.into());
    let file = "iwlwifi-8000C-36.ucode".to_string();
    assert_eq!(state(&laptop), State::Problem(Problem::NoFirmware { file }));
    let loaded =
        "iwlwifi 0000:04:00.0: loaded firmware version 34.0.1 8000C-34.ucode op_mode iwlmvm\n";
    laptop.beside.log = Some(format!("{missing}{loaded}"));
    assert_eq!(state(&laptop), State::Works);
    // Nobody may read the messages: then nothing is claimed.
    laptop.beside.log = None;
    assert_eq!(state(&laptop), State::Works);
    assert!(!laptop.read().has_log);
}

#[test]
fn batteries_disks_and_ports_say_when_they_are_worn_or_broken() {
    let mut laptop = Laptop::new();
    laptop.say("sys/class/power_supply/BAT1/energy_full", "10900000\n");
    laptop.beside.disks.get_mut("sda").unwrap().failing = true;
    let hub = "sys/devices/pci0000:00/0000:00:14.0/usb1/1-0:1.0";
    laptop.say(&format!("{hub}/usb1-port2/over_current_count"), "1\n");
    laptop.say("sys/bus/usb/devices/1-8/authorized", "0\n");
    laptop.beside.log = Some("usb usb1-port4: unable to enumerate USB device\n".into());
    let all = laptop.read();
    for (id, problem) in [
        ("BAT1", Problem::Worn { percent: 41 }),
        ("sda", Problem::Failing),
        ("0000:00:14.0", Problem::Overload { port: 2 }),
        ("1-8", Problem::LockedOut),
        ("1-4", Problem::Unrecognized),
    ] {
        assert_eq!(all.get(id).unwrap().problem(), Some(&problem), "{id}");
    }
    // What was in there has been pulled out.
    laptop.say(&format!("{hub}/usb1-port4/state"), "not attached\n");
    assert_eq!(laptop.read().get("1-4"), None);
}

#[test]
fn a_radio_that_is_off_is_no_problem() {
    let laptop = Laptop::new();
    laptop.say("sys/class/rfkill/rfkill2/soft", "1\n");
    laptop.say("sys/class/rfkill/rfkill1/hard", "1\n");
    let all = laptop.read();
    assert_eq!(
        all.get("0000:04:00.0").unwrap().state,
        State::Off { by_key: false }
    );
    assert_eq!(all.get("1-7").unwrap().state, State::Off { by_key: true });
    assert_eq!(all.problems().count(), 1);
}

#[test]
fn a_receiver_for_a_mouse_is_a_mouse() {
    let laptop = Laptop::new();
    let words = [
        ("manufacturer", "Logitech"),
        ("product", "USB Receiver"),
        ("removable", "removable"),
    ];
    let parts = [
        (["03", "01", "01"], "usbhid"),
        (["03", "01", "02"], "usbhid"),
    ];
    let at = usb(laptop.at(), "1-2", ["046d", "c52b"], &parts, &words).unwrap();
    for (number, sort) in [
        (20, "ID_INPUT_KEYBOARD"),
        (21, "ID_INPUT_MOUSE"),
        (22, "ID_INPUT_MOUSE"),
    ] {
        let part = format!("{at}/1-2:1.0/0003:046D:C52B.000{number}");
        fake::input(laptop.at(), number, &part, "Logitech USB Receiver", sort).unwrap();
    }
    let all = laptop.read();
    assert_eq!(
        names(&all, Group::Pointing),
        ["Logitech USB Receiver", "Synaptics touchpad", "TrackPoint"]
    );
    assert_eq!(
        names(&all, Group::Keyboards),
        ["Built-in keyboard", "Logitech USB Receiver"]
    );
    assert_eq!(all.get("1-2"), None, "it isn't there a third time");
    let mouse = all.get("1-2.pointer").unwrap();
    assert_eq!(mouse.above.as_deref(), Some("0000:00:14.0"));
    assert_eq!(
        mouse.place,
        Place::Usb {
            bus: 1,
            ports: vec![2],
            built_in: false
        }
    );
}

#[test]
fn a_computer_that_says_nothing_has_no_devices() {
    let root = tempfile::tempdir().unwrap();
    let all = Devices::read(&Files::new(root.path()), &Beside::default());
    assert_eq!(all.all, []);
    // Links that lead nowhere, and nonsense in the files.
    link(
        root.path(),
        "sys/bus/pci/devices/0000:00:02.0",
        "sys/devices/gone",
    )
    .unwrap();
    write(root.path(), "sys/bus/pci/devices/x/class", [0xff, 0xfe]).unwrap();
    write(root.path(), "sys/bus/usb/devices/9/idVendor", "").unwrap();
    write(root.path(), "sys/class/power_supply/B/type", "Battery").unwrap();
    Devices::read(&Files::new(root.path()), &Beside::default());
}

#[test]
fn what_moves_the_pointer_says_how() {
    let laptop = Laptop::new();
    let pointing = || {
        let all = super::Devices::inputs(&laptop.files);
        let named = all
            .into_iter()
            .filter_map(|one| Some((one.pointing?, one.name)));
        named.collect::<Vec<_>>()
    };
    let built_in = [
        (super::Pointing::Touchpad, "Synaptics touchpad".to_owned()),
        (super::Pointing::Stick, "TrackPoint".to_owned()),
    ];
    assert_eq!(pointing(), built_in);
    fake::mouse(laptop.at()).unwrap();
    let mouse = (
        super::Pointing::Mouse,
        "Logitech USB Optical Mouse".to_owned(),
    );
    assert_eq!(pointing()[0], mouse);
    assert_eq!(pointing().len(), 3);
}
