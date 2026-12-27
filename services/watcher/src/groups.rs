//! The groups that apps are in. The session manager and systemd put each app into one, with everything that it starts.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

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

/// How long systemd may take to answer.
const SOON: Duration = Duration::from_secs(5);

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
    let set = async {
        let systemd = UserManagerProxy::new(bus).await?;
        // Only until the unit ends, so nothing of it is ever on the disk.
        let weight = [("CPUWeight", Variant::from(weight))];
        systemd.set_unit_properties(unit, true, &weight).await
    };
    let set = tokio::time::timeout(SOON, set).await;
    set.unwrap_or_else(|_| Err(zbus::Error::Failure("systemd doesn't answer".into())))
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
    for (unit, folder) in units(place) {
        let mut pids = Vec::new();
        processes_in(&folder, &mut pids);
        found.extend(pids.into_iter().map(|pid| (pid, unit.clone())));
    }
    found
}

/// A service can have more groups of its own.
fn processes_in(folder: &Path, found: &mut Vec<i32>) {
    let pids = fs::read_to_string(folder.join("cgroup.procs")).unwrap_or_default();
    found.extend(pids.lines().filter_map(|line| line.parse::<i32>().ok()));
    for (_, folder) in folders(folder) {
        processes_in(&folder, found);
    }
}

/// The units of apps, and where the kernel has their groups.
fn units(place: &Path) -> Vec<(String, PathBuf)> {
    let mut found = Vec::new();
    for (name, folder) in folders(place) {
        match name.ends_with(".scope") || name.ends_with(".service") {
            true if is_ours(&name) => {}
            true => found.push((name, folder)),
            false => found.extend(units(&folder)),
        }
    }
    found
}

fn folders(folder: &Path) -> impl Iterator<Item = (String, PathBuf)> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    entries
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| {
            (
                entry.file_name().to_string_lossy().into_owned(),
                entry.path(),
            )
        })
}

/// Whether the kernel lets everything else go before this unit. `None` once the unit has gone.
pub fn is_low(place: &Path, unit: &str) -> Option<bool> {
    let (_, folder) = units(place).into_iter().find(|(name, _)| name == unit)?;
    let idle = fs::read_to_string(folder.join("cpu.idle")).ok()?;
    Some(idle.trim() == "1")
}

/// Whether nobody has given this unit a priority of its own, in its file for example. Only then "as before" means the usual one.
pub fn is_usual(place: &Path, unit: &str) -> bool {
    let found = units(place).into_iter().find(|(name, _)| name == unit);
    found.is_some_and(|(_, folder)| {
        let read = |name| fs::read_to_string(folder.join(name)).unwrap_or_default();
        read("cpu.idle").trim() == "0" && read("cpu.weight").trim() == "100"
    })
}

/// Apps of the session manager's that have a low priority. Nobody but the watcher does that to them.
pub fn low_ones(place: &Path) -> Vec<String> {
    let all = units(place).into_iter().map(|(unit, _)| unit);
    let ours = all.filter(|unit| unit.starts_with("app-doma-"));
    ours.filter(|unit| is_low(place, unit) == Some(true))
        .collect()
}

/// How much memory each unit holds for itself, in bytes. What the kernel has compressed counts as well, or an app that has grown
/// for days would look small. Files that it has read don't, because the kernel takes those back at once.
pub fn held(place: &Path) -> Vec<(String, u64)> {
    let of = |folder: &Path| {
        let stat = fs::read_to_string(folder.join("memory.stat")).unwrap_or_default();
        let number = |name: &str| {
            let mut lines = stat.lines().filter_map(|line| line.split_once(' '));
            let found = lines.find(|(key, _)| *key == name);
            found.and_then(|(_, number)| number.parse::<u64>().ok())
        };
        let swapped = fs::read_to_string(folder.join("memory.swap.current")).ok();
        let swapped = swapped.and_then(|text| text.trim().parse::<u64>().ok());
        [number("anon"), number("shmem"), swapped]
            .into_iter()
            .flatten()
            .sum()
    };
    let all = units(place).into_iter();
    all.map(|(unit, folder)| (unit, of(&folder))).collect()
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
    fn what_is_compressed_still_belongs_to_an_app() {
        let folder = tempfile::tempdir().unwrap();
        let group = folder.path().join("app-doma-firefox-41.scope");
        fs::create_dir_all(&group).unwrap();
        let stat = "anon 300\nfile 5000\nkernel 7\nshmem 20\nanon_thp 9\n";
        fs::write(group.join("memory.stat"), stat).unwrap();
        fs::write(group.join("memory.swap.current"), "1000\n").unwrap();
        let firefox = "app-doma-firefox-41.scope";
        assert_eq!(held(folder.path()), [(firefox.to_owned(), 1320)]);

        for (idle, low) in [("0\n", false), ("1\n", true)] {
            fs::write(group.join("cpu.idle"), idle).unwrap();
            assert_eq!(is_low(folder.path(), firefox), Some(low));
        }
        assert_eq!(is_low(folder.path(), "app-doma-gone-1.scope"), None);
        assert_eq!(low_ones(folder.path()), [firefox]);

        // Somebody wants this one to be slow, and that one fast.
        for (name, idle, weight, usual) in [
            ("syncthing.service", "1\n", "1\n", false),
            ("game.service", "0\n", "500\n", false),
            ("app-doma-calm-1.scope", "0\n", "100\n", true),
        ] {
            let group = folder.path().join(name);
            fs::create_dir_all(&group).unwrap();
            fs::write(group.join("cpu.idle"), idle).unwrap();
            fs::write(group.join("cpu.weight"), weight).unwrap();
            assert_eq!(is_usual(folder.path(), name), usual, "{name}");
        }
        assert_eq!(low_ones(folder.path()), [firefox]);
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
