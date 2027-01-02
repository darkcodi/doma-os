//! Saved state between versions: copied away before another version touches it, and brought back if that version fails.

use crate::names;
use crate::sockets::make_private_folder;
use anyhow::{Context, Result};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// How many copies stay.
const COPIES: usize = 3;

/// `~/.local/state/doma`, as far as the session manager looks after it.
#[derive(Debug, Clone)]
pub struct Saved {
    root: PathBuf,
}

impl Saved {
    pub fn open(root: PathBuf) -> Result<Self> {
        make_private_folder(&root)?;
        let saved = Saved { root };
        saved.make_windows()?;
        Ok(saved)
    }

    /// The compositor's folder.
    pub fn windows(&self) -> PathBuf {
        self.root.join("windows")
    }

    /// A file of the session manager itself.
    pub fn file(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    fn make_windows(&self) -> Result<()> {
        let windows = self.windows();
        if fs::symlink_metadata(&windows).is_ok_and(|m| !m.is_dir()) {
            self.put_aside()?;
        }
        make_private_folder(&windows)
    }

    /// The compositor starts without its saved state. What was there stays in `windows.aside`.
    pub fn put_aside(&self) -> Result<()> {
        let (windows, aside) = (self.windows(), self.root.join("windows.aside"));
        remove(&aside)?;
        match fs::rename(&windows, &aside) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).context("The saved places of windows can't be put aside."),
        }
        make_private_folder(&windows)
    }

    /// Copies the state of the compositor and of Doma's apps to `before/<number>/`, and removes the oldest copies.
    pub fn keep(&self) -> Result<()> {
        let before = self.root.join("before");
        make_private_folder(&before)?;
        let numbers = self.copies();
        let next = numbers.last().map_or(1, |last| last + 1);
        let unfinished = before.join("unfinished");
        remove(&unfinished)?;
        make_private_folder(&unfinished)?;
        for name in ["windows", "apps"] {
            copy(&self.root.join(name), &unfinished.join(name))
                .with_context(|| format!("The saved state in \"{name}\" can't be copied."))?;
        }
        fs::rename(&unfinished, before.join(next.to_string()))?;
        let too_many = (numbers.len() + 1).saturating_sub(COPIES);
        for old in &numbers[..too_many] {
            remove(&before.join(old.to_string()))?;
        }
        Ok(())
    }

    /// Gives the compositor what it saved before the last [`Saved::keep`]. Apps keep what they have: unsaved work may be in it.
    pub fn bring_back(&self) -> Result<()> {
        let Some(last) = self.copies().pop() else {
            return Ok(());
        };
        let copied = self.root.join("before").join(last.to_string());
        self.put_aside()?;
        remove(&self.windows())?;
        copy(&copied.join("windows"), &self.windows())
            .context("The saved places of windows can't be brought back.")?;
        self.make_windows()
    }

    /// What an app has saved is there under the name that `parts`, those of the next build, have for it. Of two files, the newer
    /// one counts, because an older build may have run in between.
    pub fn follow_names<'a>(&self, parts: impl IntoIterator<Item = &'a str>) {
        let file = |app: &str| self.root.join("apps").join(format!("{app}.json"));
        let written = |path: &Path| fs::metadata(path).and_then(|about| about.modified()).ok();
        for app in parts {
            let Some(other) = names::other(app) else {
                continue;
            };
            let (from, to) = (file(other), file(app));
            if written(&from) > written(&to)
                && let Err(e) = fs::copy(&from, &to)
            {
                tracing::warn!("{app} starts without what {other} has saved: {e}");
            }
        }
    }

    /// The numbers of all copies, the oldest first.
    fn copies(&self) -> Vec<u64> {
        let mut numbers: Vec<u64> = fs::read_dir(self.root.join("before"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
            .collect();
        numbers.sort_unstable();
        numbers
    }
}

/// Removes a file or a folder, never what a link in it leads to. Nothing there is fine.
fn remove(path: &Path) -> io::Result<()> {
    let result = match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(e) => Err(e),
    };
    match result {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// Copies files, folders and links as links. Nothing there is fine. Sockets and the like can't be copied and stay behind.
fn copy(from: &Path, to: &Path) -> io::Result<()> {
    let kind = match fs::symlink_metadata(from) {
        Ok(m) => m.file_type(),
        // An app may replace a file at any time.
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if kind.is_dir() {
        make_private_folder(to).map_err(io::Error::other)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            copy(&entry.path(), &to.join(entry.file_name()))?;
        }
    } else if kind.is_symlink() {
        std::os::unix::fs::symlink(fs::read_link(from)?, to)?;
    } else if kind.is_file() {
        // On Btrfs this shares the data with the original.
        match fs::copy(from, to) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            other => {
                other?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: PathBuf, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    #[test]
    fn going_back_gives_the_compositor_its_own_state_and_apps_the_newest() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().join("doma");
        let saved = Saved::open(root.clone()).unwrap();
        write(saved.windows().join("state.json"), "old places");
        write(root.join("apps/explorer.json"), "old text");
        saved.keep().unwrap();
        write(saved.windows().join("state.json"), "new places");
        write(root.join("apps/explorer.json"), "new text");
        saved.bring_back().unwrap();
        let read = |path: &str| fs::read_to_string(root.join(path)).unwrap();
        assert_eq!(read("windows/state.json"), "old places");
        assert_eq!(read("apps/explorer.json"), "new text");
        assert_eq!(read("windows.aside/state.json"), "new places");
        assert_eq!(read("before/1/apps/explorer.json"), "old text");
    }

    #[test]
    fn three_copies_stay_and_links_lead_nowhere_new() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().join("doma");
        let secret = folder.path().join("secret");
        write(secret.join("key"), "key");
        let saved = Saved::open(root.clone()).unwrap();
        std::os::unix::fs::symlink(&secret, saved.windows().join("link")).unwrap();
        let _socket =
            std::os::unix::net::UnixListener::bind(saved.windows().join("socket")).unwrap();
        for _ in 0..12 {
            saved.keep().unwrap();
        }
        assert_eq!(saved.copies(), [10, 11, 12]);
        let link = root.join("before/12/windows/link");
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert!(!root.join("before/12/windows/socket").exists());
        assert!(secret.join("key").exists());
    }

    #[test]
    fn an_app_finds_what_it_saved_under_its_other_name() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().join("doma");
        let saved = Saved::open(root.clone()).unwrap();
        let read = |app: &str| fs::read_to_string(root.join(format!("apps/{app}.json"))).ok();
        let written = |app: &str, text: &str, second: u64| {
            let path = root.join(format!("apps/{app}.json"));
            write(path.clone(), text);
            let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(second);
            fs::File::options()
                .append(true)
                .open(path)
                .unwrap()
                .set_modified(at)
                .unwrap();
        };
        written("files", "two windows", 1);
        saved.follow_names(["taskbar", "explorer", "changes"]);
        assert_eq!(read("explorer").as_deref(), Some("two windows"));
        assert_eq!(read("changes"), None);
        // The way back, and what is older never comes over what is newer.
        written("explorer", "three windows", 3);
        saved.follow_names(["files"]);
        assert_eq!(read("files").as_deref(), Some("three windows"));
        written("files", "old", 2);
        saved.follow_names(["explorer"]);
        assert_eq!(read("explorer").as_deref(), Some("three windows"));
    }

    #[test]
    fn a_copy_that_was_cut_off_is_never_used() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().join("doma");
        let saved = Saved::open(root.clone()).unwrap();
        write(root.join("before/unfinished/windows/state.json"), "half");
        write(saved.windows().join("state.json"), "whole");
        saved.bring_back().unwrap();
        let state = || fs::read_to_string(saved.windows().join("state.json")).unwrap();
        assert_eq!(state(), "whole");
        saved.keep().unwrap();
        saved.bring_back().unwrap();
        assert_eq!(state(), "whole");
    }

    #[test]
    fn a_file_in_place_of_the_folder_is_put_aside() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().join("doma");
        write(root.join("windows"), "from another version");
        let saved = Saved::open(root.clone()).unwrap();
        assert!(saved.windows().is_dir());
        assert_eq!(
            fs::read_to_string(root.join("windows.aside")).unwrap(),
            "from another version"
        );
    }
}
