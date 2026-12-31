//! What the window asks of the system.
//!
//! Every method may take long and runs beside the window. It reports through its [`Job`], and stops soon after the job
//! was cancelled. Only [`Engine::install`] writes to a disk of the computer.

use crate::model::Confirmed;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};
use zeroize::Zeroizing;

/// A passphrase, a password or a recovery key. It is wiped when it goes, and never shows up in a log or in saved state.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Secret(Zeroizing<String>);

impl Secret {
    pub fn new(text: impl Into<String>) -> Secret {
        Secret(Zeroizing::new(text.into()))
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    /// The text itself, for the one who needs it.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(if self.is_empty() {
            "Secret(empty)"
        } else {
            "Secret(…)"
        })
    }
}

/// Why something didn't work, in sentences for the owner.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Trouble {
    pub kind: TroubleKind,
    /// What happened, as one sentence.
    pub message: String,
    /// What to do about it. May be empty.
    pub fix: String,
    /// The last lines of a log, for **Show details**. May be empty.
    pub details: String,
}

impl Trouble {
    pub fn new(kind: TroubleKind, message: impl Into<String>, fix: impl Into<String>) -> Trouble {
        Trouble {
            kind,
            message: message.into(),
            fix: fix.into(),
            details: String::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TroubleKind {
    #[default]
    Other,
    /// No connection, or it broke.
    Network,
    /// The Git host doesn't know the key yet.
    UnknownKey,
    /// That isn't the passphrase, the password or the recovery key.
    WrongSecret,
    /// What was asked about isn't there any more, such as a disk that was pulled out.
    Gone,
    Cancelled,
}

/// How far a job is.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Progress {
    /// What is happening right now, such as `Checking Blender`.
    pub text: String,
    /// 0 to 100, or `None` while nobody knows.
    pub percent: Option<u8>,
}

/// Goes along with every request: a way to report, and a way to be stopped.
#[derive(Clone)]
pub struct Job {
    stopping: Arc<Mutex<Stopping>>,
    report: Arc<dyn Fn(Report) + Send + Sync>,
}

#[derive(Default)]
struct Stopping {
    stopped: bool,
    tell: Option<Box<dyn FnOnce() + Send>>,
}

/// What a job says while it runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Report {
    Progress(Progress),
    /// The installation has arrived at this step.
    Step(Step, Progress),
    /// From now on the disk isn't what it was.
    DiskChanged,
}

impl Job {
    pub fn new(report: impl Fn(Report) + Send + Sync + 'static) -> Job {
        Job {
            stopping: Arc::default(),
            report: Arc::new(report),
        }
    }

    pub fn stop(&self) {
        let tell = {
            let mut stopping = self.stopping();
            stopping.stopped = true;
            stopping.tell.take()
        };
        if let Some(tell) = tell {
            tell();
        }
    }

    pub fn is_stopped(&self) -> bool {
        self.stopping().stopped
    }

    /// For an engine that waits for somebody else: called once when the job is stopped, at once if it was already.
    pub fn on_stop(&self, tell: impl FnOnce() + Send + 'static) {
        let mut stopping = self.stopping();
        if stopping.stopped {
            drop(stopping);
            tell();
        } else {
            stopping.tell = Some(Box::new(tell));
        }
    }

    pub fn report(&self, report: Report) {
        (self.report)(report);
    }

    fn stopping(&self) -> std::sync::MutexGuard<'_, Stopping> {
        self.stopping.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The three steps that write.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Step {
    /// 5. Partition the disk.
    Partition,
    /// 6. Hardware settings, account, host keys.
    SetUp,
    /// 7. The system and the files of the profile.
    Install,
}

/// Step 1. One line for each thing Doma needs.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Hardware {
    /// Maker and model, such as `Lenovo ThinkPad T460s`.
    pub model: String,
    pub checks: Vec<Check>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    /// A stable name for tests, such as `secure-boot`.
    pub key: String,
    /// Such as `Secure Boot`.
    pub name: String,
    /// Such as `Off`.
    pub found: String,
    pub verdict: Verdict,
    /// What to do about it. Empty if all is well.
    pub fix: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Verdict {
    Fine,
    /// Doma works, and something doesn't.
    Careful,
    /// Doma can't be installed like this.
    Stops,
}

/// The drive that the installer was started from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Drive {
    pub offer: Offer,
    /// Bytes that have to be downloaded. 0 on an offline drive.
    pub missing: u64,
}

/// A desktop that can be installed.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Offer {
    #[serde(default)]
    pub independent: bool,
    /// Such as `Animation studio`.
    pub name: String,
    /// The Doma build it was made with.
    pub build: String,
    /// What each new computer gets.
    pub apps: Vec<App>,
    /// It is the owner's own repository, so this computer takes the place of one in it.
    pub own: bool,
    pub computers: Vec<Computer>,
    /// The login name in the profile.
    pub login: Option<String>,
    pub full_name: Option<String>,
    /// The keyboard layouts as the profile writes them, such as `us,de`.
    pub layouts: String,
    /// The zone in the profile, before the owner chooses another.
    pub time_zone: String,
    /// Passwords and encrypted files in the repository, which the recovery key opens.
    pub locked_secrets: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct App {
    /// The name in nixpkgs.
    pub name: String,
    pub title: String,
}

/// One of the computers in a profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Computer {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub login: Option<String>,
    #[serde(default)]
    pub full_name: Option<String>,
    #[serde(default)]
    pub locked_secrets: bool,
    pub name: String,
    pub apps: Vec<App>,
    /// It can have keyboard layouts of its own.
    pub layouts: String,
    /// The zone in the profile, before the owner chooses another.
    pub time_zone: String,
    /// Such as `Last change 12 December`. May be empty.
    pub detail: String,
}

/// A version in the owner's repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Version {
    pub id: String,
    pub message: String,
    pub computer: String,
    /// For people, such as `Monday 18:40`.
    pub when: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Disk {
    /// A path that stays the same, below `/dev/disk/by-id`. The engine finds the disk by it again before it writes.
    pub id: String,
    /// Such as `Samsung SSD 980`.
    pub model: String,
    pub bytes: u64,
    /// What is on it now.
    pub parts: Vec<Part>,
    /// Why Doma can't go there, such as `Doma runs from this drive`.
    pub refused: Option<String>,
    /// It can be pulled out.
    pub removable: bool,
}

/// A piece of a disk, now or afterwards.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Part {
    /// Such as `Windows` or `Doma`.
    pub name: String,
    pub bytes: u64,
    /// Such as `Start files` or `Encrypted. Apps, settings and your files`.
    pub detail: String,
    /// Nothing is there.
    pub free: bool,
}

/// What the disk will look like.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Plan {
    pub parts: Vec<Part>,
}

/// Which desktop goes onto the computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Desktop {
    Drive,
    Repository { address: String, version: String },
}

/// Which computer this is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Which {
    /// The first computer of a setup. It gets everything in it, except these apps.
    New { name: String, without: Vec<String> },
    /// Takes the place of the computer with this name, and gets its setup.
    Known { name: String },
}

impl Which {
    pub fn name(&self) -> &str {
        match self {
            Which::New { name, .. } | Which::Known { name } => name,
        }
    }
}

/// What to verify in step 2. It depends on the computer, because each has apps of its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wanted {
    pub desktop: Desktop,
    pub which: Which,
    /// The keyboard layouts, if the owner has chosen others than the desktop has.
    pub keyboard: Option<String>,
    /// The time zone the owner chose or confirmed, including UTC.
    pub time_zone: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub full_name: String,
    pub login: String,
    pub password: Secret,
}

/// Everything the three writing steps need. Only the model can make one, after the owner's confirmation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order {
    pub wanted: Wanted,
    pub account: Account,
    /// The disk to erase, as it was shown. If it isn't that one any more, the engine refuses.
    pub disk: Disk,
    /// `None` leaves the disk unencrypted, as the owner decided.
    pub passphrase: Option<Secret>,
    pub recovery_key: Option<Secret>,
    /// Put this installation into the owner's repository.
    pub push: bool,
    /// The 24 words, if the entries of Doma Keys come along.
    pub keys: Option<Secret>,
    pub(crate) confirmed: Confirmed,
}

/// The entries of Doma Keys in the owner's repository, before anything of them is taken.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct KeysThere {
    pub entries: usize,
    /// Who has written them last, and when, in words. Both are empty if nobody knows.
    pub by: String,
    pub when: String,
    pub computers: Vec<String>,
    /// Otherwise a stranger could have put them there.
    pub is_vouched: bool,
}

/// How it ended.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Installed {
    /// The passwords and encrypted files stay locked until the owner types in the recovery key.
    pub locked: bool,
    /// Files that weren't copied, because another one has the same name.
    pub skipped: Vec<String>,
    /// Other things that the owner should know.
    pub notes: Vec<String>,
}

pub trait Engine: Send + Sync {
    /// Step 1.
    fn check_hardware(&self, job: &Job) -> Result<Hardware, Trouble>;
    /// Reads what is on the drive, without checking all of it.
    fn read_drive(&self, job: &Job) -> Result<Drive, Trouble>;
    /// The public half of the key for the Git host, made on first use.
    fn git_key(&self, job: &Job) -> Result<String, Trouble>;
    /// The versions in the owner's repository, the newest first. With the 24 words, the Git host may let this computer in before it knows
    /// its key.
    fn versions(
        &self,
        address: &str,
        words: Option<&Secret>,
        job: &Job,
    ) -> Result<Vec<Version>, Trouble>;
    /// What these words show of the entries of Doma Keys in that repository. `None` if there are none.
    fn keys(&self, words: &Secret, job: &Job) -> Result<Option<KeysThere>, Trouble>;
    fn read_version(&self, address: &str, version: &str, job: &Job) -> Result<Offer, Trouble>;
    /// Step 2. Checks everything that is needed, and downloads what is missing to the free space of the drive.
    /// Goes on where it was stopped the last time.
    fn verify(&self, wanted: &Wanted, job: &Job) -> Result<(), Trouble>;
    /// Whether this recovery key opens the secrets.
    fn try_recovery_key(&self, wanted: &Wanted, key: &Secret, job: &Job) -> Result<(), Trouble>;
    fn disks(&self, job: &Job) -> Result<Vec<Disk>, Trouble>;
    /// Step 3. Works out the plan. Writes nothing.
    fn plan(&self, disk: &Disk, encrypted: bool, job: &Job) -> Result<Plan, Trouble>;
    /// Steps 5 to 7. The only one that writes.
    fn install(&self, order: &Order, job: &Job) -> Result<Installed, Trouble>;
    fn restart(&self, job: &Job) -> Result<(), Trouble>;
}
