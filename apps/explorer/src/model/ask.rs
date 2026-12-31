//! What the model wants from the world, and what the world has to say.

use crate::disk::archive::Refused;
use crate::disk::back::{Like, Older, Thing};
use crate::disk::drives::Drive;
use crate::disk::inspect::Found;
use crate::disk::read::Entry;
use crate::disk::transfer::{Answer, Order, Progress, Question, Sum};
use crate::disk::trash::Trashed;
use crate::disk::watch::{Changes, Closeness};
use crate::model::{Answers, Closed, Fullness, Openers, Rights};
use doma_bus::types::{Cleared, FileVersion, Job, Status};
use doma_guard::files::Seen;
use doma_profile::{Change, Setup};
use doma_protected_windows::Apps;
use doma_protected_windows::picker::Wanted;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;

/// A sentence for the owner about what went wrong.
pub type Sentence = String;

/// Something that takes time. The model goes on without waiting for it.
///
/// `turn` comes back with the answer. An answer to an older turn is thrown away, because the window has moved on.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    /// The contents of a folder.
    Read {
        folder: PathBuf,
        turn: u64,
    },
    /// Everything in a folder and below that has these words in its name. Answered as [`News::Read`].
    Find {
        folder: PathBuf,
        turn: u64,
        words: String,
        hidden: bool,
    },
    /// The folders in a folder, for the tree.
    Branch(PathBuf),
    /// Which folders in this one have a name that begins like this. Answered by [`News::Folders`].
    Folders {
        folder: PathBuf,
        begins: String,
        turn: u64,
    },
    /// How many things are in each of these folders inside of it.
    Count {
        folder: PathBuf,
        turn: u64,
        names: Vec<OsString>,
        hidden: bool,
    },
    /// Exactly these folders are of interest from now on.
    Watch(Vec<(PathBuf, Closeness)>),
    /// Where a link leads.
    Follow(PathBuf),
    NewFolder(PathBuf),
    /// Makes an empty text file in this folder.
    NewFile(PathBuf),
    Shortcuts {
        parent: String,
        into: PathBuf,
        paths: Vec<PathBuf>,
    },
    Rename {
        from: PathBuf,
        to: PathBuf,
    },
    /// Gives all of these this name, with numbers.
    RenameAll {
        paths: Vec<PathBuf>,
        name: String,
    },
    /// Takes that back, from where, to where.
    RenameBack(Vec<(PathBuf, PathBuf)>),
    /// Copying, moving, and putting things into the Trash. They show progress and can be stopped.
    Transfer {
        work: u64,
        order: Order,
    },
    ToTrash {
        work: u64,
        items: Vec<(PathBuf, Option<String>)>,
    },
    /// Takes back what a transfer has brought, and brings back what that has replaced. Shows progress and can be stopped.
    TakeBack {
        work: u64,
        things: Vec<Thing>,
    },
    /// Erases these for good. With each of them the folders at or in it that Doma keeps, and may empty.
    EraseFiles {
        work: u64,
        items: Vec<(PathBuf, Vec<PathBuf>)>,
    },
    /// Unpacks an archive into a new folder in this one. Shows progress and can be stopped, and so does the next one.
    Extract {
        work: u64,
        archive: PathBuf,
        into: PathBuf,
        password: Option<Password>,
        closed: Box<Closed>,
    },
    /// Makes a ZIP of these.
    Compress {
        work: u64,
        items: Vec<PathBuf>,
        into: PathBuf,
        name: String,
    },
    /// Removes the originals that a transfer has held back.
    Finish(u64),
    /// Leaves them where they are after all.
    Forget(u64),
    Answer {
        work: u64,
        answer: Answer,
        all: bool,
    },
    Stop(u64),
    /// Sends files to another device of the private network. Shows progress and can be stopped, too.
    Send {
        work: u64,
        device: String,
        files: Vec<PathBuf>,
    },
    StopSending(u64),
    /// Removes half copies that were left behind when Explorer ended: this one, and those directly in the folder.
    CleanUp {
        into: Option<PathBuf>,
        unfinished: Option<PathBuf>,
    },

    /// Whether `~/Desktop` and `~/Projects` are there.
    Desk,
    /// What is in the Trash.
    Trash,
    PutBack(Vec<Trashed>),
    Erase(Vec<Trashed>),

    /// Do these hold keys or large files?
    Inspect {
        paths: Vec<PathBuf>,
        turn: u64,
    },
    /// How large the file system is where this folder is.
    Space {
        path: PathBuf,
        turn: u64,
    },
    /// How full the disk is that is mounted here.
    Full(PathBuf),
    /// What the disk is that Doma is on.
    LocalDisk,
    /// How much there is in it, and what opens it.
    Measure {
        path: PathBuf,
        turn: u64,
    },
    /// Whether a file may be changed, and may run as a program.
    Rights {
        path: PathBuf,
        change: bool,
        run: bool,
    },

    /// The app icon shared by all 3MF files.
    ModelIcon {
        turn: u64,
    },
    /// Which apps open all of these files.
    Openers {
        files: Vec<PathBuf>,
        turn: u64,
    },
    /// Opens a file with the app for it.
    Open(PathBuf),
    /// Opens files with this app. The name is for a sentence if that fails.
    OpenWith {
        files: Vec<PathBuf>,
        app: String,
        name: String,
    },
    /// Opens a terminal in a folder.
    Terminal(PathBuf),
    /// Opens a web page in the browser.
    Browse(String),
    /// Opens Software, without naming an app: Doma suggests none.
    Software,
    /// The page in Control Panel about how long files stay.
    Settings(String),
    /// Opens System Properties, which are the properties of this computer.
    About,
    /// Opens the installer.
    Installer,

    /// The profile of this computer.
    Setup,
    /// What isn't committed.
    Status,
    /// Which of these folders only stay until the next restart.
    Lapsing(Vec<String>),
    Keep(String),
    StopKeeping(String),
    Cancel(String),
    /// Changes to the profile. `about` names the file for a sentence if it fails.
    Apply {
        changes: Vec<Change>,
        about: String,
    },
    Versions {
        path: String,
        turn: u64,
    },
    /// All apps with what they may do.
    Apps {
        turn: u64,
    },
    ChangeApps(Box<Rights>),
    /// Changes the list of protected files.
    Protect(Vec<doma_guard::files::Step>),
    /// Who has something open in a folder that may get onto it.
    Using {
        folder: PathBuf,
        turn: u64,
    },
    /// Which programs there are, for the window that picks one.
    Programs,
    /// Whether this one can be on the list.
    LookAt {
        window: String,
        turn: u64,
        apps: Arc<Apps>,
        wanted: Wanted,
    },
    /// These are in the Trash now, and stay protected there: what they belonged to, and where they are.
    Trashed(Vec<(String, PathBuf)>),
    /// Ends an app and opens it again.
    RestartApp(String),
    BringBack {
        path: String,
        version: String,
    },
    /// Puts an earlier version where it can be looked at, and nowhere else.
    ViewVersion {
        path: String,
        version: String,
    },
    /// Asks where an earlier version should go, and puts it there.
    CopyVersion {
        path: String,
        version: String,
    },

    Cleared,
    BringBackCleared(Vec<String>),
    EraseCleared(Vec<String>),

    /// Opens a drive.
    Mount(String),
    /// Opens the encryption of a drive.
    Unlock {
        drive: String,
        password: Password,
    },
    /// Makes sure that everything is written, so that a drive can be taken out.
    Eject(String),

    /// Comes back as [`News::Time`] after this many milliseconds.
    Wait {
        ms: u64,
        token: u64,
    },
}

/// A password on its way. It never shows up in a log or a saved state.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Password(String);

impl Password {
    pub fn new(text: impl Into<String>) -> Self {
        Password(text.into())
    }

    pub fn reveal(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl std::fmt::Debug for Password {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Password")
    }
}

/// Why a file didn't open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotOpened {
    /// No app on this computer opens files like this.
    NoApp,
    /// It is a link, and what it leads to isn't there.
    Link(PathBuf),
    Because(Sentence),
}

/// Why a way leads nowhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Astray {
    /// Nothing has this name.
    Nothing,
    /// It is a link, and what it leads to isn't there.
    Link(PathBuf),
    Because(Sentence),
}

pub use doma_bus::types::KeepStep as Moving;

/// What a file can tell about itself, for Properties.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Facts {
    pub sum: Sum,
    /// Still adding up.
    pub more: bool,

    pub change: bool,
    pub run: bool,
    /// It belongs to this person, so its rights can be changed.
    pub own: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum News {
    Read {
        folder: PathBuf,
        turn: u64,
        result: Result<Vec<Entry>, Sentence>,
    },
    Counted {
        folder: PathBuf,
        turn: u64,
        counts: Vec<(OsString, Option<u64>)>,
    },
    /// Bytes that are free where a folder is, if anybody knows.
    Free {
        folder: PathBuf,
        bytes: Option<u64>,
    },
    /// The folders in a folder, and whether there are folders in them.
    Branch {
        folder: PathBuf,
        inside: Vec<(OsString, bool)>,
    },
    Folders {
        turn: u64,
        names: Vec<OsString>,
        /// These are all of them.
        whole: bool,
    },
    Changed(Changes),
    /// Where a link leads, and whether that is a folder.
    Followed {
        link: PathBuf,
        to: Result<(PathBuf, bool), Astray>,
    },
    /// These folders are there, or aren't.
    Desk {
        desktop: bool,
        projects: bool,
        /// Doma can be installed from where it runs.
        installer: bool,
    },
    NewFolder(Result<PathBuf, Sentence>),
    NewFile(Result<PathBuf, Sentence>),
    Shortcuts {
        parent: String,
        done: crate::disk::shortcuts::Shortcuts,
    },
    Renamed {
        from: PathBuf,
        to: PathBuf,
        result: Result<(), Sentence>,
    },
    RenamedAll {
        /// From where, to where.
        done: Vec<(PathBuf, PathBuf)>,
        /// What keeps its name, and why.
        left: Vec<(PathBuf, Sentence)>,
        back: bool,
    },
    /// The folder is mounted, so it has to be copied to get another name.
    RenameNeedsCopy {
        from: PathBuf,
        to: PathBuf,
    },

    Progress {
        work: u64,
        progress: Progress,
    },
    Question {
        work: u64,
        question: Question,
    },
    Transferred {
        work: u64,
        done: Outcome,
    },

    /// The devices that take files now. `None` if this computer isn't connected to any.
    Devices(Option<Vec<Device>>),
    /// The end of [`Ask::Send`].
    Sent {
        work: u64,
        done: Sent,
    },

    Trash(Result<Vec<Trashed>, Sentence>),
    PutBack(Vec<(Trashed, Result<PathBuf, Sentence>)>),
    Erased(Result<(), Sentence>),

    Inspected {
        turn: u64,
        found: Found,
    },
    Measured {
        turn: u64,
        facts: Facts,
    },
    RightsSet(Result<(), Sentence>),
    ModelIcon {
        turn: u64,
        icon: Option<super::AppIcon>,
    },
    Openers {
        turn: u64,
        found: Openers,
    },

    Opened {
        path: PathBuf,
        result: Result<(), NotOpened>,
    },
    /// For everything else that is started. The name and what went wrong.
    NotStarted {
        what: String,
        why: Sentence,
    },

    Setup(Result<Box<Setup>, Sentence>),
    /// These keys of the profile are different now.
    ProfileChanged(Vec<String>),
    StatusChanged,
    Status(Result<Box<Status>, Sentence>),
    Lapsing(Vec<(String, bool)>),
    /// The folder is on its way, and this is the job.
    KeepStarted {
        folder: String,
        job: Result<String, Sentence>,
    },
    Job(Job),
    StoppedKeeping {
        folder: String,
        result: Result<(), Sentence>,
    },
    Applied {
        about: String,
        result: Result<(), Sentence>,
    },
    Versions {
        turn: u64,
        result: Result<Vec<FileVersion>, Sentence>,
    },
    Apps {
        turn: u64,
        result: Result<Box<Answers>, Sentence>,
    },
    /// Some app may do something else now.
    RightsChanged,
    /// Which files are protected. An error if the guard is gone.
    Protection(Result<Box<doma_guard::files::State>, Sentence>),
    /// [`Ask::Protect`] is done, or can't be.
    Protected(Result<(), Sentence>),
    Using {
        turn: u64,
        using: Vec<Seen>,
    },
    Programs(Arc<Apps>),
    LookedAt {
        window: String,
        turn: u64,
        seen: Result<Seen, Sentence>,
    },
    /// These run and have to be started again for all of it to count: IDs and names.
    AppsChanged(Result<Vec<(String, String)>, Sentence>),
    BroughtBack {
        path: String,
        result: Result<String, Sentence>,
    },
    /// An earlier version is there. With a file, somebody wants to look at it.
    VersionThere {
        path: String,
        result: Result<Option<PathBuf>, Sentence>,
    },
    /// How large the file system is, and how much of it is free.
    Space {
        turn: u64,
        all: u64,
        free: u64,
    },
    /// `None` if the disk doesn't say it.
    Full {
        place: PathBuf,
        full: Option<Fullness>,
    },
    /// `None` if Doma runs from a drive, and `/` is in memory.
    LocalDisk(Option<Drive>),
    /// The profile service isn't on the bus any more, or is back.
    Service(bool),

    Cleared(Result<Vec<Cleared>, Sentence>),
    /// Where the files are now.
    BroughtBackCleared(Vec<Result<String, Sentence>>),
    ErasedCleared(Result<(), Sentence>),

    Drives(Vec<Drive>),
    Mounted {
        drive: String,
        result: Result<PathBuf, Sentence>,
    },
    Unlocked {
        drive: String,
        result: Result<(), Sentence>,
    },
    Ejected {
        drive: String,
        result: Result<(), Sentence>,
    },

    Time(u64),
}

/// Another device in the private network, for **Send to**.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub icon: &'static str,
}

/// What came out of sending files.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sent {
    /// Files that didn't get there, and why.
    pub left: Vec<(PathBuf, Sentence)>,
    pub stopped: bool,
}

/// What came out of a transfer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outcome {
    /// From where, to where.
    pub landed: Vec<(PathBuf, PathBuf)>,
    /// Folders that were there before, and only got something new in them.
    pub merged: Vec<PathBuf>,
    /// What had one of the places in `landed` before.
    pub replaced: Vec<(PathBuf, Older)>,
    /// What copies looked like when they were new.
    pub like: Vec<(PathBuf, Like)>,
    /// What is in the Trash now.
    pub trashed: Vec<Trashed>,
    /// What [`Ask::TakeBack`] has brought back.
    pub restored: Vec<PathBuf>,
    /// What it has put into the Trash with changes that came after the copy.
    pub changed: Vec<PathBuf>,
    /// What didn't work and nobody has been asked about, and what else there is to know.
    pub notes: Vec<(PathBuf, String)>,
    /// Empty folders that go with the next restart.
    pub leftovers: Vec<PathBuf>,
    /// Originals wait for [`Ask::Finish`].
    pub held: bool,
    pub stopped: bool,
    /// Why nothing came out of [`Ask::Extract`] or [`Ask::Compress`], and the archive.
    pub refused: Option<(PathBuf, Refused)>,
}
