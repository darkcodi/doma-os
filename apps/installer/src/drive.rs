//! **Write to USB** in Share. Writing to a whole drive needs all rights, which the profile service doesn't have.
//!
//! `doma-installer --write-image <drive> <image> <SHA-256>` runs as root. The drive is its name in `/dev/disk/by-id`. Each
//! line of the answer is a [`Line`]. When its standard input closes, whoever asked is gone, and it stops.

use doma_installer::{Error, Job, Kind, Places, Report, Result, usb};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};

/// The first argument for this.
pub const WRITE: &str = "--write-image";
/// Where Explorer opens what is on a drive.
const OPENED: [&str; 3] = ["/run/media/", "/media/", "/mnt/"];

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Line {
    pub text: String,
    pub percent: Option<u8>,
    /// It ended here, and this is why.
    #[serde(default)]
    pub failed: bool,
}

fn say(text: String, percent: Option<u8>, failed: bool) {
    let line = Line {
        text,
        percent,
        failed,
    };
    if let Ok(line) = serde_json::to_string(&line) {
        // Nobody may be listening any more, and then there is nobody to tell.
        let _ = writeln!(std::io::stdout(), "{line}");
    }
}

pub fn write(drive: &std::ffi::OsStr, image: &Path, checksum: &std::ffi::OsStr) -> ExitCode {
    let job = Job::new(|report| {
        if let Report::Progress(progress) = report {
            say(progress.text, progress.percent, false);
        }
    });
    let stop = job.clone();
    std::thread::spawn(move || {
        let _ = std::io::stdin().read_to_end(&mut Vec::new());
        stop.stop();
    });
    match go(drive, image, checksum, &job) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            say(
                format!("{} {}", error.message, error.fix).trim().to_owned(),
                None,
                true,
            );
            ExitCode::FAILURE
        }
    }
}

fn go(drive: &std::ffi::OsStr, image: &Path, checksum: &std::ffi::OsStr, job: &Job) -> Result<()> {
    let refused = |text: &str| Error::new(Kind::Refused, text, "");
    if !rustix::process::geteuid().is_root() {
        return Err(refused("Writing to a drive needs all rights."));
    }
    let mut sum = [0; 32];
    let digits = checksum.to_str().filter(|text| text.len() == 64);
    let digits = digits.ok_or_else(|| refused("The checksum of the image is missing."))?;
    for (place, pair) in sum.iter_mut().zip(digits.as_bytes().chunks(2)) {
        let pair = std::str::from_utf8(pair).unwrap_or_default();
        *place = u8::from_str_radix(pair, 16).map_err(|_| refused("The checksum is wrong."))?;
    }
    let gone = || {
        Error::new(
            Kind::Gone,
            "The drive isn't there any more.",
            "Connect it again, and choose it once more.",
        )
    };
    let place = |path: &Path| std::fs::canonicalize(path).ok();
    let name = Path::new(drive);
    if name.components().count() != 1 {
        return Err(gone());
    }
    let device = place(&Path::new("/dev/disk/by-id").join(name)).ok_or_else(gone)?;
    close(&device);
    let places = Places::default();
    let drives = usb::drives(&places)?;
    let drive = drives
        .iter()
        .find(|drive| place(Path::new(&drive.id)).as_ref() == Some(&device))
        .ok_or_else(gone)?;
    usb::write(&places, drive, image, Some(sum), job)
}

/// Closes what the owner has open on the drive in Explorer. The owner has agreed to lose what is on it. If something still
/// uses it, it stays open, and [`usb::write`] says so.
fn close(device: &Path) {
    let Some(name) = device.file_name().and_then(|name| name.to_str()) else {
        return;
    };
    let mounts = std::fs::read_to_string("/proc/self/mounts").unwrap_or_default();
    for line in mounts.lines() {
        let mut words = line.split(' ');
        let (Some(source), Some(place)) = (words.next(), words.next()) else {
            continue;
        };
        let part = source.strip_prefix("/dev/").unwrap_or_default();
        let on_it = part == name
            || Path::new("/sys/class/block").join(name).join(part).is_dir() && !part.is_empty();
        if on_it && OPENED.iter().any(|folder| place.starts_with(folder)) {
            let _ = Command::new("umount")
                .arg("--")
                .arg(source)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .status();
        }
    }
}
