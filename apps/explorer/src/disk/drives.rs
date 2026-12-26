//! Removable drives, as Explorer shows them.

use crate::words;
use std::path::PathBuf;

/// A drive that can be taken out, or a part of one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drive {
    /// The system's name for it. Stays the same while the drive is there.
    pub id: String,
    /// What its owner called it. Empty if it has no name.
    pub label: String,
    pub size: u64,
    /// Where its files are. `None` until somebody opens it.
    pub mounted: Option<PathBuf>,
    /// Encrypted, and nobody has given the password yet.
    pub locked: bool,
    /// The name of its icon: `usb`, `sd-card` or `disc`.
    pub icon: &'static str,
}

impl Drive {
    pub fn title(&self) -> String {
        if self.label.trim().is_empty() {
            format!("{} drive", words::size(self.size))
        } else {
            crate::home::shown(self.label.trim().as_ref())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drive_without_a_name_goes_by_its_size() {
        let mut drive = Drive {
            id: "sda1".into(),
            label: " ".into(),
            size: 32_000_000_000,
            mounted: None,
            locked: false,
            icon: "usb",
        };
        assert_eq!(drive.title(), "32 GB drive");
        drive.label = "STICK\n".into();
        assert_eq!(drive.title(), "STICK");
    }
}
