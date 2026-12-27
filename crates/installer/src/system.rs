//! Has Nix work out and build the system for this computer, and copies it to the new disk.
//!
//! Most of it is on the drive. A few small parts depend on the computer and are built here, with tools that are on the
//! drive as well (docs/DECISIONS.md, "Building on the spot, offline"). All of that happens before the disk is erased.

use crate::error::{Error, Result, at};
use crate::folder::copy_all;
use crate::job::Job;
use crate::places::Places;
use crate::programs::Call;
use crate::words::package;
use doma_activation_helper::flake::{Apps, Flake, Machine, SYSTEM};
use doma_snapshot::Snapshot;
use serde::Deserialize;
use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Where the parts of a system come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Supply {
    /// Everything is on the drive.
    Drive,
    /// The rest was downloaded to this folder, in the free space of the drive.
    Downloaded(PathBuf),
    /// Anything that is missing comes from the network. It is kept in the free space of the drive, if there is some.
    Network(Option<PathBuf>),
}

/// The live system's own store. `trusted`, because it is the one that we are running from.
const LIVE: &str = "auto?trusted=1";

impl Supply {
    /// The store that the system is put together in.
    fn store(&self) -> Option<String> {
        self.room()
            .map(|room| format!("local?root={}", room.join("store").display()))
    }

    fn room(&self) -> Option<&Path> {
        match self {
            Supply::Drive | Supply::Network(None) => None,
            Supply::Downloaded(room) | Supply::Network(Some(room)) => Some(room),
        }
    }

    fn build(&self) -> Vec<String> {
        let mut arguments = Vec::new();
        if let Some(store) = self.store() {
            arguments.extend([
                "--eval-store".into(),
                "auto".into(),
                "--store".into(),
                store,
                // Small parts say that building them is faster than asking a cache. In an empty store, that would take the
                // tools for all of them.
                "--option".into(),
                "always-allow-substitutes".into(),
                "true".into(),
            ]);
        }
        match self {
            // Nobody waits for a network that isn't there.
            Supply::Drive => arguments.push("--offline".into()),
            Supply::Downloaded(room) => {
                // The hash of every file in there was compared with the list on the drive.
                let cache = format!("file://{}?trusted=1", room.join("cache").display());
                arguments.extend([
                    "--option".into(),
                    "substituters".into(),
                    format!("{LIVE} {cache}"),
                ]);
            }
            Supply::Network(room) => {
                if let Some(room) = room {
                    let mut from = LIVE.to_owned();
                    // From when the owner looked at the desktop on the drive before. Only a complete one has this file.
                    let cache = room.join("cache");
                    if cache.join("nix-cache-info").is_file() {
                        from = format!("{from} file://{}?trusted=1", cache.display());
                    }
                    arguments.extend(["--option".into(), "extra-substituters".into(), from]);
                }
            }
        }
        arguments
    }

    /// `nixos-install` adds the live system's store by itself.
    fn install(&self) -> Vec<String> {
        let from = self
            .store()
            .map(|store| format!("{store}&trusted=1"))
            .unwrap_or_default();
        vec!["--option".into(), "substituters".into(), from]
    }
}

/// Writes the folder that Nix evaluates, and has it build the system. Returns its path in the store.
///
/// `passwords` is what [`doma_secrets::Secrets::for_agenix`] has written. The folder for Nix has it as `secrets/`.
pub(crate) fn build(
    places: &Places,
    snapshot: &Snapshot,
    machine: &Machine,
    passwords: Option<&Path>,
    supply: &Supply,
    job: &Job,
) -> Result<String> {
    job.say("Working out the system");
    let folder = places.work.join("flake");
    if folder.exists() {
        std::fs::remove_dir_all(&folder).map_err(at(&folder))?;
    }
    // The new computer has nothing yet, so the system brings its apps along.
    let flake = Flake::write(&snapshot.folder, Some(machine), Apps::Inside, &folder)?;
    if let Some(passwords) = passwords {
        let inside = folder.join("secrets");
        copy_all(passwords, &inside, |_| true)?;
        // The same content is the same folder for Nix, whenever it was written.
        for entry in walkdir::WalkDir::new(&inside).contents_first(true) {
            let entry = entry.map_err(|error| Error::other(error.to_string()))?;
            settle(entry.path())?;
        }
        settle(&folder)?;
    }
    if let Some(source) = flake.source() {
        nix(&["store", "add", "--name", "source"]).arg(source).run(
            places,
            job,
            "prepare the Doma build",
        )?;
    }
    let mut trusted: Vec<String> = Vec::new();
    if supply.store().is_some() {
        let key = sign_live(places, job)?;
        trusted = vec!["--option".into(), "extra-trusted-public-keys".into(), key];
    }
    let failed = |error: Error| {
        if error.is_cancelled() {
            return error;
        }
        let (message, fix) = match supply {
            _ if error.details.contains("No space left on device") => (
                "There isn't enough room to put this desktop together.",
                "Write the image to a larger drive.",
            ),
            Supply::Network(_) => (
                "This desktop couldn't be built.",
                "Look at the details, or choose an earlier version.",
            ),
            _ => (
                "Something that this desktop needs isn't on the drive.",
                "Make a new image, or connect to a network and use your repository.",
            ),
        };
        Error {
            message: message.into(),
            ..error
        }
        .with_fix(fix)
    };
    let finished = nix(&["build", "--json", "--no-link"])
        .args([
            "--print-build-logs",
            "--no-accept-flake-config",
            "--no-update-lock-file",
            "--no-write-lock-file",
        ])
        .args(["--option", "flake-registry", ""])
        .args(supply.build())
        .args(trusted)
        .arg(format!("{}#{SYSTEM}", address(flake.folder())?))
        .follow(places, job, "build the system", |line| {
            if let Some(text) = progress(line) {
                job.say(text);
            }
        })
        .map_err(failed)?;

    #[derive(Deserialize)]
    struct Built {
        outputs: HashMap<String, String>,
    }
    let odd = || Error::other("Nix didn't say what it has built.");
    let built: Vec<Built> = serde_json::from_slice(&finished.answer).map_err(|_| odd())?;
    let [built] = &built[..] else {
        return Err(odd());
    };
    // Some versions of Nix leave out the store's folder.
    let out = built.outputs.get("out").ok_or_else(odd)?;
    let name = out.strip_prefix("/nix/store/").unwrap_or(out);
    if package(name).is_none() || name.contains('/') || name.starts_with('-') {
        return Err(odd());
    }
    Ok(format!("/nix/store/{name}"))
}

/// Signs what the live system has, with a key that nobody else ever gets, and returns the public part.
///
/// Nix copies sources from there into the store on the drive, and takes nothing without a signature. Switching that check off
/// would switch it off for the network, too.
fn sign_live(places: &Places, job: &Job) -> Result<String> {
    let (secret, public) = (
        places.work.join("live-key"),
        places.work.join("live-key.pub"),
    );
    if !public.exists() {
        let _ = std::fs::remove_file(&secret);
        let doing = "prepare the drive's packages";
        Call::new("nix-store")
            .args(["--generate-binary-cache-key", "doma-live"])
            .arg(&secret)
            .arg(&public)
            .run(places, job, doing)?;
        let signed = nix(&["store", "sign", "--all"])
            .arg("--key-file")
            .arg(&secret)
            .run(places, job, doing);
        if let Err(error) = signed {
            let _ = std::fs::remove_file(&public);
            return Err(error);
        }
    }
    let key = std::fs::read_to_string(&public).map_err(at(&public))?;
    Ok(key.trim().to_owned())
}

/// The time that [`Flake::write`] gives to everything.
fn settle(path: &Path) -> Result<()> {
    let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1);
    std::fs::File::open(path)
        .and_then(|file| file.set_modified(time))
        .map_err(at(path))
}

/// Copies a system that was built to the disk at [`Places::target`], and writes the boot menu.
pub(crate) fn install(places: &Places, system: &str, supply: &Supply, job: &Job) -> Result<()> {
    job.at("Copying the system", Some(0));
    let mut list = nix(&["path-info", "--recursive"]);
    if let Some(store) = supply.store() {
        list = list.args(["--store", &store]);
    }
    let all = list
        .arg(system)
        .run(places, job, "read the system")?
        .text()
        .lines()
        .count()
        .max(1);
    let copied = Cell::new(0);
    Call::new("nixos-install")
        .arg("--root")
        .arg(&places.target)
        .args([
            "--system",
            system,
            "--no-root-password",
            "--no-channel-copy",
        ])
        .args(supply.install())
        .follow(places, job, "copy the system to the disk", |line| {
            if let Some(name) = quoted(line, "copying path ") {
                copied.set(copied.get() + 1);
                let percent = (copied.get().min(all) * 100 / all) as u8;
                job.at(
                    format!("Copying {}", package(name).unwrap_or("the system")),
                    Some(percent),
                );
            } else if line.starts_with("installing the boot loader") {
                job.at("Writing the boot menu", Some(100));
            } else if !line.trim_start().starts_with("/nix/store/") {
                // For the journal. A boot menu that only half works doesn't stop an installation, and nobody would know why.
                eprintln!("nixos-install: {line}");
            }
        })?;
    Ok(())
}

fn nix(command: &[&str]) -> Call {
    Call::new("nix")
        .args(command)
        .args(["--extra-experimental-features", "nix-command flakes"])
}

/// `path:` and the folder. It is the installer's own, so nothing in it needs to be escaped.
fn address(folder: &Path) -> Result<String> {
    let plain = |text: &&str| {
        text.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/-._".contains(&b))
    };
    let text = folder
        .to_str()
        .filter(plain)
        .ok_or_else(|| Error::other(format!("Nix can't use the folder {}.", folder.display())))?;
    Ok(format!("path:{text}"))
}

/// What Nix is doing, in words.
fn progress(line: &str) -> Option<String> {
    if let Some(name) = quoted(line, "building ") {
        return Some(format!("Building {}", package(name)?));
    }
    Some(format!(
        "Getting {}",
        package(quoted(line, "copying path ")?)?
    ))
}

/// The path in `building '/nix/store/…'...`
fn quoted<'a>(line: &'a str, start: &str) -> Option<&'a str> {
    line.strip_prefix(start)?
        .strip_prefix('\'')?
        .split('\'')
        .next()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_offline_drive_never_asks_the_network() {
        assert_eq!(Supply::Drive.build(), ["--offline"]);
        assert_eq!(Supply::Drive.install(), ["--option", "substituters", ""]);
        let downloaded = Supply::Downloaded("/r".into());
        assert_eq!(
            downloaded.build(),
            [
                "--eval-store",
                "auto",
                "--store",
                "local?root=/r/store",
                "--option",
                "always-allow-substitutes",
                "true",
                "--option",
                "substituters",
                "auto?trusted=1 file:///r/cache?trusted=1"
            ]
        );
        assert_eq!(downloaded.install()[2], "local?root=/r/store&trusted=1");
        assert!(Supply::Network(None).build().is_empty());
    }

    #[test]
    fn nix_is_followed_in_plain_words() {
        let path = format!("/nix/store/{}-blender-5.2.3", "a".repeat(32));
        assert_eq!(
            progress(&format!("copying path '{path}' from 'auto'...")).as_deref(),
            Some("Getting blender-5.2.3")
        );
        assert_eq!(
            progress(&format!("building '{path}.drv'...")).as_deref(),
            Some("Building blender-5.2.3")
        );
        assert_eq!(progress("warning: something"), None);
        assert!(address(Path::new("/run/a b")).is_err());
    }
}
