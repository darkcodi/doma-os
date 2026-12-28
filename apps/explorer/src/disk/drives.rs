//! Disks and drives, as Explorer shows them.

use crate::words;
use std::path::PathBuf;

/// What the disk with Doma on it is called.
pub const LOCAL_DISK: &str = "Local Disk";
/// The icon of a disk that stays in the computer.
const BUILT_IN: &str = "storage";

/// A disk or a drive, or a part of one.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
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
    /// The name of its icon: `usb`, `sd-card` or `disc`, and `storage` for one that is built in.
    pub icon: &'static str,
    /// Maker and model. Empty for one that says nothing.
    pub maker: String,
    /// Names the whole disk that this is a part of, such as `sda`. Empty if nobody knows.
    pub whole: String,
    /// Windows is on it.
    pub windows: bool,
}

impl Drive {
    /// The disk that Doma is on. All of Doma is on one file system, so there is one of these, however many folders are mounted
    /// from it.
    pub fn local(maker: String, whole: String) -> Drive {
        Drive {
            id: "/".into(),
            label: LOCAL_DISK.into(),
            mounted: Some("/".into()),
            icon: BUILT_IN,
            maker,
            whole,
            ..Drive::default()
        }
    }

    pub fn is_local(&self) -> bool {
        self.id == "/"
    }

    pub fn is_built_in(&self) -> bool {
        self.icon == BUILT_IN
    }

    /// What it is, in the words for everybody.
    pub fn kind(&self) -> &'static str {
        match self.icon {
            BUILT_IN => "Built-in disk",
            "sd-card" => "Memory card",
            "disc" => "Disc",
            _ => "USB drive",
        }
    }

    pub fn title(&self) -> String {
        let label = self.label.trim();
        match self.is_built_in() {
            _ if !label.is_empty() => crate::home::shown(label.as_ref()),
            // Windows gives itself no name.
            _ if self.windows => "Windows".into(),
            true => format!("{} disk", words::size(self.size)),
            false => format!("{} drive", words::size(self.size)),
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
            icon: "usb",
            ..Drive::default()
        };
        assert_eq!(drive.title(), "32 GB drive");
        drive.icon = "storage";
        assert_eq!(drive.title(), "32 GB disk");
        drive.windows = true;
        assert_eq!(drive.title(), "Windows");
        drive.label = "STICK\n".into();
        assert_eq!(drive.title(), "STICK");
    }
}
