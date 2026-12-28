//! Stand-ins: a computer that isn't there, and a power that only writes down what it was asked for. On a virtual screen,
//! `doma-try secure-boot` is one of the [`scenario`]s.

use crate::computer::{Computer, Handover};
use crate::fetch::{Failed, News, Progress};
use crate::image::Image;
use crate::power::{Consent, Power, Session};
use crate::start::ENTRIES;
use crate::stop::Stop;
use crate::work::{Ended, Stage, Work};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

const GB: u64 = 1_000_000_000;

pub fn image() -> Image {
    Image {
        version: env!("CARGO_PKG_VERSION").into(),
        address: "https://example.org/doma.iso".into(),
        size: 1_900_000_000,
        sha256: "0".repeat(64),
    }
}

/// A laptop with 16 GB that has nothing in the way.
pub fn laptop() -> Computer {
    Computer {
        maker: "Intel".into(),
        fits: true,
        memory: 16_300_000_000,
        free_memory: 11 * GB,
        uefi: true,
        secure_boot: false,
        handover: Handover::Allowed,
        room: 118 * GB,
        needs_room: 4 * GB,
    }
}

/// Every thing that can be in the way, by a name.
pub fn scenario(name: &str) -> Option<Computer> {
    let fine = laptop();
    Some(match name {
        "fine" => fine,
        "arm" => Computer {
            maker: String::new(),
            fits: false,
            ..fine
        },
        "secure-boot" => Computer {
            secure_boot: true,
            ..fine
        },
        "no-uefi" => Computer {
            uefi: false,
            ..fine
        },
        "little-memory" => Computer {
            memory: 4 * GB,
            free_memory: 3 * GB,
            ..fine
        },
        "busy-memory" => Computer {
            free_memory: GB,
            ..fine
        },
        "turned-off" => Computer {
            handover: Handover::Off,
            ..fine
        },
        "no-kexec" => Computer {
            handover: Handover::NoKexec,
            ..fine
        },
        "no-pkexec" => Computer {
            handover: Handover::NoPkexec,
            ..fine
        },
        "full-disk" => Computer { room: GB, ..fine },
        "everything" => Computer {
            secure_boot: true,
            memory: 4 * GB,
            free_memory: GB,
            handover: Handover::Off,
            room: GB,
            ..fine
        },
        _ => return None,
    })
}

pub const SCENARIOS: [&str; 11] = [
    "fine",
    "arm",
    "secure-boot",
    "no-uefi",
    "little-memory",
    "busy-memory",
    "turned-off",
    "no-kexec",
    "no-pkexec",
    "full-disk",
    "everything",
];

/// What the window asks for, only pretended.
pub struct Pretended {
    pub image: Image,
    pub computer: Mutex<Computer>,
    pub last_time: Option<String>,
    /// How long each step takes.
    pub pace: Duration,
    /// Why the download breaks off, once.
    pub breaks: Mutex<Option<String>>,
    /// The download stays at 820 MB until it is stopped, for a picture.
    pub holds_download: bool,
    /// Starting ends so, or stays at this stage until it is stopped.
    pub ends: Result<Ended, Stage>,
    /// What it was asked for that would have changed something.
    pub asked: Mutex<Vec<String>>,
}

impl Pretended {
    pub fn new(computer: Computer) -> Pretended {
        Pretended {
            image: image(),
            computer: Mutex::new(computer),
            last_time: None,
            pace: Duration::ZERO,
            breaks: Mutex::default(),
            holds_download: false,
            ends: Ok(Ended::Started),
            asked: Mutex::default(),
        }
    }

    fn note(&self, what: impl Into<String>) {
        lock(&self.asked).push(what.into());
    }

    pub fn asked(&self) -> Vec<String> {
        lock(&self.asked).clone()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Longer than anybody waits.
const FOREVER: Duration = Duration::from_secs(24 * 3600);

impl Work for Pretended {
    fn image(&self) -> &Image {
        &self.image
    }

    fn look(&self) -> Computer {
        lock(&self.computer).clone()
    }

    fn last_time(&self) -> Option<String> {
        self.last_time.clone()
    }

    fn fetch(&self, stop: &Stop, say: &mut dyn FnMut(News)) -> Result<PathBuf, Failed> {
        self.note("fetch");
        let size = self.image.size;
        let at = |have: u64| {
            News::Arriving(Progress {
                have,
                size,
                left: Some(Duration::from_secs((size - have) / 6_000_000)),
            })
        };
        if self.holds_download {
            say(at(820_000_000));
            stop.pause(FOREVER);
            return Err(Failed::Stopped);
        }
        for part in 0..=20 {
            say(at(size / 20 * part));
            if part == 9
                && let Some(why) = lock(&self.breaks).take()
            {
                return Err(Failed::Because(why));
            }
            if !stop.pause(self.pace) {
                return Err(Failed::Stopped);
            }
        }
        say(News::Checking);
        match stop.pause(self.pace * 4) {
            true => Ok("/nowhere/doma.iso".into()),
            false => Err(Failed::Stopped),
        }
    }

    fn start(&self, _: Consent, _: &Path, stop: &Stop, say: &mut dyn FnMut(Stage)) -> Ended {
        self.note("start");
        let stages = std::iter::once(Stage::Password)
            .chain((0..=10).map(|part| Stage::Preparing(part * 10)))
            .chain([Stage::SigningOut, Stage::Loading, Stage::Starting]);
        for stage in stages {
            say(stage);
            let stays = self.ends == Err(stage);
            if !stop.pause(if stays { FOREVER } else { self.pace }) {
                return Ended::Stopped;
            }
        }
        self.ends.clone().unwrap_or(Ended::Started)
    }

    fn restart_into_settings(&self, _: Consent) -> Result<(), String> {
        self.note("restart into the settings");
        Ok(())
    }

    fn open(&self, address: &str) -> Result<(), String> {
        self.note(format!("open {address}"));
        Ok(())
    }
}

/// The dangerous part, which only writes down what it was asked for.
#[derive(Default)]
pub struct Written {
    pub done: Mutex<Vec<String>>,
    /// This doesn't work: `mount`, `load`, `hand-over`, `sign-out`.
    pub fails: Option<&'static str>,
    pub can_sign_out: bool,
    /// The session of the person. It is over once this stops.
    pub session: Stop,
    /// Happens while something is loaded.
    pub while_loading: Option<Stop>,
    /// What the archive began and ended with, and how long it was.
    pub archive: Mutex<Vec<u8>>,
}

impl Written {
    fn does(&self, what: &'static str, more: &str) -> io::Result<()> {
        lock(&self.done).push(format!("{what} {more}").trim().into());
        match self.fails {
            Some(fails) if fails == what => Err(io::Error::other("it is broken")),
            _ => Ok(()),
        }
    }

    pub fn done(&self) -> Vec<String> {
        lock(&self.done).clone()
    }
}

/// What the made-up image has in it.
pub const KERNEL: &[u8] = b"a kernel";
pub const INITRD: &[u8] = b"070701 and so on";

impl Power for Written {
    fn mount(&self, _: &Path, offset: u64, size: u64, at: &Path) -> io::Result<()> {
        self.does("mount", &format!("{offset} {size}"))?;
        std::fs::create_dir(at.join("boot"))?;
        std::fs::write(at.join("boot/kernel"), KERNEL)?;
        std::fs::write(at.join("boot/initrd"), INITRD)?;
        let entry = "[try]\nkernel = \"/boot/kernel\"\ninitrd = \"/boot/initrd\"\nwords = \"init=/doma quiet\"\n";
        std::fs::write(at.join(ENTRIES), entry)
    }

    fn unmount(&self, at: &Path) -> io::Result<()> {
        self.does("unmount", "")?;
        std::fs::remove_dir_all(at)?;
        std::fs::create_dir(at)
    }

    fn load(&self, _: &Consent, kernel: &Path, archive: &Path, words: &str) -> io::Result<()> {
        assert_eq!(std::fs::read(kernel)?, KERNEL);
        *lock(&self.archive) = std::fs::read(archive)?;
        if let Some(stop) = &self.while_loading {
            stop.now();
        }
        self.does("load", words)
    }

    fn unload(&self) -> io::Result<()> {
        self.does("unload", "")
    }

    fn wait_for_end(&self, process: u32) -> io::Result<()> {
        self.session.pause(FOREVER);
        self.does("signed-out", &process.to_string())
    }

    fn hand_over(&self, _: &Consent) -> io::Result<()> {
        self.does("hand-over", "")
    }
}

impl Session for Written {
    fn can_sign_out(&self) -> Option<u32> {
        self.can_sign_out.then_some(1234)
    }

    fn sign_out(&self, _: &Consent) -> io::Result<()> {
        self.does("sign-out", "")
    }

    fn restart_into_settings(&self, _: &Consent) -> io::Result<()> {
        self.does("restart-into-settings", "")
    }
}
