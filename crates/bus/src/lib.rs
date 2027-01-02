//! The D-Bus interfaces between Doma's programs, and what travels over them.
//!
//! Simple values are D-Bus types. Anything with structure is JSON in a string, and its type is in [`types`].
//! Every payload ignores fields it doesn't know, so that an older and a newer program understand each other
//! while the desktop is replaced in place.

pub mod handler;
pub mod preferences;
pub mod scope;
pub mod types;

use types::Name;

/// One set of errors for all of Doma's programs. The text is the sentence for the owner.
#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "os.doma.Error")]
pub enum Error {
    #[zbus(error)]
    Bus(zbus::Error),
    NotFound(String),
    Refused(String),
    /// The owner said no, or the caller may not do this.
    Denied(String),
    Busy(String),
    Timeout(String),
    /// A question is open: see `incoming`.
    NeedsAnswer(String),
    /// The repository has newer versions.
    NeedsChanges(String),
    /// Files changed since they were checked.
    Changed(String),
    /// Every problem, one per line.
    InvalidProfile(String),
    NewerSchema(String),
    BuildFailed(String),
    /// A program Doma needs isn't running.
    Unavailable(String),
    Failed(String),
    /// The owner stopped it. Nothing has changed, and nothing went wrong.
    Cancelled(String),
}

impl Error {
    /// The sentence for the owner, without the name that the error has on the bus.
    pub fn sentence(&self) -> String {
        match self {
            Error::Bus(error) => error.to_string(),
            own => zbus::DBusError::description(own)
                .unwrap_or_default()
                .to_owned(),
        }
    }
}

/// The profile service, on the session bus. The only code that writes a profile.
pub const PROFILE: Name = Name {
    bus: "os.doma.Profile",
    path: "/os/doma/Profile",
    interface: "os.doma.Profile1",
};
/// The session manager, on the session bus.
pub const SESSION: Name = Name {
    bus: "os.doma.Session",
    path: "/os/doma/Session",
    interface: "os.doma.Session1",
};
/// The activation helper, on the system bus. Runs as root.
pub const ACTIVATION: Name = Name {
    bus: "os.doma.Activation",
    path: "/os/doma/Activation",
    interface: "os.doma.Activation1",
};
/// The folder helper, on the system bus. Runs as root.
pub const FOLDERS: Name = Name {
    bus: "os.doma.Folders",
    path: "/os/doma/Folders",
    interface: "os.doma.Folders1",
};
/// The guard, on the system bus. Runs as root. Asks the owner when a program wants root or a key, and keeps the log of that.
pub const GUARD: Name = Name {
    bus: "os.doma.Guard",
    path: "/os/doma/Guard",
    interface: "os.doma.Guard1",
};
/// What starts by itself from the home folder, on the system bus. Runs as root.
pub const STARTS: Name = Name {
    bus: "os.doma.Starts",
    path: "/os/doma/Starts",
    interface: "os.doma.Starts1",
};
/// Doma's notifications, on the session bus, beside the standard interface `org.freedesktop.Notifications` that apps use.
pub const NOTIFICATIONS: Name = Name {
    bus: "org.freedesktop.Notifications",
    path: "/os/doma/Notifications",
    interface: "os.doma.Notifications1",
};
/// Who sees a display or a window right now, on the session bus. The name is there only while somebody does.
pub const SHARING: Name = Name {
    bus: "os.doma.Sharing",
    path: "/os/doma/Sharing",
    interface: "os.doma.Sharing1",
};
/// How large the pointers are, for apps that draw them themselves. The portal has it on the session bus, under its own name.
pub const POINTERS: Name = Name {
    bus: "org.freedesktop.impl.portal.desktop.doma",
    path: "/os/doma/Pointers",
    interface: "os.doma.Pointers1",
};
/// The watcher, on the session bus. Notices apps that are stuck.
pub const WATCHER: Name = Name {
    bus: "os.doma.Watcher",
    path: "/os/doma/Watcher",
    interface: "os.doma.Watcher1",
};
/// The confirmation prompt, on the session bus. Asks the owner when a program from outside Doma wants a change.
pub const CONFIRM: Name = Name {
    bus: "os.doma.Confirm",
    path: "/os/doma/Confirm",
    interface: "os.doma.Confirm1",
};

/// The permission service, on the session bus. Keeps what each app may do, and is the only code that writes it.
pub const PERMISSIONS: Name = Name {
    bus: "os.doma.Permissions",
    path: "/os/doma/Permissions",
    interface: "os.doma.Permissions1",
};
/// The window that asks what an app may do, on the session bus. Only the permission service may ask there.
pub const ASK: Name = Name {
    bus: "os.doma.Ask",
    path: "/os/doma/Ask",
    interface: "os.doma.Ask1",
};

/// The types are in `doma-permissions`, as JSON.
#[zbus::proxy(
    interface = "os.doma.Permissions1",
    default_service = "os.doma.Permissions",
    default_path = "/os/doma/Permissions"
)]
pub trait Permissions {
    /// Every app with an answer. Returns a list of `App`.
    fn apps(&self) -> zbus::Result<String>;
    /// Returns `App`. One that nobody has opened yet has the answers that a new app gets.
    fn app(&self, app: &str) -> zbus::Result<String>;
    /// Takes a list of `Change`, applied together or not at all. Only for Doma's own windows. Returns whether the app runs and has to be
    /// restarted for all of it to count, because it may have files or connections open that it has no right to any more.
    fn change(&self, app: &str, changes: &str) -> zbus::Result<bool>;
    /// Returns `Everywhere`.
    fn everywhere(&self) -> zbus::Result<String>;
    /// Takes `Everywhere`. Only for Doma's own windows.
    fn set_everywhere(&self, everywhere: &str) -> zbus::Result<()>;

    /// An app is about to start. Takes `Start`, shows the window of the first start if it is one, and returns `Started`. Only for
    /// `doma-room`. The run ends with the caller's connection.
    fn start(&self, start: &str) -> zbus::Result<String>;
    /// Takes `Request` for a run, and waits until the owner has answered. Returns `Verdict`. Only for whoever started that run, and for
    /// the portal, which names the app in place of the run.
    fn ask(&self, run: &str, request: &str) -> zbus::Result<String>;
    /// Like `ask`, but expires at this CLOCK_MONOTONIC time in nanoseconds. Never
    /// retry with `ask` if an older service doesn't understand this method.
    fn ask_until(&self, run: &str, request: &str, deadline_ns: u64) -> zbus::Result<String>;
    /// The owner has chosen these files or folders for the app, in a file dialog or with **Open with**. Takes a list of `FileRule`.
    /// `run` as in `ask`.
    fn chosen(&self, run: &str, files: &str) -> zbus::Result<()>;
    /// What an app has used since the last time, for **Last used**. Takes a list of `Request`.
    fn used(&self, run: &str, requests: &str) -> zbus::Result<()>;
    /// The profile has answers that this computer doesn't have yet, in `.arriving.json`. The caller only says so, so anybody may.
    fn arrived(&self) -> zbus::Result<()>;

    /// The answers of this app are different now. Empty: what counts for all apps.
    #[zbus(signal)]
    fn permissions_changed(&self, app: String) -> zbus::Result<()>;
}

#[zbus::proxy(
    interface = "os.doma.Ask1",
    default_service = "os.doma.Ask",
    default_path = "/os/doma/Ask"
)]
pub trait Ask {
    /// Takes `Question`, shows it above everything and waits for the click. Returns `Answer`. If the caller goes, so does the question.
    fn ask(&self, question: &str) -> zbus::Result<String>;
    /// Takes `FirstStart` and returns it with what the owner has chosen.
    fn first_start(&self, first_start: &str) -> zbus::Result<String>;
    /// This app has ended, or the owner has decided about it elsewhere. Its questions go away and answer with a no that counts once.
    fn gone(&self, app: &str) -> zbus::Result<()>;
}

/// The portal's part of [`POINTERS`].
#[zbus::proxy(
    interface = "os.doma.Pointers1",
    default_service = "org.freedesktop.impl.portal.desktop.doma",
    default_path = "/os/doma/Pointers"
)]
pub trait Pointers {
    /// The profile has another size now. The portal reads it and tells the apps.
    fn look_again(&self) -> zbus::Result<()>;
}

/// Generated proxies: `ProfileProxy::new(&connection)`.
#[zbus::proxy(
    interface = "os.doma.Profile1",
    default_service = "os.doma.Profile",
    default_path = "/os/doma/Profile"
)]
pub trait Profile {
    /// The setup of this computer. Returns `doma_profile::Setup`.
    fn setup(&self) -> zbus::Result<String>;
    /// The selected profile and computer as an opaque token, and the settings of this app as JSON.
    fn preferences(&self, app: &str) -> zbus::Result<(String, String)>;
    /// Apply just the fields the owner changed, provided the same profile and computer are still selected.
    fn apply_preferences(
        &self,
        app: &str,
        target: &str,
        before: &str,
        after: &str,
    ) -> zbus::Result<()>;
    /// Enabled and disabled sign-in entries from one setup. Returns [types::StartupList].
    fn startup(&self) -> zbus::Result<String>;
    /// Move one [doma_profile::Startup] between those lists in the selected setup.
    fn set_startup(&self, target: &str, entry: &str, starts: bool) -> zbus::Result<()>;
    /// **Start fresh**: creates the first profile, with this name for the computer.
    fn create(&self, name: &str, computer: &str) -> zbus::Result<()>;
    /// Everything wrong with the files right now, after an edit by hand. Returns a list of `doma_profile::Problem`.
    fn problems(&self) -> zbus::Result<String>;
    /// Returns a list of `doma_profile::Display` for this computer.
    fn displays(&self) -> zbus::Result<String>;
    /// What shows on displays that are plugged in together. Returns a map from `doma_profile::Projection::of` them to a
    /// `doma_profile::Projection`.
    fn projection(&self) -> zbus::Result<String>;
    /// Returns [`types::Status`]: what Your changes shows.
    fn status(&self) -> zbus::Result<String>;
    /// Takes a list of `doma_profile::Change`, applied together or not at all. Returns [`types::Applied`].
    ///
    /// Apps that are only links in the set of apps need no `build` and no `activate` after that. If a program from outside Doma
    /// installs or removes one, the owner is asked first.
    fn apply(&self, changes: &str) -> zbus::Result<String>;
    /// For a process with several property sheets. Each one closes separately.
    fn apply_in(&self, page: &str, changes: &str) -> zbus::Result<String>;
    fn closed_page(&self, page: &str) -> zbus::Result<()>;
    /// A last chance to send waiting versions. The session never waits for the network.
    fn signing_out(&self) -> zbus::Result<()>;
    /// Returns [`types::Folder`] for a path that starts with `~/`.
    fn folder(&self, path: &str) -> zbus::Result<String>;
    /// Starts to keep a file or folder. The rule takes effect once the helper has recorded it. Returns a job ID.
    fn keep(&self, path: &str) -> zbus::Result<String>;
    fn stop_keeping(&self, path: &str) -> zbus::Result<()>;
    /// Temporary files and folders to show before a restart. Paths that start with `~/`.
    fn at_risk(&self) -> zbus::Result<Vec<String>>;
    /// Nobody asks about these before a restart any more. Takes what `at_risk` returned.
    fn let_go(&self, paths: &[&str]) -> zbus::Result<()>;
    /// **Earlier versions** of an included file. Returns a list of [`types::FileVersion`].
    fn file_versions(&self, path: &str) -> zbus::Result<String>;
    /// Brings one back beside the present file, never in place of unsaved changes. Returns the path it got.
    fn bring_back(&self, path: &str, version: &str) -> zbus::Result<String>;
    /// What was in a file then, to look at it or to put it somewhere else.
    fn file_version(&self, path: &str, version: &str) -> zbus::Result<Vec<u8>>;

    /// The profile as a unified diff of its TOML, for the changes with these IDs, or all of them.
    fn diff(&self, changes: &[&str]) -> zbus::Result<String>;
    /// Commits the changes with these IDs, or all of them. Returns the version's ID.
    fn commit(&self, message: &str, changes: &[&str]) -> zbus::Result<String>;
    /// Starts, stops or restarts a service of the system: `docker` and `start`, `stop` or `restart`. Returns once that is done. It
    /// lasts until the next restart, and nothing of it is in the profile.
    fn service(&self, name: &str, act: &str) -> zbus::Result<()>;
    /// Starts a push. Returns a job ID. The job ends with `needs-changes` if the repository has newer versions.
    fn push(&self) -> zbus::Result<String>;
    /// Looks for versions from other computers. Returns a job ID.
    fn look(&self) -> zbus::Result<String>;
    /// Returns [`types::Incoming`]: what Get changes would do here, and the questions it has.
    fn incoming(&self) -> zbus::Result<String>;
    /// Takes a list of [`types::Answer`]. Returns a job ID.
    fn get_changes(&self, answers: &str) -> zbus::Result<String>;

    /// Returns a list of [`types::Version`], the newest first.
    fn versions(&self, limit: u32) -> zbus::Result<String>;
    /// What going to a version would change. Returns [`types::Visit`].
    fn compare(&self, version: &str) -> zbus::Result<String>;
    /// What a version itself changed, compared with the one before it. Returns a list of `doma_profile::Difference`.
    fn changes_in(&self, version: &str) -> zbus::Result<String>;
    /// The TOML of a version compared with the one before it, as a unified diff.
    fn diff_of(&self, version: &str) -> zbus::Result<String>;
    /// Goes to a version. Returns a job ID.
    fn visit(&self, version: &str) -> zbus::Result<String>;
    /// Ends the visit: back to where you were. Returns a job ID.
    fn end_visit(&self) -> zbus::Result<String>;
    /// Makes the visited version the current one, as a new commit on top.
    fn keep_version(&self) -> zbus::Result<String>;

    /// Builds what isn't active yet. Returns the ID of a job of the kind `build`.
    ///
    /// If nothing but apps of the set is missing, it gets them now, also those that have failed or were cancelled, and the job
    /// ends once each of them is there or has failed. If something needs a new system as well, the job builds that, and the apps
    /// go on beside it.
    fn build(&self) -> zbus::Result<String>;
    /// Activates what was built from this snapshot, after the owner's click. Returns a job ID.
    fn activate(&self, snapshot: &str) -> zbus::Result<String>;
    /// Undoes the change behind a failed build.
    fn undo(&self, change: &str) -> zbus::Result<()>;
    /// The permission service has written new answers. The profile service reads them itself and brings the lasting ones into the
    /// profile. Returns before that has happened. The caller only says so, so anybody may.
    fn answers_changed(&self) -> zbus::Result<()>;
    /// The apps that came as a file. Returns a list of `doma_downloads::Download`.
    fn downloads(&self) -> zbus::Result<String>;
    /// Unpacks an AppImage, a `.deb` or a `.rpm`, by its whole path. Returns a job ID. The job ends with `{"id": "download.…"}`, and then
    /// the app can be opened.
    fn add_download(&self, file: &str) -> zbus::Result<String>;
    /// Looks at such a file without running anything of it. Returns a job ID. The job ends with a [`types::FileLook`].
    fn look_at_download(&self, file: &str) -> zbus::Result<String>;
    /// Whether an address has the same file: its size and a few random pieces of it, or all of it if the server gives no pieces.
    /// Returns a job ID. The job ends with `{"same": true}`, or fails with a sentence for the window.
    fn check_download_address(&self, file: &str, address: &str) -> zbus::Result<String>;
    /// Installs such a file, or has it take the place of an app that is there. Returns a job ID. The job ends with
    /// `{"id": "download.…"}`. If it is cancelled, everything is as before.
    ///
    /// - `options`: a [`types::FileOptions`]. With an address, the app gets into the profile.
    fn install_download(&self, file: &str, options: &str) -> zbus::Result<String>;
    /// Takes such an app away with everything it kept. The caller has asked the owner.
    fn remove_download(&self, id: &str) -> zbus::Result<()>;
    /// Asks Flathub for the present version of an app, by its ID there, and puts it into the profile. Returns a job ID. From then on it is
    /// like every other app of the profile.
    fn install_from_flathub(&self, id: &str) -> zbus::Result<String>;
    /// Fetches the list of all apps of Flathub, and makes a catalog of it: `~/.cache/doma/flathub/catalog.bin`. Returns a job ID.
    fn read_flathub(&self) -> zbus::Result<String>;
    /// Refreshes the Debian catalog and any enabled publisher repositories matching the search. Returns a job ID.
    fn read_debian(&self, query: &str) -> zbus::Result<String>;
    /// Installs or updates a Debian app by the stable ID in the catalog. The job ends with its ID in the list of downloads.
    fn install_from_debian(&self, id: &str) -> zbus::Result<String>;
    /// Gets the usual Linux that these apps need, if it isn't there yet. Returns a job ID. The job ends with `{"path": …}`.
    fn get_usual_linux(&self) -> zbus::Result<String>;
    /// Which computers have which app. Returns a map from the app's name in nixpkgs to the names of its computers.
    fn apps(&self) -> zbus::Result<String>;
    /// What the last look for updates found, without looking again. Returns [`types::Updates`].
    fn updates(&self) -> zbus::Result<String>;
    /// Looks for security fixes and newer versions. Returns a job ID. Downloads nothing but the answer.
    fn look_for_updates(&self) -> zbus::Result<String>;
    /// Downloads what the last look has found, tries it out, and takes it into the profile. Returns a job ID, and the same one
    /// to whoever asks while that goes on. Until it is done nothing has changed, and `cancel` ends it. Its code is
    /// `not-together` if the new versions didn't pass, and `unfinished` if Doma would have to be compiled: asking once more
    /// does that. Afterwards ask for `build`, which has nothing left to do most of the time.
    fn update(&self) -> zbus::Result<String>;
    /// Does what `update` does, and activates the new versions right after that. Returns the ID of a job of the same kind. Its
    /// result names the job that activates them, as `activate`.
    ///
    /// Everything that isn't active yet takes effect with it. `known` are the keys of the changes that the owner has heard of
    /// before the click. If there is another one by then, `activate` is missing, and the new versions wait for the owner.
    fn install_updates(&self, known: Vec<String>) -> zbus::Result<String>;
    /// Returns [`types::Repository`]: whether an address can be reached, and whether strangers can read it.
    fn check_repository(&self, address: &str) -> zbus::Result<String>;
    /// The public half of the SSH key for the Git host, made on first use.
    fn git_key(&self) -> zbus::Result<String>;
    /// What Control Panel shows about the repository and the key that opens it. Returns [`types::GitState`]. Asks nobody
    /// on the network.
    fn git_state(&self) -> zbus::Result<String>;
    /// The local author only, with no fallback. Returns [`types::GitAuthor`].
    fn git_author(&self) -> zbus::Result<String>;
    fn set_git_author(&self, name: &str, email: &str) -> zbus::Result<()>;
    /// Uses this SSH key for the Git host from now on: the path of a private key, absolute or starting with `~/`. An
    /// empty one goes back to the key that Doma makes.
    fn choose_git_key(&self, path: &str) -> zbus::Result<()>;

    /// The settings for which this computer has a value of its own, as dotted keys with the item where there is one:
    /// `appearance.wallpaper`, `shortcut.Super+B`. Leaves out what always belongs to one computer, such as displays.
    /// A shortcut that was removed only on this computer is among them too: `Unset` makes any of them the same as on the
    /// others again. Empty if the profile has a single computer.
    fn own(&self) -> zbus::Result<Vec<String>>;
    /// The computers in the profile and what is different on each. Returns a list of [`types::Computer`].
    fn computers(&self) -> zbus::Result<String>;

    /// Computers that ask to read the secrets. Returns a list of [`types::Asking`].
    fn asking(&self) -> zbus::Result<String>;
    /// Lets a computer in, after the owner has compared the code on both screens.
    fn allow(&self, computer: &str, code: &str) -> zbus::Result<()>;
    /// Turns a computer away. It gets nothing, and stops asking.
    fn decline(&self, computer: &str, code: &str) -> zbus::Result<()>;
    /// Whether this computer can read the secrets. Returns [`types::Access`].
    fn access(&self) -> zbus::Result<String>;
    /// What the owner should know about the secrets. Returns [`types::Secrets`].
    fn secrets(&self) -> zbus::Result<String>;
    /// The owner has changed everything that this removed computer could read. It isn't mentioned again.
    fn secrets_replaced(&self, computer: &str) -> zbus::Result<()>;
    /// Makes these words the recovery key, in place of the one before. The owner has written them down and typed them
    /// back. The descriptor only says where to hear them: see `doma_keys::aside`.
    fn set_recovery_key(&self, words: zbus::Fd<'_>) -> zbus::Result<()>;
    /// Lets this computer read the secrets with the recovery key, without asking another one.
    fn recover(&self, words: zbus::Fd<'_>) -> zbus::Result<()>;
    /// Stores a password. It travels as a descriptor, so it is in no message. Whoever listens on the bus gets the descriptor, too, but the owner's
    /// programs can read these passwords anyway.
    fn set_secret(&self, name: &str, value: zbus::Fd<'_>) -> zbus::Result<()>;

    /// Reads the profile in the owner's repository, for a computer that has none yet. Runs nothing. Returns [`types::Opened`].
    fn open(&self, source: &str, computer: &str) -> zbus::Result<String>;
    /// The same for the profile of this computer, if `source` is empty, and put together with another Doma build than the one it
    /// names: a release, an address or a folder with its source.
    fn open_on(&self, source: &str, computer: &str, build: &str) -> zbus::Result<String>;
    /// Asks the network whether the Doma build of an opened profile really is the release that it is called, and returns
    /// [`types::Opened`] again with the answer. Can take a minute. Nothing else has to wait for it.
    fn check_build(&self, snapshot: &str) -> zbus::Result<String>;
    /// What a repository offers as a Doma build. Asks the network, which can take some seconds. `repository` is an address
    /// as in a profile, without the part behind `#`, and empty for the official one. `branch` is the one whose commits to
    /// list, and empty for the one that counts if nobody names one. Returns [`types::BuildsAt`].
    fn builds_at(&self, repository: &str, branch: &str) -> zbus::Result<String>;
    /// Compares a local Doma source with the running system. Empty means the selected folder. Returns [`types::FolderPreview`].
    fn folder_preview(&self, folder: &str) -> zbus::Result<String>;
    /// Saves the reviewed source for the current profile and prepares its system. The job returns the snapshot for `activate`.
    fn prepare_source(&self, snapshot: &str) -> zbus::Result<String>;
    /// A source switch in progress or ready to activate. Returns [`types::SourcePreparation`].
    fn source_preparation(&self) -> zbus::Result<String>;
    /// Which Doma build and which version of the profile are running. Returns [`types::Sources`].
    fn sources(&self) -> zbus::Result<String>;
    /// Uses what `open` or `open_on` has read: on a computer without a profile, everything from the owner's repository, and else
    /// another Doma build. The caller has shown the review. `computers` counts for nothing any more. Returns a job ID.
    fn use_here(&self, snapshot: &str, computers: &[&str]) -> zbus::Result<String>;
    /// Returns [`types::Job`].
    fn job(&self, id: &str) -> zbus::Result<String>;
    fn cancel(&self, id: &str) -> zbus::Result<()>;

    /// Settings that need no build have changed. The dotted keys.
    #[zbus(signal)]
    fn changed(&self, keys: Vec<String>) -> zbus::Result<()>;
    /// Your changes has something new to show.
    #[zbus(signal)]
    fn status_changed(&self) -> zbus::Result<()>;
    /// A [`types::Job`] moved on.
    #[zbus(signal)]
    fn job_changed(&self, job: String) -> zbus::Result<()>;
}

#[zbus::proxy(
    interface = "os.doma.Session1",
    default_service = "os.doma.Session",
    default_path = "/os/doma/Session"
)]
pub trait Session {
    /// Returns a list of [`types::Part`].
    fn parts(&self) -> zbus::Result<String>;
    /// Stops one part and starts it again with its saved state.
    fn restart(&self, part: &str) -> zbus::Result<()>;
    /// Starts an app, or shows it if it is running, with files to open. Returns its process ID.
    fn open(&self, app: &str, files: &[&str], token: &str) -> zbus::Result<u32>;
    /// Ends the app that this process belongs to, at once and without asking it. One of Doma's own isn't started again. For an app
    /// that doesn't answer.
    fn end(&self, pid: u32) -> zbus::Result<()>;
    /// Gives a program that Terminal has started in a tab a group of its own, with all that it starts. So the desktop and the other
    /// apps go before a build in there. Doesn't wait for it.
    fn separate_tab(&self, pid: u32) -> zbus::Result<()>;
    /// Replaces the whole desktop with the build at this store path, windows staying open.
    fn replace(&self, build: &str) -> zbus::Result<()>;
    fn lock(&self) -> zbus::Result<()>;
    #[zbus(property)]
    fn locked(&self) -> zbus::Result<bool>;
    /// The store path of the Doma build that the desktop runs from. After an update it can be older than the system.
    #[zbus(property)]
    fn build(&self) -> zbus::Result<String>;
    /// `restart`, `shut-down`, `sleep` or `sign-out`. If a program asks to wait, the error names it, and the same word with
    /// `-anyway`, such as `restart-anyway`, doesn't ask.
    fn leave(&self, how: &str) -> zbus::Result<()>;
    /// Shows the screen saver of the profile on all displays now, until somebody touches the computer. Asks for no password.
    fn preview_screen_saver(&self) -> zbus::Result<()>;
    /// What counts for power now. Returns [`types::PowerNow`].
    fn power(&self) -> zbus::Result<String>;
    /// Runs in this mode for now: `power-saver`, `balanced` or `performance`. Changes nothing in the profile, and choosing the one
    /// that the profile has at this moment ends it.
    fn choose_power_mode(&self, mode: &str) -> zbus::Result<()>;
    /// Charges the batteries fully this once, although `power.stop-charging-at-80` is on, or stops at 80% again.
    fn charge_fully(&self, on: bool) -> zbus::Result<()>;
    /// The computer stays on although its battery is nearly empty. For the other button there is `leave`.
    fn stay_on(&self) -> zbus::Result<()>;
    /// **Stay awake**, or not any longer: no picture, no lock, no dark display and no sleep by themselves. After so many `minutes` it
    /// ends by itself, and with `0` only when somebody ends it or signs out.
    fn stay_awake(&self, on: bool, minutes: u32) -> zbus::Result<()>;
    /// As long as it stays awake, a closed lid does nothing, or does again what the profile says. If it doesn't stay awake, `true`
    /// also begins that, until somebody ends it. Another time changes nothing about the lid, and the end of it ends this.
    fn stay_awake_with_closed_lid(&self, on: bool) -> zbus::Result<()>;
    /// Something has happened that has a sound: the name of a `doma_profile::SoundEvent`, such as `question`. The session decides
    /// whether anybody hears it, and doesn't say so.
    fn sound(&self, event: &str) -> zbus::Result<()>;
    /// Plays a sound for somebody who wants to hear it, whatever else is going on: `doma`, or a file as in the profile. Returns
    /// when it is over.
    fn hear(&self, event: &str, sound: &str) -> zbus::Result<()>;
    /// [`Session::power`] has something new.
    #[zbus(signal)]
    fn power_changed(&self) -> zbus::Result<()>;
    /// `part` is a [`types::Part`].
    #[zbus(signal)]
    fn part_changed(&self, part: String) -> zbus::Result<()>;
}

#[zbus::proxy(
    interface = "os.doma.Watcher1",
    default_service = "os.doma.Watcher",
    default_path = "/os/doma/Watcher"
)]
pub trait Watcher {
    /// Returns [`types::Watched`].
    fn state(&self) -> zbus::Result<String>;
    /// Whether to lower the priority of what is stuck. If not, everything that is low gets it back.
    fn set_lowers(&self, on: bool) -> zbus::Result<()>;
    /// Gives a program its priority back, by [`types::Noticed::id`]. It isn't lowered again.
    fn put_back(&self, id: u32) -> zbus::Result<()>;
    /// Whether to leave an app alone from now on, by [`types::Noticed::app`]. `name` is what people call it.
    fn leave_alone(&self, app: &str, name: &str, on: bool) -> zbus::Result<()>;
    /// Forgets what is over.
    fn clear(&self) -> zbus::Result<()>;
    /// [`Watcher::state`] has something new.
    #[zbus(signal)]
    fn state_changed(&self) -> zbus::Result<()>;
}

#[zbus::proxy(
    interface = "os.doma.Activation1",
    default_service = "os.doma.Activation",
    default_path = "/os/doma/Activation"
)]
pub trait Activation {
    /// Takes the frozen snapshot folder and hardware file as open descriptors, works out for itself which system
    /// they lead to, and makes that ready. Returns [`types::Prepared`].
    fn prepare(&self, snapshot: zbus::Fd<'_>, hardware: zbus::Fd<'_>) -> zbus::Result<String>;
    /// The same for a computer that has stored passwords. `passwords` is an open file with what
    /// `doma_activation_helper::flake::Passwords::to_json` wrote: they are encrypted, and part of what gets activated.
    fn prepare_with_passwords(
        &self,
        snapshot: zbus::Fd<'_>,
        hardware: zbus::Fd<'_>,
        passwords: zbus::Fd<'_>,
    ) -> zbus::Result<String>;
    /// The installed profile service alone may supply the build server's
    /// results. The helper sends its own package list over a fresh socket.
    fn prepare_folder(
        &self,
        snapshot: zbus::Fd<'_>,
        hardware: zbus::Fd<'_>,
        passwords: zbus::Fd<'_>,
        exchange: zbus::Fd<'_>,
    ) -> zbus::Result<String>;
    /// Switches to a system that `prepare` worked out. `now` or `next-boot`.
    fn switch(&self, prepared: &str, when: &str) -> zbus::Result<()>;
    /// Returns a list of [`types::Generation`], the newest first.
    fn generations(&self) -> zbus::Result<String>;
    /// Switches to a generation that is still on the disk.
    fn go_to(&self, generation: u64, when: &str) -> zbus::Result<()>;
    /// The same as `switch` for the system of a generation that is still on the disk, so nothing has to be prepared. Like any other
    /// system that `switch` leads to, it gets a new number. An older helper doesn't know this.
    fn switch_again(&self, generation: u64, when: &str) -> zbus::Result<()>;
    /// What versions are called in History, by their number, for the menu before the start. The others keep their names. An
    /// older helper doesn't know this.
    fn name_versions(&self, names: &[(u64, &str)]) -> zbus::Result<()>;
    /// What the menu before the start has to offer: one line for each commit that can be started. Replaces the whole list. An
    /// older helper doesn't know this.
    ///
    /// Each has a number, the time it was made in seconds since 1970, the store path of its system, and a name. They are in
    /// the order of the timeline, the newest first, at most 100. The helper never opens the path that it is told. It compares
    /// it with the systems of the generations, and leaves out what isn't among them.
    ///
    /// `here` is the number that a start without a choice leads to, or one that none of them has if that version has no line.
    /// The number 0 stands for the computer as it was left, if no commit is just that: something is uncommitted, or the present
    /// commit hasn't been active here yet. If `here` is 0 as well, the default generation counts for it, whatever system is named
    /// with it. On a visit, `here` is never 0, and 0 is where **Return** leads, with the system that is named.
    fn offer_versions(&self, here: u32, versions: &[(u32, i64, &str, &str)]) -> zbus::Result<()>;

    /// Starts, stops or restarts a service of the system, by the name that systemd has for it, without `.service`: `docker` and
    /// `stop`. Returns once systemd is done with it. Only Doma's profile service may ask, because it asks the owner when a program from
    /// outside wants this. An older helper doesn't know this.
    fn service(&self, name: &str, act: &str) -> zbus::Result<()>;
    /// Removes generations older than this, never the current one or the one before.
    fn tidy(&self, days: u32) -> zbus::Result<u32>;
    #[zbus(signal)]
    fn preparing(&self, prepared: String, text: String, percent: i32) -> zbus::Result<()>;
}

#[zbus::proxy(
    interface = "os.doma.Folders1",
    default_service = "os.doma.Folders",
    default_path = "/os/doma/Folders"
)]
pub trait Folders {
    /// Moves a folder of the caller into persistent storage and mounts it in place. Returns when every file is safe.
    /// Progress arrives as a signal.
    fn keep(&self, path: &str) -> zbus::Result<()>;
    /// Removes the rule from the helper's own list. The folder stays until the next restart.
    fn stop_keeping(&self, path: &str) -> zbus::Result<()>;
    /// Replaces the helper's list with the one in the profile, after an edit by hand.
    fn set_list(&self, paths: &[&str]) -> zbus::Result<()>;
    fn list(&self) -> zbus::Result<Vec<String>>;
    /// Replaces the helper's list of included files outside of kept folders. They come along to the next boot.
    fn set_carried(&self, paths: &[&str]) -> zbus::Result<()>;
    /// Replace both lists together. Only regular files may come along for the second list.
    fn set_carried_files(&self, paths: &[&str], regular: &[&str]) -> zbus::Result<()>;
    /// Returns a list of [`types::Cleared`]: temporary files of earlier boots.
    fn cleared(&self, folder: &str) -> zbus::Result<String>;
    /// Brings one back. Never replaces a file: the result has a name of its own if needed, and is returned.
    fn bring_back(&self, id: &str) -> zbus::Result<String>;
    fn erase(&self, ids: &[&str]) -> zbus::Result<()>;
    fn tidy(&self, days: u32) -> zbus::Result<()>;
    /// `phase` is `copying`, `checking`, `waiting` (with the programs to close in `detail`) or `switching`.
    #[zbus(signal)]
    fn moving(
        &self,
        path: String,
        phase: String,
        done: u64,
        total: u64,
        detail: String,
    ) -> zbus::Result<()>;
}

/// The types are in `doma-guard`, as JSON.
#[zbus::proxy(
    interface = "os.doma.Guard1",
    default_service = "os.doma.Guard",
    default_path = "/os/doma/Guard"
)]
pub trait Guard {
    /// Asks the owner, if nothing allows it yet. Takes `Question` and the process that wants it, and returns `Verdict`. It ends as soon as
    /// that process does. Only for root, and for the vault of Doma Keys.
    fn ask(&self, question: &str, who: zbus::Fd<'_>) -> zbus::Result<String>;
    /// Adds an `Entry` to the log. For the same ones.
    fn write(&self, entry: &str) -> zbus::Result<()>;
    /// Returns `Who`: which program this process is, and who has started it. For the same ones.
    fn who(&self, who: zbus::Fd<'_>) -> zbus::Result<String>;
    /// For a process that looks typed: why it doesn't count as that, such as `~/.bashrc has changed since you signed in.` Empty if it does. The
    /// owner can ask that, too.
    fn changed(&self, who: zbus::Fd<'_>) -> zbus::Result<String>;
    /// Whether a service of Doma has proven that this connection is its own: `Connection` of `doma_guard::proof` as JSON.
    fn proven(&self, connection: &str) -> zbus::Result<bool>;
    /// What this program of the owner is about to do, as JSON of `doma-key-look`, which this starts as the owner. For the same ones. Nobody
    /// may take it for proof, because the owner's programs say it.
    fn look(&self, who: zbus::Fd<'_>) -> zbus::Result<String>;
    /// Returns a list of `Entry`, the newest first. `kind` is one of `Kind`, or empty for all.
    fn log(&self, kind: &str) -> zbus::Result<String>;
    /// Returns a list of `Grant`: what is allowed right now, until some time.
    fn allowed(&self) -> zbus::Result<String>;
    /// The same for what is allowed without an end. Not in the list above, because an older program would show a wrong time for it.
    fn always(&self) -> zbus::Result<String>;
    fn take_back(&self, id: u64) -> zbus::Result<()>;
    /// The log or what is allowed has something new.
    #[zbus(signal)]
    fn guard_changed(&self) -> zbus::Result<()>;
}

/// Protected files, on the same service. The types are in `doma_guard::files`, as JSON.
///
/// systemd starts the guard with the computer, and again if it ends. So the bus never has to: Explorer and the balloons ask again as soon as it
/// is gone, and if that started it, root could not stop it.
#[zbus::proxy(
    interface = "os.doma.GuardFiles1",
    default_service = "os.doma.Guard",
    default_path = "/os/doma/Guard"
)]
pub trait GuardFiles {
    /// Root only. Verified desktop ID, direct Nix executable and SHA-256. Never starts a program.
    #[zbus(no_autostart)]
    fn installed(&self, app: &str) -> zbus::Result<(String, String, String)>;
    /// Returns `State`: the list, and whether it is on. Only for the owner, like everything here.
    #[zbus(no_autostart)]
    fn state(&self) -> zbus::Result<String>;
    /// Whether the kernel knows the caller's executable for this list, or the list is off. After a no, ask again on `files_changed`.
    #[zbus(no_autostart)]
    fn program_ready(&self, thing: &str) -> zbus::Result<bool>;
    /// Takes a `Step` and changes the list. For everybody but Control Panel and Explorer, the owner is asked first.
    #[zbus(no_autostart)]
    fn change(&self, step: &str) -> zbus::Result<()>;
    /// Returns `Seen`: whether this app or program can be allowed for good. Takes a whole path, or `app:` and the ID of an app in a room.
    #[zbus(no_autostart)]
    fn look(&self, program: &str) -> zbus::Result<String>;
    /// Returns a list of `Seen`: who has something open in this folder right now.
    #[zbus(no_autostart)]
    fn using(&self, folder: &str) -> zbus::Result<String>;
    /// Returns a list of `Refused`, the newest first.
    #[zbus(no_autostart)]
    fn refused(&self) -> zbus::Result<String>;
    /// Asks the owner how far one of them is allowed from now on, and does it. Returns `Verdict`.
    #[zbus(no_autostart)]
    fn allow(&self, refused: u64) -> zbus::Result<String>;
    /// Takes `InProfile` and returns `Settled`, without waiting for the owner. Only for the profile service.
    #[zbus(no_autostart)]
    fn settle(&self, profile: &str) -> zbus::Result<String>;
    /// Takes `InRoom` and returns `RoomSaid`. Only for `doma-room`.
    #[zbus(no_autostart)]
    fn room(&self, room: &str) -> zbus::Result<String>;
    /// Only for Explorer and the profile service: they may open what is protected from now on.
    #[zbus(no_autostart)]
    fn here(&self) -> zbus::Result<()>;
    /// Takes a list of whole paths that the owner has picked in the file dialog, and the process that they are for. Only for `doma-portal`.
    #[zbus(no_autostart)]
    fn picked(&self, files: &str, who: zbus::Fd<'_>) -> zbus::Result<()>;
    /// Keeps something protected that Explorer has moved to the Trash. Takes the thing it was from and where it is now. Only for Explorer.
    #[zbus(no_autostart)]
    fn trashed(&self, thing: &str, item: &str) -> zbus::Result<()>;
    /// Takes a list of `Include` and returns `Included`: what the owner has said about protected files in their repository. Only for the profile
    /// service.
    #[zbus(no_autostart)]
    fn include(&self, changes: &str) -> zbus::Result<String>;
    /// The list has changed.
    #[zbus(signal)]
    fn files_changed(&self) -> zbus::Result<()>;
    /// A program was refused, and the owner should hear of it.
    #[zbus(signal)]
    fn refused_something(&self) -> zbus::Result<()>;
}

#[zbus::proxy(
    interface = "os.doma.Starts1",
    default_service = "os.doma.Starts",
    default_path = "/os/doma/Starts"
)]
pub trait Starts {
    /// Returns [`types::Starts`].
    fn list(&self) -> zbus::Result<String>;
    /// Returns [`types::StartsNews`], or `null` if there is nothing that the owner hasn't seen a balloon about.
    fn news(&self) -> zbus::Result<String>;
    /// The owner has seen it.
    fn told(&self, ids: Vec<String>) -> zbus::Result<()>;
    /// Brings these back and lets them start from now on. If this isn't a click in a part of Doma, the owner is asked.
    fn allow(&self, ids: Vec<String>) -> zbus::Result<()>;
    /// Puts away something that was allowed. Only for parts of Doma, and for the owner in a terminal.
    fn take_back(&self, ids: Vec<String>) -> zbus::Result<()>;
    /// The owner has changed these files in a window of Doma, so nobody has to ask about them. For parts of Doma.
    fn declare(&self, paths: Vec<String>) -> zbus::Result<()>;
    /// The guard has asked the owner, and they have changed these files themselves. Takes a list of `doma_starts::kept::Vouched`. Only for root.
    fn vouch(&self, all: &str) -> zbus::Result<()>;
    /// The list is another one.
    #[zbus(signal)]
    fn starts_changed(&self) -> zbus::Result<()>;
}

#[zbus::proxy(
    interface = "os.doma.Confirm1",
    default_service = "os.doma.Confirm",
    default_path = "/os/doma/Confirm"
)]
pub trait Confirm {
    /// Takes [`types::Ask`], shows it and waits for the click. Returns the name of a [`types::Said`]: `yes`, `no`, or `nobody` if the prompt was
    /// closed. One of an older Doma says `no` then.
    fn ask(&self, ask: &str) -> zbus::Result<String>;
    /// Has it prove to the guard that this connection is its own, see `doma_guard::proof`. Any program can take its name.
    fn prove(&self) -> zbus::Result<()>;
}

/// Notification Center in the taskbar.
#[zbus::proxy(
    interface = "os.doma.Notifications1",
    default_service = "org.freedesktop.Notifications",
    default_path = "/os/doma/Notifications"
)]
pub trait Notifications {
    /// Returns a list of [`types::Missed`], the newest first.
    fn missed(&self) -> zbus::Result<String>;
    /// Marks the whole list as read. Older taskbars use this when closing the list.
    fn seen(&self) -> zbus::Result<()>;
    /// Marks just these notifications as read.
    fn mark_read(&self, ids: &[u32]) -> zbus::Result<()>;
    /// Opens the notification or invokes its named action. Keeps its text in the list.
    fn answer(&self, id: u32, action: &str) -> zbus::Result<()>;
    /// Takes these off the list.
    fn forget(&self, ids: &[u32]) -> zbus::Result<()>;
    #[zbus(signal)]
    fn missed_changed(&self) -> zbus::Result<()>;
}

/// Displays and windows that apps see right now. The taskbar shows it the whole time.
#[zbus::proxy(
    interface = "os.doma.Sharing1",
    default_service = "os.doma.Sharing",
    default_path = "/os/doma/Sharing"
)]
pub trait Sharing {
    /// Returns a list of [`types::Shared`], the oldest first.
    fn list(&self) -> zbus::Result<String>;
    /// Ends it at once. The app hears that it is over.
    fn stop(&self, id: &str) -> zbus::Result<()>;
    #[zbus(signal)]
    fn sharing_changed(&self) -> zbus::Result<()>;
}
