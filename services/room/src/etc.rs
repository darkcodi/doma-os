//! The folder `/etc` of a room, and what the app finds in its environment. Both have what is on a short list, and nothing else.

use anyhow::{Context, Result};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

/// Links of the system into the store that every app gets, with the parts of the store behind them. What isn't there is left out.
const LINKS: &[&str] = &[
    "/etc/fonts",
    "/etc/zoneinfo",
    "/etc/ssl/certs/ca-certificates.crt",
    "/etc/ssl/certs/ca-bundle.crt",
    "/run/opengl-driver",
];
/// Folders with settings of the system that no app can find out anything from. They are copied, because the links in there lead to
/// everything that the system has.
const COPIED: &[&str] = &[
    "/etc/xdg/gtk-3.0",
    "/etc/xdg/gtk-4.0",
    "/etc/firefox",
    "/etc/os-release",
];
/// Where the system has data for all apps. Two parts of that are for apps in a room.
const DATA: &str = "/run/current-system/sw/share";
const LOCALES: &str = "/run/current-system/sw/lib/locale/locale-archive";

/// What the system gives to every app.
#[derive(Debug, Default)]
pub struct System {
    /// A link in the room, and what it leads to in the store.
    pub links: Vec<(PathBuf, PathBuf)>,
    /// Folders that show in the room, often at another place.
    pub folders: Vec<(PathBuf, PathBuf)>,
    /// What links in those folders lead to in the store.
    behind: Vec<PathBuf>,
    pub locales: Option<PathBuf>,
}

impl System {
    pub fn look() -> System {
        let real = |path: &str| {
            let real = Path::new(path).canonicalize().ok()?;
            crate::store::item(&real).map(|_| real)
        };
        let links = LINKS
            .iter()
            .filter_map(|path| Some((PathBuf::from(path), real(path)?)));
        let mut system = System {
            links: links.collect(),
            folders: Vec::new(),
            behind: Vec::new(),
            locales: real(LOCALES),
        };
        // On a virtual screen, some of them are folders and not links.
        for path in LINKS.iter().map(Path::new) {
            if path.is_dir() && !system.links.iter().any(|(at, _)| at == path) {
                system.folders.push((path.into(), path.into()));
                behind(path, 0, &mut system.behind);
            }
        }
        let share = Path::new(crate::INSIDE).join("share");
        // The pointers of Doma, and the theme that all others are based on.
        for theme in ["default", "doma"] {
            if let Some(theme_is) = real(&format!("{DATA}/icons/{theme}")) {
                system
                    .links
                    .push((share.join("icons").join(theme), theme_is));
            }
        }
        if let Ok(mime) = Path::new(DATA).join("mime").canonicalize() {
            system.folders.push((mime, share.join("mime")));
        }
        system
    }

    /// The parts of the store that this needs.
    pub fn store(&self) -> Vec<PathBuf> {
        let links = self.links.iter().map(|(_, to)| to.clone());
        let behind = self.behind.iter().cloned();
        links.chain(self.locales.clone()).chain(behind).collect()
    }
}

/// Where the links in a folder lead to in the store.
fn behind(folder: &Path, depth: u32, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        match path.canonicalize() {
            Ok(real) if crate::store::item(&real).is_some() => found.push(real),
            Ok(real) if real.is_dir() && depth < 4 => behind(&path, depth + 1, found),
            _ => {}
        }
    }
}

/// Who the app thinks that it runs as.
#[derive(Debug, Clone)]
pub struct Person {
    pub uid: u32,
    pub gid: u32,
    pub user: String,
    pub home: PathBuf,
}

/// Writes the folder `/etc` of a room.
pub fn write(at: &Path, person: &Person, machine: &str, system: &System) -> Result<()> {
    let problem = || {
        format!(
            "The settings for the app can't be written to {}.",
            at.display()
        )
    };
    fs::create_dir_all(at.join("ssl/certs")).with_context(problem)?;
    let Person {
        uid,
        gid,
        user,
        home,
    } = person;
    let home = home.display();
    let files = [
        ("passwd", format!("{user}:x:{uid}:{gid}::{home}:/bin/sh\n")),
        ("group", format!("users:x:{gid}:\n")),
        ("machine-id", format!("{machine}\n")),
        ("hostname", format!("{HOST}\n")),
        ("hosts", "127.0.0.1 localhost\n::1 localhost\n".into()),
        ("resolv.conf", doma_room_net::inside::RESOLV_CONF.into()),
        (
            "nsswitch.conf",
            format!(
                "passwd: files\ngroup: files\n{}",
                doma_room_net::inside::NSSWITCH_HOSTS
            ),
        ),
        ("shells", "/bin/sh\n".into()),
    ];
    for (name, text) in files {
        fs::write(at.join(name), text).with_context(problem)?;
    }
    for name in ["protocols", "services"] {
        // Names for numbers. Some programs look them up.
        if let Ok(text) = fs::read(Path::new("/etc").join(name)) {
            fs::write(at.join(name), text).with_context(problem)?;
        }
    }
    for from in COPIED {
        let from = Path::new(from);
        let to = at.join(from.strip_prefix("/etc").unwrap_or(from));
        copy(from, &to, 0).with_context(problem)?;
    }
    for (link, to) in &system.links {
        if let Ok(name) = link.strip_prefix("/etc") {
            symlink(to, at.join(name)).with_context(problem)?;
        }
    }
    // A place for each folder that is put over this one later.
    let places = system
        .folders
        .iter()
        .filter_map(|(_, to)| to.strip_prefix("/etc").ok());
    for place in places {
        fs::create_dir_all(at.join(place)).with_context(problem)?;
    }
    // Its name says where the computer is, and programs read it out of the link.
    if let Ok(zone) = fs::read_link("/etc/localtime")
        && (zone.starts_with("/etc/zoneinfo") || zone.starts_with(crate::store::STORE))
    {
        let to = at.join("localtime");
        let _ = fs::remove_file(&to);
        symlink(zone, to).with_context(problem)?;
    }
    Ok(())
}

/// The name of the computer, for every app the same.
pub const HOST: &str = "doma";

fn copy(from: &Path, to: &Path, depth: u32) -> std::io::Result<()> {
    let Ok(kind) = fs::metadata(from) else {
        return Ok(());
    };
    if kind.is_dir() && depth < 8 {
        fs::create_dir_all(to)?;
        for entry in fs::read_dir(from)?.flatten() {
            copy(&entry.path(), &to.join(entry.file_name()), depth + 1)?;
        }
    } else if kind.is_file() && kind.len() < 1 << 20 {
        if let Some(folder) = to.parent() {
            fs::create_dir_all(folder)?;
        }
        fs::write(to, fs::read(from)?)?;
    }
    Ok(())
}

/// A number for the computer that is another one for each app, so that two of them can't find out that they are on the same one.
/// It stays, because some apps tie their settings to it.
pub fn machine_id(file: &Path) -> Result<String> {
    if let Ok(id) = fs::read_to_string(file)
        && id.trim().len() == 32
    {
        return Ok(id.trim().to_owned());
    }
    let mut bytes = [0; 16];
    fs::File::open("/dev/urandom")
        .and_then(|mut random| random.read_exact(&mut bytes))
        .context("There are no random numbers.")?;
    let id = hex::encode(bytes);
    fs::write(file, &id).with_context(|| format!("{} can't be written.", file.display()))?;
    Ok(id)
}

/// Variables of the session that say how things look and in which language. No others get into a room.
const TAKEN: &[&str] = &[
    "LANG",
    "LANGUAGE",
    "TZ",
    "TERM",
    "COLORTERM",
    "XDG_CURRENT_DESKTOP",
    "XDG_SESSION_DESKTOP",
    "XDG_SESSION_TYPE",
    "XDG_ACTIVATION_TOKEN",
    "DESKTOP_STARTUP_ID",
    "XCURSOR_THEME",
    "XCURSOR_SIZE",
    "GTK_THEME",
    "GTK_A11Y",
    "GTK_OVERLAY_SCROLLING",
    "NO_AT_BRIDGE",
    "GDK_SCALE",
    "GDK_DPI_SCALE",
    "QT_SCALE_FACTOR",
    "QT_AUTO_SCREEN_SCALE_FACTOR",
    "QT_WAYLAND_DISABLE_WINDOWDECORATION",
    "NIXOS_OZONE_WL",
    "ELECTRON_OZONE_PLATFORM_HINT",
    "MOZ_ENABLE_WAYLAND",
    "MOZ_USE_XINPUT2",
    "LIBVA_DRIVER_NAME",
    "VDPAU_DRIVER",
    "SAL_USE_VCLPLUGIN",
];

/// What of this environment gets into a room as it is.
pub fn taken(from: impl Iterator<Item = (OsString, OsString)>) -> BTreeMap<String, OsString> {
    let known = |name: &str| TAKEN.contains(&name) || name.starts_with("LC_");
    from.filter_map(|(name, value)| Some((name.into_string().ok()?, value)))
        .filter(|(name, _)| known(name))
        .collect()
}

/// The rest of the environment, which is the same whatever the session has.
pub fn environment(person: &Person, runtime: &Path, system: &System) -> BTreeMap<String, OsString> {
    let share = Path::new(crate::INSIDE).join("share");
    let mut all: BTreeMap<String, OsString> = BTreeMap::new();
    let mut set = |name: &str, value: &Path| _ = all.insert(name.into(), value.into());
    set("HOME", &person.home);
    set("USER", Path::new(&person.user));
    set("LOGNAME", Path::new(&person.user));
    set("SHELL", Path::new("/bin/sh"));
    set("XDG_RUNTIME_DIR", runtime);
    set("XDG_CONFIG_DIRS", Path::new("/etc/xdg"));
    set("XCURSOR_PATH", &share.join("icons"));
    set("TZDIR", Path::new("/etc/zoneinfo"));
    for name in ["SSL_CERT_FILE", "NIX_SSL_CERT_FILE"] {
        set(name, Path::new("/etc/ssl/certs/ca-certificates.crt"));
    }
    if let Some(locales) = &system.locales {
        set("LOCALE_ARCHIVE", locales);
    }
    // Dialogs for files, links and settings come from Doma's portal. The first is for GTK 3, GLib and Firefox, the second for GTK 4.
    set("GTK_USE_PORTAL", Path::new("1"));
    set("GDK_DEBUG", Path::new("portals"));
    set("QT_QPA_PLATFORMTHEME", Path::new("xdgdesktopportal"));
    // Settings of GTK apps are in a file of the app. The service that has them otherwise knows those of all apps.
    set("GSETTINGS_BACKEND", Path::new("keyfile"));
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_on_the_list_gets_into_a_room() {
        let from = [
            ("LANG", "de_DE.UTF-8"),
            ("LC_TIME", "en_GB.UTF-8"),
            ("SSH_AUTH_SOCK", "/run/user/1000/agent"),
            ("GITHUB_TOKEN", "secret"),
            ("LD_PRELOAD", "/tmp/evil.so"),
            ("DBUS_SESSION_BUS_ADDRESS", "unix:path=/run/user/1000/bus"),
            ("PATH", "/home/ana/bin"),
        ];
        let taken = taken(
            from.into_iter()
                .map(|(name, value)| (name.into(), value.into())),
        );
        assert_eq!(taken.keys().collect::<Vec<_>>(), ["LANG", "LC_TIME"]);
    }

    #[test]
    fn the_number_of_the_computer_stays_the_same_for_an_app() {
        let folder = tempfile::tempdir().unwrap();
        let of = |name: &str| machine_id(&folder.path().join(name)).unwrap();
        assert_eq!(of("one"), of("one"));
        assert_ne!(of("one"), of("other"));
        assert_eq!(of("one").len(), 32);
    }
}
