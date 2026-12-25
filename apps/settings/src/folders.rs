//! Where Settings finds files.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folders {
    pub home: PathBuf,
    /// The profile repository.
    pub profile: PathBuf,
    /// For Doma's own wallpapers as files. Can be made again at any time.
    pub cache: PathBuf,
}

impl Folders {
    /// The usual places, or the ones that the environment names.
    pub fn from_env() -> Folders {
        let named = |name| {
            let folder = std::env::var_os(name).map(PathBuf::from);
            folder.filter(|folder| folder.is_absolute())
        };
        let home = named("HOME").unwrap_or_else(|| "/".into());
        Folders {
            profile: named("DOMA_PROFILE").unwrap_or_else(|| home.join(".config/doma")),
            cache: named("XDG_CACHE_HOME")
                .unwrap_or_else(|| home.join(".cache"))
                .join("doma/wallpapers"),
            home,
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
