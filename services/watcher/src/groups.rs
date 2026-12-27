//! The groups that apps are in. The session manager and systemd put each app into one, with everything that it starts.

use std::fs;
use std::path::{Path, PathBuf};

use zbus::{Connection, Variant, proxy};

#[proxy(
    interface = "org.freedesktop.systemd1.Manager",
    default_service = "org.freedesktop.systemd1",
    default_path = "/org/freedesktop/systemd1"
)]
trait UserManager {
    fn set_unit_properties(
        &self,
        name: &str,
        runtime: bool,
        properties: &[(&str, Variant<'_>)],
    ) -> zbus::Result<()>;
}

/// How much of the processors a group gets when others want them, too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Priority {
    /// Only what nobody else wants.
    Low,
    /// As before.
    Usual,
}

pub async fn set(bus: &Connection, unit: &str, priority: Priority) -> zbus::Result<()> {
    // `CGROUP_WEIGHT_IDLE`, and `CGROUP_WEIGHT_INVALID` for none of its own.
    let weight = match priority {
        Priority::Low => 0,
        Priority::Usual => u64::MAX,
    };
    let systemd = UserManagerProxy::new(bus).await?;
    // Only until the unit ends, so nothing of it is ever on the disk.
    let weight = [("CPUWeight", Variant::from(weight))];
    systemd.set_unit_properties(unit, true, &weight).await
}

/// Where the groups of apps are. `None` if systemd isn't in charge of this session, as on a virtual screen. Then the apps that
/// could be seen would be those of another desktop.
pub async fn place(bus: &Connection) -> Option<PathBuf> {
    let owner = async {
        let names = zbus::fdo::DBusProxy::new(bus).await.ok()?;
        let systemd = "org.freedesktop.systemd1".try_into().ok()?;
        names.name_has_owner(systemd).await.ok()
    };
    if owner.await != Some(true) {
        return None;
    }
    let user = rustix::process::getuid().as_raw();
    let slices = format!("user.slice/user-{user}.slice/user@{user}.service/app.slice");
    let place = Path::new("/sys/fs/cgroup").join(slices);
    place.is_dir().then_some(place)
}

/// Every process of an app, and the unit that it is in.
pub fn processes(place: &Path) -> Vec<(i32, String)> {
    let mut found = Vec::new();
    walk(place, None, &mut found);
    found
}

/// Below a unit, a service can have more groups of its own.
fn walk(folder: &Path, unit: Option<&str>, found: &mut Vec<(i32, String)>) {
    if let Some(unit) = unit {
        let pids = fs::read_to_string(folder.join("cgroup.procs")).unwrap_or_default();
        let pids = pids.lines().filter_map(|line| line.parse().ok());
        found.extend(pids.map(|pid| (pid, unit.to_owned())));
    }
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_unit = name.ends_with(".scope") || name.ends_with(".service");
        match unit {
            None if is_unit && !is_ours(&name) => walk(&entry.path(), Some(&name), found),
            None if is_unit => {}
            unit => walk(&entry.path(), unit, found),
        }
    }
}

/// A service of Doma's own, which the session manager looks after.
fn is_ours(unit: &str) -> bool {
    unit.starts_with("doma-") || unit.contains("os.doma.")
}

/// The app that a unit is for, by the ways in which desktops name them: `app-doma-firefox-4123.scope`,
/// `app-flatpak-org.gimp.GIMP-99.scope`, `app-org.gnome.Maps@1a2b.service`.
pub fn app_of(unit: &str) -> &str {
    let name = unit.rsplit_once('.').map_or(unit, |(name, _)| name);
    let Some(name) = name.strip_prefix("app-") else {
        return name;
    };
    let name = name.split_once('@').map_or(name, |(name, _)| name);
    let name = match name.rsplit_once('-') {
        Some((name, number)) if number.chars().all(|c| c.is_ascii_digit()) => name,
        _ => name,
    };
    let launcher = ["doma-", "flatpak-", "gnome-", "dbus-"];
    let mut without = launcher.iter().filter_map(|l| name.strip_prefix(l));
    without.next().unwrap_or(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_say_which_app_they_are_for() {
        for (unit, app) in [
            ("app-doma-firefox-4123.scope", "firefox"),
            (
                "app-doma-org.example.Office_Suite-7.scope",
                "org.example.Office_Suite",
            ),
            (
                "app-flatpak-org.gimp.GIMP-3494199826.scope",
                "org.gimp.GIMP",
            ),
            ("app-org.gnome.Maps@1a2b.service", "org.gnome.Maps"),
            (
                "app-org.chromium.Chromium-812.scope",
                "org.chromium.Chromium",
            ),
            ("syncthing.service", "syncthing"),
        ] {
            assert_eq!(app_of(unit), app);
        }
    }

    #[test]
    fn all_of_an_app_is_found_and_nothing_of_doma() {
        let folder = tempfile::tempdir().unwrap();
        for (group, pids) in [
            ("app-doma-firefox-41.scope", "41\n42\n"),
            ("app-graphical.slice/syncthing.service", ""),
            ("app-graphical.slice/syncthing.service/main", "50\n"),
            ("doma-portal.service", "60\n"),
            ("dbus-:1.2-os.doma.Confirm@0.service", "61\n"),
        ] {
            let group = folder.path().join(group);
            fs::create_dir_all(&group).unwrap();
            fs::write(group.join("cgroup.procs"), pids).unwrap();
        }
        let mut found = processes(folder.path());
        found.sort();
        let firefox = "app-doma-firefox-41.scope".to_owned();
        assert_eq!(
            found,
            [
                (41, firefox.clone()),
                (42, firefox),
                (50, "syncthing.service".into())
            ]
        );
    }
}
