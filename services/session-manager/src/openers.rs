//! Which app opens what, for the programs that aren't part of Doma, such as Firefox.
//!
//! They go by the lists of the [MIME applications specification](https://specifications.freedesktop.org/mime-apps-spec/latest/).
//! In a session that is called Doma, `doma-mimeapps.list` counts before `mimeapps.list`. The first one is written here, and
//! [`takeover`](crate::takeover) says what belongs into it. The second one belongs to people and their programs, and nothing here
//! touches it.

use doma_bus::handler::{Kinds, LISTS, List};
use std::io;
use std::path::Path;

/// The first line.
const OURS: &str = "# Written by Doma, from [open-with] in your profile and from what opened each kind before. Change it there or in Control Panel. \
                    Doma asks you about what other programs write into mimeapps.list.";

/// Writes the list into a folder for settings. Without any entry, there is none. Returns whether something else was there.
pub fn write(folder: &Path, list: &List) -> io::Result<bool> {
    let place = folder.join(LISTS[0]);
    let old = match std::fs::read(&place) {
        Ok(old) => Some(old),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let new = text(list);
    if old.as_deref() == new.as_ref().map(String::as_bytes) {
        return Ok(false);
    }
    let Some(new) = new else {
        return std::fs::remove_file(&place).map(|()| true);
    };
    std::fs::create_dir_all(folder)?;
    replace(&place, new.as_bytes())?;
    Ok(true)
}

/// Other programs read it at any moment, so it changes in one step.
pub fn replace(place: &Path, new: &[u8]) -> io::Result<()> {
    let name = place.file_name().unwrap_or_default().to_string_lossy();
    let next = place.with_file_name(format!(".{name}.new"));
    std::fs::write(&next, new)?;
    std::fs::rename(&next, place)
}

fn text(list: &List) -> Option<String> {
    let group = |name: &str, kinds: &Kinds| {
        let lines = kinds.iter().map(|(kind, apps)| {
            let apps: Vec<String> = apps.iter().map(|app| format!("{app}.desktop")).collect();
            format!("{kind}={}\n", apps.join(";"))
        });
        match kinds.is_empty() {
            true => String::new(),
            false => format!("[{name}]\n{}", lines.collect::<String>()),
        }
    };
    let groups = [
        group("Default Applications", &list.chosen),
        group("Removed Associations", &list.removed),
    ]
    .concat();
    (!groups.is_empty()).then(|| format!("{OURS}\n{groups}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_is_read_as_it_was_written_and_other_lists_stay() {
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().join(".config");
        let read = |name: &str| std::fs::read_to_string(folder.join(name)).ok();
        assert!(!write(&folder, &List::default()).unwrap());
        assert!(!folder.exists());
        let of = |kind: &str, apps: &[&str]| {
            let apps = apps.iter().map(|app| app.to_string()).collect();
            Kinds::from([(kind.to_owned(), apps)])
        };
        let list = List {
            chosen: of("image/png", &["gone", "org.telegram.desktop"]),
            removed: of("x-scheme-handler/claude", &["claude"]),
        };
        assert!(write(&folder, &list).unwrap());
        assert!(!write(&folder, &list).unwrap(), "it is there already");
        std::fs::write(folder.join("mimeapps.list"), "mine").unwrap();
        let text = read(LISTS[0]).unwrap();
        assert!(text.ends_with(
            "\n[Default Applications]\nimage/png=gone.desktop;org.telegram.desktop.desktop\n\
             [Removed Associations]\nx-scheme-handler/claude=claude.desktop\n"
        ));
        assert_eq!(List::read(&text), list);
        // Somebody else has written it.
        std::fs::write(folder.join(LISTS[0]), "[Default Applications]\n").unwrap();
        assert!(write(&folder, &list).unwrap());
        assert_eq!(read(LISTS[0]).unwrap(), text);
        assert!(write(&folder, &List::default()).unwrap());
        assert_eq!(read(LISTS[0]), None);
        assert_eq!(read("mimeapps.list").unwrap(), "mine");
    }
}
