//! What is outside of the windows: the computer, services that know more about it, and other apps.
//!
//! The kernel's files are read when the window opens, when somebody asks for it, and when udev says that a device came or went.
//! In between, nothing happens.

use crate::app::Msg;
use doma_bus::SessionProxy;
use doma_hardware::devices::{Beside, Devices, Health, kernel_log};
use doma_hardware::{Files, News, fake};
use doma_toolkit::{Cx, Sender};
use std::collections::HashMap;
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

/// What the window shows.
const SHOWN: [&str; 10] = [
    "pci",
    "usb",
    "input",
    "block",
    "drm",
    "net",
    "power_supply",
    "bluetooth",
    "tty",
    "rfkill",
];

/// Listens to what udev tells everybody.
async fn follow(sender: &Sender<Msg>) -> std::io::Result<()> {
    // SAFETY: `News` always gives the same descriptor and keeps it open until `AsyncFd` has let go of it.
    let news = unsafe { AsyncFd::register(News::listen()?) }?;
    loop {
        if !heard(&news).await? {
            continue;
        }
        while let Ok(more) = tokio::time::timeout(CALM, heard(&news)).await {
            more?;
        }
        sender.send(Msg::Changed);
    }
}

/// Waits for news. Returns whether they matter here.
async fn heard(news: &AsyncFd<News>) -> std::io::Result<bool> {
    let mut ready = news.readable().await?;
    let counts = news.get_ref().read(&SHOWN)?;
    ready.clear_ready();
    Ok(counts)
}
