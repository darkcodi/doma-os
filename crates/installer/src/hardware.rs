//! Step 1: whether Doma works on this computer, and what it has to know about it.
//!
//! Everything is read from `/sys` and `/proc`, the same places where `nixos-generate-config` looks. That program writes
//! Nix code, and a profile holds none.

use crate::disks::Disk;
use crate::error::{Error, Result};
use crate::job::Job;
use crate::places::Places;
use crate::udev::{Record, line, module, names, shown};
use doma_profile::Hardware;
use std::collections::BTreeSet;

/// One line for each thing that Doma needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    /// A stable name for tests, such as `secure-boot`.
    pub key: String,
    /// Such as `Secure Boot`.
    pub name: String,
    /// Such as `Off`.
    pub found: String,
    pub verdict: Verdict,
    /// What it means or what to do about it. Empty if all is well.
    pub fix: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Fine,
    /// Doma works, and something doesn't.
    Careful,
    /// Doma can't be installed like this.
    Stops,
}

/// What step 1 has found.
#[derive(Debug, Clone, PartialEq)]
pub struct Computer {
    /// Maker and model, such as `Lenovo ThinkPad T460s`.
    pub model: String,
    pub checks: Vec<Check>,
    /// For `hardware.toml`. The disk is added once there is a plan for it.
    pub hardware: Hardware,
}

impl Computer {
    /// Why Doma can't be installed on this computer, if there is a reason.
    pub fn obstacle(&self) -> Option<&Check> {
        self.checks
            .iter()
            .find(|check| check.verdict == Verdict::Stops)
    }
}

const SECURE_BOOT: &str = "firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c";

/// Working out a system takes up to 1 GB, and the live desktop runs from memory as well.
const LEAST_MEMORY: u64 = 1_900_000_000;
const SOME_MEMORY: u64 = 3_700_000_000;

/// The drivers for graphics cards that Doma starts early, so that the first picture has the right size.
const GRAPHICS: &[&str] = &[
    "amdgpu",
    "i915",
    "xe",
    "radeon",
    "virtio_gpu",
    "bochs",
    "nouveau",
];

/// Looks at everything, and changes nothing. `disks` is what [`crate::disks::list`] has found.
pub fn check(places: &Places, disks: &[Disk], job: &Job) -> Result<Computer> {
    job.say("Looking at the hardware");
    let processor = Processor::read(places)?;
    let mut checks = vec![
        start(places),
        secure_boot(places),
        processor.check(),
        memory(places),
    ];
    let devices = pci(places);
    checks.extend(graphics(&devices));
    checks.extend(wireless(places, &devices));
    checks.push(usable_disks(disks));
    job.check()?;
    Ok(Computer {
        model: model(places),
        checks,
        hardware: detect(places, &processor, &devices),
    })
}

fn made(key: &str, name: &str, found: impl Into<String>, verdict: Verdict, fix: &str) -> Check {
    Check {
        key: key.into(),
        name: name.into(),
        found: found.into(),
        verdict,
        fix: fix.into(),
    }
}

fn start(places: &Places) -> Check {
    if places.sys.join("firmware/efi").is_dir() {
        return made("start", "Start", "UEFI", Verdict::Fine, "");
    }
    let fix = "Choose UEFI in the computer's firmware, and start from the drive again. Doma doesn't start any other way.";
    made("start", "Start", "BIOS", Verdict::Stops, fix)
}

fn secure_boot(places: &Places) -> Check {
    // Four bytes with the variable's attributes, then its value.
    let on =
        std::fs::read(places.sys.join(SECURE_BOOT)).is_ok_and(|value| value.get(4) == Some(&1));
    if !on {
        return made("secure-boot", "Secure Boot", "Off", Verdict::Fine, "");
    }
    let fix = "Turn it off in the computer's firmware, usually with F1, F2 or Del at the start.";
    made("secure-boot", "Secure Boot", "On", Verdict::Stops, fix)
}

struct Processor {
    platform: &'static str,
    name: String,
    vendor: Option<&'static str>,
    virtualization: Option<&'static str>,
    /// This is a virtual machine.
    virtual_machine: bool,
}

impl Processor {
    fn read(places: &Places) -> Result<Processor> {
        // The installer itself runs on it.
        let platform = match std::env::consts::ARCH {
            "x86_64" => "x86_64-linux",
            "aarch64" => "aarch64-linux",
            other => {
                return Err(Error::other(format!(
                    "Doma doesn't run on {other} processors."
                )));
            }
        };
        let path = places.proc.join("cpuinfo");
        let text = std::fs::read_to_string(&path).map_err(crate::error::at(&path))?;
        let value = |wanted: &str| {
            text.lines()
                .filter_map(|line| line.split_once(':'))
                .find(|(name, _)| name.trim() == wanted)
                .map(|(_, value)| value.trim())
        };
        let flags: BTreeSet<&str> = value("flags").unwrap_or_default().split(' ').collect();
        Ok(Processor {
            platform,
            name: value("model name")
                .and_then(shown)
                .unwrap_or_else(|| "Unknown".into()),
            vendor: match value("vendor_id") {
                Some("AuthenticAMD") => Some("amd"),
                Some("GenuineIntel") => Some("intel"),
                _ => None,
            },
            virtualization: [("svm", "kvm-amd"), ("vmx", "kvm-intel")]
                .into_iter()
                .find(|(flag, _)| flags.contains(flag))
                .map(|(_, module)| module),
            virtual_machine: flags.contains("hypervisor"),
        })
    }

    fn check(&self) -> Check {
        let name = self
            .name
            .replace("(R)", "")
            .replace("(TM)", "")
            .replace(" CPU", "");
        let name = name
            .split(" @ ")
            .next()
            .unwrap_or_default()
            .trim()
            .to_owned();
        made(
            "processor",
            "Processor",
            format!("{name}, 64 bit"),
            Verdict::Fine,
            "",
        )
    }
}

fn memory(places: &Places) -> Check {
    let text = std::fs::read_to_string(places.proc.join("meminfo")).unwrap_or_default();
    let kilobytes = text
        .lines()
        .find_map(|line| line.strip_prefix("MemTotal:"))
        .and_then(|rest| rest.split_whitespace().next()?.parse::<u64>().ok())
        .unwrap_or(0);
    let bytes = kilobytes * 1024;
    // The kernel keeps a part for itself. People know the number on the box, which is the next whole one.
    let found = format!("{} GB", bytes.div_ceil(1 << 30));
    let (verdict, fix) = match bytes {
        ..LEAST_MEMORY => (
            Verdict::Stops,
            "Doma needs 2 GB to work out a system, and 8 GB to be comfortable.",
        ),
        LEAST_MEMORY..SOME_MEMORY => (
            Verdict::Careful,
            "Enough for Doma, but installing takes longer and large apps may not fit.",
        ),
        _ => (Verdict::Fine, ""),
    };
    made("memory", "Memory", found, verdict, fix)
}

/// One device on the PCI bus.
struct Pci {
    /// `03` for graphics, `01` for storage, `0c03` for USB.
    class: String,
    vendor: String,
    /// The whole name, such as `Intel HD Graphics 520`.
    name: String,
    module: Option<String>,
}

fn pci(places: &Places) -> Vec<Pci> {
    let bus = places.sys.join("bus/pci/devices");
    names(&bus)
        .into_iter()
        .map(|slot| {
            let folder = bus.join(&slot);
            let hex = |name: &str| {
                line(&folder.join(name))
                    .unwrap_or_default()
                    .trim_start_matches("0x")
                    .to_lowercase()
            };
            let known = Record::read(&places.udev, &format!("+pci:{slot}"));
            let maker = match hex("vendor").as_str() {
                "8086" => Some("Intel".to_owned()),
                "1002" | "1022" => Some("AMD".to_owned()),
                "10de" => Some("NVIDIA".to_owned()),
                _ => known.get("ID_VENDOR_FROM_DATABASE").and_then(shown),
            };
            // `Navi 48 [Radeon RX 9070/9070 XT/9070 GRE]`: people know the part in brackets.
            let model =
                known
                    .get("ID_MODEL_FROM_DATABASE")
                    .and_then(shown)
                    .map(|model| {
                        match model
                            .rsplit_once('[')
                            .and_then(|(_, rest)| rest.split_once(']'))
                        {
                            Some((inside, _)) if !inside.is_empty() => inside.to_owned(),
                            _ => model,
                        }
                    });
            let name = match (maker, model) {
                (Some(maker), Some(model)) if !model.starts_with(&maker) => {
                    format!("{maker} {model}")
                }
                (_, Some(model)) => model,
                (Some(maker), None) => maker,
                (None, None) => "Unknown".into(),
            };
            Pci {
                class: hex("class"),
                vendor: hex("vendor"),
                name,
                module: module(&folder),
            }
        })
        .collect()
}

fn graphics(devices: &[Pci]) -> Vec<Check> {
    let cards: Vec<&Pci> = devices
        .iter()
        .filter(|device| device.class.starts_with("03"))
        .collect();
    // The one that Doma uses comes first.
    let (nvidia, open): (Vec<&Pci>, Vec<&Pci>) =
        cards.into_iter().partition(|card| card.vendor == "10de");
    let mut checks = Vec::new();
    for card in &open {
        let (verdict, fix) = match card.module {
            Some(_) => (Verdict::Fine, ""),
            None => (
                Verdict::Careful,
                "There is no driver for it, so Doma draws with the processor. That is slow.",
            ),
        };
        checks.push(made("", "Graphics", &card.name, verdict, fix));
    }
    for card in &nvidia {
        let fix = match open.is_empty() {
            true => "Doma has no support for NVIDIA yet. The desktop may be slow, or stay dark.",
            false => "Doma leaves it unused.",
        };
        checks.push(made("", "Graphics", &card.name, Verdict::Careful, fix));
    }
    if checks.is_empty() {
        let fix = "Doma draws with the processor. That is slow.";
        checks.push(made("", "Graphics", "None", Verdict::Careful, fix));
    }
    for (at, check) in checks.iter_mut().enumerate() {
        check.key = if at == 0 {
            "graphics".into()
        } else {
            format!("graphics-{}", at + 1)
        };
        if at > 0 {
            check.name = "Second graphics chip".into();
        }
    }
    checks
}

/// Wi-Fi, if there is a card for it.
fn wireless(places: &Places, devices: &[Pci]) -> Option<Check> {
    let interfaces = places.sys.join("class/net");
    let works = names(&interfaces).iter().any(|name| {
        let folder = interfaces.join(name);
        folder.join("wireless").is_dir() || folder.join("phy80211").exists()
    });
    let card = devices
        .iter()
        .find(|device| device.class.starts_with("0280"));
    let name = card.map_or("USB", |card| &card.name);
    match (works, card) {
        (true, _) => Some(made("wifi", "Wi-Fi", name, Verdict::Fine, "")),
        (false, Some(_)) => {
            let fix = "There is no driver for it. Use a cable or a USB adapter.";
            Some(made("wifi", "Wi-Fi", name, Verdict::Careful, fix))
        }
        (false, None) => None,
    }
}

fn usable_disks(disks: &[Disk]) -> Check {
    let usable = disks.iter().filter(|disk| disk.refused.is_none()).count();
    let found = format!("{usable} that Doma fits on");
    if usable > 0 {
        return made("disk", "Disks", found, Verdict::Fine, "");
    }
    made(
        "disk",
        "Disks",
        "None that Doma fits on",
        Verdict::Stops,
        "Connect a disk with at least 40 GB.",
    )
}

/// `Lenovo ThinkPad T460s`
fn model(places: &Places) -> String {
    let folder = places.sys.join("class/dmi/id");
    // Makers write this into boards that they sell without a computer around them.
    let real = |text: &String| {
        let text = text.to_lowercase();
        ![
            "default string",
            "to be filled",
            "system manufacturer",
            "system product",
            "system version",
            "o.e.m.",
        ]
        .iter()
        .any(|filler| text.contains(filler))
    };
    let read = |name: &str| {
        line(&folder.join(name))
            .as_deref()
            .and_then(shown)
            .filter(real)
    };
    let maker = read("sys_vendor").map(|maker| match maker.as_str() {
        "LENOVO" => "Lenovo".into(),
        _ => maker,
    });
    // Lenovo keeps a number where others have the name.
    let product = match maker.as_deref() {
        Some("Lenovo") => read("product_version").or_else(|| read("product_name")),
        _ => read("product_name"),
    };
    match (maker, product) {
        (Some(maker), Some(product))
            if product.to_lowercase().starts_with(&maker.to_lowercase()) =>
        {
            product
        }
        (Some(maker), Some(product)) => format!("{maker} {product}"),
        (one, other) => one.or(other).unwrap_or_else(|| "Unknown computer".into()),
    }
}

/// What `hardware.toml` says, except for the disk.
fn detect(places: &Places, processor: &Processor, devices: &[Pci]) -> Hardware {
    let mut early = BTreeSet::new();
    let needed = |class: &str| {
        ["01", "0c00", "0c03"]
            .iter()
            .any(|kind| class.starts_with(kind))
    };
    early.extend(
        devices
            .iter()
            .filter(|device| needed(&device.class))
            .filter_map(|device| device.module.clone()),
    );

    // Keyboards and disks on USB, or the passphrase couldn't be typed.
    let bus = places.sys.join("bus/usb/devices");
    for name in names(&bus) {
        let folder = bus.join(name);
        let is = |file: &str, value: u64| {
            line(&folder.join(file)).is_some_and(|text| text.parse() == Ok(value))
        };
        if is("bInterfaceClass", 8) || (is("bInterfaceClass", 3) && is("bInterfaceProtocol", 1)) {
            early.extend(module(&folder));
        }
    }
    for class in ["class/block", "class/mmc_host"] {
        let folder = places.sys.join(class);
        early.extend(
            names(&folder)
                .into_iter()
                .filter_map(|name| module(&folder.join(name).join("device"))),
        );
    }

    let graphics: BTreeSet<String> = devices
        .iter()
        .filter(|device| device.class.starts_with("03"))
        // A second NVIDIA chip stays unused.
        .filter_map(|device| device.module.clone())
        .map(|module| {
            if module == "virtio_pci" {
                "virtio_gpu".into()
            } else {
                module
            }
        })
        .filter(|module| GRAPHICS.contains(&module.as_str()))
        .collect();
    let mut graphics: Vec<String> = graphics.into_iter().collect();
    if graphics.len() > 1 {
        graphics.retain(|module| module != "nouveau");
    }

    Hardware {
        platform: processor.platform.into(),
        firmware: !processor.virtual_machine,
        microcode: processor
            .vendor
            .filter(|_| !processor.virtual_machine)
            .map(Into::into),
        kernel_modules: processor
            .virtualization
            .map(Into::into)
            .into_iter()
            .collect(),
        initrd_modules: early
            .into_iter()
            .filter(|module| is_module(module))
            .collect(),
        graphics,
        disks: Vec::new(),
        displays: Vec::new(),
        projection: Default::default(),
    }
}

fn is_module(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

/// Bytes of memory that are free for something large.
pub(crate) fn free_memory(places: &Places) -> u64 {
    let text = std::fs::read_to_string(places.proc.join("meminfo")).unwrap_or_default();
    let line = text
        .lines()
        .find_map(|line| line.strip_prefix("MemAvailable:"));
    line.and_then(|rest| rest.split_whitespace().next()?.parse::<u64>().ok())
        .unwrap_or(0)
        * 1024
}
