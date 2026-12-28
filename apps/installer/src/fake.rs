//! A computer that exists only in memory. Nothing here touches a disk, a network or a real service.
//!
//! Tests answer late, refuse or vanish through [`Script`]. On a virtual screen, `doma-installer moving` starts with one of the
//! [`scenario`]s.

use crate::engine::*;
use doma_platform::network::{FakeNetwork, Security};
use std::collections::{BTreeMap, VecDeque};
use std::sync::Mutex;
use std::time::Duration;

/// The passphrase that opens the files on the drive, the recovery key and the Wi-Fi password.
pub const FILES_PASSPHRASE: &str = "lighthouse keeper paints blue";
pub const RECOVERY_KEY: &str = "harbor lamp robot violin";
pub const WIFI_PASSWORD: &str = "atelier2026";
pub const GIT_KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOm3YtQx1f8Kp0wJb7nZ4sR2vDc6eHgTqLuXyA9w9wQa doma@thinkpad-t460s";
const GB: u64 = 1_000_000_000;

#[derive(Debug, Clone)]
pub struct Script {
    /// How long one piece of a job takes.
    pub pace: Duration,
    pub hardware: Hardware,
    pub drive: Drive,
    /// What the drive offers once the files on it are open.
    pub with_files: Option<Offer>,
    /// What the repository offers, whichever version is asked for.
    pub repository: Offer,
    pub versions: Vec<Version>,
    pub disks: Vec<Disk>,
    /// Troubles for a method such as `verify`, used up one by one, in order.
    pub refuse: BTreeMap<&'static str, VecDeque<Trouble>>,
    /// The thread that works on one of these ends without an answer.
    pub vanish: Vec<&'static str>,
    /// The step in which the installation fails, and why.
    pub fail_in: Option<(Step, Trouble)>,
    pub code: Option<String>,
}

impl Default for Script {
    fn default() -> Script {
        Script {
            pace: Duration::ZERO,
            hardware: hardware(),
            drive: drive(someone_elses()),
            with_files: None,
            repository: own(),
            versions: versions(),
            disks: disks(),
            refuse: BTreeMap::new(),
            vanish: Vec::new(),
            fail_in: None,
            code: None,
        }
    }
}

/// What a virtual screen starts with, by name.
pub fn scenario(name: &str) -> Option<Script> {
    let mut script = Script {
        pace: Duration::from_millis(120),
        ..Script::default()
    };
    match name {
        // Somebody else's desktop on a full drive.
        "offline" => {}
        // The owner moves to a new laptop, with files, and the repository among them.
        "moving" => {
            script.drive.files = Some(LockedFiles {
                encrypted: true,
                bytes: 41_300_000_000,
            });
            script.with_files = Some(own());
            script.code = Some("4821 0937 5566".into());
        }
        "lightweight" => script.drive.missing = 6_400_000_000,
        "repository" => script.code = Some("4821 0937 5566".into()),
        // Its owner types on a German keyboard, and the drive has an American one.
        "repository-german" => {
            script.repository.layouts = "de,us".into();
            for computer in &mut script.repository.computers {
                computer.layouts = "de,us".into();
            }
        }
        "secure-boot" => {
            let check = &mut script.hardware.checks[1];
            check.found = "On".into();
            check.verdict = Verdict::Stops;
            check.fix =
                "Turn it off in the computer's firmware, usually with F1, F2 or Del at the start."
                    .into();
        }
        "no-disk" => script.disks.retain(|disk| disk.refused.is_some()),
        "broken" => {
            let mut trouble = Trouble::new(
                TroubleKind::Other,
                "The disk stopped answering while the system was copied.",
                "Check its cable, or choose another disk.",
            );
            trouble.details = "copying path '/nix/store/…-blender-5.2.3'\nerror: writing to file: Input/output error\nnvme0n1: I/O error, dev nvme0n1, sector 812646400 op 0x1:(WRITE)".into();
            script.fail_in = Some((Step::Install, trouble));
        }
        "damaged" => {
            let trouble = Trouble::new(
                TroubleKind::Other,
                "Blender on the drive is damaged.",
                "Write the image to the drive again, or use another drive.",
            );
            script.refuse.insert("verify", VecDeque::from([trouble]));
        }
        // Names and lists that are longer than any window.
        "long" => {
            let offer = &mut script.drive.offer;
            offer.name = "The complete animation, sound and print studio of the Harbor Museum, spring edition".into();
            offer.apps = (1..=400)
                .map(|n| App {
                    name: format!("package-{n}"),
                    title: format!("Package {n} with a rather long title"),
                })
                .collect();
            script.disks[0].model =
                "WesternDigital Ultrastar DC HC580 WUH722424ALE6L4 Enterprise".into();
            for n in 1..30 {
                script.disks.push(Disk {
                    id: format!("/dev/disk/by-id/usb-{n}"),
                    model: format!("USB disk {n}"),
                    ..disks()[1].clone()
                });
            }
        }
        _ => return None,
    }
    Some(script)
}

#[derive(Default)]
pub struct FakeComputer {
    pub script: Mutex<Script>,
    /// Every call, such as `verify`.
    pub calls: Mutex<Vec<String>>,
    /// The disks that were written to.
    pub written: Mutex<Vec<String>>,
    /// What was verified last. Without it, nothing is installed.
    verified: Mutex<Option<Wanted>>,
    /// As in the real installer, these steps take turns.
    working: Mutex<()>,
}

impl FakeComputer {
    pub fn new(script: Script) -> FakeComputer {
        FakeComputer {
            script: Mutex::new(script),
            ..FakeComputer::default()
        }
    }

    fn script(&self) -> Script {
        lock(&self.script).clone()
    }

    fn call(&self, name: &'static str, job: &Job) -> Result<Script, Trouble> {
        lock(&self.calls).push(name.into());
        let script = self.script();
        if script.vanish.contains(&name) {
            // Ends the thread without a message in the log of a test that wants exactly this.
            std::panic::resume_unwind(Box::new(name));
        }
        wait(&script, job)?;
        let trouble = lock(&self.script)
            .refuse
            .get_mut(name)
            .and_then(VecDeque::pop_front);
        trouble.map_or(Ok(script), Err)
    }

    /// Reports from 0 to 100, and stops when it is told to.
    fn work(
        &self,
        script: &Script,
        job: &Job,
        pieces: &[&str],
        say: impl Fn(Progress),
    ) -> Result<(), Trouble> {
        for (at, piece) in pieces.iter().enumerate() {
            let percent = u8::try_from(at * 100 / pieces.len()).ok();
            say(Progress {
                text: piece.to_string(),
                percent,
            });
            wait(script, job)?;
        }
        Ok(())
    }
}

fn wait(script: &Script, job: &Job) -> Result<(), Trouble> {
    std::thread::sleep(script.pace);
    if job.is_stopped() {
        Err(Trouble {
            kind: TroubleKind::Cancelled,
            ..Trouble::default()
        })
    } else {
        Ok(())
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Engine for FakeComputer {
    fn check_hardware(&self, job: &Job) -> Result<Hardware, Trouble> {
        Ok(self.call("check_hardware", job)?.hardware)
    }
    fn read_drive(&self, job: &Job) -> Result<Drive, Trouble> {
        Ok(self.call("read_drive", job)?.drive)
    }
    fn git_key(&self, job: &Job) -> Result<String, Trouble> {
        self.call("git_key", job)?;
        Ok(GIT_KEY.into())
    }
    fn versions(&self, _: &str, job: &Job) -> Result<Vec<Version>, Trouble> {
        let _turn = lock(&self.working);
        let script = self.call("versions", job)?;
        *lock(&self.verified) = None;
        Ok(script.versions)
    }
    fn read_version(&self, _: &str, _: &str, job: &Job) -> Result<Offer, Trouble> {
        Ok(self.call("read_version", job)?.repository)
    }
    fn verify(&self, wanted: &Wanted, job: &Job) -> Result<(), Trouble> {
        let _turn = lock(&self.working);
        let script = self.call("verify", job)?;
        *lock(&self.verified) = None;
        let far = script.drive.missing > 0 || matches!(wanted.desktop, Desktop::Repository { .. });
        let verb = if far { "Downloading" } else { "Checking" };
        let pieces: Vec<String> = [
            "the system",
            "drivers",
            "Firefox",
            "Blender",
            "Inkscape",
            "the wallpaper",
        ]
        .iter()
        .flat_map(|part| [format!("{verb} {part}"), format!("{verb} {part}")])
        .collect();
        let pieces: Vec<&str> = pieces.iter().map(String::as_str).collect();
        self.work(&script, job, &pieces, |progress| {
            job.report(Report::Progress(progress))
        })?;
        *lock(&self.verified) = Some(wanted.clone());
        Ok(())
    }
    fn open_files(&self, passphrase: Option<&Secret>, job: &Job) -> Result<OpenedFiles, Trouble> {
        self.call("open_files", job)?;
        if let Some(passphrase) = passphrase {
            right(passphrase, FILES_PASSPHRASE, "That isn't the passphrase.")?;
        }
        let mut script = lock(&self.script);
        if let Some(offer) = script.with_files.take() {
            script.drive.offer = offer;
            *lock(&self.verified) = None;
        }
        Ok(OpenedFiles {
            count: 2318,
            bytes: script.drive.files.map_or(0, |files| files.bytes),
        })
    }
    fn try_recovery_key(&self, _: &Wanted, key: &Secret, job: &Job) -> Result<(), Trouble> {
        self.call("try_recovery_key", job)?;
        right(key, RECOVERY_KEY, "That isn't the recovery key.")
    }
    fn disks(&self, job: &Job) -> Result<Vec<Disk>, Trouble> {
        Ok(self.call("disks", job)?.disks)
    }
    fn plan(&self, disk: &Disk, encrypted: bool, job: &Job) -> Result<Plan, Trouble> {
        self.call("plan", job)?;
        Ok(plan(disk, encrypted))
    }
    fn install(&self, order: &Order, job: &Job) -> Result<Installed, Trouble> {
        let script = self.call("install", job)?;
        if lock(&self.verified).as_ref() != Some(&order.wanted) {
            return Err(Trouble::new(
                TroubleKind::Other,
                "This desktop hasn't been verified yet. No disk has been changed.",
                "Go back to that step.",
            ));
        }
        let steps: [(Step, &[&str]); 3] = [
            (
                Step::Partition,
                &[
                    "Erasing the disk",
                    "Encrypting it",
                    "Making the file system",
                ],
            ),
            (
                Step::SetUp,
                &[
                    "Looking at the hardware",
                    "Making the account",
                    "Making new keys",
                ],
            ),
            (
                Step::Install,
                &[
                    "Copying the system",
                    "Copying Firefox",
                    "Copying Blender",
                    "Copying your files",
                    "Writing the boot menu",
                ],
            ),
        ];
        for (step, pieces) in steps {
            for (at, piece) in pieces.iter().enumerate() {
                let percent = u8::try_from(at * 100 / pieces.len()).ok();
                job.report(Report::Step(
                    step,
                    Progress {
                        text: piece.to_string(),
                        percent,
                    },
                ));
                wait(&script, job)?;
                if step == Step::Partition && at == 0 {
                    lock(&self.written).push(order.disk.id.clone());
                    job.report(Report::DiskChanged);
                }
                if let Some((failing, trouble)) = &script.fail_in
                    && *failing == step
                    && at == pieces.len() / 2
                {
                    return Err(trouble.clone());
                }
            }
        }
        Ok(Installed {
            code: script.code.filter(|_| order.recovery_key.is_none()),
            temporary: if order.take_files {
                vec!["Renders/night-pass.mp4".into()]
            } else {
                vec![]
            },
            ..Installed::default()
        })
    }
    fn restart(&self, job: &Job) -> Result<(), Trouble> {
        self.call("restart", job).map(drop)
    }
}

fn right(given: &Secret, expected: &str, wrong: &str) -> Result<(), Trouble> {
    if given.expose() == expected {
        Ok(())
    } else {
        Err(Trouble::new(TroubleKind::WrongSecret, wrong, "Try again."))
    }
}

pub fn hardware() -> Hardware {
    let check = |key: &str, name: &str, found: &str, verdict| Check {
        key: key.into(),
        name: name.into(),
        found: found.into(),
        verdict,
        fix: String::new(),
    };
    let mut hardware = Hardware {
        model: "Lenovo ThinkPad T460s".into(),
        checks: vec![
            check("start", "Start", "UEFI", Verdict::Fine),
            check("secure-boot", "Secure Boot", "Off", Verdict::Fine),
            check(
                "processor",
                "Processor",
                "Intel Core i5-6300U, 64 bit",
                Verdict::Fine,
            ),
            check("memory", "Memory", "12 GB", Verdict::Fine),
            check(
                "graphics",
                "Graphics",
                "Intel HD Graphics 520",
                Verdict::Fine,
            ),
            check(
                "graphics-2",
                "Second graphics chip",
                "NVIDIA GeForce 930M",
                Verdict::Careful,
            ),
            check("wifi", "Wi-Fi", "Intel Wireless 8260", Verdict::Fine),
            check("disk", "Disks", "1 that Doma fits on", Verdict::Fine),
        ],
    };
    hardware.checks[5].fix = "Doma leaves it unused.".into();
    hardware
}

pub fn app(name: &str, title: &str) -> App {
    App {
        name: name.into(),
        title: title.into(),
    }
}

fn apps() -> Vec<App> {
    vec![
        app("firefox", "Firefox"),
        app("gimp", "GIMP"),
        app("inkscape", "Inkscape"),
        app("libreoffice", "LibreOffice"),
        app("thunderbird", "Thunderbird"),
        app("vlc", "VLC"),
    ]
}

/// A desktop from somebody else.
pub fn someone_elses() -> Offer {
    let mut apps = apps();
    apps.insert(1, app("blender", "Blender"));
    Offer {
        name: "Animation studio".into(),
        build: "1.0".into(),
        apps,
        layouts: "us".into(),
        ..Offer::default()
    }
}

/// The owner's own profile, with two computers in it.
pub fn own() -> Offer {
    let with = |extra: Option<App>| apps().into_iter().chain(extra).collect();
    Offer {
        name: "Animation studio".into(),
        build: "1.0".into(),
        apps: apps(),
        own: true,
        computers: vec![
            Computer {
                name: "desktop".into(),
                apps: with(Some(app("blender", "Blender"))),
                layouts: "us".into(),
                detail: "Last change today 09:12".into(),
            },
            Computer {
                name: "thinkpad".into(),
                apps: with(None),
                layouts: "us".into(),
                detail: "Last change Monday 08:05".into(),
            },
        ],
        login: Some("ana".into()),
        full_name: Some("Ana".into()),
        layouts: "us".into(),
        locked_secrets: true,
    }
}

pub fn versions() -> Vec<Version> {
    [
        ("9f3c1d2", "Warmer evenings", "desktop", "Today 09:12"),
        ("41b7e90", "Firefox and printing", "desktop", "Monday 18:40"),
        ("c08d5aa", "System update", "thinkpad", "Monday 08:05"),
        ("7e1f004", "Plain blue wallpaper", "desktop", "12 Dec 21:17"),
        ("d52a9b3", "Terminal shortcut", "desktop", "30 Nov 15:33"),
        ("02c6f18", "Start fresh", "desktop", "30 Nov 14:02"),
    ]
    .map(|(id, message, computer, when)| Version {
        id: id.into(),
        message: message.into(),
        computer: computer.into(),
        when: when.into(),
    })
    .to_vec()
}

pub fn disks() -> Vec<Disk> {
    let part = |name: &str, bytes, free| Part {
        name: name.into(),
        bytes,
        detail: String::new(),
        free,
    };
    vec![
        Disk {
            id: "/dev/disk/by-id/nvme-Samsung_SSD_980_1TB_S649NL0T901284".into(),
            model: "Samsung SSD 980".into(),
            bytes: 1_000_204_886_016,
            parts: vec![
                part("Windows start files", GB / 10, false),
                part("Windows", 611 * GB, false),
                part("Free", 388 * GB, true),
            ],
            refused: None,
            removable: false,
        },
        Disk {
            id: "/dev/disk/by-id/usb-SanDisk_Extreme_4C530001".into(),
            model: "SanDisk Extreme".into(),
            bytes: 64 * GB,
            parts: vec![part("Doma", 21 * GB, false), part("Free", 43 * GB, true)],
            refused: Some("Doma runs from this drive".into()),
            removable: true,
        },
        Disk {
            id: "/dev/disk/by-id/mmc-SD16G_0x1f3c".into(),
            model: "SD card".into(),
            bytes: 16 * GB,
            parts: vec![part("Camera", 16 * GB, false)],
            refused: Some("Too small. Doma needs 40 GB".into()),
            removable: true,
        },
    ]
}

pub fn plan(disk: &Disk, encrypted: bool) -> Plan {
    let detail = if encrypted {
        "Encrypted. Doma, your apps and your files"
    } else {
        "Doma, your apps and your files"
    };
    Plan {
        parts: vec![
            Part {
                name: "Start".into(),
                bytes: GB,
                detail: "Kernels and the boot menu".into(),
                free: false,
            },
            Part {
                name: "Doma".into(),
                bytes: disk.bytes.saturating_sub(GB),
                detail: detail.into(),
                free: false,
            },
        ],
    }
}

/// The networks in reach, as in the design. Nobody is connected yet.
pub fn networks() -> FakeNetwork {
    let network = FakeNetwork::new();
    network.router("Atelier", Security::Password, Some(WIFI_PASSWORD), 3);
    network.router("Atelier Guests", Security::Password, Some("welcome-in"), 2);
    network.router("Harbor Cafe", Security::Open, None, 1);
    network.router("Lindqvist", Security::Password, Some("not-for-you"), 1);
    network.router("Printer-7F20", Security::Open, None, 0);
    network
}

/// An offline drive with this desktop.
pub fn drive(offer: Offer) -> Drive {
    Drive {
        offer,
        missing: 0,
        files: None,
    }
}
