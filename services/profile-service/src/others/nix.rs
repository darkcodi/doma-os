//! Nix, for the apps and the looks for updates (docs/ARCHITECTURE.md, "The app layer").

use crate::places::Places;
use crate::{Failure, Result};
use doma_activation_helper::nix::Nix;
use doma_activation_helper::places::{Places as NixPlaces, Units};
use std::path::{Path, PathBuf};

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
