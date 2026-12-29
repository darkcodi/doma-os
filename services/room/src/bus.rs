//! The message bus of a room: a filter between the app and the owner's session bus. It lets through the portal, balloons, the tray, and
//! what keeps the screen on. Doma's own services, systemd and the passwords of other apps aren't there at all.

use crate::Room;
use anyhow::{Context, Result, bail};
use std::collections::BTreeSet;
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

const PORTAL: &str = "org.freedesktop.portal.Desktop";
/// Parts of the portal for apps in a room. Those that aren't here would let an app start again by itself, outside of its room
/// (`Background`, `DynamicLauncher`), or move the pointer and type (`RemoteDesktop`, `InputCapture`), or open a link
/// in a browser without a question (`OpenURI`, see [`crate::outside`]).
const PORTALS: &[&str] = &[
    "Account",
    "Camera",
    "Clipboard",
    "Email",
    "FileChooser",
    "GameMode",
    "GlobalShortcuts",
    "Inhibit",
    "MemoryMonitor",
    "Notification",
    "PowerProfileMonitor",
    "Print",
    "ProxyResolver",
    "Realtime",
    "Request",
    "ScreenCast",
    "Screenshot",
    "Secret",
    "Session",
    "Settings",
];
/// What an app may ask the portal about the network. `CanReach` isn't here: the portal looks up the name itself, outside of the room, and so
/// without a question. A name can carry something out.
const NETWORK: &[&str] = &["GetAvailable", "GetConnectivity", "GetMetered", "GetStatus"];
/// Names that belong to the desktop, whatever an app says that it is called.
const RESERVED: &[&str] = &[
    "os.doma.",
    "org.freedesktop.",
    "org.a11y.",
    "org.kde.",
    "org.gnome.Shell",
    "org.gnome.SessionManager",
    "org.gnome.SettingsDaemon",
    "org.gnome.ScreenSaver",
    "org.gnome.keyring",
    "org.gtk.vfs",
    "ca.desrt.dconf",
    "com.canonical.",
    "org.mpris.",
    "org.bluez.",
];

/// The rules for `xdg-dbus-proxy`. `names` are those that the app may have on the bus.
pub fn rules(names: &BTreeSet<String>) -> Vec<String> {
    let mut rules = vec!["--filter".to_owned()];
    let mut call = |to: &str, what: &str| rules.push(format!("--call={to}={what}"));
    for part in PORTALS {
        call(
            PORTAL,
            &format!("org.freedesktop.portal.{part}.*@/org/freedesktop/portal/desktop/*"),
        );
    }
    for what in NETWORK {
        call(
            PORTAL,
            &format!(
                "org.freedesktop.portal.NetworkMonitor.{what}@/org/freedesktop/portal/desktop"
            ),
        );
    }
    for (to, path) in [
        (PORTAL, "/org/freedesktop/portal/desktop/*"),
        (
            "org.freedesktop.Notifications",
            "/org/freedesktop/Notifications",
        ),
        ("org.kde.StatusNotifierWatcher", "/StatusNotifierWatcher"),
    ] {
        call(to, &format!("org.freedesktop.DBus.Properties.*@{path}"));
        call(to, &format!("org.freedesktop.DBus.Introspectable.*@{path}"));
    }
    call(
        "org.freedesktop.Notifications",
        "org.freedesktop.Notifications.*@/org/freedesktop/Notifications",
    );
    call(
        "org.kde.StatusNotifierWatcher",
        "org.kde.StatusNotifierWatcher.RegisterStatusNotifierItem@/StatusNotifierWatcher",
    );
    // Only what keeps the screen on, and not what locks it.
    for what in ["Inhibit", "UnInhibit"] {
        call(
            "org.freedesktop.ScreenSaver",
            &format!("org.freedesktop.ScreenSaver.{what}"),
        );
        call(
            "org.freedesktop.PowerManagement.Inhibit",
            &format!("org.freedesktop.PowerManagement.Inhibit.{what}"),
        );
    }
    for from in [
        "org.freedesktop.portal.Desktop=@/org/freedesktop/portal/*",
        "org.freedesktop.Notifications=@/org/freedesktop/Notifications",
        "org.kde.StatusNotifierWatcher=@/StatusNotifierWatcher",
    ] {
        rules.push(format!("--broadcast={from}"));
    }
    rules.push("--own=org.mpris.MediaPlayer2.*".into());
    rules.extend(names.iter().map(|name| format!("--own={name}")));
    rules
}

/// The names that an app may have on the bus: its ID, and those that its package has files for. Each also stands for what begins
/// with it and a dot.
pub fn names(app: &str, package: Option<&Path>) -> BTreeSet<String> {
    let mut names = BTreeSet::from([app.to_owned()]);
    let mut files = |folder: &str, ends: &[&str]| {
        let folder = package.map(|package| package.join(folder));
        let entries = folder.and_then(|folder| std::fs::read_dir(folder).ok());
        for entry in entries.into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if let Some(name) = ends.iter().find_map(|end| name.strip_suffix(end)) {
                names.insert(name.to_owned());
            }
        }
    };
    files("share/applications", &[".desktop"]);
    files("share/dbus-1/services", &[".service"]);
    files("share/metainfo", &[".appdata.xml", ".metainfo.xml"]);
    // Browsers have a name for each of their profiles.
    let browser = |name: &str| match name {
        "firefox" | "thunderbird" => Some(format!("org.mozilla.{name}")),
        "librewolf" => Some("io.gitlab.librewolf".to_owned()),
        _ => None,
    };
    let more: Vec<String> = names.iter().filter_map(|name| browser(name)).collect();
    names.extend(more);
    let flathub = names
        .iter()
        .filter_map(|name| name.strip_prefix("flathub."));
    let flathub: Vec<String> = flathub.map(str::to_owned).collect();
    names.extend(flathub);
    names
        .into_iter()
        .filter(|name| may_have(name))
        .map(|name| format!("{name}.*"))
        .collect()
}

fn may_have(name: &str) -> bool {
    let well_formed = |part: &str| {
        !part.is_empty()
            && !part.starts_with(|c: char| c.is_ascii_digit())
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    };
    name.len() < 200
        // `org.mozilla` would be the names of several apps.
        && name.split('.').count() >= 3
        && name.split('.').all(well_formed)
        && !RESERVED.iter().any(|start| format!("{name}.").starts_with(start))
        && !name.starts_with("flathub.")
        && !name.starts_with("download.")
}

/// The filter. It ends when this is dropped.
pub struct Bus {
    filter: Child,
    pub names: BTreeSet<String>,
}

/// Starts the filter for `room` and waits until it takes connections. Its socket is `bus` in the app's `XDG_RUNTIME_DIR`. It runs in
/// the scope of the app, by which the portal knows whose it is.
///
/// Call it on the main thread: the kernel ends the filter together with the thread that started it.
pub fn open(room: &Room) -> Result<Bus> {
    let address = std::env::var("DBUS_SESSION_BUS_ADDRESS")
        .unwrap_or_else(|_| format!("unix:path={}", room.runtime.join("bus").display()));
    let names = names(&room.app, room.closure.own.first().map(PathBuf::as_path));
    let (ours, theirs) = std::io::pipe()?;
    let number = theirs.as_raw_fd();
    let mut command = Command::new(crate::tool("xdg-dbus-proxy"));
    command
        .arg(format!("--fd={number}"))
        .arg(address)
        .arg(room.own_runtime.join("bus"))
        .args(rules(&names))
        .stdin(Stdio::null());
    crate::ends_with_us(&mut command);
    // SAFETY: a single system call, on a descriptor that is open until `spawn` has returned.
    unsafe {
        command.pre_exec(move || match libc::fcntl(number, libc::F_SETFD, 0) {
            -1 => Err(std::io::Error::last_os_error()),
            _ => Ok(()),
        });
    }
    let mut filter = command
        .spawn()
        .context("The filter for the message bus doesn't start.")?;
    drop(theirs);
    // One byte once it listens. If it ends before that, there is none.
    if !matches!((&ours).read(&mut [0]), Ok(1)) {
        let _ = filter.kill();
        let _ = filter.wait();
        bail!("The filter for the message bus doesn't start.");
    }
    // It would end with the pipe, but it ends with `Bus`.
    std::mem::forget(ours);
    Ok(Bus { filter, names })
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.filter.kill();
        let _ = self.filter.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_gets_its_own_names_and_none_of_the_desktop() {
        let package = tempfile::tempdir().unwrap();
        for file in [
            "share/applications/gimp.desktop",
            "share/applications/os.doma.Confirm.desktop",
            "share/metainfo/org.gimp.GIMP.appdata.xml",
            "share/dbus-1/services/org.freedesktop.Notifications.service",
            "share/dbus-1/services/org.gnome.keyring.service",
            "share/dbus-1/services/a.b.c=*.service",
        ] {
            let file = package.path().join(file);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "").unwrap();
        }
        let of = |app: &str, package| names(app, package).into_iter().collect::<Vec<_>>();
        assert_eq!(of("gimp", Some(package.path())), ["org.gimp.GIMP.*"]);
        assert_eq!(of("firefox", None), ["org.mozilla.firefox.*"]);
        assert_eq!(of("flathub.org.gimp.GIMP", None), ["org.gimp.GIMP.*"]);
        assert_eq!(of("os.doma.Profile", None), [""; 0]);
        assert_eq!(of("org.mozilla", None), [""; 0]);
    }
}
