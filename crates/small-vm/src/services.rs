//! The adapters of `doma-platform` with the real services: systemd, logind, polkit, NetworkManager, UDisks, UPower and BlueZ
//! of this computer, started anew, and one person who has signed in. The network of the machine ends at QEMU. USB drives are
//! files that QEMU plugs in and pulls out when a test asks for it.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use clap::Args;
use serde_json::json;

use crate::machine::{Machine, Shared, give, output};
use crate::{Common, Result};

/// 64 MiB.
const DRIVE: u64 = 64 << 20;

#[derive(Debug, Args)]
pub struct Services {
    /// The program of crates/platform/tests/real.rs
    real: PathBuf,
    /// The program of crates/platform/tests/contract, for its promises about PipeWire itself
    contract: PathBuf,
    #[command(flatten)]
    common: Common,
    /// mac80211_hwsim.ko.xz for this computer's kernel, or the tests about Wi-Fi are left out
    ///
    /// The module makes radios out of nothing. Fedora has it in the package kernel-modules-internal, which nobody has
    /// installed: take the file out of the package.
    #[arg(long)]
    hwsim: Option<PathBuf>,
    /// BlueZ's emulator for controllers, or the test about Bluetooth is left out
    ///
    /// No distribution packages it. It is in BlueZ's source, in the folder emulator, and is built with
    /// ./configure --enable-testing.
    #[arg(long)]
    btvirt: Option<PathBuf>,
}

const ETC: [(&str, &str); 15] = [
    (
        "passwd",
        "root:x:0:0:root:/root:/bin/bash\namber:x:1000:1000:Amber:/tmp/amber:/bin/bash\n",
    ),
    ("group", "root:x:0:\nwheel:x:10:amber\namber:x:1000:\n"),
    ("nsswitch.conf", "passwd: files\ngroup: files\nshadow: files\nhosts: files\n"),
    ("hostname", "doma-test\n"),
    ("machine-id", "0123456789abcdef0123456789abcdef\n"),
    ("locale.conf", "LANG=C.UTF-8\n"),
    ("pam.d/systemd-user", "account required pam_permit.so\nsession required pam_permit.so\n"),
    (
        "pam.d/doma-test",
        "account required pam_permit.so\nsession required pam_systemd.so class=user\n",
    ),
    (
        "NetworkManager/NetworkManager.conf",
        "[main]\ndhcp=internal\n[connectivity]\nenabled=false\n",
    ),
    (
        "systemd/system/doma-setup.service",
        "[Unit]
DefaultDependencies=no
After=sysinit.target systemd-udevd.service
Before=NetworkManager.service udisks2.service bluetooth.service
[Service]
Type=oneshot
RemainAfterExit=yes
KillMode=none
ExecStart=/work/setup
",
    ),
    (
        "systemd/system/doma-test.service",
        "[Unit]
After=doma-setup.service systemd-user-sessions.service systemd-logind.service
[Service]
User=amber
PAMName=doma-test
TTYPath=/dev/tty1
StandardInput=tty
Environment=XDG_SEAT=seat0 XDG_VTNR=1 XDG_SESSION_TYPE=wayland
StandardOutput=append:/out/words
StandardError=append:/out/words
ExecStart=/work/tests
ExecStopPost=+/work/last
",
    ),
    (
        "systemd/system/doma-test.target",
        "[Unit]
Requires=basic.target systemd-user-sessions.service doma-setup.service
Wants=systemd-logind.service NetworkManager.service udisks2.service upower.service bluetooth.service doma-test.service
",
    ),
    (
        "systemd/system/wpa_supplicant.service",
        "[Unit]
Before=network.target
[Service]
Type=dbus
BusName=fi.w1.wpa_supplicant1
ExecStart=/usr/sbin/wpa_supplicant -u -s
",
    ),
    (
        "systemd/system/bluetooth.service.d/doma.conf",
        "[Service]\nExecStart=\nExecStart=/usr/libexec/bluetooth/bluetoothd -d\n",
    ),
    // As NixOS does it if the profile sets the time zone, with another folder where nothing can be written.
    (
        "systemd/system/systemd-timedated.service.d/doma.conf",
        "[Service]\nEnvironment=SYSTEMD_ETC_LOCALTIME=/usr/lib/localtime\n",
    ),
];
const LINKS: [(&str, &str); 6] = [
    (
        "dbus.service",
        "/usr/lib/systemd/system/dbus-broker.service",
    ),
    (
        "dbus-org.bluez.service",
        "/usr/lib/systemd/system/bluetooth.service",
    ),
    (
        "dbus-fi.w1.wpa_supplicant1.service",
        "wpa_supplicant.service",
    ),
    // They would write down what is there already.
    ("ldconfig.service", "/dev/null"),
    ("systemd-hwdb-update.service", "/dev/null"),
    ("systemd-journal-catalog-update.service", "/dev/null"),
];

impl Services {
    pub fn run(self) -> Result<bool> {
        let shared = Shared::new(self.common.keep.as_deref())?;
        a_person(&shared, &self.common.name)?;
        shared.write("setup", include_str!("services/setup.sh"))?;
        shared.write("tests", include_str!("services/tests.sh"))?;
        shared.copy(&self.real, "real")?;
        shared.copy(&self.contract, "contract")?;
        if let Some(module) = &self.hwsim {
            shared.copy(module, "hwsim.ko.xz")?;
        }
        if let Some(emulator) = &self.btvirt {
            shared.copy(emulator, "btvirt")?;
        }
        let drives =
            ["stick", "locked"].map(|name| (name, shared.folder().join(format!("{name}.img"))));
        for (_, path) in &drives {
            fs::File::create(path)?.set_len(DRIVE)?;
        }
        from_a_shop(&drives[0].1)?;

        let mut machine =
            Machine::new("net.ifnames=0 mem_sleep_default=deep systemd.unit=doma-test.target")?;
        machine.share(&shared)?;
        // restrict: QEMU gives out an address, and nothing goes any further.
        machine.add(["-netdev", "user,id=cable,restrict=on"]);
        machine.plug("e1000e,netdev=cable,id=socket");
        machine.plug("qemu-xhci,id=usb");
        for (name, path) in &drives {
            let file = json!({"driver": "file", "filename": path});
            let drive = json!({"driver": "raw", "node-name": name, "file": file});
            machine.add(["-blockdev", &drive.to_string()]);
        }
        machine.run(shared, self.common.time, true)
    }
}

/// systemd, and somebody who signs in and starts `tests`. `name` is what the tests get as their argument.
pub fn a_person(shared: &Shared, name: &str) -> Result {
    shared.write("start", "#!/usr/bin/bash\nexec /usr/lib/systemd/systemd\n")?;
    shared.write("last", include_str!("services/last.sh"))?;
    shared.write("arguments", name)?;
    for (name, content) in ETC {
        shared.write(format!("etc/{name}"), content)?;
    }
    for (name, target) in LINKS {
        shared.link(format!("etc/systemd/system/{name}"), target)?;
    }
    nobody_is_asked(shared)?;
    shared.copy("/etc/ld.so.cache", "etc/ld.so.cache")
}

/// Doma's owner isn't asked for a password (nix/modules/session.nix). Here that is said by the actions themselves.
fn nobody_is_asked(shared: &Shared) -> Result {
    for entry in fs::read_dir("/usr/share/polkit-1/actions")? {
        let entry = entry?;
        let name = format!("etc/polkit-1/actions/{}", entry.file_name().display());
        if name.ends_with(".policy") {
            shared.write(name, &with_a_yes(&fs::read_to_string(entry.path())?))?;
        }
    }
    Ok(())
}

/// The same actions, with a yes in `<allow_any>`, `<allow_inactive>` and `<allow_active>`.
fn with_a_yes(policy: &str) -> String {
    let mut parts = policy.split("<allow_");
    let mut said = String::from(parts.next().unwrap_or_default());
    for part in parts {
        said.push_str("<allow_");
        match (part.split_once('>'), part.split_once("</")) {
            (Some((who, _)), Some((_, rest))) => said.push_str(&format!("{who}>yes</{rest}")),
            _ => said.push_str(part),
        }
    }
    said
}

/// A USB drive as it is sold: one partition with FAT, and a file on it.
fn from_a_shop(drive: &Path) -> Result {
    give(
        "sfdisk",
        ["--quiet".as_ref(), drive.as_os_str()],
        b"label: dos\nstart=2048, type=c\n",
        Stdio::null(),
    )?;
    let kilobytes = (63 << 10).to_string();
    let words = ["-n", "HOLIDAY", "--offset", "2048"].map(AsRef::as_ref);
    output(
        "mkfs.vfat",
        words
            .into_iter()
            .chain([drive.as_os_str(), kilobytes.as_ref()]),
    )?;
    let letter = drive.with_extension("txt");
    fs::write(&letter, "sun and sea\n")?;
    let mut partition = drive.as_os_str().to_owned();
    partition.push("@@1M");
    output(
        "mcopy",
        [
            "-i".as_ref(),
            partition.as_os_str(),
            letter.as_os_str(),
            "::LETTER.TXT".as_ref(),
        ],
    )?;
    Ok(())
}

#[test]
fn an_action_says_yes_to_everybody() {
    let policy = "<action id=\"a\"><defaults><allow_any>no</allow_any>\n<allow_active>auth_admin_keep</allow_active></defaults></action>";
    assert_eq!(
        with_a_yes(policy),
        "<action id=\"a\"><defaults><allow_any>yes</allow_any>\n<allow_active>yes</allow_active></defaults></action>"
    );
}
