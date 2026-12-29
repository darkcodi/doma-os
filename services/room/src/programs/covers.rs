//! What has **No** isn't in the room at all, from the next start of the app on.
//!
//! The app then finds an empty file without the right to run it. So nothing depends on [`super::caller`], which an app can outwit.

use super::caller::is_in;
use super::names;
use doma_permissions::{App, From, Level};
use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Folders of a package with programs in them, and how deep they go.
const FOLDERS: [(&str, u8); 3] = [("bin", 1), ("sbin", 1), ("libexec", 4)];
/// Programs that open links. The one of Doma stands in for each of them.
pub const OPENERS: [&str; 2] = ["xdg-open", "gtk-launch"];

/// Which programs of the app's own have **No**.
pub fn refused(answers: &App) -> BTreeSet<String> {
    let own = answers.programs.iter().filter(|p| p.from == From::App);
    own.filter(|program| program.answer == Some(Level::No))
        .map(|program| program.program.clone())
        .collect()
}

/// The files to cover. `main` is the app's own program, which has to stay.
pub fn find(
    refused: &BTreeSet<String>,
    main: &Path,
    own: &[PathBuf],
    notes: &Path,
) -> Vec<PathBuf> {
    if refused.is_empty() {
        return Vec::new();
    }
    let app = names::shown(main, main);
    let mut found = BTreeSet::new();
    let mut look = |path: &Path| {
        let Ok(real) = path.canonicalize() else {
            return;
        };
        let name = names::shown(&real, path);
        // One file with many names, such as `ls` and `rm`. Without it, the others would be gone, too.
        let has_others = real.file_name().is_some_and(|file| {
            names::unwrapped(&file.to_string_lossy()) != name && !file.to_string_lossy().is_empty()
        });
        let stays = name == app || real == main || has_others;
        if refused.contains(&name) && !stays && real.is_file() && is_in(&real, own) {
            found.insert(real);
        }
    };
    for package in own {
        for (folder, depth) in FOLDERS {
            walk(&package.join(folder), depth, &mut look);
        }
    }
    // Some are elsewhere. They were noted when they were refused.
    let notes = std::fs::read_to_string(notes).unwrap_or_default();
    notes.lines().map(Path::new).for_each(&mut look);
    found.into_iter().collect()
}

fn walk(folder: &Path, depth: u8, look: &mut impl FnMut(&Path)) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        match entry.file_type() {
            Ok(kind) if kind.is_dir() && depth > 1 => walk(&path, depth - 1, look),
            Ok(kind) if !kind.is_dir() => look(&path),
            _ => {}
        }
    }
}

/// The programs in the app's own packages that open links.
pub fn openers(own: &[PathBuf]) -> Vec<PathBuf> {
    let all = own.iter().flat_map(|package| {
        let folder = package.join("bin");
        OPENERS.map(|name| folder.join(name))
    });
    let real = all.filter_map(|path| path.canonicalize().ok());
    let real = real.filter(|path| {
        let name = path.file_name().and_then(|name| name.to_str());
        name.is_some_and(|name| OPENERS.contains(&names::unwrapped(name))) && is_in(path, own)
    });
    real.collect::<BTreeSet<_>>().into_iter().collect()
}

/// Remembers where a refused program is, for [`find`].
pub fn note(notes: &Path, real: &Path) {
    let line = real.to_string_lossy();
    let known = std::fs::read_to_string(notes).unwrap_or_default();
    if line.contains('\n') || known.lines().any(|known| known == line) || known.len() > 100_000 {
        return;
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(notes);
    if let Err(e) = file.and_then(|mut file| writeln!(file, "{line}")) {
        tracing::warn!("{} isn't noted: {e}", real.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn only_what_has_no_is_covered() {
        let store = tempfile::tempdir().unwrap();
        let place = |name: &str| store.path().join(name);
        let write = |name: &str| {
            let path = place(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, "x").unwrap();
            std::fs::set_permissions(&path, PermissionsExt::from_mode(0o755)).unwrap();
            path.canonicalize().unwrap()
        };
        let main = write("app/bin/.film-wrapped");
        write("app/bin/film");
        let ffmpeg = write("tool/bin/ffmpeg");
        let ffmpeg_inside = write("tool/bin/.ffmpeg-wrapped");
        let helper = write("app/libexec/film/helper");
        let deep = write("app/lib/film/plug-ins/deep");
        write("other/bin/ffmpeg");
        write("many/bin/coreutils");
        symlink("coreutils", place("many/bin/ls")).unwrap();
        let own = ["app", "tool", "many"].map(|name| place(name).canonicalize().unwrap());
        let notes = place("notes");
        let refused = ["ffmpeg", "helper", "deep", "film", "ls"].map(String::from);
        let refused = BTreeSet::from(refused);
        let now = || find(&refused, &main, &own, &notes);
        let mut all = vec![ffmpeg, ffmpeg_inside, helper];
        all.sort();
        assert_eq!(now(), all);
        note(&notes, &deep);
        note(&notes, &deep);
        // It isn't in a package of the app any more.
        note(&notes, &place("other/bin/ffmpeg"));
        assert_eq!(std::fs::read_to_string(&notes).unwrap().lines().count(), 2);
        all.push(deep);
        all.sort();
        assert_eq!(now(), all);
        assert_eq!(
            find(&BTreeSet::new(), &main, &own, &notes),
            [""; 0].map(PathBuf::from)
        );
    }
}
