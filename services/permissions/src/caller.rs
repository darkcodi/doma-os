//! Which program of Doma a caller is. An isolated app can't reach this service at all, because its bus has a filter. This is for all
//! other programs: they may look, and not change anything.
//!
//! The profile service knows its callers in the same way (`services/profile-service/src/caller.rs`).

use crate::places::Places;
use std::path::{Path, PathBuf};
use zbus::names::UniqueName;

/// Runs an app. It may start one, and ask for it.
pub const ROOM: &str = "doma-room";
/// Shows file dialogs and the like. It asks for the app that has called it.
pub const PORTAL: &str = "doma-portal";
/// Any program can run it, so it speaks for whoever did.
const COMMAND: &str = "doma";

/// The program behind a name on the bus, such as `doma-settings`. `None` if it isn't one of this Doma.
pub async fn program(
    bus: &zbus::Connection,
    places: &Places,
    name: &UniqueName<'_>,
) -> Option<String> {
    let known = zbus::fdo::DBusProxy::new(bus).await.ok()?;
    let known = known
        .get_connection_credentials(name.to_owned().into())
        .await
        .ok()?;
    let pid = known.process_id()?;
    // Holding on to the process makes sure that its number can't belong to another one by the time it is looked up.
    let held = rustix::process::Pid::from_raw(i32::try_from(pid).ok()?).and_then(|pid| {
        rustix::process::pidfd_open(pid, rustix::process::PidfdFlags::empty()).ok()
    })?;
    let path = std::fs::read_link(format!("/proc/{pid}/exe")).ok()?;
    drop(held);
    if let Some(name) = ours(&places.programs, &path) {
        return Some(name);
    }
    // After an update in the middle of a session, this may be the service from before, and the windows are new.
    let session = doma_bus::SessionProxy::builder(bus)
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .await
        .ok()?;
    let build = PathBuf::from(session.build().await.ok()?);
    build
        .is_absolute()
        .then(|| ours(&build.join("bin"), &path))
        .flatten()
}

/// Whether the owner changes answers in it: Control Panel, and the tab **Apps** of a folder. No other program of Doma has a reason to, and
/// some of them do what others tell them.
pub fn is_window(program: &str) -> bool {
    ["doma-settings", "doma-explorer"].contains(&program)
}

/// The name of a program if it is one of those in `programs`, which can also have links to them. A program that runs is known by where
/// it really is.
fn ours(programs: &Path, program: &Path) -> Option<String> {
    let name = program.file_name()?.to_str()?;
    // Nix can put a small starter in front of a program, which then is `.doma-explorer-wrapped`.
    let inner = name
        .strip_prefix('.')
        .and_then(|name| name.strip_suffix("-wrapped"));
    let name = inner.unwrap_or(name);
    if name == COMMAND || !name.starts_with("doma-") {
        return None;
    }
    let linked = programs.join(name).canonicalize().ok();
    let is_ours = program.parent() == Some(programs)
        || linked.is_some_and(|linked| linked.parent() == program.parent());
    is_ours.then(|| name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_programs_of_this_build_are_known() {
        let ours = |path: &str| ours(Path::new("/nix/store/x-doma/bin"), Path::new(path));
        let settings = Some("doma-settings".to_owned());
        assert_eq!(ours("/nix/store/x-doma/bin/doma-settings"), settings);
        assert_eq!(
            ours("/nix/store/x-doma/bin/.doma-settings-wrapped"),
            settings
        );
        for other in [
            "/nix/store/x-doma/bin/doma",
            "/nix/store/y-doma/bin/doma-settings",
            "/nix/store/x-doma/bin/sub/doma-settings",
            "/nix/store/x-doma/bin/settings",
            "/usr/bin/bash",
        ] {
            assert_eq!(ours(other), None, "{other}");
        }
    }

    #[test]
    fn a_link_in_the_build_leads_to_a_program() {
        let folder = tempfile::tempdir().unwrap();
        let store = folder.path().canonicalize().unwrap();
        for bin in ["doma/bin", "room/bin", "other/bin"] {
            std::fs::create_dir_all(store.join(bin)).unwrap();
        }
        for program in ["room/bin/doma-room", "other/bin/doma-room"] {
            std::fs::write(store.join(program), "").unwrap();
        }
        let link = store.join("doma/bin/doma-room");
        std::os::unix::fs::symlink(store.join("room/bin/doma-room"), link).unwrap();
        let ours = |path: &str| ours(&store.join("doma/bin"), &store.join(path));
        assert_eq!(ours("room/bin/doma-room").as_deref(), Some(ROOM));
        assert_eq!(ours("other/bin/doma-room"), None);
    }
}
