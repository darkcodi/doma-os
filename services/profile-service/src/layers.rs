//! Which TOML files belong to the profile, and to which computer. For watching them and for finding out what a computer
//! has of its own. `doma_profile` has checked them before: nothing here says what is wrong with a file.

use serde_json::Value as Json;
use std::collections::BTreeSet;
use std::path::Path;

/// More than any profile has.
const MOST: usize = 256;

/// One file of a profile.
#[derive(Debug, Clone, PartialEq)]
pub struct Layered {
    /// Relative to the root, with forward slashes.
    pub path: String,
    /// The computer it belongs to. `None` for what all of them have in common.
    pub computer: Option<String>,
    /// `hardware.toml`
    pub hardware: bool,
    pub text: String,
}

impl Layered {
    pub fn value(&self) -> Option<Json> {
        toml::from_str(&self.text).ok()
    }
}

/// All files of a profile as they are on the disk: `doma.toml`, the files of its computers, and what these import.
pub fn files(root: &Path) -> Vec<Layered> {
    let mut found = Vec::new();
    follow(root, "doma.toml", None, &mut found);
    if let Some((_, name)) = doma_profile::host_of(root) {
        if let Ok(text) = std::fs::read_to_string(root.join("hardware.toml")) {
            found.push(Layered {
                path: "hardware.toml".into(),
                computer: Some(name.into()),
                hardware: true,
                text,
            });
        }
        return found;
    }
    let mut computers: Vec<String> = std::fs::read_dir(root.join("hosts"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    computers.sort();
    for computer in computers {
        let folder = format!("hosts/{computer}");
        follow(
            root,
            &format!("{folder}/doma.toml"),
            Some(&computer),
            &mut found,
        );
        let path = format!("{folder}/hardware.toml");
        if let Ok(text) = std::fs::read_to_string(root.join(&path)) {
            found.push(Layered {
                path,
                computer: Some(computer),
                hardware: true,
                text,
            });
        }
    }
    found
}

/// Reads a file, and then everything that it imports.
fn follow(root: &Path, entry: &str, computer: Option<&str>, found: &mut Vec<Layered>) {
    let mut open = vec![entry.to_owned()];
    let mut seen = BTreeSet::new();
    while let Some(path) = open.pop() {
        if !seen.insert(path.clone()) || found.len() >= MOST {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(root.join(&path)) else {
            continue;
        };
        let file = Layered {
            path,
            computer: computer.map(String::from),
            hardware: false,
            text,
        };
        let value = file.value().unwrap_or_default();
        let imports = value["imports"].as_array().into_iter().flatten();
        open.extend(imports.filter_map(|import| beside(&file.path, import.as_str()?)));
        found.push(file);
    }
}

/// What a path means that a file names. `None` if it leads out of the profile.
fn beside(file: &str, path: &str) -> Option<String> {
    let mut parts: Vec<&str> = file.split('/').collect();
    parts.pop();
    if path.starts_with('/') {
        return None;
    }
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            name => parts.push(name),
        }
    }
    Some(parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_belong_to_whoever_names_them() {
        let folder = tempfile::tempdir().unwrap();
        for (path, text) in [
            ("doma.toml", "imports = [\"parts/a.toml\"]"),
            (
                "parts/a.toml",
                "imports = [\"../doma.toml\", \"b.toml\", \"../../x\"]",
            ),
            ("parts/b.toml", "name = 1"),
            ("hosts/pc/doma.toml", "imports = [\"../../own.toml\"]"),
            ("hosts/pc/hardware.toml", ""),
            ("own.toml", ""),
            ("unused.toml", ""),
        ] {
            let path = folder.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let found = files(folder.path());
        let found: Vec<(&str, Option<&str>, bool)> = found
            .iter()
            .map(|file| (&*file.path, file.computer.as_deref(), file.hardware))
            .collect();
        assert_eq!(
            found,
            [
                ("doma.toml", None, false),
                ("parts/a.toml", None, false),
                ("parts/b.toml", None, false),
                ("hosts/pc/doma.toml", Some("pc"), false),
                ("own.toml", Some("pc"), false),
                ("hosts/pc/hardware.toml", Some("pc"), true),
            ]
        );
    }
}
