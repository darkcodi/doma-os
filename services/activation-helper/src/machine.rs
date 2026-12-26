//! What a switch would do to the running computer, found out without doing it.
//!
//! This happens before the owner has approved anything. So nothing of the new system runs here, not even the program
//! it brings for switching: its files are read, and the program of the running system does the comparison.

use crate::error::{Error, Result};
use crate::places::Places;
use serde_json::{Map, Value};
use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

/// Why a system can't take over a running computer. It then waits for a restart, "so that you never run a mix of two"
/// (docs/ARCHITECTURE.md, "Going back and forth").
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    Kernel,
    /// The kernel's modules. The running kernel can only load the ones it was built with.
    Drivers,
    KernelOptions,
    /// A part that NixOS itself doesn't replace on a running computer, such as the message bus.
    Core(String),
}

impl Reason {
    /// For the bus. A core part has the name that NixOS gives it.
    fn name(&self) -> &str {
        match self {
            Reason::Kernel => "kernel",
            Reason::Drivers => "drivers",
            Reason::KernelOptions => "kernel-options",
            Reason::Core(name) => name,
        }
    }
}

/// The names of the reasons, as they travel over the bus.
pub fn names(reasons: &[Reason]) -> Vec<String> {
    let kernel = reasons.contains(&Reason::Kernel);
    reasons
        .iter()
        // Every kernel brings its own.
        .filter(|reason| !(kernel && **reason == Reason::Drivers))
        .map(|reason| reason.name().to_owned())
        .collect()
}

/// These parts in plain words, and whether that is more than one thing.
fn parts(names: &[String]) -> (String, bool) {
    let mut parts: Vec<(&str, bool)> = Vec::new();
    for name in names {
        let part = match name.as_str() {
            "kernel" => ("the kernel", false),
            "drivers" => ("the drivers", true),
            "kernel-options" => ("the kernel's options", true),
            "graphics" => ("the graphics drivers", true),
            "systemd" | INIT => ("systemd", false),
            "dbus-implementation" => ("the message bus", false),
            _ => ("a core part", false),
        };
        if !parts.contains(&part) {
            parts.push(part);
        }
    }
    match &parts[..] {
        [] => ("a core part".into(), false),
        [(one, many)] => ((*one).into(), *many),
        [first @ .., (last, _)] => {
            let first: Vec<&str> = first.iter().map(|(part, _)| *part).collect();
            (format!("{} and {last}", first.join(", ")), true)
        }
    }
}

/// How a part differs from the running one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Differs {
    /// In an update.
    New,
    /// In a version from History.
    Different,
}

/// Tells the owner before the click that a version needs a restart, and why. Without a name, nobody knows why.
pub fn needs_restart(names: &[String], differs: Differs) -> String {
    if names.is_empty() {
        return "It needs a restart.".into();
    }
    let (parts, many) = parts(names);
    let are = if many { "are" } else { "is" };
    let new = match differs {
        Differs::New => "new",
        Differs::Different => "different",
    };
    format!("It needs a restart, because {parts} {are} {new}.")
}

/// For whoever tries to switch to such a version at once.
pub fn refusal(reasons: &[Reason]) -> String {
    let (parts, _) = parts(&names(reasons));
    format!("This version changes {parts}, so it can only start with a restart.")
}

/// The first program that starts. NixOS has a file of its own for that.
const INIT: &str = "init";

/// Compares a system with what is running. An empty answer means that it can be switched to right away.
pub fn compare(places: &Places, system: &Path) -> Result<Vec<Reason>> {
    // The kernel and its modules are the ones the computer was started with, whatever was switched to since then.
    let booted = resolved(&places.booted)
        .or_else(|| resolved(&places.running))
        .ok_or_else(|| Error::failed("It isn't known which system is running."))?;
    let running = resolved(&places.running).unwrap_or_else(|| booted.clone());

    let mut reasons = Vec::new();
    for (name, reason) in [
        ("kernel", Reason::Kernel),
        ("kernel-modules", Reason::Drivers),
    ] {
        // Both are links into the store. The same target is the same content.
        if resolved(&booted.join(name)) != resolved(&system.join(name)) {
            reasons.push(reason);
        }
    }
    // The initrd isn't compared. It has done its work once the computer is up, and it changes with many small things.
    if text(&booted.join("kernel-params")) != text(&system.join("kernel-params")) {
        reasons.push(Reason::KernelOptions);
    }
    // NixOS refuses to switch when either of these changes.
    if text(&running.join("init-interface-version")) != text(&system.join("init-interface-version"))
    {
        reasons.push(Reason::Core(INIT.into()));
    }
    let now = inhibitors(&running)?;
    let then = inhibitors(system)?;
    for (name, value) in &now {
        if then.get(name).is_some_and(|other| other != value) {
            reasons.push(Reason::Core(name.clone()));
        }
    }
    Ok(reasons)
}

/// Core parts and their versions, as NixOS records them in each system.
fn inhibitors(system: &Path) -> Result<Map<String, Value>> {
    let place = system.join("switch-inhibitors");
    match text(&place) {
        None => Ok(Map::new()),
        Some(text) => serde_json::from_str(&text)
            .map_err(|error| Error::failed(format!("{}: {error}", place.display()))),
    }
}

/// Units that would restart if the computer switched to this system now, sorted by name. As NixOS reports them.
///
/// `None` if NixOS couldn't tell. A switch would most likely fail in the same way then.
pub async fn restarts(places: &Places, system: &Path) -> Option<Vec<String>> {
    match dry_run(places, system).await {
        Ok(messages) => Some(would_restart(&messages)),
        Err(error) => {
            tracing::warn!("What a switch would restart isn't known: {error}");
            None
        }
    }
}

async fn dry_run(places: &Places, system: &Path) -> Result<String> {
    // NixOS puts a wrapper around the program, which says which system to switch to. This calls the program inside.
    let inside = places.running.join("bin/.switch-to-configuration-wrapped");
    let program = resolved(&inside)
        .filter(|program| program.starts_with(&places.store))
        .ok_or_else(|| Error::failed(format!("{} is missing.", inside.display())))?;
    let systemd = resolved(&system.join("systemd"))
        .ok_or_else(|| Error::failed("The system has no systemd."))?;
    let mut command = Command::new(program);
    command
        .arg("dry-activate")
        .env_clear()
        .env("TOPLEVEL", system)
        .env("SYSTEMD", systemd)
        // Scripts of the new system would be looked for here, and run as root. There are none.
        .env("OUT", "/var/empty")
        .env("NIXOS_NO_CHECK", "1")
        .env("PRE_SWITCH_CHECK", "none")
        .env("INSTALL_BOOTLOADER", "none")
        .env("NIXOS_NO_SYNC", "1")
        .env("DISTRO_ID", "nixos")
        .current_dir("/")
        .stdin(Stdio::null())
        .kill_on_drop(true);
    if let Some(path) = std::env::var_os("PATH") {
        command.env("PATH", path);
    }
    let output = tokio::time::timeout(Duration::from_secs(120), command.output())
        .await
        .map_err(|_| Error::failed("NixOS gave no answer for two minutes."))?
        .map_err(|error| Error::io(&inside, error))?;
    let messages = String::from_utf8_lossy(&output.stderr).into_owned();
    if !output.status.success() {
        let last = messages.lines().last().unwrap_or_default();
        return Err(Error::failed(format!("{}: {last}", output.status)));
    }
    Ok(messages)
}

/// Reads the lines of a dry run. A unit restarts if NixOS says so, or if it is stopped before the change and started
/// after it, which is what happens to most services.
fn would_restart(messages: &str) -> Vec<String> {
    let units = |start: &str| -> BTreeSet<&str> {
        messages
            .lines()
            .filter_map(|line| line.strip_prefix(start))
            .flat_map(|units| units.split(", "))
            .map(str::trim)
            .filter(|unit| !unit.is_empty())
            .collect()
    };
    let stop = units("would stop the following units: ");
    let start = units("would start the following units: ");
    let restart = units("would restart the following units: ");
    let both = stop.intersection(&start).copied();
    let all: BTreeSet<&str> = restart.iter().copied().chain(both).collect();
    all.into_iter().map(str::to_owned).collect()
}

/// Where a link leads in the end.
pub fn resolved(path: &Path) -> Option<PathBuf> {
    std::fs::canonicalize(path).ok()
}

/// A small text file of a system, or `None` if there is none.
pub fn text(path: &Path) -> Option<String> {
    text_up_to(path, 1024 * 1024)
}

/// The same for a file of up to `most` bytes. Of a longer one, nothing is returned: half of it would be a lie.
pub(crate) fn text_up_to(path: &Path, most: u64) -> Option<String> {
    let mut text = String::new();
    let file = std::fs::File::open(path).ok()?;
    file.take(most + 1).read_to_string(&mut text).ok()?;
    if text.len() as u64 > most {
        tracing::warn!("{} is longer than {most} bytes.", path.display());
        return None;
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::places::tests::inside;
    use std::fs;
    use std::os::unix::fs::symlink;

    /// A computer that runs `old`, and a system `new` that is the same so far.
    fn computer(folder: &Path) -> Places {
        let places = inside(folder);
        fs::create_dir_all(folder.join("run")).unwrap();
        for part in ["kernel-a", "kernel-b", "modules-a", "modules-b"] {
            fs::create_dir_all(places.store.join(part)).unwrap();
        }
        for name in ["old", "new"] {
            let system = places.store.join(name);
            fs::create_dir_all(&system).unwrap();
            symlink(places.store.join("kernel-a"), system.join("kernel")).unwrap();
            symlink(
                places.store.join("modules-a"),
                system.join("kernel-modules"),
            )
            .unwrap();
            fs::write(system.join("kernel-params"), "quiet").unwrap();
            fs::write(system.join("init-interface-version"), "systemd 2").unwrap();
            fs::write(system.join("switch-inhibitors"), r#"{"dbus":"broker"}"#).unwrap();
        }
        symlink(places.store.join("old"), &places.running).unwrap();
        symlink(places.store.join("old"), &places.booted).unwrap();
        places
    }

    fn relink(link: &Path, target: &Path) {
        fs::remove_file(link).unwrap();
        symlink(target, link).unwrap();
    }

    #[test]
    fn apps_and_services_need_no_restart() {
        let folder = tempfile::tempdir().unwrap();
        let places = computer(folder.path());
        let new = places.store.join("new");
        fs::write(new.join("nixos-version"), "other").unwrap();
        assert_eq!(compare(&places, &new).unwrap(), []);
    }

    #[test]
    fn kernel_drivers_and_core_parts_need_one() {
        let folder = tempfile::tempdir().unwrap();
        let places = computer(folder.path());
        let new = places.store.join("new");
        relink(&new.join("kernel"), &places.store.join("kernel-b"));
        assert_eq!(compare(&places, &new).unwrap(), [Reason::Kernel]);
        relink(&new.join("kernel-modules"), &places.store.join("modules-b"));
        fs::write(new.join("kernel-params"), "quiet splash").unwrap();
        fs::write(new.join("init-interface-version"), "systemd 3").unwrap();
        // A part that is new or gone is no change of a running one.
        fs::write(
            new.join("switch-inhibitors"),
            r#"{"dbus":"daemon","other":"1"}"#,
        )
        .unwrap();
        let reasons = compare(&places, &new).unwrap();
        assert_eq!(
            refusal(&reasons),
            "This version changes the kernel, the kernel's options, systemd and a core part, so it can only start with \
             a restart."
        );
    }

    #[test]
    fn the_owner_learns_why() {
        let say = |names: &[&str], differs| {
            let names: Vec<String> = names.iter().map(|name| (*name).to_owned()).collect();
            needs_restart(&names, differs)
        };
        let both = names(&[Reason::Kernel, Reason::Drivers]);
        assert_eq!(
            needs_restart(&both, Differs::New),
            "It needs a restart, because the kernel is new."
        );
        assert_eq!(
            say(&["graphics"], Differs::New),
            "It needs a restart, because the graphics drivers are new."
        );
        assert_eq!(
            say(
                &["kernel", "graphics", "init", "systemd"],
                Differs::Different
            ),
            "It needs a restart, because the kernel, the graphics drivers and systemd are different."
        );
        // From a newer helper.
        assert_eq!(
            say(&["something"], Differs::New),
            "It needs a restart, because a core part is new."
        );
        assert_eq!(say(&[], Differs::New), "It needs a restart.");
    }

    #[test]
    fn the_kernel_that_runs_is_the_one_the_computer_started_with() {
        let folder = tempfile::tempdir().unwrap();
        let places = computer(folder.path());
        // Someone has forced a switch to a system with another kernel. The old kernel still runs.
        let new = places.store.join("new");
        relink(&new.join("kernel"), &places.store.join("kernel-b"));
        relink(&places.running, &new);
        assert_eq!(compare(&places, &new).unwrap(), [Reason::Kernel]);
        assert_eq!(compare(&places, &places.store.join("old")).unwrap(), []);
    }

    #[test]
    fn a_system_without_a_kernel_isnt_the_same() {
        let folder = tempfile::tempdir().unwrap();
        let places = computer(folder.path());
        let new = places.store.join("new");
        fs::remove_file(new.join("kernel")).unwrap();
        assert_eq!(compare(&places, &new).unwrap(), [Reason::Kernel]);
        fs::remove_file(&places.booted).unwrap();
        fs::remove_file(&places.running).unwrap();
        assert!(compare(&places, &new).is_err());
    }

    #[test]
    fn restarts_as_nixos_reports_them() {
        let messages = "would stop the following units: accounts-daemon.service, cups.service, old.service\n\
                        would NOT stop the following changed units: systemd-journald.service\n\
                        would activate the configuration...\n\
                        would restart systemd\n\
                        would reload the following units: dbus-broker.service\n\
                        would restart the following units: nix-daemon.service, polkit.service\n\
                        would start the following units: accounts-daemon.service, cups.service, new.service\n";
        assert_eq!(
            would_restart(messages),
            [
                "accounts-daemon.service",
                "cups.service",
                "nix-daemon.service",
                "polkit.service"
            ]
        );
        assert!(would_restart("would activate the configuration...\n").is_empty());
        assert!(would_restart("").is_empty());
    }
}
