//! A made-up laptop: a ThinkPad T460s with what such a computer has in these files. For tests, and for pictures that show
//! nobody's computer.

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

/// A device on the PCI bus, and what udev wrote down about it.
fn pci(root: &Path, slot: &str, vendor: &str, notes: &[(&str, &str)]) -> io::Result<()> {
    let at = format!("{PCI}/0000:{slot}");
    write(root, &format!("{at}/vendor"), format!("{vendor}\n"))?;
    fs::create_dir_all(root.join("sys/bus/pci"))?;
    link(root, &format!("{at}/subsystem"), "sys/bus/pci")?;
    noted(root, &format!("+pci:0000:{slot}"), notes)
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
    ] {
        say(&format!("sys/class/dmi/id/{file}"), text)?;
    }
    let cpu = "processor\t: 0\nmodel name\t: Intel(R) Core(TM) i5-6300U CPU @ 2.40GHz\n";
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
    write(root, "proc/uptime", "17580.21 61021.10\n")?;
    write(root, "proc/sys/kernel/hostname", "thinkpad\n")?;
    let system = "NAME=\"Doma OS\"\nID=nixos\nVERSION_ID=\"26.05\"\n";
    write(root, "etc/os-release", system)?;

    // The disk: a partition, and in it an encrypted one.
    let disk = format!("{PCI}/0000:00:17.0/ata1/block/sda");
    for (file, text) in [
        ("size", "500118192"),
        ("dev", "8:0"),
        ("device/model", "SAMSUNG MZNTY256"),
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

    let intel = ("ID_VENDOR_FROM_DATABASE", "Intel Corporation");
    let named = |name| [intel, ("ID_MODEL_FROM_DATABASE", name)];
    let graphics = named("Skylake GT2 [HD Graphics 520]");
    pci(root, "00:02.0", "0x8086", &graphics)?;
    link(
        root,
        "sys/class/drm/card1/device",
        &format!("{PCI}/0000:00:02.0"),
    )?;
    let screen = "sys/class/drm/card1-eDP-1";
    say(&format!("{screen}/status"), "connected")?;
    say(&format!("{screen}/modes"), "1920x1080\n1680x1050")?;
    write(root, &format!("{screen}/edid"), edid(309, 174, ""))?;
    say("sys/class/drm/card1-DP-1/status", "disconnected")?;

    for (slot, name, number, model) in [
        ("04:00.0", "wlp4s0", "3", "Wireless 8260"),
        ("00:1f.6", "enp0s31f6", "2", "Ethernet Connection I219-LM"),
    ] {
        pci(root, slot, "0x8086", &named(model))?;
        let at = format!("sys/class/net/{name}");
        say(&format!("{at}/ifindex"), number)?;
        link(root, &format!("{at}/device"), &format!("{PCI}/0000:{slot}"))?;
        noted(root, &format!("n{number}"), &named(model))?;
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
        let at = format!("sys/class/power_supply/{name}");
        for (file, text) in [
            ("type", "Battery"),
            ("present", "1"),
            ("energy_full", full),
            ("energy_full_design", new),
            ("cycle_count", cycles),
        ] {
            say(&format!("{at}/{file}"), text)?;
        }
    }
    say("sys/class/power_supply/AC/type", "Mains")?;
    Ok(Files::new(root))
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
