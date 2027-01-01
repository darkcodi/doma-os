//! What Control Panel asks of Doma's other programs. The real thing talks over the bus, see [`crate::bus`].

use crate::page::Sender;
use doma_bus::types::{
    Access, Applied, Cleared, GitAuthor, GitState, Job, Repository, Secrets, Status,
};
use doma_profile::{Change, Setup};
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use zeroize::Zeroizing;

/// An answer that takes its time.
pub type Answer<T> = Pin<Box<dyn Future<Output = Result<T, Fault>> + Send>>;

/// Why something didn't work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fault {
    pub kind: FaultKind,
    /// The sentence for the owner.
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaultKind {
    /// The program that would know isn't running.
    Gone,
    /// There is no such thing.
    NotFound,
    /// The owner changed their mind when they were asked. Nothing to report.
    Declined,
    /// Everything else. The text says it.
    Failed,
}

impl Fault {
    pub fn new(text: impl Into<String>) -> Fault {
        Fault {
            kind: FaultKind::Failed,
            text: text.into(),
        }
    }

    /// The profile service isn't there, or went away while it was asked.
    pub fn gone() -> Fault {
        Fault {
            kind: FaultKind::Gone,
            text: "Your profile can't be reached right now, so nothing here can be changed.".into(),
        }
    }
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

impl std::error::Error for Fault {}

/// What other programs report without being asked.
#[derive(Debug, Clone, PartialEq)]
pub enum News {
    /// Settings are different, by a click, a command or an edit by hand.
    Changed,
    /// What Your changes shows is different: a commit, a visit, a new computer.
    Status,
    Job(Box<Job>),
    /// The profile service has stopped.
    Gone,
    /// It is there again.
    Back,
}

/// Programs that Control Panel talks to. Every call returns at once.
pub trait Service: Send + Sync + 'static {
    /// The setup of this computer, everything put together.
    fn setup(&self) -> Answer<Setup>;
    fn status(&self) -> Answer<Status>;
    /// Icons supplied by apps, including ones already hidden from the tray.
    fn tray_icons(&self) -> Answer<Vec<doma_taskbar::tray_icons::Row>>;
    fn apply(&self, changes: Vec<Change>) -> Answer<Applied>;
    fn apply_in(&self, _page: &'static str, changes: Vec<Change>) -> Answer<Applied> {
        self.apply(changes)
    }
    fn closed_page(&self, _page: &'static str) {}
    /// Builds what needs a build. It then waits in Your changes.
    fn build(&self) -> Answer<()>;
    /// Ends a visit by making the visited version the current one.
    fn keep_version(&self) -> Answer<()>;

    /// Whether this computer can read the secrets.
    fn access(&self) -> Answer<Access>;
    /// What isn't right with the secrets.
    fn secrets(&self) -> Answer<Secrets>;
    fn set_recovery_key(&self, words: Zeroizing<String>) -> Answer<()>;
    fn recover(&self, words: Zeroizing<String>) -> Answer<()>;
    /// Whether 24 words open Doma Keys. **There is one paper for everything,** so new words are made there then, and the profile gets them from
    /// there. `false` also if it is locked or isn't there.
    fn keys_have_words(&self) -> Answer<bool>;

    fn git(&self) -> Answer<GitState>;
    fn git_author(&self) -> Answer<GitAuthor>;
    fn set_git_author(&self, author: GitAuthor) -> Answer<()>;
    /// Whether strangers can read a repository. Goes over the network.
    fn check_repository(&self, address: String) -> Answer<Repository>;
    fn choose_git_key(&self, path: String) -> Answer<()>;
    /// The public half of the key, as one line. Makes the key if there is none yet.
    fn git_key(&self) -> Answer<String>;

    /// Temporary files of earlier boots that are still on the disk.
    fn cleared(&self) -> Answer<Vec<Cleared>>;
    fn open(&self, app: String, files: Vec<String>) -> Answer<()>;
    /// Shows the screen saver of the profile on all displays, until somebody touches the computer. Asks for no password.
    fn preview_screen_saver(&self) -> Answer<()>;
    /// Plays the sound for an event. The answer comes when it is over.
    fn hear(&self, event: String, sound: String) -> Answer<()>;
    /// Locks the session now. Whoever comes back needs the password, also if it is turned off otherwise.
    fn lock(&self) -> Answer<()>;

    /// Reports news for as long as it runs.
    fn watch(&self, tell: Sender<News>) -> Pin<Box<dyn Future<Output = ()> + Send>>;
}
