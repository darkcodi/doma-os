//! What people call an app, from its desktop entry.

use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

/// `Firefox` for `org.mozilla.firefox`. Empty if there is no such app: then its ID says who it is.
pub fn called(id: &str) -> String {
    folders()
        .iter()
        .find_map(|folder| name_in(folder, id))
        .unwrap_or_default()
}

fn folders() -> Vec<PathBuf> {
    let set = |name| std::env::var_os(name).filter(|value: &OsString| !value.is_empty());
    let own = set("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(set("HOME")?).join(".local/share")));
    let shared = set("XDG_DATA_DIRS").unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    own.into_iter()
        .chain(std::env::split_paths(&shared))
        .map(|folder| folder.join("applications"))
        .collect()
}

fn name_in(folder: &Path, id: &str) -> Option<String> {
    // The ID comes from another program and must stay a plain name.
    if id.is_empty() || id.contains('/') || id.contains('\0') {
        return None;
    }
    let text = std::fs::read_to_string(folder.join(format!("{id}.desktop"))).ok()?;
    let mut inside = false;
    for line in text.lines() {
        if line.starts_with('[') {
            inside = line.trim() == "[Desktop Entry]";
        } else if inside
            && let Some((key, value)) = line.split_once('=')
            && key.trim() == "Name"
        {
            return Some(value.trim().to_owned()).filter(|name| !name.is_empty());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_is_the_one_of_the_entry_and_not_of_an_action() {
        let folder = tempfile::tempdir().unwrap();
        let write = |id: &str, text: &str| {
            std::fs::write(folder.path().join(format!("{id}.desktop")), text).unwrap();
        };
        write(
            "org.mozilla.firefox",
            "[Desktop Action new]\nName=New window\n[Desktop Entry]\nName[de]=Feuerfuchs\nName = Firefox\n",
        );
        write("nameless", "[Desktop Entry]\nName=\n");
        assert_eq!(
            name_in(folder.path(), "org.mozilla.firefox").as_deref(),
            Some("Firefox")
        );
        for nobody in ["nameless", "missing", "", "../secret", "a\0b"] {
            assert_eq!(name_in(folder.path(), nobody), None, "{nobody:?}");
        }
    }
}
