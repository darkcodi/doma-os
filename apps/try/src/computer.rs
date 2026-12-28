//! What this computer is, as far as it counts for starting Doma from memory, and what is in the way. Everything is read from
//! `/proc`, `/sys` and the disk, and nothing is changed.

use crate::image::Image;
use crate::words::{gigabytes, whole_gigabytes};
use doma_download::part_of;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// Where things are. Tests have a made-up computer in a folder.
#[derive(Debug, Clone)]
pub struct Places {
    pub root: PathBuf,
    /// The image is downloaded to here.
    pub downloads: PathBuf,
    /// For the moment before the start. It has to be on a disk, because memory is what there is least of.
    pub work: PathBuf,
}

impl Places {
    /// Of this computer.
    pub fn here() -> Places {
        let set = |name: &str| std::env::var_os(name).map(PathBuf::from);
        let cache = set("XDG_CACHE_HOME").filter(|folder| folder.is_absolute());
        let cache = cache.or_else(|| Some(std::env::home_dir()?.join(".cache")));
        Places {
            root: "/".into(),
            downloads: cache.unwrap_or("/var/tmp".into()).join("doma-try"),
            work: "/var/tmp".into(),
        }
    }

    fn read(&self, path: &str) -> Option<String> {
        let read = std::fs::read(self.root.join(path)).ok()?;
        Some(String::from_utf8_lossy(&read).trim().to_owned())
    }

    /// Whether a program is there. Those for the administrator aren't in everybody's `PATH`.
    fn has_program(&self, name: &str) -> bool {
        const FOLDERS: [&str; 6] = [
            "usr/bin",
            "usr/sbin",
            "bin",
            "sbin",
            "run/wrappers/bin",
            "run/current-system/sw/bin",
        ];
        FOLDERS
            .iter()
            .any(|folder| self.root.join(folder).join(name).exists())
    }
}

/// Whether this Linux lets another system start from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handover {
    Allowed,
    /// Somebody turned it off, or this kernel can't do it.
    Off,
    /// The program that does it is missing.
    NoKexec,
    /// Nothing here can ask for the password.
    NoPkexec,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Computer {
    /// `Intel` or `AMD`, or empty.
    pub maker: String,
    pub fits: bool,
    pub memory: u64,
    pub free_memory: u64,
    pub uefi: bool,
    pub secure_boot: bool,
    pub handover: Handover,
    /// Free where it is needed, and how much has to be there.
    pub room: u64,
    pub needs_room: u64,
}

impl Computer {
    pub fn read(places: &Places, image: &Image) -> Computer {
        let memory = places.read("proc/meminfo").unwrap_or_default();
        let memory = |name: &str| -> u64 {
            let line = memory
                .lines()
                .find_map(|line| line.strip_prefix(name)?.strip_prefix(':'));
            let number = line.and_then(|line| line.split_whitespace().next());
            number.and_then(|n| n.parse().ok()).unwrap_or(0) * 1024
        };
        let processor = places.read("proc/cpuinfo").unwrap_or_default();
        let maker = match &processor {
            text if text.contains("GenuineIntel") => "Intel",
            text if text.contains("AuthenticAMD") => "AMD",
            _ => "",
        };
        let kind = places.read("proc/sys/kernel/arch");
        let secure = places
            .root
            .join("sys/firmware/efi/efivars/SecureBoot-8be4df61-93ca-11d2-aa0d-00e098032b8c");
        // Four bytes about the variable, and then its own one.
        let secure = std::fs::read(secure).ok();
        let (room, needs_room) = room(places, image);
        Computer {
            maker: maker.into(),
            fits: kind.is_none_or(|kind| kind == "x86_64"),
            memory: memory("MemTotal"),
            free_memory: memory("MemAvailable"),
            uefi: places.root.join("sys/firmware/efi").is_dir(),
            secure_boot: secure.is_some_and(|bytes| bytes.get(4) == Some(&1)),
            handover: handover(places),
            room,
            needs_room,
        }
    }
}

fn handover(places: &Places) -> Handover {
    let is = |path: &str, value: &str| places.read(path).is_some_and(|text| text == value);
    let locked = places.read("sys/kernel/security/lockdown");
    if is("proc/sys/kernel/kexec_load_disabled", "1")
        || is("proc/sys/kernel/kexec_load_limit_reboot", "0")
        || locked.is_some_and(|text| !text.is_empty() && !text.contains("[none]"))
        // The kernel was made without it.
        || !places.root.join("sys/kernel/kexec_loaded").exists()
    {
        Handover::Off
    } else if !places.has_program("pkexec") {
        Handover::NoPkexec
    } else if !places.has_program("kexec") {
        Handover::NoKexec
    } else {
        Handover::Allowed
    }
}

/// What is free and what has to be, where it is tightest. The download and the start may need the same disk.
fn room(places: &Places, image: &Image) -> (u64, u64) {
    let file = places.downloads.join(image.name());
    let size = |path: &Path| std::fs::metadata(path).map_or(0, |file| file.len());
    let have = size(&file).max(size(&part_of(&file))).min(image.size);
    let (downloads, work) = (there(&places.downloads), there(&places.work));
    let number = |path: &Path| std::fs::metadata(path).map(|folder| folder.dev()).ok();
    let missing = image.size - have;
    if number(downloads) == number(work) {
        return (free(work), missing + image.room());
    }
    let both = [(free(work), image.room()), (free(downloads), missing)];
    let short = |(free, needs): &&(u64, u64)| needs > free;
    *both.iter().find(short).unwrap_or(&both[1])
}

/// The folder, or the first one above that is there already.
fn there(folder: &Path) -> &Path {
    folder
        .ancestors()
        .find(|folder| folder.is_dir())
        .unwrap_or(Path::new("/"))
}

fn free(folder: &Path) -> u64 {
    rustix::fs::statvfs(folder).map_or(0, |disk| disk.f_bavail * disk.f_frsize)
}

/// One line of the list on the second page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub id: &'static str,
    pub name: &'static str,
    pub value: String,
    pub is_fine: bool,
}

/// What a button on the second page does about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Help {
    /// Restart into the settings of the firmware.
    Settings,
    UsbDrive,
    LookAgain,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Obstacle {
    pub words: String,
    pub help: Option<Help>,
}

/// Everything that was looked at, also what is fine.
pub fn checks(computer: &Computer, image: &Image) -> Vec<Check> {
    let line = |id, name, wrong: Option<String>, fine: String| Check {
        id,
        name,
        is_fine: wrong.is_none(),
        value: wrong.unwrap_or(fine),
    };
    let processor = match computer.maker.as_str() {
        "" => "64 bits".into(),
        maker => format!("{maker}, 64 bits"),
    };
    let memory = if computer.memory < image.memory() {
        let (has, needs) = (gigabytes(computer.memory), gigabytes(image.memory()));
        Some(format!("{has}, and Doma needs {needs}"))
    } else if computer.free_memory < image.free_memory() {
        let (free, needs) = (
            gigabytes(computer.free_memory),
            gigabytes(image.free_memory()),
        );
        Some(format!("Only {free} are free, and Doma needs {needs}"))
    } else {
        None
    };
    let handover = match computer.handover {
        Handover::Allowed => None,
        Handover::Off => Some("Not allowed"),
        Handover::NoKexec => Some("The program kexec is missing"),
        Handover::NoPkexec => Some("The program pkexec is missing"),
    };
    let room = (computer.room < computer.needs_room).then(|| {
        let (has, needs) = (gigabytes(computer.room), gigabytes(computer.needs_room));
        format!("{has}, and Doma needs {needs}")
    });
    let not = |fits: bool, words: &str| (!fits).then(|| words.to_owned());
    vec![
        line(
            "processor",
            "Processor",
            not(computer.fits, "Not from Intel or AMD"),
            processor,
        ),
        line("memory", "Memory", memory, whole_gigabytes(computer.memory)),
        match computer.uefi {
            true => line(
                "secure-boot",
                "Secure Boot",
                not(!computer.secure_boot, "On, and Doma can't start with it"),
                "Off".into(),
            ),
            false => line(
                "uefi",
                "UEFI",
                not(false, "Off, and Doma can't start without it"),
                String::new(),
            ),
        },
        line(
            "handover",
            "Start from this Linux",
            handover.map(String::from),
            "Allowed".into(),
        ),
        line(
            "room",
            "Room on the disk",
            room,
            whole_gigabytes(computer.room),
        ),
    ]
}

/// What is in the way, and what helps. What matters most comes first.
pub fn obstacles(computer: &Computer, image: &Image) -> Vec<Obstacle> {
    let obstacle = |words: &str, help| Obstacle {
        words: words.into(),
        help,
    };
    if !computer.fits {
        let words = "Doma needs a processor from Intel or AMD with 64 bits. A USB drive wouldn't help either.";
        return vec![obstacle(words, None)];
    }
    let mut all = Vec::new();
    if !computer.uefi {
        all.push(obstacle(
            "This computer started without UEFI. You can turn it on in the settings that the computer has before it starts, often under Boot. This Linux may not start any more then.",
            None,
        ));
    } else if computer.secure_boot {
        all.push(obstacle(
            "You can turn off Secure Boot in the settings that the computer has before it starts, often under Security or Boot.",
            Some(Help::Settings),
        ));
    }
    if computer.memory < image.memory() {
        all.push(obstacle(
            "Doma can start from a USB drive instead.",
            Some(Help::UsbDrive),
        ));
    } else if computer.free_memory < image.free_memory() {
        all.push(obstacle(
            "Close other programs, and then look again.",
            Some(Help::LookAgain),
        ));
    }
    match computer.handover {
        Handover::Allowed => {}
        Handover::Off => all.push(obstacle(
            "Whoever made this Linux or looks after it has turned that off. Doma can start from a USB drive instead.",
            Some(Help::UsbDrive),
        )),
        Handover::NoKexec => all.push(obstacle(
            "Install the package kexec-tools, and then look again.",
            Some(Help::LookAgain),
        )),
        Handover::NoPkexec => all.push(obstacle(
            "It asks for your password. Install the package pkexec or polkit, and then look again.",
            Some(Help::LookAgain),
        )),
    }
    if computer.room < computer.needs_room {
        all.push(obstacle(
            "Delete something that you don't need, and then look again.",
            Some(Help::LookAgain),
        ));
    }
    all
}
