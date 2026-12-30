//! Starting and stopping a service of the system, for Services (`apps/services`).
//!
//! Only by its name, which has to be that of a service that systemd has. Nothing else about systemd can be asked here.

use crate::error::{Error, Kind, Result};
use crate::places::Places;
use doma_units::act::{Act, Refusal};
use doma_units::table;
use std::path::{Path, PathBuf};

/// The one program that may ask: it is the one that asks the owner first.
pub const ASKS_FIRST: &str = "doma-profile-service";
/// This program serves the request, so it can't wait for its own end.
const OWN: &str = "doma-activation-helper";
const GUARD: &str = "doma-guard-service";

/// Root may, and otherwise only the profile service of this Doma. `user` and `process` are what the bus knows about the caller, who
/// can't choose them.
pub fn may_ask(places: &Places, user: Option<u32>, process: Option<u32>) -> Result<()> {
    if user == Some(0) {
        return Ok(());
    }
    let program = process.and_then(program_of);
    match program.is_some_and(|program| is_ours(places, &program)) {
        true => Ok(()),
        false => Err(Error::denied(
            "Only Doma's profile service can ask for this, because it asks you first. Programs from outside go through it.",
        )),
    }
}

fn program_of(process: u32) -> Option<PathBuf> {
    // Holding on to the process makes sure that its number can't belong to another one by the time it is looked up.
    let id = rustix::process::Pid::from_raw(i32::try_from(process).ok()?)?;
    let _held = rustix::process::pidfd_open(id, rustix::process::PidfdFlags::empty()).ok()?;
    std::fs::read_link(format!("/proc/{process}/exe")).ok()
}

/// Whether this is the profile service of the running system, of the one that the computer started with, or of another version that is
/// still there: after an update, the older one runs until somebody signs in again. All of them belong to root.
fn is_ours(places: &Places, program: &Path) -> bool {
    let versions = std::fs::read_dir(&places.profiles).into_iter().flatten();
    let versions = versions
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("system-"))
        .map(|entry| entry.path());
    let mut systems = [places.running.clone(), places.booted.clone()]
        .into_iter()
        .chain(versions);
    systems.any(|system| {
        let ours = system.join("sw/bin").join(ASKS_FIRST).canonicalize();
        ours.is_ok_and(|ours| {
            // Nix can put a small starter in front of a program.
            let inner = ours.with_file_name(format!(".{ASKS_FIRST}-wrapped"));
            program == ours || program == inner
        })
    })
}

/// Does it, and returns once systemd is done.
pub async fn act(bus: &zbus::Connection, name: &str, act: &str) -> Result<()> {
    let Some(act) = Act::parse(act) else {
        return Err(Error::refused(
            "A service can be started, stopped or restarted.",
        ));
    };
    if name == OWN && act != Act::Start {
        return Err(Error::refused("This one ends by itself in a moment."));
    }
    if name == GUARD && act != Act::Start {
        // Whoever could stop it for a moment could do things meanwhile that need a click.
        return Err(Error::refused(
            "This one asks you before a program becomes root. Your profile can turn that off: ask-for-root = false, under [security].",
        ));
    }
    if act != Act::Stop && !table::can_be_started(name, false) {
        return Err(Error::refused(format!(
            "Nobody starts {name} by hand. The system does that itself when it is time."
        )));
    }
    doma_units::act::act(bus, name, act)
        .await
        .map_err(|refusal| {
            let kind = match refusal {
                Refusal::NotFound(_) => Kind::NotFound,
                Refusal::Refused(_) => Kind::Refused,
                Refusal::Failed(_) => Kind::Failed,
            };
            Error::new(kind, refusal.text())
        })?;
    tracing::info!("{} {name}, as the owner wanted", act.word());
    Ok(())
}
