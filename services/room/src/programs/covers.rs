//! What has **No** isn't in the room at all, from the next start of the app on.
//!
//! The app then finds an empty file without the right to run it. So nothing depends on [`super::caller`], which an app can outwit.

use super::names;
use doma_permissions::{App, From, Level};
use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Programs that open links. The one of Doma stands in for each of them.
pub const OPENERS: [&str; 2] = ["xdg-open", "gtk-launch"];
/// So deep somebody looks into the folder of a download, which has programs anywhere.
const DEEP: u8 = 6;

/// A folder that came with the app: a package of the store, or a part of a download or of Flathub.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Root {
    /// Without links.
    pub outside: PathBuf,
    pub inside: PathBuf,
}

/// `own` are packages of the store, which have the same path inside. `trees` are other folders: outside, and in the room. The one with
/// everything from Flathub counts only for this app.
pub fn roots(own: &[PathBuf], trees: &[(PathBuf, PathBuf)], app: &str) -> Vec<Root> {
    let mut all: Vec<Root> = own
        .iter()
        .map(|package| Root {
            outside: package.clone(),
            inside: package.clone(),
        })
        .collect();
    for (outside, inside) in trees {
        let parts = match app.strip_prefix("flathub.") {
            Some(id) if outside.join("app").join(id).is_dir() => of_flathub(outside, id),
            _ => vec![outside.clone()],
        };
        for part in parts {
            let Ok(real) = part.canonicalize() else {
                continue;
            };
            let same = outside == inside;
            all.push(Root {
                inside: if same { real.clone() } else { inside.clone() },
                outside: real,
            });
        }
    }
    all
}

/// The app and its runtime. Flatpak shows them as `/app` and `/usr`, and what covers a file here covers it there.
fn of_flathub(flathub: &Path, id: &str) -> Vec<PathBuf> {
    let app = flathub.join("app").join(id).join("current/active");
    let about = std::fs::read_to_string(app.join("metadata")).unwrap_or_default();
    let runtime = about.lines().find_map(|line| line.strip_prefix("runtime="));
    // `org.gnome.Platform/x86_64/50`
    let runtime = runtime.filter(|name| !name.contains(".."));
    let runtime = runtime.map(|name| flathub.join("runtime").join(name).join("active"));
    let both = [Some(app), runtime].into_iter().flatten();
    both.map(|part| part.join("files")).collect()
}

/// Where a file shows in the room. That can be more than one place.
fn inside(real: &Path, roots: &[Root]) -> Vec<PathBuf> {
    let places = roots.iter().filter_map(|root| {
        let rest = real.strip_prefix(&root.outside).ok()?;
        Some(root.inside.join(rest))
    });
    places.collect()
}

/// Which programs of the app's own have **No**.
pub fn refused(answers: &App) -> BTreeSet<String> {
    let own = answers.programs.iter().filter(|p| p.from == From::App);
    own.filter(|program| program.answer == Some(Level::No))
        .map(|program| program.program.clone())
        .collect()
}

/// The files to cover, as the room sees them. `main` is the app's own program, which has to stay.
pub fn find(refused: &BTreeSet<String>, main: &Path, roots: &[Root], notes: &Path) -> Vec<PathBuf> {
    if refused.is_empty() {
        return Vec::new();
    }
    let app = names::shown(main, main);
    let main = main.canonicalize().unwrap_or(main.to_owned());
    let mut found = BTreeSet::new();
    let mut look = |path: &Path| {
        let Ok(real) = path.canonicalize() else {
            return;
        };
        let name = names::shown(&real, path);
        // One file with many names, such as `ls` and `rm`. Without it, the others would be gone, too.
        let file = real.file_name().unwrap_or_default().to_string_lossy();
        let has_others = names::clean(names::unwrapped(&file)) != name;
        let stays = name == app || real == main || has_others;
        if refused.contains(&name) && !stays && real.is_file() {
            found.extend(inside(&real, roots));
        }
    };
    for root in roots {
        let is_package = root.outside.starts_with(crate::store::STORE);
        let folders = [("bin", 1), ("sbin", 1), ("libexec", 4)];
        match is_package {
            true => folders
                .iter()
                .for_each(|(folder, depth)| walk(&root.outside.join(folder), *depth, &mut look)),
            false => walk(&root.outside, DEEP, &mut look),
        }
    }
    // Some are elsewhere. They were noted when they were refused, as the room sees them.
    let notes = std::fs::read_to_string(notes).unwrap_or_default();
    for note in notes.lines().map(Path::new) {
        for root in roots {
            if let Ok(rest) = note.strip_prefix(&root.inside) {
                look(&root.outside.join(rest));
            }
        }
    }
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

/// The programs that came with the app and open links, as the room sees them.
pub fn openers(roots: &[Root]) -> Vec<PathBuf> {
    let mut found = BTreeSet::new();
    for root in roots {
        for (folder, name) in ["bin", "usr/bin"]
            .into_iter()
            .flat_map(|folder| OPENERS.map(|name| (folder, name)))
        {
            let Ok(real) = root.outside.join(folder).join(name).canonicalize() else {
                continue;
            };
            let file = real.file_name().unwrap_or_default().to_string_lossy();
            if OPENERS.contains(&names::unwrapped(&file)) {
                found.extend(inside(&real, roots));
            }
        }
    }
    found.into_iter().collect()
}

/// Like [`openers`], plus store targets of openers in `roots` and `path`, for rooms that mount the whole Nix store.
pub fn all_openers(roots: &[Root], path: &[PathBuf]) -> Vec<PathBuf> {
    let mut found: BTreeSet<PathBuf> = openers(roots).into_iter().collect();
    let is_opener = |real: &Path| {
        let file = real.file_name().unwrap_or_default().to_string_lossy();
        OPENERS.contains(&names::unwrapped(&file))
    };
    for root in roots {
        for (folder, name) in ["bin", "usr/bin"]
            .into_iter()
            .flat_map(|folder| OPENERS.map(|name| (folder, name)))
        {
            if let Ok(real) = root.outside.join(folder).join(name).canonicalize()
                && real.starts_with(crate::store::STORE)
                && is_opener(&real)
            {
                found.insert(real);
            }
        }
    }
    for name in OPENERS {
        if let Some(program) = crate::outside::folder::find(path, name)
            && let Ok(real) = program.canonicalize()
            && real.starts_with(crate::store::STORE)
            && is_opener(&real)
        {
            found.insert(real);
        }
    }
    found.into_iter().collect()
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

    struct Disk(tempfile::TempDir);

    impl Disk {
        fn place(&self, name: &str) -> PathBuf {
            self.0.path().canonicalize().unwrap().join(name)
        }

        fn program(&self, name: &str) -> PathBuf {
            let path = self.place(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, "x").unwrap();
            std::fs::set_permissions(&path, PermissionsExt::from_mode(0o755)).unwrap();
            path
        }
    }

    fn names(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn only_what_has_no_is_covered() {
        let disk = Disk(tempfile::tempdir().unwrap());
        let main = disk.program("app/bin/.film-wrapped");
        disk.program("app/bin/film");
        let mut all = vec![
            disk.program("tool/bin/ffmpeg"),
            disk.program("tool/bin/.ffmpeg-wrapped"),
            disk.program("app/libexec/film/helper"),
        ];
        disk.program("other/bin/ffmpeg");
        disk.program("many/bin/coreutils");
        symlink("coreutils", disk.place("many/bin/ls")).unwrap();
        let deep = disk.program("app/1/2/3/4/5/6/7/deep");
        let own = ["app", "tool", "many"].map(|name| disk.place(name));
        let roots = roots(&own, &[], "film");
        let notes = disk.place("notes");
        let refused = names(&["ffmpeg", "helper", "deep", "film", "ls"]);
        let now = || find(&refused, &main, &roots, &notes);
        all.sort();
        assert_eq!(now(), all);
        note(&notes, &deep);
        note(&notes, &deep);
        // It isn't in a package of the app any more.
        note(&notes, &disk.place("other/bin/ffmpeg"));
        assert_eq!(std::fs::read_to_string(&notes).unwrap().lines().count(), 2);
        all.push(deep);
        all.sort();
        assert_eq!(now(), all);
        assert!(find(&names(&[]), &main, &roots, &notes).is_empty());
    }

    #[test]
    fn a_download_and_flathub_are_covered_where_the_room_has_them() {
        let disk = Disk(tempfile::tempdir().unwrap());
        let main = disk.program("tool/bin/flatpak");
        let usual = [(disk.place("linux/usr"), PathBuf::from("/usr"))];
        disk.program("linux/usr/bin/curl");
        disk.program("linux/usr/bin/xdg-open");
        let usual = roots(
            &[],
            &usual,
            "download.film.0123456789abcdef0123456789abcdef",
        );
        let (refused, none) = (names(&["curl"]), disk.place("none"));
        assert_eq!(
            find(&refused, &main, &usual, &none),
            [Path::new("/usr/bin/curl")]
        );
        assert_eq!(openers(&usual), [Path::new("/usr/bin/xdg-open")]);

        // Flatpak leads to the present version with links.
        let app = disk.program("flathub/app/org.example.Film/x86_64/stable/1/files/bin/curl");
        let runtime = disk.program("flathub/runtime/org.gnome.Platform/x86_64/50/2/files/bin/curl");
        disk.program("flathub/app/org.example.Other/x86_64/stable/1/files/bin/curl");
        let link = |to: &str, at: &str| symlink(to, disk.place(at)).unwrap();
        link("x86_64/stable", "flathub/app/org.example.Film/current");
        link("1", "flathub/app/org.example.Film/x86_64/stable/active");
        link("2", "flathub/runtime/org.gnome.Platform/x86_64/50/active");
        let about = "[Application]\nname=org.example.Film\nruntime=org.gnome.Platform/x86_64/50\n";
        let metadata = "flathub/app/org.example.Film/x86_64/stable/1/metadata";
        std::fs::write(disk.place(metadata), about).unwrap();
        let flathub = [(disk.place("flathub"), disk.place("flathub"))];
        let flathub = roots(&[], &flathub, "flathub.org.example.Film");
        assert_eq!(find(&refused, &main, &flathub, &none), [app, runtime]);
    }

    #[test]
    fn all_openers_includes_in_root_and_store_targets_without_gio() {
        let disk = Disk(tempfile::tempdir().unwrap());
        disk.program("linux/usr/bin/xdg-open");
        disk.program("linux/usr/bin/gtk-launch");
        disk.program("linux/usr/bin/gio");
        let usual = [(disk.place("linux/usr"), PathBuf::from("/usr"))];
        let usual = roots(
            &[],
            &usual,
            "download.film.0123456789abcdef0123456789abcdef",
        );
        let found = all_openers(&usual, &[]);
        assert_eq!(
            found,
            [
                PathBuf::from("/usr/bin/gtk-launch"),
                PathBuf::from("/usr/bin/xdg-open"),
            ]
        );
        // If `xdg-open` is in the host PATH from `/nix/store`, its real store target is covered too.
        let path: Vec<PathBuf> = std::env::var_os("PATH")
            .map(|value| std::env::split_paths(&value).collect())
            .unwrap_or_default();
        if let Some(store_xdg) = crate::outside::folder::find(&path, "xdg-open")
            .and_then(|program| program.canonicalize().ok())
        {
            let with_host = all_openers(&usual, &path);
            assert!(with_host.contains(&store_xdg), "{with_host:?}");
            assert!(!with_host.iter().any(|path| path.ends_with("gio")));
        }
    }
}
