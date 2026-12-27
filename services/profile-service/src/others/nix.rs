//! Building what somebody else's desktop needs, with Nix (docs/ARCHITECTURE.md, "One resolver, one snapshot").

use crate::jobs::Handle;
use crate::places::Places;
use crate::{Failure, Result};
use doma_activation_helper::flake::{Apps, Flake, Machine};
use doma_activation_helper::nix::{Nix, Plan};
use doma_activation_helper::places::{Places as NixPlaces, Units};
use doma_snapshot::Snapshot;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

/// The folder that holds a program: the one a variable names, that of the running system, or the first along `PATH`.
fn folder_of(places: &Places, program: &str, variable: Option<&str>) -> Option<PathBuf> {
    let named = variable.and_then(std::env::var_os).map(PathBuf::from);
    if let Some(named) = named.filter(|named| named.is_absolute()) {
        return named.parent().map(Path::to_owned);
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    let folders = [places.system.join("sw/bin")]
        .into_iter()
        .chain(std::env::split_paths(&path));
    folders
        .into_iter()
        .find(|folder| folder.join(program).is_file())
}

/// The folder of `systemd-run`, if the owner has a service manager. On a virtual screen, there is none that belongs to it.
fn service_manager(places: &Places) -> Option<PathBuf> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from)?;
    let managed =
        std::env::var_os("DOMA_SCREEN").is_none() && runtime.join("systemd/private").exists();
    folder_of(places, "systemd-run", None).filter(|_| managed)
}

/// A command for an app. It counts as an app of the session and not as a part of this service.
pub fn in_a_scope(places: &Places, program: &Path) -> tokio::process::Command {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    let Some(systemd) = service_manager(places) else {
        return tokio::process::Command::new(program);
    };
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    let mut command = tokio::process::Command::new(systemd.join("systemd-run"));
    command
        .args([
            "--user",
            "--scope",
            "--quiet",
            "--collect",
            "--slice=app.slice",
        ])
        .arg(format!(
            "--unit=app-doma-try-{}-{number}.scope",
            std::process::id()
        ))
        .arg("--")
        .arg(program);
    command
}

/// Where an app finds the desktop. This service starts before the compositor does, so its own variables may not say.
pub fn session_environment(places: &Places) -> Vec<(String, String)> {
    let wanted = [
        "WAYLAND_DISPLAY",
        "DISPLAY",
        "XDG_CURRENT_DESKTOP",
        "XDG_SESSION_TYPE",
    ];
    let asked = service_manager(places).and_then(|systemd| {
        let mut command = std::process::Command::new(systemd.join("systemctl"));
        command.args(["--user", "show-environment"]).output().ok()
    });
    let said = asked.map(|asked| String::from_utf8_lossy(&asked.stdout).into_owned());
    let mut found: Vec<(String, String)> = said
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.split_once('='))
        .filter(|(name, value)| wanted.contains(name) && !value.starts_with("$'"))
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
    let named = found.iter().any(|(name, _)| name == "WAYLAND_DISPLAY");
    if !named && std::env::var_os("WAYLAND_DISPLAY").is_none() {
        found.push(("WAYLAND_DISPLAY".into(), "wayland-doma-0".into()));
    }
    found
}

/// In a preview, for instance.
pub fn not_here() -> Failure {
    Failure::unavailable("Doma can't build anything on this computer, because Nix isn't there.")
}

/// Nix, as a program in the owner's session runs it.
pub fn nix(places: &Places) -> Result<Nix> {
    let nix = folder_of(places, "nix", Some("DOMA_NIX"));
    let nix = nix.ok_or_else(not_here)?;
    let systemd = service_manager(places);
    let defaults = NixPlaces::default();
    Ok(Nix::new(NixPlaces {
        nix,
        units: match systemd {
            Some(_) => Units::User,
            None => Units::None,
        },
        systemd: systemd.unwrap_or(defaults.systemd.clone()),
        store: match std::env::var_os("DOMA_SCREEN").and(std::env::var_os("DOMA_STORE")) {
            Some(store) => store.into(),
            None => defaults.store.clone(),
        },
        ..defaults
    }))
}

/// Works out what a Doma build offers for a snapshot under the name `what`. The flake is only needed for that.
pub async fn work_out(
    places: &Places,
    nix: &Nix,
    snapshot: &Snapshot,
    machine: Option<&Machine>,
    what: &'static str,
    handle: &Handle,
) -> Result<Plan> {
    handle.say("Working out what it needs", None);
    std::fs::create_dir_all(&places.state).map_err(Failure::io(&places.state))?;
    let folder = tempfile::Builder::new()
        .prefix(".flake-")
        .tempdir_in(&places.state)
        .map_err(Failure::io(&places.state))?;
    let (from, to) = (snapshot.folder.clone(), folder.path().join("flake"));
    let machine = machine.cloned();
    // Nothing of this becomes the system of this computer. An image and a preview have to have their apps with them.
    let flake = tokio::task::spawn_blocking(move || {
        Flake::write(&from, machine.as_ref(), Apps::Inside, &to)
    });
    let flake = flake
        .await
        .map_err(|error| Failure::failed(error.to_string()))??;
    let plan = handle
        .unless_cancelled(async { Ok(nix.work_out(&flake, what).await?) })
        .await;
    // Read-only, so it doesn't go away by itself.
    let folder = folder.keep();
    let _ = tokio::task::spawn_blocking(move || clear(&folder)).await;
    plan
}

/// Builds what was worked out, or downloads it. As long as the link `keep_at` is there, Nix keeps the result.
pub async fn build(
    nix: &Nix,
    plan: &Plan,
    keep_at: Option<&Path>,
    handle: &Handle,
) -> Result<PathBuf> {
    let progress = handle.clone();
    let build = nix.build(plan, keep_at, |now| progress.say(now.text, now.percent));
    handle.unless_cancelled(async { Ok(build.await?) }).await
}

/// Removes a folder, also one with read-only folders in it.
pub fn clear(folder: &Path) {
    use std::os::unix::fs::PermissionsExt;
    for entry in walkdir::WalkDir::new(folder).into_iter().flatten() {
        if entry.file_type().is_dir() {
            let _ = std::fs::set_permissions(entry.path(), PermissionsExt::from_mode(0o700));
        }
    }
    if let Err(error) = std::fs::remove_dir_all(folder) {
        tracing::warn!("{}: {error}", folder.display());
    }
}
