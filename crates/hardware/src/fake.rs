//! A made-up laptop: a ThinkPad T460s with what such a computer has in these files. For tests, and for pictures that show
//! nobody's computer.

use crate::devices::{Beside, Health};
use crate::{Files, Machine, Space};
use std::fs;
use std::io;
use std::os::unix::fs::symlink;
use std::path::{Component, Path, PathBuf};

const PCI: &str = "sys/devices/pci0000:00";

/// Writes a file below `root`, with the folders to it.
pub fn write(root: &Path, path: &str, text: impl AsRef<[u8]>) -> io::Result<()> {
    let path = root.join(path);
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    fs::write(path, text)
}

/// Makes a link below `root` to something else there, as relative as the ones in `/sys`.
pub fn link(root: &Path, path: &str, to: &str) -> io::Result<()> {
    let deep = Path::new(path).components().count().saturating_sub(1);
    let up: PathBuf = std::iter::repeat_n(Component::ParentDir, deep).collect();
    let path = root.join(path);
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    symlink(up.join(to), path)
}

fn noted(root: &Path, id: &str, notes: &[(&str, &str)]) -> io::Result<()> {
    let lines = notes
        .iter()
        .map(|(key, value)| format!("E:{key}={value}\n"));
    let text: String = std::iter::once("I:1\n".to_string()).chain(lines).collect();
    write(root, &format!("run/udev/data/{id}"), text)
}

/// 128 bytes in which a display says what it is: its size in millimeters, and its name.
pub fn edid(width: u16, height: u16, name: &str) -> Vec<u8> {
    let mut edid = vec![0; 128];
    edid[21] = (width / 10) as u8;
    edid[22] = (height / 10) as u8;
    edid[54] = 1;
    edid[66] = width as u8;
    edid[67] = height as u8;
    edid[68] = ((width >> 8) as u8) << 4 | (height >> 8) as u8;
    if !name.is_empty() {
        edid[72..77].copy_from_slice(&[0, 0, 0, 0xfc, 0]);
        let text = format!("{name}\n");
        edid[77..77 + text.len().min(13)].copy_from_slice(&text.as_bytes()[..text.len().min(13)]);
    }
    edid
}

/// The files of the laptop, in an empty folder.
pub fn thinkpad(root: &Path) -> io::Result<Files> {
    let say = |path: &str, text: &str| write(root, path, format!("{text}\n"));
    for (file, text) in [
        ("sys_vendor", "LENOVO"),
        ("product_name", "20F9CTO1WW"),
        ("product_version", "ThinkPad T460s"),
        ("board_name", "20F9CTO1WW"),
        ("chassis_type", "10"),
        ("bios_version", "N1CET86W (1.54 )"),
        ("bios_date", "01/14/2021"),
    ] {
        say(&format!("sys/class/dmi/id/{file}"), text)?;
    }
    let cpu = "processor\t: 0\nvendor_id\t: GenuineIntel\nmodel name\t: Intel(R) Core(TM) i5-6300U CPU @ 2.40GHz\nmicrocode\t: 0xf0\n";
    write(root, "proc/cpuinfo", cpu)?;
    for thread in 0..4 {
        let at = format!("sys/devices/system/cpu/cpu{thread}/topology");
        say(&format!("{at}/core_id"), &(thread % 2).to_string())?;
        say(&format!("{at}/physical_package_id"), "0")?;
    }
    let memory = [
        ("MEMORY_DEVICE_0_SIZE", "4294967296"),
        ("MEMORY_DEVICE_0_TYPE", "DDR4"),
        ("MEMORY_DEVICE_0_VOLATILE_SIZE", "4294967296"),
        ("MEMORY_DEVICE_1_SIZE", "17179869184"),
        ("MEMORY_DEVICE_1_TYPE", "DDR4"),
    ];
    noted(root, "+dmi:id", &memory)?;
    write(root, "proc/meminfo", "MemTotal:       20333436 kB\n")?;
    write(root, "proc/uptime", "17545.21 61021.10\n")?;
    write(root, "proc/sys/kernel/hostname", "thinkpad\n")?;
    let system = "NAME=\"Doma OS\"\nID=nixos\nVERSION_ID=\"26.05\"\n";
    write(root, "etc/os-release", system)?;

    // The disk: a partition, and in it an encrypted one.
    let disk = format!("{PCI}/0000:00:17.0/ata1/block/sda");
    for (file, text) in [
        ("size", "500118192"),
        ("dev", "8:0"),
        ("device/model", "SAMSUNG MZNTY256"),
        ("device/vendor", "ATA"),
        ("device/rev", "6L6Q"),
        ("queue/rotational", "0"),
        ("sda2/partition", "2"),
    ] {
        say(&format!("{disk}/{file}"), text)?;
    }
    noted(root, "b8:0", &[("ID_MODEL", "SAMSUNG_MZNTY256HDHP-000L7")])?;
    link(root, "sys/block/sda", &disk)?;
    link(root, "sys/class/block/sda2", &format!("{disk}/sda2"))?;
    say("sys/class/block/dm-0/slaves/sda2/partition", "2")?;
    write(root, "dev/dm-0", "")?;
    link(root, "dev/mapper/system", "dev/dm-0")?;
    say("sys/block/zram0/size", "16777216")?;
    let mounts = "48 1 0:39 /root / rw,relatime shared:1 - btrfs /dev/mapper/system rw,subvol=/root\n\
        49 48 0:28 / /sys rw,nosuid shared:5 - sysfs sysfs rw\n\
        65 48 0:39 /nix /nix rw,relatime shared:164 - btrfs /dev/mapper/system rw,subvol=/nix\n";
    write(root, "proc/self/mountinfo", mounts)?;

    on_pci(root)?;
    on_usb(root)?;
    around(root)?;
    modules(root)?;

    let card = format!("{PCI}/0000:00:02.0/drm/card1");
    let screen = format!("{card}/card1-eDP-1");
    link(
        root,
        &format!("{card}/device"),
        &format!("{PCI}/0000:00:02.0"),
    )?;
    link(root, "sys/class/drm/card1", &card)?;
    link(root, "sys/class/drm/card1-eDP-1", &screen)?;
    say(&format!("{screen}/status"), "connected")?;
    say(&format!("{screen}/modes"), "1920x1080\n1680x1050")?;
    write(root, &format!("{screen}/edid"), edid(309, 174, ""))?;
    say("sys/class/drm/card1-DP-1/status", "disconnected")?;

    for (slot, name, number, address) in [
        (WIFI, "wlp4s0", "3", "00:28:f8:12:34:56"),
        (WIRED, "enp0s31f6", "2", "54:ee:75:12:34:56"),
    ] {
        let at = format!("{slot}/net/{name}");
        say(&format!("{at}/ifindex"), number)?;
        say(&format!("{at}/address"), address)?;
        link(root, &format!("{at}/device"), slot)?;
        link(root, &format!("sys/class/net/{name}"), &at)?;
        let model = CHIPS.iter().find(|chip| slot.ends_with(chip.slot));
        let model = model.map(|chip| chip.name).unwrap_or_default();
        noted(
            root,
            &format!("n{number}"),
            &[INTEL, ("ID_MODEL_FROM_DATABASE", model)],
        )?;
    }
    write(root, "sys/class/net/wlp4s0/phy80211/name", "phy0\n")?;
    write(root, "sys/class/net/lo/ifindex", "1\n")?;

    let cards = " 0 [PCH            ]: HDA-Intel - HDA Intel PCH\n\
        \x20                     HDA Intel PCH at 0xe1240000 irq 129\n";
    write(root, "proc/asound/cards", cards)?;
    let codec = "proc/asound/card0/codec#";
    write(
        root,
        &format!("{codec}0"),
        "Codec: Realtek ALC293\nAddress: 0\n",
    )?;
    write(root, &format!("{codec}2"), "Codec: Intel Skylake HDMI\n")?;

    for (name, full, new, cycles) in [
        ("BAT0", "19640000", "23480000", "412"),
        ("BAT1", "21120000", "26330000", "0"),
    ] {
        let model = if name == "BAT0" { "00HW022" } else { "00HW023" };
        let at = format!("sys/class/power_supply/{name}");
        for (file, text) in [
            ("type", "Battery"),
            ("present", "1"),
            ("energy_full", full),
            ("energy_full_design", new),
            ("cycle_count", cycles),
            ("manufacturer", "LGC"),
            ("model_name", model),
            ("technology", "Li-poly"),
            ("serial_number", "5412"),
        ] {
            say(&format!("{at}/{file}"), text)?;
        }
    }
    say("sys/class/power_supply/AC/type", "Mains")?;
    for (name, driver) in [("BAT0", "battery"), ("BAT1", "battery"), ("AC", "ac")] {
        let at = format!("sys/class/power_supply/{name}/device");
        driven(root, &at, "acpi", driver, true)?;
    }
    Ok(Files::new(root))
}

const WIFI: &str = "sys/devices/pci0000:00/0000:00:1c.2/0000:04:00.0";
const WIRED: &str = "sys/devices/pci0000:00/0000:00:1f.6";
const INTEL: (&str, &str) = ("ID_VENDOR_FROM_DATABASE", "Intel Corporation");
const LINUX: &str = "6.18.2";

/// A chip on the PCI bus.
struct Chip {
    slot: &'static str,
    /// Maker, model and what it is for, as the bus has them.
    numbers: [&'static str; 3],
    driver: &'static str,
    name: &'static str,
}

const fn chip(
    slot: &'static str,
    numbers: [&'static str; 3],
    driver: &'static str,
    name: &'static str,
) -> Chip {
    Chip {
        slot,
        numbers,
        driver,
        name,
    }
}

/// Some have no driver, and need none.
const CHIPS: &[Chip] = &[
    chip(
        "00:00.0",
        ["8086", "1904", "060000"],
        "skl_uncore",
        "Xeon E3-1200 v5/E3-1500 v5/6th Gen Core Processor Host Bridge/DRAM Registers",
    ),
    chip(
        "00:02.0",
        ["8086", "1916", "030000"],
        "i915",
        "Skylake GT2 [HD Graphics 520]",
    ),
    chip(
        "00:08.0",
        ["8086", "1911", "088000"],
        "",
        "Xeon E3-1200 v5/v6 / E3-1500 v5 / 6th/7th/8th Gen Core Processor Gaussian Mixture Model",
    ),
    chip(
        "00:14.0",
        ["8086", "9d2f", "0c0330"],
        "xhci_hcd",
        "Sunrise Point-LP USB 3.0 xHCI Controller",
    ),
    chip(
        "00:14.2",
        ["8086", "9d31", "118000"],
        "intel_pch_thermal",
        "Sunrise Point-LP Thermal subsystem",
    ),
    chip(
        "00:16.0",
        ["8086", "9d3a", "078000"],
        "mei_me",
        "Sunrise Point-LP CSME HECI",
    ),
    chip(
        "00:17.0",
        ["8086", "9d03", "010601"],
        "ahci",
        "Sunrise Point-LP SATA Controller [AHCI mode]",
    ),
    chip(
        "00:1c.0",
        ["8086", "9d10", "060400"],
        "pcieport",
        "Sunrise Point-LP PCI Express Root Port",
    ),
    chip(
        "00:1c.2",
        ["8086", "9d12", "060400"],
        "pcieport",
        "Sunrise Point-LP PCI Express Root Port",
    ),
    chip(
        "00:1f.0",
        ["8086", "9d48", "060100"],
        "",
        "Sunrise Point-LP LPC Controller",
    ),
    chip(
        "00:1f.2",
        ["8086", "9d21", "058000"],
        "",
        "Sunrise Point-LP PMC",
    ),
    chip(
        "00:1f.3",
        ["8086", "9d70", "040300"],
        "snd_hda_intel",
        "Sunrise Point-LP HD Audio",
    ),
    chip(
        "00:1f.4",
        ["8086", "9d23", "0c0500"],
        "i801_smbus",
        "Sunrise Point-LP SMBus",
    ),
    chip(
        "00:1f.6",
        ["8086", "156f", "020000"],
        "e1000e",
        "Ethernet Connection I219-LM",
    ),
    chip(
        "00:1c.0/0000:02:00.0",
        ["10ec", "525a", "ff0000"],
        "rtsx_pci",
        "RTS525A PCI Express Card Reader",
    ),
    chip(
        "00:1c.2/0000:04:00.0",
        ["8086", "24f3", "028000"],
        "iwlwifi",
        "Wireless 8260",
    ),
];

/// Drivers that are parts of this kernel. The others are modules.
const INSIDE: &[&str] = &["pcieport", "xhci_hcd", "skl_uncore"];

/// Where each module is, and what it is for.
const MODULES: &[(&str, &str, &str)] = &[
    (
        "i915",
        "drivers/gpu/drm/i915",
        "pci:v00008086d00001916sv*sd*bc03sc*i*",
    ),
    (
        "intel_pch_thermal",
        "drivers/thermal/intel",
        "pci:v00008086d00009D31sv*sd*bc*sc*i*",
    ),
    (
        "mei_me",
        "drivers/misc/mei",
        "pci:v00008086d00009D3Asv*sd*bc*sc*i*",
    ),
    ("ahci", "drivers/ata", "pci:v*d*sv*sd*bc01sc06i01*"),
    (
        "snd_hda_intel",
        "sound/pci/hda",
        "pci:v00008086d00009D70sv*sd*bc*sc*i*",
    ),
    (
        "i2c_i801",
        "drivers/i2c/busses",
        "pci:v00008086d00009D23sv*sd*bc*sc*i*",
    ),
    (
        "e1000e",
        "drivers/net/ethernet/intel/e1000e",
        "pci:v00008086d0000156Fsv*sd*bc*sc*i*",
    ),
    (
        "rtsx_pci",
        "drivers/misc/cardreader",
        "pci:v000010ECd0000525Asv*sd*bcFFsc*i*",
    ),
    (
        "iwlwifi",
        "drivers/net/wireless/intel/iwlwifi",
        "pci:v00008086d000024F3sv*sd*bc*sc*i*",
    ),
    (
        "btusb",
        "drivers/bluetooth",
        "usb:v*p*d*dc*dsc*dp*icE0isc01ip01in*",
    ),
    (
        "uvcvideo",
        "drivers/media/usb/uvc",
        "usb:v*p*d*dc*dsc*dp*ic0Eisc01ip00in*",
    ),
    (
        "usbhid",
        "drivers/hid/usbhid",
        "usb:v*p*d*dc*dsc*dp*ic03isc*ip*in*",
    ),
    ("psmouse", "drivers/input/mouse", "serio:ty01pr*id*ex*"),
    ("atkbd", "drivers/input/keyboard", "serio:ty06pr*id*ex*"),
    ("sd_mod", "drivers/scsi", "scsi:t-0x00*"),
    (
        "thinkpad_acpi",
        "drivers/platform/x86/lenovo",
        "acpi*:LEN0268:*",
    ),
    ("tpm_tis", "drivers/char/tpm", "acpi*:MSFT0101:*"),
    ("battery", "drivers/acpi", "acpi*:PNP0C0A:*"),
    ("ac", "drivers/acpi", "acpi*:ACPI0003:*"),
    ("button", "drivers/acpi", "acpi*:PNP0C0C:*"),
];

/// Binds what is in this folder to a driver.
fn driven(root: &Path, at: &str, bus: &str, driver: &str, is_module: bool) -> io::Result<()> {
    let to = format!("sys/bus/{bus}/drivers/{driver}");
    fs::create_dir_all(root.join(&to))?;
    if is_module {
        // Most of them are called like their module.
        let module = if driver == "i801_smbus" {
            "i2c_i801"
        } else {
            driver
        };
        write(root, &format!("sys/module/{module}/initstate"), "live\n")?;
        if !root.join(&to).join("module").exists() {
            link(
                root,
                &format!("{to}/module"),
                &format!("sys/module/{module}"),
            )?;
        }
    }
    link(root, &format!("{at}/driver"), &to)
}

fn on_pci(root: &Path) -> io::Result<()> {
    fs::create_dir_all(root.join("sys/bus/pci/devices"))?;
    for (number, chip) in CHIPS.iter().enumerate() {
        let at = format!("{PCI}/0000:{}", chip.slot);
        let slot = at.rsplit('/').next().unwrap_or_default().to_owned();
        let [vendor, model, class] = chip.numbers;
        let irq = (120 + number).to_string();
        let start = 0xe120_0000_u32 + 0x1_0000 * number as u32;
        let memory = format!("{start:#018x} {:#018x} 0x0000000000040200", start + 0xffff);
        let numbers = |text: &str| u32::from_str_radix(text, 16).unwrap_or(0);
        let alias = format!(
            "pci:v{:08X}d{:08X}sv000017AAsd00002233bc{}sc{}i{}",
            numbers(vendor),
            numbers(model),
            &class[..2],
            &class[2..4],
            &class[4..],
        );
        for (file, text) in [
            ("vendor", format!("0x{vendor}")),
            ("device", format!("0x{model}")),
            ("class", format!("0x{class}")),
            ("subsystem_vendor", "0x17aa".into()),
            ("subsystem_device", "0x2233".into()),
            ("revision", "0x21".into()),
            ("modalias", alias),
            (
                "irq",
                if chip.driver.is_empty() {
                    "0".into()
                } else {
                    irq
                },
            ),
            ("resource", memory),
        ] {
            write(root, &format!("{at}/{file}"), format!("{text}\n"))?;
        }
        if chip.slot.contains('/') {
            write(root, &format!("{at}/current_link_speed"), "2.5 GT/s PCIe\n")?;
            write(root, &format!("{at}/current_link_width"), "1\n")?;
        }
        link(root, &format!("{at}/subsystem"), "sys/bus/pci")?;
        link(root, &format!("sys/bus/pci/devices/{slot}"), &at)?;
        let maker = match vendor {
            "8086" => INTEL,
            _ => ("ID_VENDOR_FROM_DATABASE", "Realtek Semiconductor Co., Ltd."),
        };
        noted(
            root,
            &format!("+pci:{slot}"),
            &[maker, ("ID_MODEL_FROM_DATABASE", chip.name)],
        )?;
        if !chip.driver.is_empty() {
            driven(
                root,
                &at,
                "pci",
                chip.driver,
                !INSIDE.contains(&chip.driver),
            )?;
        }
    }
    write(root, &format!("{PCI}/0000:00:1f.3/sound/card0/id"), "PCH\n")?;
    write(
        root,
        &format!("{WIFI}/ieee80211/phy0/rfkill2/type"),
        "wlan\n",
    )?;
    radio(root, &format!("{WIFI}/ieee80211/phy0"), "rfkill2")
}

/// The switch of a radio, which is on.
fn radio(root: &Path, at: &str, name: &str) -> io::Result<()> {
    write(root, &format!("{at}/{name}/soft"), "0\n")?;
    write(root, &format!("{at}/{name}/hard"), "0\n")?;
    link(
        root,
        &format!("sys/class/rfkill/{name}"),
        &format!("{at}/{name}"),
    )
}

/// The numbers of its file in `/dev`, which udev calls it by.
fn usb_number(port: &str) -> String {
    let number: u32 = port.bytes().map(u32::from).sum();
    format!("189:{number}")
}

/// Something on USB: its port, such as `1-7`, its numbers, what its parts are for, each with a driver, and files with words.
pub fn usb(
    root: &Path,
    port: &str,
    [vendor, product]: [&str; 2],
    parts: &[([&str; 3], &str)],
    words: &[(&str, &str)],
) -> io::Result<String> {
    let at = format!("{PCI}/0000:00:14.0/usb1/{port}");
    let numbers = usb_number(port);
    let own = [
        ("idVendor", vendor),
        ("idProduct", product),
        ("dev", &numbers),
        ("bcdDevice", "0100"),
        ("speed", "12"),
        ("bMaxPower", "100mA"),
        ("authorized", "1"),
        ("removable", "fixed"),
    ];
    for (file, text) in own.iter().chain(words) {
        write(root, &format!("{at}/{file}"), format!("{text}\n"))?;
    }
    for (count, (class, driver)) in parts.iter().enumerate() {
        let part = format!("{at}/{port}:1.{count}");
        for (file, text) in [
            "bInterfaceClass",
            "bInterfaceSubClass",
            "bInterfaceProtocol",
        ]
        .iter()
        .zip(class)
        {
            write(root, &format!("{part}/{file}"), format!("{text}\n"))?;
        }
        let [class, below, kind] = class.map(str::to_uppercase);
        let (vendor, product) = (vendor.to_uppercase(), product.to_uppercase());
        let alias = format!(
            "usb:v{vendor}p{product}d0100dc00dsc00dp00ic{class}isc{below}ip{kind}in{count:02}\n"
        );
        write(root, &format!("{part}/modalias"), alias)?;
        if !driver.is_empty() {
            driven(root, &part, "usb", driver, true)?;
        }
    }
    link(root, &format!("sys/bus/usb/devices/{port}"), &at)?;
    Ok(at)
}

fn on_usb(root: &Path) -> io::Result<()> {
    let hub = format!("{PCI}/0000:00:14.0/usb1");
    write(root, &format!("{hub}/idVendor"), "1d6b\n")?;
    for port in 1..=12 {
        let port = format!("{hub}/1-0:1.0/usb1-port{port}");
        write(root, &format!("{port}/over_current_count"), "0\n")?;
        write(root, &format!("{port}/state"), "configured\n")?;
    }
    link(root, "sys/bus/usb/devices/usb1", &hub)?;

    usb(
        root,
        "1-3",
        ["058f", "9540"],
        &[(["0b", "00", "00"], "")],
        &[
            ("manufacturer", "Generic"),
            ("product", "EMV Smartcard Reader"),
        ],
    )?;
    let radio_at = usb(
        root,
        "1-7",
        ["8087", "0a2b"],
        &[(["e0", "01", "01"], "btusb"), (["e0", "01", "01"], "btusb")],
        &[],
    )?;
    noted(
        root,
        &format!("c{}", usb_number("1-7")),
        &[
            ("ID_VENDOR_FROM_DATABASE", "Intel Corp."),
            ("ID_MODEL_FROM_DATABASE", "Bluetooth wireless interface"),
        ],
    )?;
    let radio_at = format!("{radio_at}/1-7:1.0/bluetooth/hci0");
    write(root, &format!("{radio_at}/rfkill1/type"), "bluetooth\n")?;
    radio(root, &radio_at, "rfkill1")?;
    let words = [
        ("manufacturer", "Chicony Electronics Co.,Ltd."),
        ("product", "Integrated Camera"),
        ("speed", "480"),
        ("serial", "0001"),
    ];
    usb(
        root,
        "1-8",
        ["04f2", "b52d"],
        &[
            (["0e", "01", "00"], "uvcvideo"),
            (["0e", "02", "00"], "uvcvideo"),
        ],
        &words,
    )?;
    usb(
        root,
        "1-9",
        ["138a", "0090"],
        &[(["ff", "00", "00"], "")],
        &[("serial", "d2a5eb7c5c1f")],
    )?;
    noted(
        root,
        &format!("c{}", usb_number("1-9")),
        &[
            ("ID_VENDOR_FROM_DATABASE", "Validity Sensors, Inc."),
            ("ID_MODEL_FROM_DATABASE", "VFS7500 Touch Fingerprint Sensor"),
        ],
    )
}

/// Something that people press or push: its folder, its name, what udev takes it for, and its driver.
pub fn input(root: &Path, number: u32, at: &str, name: &str, sort: &str) -> io::Result<()> {
    let folder = format!("{at}/input/input{number}");
    write(root, &format!("{folder}/name"), format!("{name}\n"))?;
    fs::create_dir_all(root.join("sys/class/input"))?;
    link(root, &format!("{folder}/device"), at)?;
    link(root, &format!("{folder}/subsystem"), "sys/class/input")?;
    link(root, &format!("sys/class/input/input{number}"), &folder)?;
    noted(
        root,
        &format!("+input:input{number}"),
        &[("ID_INPUT", "1"), (sort, "1")],
    )
}

/// What is on no bus that anybody has heard of.
fn around(root: &Path) -> io::Result<()> {
    let ports = "sys/devices/platform/i8042";
    let acpi = "sys/devices/LNXSYSTM:00";
    for (number, at, driver, bus, name, sort) in [
        (
            3,
            format!("{ports}/serio0"),
            "atkbd",
            "serio",
            "AT Translated Set 2 keyboard",
            "ID_INPUT_KEYBOARD",
        ),
        (
            5,
            format!("{ports}/serio1"),
            "psmouse",
            "serio",
            "SynPS/2 Synaptics TouchPad",
            "ID_INPUT_TOUCHPAD",
        ),
        (
            6,
            format!("{ports}/serio2"),
            "psmouse",
            "serio",
            "TPPS/2 IBM TrackPoint",
            "ID_INPUT_POINTINGSTICK",
        ),
        (
            0,
            format!("{acpi}/PNP0C0E:00"),
            "button",
            "acpi",
            "Sleep Button",
            "ID_INPUT_KEY",
        ),
        (
            1,
            format!("{acpi}/PNP0C0D:00"),
            "button",
            "acpi",
            "Lid Switch",
            "ID_INPUT_SWITCH",
        ),
        (
            2,
            format!("{acpi}/LNXPWRBN:00"),
            "button",
            "acpi",
            "Power Button",
            "ID_INPUT_KEY",
        ),
    ] {
        driven(root, &at, bus, driver, true)?;
        input(root, number, &at, name, sort)?;
    }
    for (at, driver, is_module) in [
        ("thinkpad_acpi", "thinkpad_acpi", true),
        ("pcspkr", "pcspkr", false),
        ("rtc_cmos", "rtc_cmos", false),
        ("MSFT0101:00", "tpm_tis", true),
    ] {
        driven(
            root,
            &format!("sys/devices/platform/{at}"),
            "platform",
            driver,
            is_module,
        )?;
    }
    link(
        root,
        "sys/class/rtc/rtc0/device",
        "sys/devices/platform/rtc_cmos",
    )?;
    link(
        root,
        "sys/class/tpm/tpm0/device",
        "sys/devices/platform/MSFT0101:00",
    )?;
    write(root, "sys/class/tpm/tpm0/tpm_version_major", "2\n")?;
    let speed = "sys/devices/system/cpu/cpu0/cpufreq";
    write(root, &format!("{speed}/scaling_driver"), "intel_pstate\n")?;
    write(root, &format!("{speed}/cpuinfo_max_freq"), "3000000\n")?;
    driven(
        root,
        &format!("{PCI}/0000:00:17.0/ata1/block/sda/device"),
        "scsi",
        "sd",
        false,
    )
}

fn modules(root: &Path) -> io::Result<()> {
    write(root, "proc/sys/kernel/osrelease", format!("{LINUX}\n"))?;
    let at = format!("run/booted-system/kernel-modules/lib/modules/{LINUX}");
    let files: String = MODULES
        .iter()
        .map(|(name, folder, _)| format!("kernel/{folder}/{name}.ko.xz:\n"))
        .collect();
    write(root, &format!("{at}/modules.dep"), files)?;
    let fits: String = MODULES
        .iter()
        .map(|(name, _, fits)| format!("alias {fits} {name}\n"))
        .collect();
    write(root, &format!("{at}/modules.alias"), fits)
}

/// What the kernel and the services of the laptop say.
pub fn beside() -> Beside {
    let log = "i915 0000:00:02.0: [drm] Finished loading DMC firmware i915/skl_dmc_ver1_27.bin (v1.27)\n\
        iwlwifi 0000:04:00.0: loaded firmware version 36.ca7b901d.0 8000C-36.ucode op_mode iwlmvm\n\
        Bluetooth: hci0: Found device firmware: intel/ibt-11-5.sfi\n";
    let health = Health {
        failing: false,
        bad_sectors: Some(0),
        hours: Some(9120),
    };
    Beside {
        log: Some(log.into()),
        disks: [("sda".into(), health)].into(),
        firmware: [
            ("wlp4s0".into(), "36.ca7b901d.0 8000C-36.ucode".into()),
            ("enp0s31f6".into(), "0.8-4".into()),
        ]
        .into(),
        ..Beside::default()
    }
}

/// The laptop, with 118 GB free on its disk.
pub fn machine(root: &Path) -> io::Result<Machine> {
    let files = thinkpad(root)?;
    let space = |_: &Path| {
        Some(Space {
            whole: 255_000_000_000,
            free: 118_000_000_000,
        })
    };
    Ok(Machine::at(&files, &space))
}

/// Plugs a mouse into the laptop, on USB.
pub fn mouse(root: &Path) -> io::Result<()> {
    let words = [
        ("manufacturer", "Logitech"),
        ("product", "USB Optical Mouse"),
        ("removable", "removable"),
    ];
    let parts = [(["03", "01", "02"], "usbhid")];
    let at = usb(root, "1-1", ["046d", "c077"], &parts, &words)?;
    let part = format!("{at}/1-1:1.0/0003:046D:C077.0001");
    input(
        root,
        23,
        &part,
        "Logitech USB Optical Mouse",
        "ID_INPUT_MOUSE",
    )
}
