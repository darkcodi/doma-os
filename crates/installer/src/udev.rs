//! What udev knows about a device. Read from its own files, so nothing has to be started or asked.

use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Default, Clone)]
pub(crate) struct Record {
    /// Such as `disk/by-id/nvme-Samsung_SSD_980`, sorted.
    pub links: Vec<String>,
    values: BTreeMap<String, String>,
}

impl Record {
    /// `name` is `b259:0` for a disk and `+pci:0000:00:02.0` for a PCI device. Empty if udev knows nothing.
    pub fn read(folder: &Path, name: &str) -> Record {
        let text = std::fs::read(folder.join(name)).unwrap_or_default();
        let mut record = Record::default();
        for line in String::from_utf8_lossy(&text).lines() {
            if let Some(link) = line.strip_prefix("S:") {
                record.links.push(link.to_owned());
            } else if let Some((name, value)) = line
                .strip_prefix("E:")
                .and_then(|line| line.split_once('='))
            {
                record.values.insert(name.to_owned(), value.to_owned());
            }
        }
        record.links.sort();
        record
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.values
            .get(name)
            .map(|value| value.trim())
            .filter(|value| !value.is_empty())
    }

    /// A value whose special characters are written as `\x20`.
    pub fn decoded(&self, name: &str) -> Option<String> {
        let text = self.values.get(name)?;
        let mut bytes = Vec::with_capacity(text.len());
        let mut rest = text.as_bytes();
        while let [first, after @ ..] = rest {
            if let [b'\\', b'x', high, low, after @ ..] = rest
                && let (Some(high), Some(low)) =
                    ((*high as char).to_digit(16), (*low as char).to_digit(16))
            {
                bytes.push((high * 16 + low) as u8);
                rest = after;
            } else {
                bytes.push(*first);
                rest = after;
            }
        }
        shown(&String::from_utf8_lossy(&bytes))
    }
}

/// Text from a device, for the screen: one line, without anything that could rearrange the text around it. Anybody can
/// sell a drive with any name.
pub(crate) fn shown(text: &str) -> Option<String> {
    let odd = |c: char| {
        c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
    };
    let text: String = text.chars().map(|c| if odd(c) { ' ' } else { c }).collect();
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    (!text.is_empty()).then(|| text.chars().take(80).collect())
}

/// The first line of a small file in `/sys` or `/proc`.
pub(crate) fn line(path: &Path) -> Option<String> {
    let text = std::fs::read(path).ok()?;
    let text = String::from_utf8_lossy(&text);
    let text = text.lines().next()?.trim_matches(['\0', ' ']).to_owned();
    (!text.is_empty()).then_some(text)
}

pub(crate) fn number(path: &Path) -> Option<u64> {
    line(path)?.parse().ok()
}

/// The names in a folder, sorted. Empty if it isn't there.
pub(crate) fn names(folder: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let mut names: Vec<String> = entries
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    names.sort();
    names
}

/// The name of the driver that a device uses, as a kernel module.
pub(crate) fn module(device: &Path) -> Option<String> {
    let link = std::fs::canonicalize(device.join("driver/module")).ok()?;
    Some(link.file_name()?.to_str()?.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_udev_writes() {
        let folder = tempfile::tempdir().unwrap();
        let text = "S:disk/by-id/b\nS:disk/by-id/a\nE:ID_MODEL=Samsung SSD 980\nE:ID_MODEL_ENC=Extreme\\x20\\x20Pro\\x0a!\\x\nE:X=a=b\nV:1\n";
        std::fs::write(folder.path().join("b8:0"), text).unwrap();
        let record = Record::read(folder.path(), "b8:0");
        assert_eq!(record.links, ["disk/by-id/a", "disk/by-id/b"]);
        assert_eq!(record.get("ID_MODEL"), Some("Samsung SSD 980"));
        assert_eq!(
            record.decoded("ID_MODEL_ENC").as_deref(),
            Some("Extreme Pro !\\x")
        );
        assert_eq!(record.get("X"), Some("a=b"));
        assert_eq!(Record::read(folder.path(), "b9:9").get("X"), None);
    }

    #[test]
    fn a_name_cant_rearrange_the_screen() {
        assert_eq!(
            shown("USB\u{202e} ksiD\n\u{1b}[2J").as_deref(),
            Some("USB ksiD [2J")
        );
        assert_eq!(shown(" \0 "), None);
        assert_eq!(shown(&"x".repeat(500)).unwrap().len(), 80);
    }
}
