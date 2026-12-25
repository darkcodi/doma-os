//! The programs a preview is made of. In Doma they are all part of the build, and tests name others.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Programs {
    /// The virtual machine itself.
    pub qemu: PathBuf,
    /// Hands folders of this computer to it.
    pub virtiofsd: PathBuf,
    /// Shows virtiofsd a store that has only the paths it may hand over.
    pub bwrap: PathBuf,
    /// Connects the machine to your network, without any rights.
    pub passt: PathBuf,
    /// Knows which store paths belong together.
    pub nix: PathBuf,
}

impl Default for Programs {
    /// Looks at `DOMA_QEMU`, `DOMA_VIRTIOFSD`, `DOMA_BWRAP`, `DOMA_PASST` and `DOMA_NIX`, and then along `PATH`.
    fn default() -> Programs {
        let find = |variable: &str, name: &str| match std::env::var_os(variable) {
            Some(path) if !path.is_empty() => path.into(),
            _ => PathBuf::from(name),
        };
        let mut virtiofsd = find("DOMA_VIRTIOFSD", "virtiofsd");
        // Most distributions keep it out of the way. Doma is developed on them, too.
        let elsewhere = Path::new("/usr/libexec/virtiofsd");
        if virtiofsd == Path::new("virtiofsd") && elsewhere.exists() {
            virtiofsd = elsewhere.into();
        }
        Programs {
            qemu: find(
                "DOMA_QEMU",
                match cfg!(target_arch = "aarch64") {
                    true => "qemu-system-aarch64",
                    false => "qemu-system-x86_64",
                },
            ),
            virtiofsd,
            bwrap: find("DOMA_BWRAP", "bwrap"),
            passt: find("DOMA_PASST", "passt"),
            nix: find("DOMA_NIX", "nix"),
        }
    }
}
