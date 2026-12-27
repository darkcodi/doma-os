//! The apps of a lightweight image on its live desktop.
//!
//! The live desktop starts without them. Once step 2 has downloaded and built everything for the installation, the same
//! copy serves the preview (docs/INSTALLER.md, "Making an image"). It is in the free space of the drive, and only links to
//! it go into the live system, so it takes no memory.

use crate::danger;
use crate::error::{Error, Result, at};
use crate::job::Job;
use crate::places::Places;
use crate::programs::Call;
use std::path::Path;

/// Everybody can pass through here, unlike the installer's own folder.
const MORE: &str = "run/doma-more";
/// Every session looks for programs and apps in both (NixOS, `environment.profiles`). In a live system, nothing is at the first
/// place. At the second, each person has a set of apps. In a lightweight image, that one only has their names (`nix/iso`).
const PROFILE: &str = "nix/var/nix/profiles/default";
const PEOPLE: &str = "etc/profiles/per-user";
/// The set of apps that a system brings along (`nix/modules/apps.nix`).
const SET: &str = "doma/apps";
/// The store can only be read, except by whoever sees it in a way of their own, as Nix does.
const LINK: &str = r#"mount -o remount,rw,bind "$2" || exit
for path in "$1"/*; do
  link="$2/${path##*/}"
  [ -e "$link" ] || [ -L "$link" ] || ln -s "$path" "$link"
done"#;

/// Shows the apps of `system`, which is in the store below `room`.
pub(crate) fn show(places: &Places, room: &Path, system: &str, job: &Job) -> Result<()> {
    let more = places.live.join(MORE);
    std::fs::create_dir_all(&more).map_err(at(&more))?;
    danger::show_room(places, room, &more, job)?;
    Call::new("unshare")
        .args(["--mount", "sh", "-c", LINK, "sh"])
        .arg(&more)
        .arg(places.live.join("nix/store"))
        .run(places, job, "show the downloaded apps")?;

    // Apps that need a part of the system are in the system itself, and all others in its set.
    let system = Path::new(system);
    link(&places.live.join(PROFILE), &system.join("sw"))?;
    let people = places.live.join(PEOPLE);
    let entries = std::fs::read_dir(&people).map_err(at(&people))?;
    for set in entries.flatten().map(|entry| entry.path()) {
        if set.join("doma/apps.json").exists() {
            link(&set, &system.join(SET))?;
        }
    }
    Ok(())
}

/// Makes a link, or lets it lead somewhere else, in one step. Whoever looks for apps never finds none.
fn link(link: &Path, to: &Path) -> Result<()> {
    let folder = link
        .parent()
        .ok_or_else(|| Error::other("There is no place for the apps."))?;
    std::fs::create_dir_all(folder).map_err(at(folder))?;
    let new = folder.join(".doma-new");
    let _ = std::fs::remove_file(&new);
    std::os::unix::fs::symlink(to, &new).map_err(at(&new))?;
    std::fs::rename(&new, link).map_err(at(link))
}
