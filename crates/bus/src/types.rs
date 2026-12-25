//! What travels over the bus as JSON.

use doma_profile::{Activation, Difference, FolderState};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy)]
pub struct Name {
    pub bus: &'static str,
    pub path: &'static str,
    pub interface: &'static str,
}

/// The tray's four questions, each with an answer of its own.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Status {
    /// What is new from my other computers?
    pub incoming: Vec<IncomingFrom>,
    /// What isn't active yet?
    pub pending: Vec<Pending>,
    /// What isn't committed?
    pub uncommitted: Vec<Uncommitted>,
    /// What isn't pushed? Messages, the newest first.
    pub unpushed: Vec<String>,
    /// The version on a visit, if there is one.
    pub visiting: Option<Version>,
    pub computer: Option<String>,
    pub computers: Vec<String>,
    /// Something the owner should know, such as a profile that can't be read at sign-in.
    pub notice: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct IncomingFrom {
    pub computer: String,
    pub versions: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Pending {
    pub difference: Difference,
    pub state: PendingState,
    /// The snapshot to activate, once it is built.
    pub snapshot: Option<String>,
    /// What went wrong, in plain words, with the build's last lines in `log`.
    pub error: Option<String>,
    pub log: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PendingState {
    Waiting,
    Building,
    Built,
    Failed,
    NeedsRestart,
    NeedsSignIn,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Uncommitted {
    /// Stable for as long as the change is there. For picking what to commit.
    pub id: String,
    pub difference: Difference,
    pub files: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Applied {
    pub changed: bool,
    pub activation: Activation,
    pub files: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Folder {
    pub path: String,
    #[serde(flatten)]
    pub state: FolderState,
    pub included: bool,
    pub encrypted: bool,
    /// Stopped being kept: stays until the next reboot.
    pub until_reboot: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Version {
    /// The commit.
    pub id: String,
    pub message: String,
    pub computer: String,
    /// RFC 3339.
    pub time: String,
    pub current: bool,
    pub reach: Reach,
    /// On this computer only: what was uncommitted when a visit began.
    pub local: bool,
}

/// How a version can be reached from here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Reach {
    RightAway,
    Restart,
    /// Not on the disk any more: has to be downloaded or built again.
    Build,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Visit {
    pub version: Version,
    pub differences: Vec<Difference>,
    /// Apps that would become older and may not open their data.
    pub older_apps: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Incoming {
    pub versions: Vec<Version>,
    pub differences: Vec<Difference>,
    pub questions: Vec<Question>,
}

/// Both computers changed the same setting or file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Question {
    pub id: String,
    /// Plain words, such as "Wallpaper".
    pub about: String,
    pub here: String,
    pub there: String,
    pub from: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Answer {
    pub question: String,
    /// `here`, `there`, or for a file also `both`.
    pub keep: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Job {
    pub id: String,
    /// `keep`, `build`, `activate`, `push`, `look`, `get-changes`, `visit`, `try`, `try-app`, `look-for-updates`, `update`,
    /// `share`.
    pub kind: String,
    pub state: JobState,
    pub text: String,
    /// 0 to 100, or `None` while nobody knows.
    pub percent: Option<u8>,
    pub error: Option<String>,
    /// The error's name, such as `needs-changes`.
    #[serde(default)]
    pub code: Option<String>,
    /// What came out of it, by kind: a link, a path, a snapshot ID.
    pub result: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum JobState {
    Running,
    /// Needs the owner: a program to close, an answer, a restart.
    Waiting,
    Done,
    Failed,
    Cancelled,
}

/// What **Updates** shows. All computers that share a profile use the same versions, so this isn't about one of them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Updates {
    /// When Doma last looked, RFC 3339. `None` if it never has.
    pub checked: Option<String>,
    /// Newer versions of what is installed, security fixes first. Empty if everything is up to date.
    pub list: Vec<Update>,
}

/// A newer version of one app, or of one part of the system.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Update {
    /// The name in nixpkgs, such as `openssl`. Also names the icon.
    pub name: String,
    /// What people call it: "Firefox", or "Secure connections" for `openssl`.
    pub title: String,
    pub from: String,
    pub to: String,
    pub security: bool,
    /// It has been built and started together with the others. `update` takes only what is tested.
    pub tested: bool,
    /// What changes, in plain words, if anyone has said it.
    pub text: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Opened {
    pub snapshot: String,
    pub name: String,
    pub source: String,
    pub revision: Option<String>,
    pub build: String,
    pub official_build: bool,
    /// Computers in the profile. With more than one and none chosen, `snapshot` is empty.
    pub computers: Vec<String>,
    /// How it differs from this machine. Sensitive settings come first.
    pub differences: Vec<Difference>,
    /// Files that came along.
    pub files: Vec<SharedFile>,
    /// What the setup needs and can't bring.
    pub missing: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct ShareRequest {
    /// `git`, `folder`, `bundle`, `single-file` or `image`.
    pub form: String,
    pub target: Option<String>,
    /// Other files, just this once. Only for `bundle` and `image`.
    #[serde(default)]
    pub extra: Vec<String>,
    /// The owner chose not to encrypt `extra`. Otherwise a passphrase has to come along.
    #[serde(default)]
    pub unencrypted: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct ShareReview {
    pub id: String,
    pub snapshot: String,
    pub setup: Vec<String>,
    pub files: Vec<SharedFile>,
    pub warnings: Vec<Warning>,
    /// Entries whose file is gone.
    pub gone: Vec<String>,
    pub missing: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct SharedFile {
    pub path: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Warning {
    /// `large`, `looks-secret`, `own-picture`, `name`, `unfree`.
    pub kind: String,
    pub path: Option<String>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Part {
    pub name: String,
    pub pid: Option<u32>,
    /// `starting`, `running`, `stopped` or `failed`.
    pub state: String,
    pub restarts: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Prepared {
    pub id: String,
    pub snapshot: String,
    /// The store path the helper worked out itself.
    pub system: String,
    pub needs_restart: bool,
    /// Units that would restart, as NixOS reports them.
    pub restarts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Generation {
    pub number: u64,
    pub system: String,
    pub snapshot: Option<String>,
    pub time: String,
    pub current: bool,
    pub booted: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Cleared {
    pub id: String,
    /// Where it was, starting with `~/`.
    pub path: String,
    pub folder: bool,
    pub size: u64,
    /// When the boot that cleared it happened, RFC 3339.
    pub cleared: String,
    /// When it goes for good.
    pub until: String,
}

/// A program from outside Doma wants something.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Ask {
    pub program: String,
    pub pid: u32,
    /// Plain words, such as "activate a new version".
    pub wants: String,
    #[serde(default)]
    pub differences: Vec<Difference>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Repository {
    pub reachable: bool,
    /// Strangers can read it.
    pub open_to_strangers: bool,
    pub error: Option<String>,
}

/// A computer that asks to read the secrets. The code is the same on both screens.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Asking {
    pub computer: String,
    pub code: String,
}
