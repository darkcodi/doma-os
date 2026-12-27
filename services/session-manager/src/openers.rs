//! Which app opens what, for the programs that aren't part of Doma, such as Firefox.
//!
//! They go by the lists of the [MIME applications specification](https://specifications.freedesktop.org/mime-apps-spec/latest/).
//! In a session that is called Doma, `doma-mimeapps.list` counts before `mimeapps.list`. The first one is written here, from
//! `[open-with]` of the profile. The second one belongs to people and their programs, and nothing here touches it.

use doma_bus::handler::LISTS;
use std::collections::BTreeMap;
use std::io;
use std::path::Path;

/// The first line. A file without it is somebody else's.
const OURS: &str = "# Written by Doma, from [open-with] in your profile. Your own choices for other programs belong into mimeapps.list.";

/// Writes the list into a folder for settings. Without any entry, there is none.
pub fn write(folder: &Path, openers: &BTreeMap<String, String>) -> io::Result<()> {
    let place = folder.join(LISTS[0]);
    let old = match std::fs::read(&place) {
        Ok(old) => Some(old),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    if old
        .as_ref()
        .is_some_and(|old| !old.starts_with(OURS.as_bytes()))
    {
        return Err(io::Error::other(
            "somebody else has written it, so it stays",
        ));
    }
    if openers.is_empty() {
        return match old {
            Some(_) => std::fs::remove_file(&place),
            None => Ok(()),
        };
    }
    let lines = openers
        .iter()
        .map(|(kind, app)| format!("{kind}={app}.desktop\n"));
    let new = format!(
        "{OURS}\n[Default Applications]\n{}",
        lines.collect::<String>()
    );
    if old.as_deref() == Some(new.as_bytes()) {
        return Ok(());
    }
    std::fs::create_dir_all(folder)?;
    // Other programs read it at any moment, so it changes in one step.
    let next = folder.join(format!(".{}.new", LISTS[0]));
    std::fs::write(&next, new)?;
    std::fs::rename(&next, &place)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_follows_the_profile_and_other_lists_stay() {
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().join(".config");
        let read = |name: &str| std::fs::read_to_string(folder.join(name)).ok();
        write(&folder, &BTreeMap::new()).unwrap();
        assert!(!folder.exists());
        let mut openers = BTreeMap::from([
            ("text/plain".to_owned(), "terminal".to_owned()),
            ("image/png".to_owned(), "org.telegram.desktop".to_owned()),
        ]);
        write(&folder, &openers).unwrap();
        std::fs::write(folder.join("mimeapps.list"), "mine").unwrap();
        let list = read(LISTS[0]).unwrap();
        assert!(list.ends_with(
            "\n[Default Applications]\nimage/png=org.telegram.desktop.desktop\ntext/plain=terminal.desktop\n"
        ));
        openers.remove("text/plain");
        write(&folder, &openers).unwrap();
        assert!(!read(LISTS[0]).unwrap().contains("text/plain"));
        write(&folder, &BTreeMap::new()).unwrap();
        assert_eq!(read(LISTS[0]), None);
        assert_eq!(read("mimeapps.list").unwrap(), "mine");
    }

    #[test]
    fn a_list_that_somebody_else_has_written_stays() {
        let folder = tempfile::tempdir().unwrap();
        let place = folder.path().join(LISTS[0]);
        std::fs::write(&place, "[Default Applications]\n").unwrap();
        let openers = BTreeMap::from([("text/plain".into(), "terminal".into())]);
        for openers in [openers, BTreeMap::new()] {
            assert!(write(folder.path(), &openers).is_err());
            let kept = std::fs::read_to_string(&place).unwrap();
            assert_eq!(kept, "[Default Applications]\n");
        }
    }
}
