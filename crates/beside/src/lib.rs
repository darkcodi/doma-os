//! Finds the Doma build that a program belongs to.
//!
//! In the Nix package, each program is in a folder of its own in the store, and `bin/` of the build only has links to them. So
//! the program that runs doesn't lie beside the others, and the kernel can't say which build it was started from. But whoever
//! started it named a path, and the links on the way from there to the program lead through the build.
//!
//! `cargo build` and `tests/stage.sh` make real files, and there the program's own folder is the right one.

use std::env;
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf, absolute};
use std::sync::OnceLock;

/// This program, in `bin/` of its build. Its neighbors are the other programs of the build.
///
/// The first call decides, because the links can lead somewhere else after an update.
pub fn program() -> io::Result<PathBuf> {
    static FOUND: OnceLock<PathBuf> = OnceLock::new();
    if let Some(found) = FOUND.get() {
        return Ok(found.clone());
    }
    let real = env::current_exe()?;
    let called = env::args_os().next().unwrap_or_default();
    let through = called_as(&called, &env::var_os("PATH").unwrap_or_default(), &real);
    Ok(FOUND.get_or_init(|| through.unwrap_or(real)).clone())
}

/// The folder with `bin/` and `share/` that this program belongs to.
pub fn build() -> Option<PathBuf> {
    Some(program().ok()?.parent()?.parent()?.to_owned())
}

/// Follows the links from a path to a program, such as `/run/current-system/sw/bin/doma-explorer`. Returns the last place on the
/// way that is in a build, without links in its folder.
pub fn in_build(program: &Path) -> Option<PathBuf> {
    last_in(program, "share/doma/session.toml")
}

/// The same for the desktop file of an app, in `share/applications/` of a build.
pub fn desktop_file_in_build(file: &Path) -> Option<PathBuf> {
    last_in(file, "doma/session.toml")
}

/// `mark` is what a build has beside the folder that the file is in.
fn last_in(file: &Path, mark: &str) -> Option<PathBuf> {
    let mut at = absolute(file).ok()?;
    let mut found = None;
    // As many as the kernel follows.
    for _ in 0..40 {
        let folder = at.parent()?.canonicalize().ok()?;
        at = folder.join(at.file_name()?);
        if folder.parent()?.join(mark).is_file() {
            found = Some(at.clone());
        }
        match at.read_link() {
            Ok(next) => at = folder.join(next),
            // The file itself, or nothing at all.
            Err(_) => return found.filter(|_| at.is_file()),
        }
    }
    None
}

/// Where a program was started, by the name it was called with. Whoever starts a program can call it anything, so the name
/// only counts if it leads to this very program.
fn called_as(called: &OsStr, path: &OsStr, real: &Path) -> Option<PathBuf> {
    let named = Path::new(called);
    let places = if named.components().count() > 1 {
        vec![named.to_owned()]
    } else {
        env::split_paths(path)
            .map(|folder| folder.join(named))
            .collect()
    };
    places
        .iter()
        .find(|place| place.canonicalize().is_ok_and(|place| place == real))
        .and_then(|place| in_build(place))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;

    /// A store as Nix has it: a program, two builds with links to it, and a system with links to the second.
    fn store() -> (tempfile::TempDir, PathBuf) {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        for bin in ["explorer/bin", "one/bin", "two/bin", "system/sw"] {
            fs::create_dir_all(root.join(bin)).unwrap();
        }
        fs::write(root.join("explorer/bin/doma-explorer"), "").unwrap();
        for build in ["one", "two"] {
            let build = root.join(build);
            fs::create_dir_all(build.join("share/doma")).unwrap();
            fs::write(build.join("share/doma/session.toml"), "").unwrap();
            symlink(
                "../../explorer/bin/doma-explorer",
                build.join("bin/doma-explorer"),
            )
            .unwrap();
        }
        // The system has a folder of links, and a link to that folder.
        fs::create_dir_all(root.join("path/bin")).unwrap();
        symlink(root.join("two/share"), root.join("path/share")).unwrap();
        symlink(
            root.join("two/bin/doma-explorer"),
            root.join("path/bin/doma-explorer"),
        )
        .unwrap();
        symlink(root.join("path/bin"), root.join("system/sw/bin")).unwrap();
        (folder, root)
    }

    #[test]
    fn links_lead_through_the_build() {
        let (_folder, root) = store();
        let real = root.join("explorer/bin/doma-explorer");
        let called = |name: &str, path: &str| {
            let name = match name.contains('/') {
                true => root.join(name).into_os_string(),
                false => name.into(),
            };
            called_as(&name, root.join(path).as_os_str(), &real)
        };
        let two = Some(root.join("two/bin/doma-explorer"));
        assert_eq!(
            called("one/bin/doma-explorer", ""),
            Some(root.join("one/bin/doma-explorer"))
        );
        assert_eq!(called("two/bin/doma-explorer", ""), two);
        assert_eq!(called("system/sw/bin/doma-explorer", ""), two);
        assert_eq!(called("doma-explorer", "system/sw/bin"), two);
        // Started where it really is, or called something else.
        assert_eq!(called("explorer/bin/doma-explorer", ""), None);
        assert_eq!(called("doma-explorer", "nowhere"), None);
        assert_eq!(called("", "one/bin"), None);
    }

    #[test]
    fn a_desktop_file_of_a_build_is_told_from_any_other() {
        let (_folder, root) = store();
        let own = root.join("two/share/applications");
        fs::create_dir_all(&own).unwrap();
        fs::write(own.join("viewer.desktop"), "").unwrap();
        fs::write(root.join("other.desktop"), "").unwrap();
        let found = desktop_file_in_build(&root.join("path/share/applications/viewer.desktop"));
        assert_eq!(found, Some(own.join("viewer.desktop")));
        assert_eq!(desktop_file_in_build(&root.join("other.desktop")), None);
    }

    #[test]
    fn a_name_that_leads_elsewhere_doesnt_count() {
        let (_folder, root) = store();
        fs::write(root.join("one/bin/other"), "").unwrap();
        let real = root.join("explorer/bin/doma-explorer");
        assert_eq!(
            called_as(
                root.join("one/bin/other").as_os_str(),
                OsStr::new(""),
                &real
            ),
            None
        );
    }

    #[test]
    fn a_program_can_be_a_real_file_of_the_build() {
        let (_folder, root) = store();
        fs::write(root.join("one/bin/doma-changes"), "").unwrap();
        assert_eq!(
            in_build(&root.join("one/bin/doma-changes")),
            Some(root.join("one/bin/doma-changes"))
        );
        assert_eq!(in_build(&root.join("one/bin/doma-gone")), None);
    }
}
