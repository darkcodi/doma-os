//! Who asks, and where their home folder is. Never taken from the caller: only the system's own files count.

use crate::disk::{self, Mounts};
use crate::error::{Error, Result, Say};
use rustix::fd::{AsFd, OwnedFd};
use rustix::io::Errno;
use serde::Deserialize;

/// Somebody with a home folder on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    pub name: String,
    pub uid: u32,
    pub gid: u32,
    /// Without the first `/`, such as `home/amber`.
    pub home: String,
}

/// `/etc/doma/system.json`: whose computer this is. Written by the system's own build.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct System {
    pub owner: String,
    pub uid: u32,
}

/// Whose computer this is. `None` where nobody has said so, such as in a small test system.
pub fn system(root: &OwnedFd) -> Result<Option<System>> {
    let text = disk::read_whole(root, "etc/doma/system.json", 1 << 20)
        // On NixOS, files in /etc are links into the store.
        .or_else(|e| match e {
            Errno::LOOP => through_links(root, "etc/doma/system.json"),
            e => Err(e),
        })
        .or_say(|| "/etc/doma/system.json can't be read".into())?;
    let Some(text) = text else {
        return Ok(None);
    };
    serde_json::from_slice(&text).map(Some).map_err(|e| {
        Error::failed(format!(
            "/etc/doma/system.json isn't what Doma wrote: {e}. Build the system again."
        ))
    })
}

/// Reads a file of the system itself, which only root can change. The only place where a link is followed.
fn through_links(root: &OwnedFd, path: &str) -> rustix::io::Result<Option<Vec<u8>>> {
    use rustix::fs::{Mode, OFlags, ResolveFlags};
    use std::io::Read;
    let file = match rustix::fs::openat2(
        root,
        path,
        OFlags::RDONLY | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::IN_ROOT | ResolveFlags::NO_MAGICLINKS,
    ) {
        Ok(file) => file,
        Err(Errno::NOENT) => return Ok(None),
        Err(e) => return Err(e),
    };
    let mut text = Vec::new();
    std::fs::File::from(file)
        .take(1 << 20)
        .read_to_end(&mut text)
        .map_err(disk::errno)?;
    Ok(Some(text))
}

/// Everybody in the system's list of users who could have a home folder here.
pub fn all(root: &OwnedFd) -> Result<Vec<Person>> {
    let text = through_links(root, "etc/passwd")
        .or_say(|| "The list of users can't be read".into())?
        .unwrap_or_default();
    Ok(String::from_utf8_lossy(&text)
        .lines()
        .filter_map(read_line)
        .collect())
}

/// `amber:x:1000:100:Amber:/home/amber:/bin/bash`
fn read_line(line: &str) -> Option<Person> {
    let mut parts = line.split(':');
    let name = parts.next()?;
    let uid = parts.nth(1)?.parse().ok()?;
    let gid = parts.next()?.parse().ok()?;
    let home = parts.nth(1)?.strip_prefix('/')?.trim_end_matches('/');
    let plain = |text: &str| crate::path::is_plain(text.as_bytes());
    let person = Person {
        name: name.to_string(),
        uid,
        gid,
        home: home.to_string(),
    };
    (uid != 0 && plain(name) && !name.contains('/') && plain(home)).then_some(person)
}

/// The person behind a user ID. Root may ask too, and then means the owner.
pub fn caller(root: &OwnedFd, uid: u32) -> Result<Person> {
    let system = system(root)?;
    let wanted = match &system {
        Some(system) if uid == 0 || uid == system.uid => system.uid,
        Some(system) => {
            return Err(Error::denied(format!(
                "Only {} can choose what this computer keeps.",
                system.owner
            )));
        }
        None if uid == 0 => {
            return Err(Error::denied(
                "The system's own user has no folders to keep. Ask as the person whose folder it is.",
            ));
        }
        None => uid,
    };
    all(root)?
        .into_iter()
        .find(|p| p.uid == wanted)
        .ok_or_else(|| Error::denied(format!("There is no user with the number {wanted} here.")))
}

impl Person {
    /// Opens the home folder, and makes sure that it is theirs.
    pub fn open_home(&self, root: impl AsFd) -> Result<OwnedFd> {
        let home = disk::open_folder(root, self.home.as_bytes(), Mounts::Cross)
            .or_say(|| format!("The home folder /{} can't be opened", self.home))?;
        let stat = disk::stat_open(&home).or_say(|| "The home folder can't be read".into())?;
        if stat.uid != self.uid {
            return Err(Error::denied(format!(
                "The folder /{} doesn't belong to {}.",
                self.home, self.name
            )));
        }
        Ok(home)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::Code;
    use std::fs;

    fn root(passwd: &str, system: Option<&str>) -> (tempfile::TempDir, OwnedFd) {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("etc/doma")).unwrap();
        fs::create_dir_all(dir.path().join("store")).unwrap();
        fs::write(dir.path().join("etc/passwd"), passwd).unwrap();
        if let Some(system) = system {
            // As on NixOS: an absolute link, which must be read inside this root.
            fs::write(dir.path().join("store/system.json"), system).unwrap();
            std::os::unix::fs::symlink(
                "/store/system.json",
                dir.path().join("etc/doma/system.json"),
            )
            .unwrap();
        }
        let fd = disk::open_own(dir.path()).unwrap();
        (dir, fd)
    }

    const PASSWD: &str = "root:x:0:0:System:/root:/bin/sh\n\
        amber:x:1000:100:Amber:/home/amber:/bin/bash\n\
        noor:x:1001:100::/home/noor/:/bin/bash\n\
        nobody:x:65534:65534:Nobody:/:/bin/false\n\
        ../evil:x:1002:100::/home/x:/bin/sh\n\
        dots:x:1003:100::/home/../etc:/bin/sh\n\
        broken line\n\
        half:x:12\n";

    #[test]
    fn reads_the_list_of_users() {
        let (_dir, root) = root(PASSWD, None);
        let names: Vec<_> = all(&root).unwrap().into_iter().map(|p| p.name).collect();
        assert_eq!(names, ["amber", "noor"]);
        let noor = caller(&root, 1001).unwrap();
        assert_eq!((noor.home.as_str(), noor.gid), ("home/noor", 100));
    }

    #[test]
    fn only_the_owner_may_ask() {
        let (_dir, root) = root(PASSWD, Some(r#"{"version":1,"owner":"amber","uid":1000}"#));
        assert_eq!(caller(&root, 1000).unwrap().name, "amber");
        assert_eq!(caller(&root, 0).unwrap().name, "amber");
        let e = caller(&root, 1001).unwrap_err();
        assert_eq!(e.code, Code::Denied);
        assert_eq!(e.message, "Only amber can choose what this computer keeps.");
    }

    #[test]
    fn without_an_owner_everybody_has_their_own() {
        let (_dir, root) = root(PASSWD, None);
        assert_eq!(caller(&root, 1000).unwrap().name, "amber");
        for uid in [0, 65534, 1002, 4711] {
            assert_eq!(caller(&root, uid).unwrap_err().code, Code::Denied, "{uid}");
        }
    }

    #[test]
    fn a_damaged_file_opens_nothing() {
        let (_dir, root) = root(PASSWD, Some("{"));
        assert_eq!(caller(&root, 1000).unwrap_err().code, Code::Failed);
    }

    #[test]
    fn a_home_folder_has_to_be_theirs() {
        let (dir, root) = root(PASSWD, None);
        fs::create_dir_all(dir.path().join("home/amber")).unwrap();
        let mut person = caller(&root, 1000).unwrap();
        person.uid = rustix::process::geteuid().as_raw();
        assert!(person.open_home(&root).is_ok());
        person.uid += 1;
        assert_eq!(person.open_home(&root).unwrap_err().code, Code::Denied);
        fs::rename(dir.path().join("home/amber"), dir.path().join("home/real")).unwrap();
        std::os::unix::fs::symlink("real", dir.path().join("home/amber")).unwrap();
        assert!(person.open_home(&root).is_err());
    }
}
