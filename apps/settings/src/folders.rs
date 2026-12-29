//! Where Control Panel finds files.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folders {
    pub home: PathBuf,
    /// The profile repository.
    pub profile: PathBuf,
}

impl Folders {
    /// The usual places, or the ones that the environment names.
    pub fn from_env() -> Folders {
        let named = |name| {
            let folder = std::env::var_os(name).map(PathBuf::from);
            folder.filter(|folder| folder.is_absolute())
        };
        let home = named("HOME").unwrap_or_else(|| "/".into());
        let root = named("DOMA_PROFILE").unwrap_or_else(|| home.join(".config/doma"));
        let local = named("DOMA_STATE")
            .unwrap_or_else(|| home.join(".local/state/doma"))
            .join("local.toml");
        Folders {
            profile: doma_profile::local_profile(&root, &local)
                .unwrap_or_else(|_| PathBuf::from("/dev/null/doma")),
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
