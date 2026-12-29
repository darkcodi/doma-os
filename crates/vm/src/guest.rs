//! What the machine is made of: the package of `nix/vm-guest`.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// `guest.json` in that package.
#[derive(Debug, Clone, Deserialize)]
pub struct Guest {
    pub crosvm: PathBuf,
    pub bwrap: PathBuf,
    pub kernel: PathBuf,
    /// Every part of the kernel that the machine always needs, in the order to load them.
    pub modules: Vec<PathBuf>,
    /// Only with internet.
    pub network_modules: Vec<PathBuf>,
    /// Shows the windows outside of the machine.
    pub proxy: PathBuf,
    pub xwayland: PathBuf,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Links that the machine has, by where they are.
    #[serde(default)]
    pub links: BTreeMap<String, String>,
    /// Lists of paths in the Nix store, one in each line. What the machine may read:
    pub closure: PathBuf,
    /// And what only crosvm needs, outside of it.
    pub outside: PathBuf,
}

impl Guest {
    pub fn read(package: &Path) -> io::Result<Self> {
        let text = std::fs::read(package.join("guest.json"))?;
        Ok(serde_json::from_slice(&text)?)
    }

    pub fn list(file: &Path) -> io::Result<Vec<PathBuf>> {
        let list = std::fs::read_to_string(file)?;
        Ok(list
            .lines()
            .filter(|line| !line.is_empty())
            .map(PathBuf::from)
            .collect())
    }
}

/// These paths of the Nix store and everything that they need. Nix is asked only once about each path, because the answer never
/// changes, and because Nix can take seconds while something else is built. `cache` is the folder for the answers.
pub fn closure_of(paths: &[PathBuf], cache: Option<&Path>) -> io::Result<Vec<PathBuf>> {
    closure_with(paths, cache, ask_nix)
}

fn ask_nix(path: &Path) -> io::Result<String> {
    let mut asked = std::process::Command::new("nix-store");
    let asked = asked.args(["--query", "--requisites"]).arg(path).output()?;
    if !asked.status.success() {
        let why = String::from_utf8_lossy(&asked.stderr).trim().to_owned();
        return Err(io::Error::other(format!("nix-store: {why}")));
    }
    Ok(String::from_utf8_lossy(&asked.stdout).into_owned())
}

fn closure_with(
    paths: &[PathBuf],
    cache: Option<&Path>,
    ask: impl Fn(&Path) -> io::Result<String>,
) -> io::Result<Vec<PathBuf>> {
    let mut all = Vec::new();
    for path in paths {
        let kept = cache
            .zip(path.file_name())
            .map(|(cache, name)| cache.join(name));
        let read = kept
            .as_deref()
            .and_then(|file| std::fs::read_to_string(file).ok());
        // Every path needs itself, so a list without it is only a part of one.
        let is_whole = |list: &String| list.lines().any(|line| Path::new(line) == path);
        let list = match read.filter(is_whole) {
            Some(list) => list,
            None => {
                let list = ask(path)?;
                if let Some(file) = kept {
                    // Without it, Nix is asked again.
                    let _ = keep(&file, &list);
                }
                list
            }
        };
        all.extend(list.lines().map(PathBuf::from));
    }
    Ok(all)
}

/// In one step, so that nobody reads half of it.
fn keep(file: &Path, list: &str) -> io::Result<()> {
    let new = file.with_added_extension(format!("{}.new", std::process::id()));
    std::fs::create_dir_all(file.parent().unwrap_or(Path::new("/")))?;
    std::fs::write(&new, list)?;
    std::fs::rename(&new, file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn nix_is_asked_once_about_each_path() {
        let folder = tempfile::tempdir().unwrap();
        let cache = folder.path().join("closures");
        let asked = Cell::new(0);
        let ask = |path: &Path| {
            asked.set(asked.get() + 1);
            Ok(format!("/nix/store/b-library\n{}\n", path.display()))
        };
        let tree = [PathBuf::from("/nix/store/a-tree")];
        let wanted = ["/nix/store/b-library", "/nix/store/a-tree"].map(PathBuf::from);
        for _ in 0..3 {
            assert_eq!(closure_with(&tree, Some(&cache), ask).unwrap(), wanted);
        }
        assert_eq!(asked.get(), 1);

        // Half a list, as after a full disk.
        std::fs::write(cache.join("a-tree"), "/nix/store/b-library\n").unwrap();
        assert_eq!(closure_with(&tree, Some(&cache), ask).unwrap(), wanted);
        assert_eq!(asked.get(), 2);
        assert_eq!(closure_with(&tree, None, ask).unwrap(), wanted);
        assert!(closure_with(&[], None, ask).unwrap().is_empty());
    }
}
