//! What travels over the bus as JSON.

use doma_profile::{Activation, Difference, FolderState, PowerAction, PowerMode};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy)]
pub struct Name {
    pub bus: &'static str,
    pub path: &'static str,
    pub interface: &'static str,
}

/// The four questions of Your changes, each with an answer of its own.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Status {
    /// What is new from my other computers?
    pub incoming: Vec<IncomingFrom>,
    /// When the newest of them was made, RFC 3339.
    pub newest: Option<String>,
    /// When Doma last looked for them and reached the repository, RFC 3339.
    pub looked: Option<String>,
    /// What isn't active yet? Apps on their way into the set of apps, or out of it, are here as well.
    pub pending: Vec<Pending>,
    /// What to know before activating what is built, as a sentence: that it needs a restart, and why.
    pub restart: Option<String>,
    /// What isn't committed?
    pub uncommitted: Vec<Uncommitted>,
    /// What isn't pushed? Messages, the newest first.
    pub unpushed: Vec<String>,
    /// The version on a visit, if there is one.
    pub visiting: Option<Version>,
    pub computer: Option<String>,
    pub computers: Vec<String>,
    /// Something the owner should know, such as a profile that can't be read at sign-in, or that the version chosen in the
    /// menu before the start couldn't be reached.
    pub notice: Option<String>,
    /// The visible notice is about a file that needs the recovery key before it can be encrypted.
    pub needs_recovery_key: bool,
    /// What to know about Firefox, one sentence each, the most important first: that something waits until it is closed, or that a line in
    /// `firefox.toml` doesn't count. They stand beside `notice` and never take its place.
    pub firefox: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct IncomingFrom {
    pub computer: String,
    pub versions: u32,
}

/// A change of the profile that hasn't taken effect here.
///
/// Most of them need a new system. They are built together, so all of them have the same state, and then they wait for
/// **Activate**. Most apps don't: they are links in the set of apps, and there as soon as the set is. For such an app,
/// `difference.activation` is [`Activation::Live`]. That is how a window tells it from an app that needs a part of the system,
/// where it is [`Activation::Rebuild`]. It has a state of its own, and is gone from the list once the set has taken effect.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Pending {
    pub difference: Difference,
    pub state: PendingState,
    /// The snapshot to activate, once it is built. An app of the set has one only if it is [`PendingState::Waiting`] for that:
    /// the running system is too old for it, so it comes with the next one, and another build wouldn't help.
    pub snapshot: Option<String>,
    /// What went wrong, in plain words, with the build's last lines in `log`.
    pub error: Option<String>,
    pub log: Option<String>,
}

impl Pending {
    /// The keys of what is active, but has parts that only show at the next start of the computer, such as the unlock
    /// screen. Their state is [`PendingState::NeedsRestart`], and nothing has to wait for them.
    pub const NEXT_START: &str = "next-start.";

    pub fn shows_at_next_start(&self) -> bool {
        self.difference.key.starts_with(Pending::NEXT_START)
    }

    /// The app, by its name in nixpkgs, its ID on Flathub, or for one from a file its own ID without `download.`, if this is one
    /// that needs no part of the system: it is on its way in or
    /// out by itself, and nobody activates it. `None` for an app that needs a part of the system, and for everything
    /// from a service that knows no set.
    pub fn app_of_the_set(&self) -> Option<&str> {
        let key = &self.difference.key;
        let app = key
            .strip_prefix("software.apps.")
            .or_else(|| key.strip_prefix("software.flathub."))
            .or_else(|| key.strip_prefix("software.files."))?;
        (self.difference.activation < Activation::Rebuild).then_some(app)
    }

    /// Whether this is an app of the set that comes with a system that is built already. **Activate** brings it, and
    /// **Build** does nothing for it.
    pub fn comes_with_activate(&self) -> bool {
        let waits = self.state == PendingState::Waiting && self.snapshot.is_some();
        waits && self.app_of_the_set().is_some()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PendingState {
    /// Nobody works on it. An app of the set is only here if somebody has cancelled it, or as long as the network costs money.
    /// [`build`](crate::ProfileProxy::build) gets it all the same. Or it has a `snapshot`, and comes with that system.
    Waiting,
    /// Somebody works on it. An app of the set is here from the first status after [`apply`](crate::ProfileProxy::apply) until
    /// it has taken effect, also while it stands in line.
    Building,
    /// Ready for **Activate**. Never an app of the set.
    Built,
    /// With `error` and `log`. [`build`](crate::ProfileProxy::build) tries it once more.
    Failed,
    /// Takes effect at the next start of the computer. An app of the set is here while an earlier version waits for that
    /// start, because the apps go back together with the system.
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
    /// RFC 3339: since when it is there, as far as the profile service knows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Applied {
    pub changed: bool,
    /// When the slowest of the changes takes effect. For an app of the set it is [`Activation::Live`]: the profile service
    /// gets it by itself.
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
    /// Stopped being kept: stays until the next restart.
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

/// A version in which a file was another one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct FileVersion {
    #[serde(flatten)]
    pub version: Version,
    /// Of the file, in bytes. 0 if an older Doma has answered, which doesn't say.
    #[serde(default)]
    pub size: u64,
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
    /// That it needs a restart, and why, as a sentence. For [`Reach::Restart`].
    #[serde(default)]
    pub restart: Option<String>,
    /// This computer has Doma Keys, and that version is from before it or has it turned off. Programs then look for their keys in files
    /// that are gone by now.
    #[serde(default)]
    pub leaves_doma_keys: bool,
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
    /// `keep`, `build`, `activate`, `push`, `look`, `get-changes`, `visit`, `look-for-updates`, `update`,
    /// `use`, `prepare-source`, `apps`, `file`.
    ///
    /// `apps` gets apps for the set and takes others out of it. Nobody asks for such a job. It begins when the profile names
    /// other apps than there are.
    ///
    /// `file` is about a file with an app that isn't installed: looking at it, or at its address.
    pub kind: String,
    /// The app that this is about, by its name in nixpkgs. Only a job of the kind `apps` has one. If it is `None` there, the
    /// job is about several of them, or the service is an older one.
    #[serde(default)]
    pub about: Option<String>,
    pub state: JobState,
    /// What a window shows. For `apps` that is `Getting Blender ready`, then what Nix says about downloads, and for a removal
    /// `Taking Krita out`.
    pub text: String,
    /// 0 to 100, or `None` while nobody knows.
    pub percent: Option<u8>,
    pub error: Option<String>,
    /// The error's name, such as `needs-changes`. An app that can't be had has `not-reachable` without a network and
    /// `disk-full` without room for it. Anything else that Nix says has no name.
    #[serde(default)]
    pub code: Option<String>,
    /// What came out of it, by kind: a link, a path, a snapshot ID. While a folder is being
    /// kept, this can hold [`KeepProgress`] until the final path replaces it.
    pub result: Option<serde_json::Value>,
}

/// What a file with an app is, before anybody installs it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileLook {
    /// The name that the app gives itself. Somebody else has written it.
    pub title: String,
    #[serde(default)]
    pub version: Option<String>,
    /// The name of the file, without its folder.
    pub file: String,
    /// In bytes.
    pub size: u64,
    /// 64 lowercase digits.
    pub sha256: String,
    /// Where the browser got it, if it says so and that is https.
    #[serde(default)]
    pub address: Option<String>,
    /// The app that this file would take the place of.
    #[serde(default)]
    pub installed: Option<FileInstalled>,
}

/// An app from a file that is here already and has the same package name as another file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileInstalled {
    /// `download.…`
    pub id: String,
    #[serde(default)]
    pub version: Option<String>,
    /// The address in the profile. `None`: it isn't in the profile.
    #[serde(default)]
    pub address: Option<String>,
    /// It came from exactly this file.
    pub same: bool,
}

/// How [`install_download`](crate::ProfileProxy::install_download) installs a file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FileOptions {
    /// Where other computers get the file. The app gets into the profile with it. https only.
    pub address: Option<String>,
    /// The ID of the app whose place it takes. That one keeps its ID, its files and what it may do.
    pub replaces: Option<String>,
}

/// The folder helper reports privately to the profile service. Explorer gets the same
/// progress with its own session's job, without subscribing to the helper's system bus.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeepProgress {
    pub step: KeepStep,
    pub done: u64,
    pub total: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum KeepStep {
    Copying,
    Checking,
    /// One entry per open process, such as `cargo (38219)`.
    Waiting(Vec<String>),
    Switching,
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

/// What **Doma Update** shows. The profile shares package versions. A folder belongs to one computer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Updates {
    /// Doma comes from a folder on this computer, whatever the shared profile names.
    pub from_folder: bool,
    /// When Doma last looked, RFC 3339. `None` if it never has.
    pub checked: Option<String>,
    /// Newer versions of what is installed, security fixes first. Empty if everything is up to date.
    pub list: Vec<Update>,
    /// The finished programs of the new Doma aren't there yet. That is known once somebody has asked for the new versions.
    /// Asking once more compiles Doma on this computer. Whoever offers that says so first.
    pub compiles: bool,
    /// Why the new versions didn't work together on this computer, if somebody has asked for them. They can be tried again.
    pub trouble: Option<String>,
    /// How much `update` downloads, in bytes. `None` if nobody can know that before.
    pub download: Option<u64>,
    /// If nobody knows that: it is more than this.
    pub at_least: Option<u64>,
    /// What is on the disk already, such as after a download that was stopped. It isn't part of the numbers above.
    pub kept: Option<u64>,
    /// That the new versions need a restart, and why, as a sentence. `None` if nobody can tell before they are built.
    pub restart: Option<String>,
    /// What is new in Doma. Stays there once the new version is the present one.
    pub news: Option<News>,
    /// What else there is to say about the list, one sentence each: that Flathub didn't answer, or that an app from there stays as it is.
    pub notes: Vec<String>,
}

/// What is new in a version of Doma, in the words of whoever made it. Nothing in it is hidden, and no line is long.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct News {
    /// `0.2.1`, or `None` for what was added to a branch.
    pub version: Option<String>,
    /// Five at most.
    pub lines: Vec<String>,
    /// How many there are besides these. `None` if nobody has counted them.
    pub more: Option<u64>,
    /// The address of a page with everything, always in the repository that Doma comes from.
    pub page: Option<String>,
}

/// A newer version of one app, or of one part of the system.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Update {
    /// The name in nixpkgs, such as `openssl`. Also names the icon. Or `flathub.` and the ID there.
    pub name: String,
    /// What people call it: "Firefox", or "Secure connections" for `openssl`.
    pub title: String,
    pub from: String,
    pub to: String,
    pub security: bool,
    /// It has been built and started together with the others.
    pub tested: bool,
    /// None of its computers is this one. They build it when they get the changes.
    pub elsewhere: bool,
    /// How much of it has to be downloaded, in bytes, if that is known.
    pub download: Option<u64>,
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
    /// It is an official release, and the lock file brings nothing else in its place. Never true by the name alone.
    pub official_build: bool,
    /// Why nobody knows whether it is an official release, although it is called like one. `None` once that is certain.
    #[serde(default)]
    pub unchecked: Option<Unchecked>,
    /// Computers in the profile. With more than one and none chosen, `snapshot` is empty.
    pub computers: Vec<String>,
    /// How it differs from this machine. Sensitive settings come first.
    pub differences: Vec<Difference>,
}

/// A Doma build that calls itself an official release. Only somebody who asks the network can tell whether it is one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Unchecked {
    /// `check_build` finds out.
    NotYet,
    /// Without a network, for example. Opening the profile again gives it another chance.
    CouldNot,
}

/// What is running: a Doma build and a system profile.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Sources {
    /// As a profile names it: a release such as `1.0`, or the address of a fork.
    pub build: String,
    /// `false` as well for one that is called like a release and turned out to be other code.
    pub official_build: bool,
    /// The commit Doma was built from, if known. A folder can also include changes on top of that commit.
    #[serde(default)]
    pub build_revision: Option<String>,
    /// When that commit was made, RFC 3339. `None` if the lock file doesn't say it.
    #[serde(default)]
    pub build_time: Option<String>,
    /// The version of the profile that is running, on a visit the visited one. `None` before the first commit.
    #[serde(default)]
    pub profile: Option<Version>,
}

/// What there is to choose from in a repository with Doma.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct BuildsAt {
    /// Its address, as a profile names it without the part behind `#`.
    pub repository: String,
    /// The newest first.
    pub releases: Vec<BuildAt>,
    /// The one that counts if nobody names one comes first, and then the others by their names.
    pub branches: Vec<String>,
    /// The latest commits of the branch that was asked for, the newest first. Empty if the host doesn't tell.
    pub commits: Vec<BuildAt>,
}

/// One release or one commit in a repository with Doma.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct BuildAt {
    /// What `build` in a profile has to be for exactly this one.
    pub build: String,
    /// `1.0`, or the first line of the commit's message. Somebody else wrote it.
    pub title: String,
    pub commit: String,
    /// RFC 3339. `None` if the host doesn't tell.
    pub time: Option<String>,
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
    /// Why it needs a restart: `kernel`, `drivers`, `kernel-options`, or the name that NixOS has for a core part. Empty if
    /// it needs none, if nobody can tell, or if the helper is an older one.
    #[serde(default)]
    pub reasons: Vec<String>,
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

/// A program from outside Doma wants something, or somebody has changed a file of the profile.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Ask {
    pub program: String,
    pub pid: u32,
    /// Plain words, such as "activate a new version".
    pub wants: String,
    /// What would change. **What is [sensitive](Difference::sensitive) shows in any case,** however many there are.
    #[serde(default)]
    pub differences: Vec<Difference>,
    /// No program asks. The changes are in these files, and nobody knows who has written them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    /// Who wants it, if these files aren't the profile, and what to think about before the click.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub who: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub more: String,
}

impl Ask {
    /// About what is in these files. A prompt that doesn't know [`files`](Ask::files) shows the first one as the program.
    pub fn about_files(files: Vec<String>, wants: &str, differences: Vec<Difference>) -> Ask {
        Ask {
            program: files.first().cloned().unwrap_or_default(),
            pid: 0,
            wants: wants.into(),
            differences,
            files,
            ..Ask::default()
        }
    }
}

/// What came of an [`Ask`]. It travels as `yes`, `no` or `nobody`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Said {
    Yes,
    No,
    /// Nobody has answered: the window was closed, it crashed, or too many questions wait. Whoever only looks for `yes` does the right thing,
    /// because the owner hasn't agreed to anything.
    Nobody,
}

impl Said {
    pub fn name(self) -> &'static str {
        match self {
            Said::Yes => "yes",
            Said::No => "no",
            Said::Nobody => "nobody",
        }
    }

    /// Whatever a newer prompt may say, it is no answer here.
    pub fn of(text: &str) -> Said {
        match text {
            "yes" => Said::Yes,
            "no" => Said::No,
            _ => Said::Nobody,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Repository {
    pub reachable: bool,
    /// Strangers can read it.
    pub open_to_strangers: bool,
    /// Nobody could find out whether strangers can read it, for example because the host has no website to ask.
    #[serde(default)]
    pub unsure: bool,
    pub error: Option<String>,
}

/// A computer that asks to read the secrets. The code is the same on both screens.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Asking {
    pub computer: String,
    pub code: String,
}

/// One of the owner's computers, for the page Computers in Control Panel.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Computer {
    pub name: String,
    /// The one this service runs on.
    pub this: bool,
    /// It has a built-in display.
    pub laptop: bool,
    /// What kind of computer it is, in a word or two: `Laptop`, `ThinkPad T460s`. Empty if nobody knows.
    pub about: String,
    /// When its last version reached this repository, RFC 3339.
    pub seen: Option<String>,
    /// What is different on it, in plain words: `Two displays, 1 left of 2`, `Blender is only here`.
    pub different: Vec<String>,
}

/// The repository, and the key that opens it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct GitState {
    /// The last push to it.
    pub pushed: Option<Pushed>,
    pub key: Option<GitKey>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Pushed {
    /// RFC 3339.
    pub time: String,
    /// The message of the newest version in it.
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct GitKey {
    /// The public half, as one line of `authorized_keys`.
    pub public: String,
    /// The private half, starting with `~/` if it is in the home folder.
    pub path: String,
    /// Doma made it. Otherwise the owner chose it.
    pub made_by_doma: bool,
    /// When the file was made, RFC 3339.
    pub made: Option<String>,
}

/// A file in the repository.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct SharedFile {
    pub path: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Warning {
    /// Such as `large` or `looks-secret`.
    pub kind: String,
    pub path: Option<String>,
    pub text: String,
}

/// Whether this computer can read the secrets.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum Access {
    /// There is no recovery key yet, and therefore no secret either.
    NotSetUp,
    Allowed,
    /// Another computer has to allow it, and shows the same code.
    Asking {
        code: String,
    },
    /// It was removed, or hasn't asked yet.
    NotAllowed,
}

/// What the owner should know about the secrets.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Secrets {
    /// First twelve hex digits of the trusted public recovery key fingerprint, if known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recovery_id: Option<String>,
    /// In sentences, such as what this computer can't open yet.
    pub notices: Vec<String>,
    /// Computers that were removed, until the owner says that everything they could read has been replaced.
    pub exposed: Vec<Exposed>,
}

/// What a removed computer could read. If it was lost or stolen, these have to be replaced.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Exposed {
    pub computer: String,
    /// `wifi-home`, `~/.aws/credentials`
    pub secrets: Vec<String>,
}

/// An app that sees displays or windows.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Shared {
    /// For [`stop`](crate::SharingProxy::stop).
    pub id: String,
    /// The name of the app, as it is on screen. Empty if nobody knows it.
    pub app: String,
    /// The titles of the windows and the names of the displays that it sees.
    pub sees: Vec<String>,
}

/// One entry in Notification Center, including balloons that are still on screen.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Missed {
    pub id: u32,
    /// The name of the app, as it is on screen.
    pub app: String,
    /// The app's short name or the ID of its desktop file, if it said so.
    pub entry: Option<String>,
    pub title: String,
    /// Plain text, without markup.
    pub text: String,
    /// RFC 3339.
    pub time: String,
    pub urgent: bool,
    /// The owner hasn't seen it in the list yet.
    pub new: bool,
    /// A click on it leads somewhere.
    pub opens: bool,
    /// What else the app can do about it.
    pub buttons: Vec<MissedButton>,
    /// It is still on the screen. It is in this list too, because only a pointer gets to it there.
    pub shown: bool,
}

/// A button of a notification.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct MissedButton {
    /// The ID of the action, for [`answer`](crate::NotificationsProxy::answer).
    pub key: String,
    pub text: String,
}

/// The two halves of Task Manager's Startup page always travel together.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct StartupList {
    /// The profile and computer these entries were read from.
    pub target: String,
    pub on: Vec<doma_profile::Startup>,
    pub off: Vec<doma_profile::Startup>,
}

impl StartupList {
    /// Do not change the order of the other entries.
    pub fn set(&mut self, entry: doma_profile::Startup, starts: bool) {
        if starts {
            self.off.retain(|off| *off != entry);
            if !self.on.contains(&entry) {
                self.on.push(entry);
            }
        } else if self.on.contains(&entry) {
            self.on.retain(|on| *on != entry);
            if !self.off.contains(&entry) {
                self.off.push(entry);
            }
        }
    }
}

/// What the watcher knows, see [`WatcherProxy`](crate::WatcherProxy).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Watched {
    /// It lowers the priority of what is stuck.
    pub lowers: bool,
    /// The names of the apps that it leaves alone, by the ID in [`Noticed::app`].
    pub left_alone: std::collections::BTreeMap<String, String>,
    /// The latest first.
    pub noticed: Vec<Noticed>,
}

impl Default for Watched {
    fn default() -> Watched {
        Watched {
            lowers: true,
            left_alone: Default::default(),
            noticed: Vec::new(),
        }
    }
}

/// Something that the watcher has noticed about a program.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Noticed {
    pub id: u32,
    pub what: Trouble,
    /// The app's short name or the ID of its desktop file.
    pub app: String,
    /// What the app is called.
    pub name: String,
    /// The title of its window, or the name of the program in it that this is about.
    pub part: String,
    pub pid: i32,
    /// With `pid`, this names a process for good: see `Process::key` in `doma-processes`.
    pub start: u64,
    pub signs: Vec<Sign>,
    pub did: Vec<Did>,
    /// Its priority is low right now.
    pub lowered: bool,
    /// The program has ended, or isn't stuck any more.
    pub over: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Trouble {
    Stuck,
    /// It holds the most while memory runs short.
    Memory,
    /// From a newer version.
    #[default]
    #[serde(other)]
    Unknown,
}

/// What speaks for a program being stuck, or what else is worth knowing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "sign")]
pub enum Sign {
    /// Its window doesn't answer.
    Silent,
    /// One of its threads has had a whole processor for so long.
    Busy { seconds: u32 },
    /// How often that thread stopped to wait for something.
    Pauses { a_minute: u32 },
    /// It hasn't read or written anything.
    NothingRead,
    /// How much memory it had when Doma began to look closer, and how much later. In bytes.
    Memory { from: u64, to: u64 },
    /// It holds so much of all memory.
    Holds { bytes: u64, of: u64 },
    #[serde(other)]
    Unknown,
}

/// Something that Doma did about it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Did {
    /// In seconds since 1970.
    pub at: i64,
    pub what: Deed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Deed {
    /// It began to look closer.
    Noticed,
    /// It showed a balloon.
    Told,
    Lowered,
    /// The priority is as before, because the program answers again or has calmed down.
    BackByItself,
    /// Because somebody wanted that.
    BackAsked,
    /// Because somebody uses the app.
    BackInFront,
    /// Because the watcher ended. It starts again with the next session.
    BackAtEnd,
    /// The program has ended.
    Gone,
    #[serde(other)]
    Unknown,
}

/// What counts for power at this moment. The session manager sees to it, and what the owner has chosen is in the profile. The
/// batteries themselves aren't in here: whoever shows them asks UPower.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct PowerNow {
    /// The modes that this computer can have. Empty if there is nothing to choose.
    pub modes: Vec<PowerMode>,
    /// The one in force.
    pub mode: Option<PowerMode>,
    /// Somebody has chosen this one for now, whatever the profile says. It ends with the session, or when somebody chooses the one
    /// of the profile again.
    pub for_now: Option<PowerMode>,
    /// The batteries are charged fully this once, although charging stops at 80% otherwise.
    pub charging_fully: bool,
    /// The battery is low. It goes away when the computer is plugged in.
    pub warning: Option<BatteryWarning>,
    /// **Stay awake** is on. The times of the profile don't count meanwhile.
    pub awake: Option<StaysAwake>,
}

/// Nothing happens because nobody is there. It ends with the session, or when somebody ends it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct StaysAwake {
    /// Or at this time, in seconds since 1970.
    pub until: Option<i64>,
    /// How long that was when somebody chose it. `0`: there is no end.
    pub minutes: u32,
    /// Also while the lid is closed, whatever the profile says about the lid.
    pub closed_lid: bool,
}

impl StaysAwake {
    /// From `now` on, in seconds since 1970.
    pub fn since(now: i64, minutes: u32) -> StaysAwake {
        StaysAwake {
            until: (minutes > 0).then(|| now + i64::from(minutes) * 60),
            minutes,
            closed_lid: false,
        }
    }

    /// What `now` is once somebody has turned **Even with the lid closed** on or off. The time that is left stays. While nothing
    /// stays awake, turning it on is the way in, without an end.
    pub fn with_closed_lid(now: Option<StaysAwake>, on: bool) -> Option<StaysAwake> {
        let now = now.or(on.then(StaysAwake::default))?;
        Some(StaysAwake {
            closed_lid: on,
            ..now
        })
    }
}

/// It comes once for each level, until the computer has been plugged in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct BatteryWarning {
    /// The UPS is running low during an outage. Older sessions only report laptop batteries.
    #[serde(default)]
    pub ups: bool,
    pub level: BatteryLevel,
    /// What happens then: `nothing`, `sleep` or `shut-down`.
    pub then: PowerAction,
    /// How soon, from the moment of this answer. Whoever shows the seconds counts them itself, and the session manager acts
    /// without being asked again. `None` if nothing happens, also after `StayOn`.
    #[serde(default)]
    pub seconds: Option<u32>,
    /// Somebody has chosen **Stay on**, so there is nothing to ask any more.
    #[serde(default)]
    pub answered: bool,
    /// How full the battery was when this came. Whoever shows it may not have heard of that yet: after a sleep, it can be much less
    /// than before. `None` from an older session manager.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub percent: Option<u8>,
}

/// The later ones are worse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BatteryLevel {
    /// `power.low-battery`: a balloon.
    Low,
    /// `power.nearly-empty`: a question in front of everything.
    NearlyEmpty,
    /// The system below Doma turns the computer off in a few seconds, whatever anybody has chosen. Only a plug stops that.
    Empty,
}

/// The author configured in this copy of the profile repository. Either field can be missing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitAuthor {
    pub name: String,
    pub email: String,
}

impl GitAuthor {
    pub fn missing(&self) -> bool {
        self.name.trim().is_empty() || self.email.trim().is_empty()
    }

    /// Git separates the name from the address with angle brackets.
    pub fn problem(&self) -> Option<&'static str> {
        let invalid = |s: &str| s.contains(['<', '>']) || s.chars().any(char::is_control);
        if invalid(&self.name) || self.name.trim().trim_matches('.').trim().is_empty() {
            return Some("Enter a name without angle brackets.");
        }
        let email = self.email.trim();
        if invalid(&self.email)
            || email.contains(char::is_whitespace)
            || !email.split_once('@').is_some_and(|(user, host)| {
                !user.is_empty() && !host.is_empty() && !host.contains('@')
            })
        {
            return Some("Enter an email address such as name@example.org.");
        }
        None
    }
}

/// What starts by itself from the home folder, and what was put away (`services/starts`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Starts {
    /// Nobody looks if this is off.
    pub on: bool,
    /// Nobody could look at the last start of the computer.
    pub trouble: bool,
    pub away: Vec<Start>,
    pub allowed: Vec<Start>,
}

/// One thing for people. It can be more than one file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Start {
    pub ids: Vec<String>,
    /// `nix-update.service`, `A hook of Claude Code`
    pub name: String,
    /// `A service`
    pub about: String,
    /// Where it belongs, with `~`. For reading.
    pub path: String,
    /// Where it is now.
    pub file: Option<String>,
    /// So many other files belong to it.
    pub more: u32,
    /// It was changed, and isn't new.
    pub changed: bool,
    /// When it was put away or allowed, RFC 3339.
    pub when: String,
    /// It is still in its place, and this is why.
    pub failed: Option<String>,
    /// Who has allowed it: `before`, `owner` or `doma`.
    pub by: String,
}

/// A balloon about it. The words come from root, so that no program can put others beside the button.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct StartsNews {
    pub title: String,
    pub text: String,
    /// The words of the button that leads to the list.
    pub show: String,
    /// What it is about.
    pub ids: Vec<String>,
    /// What a click on **Allow** allows. Empty if one click would be about more than one thing.
    pub allow: Vec<String>,
}

/// The Doma source on disk compared with what was built. Missing Git history never means zero changes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct FolderPreview {
    /// Full commit of the running build, and that of the chosen folder.
    pub current: Option<String>,
    pub latest: Option<String>,
    /// Only when the first commit is an ancestor of the second.
    pub behind: Option<u64>,
    /// Newest first, at most 200. The title and commit are set.
    pub commits: Vec<BuildAt>,
    /// Changes on top of the base commit in the running build and in the chosen folder.
    pub current_edits: Option<bool>,
    pub edits: Option<bool>,
    /// Paths that differ from the running source, at most 500, and the full count.
    pub files: Vec<String>,
    pub file_count: u64,
    /// The selected build server, if enabled.
    pub server: Option<String>,
}

/// What Doma Update needs to rejoin a source switch after its window has closed.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct SourcePreparation {
    pub job: Option<String>,
    pub snapshot: Option<String>,
    pub build: Option<String>,
}
