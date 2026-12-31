//! Tells Firefox where the messenger of Doma Keys is (`services/keys-firefox`).
//!
//! An add-on can only start a program that a small file names, and Firefox looks for that in the home folder. There is no folder for all
//! users that every Firefox reads: the one from nixpkgs has its own in the Nix store. So this is one link, to a file in `/etc` that belongs to
//! root.

use rustix::fs::{
    AtFlags, FileType, Mode, OFlags, mkdirat, open, openat, readlinkat, statat, symlinkat,
};
use rustix::io::Errno;
use std::os::fd::OwnedFd;
use std::path::Path;

/// Firefox reads it there, also if the profiles are in `~/.config/mozilla`.
const FOLDERS: [&str; 2] = [".mozilla", "native-messaging-hosts"];
/// The name that the add-on asks for.
const NAME: &str = "os.doma.keys.json";

/// What has happened, for the log.
#[derive(Debug, PartialEq, Eq)]
pub enum Linked {
    New,
    WasThere,
    /// The owner has something of their own there.
    IsTheirs,
}

/// Links `to` in this home folder. In that of a room, no link on the way is followed, because the app in there can have made it: it could
/// lead to anything of the owner's.
pub fn link(home: &Path, is_room: bool, to: &Path) -> Result<Linked, Errno> {
    let how = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
    let inside = if is_room { how | OFlags::NOFOLLOW } else { how };
    let mut folder: OwnedFd = open(home, how, Mode::empty())?;
    for name in FOLDERS {
        match mkdirat(&folder, name, Mode::RWXU) {
            Ok(()) | Err(Errno::EXIST) => {}
            Err(why) => return Err(why),
        }
        folder = openat(&folder, name, inside, Mode::empty())?;
    }
    // This never replaces anything.
    match symlinkat(to, &folder, NAME) {
        Ok(()) => Ok(Linked::New),
        Err(Errno::EXIST) => {
            let about = statat(&folder, NAME, AtFlags::SYMLINK_NOFOLLOW)?;
            let is_link = FileType::from_raw_mode(about.st_mode) == FileType::Symlink;
            let leads_there = is_link
                && readlinkat(&folder, NAME, Vec::new())
                    .is_ok_and(|found| found.as_bytes() == to.as_os_str().as_encoded_bytes());
            Ok(if leads_there {
                Linked::WasThere
            } else {
                Linked::IsTheirs
            })
        }
        Err(why) => Err(why),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;

    const FILE: &str = "/etc/firefox/doma/keys.json";
    const PLACE: &str = ".mozilla/native-messaging-hosts/os.doma.keys.json";

    #[test]
    fn it_links_once_and_replaces_nothing() {
        let home = tempfile::tempdir().unwrap();
        let link = |is_room| link(home.path(), is_room, Path::new(FILE)).unwrap();
        assert_eq!(link(false), Linked::New);
        assert_eq!(
            fs::read_link(home.path().join(PLACE)).unwrap(),
            Path::new(FILE)
        );
        assert_eq!(
            (link(false), link(true)),
            (Linked::WasThere, Linked::WasThere)
        );
        fs::remove_file(home.path().join(PLACE)).unwrap();
        fs::write(home.path().join(PLACE), "mine").unwrap();
        assert_eq!(link(false), Linked::IsTheirs);
        assert_eq!(fs::read_to_string(home.path().join(PLACE)).unwrap(), "mine");
    }

    #[test]
    fn no_link_leads_it_out_of_a_room() {
        let (home, secret) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        symlink(secret.path(), home.path().join(".mozilla")).unwrap();
        assert!(link(home.path(), true, Path::new(FILE)).is_err());
        assert_eq!(fs::read_dir(secret.path()).unwrap().count(), 0);
        fs::remove_file(home.path().join(".mozilla")).unwrap();
        fs::create_dir(home.path().join(".mozilla")).unwrap();
        symlink(
            secret.path(),
            home.path().join(".mozilla/native-messaging-hosts"),
        )
        .unwrap();
        assert!(link(home.path(), true, Path::new(FILE)).is_err());
        assert_eq!(fs::read_dir(secret.path()).unwrap().count(), 0);
        // The owner may keep it wherever they like.
        assert_eq!(link(home.path(), false, Path::new(FILE)), Ok(Linked::New));
    }
}
