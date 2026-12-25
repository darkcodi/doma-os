//! Where Settings finds files.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folders {
    pub home: PathBuf,
    /// The profile repository.
    pub profile: PathBuf,
    /// The pictures that come with Doma.
    pub wallpapers: PathBuf,
}

impl Folders {
    /// The usual places, or the ones that the environment names.
    pub fn from_env(wallpapers: PathBuf) -> Folders {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default();
        let profile = std::env::var_os("DOMA_PROFILE")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".config/doma"));
        Folders {
            home,
            profile,
            wallpapers,
        }
    }

    /// `~/Pictures/harbor.jpg` for a path in the home folder, and the whole path for any other.
    pub fn short(&self, path: &Path) -> String {
        match path.strip_prefix(&self.home) {
            Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
            Ok(rest) => format!("~/{}", rest.display()),
            Err(_) => path.display().to_string(),
        }
    }
}
