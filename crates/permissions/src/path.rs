//! Paths, in the one form that the rules know: `~/Pictures/sea.png`, or absolute outside of Home. They are compared part by part, and
//! nothing with `..` in it is a path here.

use crate::address::shown;
use std::path::{Component, Path};

/// Answers, the profile that they are in, too, and the homes of other apps. No room has them, whatever its app is allowed.
const NEVER: [&str; 3] = [
    "~/.config/doma",
    "~/.local/state/doma/permissions",
    "~/.local/share/doma/rooms",
];

/// What belongs to the system. A room has what it needs of it, and the rest is no answer's business.
const SYSTEM: [&str; 11] = [
    "/bin", "/boot", "/dev", "/etc", "/lib", "/nix", "/proc", "/root", "/run", "/sys", "/usr",
];

/// The parts of a path, with `~` or `/` first. `None`: nobody can mean this.
pub(crate) fn parts(path: &str) -> Option<Vec<&str>> {
    let (root, rest) = match path.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => ("~", rest),
        Some(_) => return None,
        None => ("/", path.strip_prefix('/')?),
    };
    let rest = rest.split('/').filter(|part| !matches!(*part, "" | "."));
    let parts: Vec<&str> = std::iter::once(root).chain(rest).collect();
    let is_fine = !path.contains('\0') && !parts.contains(&"..");
    is_fine.then_some(parts)
}

pub(crate) fn joined(parts: &[&str]) -> String {
    match parts {
        ["/", rest @ ..] => format!("/{}", rest.join("/")),
        parts => parts.join("/"),
    }
}

/// The same path without `//`, `.` and a `/` at the end.
pub(crate) fn tidy(path: &str) -> Option<String> {
    parts(path).map(|parts| joined(&parts))
}

/// Whether `path` is this one or below it.
pub(crate) fn covers(folder: &str, path: &str) -> bool {
    match (parts(folder), parts(path)) {
        (Some(folder), Some(path)) => path.starts_with(&folder),
        _ => false,
    }
}

pub(crate) fn never(path: &str) -> bool {
    NEVER.iter().any(|folder| covers(folder, path))
}

/// Something like `~/.ssh`. It belongs to other apps and not to what the owner made, so only a line of its own gives it away.
pub(crate) fn is_hidden(parts: &[&str]) -> bool {
    parts[0] == "~" && parts.get(1).is_some_and(|part| part.starts_with('.'))
}

/// What one app has opened in another: a copy that is gone when the owner signs out, see `services/room/src/outside/links.rs`.
pub(crate) fn is_copy(path: &str) -> bool {
    let parts = parts(path).unwrap_or_default();
    matches!(parts[..], ["/", "run", "user", _, "doma", "opened", _, ..])
}

/// For a path that somebody has chosen. The error is a sentence for the owner.
pub(crate) fn checked(path: &str) -> Result<String, String> {
    let tidy = tidy(path)
        .filter(|path| path.len() <= 4096 && !path.chars().any(char::is_control))
        .filter(|path| path.split('/').all(|part| part.len() <= 255))
        .ok_or_else(|| {
            format!(
                "\"{}\" is no file or folder. A path begins with ~/ or with /, and has no .. in it.",
                shown(path)
            )
        })?;
    let is_system = SYSTEM.iter().any(|folder| covers(folder, &tidy))
        && !covers("/run/media", &tidy)
        && !is_copy(&tidy);
    if is_system {
        return Err(format!(
            "\"{}\" belongs to the system and not to you. Apps get what they need of it by themselves.",
            shown(&tidy)
        ));
    }
    if never(&tidy) {
        return Err(format!(
            "\"{}\" is where Doma keeps your answers and the files of other apps. No app gets that.",
            shown(&tidy)
        ));
    }
    Ok(tidy)
}

/// How the rules write a path: with `~` for this home folder. It isn't looked up on the disk, so follow links first. `None` if it
/// isn't absolute, has `..` in it, or can't be written as text.
pub fn written(path: &Path, home: &Path) -> Option<String> {
    let text = path.to_str()?;
    if text.starts_with('~') {
        return tidy(text);
    }
    if !path.is_absolute() || path.components().any(|part| part == Component::ParentDir) {
        return None;
    }
    match path.strip_prefix(home) {
        Ok(below) => tidy(&format!("~/{}", below.to_str()?)),
        Err(_) => tidy(text),
    }
}

/// The folder that a file or folder is in: `~/Pictures` for `~/Pictures/sea.png`. Home itself is in none.
pub fn folder_around(path: &str) -> Option<String> {
    let parts = parts(path)?;
    let (_, around) = parts.split_last()?;
    (!around.is_empty()).then(|| joined(around))
}
