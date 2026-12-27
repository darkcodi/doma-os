//! What is outside of the windows: the computer, services that know more about it, and other apps.
//!
//! The kernel's files are read when the window opens, when somebody asks for it, and when udev says that a device came or went.
//! In between, nothing happens.

use crate::app::Msg;
use doma_bus::SessionProxy;
use doma_hardware::devices::{Beside, Devices, Health, kernel_log};
use doma_hardware::{Files, fake};
use doma_toolkit::{Cx, Sender};
use rustix::io::Errno;
use rustix::net::{
    AddressFamily, RecvFlags, SocketFlags, SocketType, bind, netlink, recv, socket_with,
};
use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::time::Duration;
use tokio::io::unix::AsyncFd;
use zbus::{Connection, OwnedObjectPath, OwnedVariant, Variant};

pub trait Outside: 'static {
    /// Tells [`Msg::Changed`] when a device came or went.
    fn listen(&mut self, cx: &mut Cx<Msg>);
    /// Looks at everything, and tells [`Msg::Found`], maybe twice: some answers take longer.
    fn look(&mut self, cx: &mut Cx<Msg>);
    /// Opens another app of Doma.
    fn open(&mut self, app: &'static str, what: &'static [&'static str], cx: &mut Cx<Msg>);
}

/// The computer that this runs on. On a virtual screen it is a made-up laptop, because the real one is nobody's business
/// there.
pub struct Here {
    pretends: Option<PathBuf>,
}

impl Here {
    pub fn new() -> Here {
        let on_a_screen = std::env::var_os("DOMA_SCREEN").is_some_and(|name| !name.is_empty());
        let folder =
            std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let name = format!("doma-devices-{}", std::process::id());
        Here {
            pretends: on_a_screen.then(|| folder.join(name)),
        }
    }
}

impl Default for Here {
    fn default() -> Here {
        Here::new()
    }
}

impl Drop for Here {
    fn drop(&mut self) {
        if let Some(folder) = &self.pretends {
            let _ = std::fs::remove_dir_all(folder);
        }
    }
}

impl Outside for Here {
    fn listen(&mut self, cx: &mut Cx<Msg>) {
        if self.pretends.is_none() {
            cx.listen(|sender| async move {
                if let Err(error) = follow(&sender).await {
                    tracing::warn!("new devices don't show by themselves: {error}");
                }
            });
        }
    }

    fn look(&mut self, cx: &mut Cx<Msg>) {
        if let Some(folder) = self.pretends.clone() {
            cx.work(move || {
                let files = match folder.exists() {
                    true => Files::new(folder),
                    false => fake::thinkpad(&folder).unwrap_or_else(|_| Files::new(folder)),
                };
                let found = Devices::read(&files, &fake::beside());
                Msg::Found(Box::new(found), true)
            });
            return;
        }
        cx.listen(|sender| async move {
            let read = |beside: Beside, is_all: bool| async move {
                let work = move || Devices::read(&Files::here(), &beside);
                let found = tokio::task::spawn_blocking(work).await.unwrap_or_default();
                Msg::Found(Box::new(found), is_all)
            };
            // The window has something to show while the services think.
            sender.send(read(Beside::default(), false).await);
            let (log, mut beside) =
                tokio::join!(tokio::task::spawn_blocking(kernel_log), services());
            beside.log = log.unwrap_or_default();
            sender.send(read(beside, true).await);
        });
    }

    fn open(&mut self, app: &'static str, what: &'static [&'static str], cx: &mut Cx<Msg>) {
        cx.spawn(async move {
            let opened = async {
                let bus = Connection::session().await?;
                SessionProxy::new(&bus).await?.open(app, what, "").await
            };
            Msg::Opened(match tokio::time::timeout(SOON, opened).await {
                Ok(Ok(_)) => None,
                Ok(Err(error)) => {
                    tracing::warn!("{app} can't be opened: {error}");
                    Some("It can't be opened, because the part of Doma that starts apps said no.")
                }
                Err(_) => Some(
                    "It can't be opened, because the part of Doma that starts apps doesn't answer.",
                ),
            })
        });
    }
}

/// How long a service may take. Without its answer, the list has less in it, but it is there.
const SOON: Duration = Duration::from_secs(5);

type Objects = HashMap<OwnedObjectPath, HashMap<String, Values>>;
type Values = HashMap<String, OwnedVariant>;

/// What UDisks and NetworkManager know. They ask the hardware as root, and tell everybody.
async fn services() -> Beside {
    let mut beside = Beside::default();
    let bus = tokio::time::timeout(SOON, Connection::system()).await;
    let Ok(Ok(bus)) = bus.inspect_err(|_| tracing::warn!("the system bus doesn't answer")) else {
        return beside;
    };
    let (disks, networks) = tokio::join!(
        objects(&bus, "org.freedesktop.UDisks2", "/org/freedesktop/UDisks2"),
        objects(&bus, "org.freedesktop.NetworkManager", "/org/freedesktop"),
    );
    ask_disks(&disks, &mut beside);
    ask_networks(&networks, &mut beside);
    beside
}

async fn objects(bus: &Connection, service: &str, path: &str) -> Objects {
    let manager = Some("org.freedesktop.DBus.ObjectManager");
    let answer = bus.call_method(Some(service), path, manager, "GetManagedObjects", &());
    match tokio::time::timeout(SOON, answer).await {
        Ok(Ok(answer)) => answer.body().deserialize().unwrap_or_default(),
        Ok(Err(error)) => {
            tracing::info!("{service} says nothing about devices: {error}");
            Objects::new()
        }
        Err(_) => Objects::new(),
    }
}

fn number(values: &Values, name: &str) -> Option<u64> {
    match &**values.get(name)? {
        Variant::U8(n) => Some((*n).into()),
        Variant::U16(n) => Some((*n).into()),
        Variant::U32(n) => Some((*n).into()),
        Variant::U64(n) => Some(*n),
        Variant::I32(n) => (*n).try_into().ok(),
        Variant::I64(n) => (*n).try_into().ok(),
        _ => None,
    }
}

fn flag(values: &Values, name: &str) -> bool {
    matches!(
        values.get(name).map(|value| &**value),
        Some(Variant::Bool(true))
    )
}

fn text<'a>(values: &'a Values, name: &str) -> &'a str {
    match values.get(name).map(|value| &**value) {
        Some(Variant::Str(text)) => text.as_str(),
        _ => "",
    }
}

fn ask_disks(objects: &Objects, beside: &mut Beside) {
    for interfaces in objects.values() {
        // The whole disk, and not a part of it.
        let Some(block) = interfaces.get("org.freedesktop.UDisks2.Block") else {
            continue;
        };
        if interfaces.contains_key("org.freedesktop.UDisks2.Partition") {
            continue;
        }
        let device: Vec<u8> = block
            .get("Device")
            .and_then(|value| value.try_clone().ok()?.try_into().ok())
            .unwrap_or_default();
        let device = String::from_utf8_lossy(&device);
        let name = device.trim_end_matches('\0').trim_start_matches("/dev/");
        let drive = match block.get("Drive").map(|value| &**value) {
            Some(Variant::ObjectPath(path)) => path.as_str(),
            _ => continue,
        };
        let drive = objects.iter().find(|(path, _)| path.as_str() == drive);
        let Some((_, drive)) = drive else { continue };
        let health = if let Some(ata) = drive.get("org.freedesktop.UDisks2.Drive.Ata") {
            // Nobody has asked the disk yet, or it doesn't know.
            if !flag(ata, "SmartSupported") || number(ata, "SmartUpdated").unwrap_or(0) == 0 {
                continue;
            }
            Health {
                failing: flag(ata, "SmartFailing"),
                bad_sectors: number(ata, "SmartNumBadSectors"),
                hours: number(ata, "SmartPowerOnSeconds").map(|seconds| seconds / 3600),
            }
        } else if let Some(nvme) = drive.get("org.freedesktop.UDisks2.NVMe.Controller") {
            if number(nvme, "SmartUpdated").unwrap_or(0) == 0 {
                continue;
            }
            let warnings: Vec<String> = nvme
                .get("SmartCriticalWarning")
                .and_then(|value| value.try_clone().ok()?.try_into().ok())
                .unwrap_or_default();
            Health {
                // One that is only too warm gets well again.
                failing: warnings.iter().any(|warning| warning != "temperature"),
                bad_sectors: None,
                hours: number(nvme, "SmartPowerOnHours"),
            }
        } else {
            continue;
        };
        beside.disks.insert(name.into(), health);
    }
}

fn ask_networks(objects: &Objects, beside: &mut Beside) {
    for interfaces in objects.values() {
        let Some(device) = interfaces.get("org.freedesktop.NetworkManager.Device") else {
            continue;
        };
        let name = text(device, "Interface").to_owned();
        let version = text(device, "FirmwareVersion");
        if flag(device, "FirmwareMissing") {
            beside.without_firmware.insert(name.clone());
        }
        if !version.is_empty() && version != "N/A" {
            beside.firmware.insert(name, version.into());
        }
    }
}

/// One device is often a dozen of them to the kernel, and they come one after the other.
const CALM: Duration = Duration::from_millis(400);

/// Listens to what udev tells everybody, once it has written down what it knows about a device.
async fn follow(sender: &Sender<Msg>) -> std::io::Result<()> {
    const UDEV: u32 = 2;
    let flags = SocketFlags::CLOEXEC | SocketFlags::NONBLOCK;
    let kind = Some(netlink::KOBJECT_UEVENT);
    let socket = socket_with(AddressFamily::NETLINK, SocketType::DGRAM, flags, kind)?;
    bind(&socket, &netlink::SocketAddrNetlink::new(0, UDEV))?;
    // SAFETY: `OwnedFd` always gives the same descriptor and keeps it open until `AsyncFd` has let go of it.
    let socket = unsafe { AsyncFd::register(socket) }?;
    loop {
        if !heard(&socket).await? {
            continue;
        }
        while let Ok(more) = tokio::time::timeout(CALM, heard(&socket)).await {
            more?;
        }
        sender.send(Msg::Changed);
    }
}

/// Waits for news. Returns whether they matter here.
async fn heard(socket: &AsyncFd<OwnedFd>) -> std::io::Result<bool> {
    let mut ready = socket.readable().await?;
    let mut message = [0; 8192];
    let mut counts = false;
    loop {
        match recv(socket, &mut message, RecvFlags::empty()) {
            Ok((length, _)) => counts |= matters(&message[..length]),
            Err(Errno::AGAIN) => {
                ready.clear_ready();
                return Ok(counts);
            }
            // There was more than fits, so nobody knows what it was.
            Err(Errno::NOBUFS) => counts = true,
            Err(Errno::INTR) => {}
            Err(error) => return Err(error.into()),
        }
    }
}

/// Whether a message of udev is about something that the window shows. A battery tells every few seconds how full it is, and
/// that isn't.
fn matters(message: &[u8]) -> bool {
    // "libudev", a number, the length of this head, and where the text begins, each with 4 bytes
    let start = message.get(16..20).and_then(|bytes| bytes.try_into().ok());
    let start = start.map_or(0, u32::from_ne_bytes) as usize;
    let Some(text) = message
        .get(start..)
        .filter(|_| message.starts_with(b"libudev\0"))
    else {
        return false;
    };
    let say = |name: &[u8]| {
        let mut parts = text.split(|byte| *byte == 0);
        parts
            .find_map(|part| part.strip_prefix(name))
            .unwrap_or_default()
    };
    let shown: [&[u8]; 10] = [
        b"pci",
        b"usb",
        b"input",
        b"block",
        b"drm",
        b"net",
        b"power_supply",
        b"bluetooth",
        b"tty",
        b"rfkill",
    ];
    let from = say(b"SUBSYSTEM=");
    match say(b"ACTION=") {
        b"add" | b"remove" | b"bind" | b"unbind" => shown.contains(&from),
        // A display is plugged in, and a radio is switched off.
        b"change" => from == b"drm" || from == b"rfkill",
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_device_counts_and_a_battery_that_gets_empty_does_not() {
        let message = |text: &str| {
            let mut message = b"libudev\0".to_vec();
            for number in [0_u32, 40, 40, 0, 0, 0, 0, 0] {
                message.extend(number.to_ne_bytes());
            }
            message.extend(text.as_bytes());
            message
        };
        assert!(matters(&message(
            "ACTION=add\0DEVPATH=/devices/x\0SUBSYSTEM=usb\0"
        )));
        assert!(matters(&message("ACTION=change\0SUBSYSTEM=drm\0")));
        assert!(!matters(&message(
            "ACTION=change\0SUBSYSTEM=power_supply\0"
        )));
        assert!(!matters(&message("ACTION=add\0SUBSYSTEM=bdi\0")));
        assert!(!matters(b"add@/devices/x\0ACTION=add\0SUBSYSTEM=usb\0"));
        assert!(!matters(b"libudev\0"));
    }
}
