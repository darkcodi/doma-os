//! What the kernel says about devices while it starts and later: files that a driver wanted, and why one gave up.

use super::{Device, Problem, State};
use crate::files::Files;
use rustix::fs::{Mode, OFlags, open};
use rustix::io::Errno;

/// Everything the kernel has said since it started, or as much of it as is kept. `None` if this user may not read it.
pub fn kernel_log() -> Option<String> {
    from_the_kernel().or_else(|| super::journal::messages(&Files::here()))
}

fn from_the_kernel() -> Option<String> {
    let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let log = open("/dev/kmsg", flags, Mode::empty()).ok()?;
    let mut text = String::new();
    // No message is longer.
    let mut message = [0; 8192];
    loop {
        match rustix::io::read(&log, &mut message) {
            Ok(length) => text.extend(said(&String::from_utf8_lossy(&message[..length]))),
            // An old message went while we read. The next one is there.
            Err(Errno::PIPE | Errno::INTR) => {}
            Err(Errno::AGAIN) => return Some(text),
            Err(_) => return (!text.is_empty()).then_some(text),
        }
    }
}

/// `6,339,5140900,-;usb 1-9: new device`, and maybe more lines about it. Programs can write there, too, and those don't count.
fn said(message: &str) -> Option<String> {
    let (about, rest) = message.split_once(';')?;
    let from: u32 = about.split(',').next()?.parse().ok()?;
    (from >> 3 == 0).then(|| format!("{}\n", rest.lines().next().unwrap_or_default()))
}

pub(super) struct Log {
    lines: Vec<String>,
}

/// Whether a message is about this one: `iwlwifi 0000:04:00.0: …`, `Bluetooth: hci0: …`.
fn is_about(line: &str, name: &str) -> bool {
    line.match_indices(name).any(|(at, _)| {
        let before = line[..at].chars().next_back();
        let after = line[at + name.len()..].chars().next();
        matches!(before, None | Some(' ' | ':')) && matches!(after, None | Some(' ' | ':'))
    })
}

fn names_a_file(word: &str) -> bool {
    let ends = [
        ".ucode", ".bin", ".fw", ".sfi", ".ddc", ".hcd", ".sbin", ".pnvm", ".img", ".mbn",
    ];
    ends.iter().any(|end| word.ends_with(end))
}

/// The number behind `error`, without the minus.
fn error(line: &str) -> Option<i32> {
    let (_, number) = line.rsplit_once("error ")?;
    let number: String = number
        .trim_start_matches('-')
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    number.parse().ok()
}

impl Log {
    pub(super) fn new(text: &str) -> Log {
        let lines = text.lines().map(str::to_owned).collect();
        Log { lines }
    }

    /// Adds what the kernel said about a device.
    pub(super) fn about(&self, device: &mut Device) {
        let called = &device.called;
        let lines = self.lines.iter();
        let lines = lines.filter(|line| called.iter().any(|name| is_about(line, name)));
        let mut loaded: Vec<String> = Vec::new();
        let mut missing = None;
        let mut gave_up = None;
        for line in lines {
            let low = line.to_lowercase();
            // probe with driver iwlwifi failed with error -110, probe of 0000:04:00.0 failed with error -2
            if low.contains("probe ") && low.contains(" failed with error") {
                gave_up = error(&low);
            }
            if !low.contains("firmware") && !low.contains("ucode") {
                continue;
            }
            let words = line.split([' ', ',', '(', ')', '"', '\'']);
            let mut files = words
                .map(|word| word.trim_end_matches(['.', ':']))
                .filter(|w| names_a_file(w));
            let file = files.next();
            if low.contains("fail") || low.contains("error") || low.contains("no suitable") {
                // Many drivers ask for the newest file first, and go on with an older one.
                missing = file
                    .map(str::to_owned)
                    .or(missing)
                    .filter(|_| loaded.is_empty());
            } else if low.contains("load") || low.contains("found") {
                missing = None;
                loaded.extend(file.map(str::to_owned));
                loaded.dedup();
            }
        }
        if let State::Problem(Problem::Failed { error, .. }) = &mut device.state {
            *error = gave_up;
        }
        if let Some(driver) = &mut device.driver {
            driver.firmware = loaded;
        }
        let is_open = match &device.state {
            State::Problem(Problem::Failed { .. }) | State::Works | State::Off { .. } => true,
            _ => false,
        };
        let is_open =
            is_open || matches!(&device.state, State::Problem(Problem::NoFirmware { .. }));
        if let Some(file) = missing.filter(|_| is_open) {
            device.state = State::Problem(Problem::NoFirmware { file });
        }
    }

    /// Ports with something in them that never said what it is, as the name that a device there would have: `1-4`.
    pub(super) fn unrecognized(&self) -> Vec<String> {
        let mut silent: Vec<String> = Vec::new();
        for line in &self.lines {
            // usb usb1-port4: unable to enumerate USB device, usb 1-6-port2: unable to enumerate USB device
            if let Some((port, _)) = line.split_once(": unable to enumerate USB device") {
                let port = port.rsplit(' ').next().unwrap_or_default();
                let name = match port.split_once("-port") {
                    Some((hub, port)) => match hub.strip_prefix("usb") {
                        Some(bus) => format!("{bus}-{port}"),
                        None => format!("{hub}.{port}"),
                    },
                    None => continue,
                };
                silent.retain(|other| *other != name);
                silent.push(name);
            } else if line.contains(": USB disconnect") || line.contains(": New USB device found") {
                silent.retain(|name| !is_about(line, name));
            }
        }
        silent
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_kernel_itself_counts() {
        let usb = "6,339,5140900,-;usb 1-9: new device\n SUBSYSTEM=usb\n";
        assert_eq!(said(usb).as_deref(), Some("usb 1-9: new device\n"));
        assert_eq!(said("30,340,5140901,-;systemd[1]: hello\n"), None);
        assert_eq!(said("nonsense"), None);
    }

    #[test]
    fn a_message_is_about_the_device_that_it_names() {
        assert!(is_about("iwlwifi 0000:04:00.0: loaded", "0000:04:00.0"));
        assert!(is_about("Bluetooth: hci0: Found", "hci0"));
        assert!(!is_about("usb 1-91: new device", "1-9"));
        assert!(!is_about("usb 1-9.1: new device", "1-9"));
    }

    #[test]
    fn what_never_said_its_name_is_noticed_until_it_goes() {
        let failed = "usb 1-4: device descriptor read/64, error -71\nusb usb1-port4: unable to enumerate USB device\n";
        assert_eq!(Log::new(failed).unrecognized(), ["1-4"]);
        let behind_a_hub = "usb 1-6-port2: unable to enumerate USB device\n";
        assert_eq!(Log::new(behind_a_hub).unrecognized(), ["1-6.2"]);
        let again = format!("{failed}usb 1-4: New USB device found, idVendor=046d\n");
        assert!(Log::new(&again).unrecognized().is_empty());
    }
}
