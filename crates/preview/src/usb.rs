//! USB devices that the owner can hand to a preview: a camera, a drive, a drawing tablet. One works in one desktop at a
//! time.

use crate::control::{Control, Trouble};
use crate::error::{Error, Result, at};
use rustix::fs::{Mode, OFlags};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::io;
use std::os::fd::{AsFd, OwnedFd};
use std::path::{Path, PathBuf};

const DEVICES: &str = "/sys/bus/usb/devices";
const NODES: &str = "/dev/bus/usb";

/// A device that is plugged in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbDevice {
    /// Where it is plugged in, such as `1-4.2`. Another device in the same place has the same.
    pub port: String,
    /// What it calls itself, or its numbers if it has no name.
    pub name: String,
    pub kind: UsbKind,
    bus: u32,
    address: u32,
    folder: PathBuf,
}

/// What a device is for, as far as it says so.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum UsbKind {
    Camera,
    Drive,
    Sound,
    /// A keyboard, mouse, tablet or game controller. While it is in the preview, your own desktop doesn't have it.
    Input,
    Other,
}

impl UsbDevice {
    /// Everything that is plugged in, without hubs, sorted by name.
    pub fn list() -> Result<Vec<UsbDevice>> {
        list(Path::new(DEVICES))
    }

    fn refused(&self, why: impl Into<String>) -> Error {
        Error::Usb {
            device: self.name.clone(),
            why: why.into(),
        }
    }

    /// Its name in the machine. QEMU allows letters, digits, `-`, `.` and `_`, and a place such as `1-4.2` has no
    /// others.
    fn id(&self) -> String {
        format!("usb-{}", self.port)
    }

    /// Opens the device for the machine. From then on, this computer has nothing to do with it.
    pub(crate) fn open(&self) -> Result<OwnedFd> {
        if let Some(name) = in_use(&self.folder, Path::new("/proc/self/mountinfo"))? {
            return Err(self.refused(format!("{name} on it is open here. Eject it first.")));
        }
        let node = format!("{NODES}/{:03}/{:03}", self.bus, self.address);
        rustix::fs::open(&node, OFlags::RDWR | OFlags::CLOEXEC, Mode::empty()).map_err(|error| {
            self.refused(match io::Error::from(error) {
                error if error.kind() == io::ErrorKind::NotFound => {
                    "it isn't plugged in any more.".into()
                }
                error if error.kind() == io::ErrorKind::PermissionDenied => {
                    "this system doesn't let you use USB devices directly.".into()
                }
                error => format!("{error}."),
            })
        })
    }
}

/// The devices that are in the machine.
#[derive(Debug, Default)]
pub(crate) struct Plugged(Vec<(UsbDevice, Value)>);

impl Plugged {
    pub fn attach(
        &mut self,
        control: &mut Control,
        device: &UsbDevice,
        open: &OwnedFd,
    ) -> Result<()> {
        if self.0.iter().any(|(there, _)| there.port == device.port) {
            return Err(device.refused("it is in there already."));
        }
        let failed = |why: Trouble| device.refused(format!("{why}."));
        // QEMU gets the device itself, so it needs no right to open one.
        let mut sent = control
            .ask("add-fd", json!({}), Some(open.as_fd()))
            .map_err(failed)?;
        let set = sent["fdset-id"].take();
        let added = control.ask(
            "device_add",
            json!({
                "driver": "usb-host",
                "bus": "usb.0",
                "id": device.id(),
                "hostdevice": format!("/dev/fdset/{set}"),
            }),
            None,
        );
        if let Err(why) = added {
            _ = control.ask("remove-fd", json!({"fdset-id": set}), None);
            return Err(failed(why));
        }
        self.0.push((device.clone(), set));
        Ok(())
    }

    pub fn detach(&mut self, control: &mut Control, device: &UsbDevice) -> Result<()> {
        let place = self
            .0
            .iter()
            .position(|(there, _)| there.port == device.port);
        let place = place.ok_or_else(|| device.refused("it isn't in there."))?;
        // For USB, this is done when the answer comes. It gives the device back to the drivers here.
        control
            .ask("device_del", json!({"id": device.id()}), None)
            .map_err(|why| device.refused(format!("{why}.")))?;
        let (_, set) = self.0.remove(place);
        _ = control.ask("remove-fd", json!({"fdset-id": set}), None);
        Ok(())
    }
}

fn list(devices: &Path) -> Result<Vec<UsbDevice>> {
    let mut found = Vec::new();
    let entries = match std::fs::read_dir(devices) {
        Ok(entries) => entries,
        // No USB at all.
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(found),
        Err(error) => return Err(at(devices)(error)),
    };
    for entry in entries.flatten() {
        let port = entry.file_name().to_string_lossy().into_owned();
        // `1-4:1.0` is one of the functions of the device `1-4`.
        if port.contains(':') {
            continue;
        }
        let folder = entry.path();
        let text = |name: &str| {
            let text = std::fs::read_to_string(folder.join(name)).ok()?;
            let text: String = text.chars().filter(|c| !c.is_control()).collect();
            Some(text.trim().to_owned()).filter(|text| !text.is_empty())
        };
        let number = |name: &str| text(name)?.parse().ok();
        // It may have been unplugged a moment ago.
        let (Some(bus), Some(address)) = (number("busnum"), number("devnum")) else {
            continue;
        };
        let class = text("bDeviceClass").unwrap_or_default();
        if class == "09" {
            continue;
        }
        let name = match (text("manufacturer"), text("product")) {
            (Some(maker), Some(product)) if !product.starts_with(&maker) => {
                format!("{maker} {product}")
            }
            (_, Some(product)) => product,
            _ => format!(
                "USB device {}:{}",
                text("idVendor").unwrap_or_default(),
                text("idProduct").unwrap_or_default()
            ),
        };
        found.push(UsbDevice {
            name,
            kind: kind(&folder, &port),
            port,
            bus,
            address,
            folder,
        });
    }
    found.sort_by(|a, b| (&a.name, &a.port).cmp(&(&b.name, &b.port)));
    Ok(found)
}

/// By what its functions are. A camera with a microphone is a camera.
fn kind(folder: &Path, port: &str) -> UsbKind {
    let functions = std::fs::read_dir(folder).into_iter().flatten().flatten();
    functions
        .filter(|entry| {
            let name = entry.file_name();
            name.to_string_lossy()
                .strip_prefix(port)
                .is_some_and(|rest| rest.starts_with(':'))
        })
        .filter_map(|entry| std::fs::read_to_string(entry.path().join("bInterfaceClass")).ok())
        .map(|class| match class.trim() {
            "0e" => UsbKind::Camera,
            "08" => UsbKind::Drive,
            "01" => UsbKind::Sound,
            "03" => UsbKind::Input,
            _ => UsbKind::Other,
        })
        .min()
        .unwrap_or(UsbKind::Other)
}

/// The name of a drive or partition of this device that is in use here. Taking it away would lose data.
fn in_use(device: &Path, mounts: &Path) -> Result<Option<String>> {
    let mut disks = Vec::new();
    find_disks(device, &mut disks, 0);
    if disks.is_empty() {
        return Ok(None);
    }
    let mounts = std::fs::read_to_string(mounts).map_err(at(mounts))?;
    let mut mounted = BTreeSet::new();
    for line in mounts.lines() {
        // `36 35 8:17 / /media/stick rw - vfat /dev/sdb1 rw`. Btrfs doesn't tell the number of its disk, so the name
        // counts as well.
        mounted.extend(line.split(' ').nth(2).map(String::from));
        let source = line
            .split(" - ")
            .nth(1)
            .and_then(|rest| rest.split(' ').nth(1));
        mounted.extend(
            source
                .and_then(|source| source.strip_prefix("/dev/"))
                .map(String::from),
        );
    }
    for disk in disks {
        let name = disk
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let number = std::fs::read_to_string(disk.join("dev")).unwrap_or_default();
        // An encrypted partition is held by whatever opened it.
        let held =
            std::fs::read_dir(disk.join("holders")).is_ok_and(|mut found| found.next().is_some());
        if held || mounted.contains(number.trim()) || mounted.contains(&name) {
            return Ok(Some(name));
        }
    }
    Ok(None)
}

/// The folders in sysfs of all disks and partitions below a device.
fn find_disks(folder: &Path, found: &mut Vec<PathBuf>, depth: usize) {
    // `1-4/1-4:1.0/host6/target6:0:0/6:0:0:0/block/sdb/sdb1` is as deep as it gets.
    if depth > 8 {
        return;
    }
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        // Links lead to other devices, such as the hub it is plugged into.
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let path = entry.path();
        let is_disk = path.join("dev").exists()
            && (folder.ends_with("block") || path.join("partition").exists());
        find_disks(&path, found, depth + 1);
        if is_disk {
            found.push(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustix::net::{RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, recvmsg};
    use std::io::{IoSliceMut, Write};
    use std::mem::MaybeUninit;
    use std::os::unix::net::UnixStream;

    /// A stand-in for sysfs, because a test can't plug anything in.
    fn plugged() -> tempfile::TempDir {
        let folder = tempfile::tempdir().unwrap();
        let put = |path: &str, text: &str| {
            let path = folder.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, format!("{text}\n")).unwrap();
        };
        for (port, address, class, name) in [
            ("usb1", "1", "09", "Hub"),
            ("1-1", "2", "ef", "Integrated Camera"),
            ("1-2", "3", "00", "DataTraveler"),
            ("1-3", "4", "00", "Tablet"),
        ] {
            put(&format!("{port}/busnum"), "1");
            put(&format!("{port}/devnum"), address);
            put(&format!("{port}/bDeviceClass"), class);
            put(&format!("{port}/product"), name);
        }
        put("1-1/1-1:1.0/bInterfaceClass", "0e");
        put("1-1/1-1:1.2/bInterfaceClass", "01");
        put("1-2/manufacturer", "Kingston");
        put("1-2/1-2:1.0/bInterfaceClass", "08");
        put("1-3/1-3:1.0/bInterfaceClass", "03");
        let disk = "1-2/1-2:1.0/host6/target6:0:0/6:0:0:0/block/sdb";
        put(&format!("{disk}/dev"), "8:16");
        put(&format!("{disk}/sdb1/dev"), "8:17");
        put(&format!("{disk}/sdb1/partition"), "1");
        std::fs::create_dir(folder.path().join(disk).join("sdb1/holders")).unwrap();
        folder
    }

    #[test]
    fn devices_have_names_and_kinds() {
        let folder = plugged();
        let found = list(folder.path()).unwrap();
        let found: Vec<_> = found
            .iter()
            .map(|device| (device.name.as_str(), device.kind))
            .collect();
        assert_eq!(
            found,
            [
                ("Integrated Camera", UsbKind::Camera),
                ("Kingston DataTraveler", UsbKind::Drive),
                ("Tablet", UsbKind::Input),
            ]
        );
        assert!(list(Path::new("/nowhere")).unwrap().is_empty());
    }

    #[test]
    fn a_drive_that_is_open_here_stays_here() {
        let folder = plugged();
        let mounts = folder.path().join("mountinfo");
        let stick = folder.path().join("1-2");
        let with = |line: &str| {
            std::fs::write(
                &mounts,
                format!("22 1 0:20 / /proc rw - proc proc rw\n{line}\n"),
            )
            .unwrap();
            in_use(&stick, &mounts).unwrap()
        };
        assert_eq!(with(""), None);
        assert_eq!(
            with("36 35 8:33 / /media/other rw - vfat /dev/sdc1 rw"),
            None
        );
        let by_number = "36 35 8:17 / /media/stick rw - vfat /dev/disk/by-id/x rw";
        assert_eq!(with(by_number), Some("sdb1".into()));
        let by_name = "36 35 0:51 /home /media/stick rw - btrfs /dev/sdb1 rw";
        assert_eq!(with(by_name), Some("sdb1".into()));

        let part = "1-2/1-2:1.0/host6/target6:0:0/6:0:0:0/block/sdb/sdb1/holders/dm-0";
        std::fs::create_dir(folder.path().join(part)).unwrap();
        assert_eq!(with(""), Some("sdb1".into()));
        assert_eq!(in_use(&folder.path().join("1-1"), &mounts).unwrap(), None);
    }

    /// Answers like QEMU. Returns the commands it got, with the content of the file that came along.
    fn machine(socket: UnixStream) -> Vec<String> {
        let mut found = Vec::new();
        let mut sets = 0;
        loop {
            let mut text = [0; 4096];
            let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(4))];
            let mut along = RecvAncillaryBuffer::new(&mut space);
            let mut into = [IoSliceMut::new(&mut text)];
            let flags = RecvFlags::CMSG_CLOEXEC;
            let length = recvmsg(&socket, &mut into, &mut along, flags)
                .unwrap()
                .bytes;
            if length == 0 {
                return found;
            }
            let files = along.drain().flat_map(|message| match message {
                RecvAncillaryMessage::ScmRights(files) => files.collect::<Vec<_>>(),
                _ => Vec::new(),
            });
            let files: Vec<String> = files
                .map(|file| std::io::read_to_string(std::fs::File::from(file)).unwrap())
                .collect();
            let command: Value = serde_json::from_slice(&text[..length]).unwrap();
            let name = command["execute"].as_str().unwrap();
            let arguments = &command["arguments"];
            let answer = match name {
                "add-fd" => {
                    sets += 1;
                    json!({"return": {"fdset-id": sets, "fd": 9}})
                }
                "device_add" if arguments["id"] == "usb-1-3" => {
                    json!({"error": {"class": "GenericError", "desc": "failed to open host usb device"}})
                }
                _ => json!({"return": {}}),
            };
            found.push(
                format!("{name} {arguments} {}", files.join(""))
                    .trim()
                    .to_owned(),
            );
            let mut answer = answer;
            answer["id"] = command["id"].clone();
            // Something always happens at the same time.
            let event = json!({"event": "NIC_RX_FILTER_CHANGED"});
            (&socket)
                .write_all(format!("{event}\n{answer}\n{event}\n").as_bytes())
                .unwrap();
        }
    }

    #[test]
    fn a_device_goes_in_and_comes_back() {
        let folder = plugged();
        let devices = list(folder.path()).unwrap();
        let node = folder.path().join("node");
        std::fs::write(&node, "the device").unwrap();
        let open = || OwnedFd::from(std::fs::File::open(&node).unwrap());
        let (ours, theirs) = UnixStream::pair().unwrap();
        let machine = std::thread::spawn(move || machine(theirs));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let mut control = Control::open(ours, deadline).unwrap();
        let mut plugged = Plugged::default();
        let [camera, _, tablet] = devices.as_slice() else {
            panic!("{devices:?}");
        };
        plugged.attach(&mut control, camera, &open()).unwrap();
        let error = plugged.attach(&mut control, camera, &open()).unwrap_err();
        assert!(error.to_string().contains("already"), "{error}");
        // One that QEMU doesn't want doesn't stay half inside.
        let error = plugged.attach(&mut control, tablet, &open()).unwrap_err();
        assert_eq!(
            error.to_string(),
            "Tablet can't be used in the preview: failed to open host usb device."
        );
        assert!(plugged.detach(&mut control, tablet).is_err());
        plugged.detach(&mut control, camera).unwrap();
        assert!(plugged.detach(&mut control, camera).is_err());
        assert!(!control.events.is_empty());
        drop(control);
        assert_eq!(
            machine.join().unwrap(),
            [
                "qmp_capabilities {}",
                "add-fd {} the device",
                r#"device_add {"driver":"usb-host","bus":"usb.0","id":"usb-1-1","hostdevice":"/dev/fdset/1"}"#,
                "add-fd {} the device",
                r#"device_add {"driver":"usb-host","bus":"usb.0","id":"usb-1-3","hostdevice":"/dev/fdset/2"}"#,
                r#"remove-fd {"fdset-id":2}"#,
                r#"device_del {"id":"usb-1-1"}"#,
                r#"remove-fd {"fdset-id":1}"#,
            ]
        );
    }
}
