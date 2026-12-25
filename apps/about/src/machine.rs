//! What this computer is, for the lines below the version: `desktop, 16 cores, 64 GB` and `Radeon, two displays`.
//!
//! It is read once when the window opens, from files the kernel makes up. That takes a moment when a graphics card
//! sleeps, so it happens beside the interface.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Machine {
    /// Real cores, not the threads on them.
    pub cores: usize,
    /// In bytes, as the kernel counts it.
    pub memory: u64,
    pub graphics: Vec<Graphics>,
    /// Displays that are plugged in.
    pub displays: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Graphics {
    Radeon,
    Intel,
    Nvidia,
    /// In a virtual machine.
    Virtual,
}

impl Graphics {
    fn name(self) -> &'static str {
        match self {
            Graphics::Radeon => "Radeon",
            Graphics::Intel => "Intel",
            Graphics::Nvidia => "NVIDIA",
            Graphics::Virtual => "Virtual",
        }
    }
}

fn read(path: &Path) -> Option<String> {
    Some(fs::read_to_string(path).ok()?.trim().to_string())
}

fn names(folder: &Path) -> Vec<String> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let mut names: Vec<String> = entries
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    names.sort();
    names
}

fn is_numbered(name: &str, start: &str) -> bool {
    let rest = name.strip_prefix(start);
    rest.is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
}

impl Machine {
    pub fn look() -> Machine {
        Machine::at(Path::new("/"))
    }

    fn at(root: &Path) -> Machine {
        let cpus = root.join("sys/devices/system/cpu");
        let cores: BTreeSet<(String, String)> = names(&cpus)
            .iter()
            .filter(|name| is_numbered(name, "cpu"))
            .filter_map(|name| {
                let at = cpus.join(name).join("topology");
                let package = read(&at.join("physical_package_id"))?;
                Some((package, read(&at.join("core_id"))?))
            })
            .collect();
        let memory = read(&root.join("proc/meminfo")).and_then(|text| {
            let line = text.lines().find_map(|l| l.strip_prefix("MemTotal:"))?;
            let kib: u64 = line.trim().strip_suffix("kB")?.trim().parse().ok()?;
            Some(kib * 1024)
        });
        let cards = root.join("sys/class/drm");
        let mut graphics = BTreeSet::new();
        let mut displays = 0;
        for name in names(&cards) {
            if is_numbered(&name, "card") {
                graphics.extend(
                    match read(&cards.join(&name).join("device/vendor")).as_deref() {
                        Some("0x1002") => Some(Graphics::Radeon),
                        Some("0x8086") => Some(Graphics::Intel),
                        Some("0x10de") => Some(Graphics::Nvidia),
                        Some("0x1af4" | "0x1234") => Some(Graphics::Virtual),
                        _ => None,
                    },
                );
            } else if read(&cards.join(&name).join("status")).as_deref() == Some("connected") {
                displays += 1;
            }
        }
        Machine {
            cores: match cores.len() {
                0 => std::thread::available_parallelism().map_or(0, |n| n.get()),
                n => n,
            },
            memory: memory.unwrap_or(0),
            graphics: graphics.into_iter().collect(),
            displays,
        }
    }

    /// `desktop, 16 cores, 64 GB`
    pub fn computer(&self, name: Option<&str>) -> String {
        let mut parts: Vec<String> = name.map(doma_share::words::plain).into_iter().collect();
        match self.cores {
            0 => {}
            1 => parts.push("1 core".into()),
            n => parts.push(format!("{n} cores")),
        }
        if self.memory > 0 {
            parts.push(format!("{} GB", memory_as_sold(self.memory)));
        }
        parts.join(", ")
    }

    /// `Radeon, two displays`
    pub fn graphics(&self) -> String {
        let names: Vec<&str> = self.graphics.iter().map(|g| g.name()).collect();
        let mut parts = Vec::new();
        if !names.is_empty() {
            parts.push(names.join(" and "));
        }
        parts.extend(match self.displays {
            0 => None,
            1 => Some("one display".to_string()),
            2 => Some("two displays".into()),
            3 => Some("three displays".into()),
            n => Some(format!("{n} displays")),
        });
        match parts.is_empty() {
            true => "Drawn in software".into(),
            false => parts.join(", "),
        }
    }
}

/// The kernel keeps a part for itself, so a computer sold with 64 GB says 62.7. This is the number on the box.
fn memory_as_sold(bytes: u64) -> u64 {
    let gib = bytes as f64 / (1u64 << 30) as f64;
    // Memory comes in powers of two, or three quarters of one: 24, 48, 96.
    let mut sizes = (0..=12).flat_map(|n| [1u64 << n, 3 << n]);
    let mut best: Option<u64> = None;
    for size in sizes.by_ref() {
        // A graphics chip without memory of its own can take up to a tenth.
        if size as f64 >= gib && size as f64 * 0.88 <= gib {
            best = Some(best.map_or(size, |b| b.min(size)));
        }
    }
    best.unwrap_or(gib.round().max(1.0) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn computer(files: &[(&str, &str)]) -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        for (path, text) in files {
            let path = root.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        root
    }

    #[test]
    fn reads_like_in_the_mock() {
        let cpu = "sys/devices/system/cpu";
        let mut files = Vec::new();
        for n in 0..32 {
            let at = format!("{cpu}/cpu{n}/topology");
            files.push((format!("{at}/core_id"), format!("{}\n", n % 16)));
            files.push((format!("{at}/physical_package_id"), "0\n".into()));
        }
        files.push((format!("{cpu}/cpufreq/policy"), "x".into()));
        files.push((
            "proc/meminfo".into(),
            "MemTotal:       65715508 kB\nMemFree: 1 kB\n".into(),
        ));
        let drm = "sys/class/drm";
        files.push((format!("{drm}/card1/device/vendor"), "0x1002\n".into()));
        for (name, status) in [
            ("DP-1", "connected"),
            ("DP-2", "connected"),
            ("HDMI-A-1", "disconnected"),
        ] {
            files.push((format!("{drm}/card1-{name}/status"), format!("{status}\n")));
        }
        let files: Vec<(&str, &str)> = files
            .iter()
            .map(|(p, t)| (p.as_str(), t.as_str()))
            .collect();
        let root = computer(&files);
        let machine = Machine::at(root.path());
        assert_eq!(
            machine.computer(Some("desktop")),
            "desktop, 16 cores, 64 GB"
        );
        assert_eq!(machine.graphics(), "Radeon, two displays");
    }

    #[test]
    fn a_computer_that_says_nothing_is_no_problem() {
        let root = computer(&[]);
        let machine = Machine::at(root.path());
        assert!(machine.cores > 0);
        assert_eq!(machine.graphics(), "Drawn in software");
        assert_eq!(Machine::default().computer(None), "");
    }

    #[test]
    fn memory_is_the_number_on_the_box() {
        for (kib, gb) in [
            (65_715_508, 64),
            (32_768_000, 32),
            (7_987_000, 8),
            (24_500_000, 24),
            (2_030_000, 2),
        ] {
            assert_eq!(memory_as_sold(kib * 1024), gb);
        }
    }
}
