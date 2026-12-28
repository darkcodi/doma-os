//! How sizes and names are written, everywhere the same.

/// `1.4 GB`, as disks and files are labelled everywhere in Doma.
pub(crate) fn size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["bytes", "KB", "MB", "GB", "TB"];
    let (mut value, mut unit) = (bytes as f64, 0);
    while value >= 999.5 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    let tenths = (value * 10.0).round() / 10.0;
    if unit < 2 || value >= 9.95 || tenths.fract() == 0.0 {
        format!("{} {}", value.round(), UNITS[unit])
    } else {
        format!("{tenths:.1} {}", UNITS[unit])
    }
}

/// The part of a store path that people can read: `blender-5.2.3` from `/nix/store/<hash>-blender-5.2.3`.
pub(crate) fn package(path: &str) -> Option<&str> {
    let name = path.rsplit('/').next()?;
    let (hash, name) = name.split_at_checked(33)?;
    (hash.ends_with('-') && !name.is_empty()).then_some(name.strip_suffix(".drv").unwrap_or(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_as_on_the_box() {
        for (bytes, text) in [
            (0, "0 bytes"),
            (999_600, "1 MB"),
            (6_400_000_000, "6.4 GB"),
            (1_000_204_886_016, "1 TB"),
            (40_000_000_000, "40 GB"),
        ] {
            assert_eq!(size(bytes), text);
        }
    }

    #[test]
    fn packages_have_plain_names() {
        let path = format!("/nix/store/{}-blender-5.2.3", "a".repeat(32));
        assert_eq!(package(&path), Some("blender-5.2.3"));
        assert_eq!(package(&format!("{path}.drv")), Some("blender-5.2.3"));
        assert_eq!(package("/nix/store/short"), None);
    }
}
