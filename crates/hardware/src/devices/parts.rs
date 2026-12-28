//! What isn't found by the bus it is on: keyboards, disks, displays, batteries and the parts of the computer itself.

use super::{Device, Driver, Fact, Finder, Group, Place, Pointing, Problem, State, WORN, usb};
use crate::files::Files;
use crate::names::{maker, plain, with_maker};
use crate::{disks, displays};

impl Finder<'_> {
    fn driver(&self, name: Option<String>) -> Option<Driver> {
        let name = name.filter(|name| !name.is_empty())?;
        let module = name.replace('-', "_");
        Some(Driver::new(self.files, &name, Some(&module)))
    }
}

/// Keyboards, mice, touchpads and the like, wherever they are plugged in.
pub(super) fn input(finder: &mut Finder) {
    let files = finder.files;
    for input in files.names("sys/class/input") {
        if !input.starts_with("input") {
            continue;
        }
        let at = format!("sys/class/input/{input}");
        let folder = files.place(&at);
        let notes = files.notes_about(&at);
        let is = |what: &str| notes.get(what).is_some_and(|value| value == "1");
        let said = plain(&files.read(format!("{at}/name")).unwrap_or_default());
        let switch = match said.as_str() {
            "Power Button" => Some("Power button"),
            "Sleep Button" => Some("Sleep button"),
            "Lid Switch" => Some("Lid switch"),
            _ => None,
        };
        let touchpad = is("ID_INPUT_TOUCHPAD");
        let stick = is("ID_INPUT_POINTINGSTICK");
        let (group, sort) = match () {
            _ if switch.is_some() => (Group::System, ""),
            _ if touchpad => (Group::Pointing, "touchpad"),
            _ if stick => (Group::Pointing, "pointing stick"),
            _ if is("ID_INPUT_TOUCHSCREEN") => (Group::Pointing, "touchscreen"),
            _ if is("ID_INPUT_TABLET") => (Group::Pointing, "tablet"),
            _ if is("ID_INPUT_JOYSTICK") => (Group::Games, "game controller"),
            _ if is("ID_INPUT_KEYBOARD") => (Group::Keyboards, "keyboard"),
            _ if is("ID_INPUT_MOUSE") => (Group::Pointing, "mouse"),
            _ => continue,
        };
        // `5` is what the kernel calls Bluetooth. Other devices that are only made up belong to programs.
        let is_bluetooth = files.read(format!("{at}/id/bustype")).as_deref() == Some("0005");
        if folder.to_string_lossy().contains("/virtual/") && !is_bluetooth {
            continue;
        }
        let on_usb = usb::around(files, &folder);
        // One receiver can have two mice, and a keyboard with extra keys is two keyboards. To people it is one.
        let id = match (&on_usb, switch) {
            (_, Some(name)) => name.to_lowercase().replace(' ', "-"),
            (Some(usb), None) => format!(
                "{usb}.{}",
                if group == Group::Keyboards {
                    "keyboard"
                } else {
                    "pointer"
                }
            ),
            (None, None) => format!("{sort}.{said}")
                .to_lowercase()
                .replace([' ', '/'], "-"),
        };
        if finder.all.iter().any(|device| device.id == id) {
            continue;
        }
        let mut device = Device {
            id,
            group,
            pointing: match sort {
                "touchpad" => Some(Pointing::Touchpad),
                "pointing stick" => Some(Pointing::Stick),
                "mouse" => Some(Pointing::Mouse),
                _ => None,
            },
            ..Device::default()
        };
        match (switch, &on_usb) {
            (Some(name), _) => device.name = name.into(),
            (None, Some(usb)) => {
                (device.name, device.maker) = usb::name(files, usb);
                device.folder = files.place(format!("sys/bus/usb/devices/{usb}"));
                let fixed = files.read(format!("sys/bus/usb/devices/{usb}/removable"));
                device.place =
                    usb::place(usb, fixed.as_deref() == Some("fixed")).unwrap_or_default();
            }
            (None, None) => {
                (device.name, device.maker) = built_in(&said, sort, finder.is_portable);
                device.folder.clone_from(&folder);
                device.place = match is_bluetooth {
                    true => Place::Bluetooth,
                    false => Place::BuiltIn,
                };
            }
        }
        device.fact("Name", said);
        device.driven_by(files, &format!("{at}/device"));
        finder.all.push(device);
    }
}

/// The name of an input device that belongs to the computer. What it says itself is for the kernel: "SynPS/2 Synaptics
/// TouchPad", or "ELAN0672:00 04F3:3187 Touchpad".
fn built_in(said: &str, sort: &str, is_portable: bool) -> (String, String) {
    let makers = [
        ("Synaptics", ["syna", "synps", "06cb:"]),
        ("Elan", ["elan", "etps", "04f3:"]),
        ("Alps", ["alps", "044e:", "dualpoint"]),
    ];
    let low = said.to_lowercase();
    let known = makers
        .iter()
        .find(|(_, signs)| signs.iter().any(|sign| low.contains(sign)));
    let from = known.map(|(maker, _)| *maker).unwrap_or_default();
    let name = match sort {
        "pointing stick" if low.contains("trackpoint") => return ("TrackPoint".into(), "".into()),
        // The first sort of keyboard that PCs ever had, which every kernel names like that.
        "keyboard" if low.starts_with("at ") && is_portable => {
            return ("Built-in keyboard".into(), "".into());
        }
        "keyboard" if low.starts_with("at ") => return ("PS/2 keyboard".into(), "".into()),
        "touchpad" | "pointing stick" | "touchscreen" => with_maker(from, sort),
        _ => return (said.into(), "".into()),
    };
    let first = name
        .chars()
        .next()
        .map(|first| first.to_uppercase().to_string());
    let rest: String = name.chars().skip(1).collect();
    (first.unwrap_or_default() + &rest, from.into())
}

pub(super) fn add(finder: &mut Finder) {
    batteries(finder);
    all_displays(finder);
    all_disks(finder);
    processor(finder);
    system(finder);
    serial_ports(finder);
}

fn batteries(finder: &mut Finder) {
    let files = finder.files;
    let names = files.names("sys/class/power_supply");
    let say = |name: &str, what: &str| files.read(format!("sys/class/power_supply/{name}/{what}"));
    let is = |name: &&String, sort: &str| say(name, "type").as_deref() == Some(sort);
    let is_ours = |name: &&String| {
        is(name, "Battery")
            && say(name, "scope").as_deref() != Some("Device")
            && say(name, "present").as_deref() != Some("0")
    };
    let batteries: Vec<&String> = names.iter().filter(is_ours).collect();
    for (at, name) in batteries.iter().enumerate() {
        let say = |what: &str| say(name, what);
        let number = |what: &str| say(what)?.parse::<u64>().ok().filter(|n| *n > 0);
        // In millionths of a watt-hour, or of an ampere-hour.
        let holds = |unit| {
            let start = if unit == "Wh" { "energy" } else { "charge" };
            let now = number(&format!("{start}_full"))?;
            Some((now, number(&format!("{start}_full_design"))?, unit))
        };
        let mut device = Device {
            id: name.to_string(),
            group: Group::Batteries,
            name: match batteries.len() {
                1 => "Battery".into(),
                _ => format!("Battery {}", at + 1),
            },
            maker: plain(&say("manufacturer").unwrap_or_default()),
            place: Place::BuiltIn,
            folder: files.place(format!("sys/class/power_supply/{name}")),
            ..Device::default()
        };
        if let Some((now, new, unit)) = holds("Wh").or_else(|| holds("Ah")) {
            let percent = (now * 100 + new / 2) / new;
            if percent < u64::from(WORN) {
                let percent = percent as u8;
                device.state = State::Problem(Problem::Worn { percent });
            }
            let of = |all: u64| format!("{:.1} {unit}", all as f64 / 1e6);
            let percent = percent.min(100);
            device.fact(
                "Holds",
                format!("{}, {percent}% of what it held when it was new", of(now)),
            );
            device.fact("When new", of(new));
        }
        device.fact(
            "Charged",
            match number("cycle_count") {
                Some(1) => "Once".into(),
                Some(times) => format!("{times} times"),
                None => String::new(),
            },
        );
        device.fact("Model", say("model_name").unwrap_or_default());
        device.fact(
            "Technology",
            match say("technology").as_deref() {
                Some("Li-ion") => "Lithium-ion",
                Some("Li-poly") => "Lithium polymer",
                _ => "",
            },
        );
        device.private("Serial number", say("serial_number").unwrap_or_default());
        device.driven_by(files, &format!("sys/class/power_supply/{name}/device"));
        finder.all.push(device);
    }
    for name in names.iter().filter(|name| is(name, "Mains")) {
        let mut device = Device {
            id: name.clone(),
            group: Group::Batteries,
            name: "Power adapter".into(),
            folder: files.place(format!("sys/class/power_supply/{name}")),
            ..Device::default()
        };
        device.driven_by(files, &format!("sys/class/power_supply/{name}/device"));
        finder.all.push(device);
    }
}

fn all_displays(finder: &mut Finder) {
    let files = finder.files;
    for plug in files.names("sys/class/drm") {
        let at = format!("sys/class/drm/{plug}");
        if files.read(format!("{at}/status")).as_deref() != Some("connected") {
            continue;
        }
        let display = displays::read(files, &plug);
        let name = plain(&display.name);
        let mut device = Device {
            id: plug.clone(),
            group: Group::Displays,
            name: match display.built_in {
                true => "Built-in display".into(),
                false => name.clone(),
            },
            folder: files.place(&at),
            place: match display.built_in {
                true => Place::BuiltIn,
                false => Place::Unknown,
            },
            ..Device::default()
        };
        if display.built_in {
            device.fact("Name", name);
        }
        let inches = display.inches.map(|inches| format!("{inches:.1} inches"));
        device.fact("Size", inches.unwrap_or_default());
        let pixels = display
            .pixels
            .map(|(wide, high)| format!("{wide} x {high}"));
        device.fact("Resolution", pixels.unwrap_or_default());
        device.fact("Plug", plug.split_once('-').map_or("", |(_, plug)| plug));
        finder.all.push(device);
    }
}

fn all_disks(finder: &mut Finder) {
    let files = finder.files;
    for name in files.names("sys/block") {
        let at = format!("sys/block/{name}");
        let sectors = files.number(format!("{at}/size")).unwrap_or(0);
        let is_disc = name.starts_with("sr");
        // An empty reader for memory cards is there as well. Its card is what counts.
        if !is_disc && (!disks::is_real(&name) || sectors == 0) {
            continue;
        }
        let model = plain(&disks::model(files, &name));
        let mut device = Device {
            id: name.clone(),
            group: if is_disc { Group::Discs } else { Group::Disks },
            name: model,
            folder: files.place(&at),
            called: vec![name.clone()],
            ..Device::default()
        };
        let vendor = plain(
            &files
                .read(format!("{at}/device/vendor"))
                .unwrap_or_default(),
        );
        // What the kernel says for every disk on SATA.
        if !vendor.is_empty() && vendor != "ATA" && !vendor.starts_with("0x") {
            device.name = with_maker(&maker(&vendor), &device.name);
            device.maker = vendor;
        }
        if !is_disc {
            device.fact("Size", size(sectors * 512));
            let turns = files.read(format!("{at}/queue/rotational")).as_deref() == Some("1");
            device.fact(
                "Kind",
                if turns {
                    "Hard disk, with parts that move"
                } else {
                    "SSD, without parts that move"
                },
            );
        }
        let revision = ["device/firmware_rev", "device/rev"];
        let revision = revision
            .iter()
            .find_map(|file| files.read(format!("{at}/{file}")));
        device.fact("Firmware", revision.unwrap_or_default());
        if let Some(health) = finder.beside.disks.get(&name) {
            if health.failing {
                device.state = State::Problem(Problem::Failing);
            }
            device.fact(
                "Health",
                if health.failing {
                    "It expects to fail soon"
                } else {
                    "Good, as far as it knows itself"
                },
            );
            let bad = health.bad_sectors.filter(|count| *count > 0);
            device.fact(
                "Bad sectors",
                bad.map(|count| count.to_string()).unwrap_or_default(),
            );
            let hours = health.hours.filter(|hours| *hours > 0);
            device.fact(
                "Has been running",
                hours
                    .map(|hours| format!("{hours} hours"))
                    .unwrap_or_default(),
            );
        }
        device.fact("Called", format!("/dev/{name}"));
        // The disk itself has the driver on SATA and USB. On NVMe it is the controller, right above it.
        device.driven_by(files, &format!("{at}/device"));
        if device.driver.is_none() {
            device.driven_by(files, &format!("{at}/device/device"));
        }
        finder.all.push(device);
    }
}

/// `256 GB`, as on the box.
fn size(bytes: u64) -> String {
    let bytes = bytes as f64;
    match bytes {
        1e12.. => format!("{:.1} TB", bytes / 1e12).replace(".0 ", " "),
        _ => format!("{:.0} GB", bytes / 1e9),
    }
}

fn processor(finder: &mut Finder) {
    let files = finder.files;
    let text = files.read("proc/cpuinfo").unwrap_or_default();
    let line = |key: &str| {
        let mut lines = text.lines().filter_map(|line| line.split_once(':'));
        let found = lines.find(|(name, _)| name.trim() == key);
        found.map(|(_, value)| plain(value)).unwrap_or_default()
    };
    let cpus = "sys/devices/system/cpu";
    let threads = files.names(cpus);
    let threads = threads
        .iter()
        .filter(|name| crate::is_numbered(name, "cpu"))
        .count();
    let speed = |what: &str| files.number(format!("{cpus}/cpu0/cpufreq/{what}"));
    let mut device = Device {
        id: "cpu".into(),
        group: Group::Processors,
        name: plain(&crate::processor(files)),
        maker: match line("vendor_id").as_str() {
            "GenuineIntel" => "Intel".into(),
            "AuthenticAMD" => "AMD".into(),
            other => other.into(),
        },
        place: Place::BuiltIn,
        ..Device::default()
    };
    if device.name.is_empty() {
        return;
    }
    device.fact("Cores", crate::cores(files).to_string());
    device.fact("Threads", threads.to_string());
    let fastest = speed("cpuinfo_max_freq").map(|khz| format!("{:.1} GHz", khz as f64 / 1e6));
    device.fact(
        "Speed",
        fastest
            .map(|ghz| format!("Up to {ghz}"))
            .unwrap_or_default(),
    );
    device.fact("Microcode", line("microcode"));
    let driver = files.read(format!("{cpus}/cpu0/cpufreq/scaling_driver"));
    device.driver = finder.driver(driver);
    finder.all.push(device);
}

/// Small things that every PC has.
fn system(finder: &mut Finder) {
    let files = finder.files;
    let version = files
        .read("sys/class/tpm/tpm0/tpm_version_major")
        .unwrap_or_default();
    let security = match version.as_str() {
        "" => "Security chip (TPM)".into(),
        "1" => "Security chip (TPM 1.2)".into(),
        version => format!("Security chip (TPM {version}.0)"),
    };
    for (id, at, name) in [
        ("tpm", "sys/class/tpm/tpm0/device", security.as_str()),
        ("clock", "sys/class/rtc/rtc0/device", "System clock"),
        ("speaker", "sys/devices/platform/pcspkr", "System speaker"),
        (
            "thinkpad",
            "sys/devices/platform/thinkpad_acpi",
            "ThinkPad keys, lights and fan",
        ),
    ] {
        if !files.has(at) {
            continue;
        }
        let mut device = Device {
            id: id.into(),
            group: Group::System,
            name: name.into(),
            place: Place::BuiltIn,
            folder: files.place(at),
            ..Device::default()
        };
        device.driven_by(files, at);
        if device.driver.is_none() {
            device.state = State::Alone;
        }
        finder.all.push(device);
    }
}

/// Real ones. The kernel has names for dozens that no computer has.
fn serial_ports(finder: &mut Finder) {
    let files = finder.files;
    for port in files.names("sys/class/tty") {
        let at = format!("sys/class/tty/{port}");
        let is_there = files
            .number(format!("{at}/type"))
            .is_some_and(|sort| sort > 0);
        let folder = files.place(&at);
        if !port.starts_with("ttyS") || !is_there {
            continue;
        }
        // On a card for it, which has a name of its own.
        if let Some(card) = finder
            .owner(&folder)
            .filter(|card| card.group == Group::Ports)
        {
            card.fact("Called", format!("/dev/{port}"));
            continue;
        }
        let mut device = Device {
            id: port.clone(),
            group: Group::Ports,
            name: "Serial port".into(),
            place: Place::BuiltIn,
            folder,
            ..Device::default()
        };
        device.fact("Called", format!("/dev/{port}"));
        device.driven_by(files, &format!("{at}/device"));
        finder.all.push(device);
    }
}

/// Which of the radios are off. The switches hang on what they switch.
pub(super) fn radios(finder: &mut Finder) {
    let files = finder.files;
    for switch in files.names("sys/class/rfkill") {
        let at = format!("sys/class/rfkill/{switch}");
        let is_on = |what: &str| files.read(format!("{at}/{what}")).as_deref() == Some("1");
        let (by_key, off) = (is_on("hard"), is_on("soft"));
        let folder = files.place(&at);
        let is_radio =
            |device: &&mut Device| matches!(device.group, Group::Network | Group::Bluetooth);
        if let Some(device) = finder.owner(&folder).filter(is_radio)
            && (by_key || off)
            && device.state == State::Works
        {
            device.state = State::Off { by_key };
        }
    }
}

pub(super) fn computer(files: &Files, linux: &str) -> Device {
    let say = |what: &str| {
        files
            .read(format!("sys/class/dmi/id/{what}"))
            .unwrap_or_default()
    };
    let mut device = Device {
        id: "computer".into(),
        group: Group::System,
        name: plain(&crate::model(files)),
        maker: plain(&say("sys_vendor")),
        ..Device::default()
    };
    let is_lenovo = say("sys_vendor") == "LENOVO";
    device.fact(
        "Model",
        if is_lenovo {
            say("product_name")
        } else {
            String::new()
        },
    );
    device.fact("Board", say("board_name"));
    device.fact("Firmware", say("bios_version"));
    device.fact("Firmware from", date(&say("bios_date")));
    device.fact("Linux", linux);
    device
}

/// `2021-01-14`, for the American way in which every computer has it.
fn date(text: &str) -> String {
    match text.split('/').collect::<Vec<_>>()[..] {
        [month, day, year] if year.len() == 4 => format!("{year}-{month}-{day}"),
        _ => text.into(),
    }
}

impl Fact {
    #[cfg(test)]
    pub(super) fn of<'a>(device: &'a Device, name: &str) -> &'a str {
        let fact = device.facts.iter().find(|fact| fact.name == name);
        fact.map_or("", |fact| fact.value.as_str())
    }
}
