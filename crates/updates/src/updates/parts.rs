//! The parts of the system that people know by what they do, and what is inside a system.

use std::collections::{BTreeMap, BTreeSet};

/// A part of the system, with a name for people.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Part {
    /// As its files in the store are called.
    pub package: &'static str,
    /// Its names in nixpkgs. With several, the one counts whose version is installed.
    pub names: &'static [&'static str],
    pub title: &'static str,
}

macro_rules! parts {
    ($($package:literal $(= $name:literal)*: $title:literal,)*) => {
        &[$(Part { package: $package, names: &[$package, $($name),*], title: $title }),*]
    };
}

/// In the order of the list on the screen. A new version of anything else in the system is only worth a line if it closes
/// a security hole.
pub(super) const PARTS: &[Part] = parts! {
    "linux" = "linux_latest": "Kernel",
    "openssl": "Secure connections",
    "mesa": "Graphics",
    "pipewire": "Sound",
    "wireplumber": "Sound devices",
    "networkmanager": "Wi-Fi",
    "wpa_supplicant": "Wi-Fi sign-in",
    "bluez": "Bluetooth",
    "cups": "Printing",
    "openssh": "Remote sign-in",
    "tailscale": "Tailscale",
    "systemd": "System services",
    "linux-firmware": "Firmware of your devices",
    "glibc": "Basic system library",
    "ffmpeg" = "ffmpeg-headless": "Video formats",
    "xwayland": "Support for older apps",
    "fontconfig": "Fonts",
    "cryptsetup": "Disk encryption",
    "sudo": "Administrator rights",
    "curl": "Downloads",
    "git": "Git",
};

/// Everything a system is made of: the names of packages, each with the versions that are there.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Inside(BTreeMap<String, BTreeSet<String>>);

impl Inside {
    /// Takes the paths in the store that a system needs, as `nix path-info --recursive` lists them.
    pub fn of<'a>(paths: impl IntoIterator<Item = &'a str>) -> Inside {
        let mut inside: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for path in paths {
            let name = path.trim().rsplit('/').next().unwrap_or_default();
            // A store path has 32 letters and a dash before its name.
            let name = match name.split_at_checked(32) {
                Some((hash, rest)) if is_hash(hash) => rest.strip_prefix('-').unwrap_or(name),
                _ => name,
            };
            if let Some((package, version)) = split(name) {
                inside
                    .entry(package.into())
                    .or_default()
                    .insert(version.into());
            }
        }
        Inside(inside)
    }

    pub fn has(&self, package: &str) -> bool {
        self.0.contains_key(package)
    }

    pub fn has_version(&self, package: &str, version: &str) -> bool {
        self.0
            .get(package)
            .is_some_and(|versions| versions.contains(version))
    }

    pub fn versions(&self, package: &str) -> impl Iterator<Item = &str> {
        self.0
            .get(package)
            .into_iter()
            .flatten()
            .map(String::as_str)
    }

    /// The version of a package. If there are several, the last one by name that isn't a piece of another.
    pub fn version(&self, package: &str) -> Option<&str> {
        let is_piece = |version: &&str| {
            self.versions(package).any(|other| {
                let rest = version.strip_prefix(other);
                rest.is_some_and(|rest| rest.starts_with('-'))
            })
        };
        self.versions(package)
            .filter(|version| !is_piece(version))
            .last()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

fn is_hash(text: &str) -> bool {
    text.bytes()
        .all(|b| b.is_ascii_digit() || b.is_ascii_lowercase())
}

/// Packages can come in several pieces, and the name of a piece ends with what it is.
const PIECES: [&str; 14] = [
    "bin", "data", "debug", "dev", "devdoc", "doc", "info", "lib", "locales", "man", "modules",
    "out", "static", "terminfo",
];

/// `openssl-3.5.9-bin` is version 3.5.9 of openssl. The version begins at the first dash without a letter behind it, as in
/// Nix itself.
fn split(name: &str) -> Option<(&str, &str)> {
    let dash = name.char_indices().find(|(at, c)| {
        *c == '-' && name[at + 1..].starts_with(|next: char| next.is_ascii_digit())
    })?;
    let (package, version) = (&name[..dash.0], &name[dash.0 + 1..]);
    let version = match version.rsplit_once('-') {
        Some((version, piece)) if PIECES.contains(&piece) => version,
        _ => version,
    };
    (!package.is_empty()).then_some((package, version))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_system_says_what_is_inside() {
        let inside = Inside::of([
            "/nix/store/1zwi6bgrgmvrb4z318v1xwxyv4rm8fl6-openssl-3.5.9",
            "/nix/store/1zwi6bgrgmvrb4z318v1xwxyv4rm8fl7-openssl-3.5.9-bin\n",
            "/nix/store/1zwi6bgrgmvrb4z318v1xwxyv4rm8fl8-linux-6.18.70-modules",
            "/nix/store/1zwi6bgrgmvrb4z318v1xwxyv4rm8fl9-linux-firmware-20261207",
            "/nix/store/1zwi6bgrgmvrb4z318v1xwxyv4rm8fla-etc",
            "/nix/store/1zwi6bgrgmvrb4z318v1xwxyv4rm8flb-wpa_supplicant-2.12",
            "curl-8.18.0",
            "/nix/store/1zwi6bgrgmvrb4z318v1xwxyv4rm8flc-foot-1.28.0",
            "/nix/store/1zwi6bgrgmvrb4z318v1xwxyv4rm8fld-foot-1.28.0-themes",
            "",
            "-1",
            "/",
        ]);
        assert_eq!(inside.version("openssl"), Some("3.5.9"));
        assert_eq!(inside.version("linux"), Some("6.18.70"));
        assert_eq!(inside.version("linux-firmware"), Some("20261207"));
        assert_eq!(inside.version("wpa_supplicant"), Some("2.12"));
        assert_eq!(inside.version("curl"), Some("8.18.0"));
        assert_eq!(inside.version("foot"), Some("1.28.0"));
        assert_eq!(inside.versions("foot").count(), 2);
        assert!(!inside.has("etc"));
        assert!(!inside.has(""));
    }
}
