//! Paths on the command line. The shell has already turned `~` into the home folder, and Doma writes it as `~`.

use crate::error::{Error, Result};
use doma_profile::check_folder;
use std::path::{Component, Path, PathBuf};

pub fn home() -> Result<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|home| home.is_absolute())
        .ok_or_else(|| Error::refused("HOME isn't set, so nobody knows where your home folder is."))
}

/// An absolute path without `.` and `..`. Links stay as they are, because their names are what the owner means.
pub fn absolute(path: &Path) -> Result<PathBuf> {
    let here = std::env::current_dir()
        .map_err(|e| Error::failed(format!("The current folder can't be found: {e}.")))?;
    let mut whole = PathBuf::new();
    for part in here.join(path).components() {
        match part {
            Component::ParentDir => {
                whole.pop();
            }
            Component::CurDir => {}
            other => whole.push(other),
        }
    }
    Ok(whole)
}

/// `~/Sample` for `/home/amber/Sample`, for `Sample` in the home folder, and for `~/Sample` in quotes.
pub fn in_home(path: &str) -> Result<String> {
    if path == "~" || path.starts_with("~/") {
        return Ok(check_folder(if path == "~" { "~/" } else { path })?);
    }
    let whole = absolute(Path::new(path))?;
    let home = home()?;
    // The current folder comes without links, and HOME may be one.
    let homes = [home.canonicalize().ok(), Some(home)];
    let below = homes
        .iter()
        .flatten()
        .find_map(|home| whole.strip_prefix(home).ok());
    let below = below.and_then(Path::to_str);
    match below {
        Some(below) => Ok(check_folder(&format!("~/{below}"))?),
        // Says what is wrong with it, in the words every part of Doma uses.
        None => Err(check_folder(&whole.to_string_lossy()).err().map_or_else(
            || Error::refused(format!("{path} isn't in your home folder.")),
            Error::from,
        )),
    }
}

/// The same for the same path, in every run of this command. For the names of folders.
pub fn number_of(path: &Path) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hash = std::hash::DefaultHasher::new();
    path.hash(&mut hash);
    hash.finish()
}

/// Where a path that starts with `~/` is.
pub fn on_disk(path: &str) -> Result<PathBuf> {
    Ok(match path.strip_prefix("~/") {
        Some(below) => home()?.join(below),
        None => PathBuf::from(path),
    })
}

/// A source for `doma profile open` and `doma test`: a path becomes absolute, because whoever opens it works in another
/// folder. Addresses stay as they are.
pub fn source(text: &str) -> Result<String> {
    let path = on_disk(text)?;
    let looks_like_one = text.starts_with(['/', '.', '~']) || !text.contains(':');
    if looks_like_one || path.exists() {
        return Ok(absolute(&path)?.to_string_lossy().into_owned());
    }
    Ok(text.to_owned())
}

fn folder_from(variables: &[(&str, &str)], below_home: &str) -> Result<PathBuf> {
    for (name, below) in variables {
        let set = std::env::var_os(name).map(PathBuf::from);
        if let Some(folder) = set.filter(|folder| folder.is_absolute()) {
            return Ok(folder.join(below));
        }
    }
    Ok(home()?.join(below_home))
}

/// The profile repository.
pub fn profile() -> Result<PathBuf> {
    folder_from(
        &[("DOMA_PROFILE", ""), ("XDG_CONFIG_HOME", "doma")],
        ".config/doma",
    )
}

/// What Doma keeps for itself.
pub fn state() -> Result<PathBuf> {
    folder_from(
        &[("DOMA_STATE", ""), ("XDG_STATE_HOME", "doma")],
        ".local/state/doma",
    )
}

/// A Doma build: a release, the address of a fork, or a source folder, which then has its whole path.
pub fn build(text: &str) -> Result<String> {
    if text.starts_with(['/', '.', '~']) {
        return Ok(absolute(&on_disk(text)?)?.to_string_lossy().into_owned());
    }
    Ok(text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_are_taken_out_without_following_links() {
        assert_eq!(
            absolute(Path::new("/a/./b/../c")).unwrap(),
            Path::new("/a/c")
        );
        assert_eq!(absolute(Path::new("/../..")).unwrap(), Path::new("/"));
    }

    #[test]
    fn a_path_in_quotes_is_taken_as_it_is() {
        assert_eq!(in_home("~/Sample/").unwrap(), "~/Sample");
        assert_eq!(in_home("~").unwrap(), "~/");
        assert!(in_home("~/../x").is_err());
        assert_eq!(in_home("/etc").unwrap_err().code, "bad-folder");
    }

    #[test]
    fn addresses_stay_as_they_are() {
        for address in [
            "https://example.org/amber/doma.toml",
            "git@example.org:me/doma.git",
        ] {
            assert_eq!(source(address).unwrap(), address);
        }
        assert!(
            source("profiles/amber")
                .unwrap()
                .ends_with("/profiles/amber")
        );
        assert_eq!(build("1.0").unwrap(), "1.0");
        assert!(build(".").unwrap().starts_with('/'));
    }
}
