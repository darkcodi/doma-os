//! Every device that this computer has: what it is, which driver it has, and what is wrong with it.
//!
//! [`Devices::read`] walks through `/sys` once. What the files can't say comes along in [`Beside`]: the kernel's messages, and
//! what services know that ask the hardware as root. Facts are here, and the sentences about them are in the app `devices`.

mod drivers;
mod journal;
mod log;
mod parts;
mod pci;
mod usb;

pub use log::kernel_log;

use crate::files::Files;
use crate::names::plain;
use drivers::Modules;
use log::Log;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// What isn't in any file that everybody may read.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Beside {
    /// What the kernel said since it started, a line for each message: [`kernel_log`]. `None` if this user may not read it.
    pub log: Option<String>,
    /// How disks feel, by their names, such as `sda` or `nvme0n1`.
    pub disks: BTreeMap<String, Health>,
    /// What runs on a network adapter itself, by its interface, such as `wlp4s0`.
    pub firmware: BTreeMap<String, String>,
    /// Network adapters that lack their firmware, by the same names.
    pub without_firmware: BTreeSet<String>,
}

/// What a disk says about itself (SMART).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Health {
    /// It expects to fail soon.
    pub failing: bool,
    /// Parts of it that can't be used any more.
    pub bad_sectors: Option<u64>,
    /// How long it has been running, all in all.
    pub hours: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Devices {
    /// The computer itself.
    pub computer: Device,
    /// By group, and in each by name.
    pub all: Vec<Device>,
    /// The version of the kernel, and so of all drivers that come with it.
    pub linux: String,
    /// The kernel's messages could be read. Without them, nobody knows about firmware that is missing.
    pub has_log: bool,
}

/// How a device moves the pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pointing {
    /// Also a trackball, and whatever else there is.
    Mouse,
    Touchpad,
    /// The TrackPoint between the keys, and its like.
    Stick,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Device {
    /// Stays the same for as long as it is plugged in there, such as `0000:04:00.0` or `1-9`.
    pub id: String,
    pub group: Group,
    /// As people know it: `Intel Wireless 8260`. Empty if nobody has a name for it.
    pub name: String,
    /// In its own words, such as `Realtek Semiconductor Co., Ltd.` Can be empty.
    pub maker: String,
    pub place: Place,
    /// The ID of the device that it is connected to. `None`: to the computer itself.
    pub above: Option<String>,
    pub driver: Option<Driver>,
    pub state: State,
    /// What else is known, for people who know what it means.
    pub facts: Vec<Fact>,
    /// For what moves the pointer, except for fingers on a display and pens.
    pub pointing: Option<Pointing>,
    /// Its folder in `/sys/devices`.
    folder: PathBuf,
    /// What the kernel's messages call it.
    called: Vec<String>,
    /// What a driver would have to be for, while it has none.
    wants: Option<String>,
}

/// What sort of device it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub enum Group {
    Batteries,
    Bluetooth,
    Cameras,
    Disks,
    Graphics,
    Displays,
    Discs,
    Fingerprint,
    Games,
    Keyboards,
    Cards,
    Pointing,
    Network,
    #[default]
    Others,
    Ports,
    Printers,
    Processors,
    SmartCards,
    Sound,
    Storage,
    System,
    Usb,
}

/// Where it is.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Place {
    #[default]
    Unknown,
    Pci {
        bus: u32,
        device: u32,
        function: u32,
    },
    /// The numbers of the ports on the way to it. All but the last are those of hubs.
    Usb {
        bus: u32,
        ports: Vec<u32>,
        built_in: bool,
    },
    /// Without a cable.
    Bluetooth,
    BuiltIn,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Driver {
    /// `iwlwifi`
    pub name: String,
    /// The kernel module that it is in. `None` if it is a part of the kernel itself.
    pub module: Option<String>,
    /// Its own number, which only few have. The others go by that of the kernel.
    pub version: Option<String>,
    pub file: Option<String>,
    /// Files that it has loaded into the device.
    pub firmware: Vec<String>,
    /// What runs on the device itself, in the words of the driver.
    pub firmware_version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum State {
    #[default]
    Works,
    /// It has no driver and needs none.
    Alone,
    /// Somebody turned off its radio, `by_key` with a key or a switch on the computer.
    Off {
        by_key: bool,
    },
    Problem(Problem),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// Linux has no driver for it.
    NoDriver,
    /// The same for a fingerprint reader, which a service would use and not the kernel. `never`: nobody has written one for this
    /// model.
    NoFingerprints { never: bool },
    /// This driver is there and fits, but nothing has loaded it.
    NotLoaded { driver: String },
    /// This driver is running and doesn't have it. `error` is the kernel's number for the reason.
    Failed { driver: String, error: Option<i32> },
    /// The driver looked for this file and didn't find it. Empty if nobody says which one.
    NoFirmware { file: String },
    /// The system doesn't let it in.
    LockedOut,
    /// What was plugged in here took too much power.
    Overload { port: u32 },
    /// Something is plugged in and doesn't say what it is.
    Unrecognized,
    /// A battery that holds only this many percent of what it held when it was new.
    Worn { percent: u8 },
    /// A disk that expects to fail soon.
    Failing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fact {
    pub name: &'static str,
    pub value: String,
    /// It is only for this one device in the world, such as a serial number. Nobody should hand it on by accident.
    pub private: bool,
}

/// Half as long as on the first day: that is when people notice.
const WORN: u8 = 50;

impl Device {
    pub fn problem(&self) -> Option<&Problem> {
        match &self.state {
            State::Problem(problem) => Some(problem),
            _ => None,
        }
    }

    fn fact(&mut self, name: &'static str, value: impl AsRef<str>) {
        self.say(name, value.as_ref(), false);
    }

    fn private(&mut self, name: &'static str, value: impl AsRef<str>) {
        self.say(name, value.as_ref(), true);
    }

    fn say(&mut self, name: &'static str, value: &str, private: bool) {
        let value = plain(value);
        if !value.is_empty() {
            self.facts.push(Fact {
                name,
                value,
                private,
            });
        }
    }

    /// The driver that this folder in `/sys` is bound to.
    fn driven_by(&mut self, files: &Files, at: &str) {
        let driver = files.place(format!("{at}/driver"));
        let name = crate::last(&driver);
        if name.is_empty() {
            return;
        }
        // One that is built into the kernel has the link as well, but nothing about how it was loaded.
        let module = files.place(format!("{at}/driver/module"));
        let module = Some(crate::last(&module)).filter(|name| !name.is_empty());
        self.driver = Some(Driver::new(files, name, module));
    }
}

impl Driver {
    fn new(files: &Files, name: &str, module: Option<&str>) -> Driver {
        let is_loaded = |module: &&str| files.has(format!("sys/module/{module}/initstate"));
        let module = module.filter(is_loaded);
        let version = module.and_then(|name| files.read(format!("sys/module/{name}/version")));
        Driver {
            name: name.into(),
            module: module.map(str::to_owned),
            version: version.map(|version| plain(&version)),
            ..Driver::default()
        }
    }
}

/// While the list is put together.
struct Finder<'a> {
    files: &'a Files,
    beside: &'a Beside,
    log: Log,
    is_portable: bool,
    all: Vec<Device>,
}

impl<'a> Finder<'a> {
    fn new(files: &'a Files, beside: &'a Beside) -> Finder<'a> {
        // Laptops, tablets and what folds into both.
        let shape = files.number("sys/class/dmi/id/chassis_type");
        Finder {
            files,
            beside,
            log: Log::new(beside.log.as_deref().unwrap_or_default()),
            is_portable: matches!(shape, Some(8..=10 | 14 | 30..=32)),
            all: Vec::new(),
        }
    }

    /// The device that this folder belongs to: the nearest one above it, or itself.
    fn owner(&mut self, folder: &Path) -> Option<&mut Device> {
        let within = self.all.iter_mut();
        within
            .filter(|device| {
                !device.folder.as_os_str().is_empty() && folder.starts_with(&device.folder)
            })
            .max_by_key(|device| device.folder.components().count())
    }

    /// What is wrong with a device by now stays, because it was the better reason.
    fn blame(&mut self, folder: &Path, problem: Problem) {
        if let Some(device) = self.owner(folder)
            && device.problem().is_none()
        {
            device.state = State::Problem(problem);
        }
    }
}

impl Devices {
    pub fn read(files: &Files, beside: &Beside) -> Devices {
        let linux = files.read("proc/sys/kernel/osrelease").unwrap_or_default();
        let mut finder = Finder::new(files, beside);
        pci::add(&mut finder);
        // Before what else is on USB, because a receiver for a mouse is a mouse to everybody.
        parts::input(&mut finder);
        usb::add(&mut finder);
        parts::add(&mut finder);
        parts::radios(&mut finder);

        let Finder { log, mut all, .. } = finder;
        let modules = Modules::of(files, &linux);
        drivers::explain(files, &modules, &mut all);
        for device in &mut all {
            log.about(device);
        }
        modules.find(&mut all);
        connect(&mut all);
        all.sort_by_cached_key(|device| {
            (device.group, device.name.to_lowercase(), device.id.clone())
        });
        Devices {
            computer: parts::computer(files, &linux),
            all,
            linux,
            has_log: beside.log.is_some(),
        }
    }

    /// Only what people type on and point with. Unlike [`read`](Devices::read), this is quick, and says nothing of drivers that are
    /// missing.
    pub fn inputs(files: &Files) -> Vec<Device> {
        let beside = Beside::default();
        let mut finder = Finder::new(files, &beside);
        parts::input(&mut finder);
        finder.all.sort_by_cached_key(|device| {
            (device.group, device.name.to_lowercase(), device.id.clone())
        });
        finder.all
    }

    pub fn get(&self, id: &str) -> Option<&Device> {
        let mut all = std::iter::once(&self.computer).chain(&self.all);
        all.find(|device| device.id == id)
    }

    pub fn problems(&self) -> impl Iterator<Item = &Device> {
        self.all.iter().filter(|device| device.problem().is_some())
    }

    /// Those that hang on this one, or on the computer itself.
    pub fn below<'a>(&'a self, id: Option<&'a str>) -> impl Iterator<Item = &'a Device> {
        self.all
            .iter()
            .filter(move |device| device.above.as_deref() == id)
    }
}

/// Which device hangs on which other one, by their folders.
fn connect(all: &mut [Device]) {
    let above: Vec<Option<String>> = all
        .iter()
        .map(|device| {
            let around = all.iter().filter(|other| {
                !other.folder.as_os_str().is_empty()
                    && other.folder != device.folder
                    && device.folder.starts_with(&other.folder)
            });
            let nearest = around.max_by_key(|other| other.folder.components().count());
            nearest.map(|other| other.id.clone())
        })
        .collect();
    for (device, above) in all.iter_mut().zip(above) {
        device.above = above;
    }
}

#[cfg(test)]
mod tests;
