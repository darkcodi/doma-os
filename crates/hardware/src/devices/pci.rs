//! What is on the PCI bus. That is nearly everything built into a computer, and all the chips between it.

use super::{Device, Finder, Group, Place, Problem, State};
use crate::files::Files;
use crate::names::{device_name, plain};

fn hex(text: &str) -> Option<u32> {
    u32::from_str_radix(text.trim_start_matches("0x"), 16).ok()
}

/// `0000:04:00.0`
fn place(slot: &str) -> Option<Place> {
    let mut parts = slot.split([':', '.']).skip(1).map(hex);
    Some(Place::Pci {
        bus: parts.next()??,
        device: parts.next()??,
        function: parts.next()??,
    })
}

/// By the number that says what a device is for (PCI Code and ID Assignment Specification).
fn group(class: u32, name: &str) -> Group {
    match (class >> 16, class >> 8 & 0xff) {
        (0x01, _) => Group::Storage,
        (0x02, _) => Group::Network,
        (0x03, _) => Group::Graphics,
        (0x04, 0x00) => Group::Cameras,
        (0x04, _) => Group::Sound,
        (0x07, 0x00..=0x03) => Group::Ports,
        (0x08, 0x05) => Group::Cards,
        (0x0c, 0x03) => Group::Usb,
        (0x0d, 0x11) => Group::Bluetooth,
        (0x0d, _) => Group::Network,
        // Bridges, clocks, memory and the like. Most of them need no driver.
        (0x05 | 0x06 | 0x07 | 0x08 | 0x0b | 0x0c | 0x10 | 0x11 | 0x12 | 0x13, _) => Group::System,
        // Its maker didn't say.
        _ if name.to_lowercase().contains("card reader") => Group::Cards,
        _ => Group::Others,
    }
}

pub(super) fn add(finder: &mut Finder) {
    let files = finder.files;
    for slot in files.names("sys/bus/pci/devices") {
        let at = format!("sys/bus/pci/devices/{slot}");
        let say = |what: &str| files.read(format!("{at}/{what}"));
        let class = say("class").as_deref().and_then(hex).unwrap_or(0xff0000);
        let notes = files.notes(&format!("+pci:{slot}"));
        let name = device_name(&notes, class >> 16 == 0x03).unwrap_or_default();
        let maker = notes.get("ID_VENDOR_FROM_DATABASE");
        let mut device = Device {
            id: slot.clone(),
            group: group(class, &name),
            name: plain(&name),
            maker: plain(maker.map(String::as_str).unwrap_or_default()),
            place: place(&slot).unwrap_or_default(),
            folder: files.place(&at),
            called: vec![slot.clone()],
            ..Device::default()
        };
        device.driven_by(files, &at);
        if device.driver.is_none() {
            match device.group {
                Group::System => device.state = State::Alone,
                _ => {
                    device.state = State::Problem(Problem::NoDriver);
                    device.wants = say("modalias");
                }
            }
        }
        about(files, &at, &mut device);
        if let Some(name) = notes.get("ID_PCI_SUBCLASS_FROM_DATABASE") {
            device.fact("Class", name);
        }
        for network in files.names(format!("{at}/net")) {
            finder.beside.about_network(files, &network, &mut device);
        }
        for card in files.names(format!("{at}/sound")) {
            if let Some(number) = card.strip_prefix("card") {
                device.fact("Chip", crate::chips(files, number).join(", "));
            }
        }
        finder.all.push(device);
    }
}

/// Numbers from the bus itself.
fn about(files: &Files, at: &str, device: &mut Device) {
    let say = |what: &str| files.read(format!("{at}/{what}"));
    let id = |what: &str| say(what).map(|id| id.trim_start_matches("0x").to_owned());
    let pair = |first: &str, second: &str| Some(format!("{}:{}", id(first)?, id(second)?));
    if let Some(id) = pair("vendor", "device") {
        device.fact("Hardware ID", format!("PCI {id}"));
    }
    if let Some(id) = pair("subsystem_vendor", "subsystem_device") {
        device.fact("Subsystem", id);
    }
    device.fact("Revision", id("revision").unwrap_or_default());
    // `2.5 GT/s PCIe`
    if let (Some(speed), Some(lanes)) = (say("current_link_speed"), say("current_link_width"))
        && let Some(speed) = speed.strip_suffix(" PCIe")
        && lanes != "0"
    {
        let lanes = match lanes.as_str() {
            "1" => "1 lane".into(),
            more => format!("{more} lanes"),
        };
        device.fact("Connection", format!("PCI Express, {speed}, {lanes}"));
    }
    let irq = say("irq").filter(|irq| irq != "0" && irq != "255");
    device.fact("Interrupt", irq.unwrap_or_default());
    // From, to and what it is, a line for each.
    for line in say("resource").unwrap_or_default().lines() {
        let mut numbers = line.split(' ').map(|text| {
            let text = text.trim_start_matches("0x");
            u64::from_str_radix(text, 16).unwrap_or(0)
        });
        let (Some(from), Some(to), Some(what)) = (numbers.next(), numbers.next(), numbers.next())
        else {
            continue;
        };
        let name = match what {
            _ if to <= from => continue,
            what if what & 0x200 != 0 => "Memory",
            what if what & 0x100 != 0 => "Ports",
            _ => continue,
        };
        device.fact(name, format!("{from:08x} to {to:08x}"));
    }
}

impl super::Beside {
    pub(super) fn about_network(&self, files: &Files, network: &str, device: &mut Device) {
        device.fact("Interface", network);
        let address = files.read(format!("sys/class/net/{network}/address"));
        device.private("Address", address.unwrap_or_default());
        device.called.push(network.into());
        if let Some(version) = self.firmware.get(network)
            && let Some(driver) = &mut device.driver
        {
            driver.firmware_version = Some(plain(version)).filter(|version| !version.is_empty());
        }
        if self.without_firmware.contains(network) && device.problem().is_none() {
            let file = String::new();
            device.state = State::Problem(Problem::NoFirmware { file });
        }
    }
}
