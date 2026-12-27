//! What Device Manager says: names, what is wrong with a device, and what to do about it.

use doma_hardware::devices::{Device, Devices, Driver, Group, Place, Problem, State};

/// Something that helps, in another app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    pub words: &'static str,
    pub app: &'static str,
    pub what: &'static [&'static str],
}

const UPDATES: Step = Step {
    words: "Open Updates",
    app: "updates",
    what: &[],
};
const HISTORY: Step = Step {
    words: "Open History",
    app: "history",
    what: &[],
};

/// All of these, one of them, and the icon.
pub fn group(group: Group) -> (&'static str, &'static str, &'static str) {
    match group {
        Group::Batteries => ("Batteries", "Battery", "battery"),
        Group::Bluetooth => ("Bluetooth", "Bluetooth adapter", "bluetooth"),
        Group::Cameras => ("Cameras", "Camera", "webcam"),
        Group::Disks => ("Disk drives", "Disk drive", "storage"),
        Group::Graphics => ("Display adapters", "Display adapter", "graphics"),
        Group::Displays => ("Displays", "Display", "display"),
        Group::Discs => ("DVD drives", "DVD drive", "disc"),
        Group::Fingerprint => ("Fingerprint readers", "Fingerprint reader", "fingerprint"),
        Group::Games => ("Game controllers", "Game controller", "gamepad"),
        Group::Keyboards => ("Keyboards", "Keyboard", "keyboard"),
        Group::Cards => ("Memory card readers", "Memory card reader", "sd-card"),
        Group::Pointing => ("Mice and touchpads", "Pointing device", "mouse"),
        Group::Network => ("Network adapters", "Network adapter", "network-card"),
        Group::Others => ("Other devices", "Unknown device", "unknown-device"),
        Group::Ports => ("Ports", "Port", "port"),
        Group::Printers => ("Printers", "Printer", "printer"),
        Group::Processors => ("Processors", "Processor", "processor"),
        Group::SmartCards => ("Smart card readers", "Smart card reader", "smart-card"),
        Group::Sound => ("Sound", "Sound device", "speaker"),
        Group::Storage => ("Storage controllers", "Storage controller", "controller"),
        Group::System => ("System devices", "System device", "system-device"),
        Group::Usb => ("USB controllers", "USB controller", "usb"),
    }
}

pub fn icon(device: &Device) -> &'static str {
    match (device.id.as_str(), &device.group) {
        ("computer", _) => "computer",
        (_, one) => group(*one).2,
    }
}

pub fn name(device: &Device) -> String {
    match (device.name.as_str(), device.problem()) {
        ("", Some(Problem::Unrecognized)) => "Unknown USB device".into(),
        ("", _) if device.id == "computer" => "This computer".into(),
        ("", _) if device.group == Group::Others => "Unknown device".into(),
        ("", _) => format!("Unknown {}", group(device.group).1.to_lowercase()),
        (name, _) => name.into(),
    }
}

/// What it is, in a word or two.
pub fn sort(device: &Device) -> &'static str {
    match (device.id.as_str(), device.group) {
        ("computer", _) => "Computer",
        // Something that nobody has a name for may still be known.
        (_, Group::Others) if !device.name.is_empty() => "Other device",
        (_, one) => group(one).1,
    }
}

pub fn place(place: &Place) -> String {
    match place {
        Place::Unknown => String::new(),
        Place::BuiltIn => "Built in".into(),
        Place::Bluetooth => "Connected with Bluetooth".into(),
        Place::Pci {
            bus,
            device,
            function,
        } => format!("PCI bus {bus}, device {device}, function {function}"),
        Place::Usb {
            bus,
            ports,
            built_in,
        } => {
            let mut text = String::new();
            for port in ports.iter().rev() {
                text.push_str(match text.as_str() {
                    "" => "Port ",
                    _ => " of the hub in port ",
                });
                text.push_str(&port.to_string());
            }
            text.push_str(&format!(" of USB bus {bus}"));
            if *built_in {
                text.push_str(", built in");
            }
            text
        }
    }
}

/// How it is, in one sentence.
pub fn status(device: &Device) -> String {
    match &device.state {
        State::Works if device.id == "computer" => "This computer is working properly.".into(),
        State::Works => "This device is working properly.".into(),
        State::Alone => "This device is working properly. It needs no driver.".into(),
        State::Off { by_key: true } => {
            "This device was switched off with a key or a switch on the computer.".into()
        }
        State::Off { by_key: false } => "This device is switched off.".into(),
        State::Problem(problem) => match problem {
            Problem::NoDriver | Problem::NoFingerprints { .. } => {
                "This device has no driver, so it can't be used.".into()
            }
            Problem::NotLoaded { driver } => {
                format!("The driver {driver} is for this device, but it isn't running.")
            }
            Problem::Failed { driver, error } => match error.and_then(reason) {
                Some(why) => format!("The driver {driver} couldn't start this device: {why}."),
                None => format!("The driver {driver} couldn't start this device."),
            },
            Problem::NoFirmware { file } if file.is_empty() => {
                "This device needs firmware that isn't on this computer.".into()
            }
            Problem::NoFirmware { file } => {
                format!("This device needs firmware that isn't on this computer: the file {file}.")
            }
            Problem::LockedOut => "The system doesn't let this device in.".into(),
            Problem::Overload { port } => {
                format!(
                    "Port {port} was switched off, because something in it took too much power."
                )
            }
            Problem::Unrecognized => {
                "Something is plugged in here, but it doesn't say what it is.".into()
            }
            Problem::Worn { percent } => format!(
                "This battery is worn out. It holds {percent}% of what it held when it was new."
            ),
            Problem::Failing => "This disk expects to fail soon.".into(),
        },
    }
}

/// The kernel's number for why a driver gave up.
fn reason(error: i32) -> Option<String> {
    let why = match error {
        0 => return None,
        2 => "a file that it needs is missing",
        5 | 71 => "the device gave a wrong answer",
        12 => "there wasn't enough memory",
        16 => "something else is using it",
        19 => "the device says that it isn't there",
        110 => "the device didn't answer in time",
        other => return Some(format!("error {other}")),
    };
    Some(why.into())
}

/// What can be done about it. Empty if nothing has to be done.
pub fn advice(device: &Device) -> &'static str {
    match &device.state {
        State::Off { by_key: true } => {
            "Press the key with the radio waves or the airplane, or look for a small switch at the side."
        }
        State::Off { by_key: false } => "You can turn it on again in Control Panel.",
        State::Works | State::Alone => "",
        State::Problem(problem) => match problem {
            Problem::NoDriver => {
                "Linux doesn't know this device yet. A newer version may, and it comes with an update of Doma. Until then, \
                 copy the details and ask on the web: somebody with the same device may know more."
            }
            Problem::NoFingerprints { never: true } => {
                "Nobody has written a driver for this model, so it isn't the fault of your computer or of Doma. Sign in \
                 with your password. Everything else works without it."
            }
            Problem::NoFingerprints { never: false } => {
                "Doma doesn't use fingerprint readers yet. Sign in with your password. Everything else works without it."
            }
            Problem::NotLoaded { .. } => {
                "Restart the computer. If it stays like this, something in your setup keeps the driver from starting."
            }
            Problem::Failed { .. } => {
                "Restart the computer. If the device worked before, go back to that version in History. If it never did, \
                 copy the details and ask on the web."
            }
            Problem::NoFirmware { .. } => {
                "Doma brings firmware along, unless hardware.toml in your profile says \"firmware = false\". If it \
                 doesn't, a newer version of Doma may have the file."
            }
            Problem::LockedOut => {
                "Unplug it and plug it in again. If it stays like this, something in your setup blocks new devices."
            }
            Problem::Overload { .. } => {
                "Unplug what is in this port. Then try it in another port, or behind a hub with a power supply of its own."
            }
            Problem::Unrecognized => {
                "Unplug it and plug it in again, in another port or with another cable. If it is the same everywhere, the \
                 device is probably broken."
            }
            Problem::Worn { .. } => {
                "The computer still works with it, but not for long without the power adapter. A new battery helps."
            }
            Problem::Failing => {
                "Copy your files to another disk now, and push your setup. Then replace this disk."
            }
        },
    }
}

/// The same in a few words, for a list.
pub fn short(device: &Device) -> &'static str {
    match &device.state {
        State::Works | State::Alone => "",
        State::Off { .. } => "Switched off",
        State::Problem(problem) => match problem {
            Problem::NoDriver | Problem::NoFingerprints { .. } => "No driver",
            Problem::NotLoaded { .. } => "Driver isn't running",
            Problem::Failed { .. } => "Driver couldn't start it",
            Problem::NoFirmware { .. } => "Firmware is missing",
            Problem::LockedOut => "Not let in",
            Problem::Overload { .. } => "A port was switched off",
            Problem::Unrecognized => "Doesn't say what it is",
            Problem::Worn { .. } => "Worn out",
            Problem::Failing => "May fail soon",
        },
    }
}

/// Where to go from here, if another app helps.
pub fn step(device: &Device) -> Option<Step> {
    match &device.state {
        State::Off { by_key: false } => Some(match device.group {
            Group::Bluetooth => Step {
                words: "Open Bluetooth",
                app: "settings",
                what: &["doma:settings/bluetooth"],
            },
            _ => Step {
                words: "Open Wi-Fi",
                app: "settings",
                what: &["doma:settings/wifi"],
            },
        }),
        State::Problem(Problem::NoDriver | Problem::NoFirmware { .. }) => Some(UPDATES),
        State::Problem(Problem::Failed { .. }) => Some(HISTORY),
        _ => None,
    }
}

pub fn devices(count: usize) -> String {
    match count {
        1 => "1 device".into(),
        _ => format!("{count} devices"),
    }
}

/// How the whole computer is.
pub fn sum(all: &Devices) -> String {
    match all.problems().count() {
        0 => "No problems found".into(),
        1 => "1 device has a problem".into(),
        count => format!("{count} devices have a problem"),
    }
}

/// Where the driver comes from.
pub fn version(driver: &Driver, linux: &str) -> String {
    match &driver.version {
        Some(own) => format!("{own}, with Linux {linux}"),
        None => format!("Comes with Linux {linux}"),
    }
}

/// What runs on the device itself: how it calls itself, and otherwise the files it was loaded from.
pub fn firmware(driver: &Driver) -> String {
    let files = || driver.firmware.join(", ");
    driver.firmware_version.clone().unwrap_or_else(files)
}

pub fn file(driver: &Driver) -> &str {
    driver.file.as_deref().unwrap_or(match driver.module {
        Some(_) => "",
        None => "Part of Linux itself",
    })
}

/// Everything about a device as text, for a question on the web. What belongs to this one device in the world is only in it
/// if `private` is wanted.
pub fn text(all: &Devices, device: &Device, private: bool) -> String {
    let mut lines = vec![name(device)];
    let mut say = |what: &str, value: &str| {
        if !value.is_empty() {
            lines.push(format!("{what}: {value}"));
        }
    };
    say("Type", sort(device));
    say("Maker", &device.maker);
    say("Location", &place(&device.place));
    say("Status", &status(device));
    if let Some(driver) = &device.driver {
        say("Driver", &driver.name);
        say("Driver version", &version(driver, &all.linux));
        say("Driver file", file(driver));
        say("Firmware files", &driver.firmware.join(", "));
        let running = driver.firmware_version.as_deref();
        say("Firmware version", running.unwrap_or_default());
    }
    for fact in &device.facts {
        if private || !fact.private {
            say(fact.name, &fact.value);
        }
    }
    if device.id != "computer" {
        say("Computer", &name(&all.computer));
        say("Linux", &all.linux);
    }
    lines.join("\n") + "\n"
}

/// The whole list as text, without anything that belongs to this one computer only.
pub fn list(all: &Devices) -> String {
    let mut text = text(all, &all.computer, false);
    let mut last = None;
    for device in &all.all {
        if last != Some(device.group) {
            last = Some(device.group);
            text.push_str(&format!("\n{}\n", group(device.group).0));
        }
        let driver = device.driver.as_ref().map(|driver| driver.name.as_str());
        let id = device.facts.iter().find(|fact| fact.name == "Hardware ID");
        let id = id.map(|fact| fact.value.as_str());
        let more: Vec<&str> = [id, driver, Some(short(device))]
            .into_iter()
            .flatten()
            .filter(|part| !part.is_empty())
            .collect();
        text.push_str(&format!("- {}", name(device)));
        if !more.is_empty() {
            text.push_str(&format!(" ({})", more.join(", ")));
        }
        text.push('\n');
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_on_usb_is_told_from_the_device_to_the_computer() {
        let usb = |ports: &[u32], built_in| {
            place(&Place::Usb {
                bus: 1,
                ports: ports.into(),
                built_in,
            })
        };
        assert_eq!(usb(&[9], true), "Port 9 of USB bus 1, built in");
        assert_eq!(
            usb(&[6, 2], false),
            "Port 2 of the hub in port 6 of USB bus 1"
        );
    }

    #[test]
    fn a_problem_has_a_reason_and_a_way_out() {
        for problem in [
            Problem::NoDriver,
            Problem::NoFingerprints { never: true },
            Problem::NoFingerprints { never: false },
            Problem::NotLoaded { driver: "a".into() },
            Problem::Failed {
                driver: "iwlwifi".into(),
                error: Some(110),
            },
            Problem::NoFirmware {
                file: "a.bin".into(),
            },
            Problem::LockedOut,
            Problem::Overload { port: 2 },
            Problem::Unrecognized,
            Problem::Worn { percent: 41 },
            Problem::Failing,
        ] {
            let mut device = Device::default();
            device.state = State::Problem(problem.clone());
            assert!(status(&device).ends_with('.'), "{problem:?}");
            assert!(advice(&device).ends_with('.'), "{problem:?}");
            assert!(!short(&device).is_empty(), "{problem:?}");
        }
    }
}
