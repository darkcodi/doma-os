//! Symbolic links that an app makes in the owner's folders. The owner's own programs follow them, so they may lead only to what the
//! app may read anyway: a link `notes.txt` to `~/.ssh/config` would let somebody else do what the app can't.

use crate::disk;
use crate::fs::{Answers, Fs};
use crate::nodes::{Place, Side};
use doma_permissions::Verdict;
use rustix::io::Errno;
use std::ffi::OsStr;
use std::path::{Component, Path};

/// What belongs to the system and nobody can change.
const FIXED: [&str; 3] = ["/nix/store", "/usr", "/bin"];

/// How many folders up a link begins.
pub fn steps_up(target: &OsStr) -> usize {
    let parts = Path::new(target).components();
    parts.filter(|part| *part == Component::ParentDir).count()
}

/// Whether a link in this folder of the owner leads only to what the app may read.
pub fn stays_inside(fs: &Fs, answers: &Answers, folder: &Place, target: &OsStr) -> bool {
    follows(fs, answers, folder, target, 0)
}

fn follows(fs: &Fs, answers: &Answers, folder: &Place, target: &OsStr, links: usize) -> bool {
    /// As many as Linux goes over.
    const MOST: usize = 40;
    let target = Path::new(target);
    let mut place = match target.is_absolute() {
        true => {
            if target.components().any(|part| part == Component::ParentDir) {
                return false;
            }
            if FIXED.iter().any(|fixed| target.starts_with(fixed)) {
                return true;
            }
            match fs.place_of(target) {
                Some(place) => place,
                None => return false,
            }
        }
        false => {
            let mut rel = folder.rel.clone();
            let mut down = false;
            for part in target.components() {
                match part {
                    Component::CurDir => {}
                    // Behind a name, `..` may be somewhere else: that name can be a link itself.
                    Component::ParentDir if !down && rel.pop() => {}
                    Component::Normal(name) => {
                        down = true;
                        rel.push(name);
                    }
                    _ => return false,
                }
            }
            Place {
                rel,
                ..folder.clone()
            }
        }
    };
    place.side = Side::Owner;
    if place.rel.as_os_str().is_empty() || fs.closed(&place) {
        return false;
    }
    let stat = match fs.stat(&place) {
        Ok(stat) => Some(stat),
        Err(Errno::NOENT) => None,
        // A link on the way. Nobody knows where the owner or somebody else lets it lead tomorrow.
        Err(_) => return false,
    };
    // Emacs says with such a link who has a file open. It leads nowhere.
    if stat.is_none() && place.parent().as_ref() == Some(folder) {
        return true;
    }
    // The owner has links, too, and those lead anywhere.
    if stat.as_ref().is_some_and(disk::Stat::is_link) {
        let next = fs.link(&place).ok().zip(place.parent());
        return links < MOST
            && next
                .is_some_and(|(target, folder)| follows(fs, answers, &folder, &target, links + 1));
    }
    let is_folder = stat.as_ref().is_some_and(disk::Stat::is_folder);
    fs.look(answers, &place, is_folder, false) == Verdict::Yes
        || stat.is_some_and(|stat| fs.has_made(answers, &place, &stat.id).is_some())
}
