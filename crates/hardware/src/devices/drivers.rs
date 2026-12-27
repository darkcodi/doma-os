//! The drivers that Linux has: which one would fit a device, and in which file each one is.

use super::{Device, Problem, State};
use crate::files::Files;
use std::collections::BTreeMap;

/// The folder with the modules of the running kernel.
pub(super) struct Modules<'a> {
    files: &'a Files,
    folder: Option<String>,
}

impl Modules<'_> {
    pub(super) fn of<'a>(files: &'a Files, linux: &str) -> Modules<'a> {
        // NixOS has them with the system that was started. An update puts other ones into the current system.
        let places = [
            "run/booted-system/kernel-modules/lib/modules",
            "run/current-system/kernel-modules/lib/modules",
            "lib/modules",
        ];
        let folders = places.iter().map(|place| format!("{place}/{linux}"));
        let mut folders = folders.filter(|folder| files.has(format!("{folder}/modules.dep")));
        Modules {
            files,
            folder: folders.next(),
        }
    }

    fn read(&self, name: &str) -> String {
        let text = self.folder.as_ref().and_then(|folder| {
            let path = format!("{folder}/{name}");
            self.files.read(path)
        });
        text.unwrap_or_default()
    }

    /// Writes down in which file each driver is.
    pub(super) fn find(&self, all: &mut [Device]) {
        let list = self.read("modules.dep");
        // `kernel/drivers/net/e1000e/e1000e.ko.xz: …`, with the modules that it needs behind it
        let files = list.lines().filter_map(|line| {
            let path = line.split(':').next()?;
            let name = path.rsplit('/').next()?.split(".ko").next()?;
            Some((name.replace('-', "_"), path))
        });
        let files: BTreeMap<String, &str> = files.collect();
        let folder = self.folder.as_deref().unwrap_or_default();
        for driver in all.iter_mut().filter_map(|device| device.driver.as_mut()) {
            let file = driver.module.as_ref().and_then(|module| files.get(module));
            driver.file = file.map(|file| format!("/{folder}/{file}"));
        }
    }

    /// Modules that say they are for this device.
    fn fitting<'l>(&self, list: &'l str, device: &str) -> Vec<&'l str> {
        let fits = list.lines().filter_map(|line| {
            let (pattern, module) = line.strip_prefix("alias ")?.rsplit_once(' ')?;
            matches(pattern.as_bytes(), device.as_bytes()).then_some(module)
        });
        fits.collect()
    }
}

/// Finds out why a device has no driver.
pub(super) fn explain(files: &Files, modules: &Modules, all: &mut [Device]) {
    let mut without = all
        .iter_mut()
        .filter(|device| device.wants.is_some())
        .peekable();
    if without.peek().is_none() {
        return;
    }
    let list = modules.read("modules.alias");
    for device in without {
        let wants = device.wants.take().unwrap_or_default();
        let fitting = modules.fitting(&list, &wants);
        let is_loaded =
            |module: &&&str| files.has(format!("sys/module/{}", module.replace('-', "_")));
        let running = fitting.iter().find(is_loaded);
        device.state = State::Problem(match (running, fitting.first()) {
            (Some(driver), _) => Problem::Failed {
                driver: driver.to_string(),
                error: None,
            },
            (None, Some(driver)) => Problem::NotLoaded {
                driver: driver.to_string(),
            },
            (None, None) => continue,
        });
    }
}

/// Whether a text fits a pattern with `*`, `?` and `[0-9]`, as in the lists of the kernel.
fn matches(pattern: &[u8], text: &[u8]) -> bool {
    let (mut p, mut t) = (0, 0);
    // Where the last `*` was, and how much of the text it has taken.
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        let step = match pattern.get(p) {
            Some(b'*') => {
                star = Some((p, t));
                p += 1;
                continue;
            }
            Some(b'?') => Some(1),
            Some(b'[') => one_of(&pattern[p..], text[t]),
            Some(byte) if *byte == text[t] => Some(1),
            _ => None,
        };
        match (step, star) {
            (Some(length), _) => {
                p += length;
                t += 1;
            }
            (None, Some((at, taken))) => {
                star = Some((at, taken + 1));
                p = at + 1;
                t = taken + 1;
            }
            (None, None) => return false,
        }
    }
    pattern[p..].iter().all(|byte| *byte == b'*')
}

/// `[1-48]` at the start of the pattern: how long it is, if this letter is in it.
fn one_of(pattern: &[u8], letter: u8) -> Option<usize> {
    let end = pattern.iter().position(|byte| *byte == b']')?;
    let mut inside = &pattern[1..end];
    while let [first, rest @ ..] = inside {
        let (last, rest) = match rest {
            [b'-', last, rest @ ..] => (last, rest),
            _ => (first, rest),
        };
        if (*first..=*last).contains(&letter) {
            return Some(end + 1);
        }
        inside = rest;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::matches;

    #[test]
    fn a_pattern_fits_as_in_the_kernel() {
        let fits = |pattern: &str, text: &str| matches(pattern.as_bytes(), text.as_bytes());
        let wifi = "pci:v00008086d000024F3sv00008086sd00001130bc02sc80i00";
        assert!(fits("pci:v00008086d000024F3sv*sd*bc*sc*i*", wifi));
        assert!(!fits("pci:v00008086d000024F4sv*sd*bc*sc*i*", wifi));
        assert!(!fits("pci:v00008086d000024F3sv*sd*bc*sc*i01", wifi));
        assert!(fits("pci:v*d*sv*sd*bc02sc80i*", wifi));
        assert!(fits("usb:v138Ap00[0-9A]?d*", "usb:v138Ap0090d0164"));
        assert!(!fits("usb:v138Ap00[0-8A]?d*", "usb:v138Ap0090d0164"));
        assert!(!fits("usb:[", "usb:v"));
    }
}
