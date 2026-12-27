//! What this computer is and what is built into it: facts for System Properties, from files that everybody may read.
//!
//! [`Machine::look`] reads all of it once. That takes a moment when a graphics card sleeps, so it belongs on a thread of its
//! own. [`Files`] reads `/proc`, `/sys` and the notes of udev, and [`names`] makes names out of what the lists of all devices
//! say, for whoever wants to know more than this.
//!
//! [`devices`] is the whole list: every device with its driver, and what is wrong with it.
//!
//! What a file doesn't say stays empty. Serial numbers are only for root, and nobody needs them here. Names come from the
//! devices, so whoever shows them must expect anything in them.

pub mod devices;
mod disks;
mod displays;
#[cfg(any(test, feature = "fake"))]
pub mod fake;
mod files;
pub mod names;

pub use disks::{Disk, Space};
pub use displays::Display;
pub use files::{Files, Notes, last};

use names::{device_name, maker, with_maker};
use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Machine {
    /// `Lenovo ThinkPad T460s`. Empty if nobody has written it into the computer.
    pub model: String,
    /// `Intel Core i5-6300U`
    pub processor: String,
    /// Real cores, not the threads on them.
    pub cores: usize,
    /// In bytes: what is in the slots, or else about what the kernel counts.
    pub memory: u64,
    /// `DDR4`
    pub memory_kind: String,
    pub disks: Vec<Disk>,
    /// Who made the graphics.
    pub graphics: Vec<Graphics>,
    /// The graphics by their names.
    pub cards: Vec<String>,
    /// Displays that are plugged in.
    pub displays: Vec<Display>,
    pub network: Vec<Adapter>,
    /// What makes the sound, such as `Realtek ALC293`.
    pub sound: Vec<String>,
    pub batteries: Vec<Battery>,
    /// For how long the computer had been running when this was read.
    pub up: Option<Duration>,
    /// The name it has on the network.
    pub host: String,
    /// The number of its NixOS, `26.05`. Empty on another system.
    pub nixos: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Graphics {
    Radeon,
    Intel,
    Nvidia,
    /// In a virtual machine.
    Virtual,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Adapter {
    /// Empty if nobody has a name for it.
    pub name: String,
    pub wireless: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Battery {
    /// How much it holds now, in percent of what it held when it was new.
    pub health: Option<u8>,
    /// How often it was charged and used up, all in all.
    pub cycles: Option<u32>,
}

impl Graphics {
    pub fn name(self) -> &'static str {
        match self {
            Graphics::Radeon => "Radeon",
            Graphics::Intel => "Intel",
            Graphics::Nvidia => "NVIDIA",
            Graphics::Virtual => "Virtual",
        }
    }

    fn of(maker: &str) -> Option<Graphics> {
        match maker {
            "0x1002" => Some(Graphics::Radeon),
            "0x8086" => Some(Graphics::Intel),
            "0x10de" => Some(Graphics::Nvidia),
            "0x1af4" | "0x1234" => Some(Graphics::Virtual),
            _ => None,
        }
    }
}

impl Machine {
    /// This computer.
    pub fn look() -> Machine {
        Machine::at(&Files::here(), &disks::space)
    }

    /// The computer with these files. Only the kernel can say how full a disk is.
    pub fn at(files: &Files, space: &dyn Fn(&Path) -> Option<Space>) -> Machine {
        let (memory, memory_kind) = memory(files);
        let mut machine = Machine {
            model: model(files),
            processor: processor(files),
            cores: cores(files),
            memory,
            memory_kind,
            disks: disks::all(files, space),
            network: network(files),
            sound: sound(files),
            batteries: batteries(files),
            up: files.read("proc/uptime").and_then(|text| {
                let seconds: f64 = text.split(' ').next()?.parse().ok()?;
                Duration::try_from_secs_f64(seconds).ok()
            }),
            host: files.read("proc/sys/kernel/hostname").unwrap_or_default(),
            nixos: nixos(files),
            ..Machine::default()
        };
        machine.look_at_graphics(files);
        machine
    }

    fn look_at_graphics(&mut self, files: &Files) {
        let mut makers = BTreeSet::new();
        for name in files.names("sys/class/drm") {
            let at = format!("sys/class/drm/{name}");
            if is_numbered(&name, "card") {
                let device = format!("{at}/device");
                let maker = files.read(format!("{device}/vendor")).unwrap_or_default();
                let maker = Graphics::of(&maker);
                makers.extend(maker);
                let named = device_name(&files.notes_about(&device), true);
                let known = || maker.map(|maker| maker.name().to_string());
                self.cards.extend(named.or_else(known));
            } else if files.read(format!("{at}/status")).as_deref() == Some("connected") {
                self.displays.push(displays::read(files, &name));
            }
        }
        self.graphics = makers.into_iter().collect();
    }
}

fn is_numbered(name: &str, start: &str) -> bool {
    let rest = name.strip_prefix(start);
    rest.is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
}

/// Somebody plugged it in, so it isn't a part of the computer.
fn is_on_usb(place: &Path) -> bool {
    place.to_string_lossy().contains("/usb")
}

fn model(files: &Files) -> String {
    /// What is there if whoever built the computer wrote nothing.
    const NOTHING: &[&str] = &[
        "",
        "default string",
        "invalid",
        "none",
        "not applicable",
        "not available",
        "not specified",
        "o.e.m.",
        "system manufacturer",
        "system product name",
        "system version",
        "to be filled by o.e.m.",
        "unknown",
    ];
    let say = |what: &str| {
        let text = files.read(format!("sys/class/dmi/id/{what}"))?;
        (!NOTHING.contains(&text.to_lowercase().as_str())).then_some(text)
    };
    let from = say("sys_vendor").unwrap_or_default();
    // Lenovo has the name in another place, and a number such as "20F9CTO1WW" in this one.
    let own = match from.as_str() {
        "LENOVO" => say("product_version").or_else(|| say("product_name")),
        _ => say("product_name"),
    };
    match (own, say("board_name")) {
        (Some(name), _) => with_maker(&maker(&from), &name),
        // Somebody put it together from parts.
        (None, Some(board)) => with_maker(&maker(&say("board_vendor").unwrap_or(from)), &board),
        (None, None) => maker(&from),
    }
}

fn processor(files: &Files) -> String {
    let text = files.read("proc/cpuinfo").unwrap_or_default();
    let line = |key: &str| {
        let mut lines = text.lines().filter_map(|line| line.split_once(':'));
        lines.find(|(name, _)| name.trim() == key)
    };
    // An ARM computer only has the second one.
    let name = line("model name").or_else(|| line("Model"));
    names::processor(name.map(|(_, name)| name).unwrap_or_default())
}

fn cores(files: &Files) -> usize {
    let cpus = "sys/devices/system/cpu";
    let cores: BTreeSet<(String, String)> = files
        .names(cpus)
        .iter()
        .filter(|name| is_numbered(name, "cpu"))
        .filter_map(|name| {
            let at = format!("{cpus}/{name}/topology");
            let package = files.read(format!("{at}/physical_package_id"))?;
            Some((package, files.read(format!("{at}/core_id"))?))
        })
        .collect();
    match cores.len() {
        0 => std::thread::available_parallelism().map_or(0, |n| n.get()),
        n => n,
    }
}

const GIB: f64 = (1u64 << 30) as f64;

/// How much memory there is, and of which kind.
fn memory(files: &Files) -> (u64, String) {
    let notes = files.notes("+dmi:id");
    let mut sum = 0;
    let mut kind = String::new();
    for (key, value) in &notes {
        let slot = key.strip_prefix("MEMORY_DEVICE_");
        let slot = slot.and_then(|slot| slot.strip_suffix("_SIZE"));
        let slot = slot.filter(|slot| slot.bytes().all(|b| b.is_ascii_digit()));
        let (Some(slot), Ok(bytes)) = (slot, value.parse::<u64>()) else {
            continue;
        };
        sum += bytes;
        let said = notes.get(&format!("MEMORY_DEVICE_{slot}_TYPE"));
        if let Some(said) = said.filter(|said| *said != "Unknown" && *said != "Other") {
            kind = said.clone();
        }
    }
    if sum > 0 {
        return (sum, kind);
    }
    let counted = files.read("proc/meminfo").and_then(|text| {
        let line = text.lines().find_map(|l| l.strip_prefix("MemTotal:"))?;
        let kib: u64 = line.trim().strip_suffix("kB")?.trim().parse().ok()?;
        Some(memory_as_sold(kib * 1024) << 30)
    });
    (counted.unwrap_or(0), String::new())
}

/// The kernel keeps a part for itself, so a computer sold with 64 GB says 62.7. This is the number on the box.
fn memory_as_sold(bytes: u64) -> u64 {
    let gib = bytes as f64 / GIB;
    // Memory comes in powers of two, or three quarters of one: 24, 48, 96. A laptop with 4 GB of its own and one slot can
    // have 20 or 36.
    let sizes = (0..=12)
        .flat_map(|n| [1u64 << n, 3 << n])
        .chain([20, 36, 40]);
    // A graphics chip without memory of its own can take up to a tenth.
    let fits = sizes.filter(|size| *size as f64 >= gib && *size as f64 * 0.88 <= gib);
    fits.min().unwrap_or(gib.round().max(1.0) as u64)
}

fn network(files: &Files) -> Vec<Adapter> {
    let mut list = Vec::new();
    for name in files.names("sys/class/net") {
        let at = format!("sys/class/net/{name}");
        // One that is only made up, such as a bridge, has none.
        if !files.has(format!("{at}/device")) {
            continue;
        }
        let number = files.read(format!("{at}/ifindex")).unwrap_or_default();
        list.push(Adapter {
            name: device_name(&files.notes(&format!("n{number}")), false).unwrap_or_default(),
            wireless: files.has(format!("{at}/phy80211")),
        });
    }
    list.sort_by_key(|adapter| !adapter.wireless);
    list
}

/// Without what only hands the sound on to a display.
fn sound(files: &Files) -> Vec<String> {
    let mut list = Vec::new();
    let cards = files.read("proc/asound/cards").unwrap_or_default();
    // " 0 [PCH            ]: HDA-Intel - HDA Intel PCH", and a second line with where it is.
    for line in cards.lines() {
        let Some((left, right)) = line.split_once("]: ") else {
            continue;
        };
        let number = left.split_whitespace().next().unwrap_or_default();
        if is_on_usb(&files.place(format!("sys/class/sound/card{number}/device"))) {
            continue;
        }
        let mut chips = chips(files, number);
        if chips.is_empty() {
            chips.extend(right.split_once(" - ").map(|(_, name)| name.trim().into()));
        }
        chips.retain(|chip| !chip.contains("HDMI") && !chip.contains("Display"));
        list.extend(chips);
    }
    list.dedup();
    list
}

/// What makes the sound on this card, such as `Realtek ALC293`.
fn chips(files: &Files, number: &str) -> Vec<String> {
    let at = format!("proc/asound/card{number}");
    let names = files.names(&at);
    let codecs = names.iter().filter(|name| name.starts_with("codec#"));
    let chips = codecs.filter_map(|name| {
        let text = files.read(format!("{at}/{name}"))?;
        let chip = text.lines().next()?.strip_prefix("Codec:")?;
        Some(chip.trim().to_string())
    });
    chips.collect()
}

fn batteries(files: &Files) -> Vec<Battery> {
    let mut list = Vec::new();
    for name in files.names("sys/class/power_supply") {
        let at = format!("sys/class/power_supply/{name}");
        let say = |what: &str| files.read(format!("{at}/{what}"));
        // A mouse has one, too.
        let is_ours = say("type").as_deref() == Some("Battery")
            && say("scope").as_deref() != Some("Device")
            && say("present").as_deref() != Some("0");
        if !is_ours {
            continue;
        }
        let number = |what: &str| files.number(format!("{at}/{what}")).filter(|n| *n > 0);
        let part = |now: &str, new: &str| {
            let percent = number(now)? as f64 * 100.0 / number(new)? as f64;
            Some(percent.round().min(100.0) as u8)
        };
        list.push(Battery {
            health: part("energy_full", "energy_full_design")
                .or_else(|| part("charge_full", "charge_full_design")),
            // Many say 0 and mean that they don't count.
            cycles: number("cycle_count").and_then(|n| n.try_into().ok()),
        });
    }
    list
}

fn nixos(files: &Files) -> String {
    let text = files.read("etc/os-release").unwrap_or_default();
    let say = |key: &str| {
        let line = text.lines().find_map(|line| line.strip_prefix(key));
        line.unwrap_or_default().trim_matches('"')
    };
    match say("ID=") {
        "nixos" => say("VERSION_ID=").into(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests;
