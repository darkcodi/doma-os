//! The image that this app starts. It knows exactly one, that of its own version, by its size and SHA-256. There is no key
//! and no signature: whoever trusts this app trusts that image, and no other one starts.

use doma_download::Wanted;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Beside the program. `nix/try` writes it when the packages are made.
pub const FILE: &str = "image.toml";
/// One file in an archive for the kernel can't be larger.
const LARGEST: u64 = u32::MAX as u64;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct Image {
    /// Of Doma, such as `0.2.3`.
    pub version: String,
    pub address: String,
    pub size: u64,
    pub sha256: String,
}

impl Image {
    /// From the folder with the program.
    pub fn read(folder: &Path) -> Result<Image, String> {
        let file = folder.join(FILE);
        let said = |error: &dyn std::fmt::Display| format!("{}: {error}", file.display());
        let text = std::fs::read_to_string(&file).map_err(|error| said(&error))?;
        let image: Image = toml::from_str(&text).map_err(|error| said(&error))?;
        let is_name = |c: char| c.is_ascii_alphanumeric() || ".-".contains(c);
        if image.sha256.len() != 64 || !image.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(said(&"this is no SHA-256"));
        }
        if image.version.is_empty() || !image.version.chars().all(is_name) {
            return Err(said(&"this is no version"));
        }
        if image.size == 0 || image.size >= LARGEST {
            return Err(said(&"an image can't have this size"));
        }
        Ok(image)
    }

    /// Its name in the folder with the downloads.
    pub fn name(&self) -> String {
        format!("doma-{}.iso", self.version)
    }

    pub fn wanted(&self) -> Wanted {
        Wanted {
            addresses: vec![self.address.clone()],
            size: self.size,
            sha256: self.sha256.clone(),
        }
    }

    /// Bytes of memory that this takes. As in `nix/iso/start-from-linux.sh`: memory holds the image twice for a moment,
    /// once packed as it was loaded.
    pub fn memory(&self) -> u64 {
        (self.size + 2_500_000_000).max(2 * self.size + 700_000_000)
    }

    /// And so many of them have to be free before.
    pub fn free_memory(&self) -> u64 {
        self.size + 500_000_000
    }

    /// Room on the disk that starting takes for a moment, beside the download.
    pub fn room(&self) -> u64 {
        self.size + 500_000_000
    }
}
