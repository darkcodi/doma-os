//! What an app asks, as plain data, and who gets the answer.
//!
//! A model never calls anything. It leaves an [`Asked`] in its [`Desk`], and somebody else carries it to the service.
//! The answer comes back with the same ticket, or never. So a test can answer late, in another order or not at all, and
//! an answer to a question that nobody has any more goes nowhere.

use doma_bus::types::{
    Applied, Drive, Job, Opened, ShareRequest, ShareReview, SharedFile, Sources, Status,
};
use doma_profile::{Change, Setup};
use std::collections::BTreeMap;
use std::fmt;
use zeroize::Zeroizing;

/// A passphrase. Wiped from memory when it goes away, and never part of a log.
#[derive(Clone, PartialEq, Eq)]
pub struct Passphrase(Zeroizing<String>);

impl Passphrase {
    pub fn new(text: impl Into<String>) -> Passphrase {
        Passphrase(Zeroizing::new(text.into()))
    }
    pub fn reveal(&self) -> &str {
        &self.0
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for Passphrase {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("Passphrase(…)")
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    /// The setup of this computer.
    Setup,
    Status,
    /// Which Doma build and which version of the profile are running.
    Sources,
    Apply(Vec<Change>),
    /// Builds what isn't active yet.
    Build,
    Activate(String),

    /// Reads a profile. Runs nothing.
    Open {
        /// Empty for the owner's own profile.
        source: String,
        /// Empty if nobody has chosen one.
        computer: String,
        /// Another Doma build than the one it was made with.
        build: Option<String>,
    },
    /// Whether the build of an opened profile is the official release that it is called. Answered with
    /// [`Answer::Opened`].
    CheckBuild(String),
    TryDesktop(String),
    /// The files made or changed inside a preview, by its job.
    PreviewFiles(String),
    TakeFiles {
        job: String,
        paths: Vec<String>,
    },
    /// Freezes the profile of a preview as it is now.
    PreviewSetup(String),
    EndPreview(String),
    SaveAs {
        snapshot: String,
        folder: String,
    },
    UseHere {
        snapshot: String,
        computers: Vec<String>,
    },

    /// Looks at everything that would go along. Nothing leaves the computer.
    Review(ShareRequest, Option<Passphrase>),
    /// Shares exactly what this review listed.
    Share(String),
    Drives,

    Job(String),
    Cancel(String),

    /// Shows files or folders, or a page such as `doma:settings/git`, in one of Doma's apps.
    Show {
        app: String,
        what: Vec<String>,
    },
    /// What is in a folder on the disk.
    Folder(String),
    /// The first name in a folder that isn't taken: `my-desktop.doma`, then `my-desktop-2.doma`.
    FreeName {
        folder: String,
        name: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    Setup(Box<Setup>),
    Status(Status),
    Sources(Sources),
    Applied(Applied),
    Opened(Box<Opened>),
    Files(Vec<SharedFile>),
    Review(Box<ShareReview>),
    Drives(Vec<Drive>),
    Job(Job),
    /// Something with a name of its own: a job, a snapshot, a file name.
    Name(String),
    Names(Vec<String>),
    Entries(Vec<Entry>),
    Done,
}

/// Something in a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub folder: bool,
    pub size: u64,
}

/// Why something didn't work, as a sentence for the owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub code: Code,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    /// Doma's service isn't running, or went away before it answered.
    Unavailable,
    NotFound,
    Refused,
    Busy,
    /// Files changed since they were looked at.
    Changed,
    /// The service is older than this app and doesn't know the question.
    Unknown,
    Failed,
}

impl Failure {
    pub fn new(code: Code, text: impl Into<String>) -> Failure {
        Failure {
            code,
            text: text.into(),
        }
    }
    pub fn gone() -> Failure {
        Failure::new(
            Code::Unavailable,
            "Doma’s service has stopped. It starts again by itself.",
        )
    }
}

pub type Ticket = u64;
pub type Reply = Result<Answer, Failure>;

#[derive(Debug, Clone, PartialEq)]
pub struct Asked {
    pub ticket: Ticket,
    pub ask: Ask,
}

/// What the service says without being asked.
#[derive(Debug, Clone, PartialEq)]
pub enum News {
    Job(Box<Job>),
    /// Settings have changed, here or in the files.
    Changed,
    StatusChanged,
    /// The service went away. Whatever was asked gets no answer.
    Gone,
    /// It is back, and knows nothing about earlier jobs.
    Back,
}

/// Open questions, each with the reason it was asked.
#[derive(Debug)]
pub struct Desk<Why> {
    next: Ticket,
    open: BTreeMap<Ticket, Why>,
    out: Vec<Asked>,
}

impl<Why> Default for Desk<Why> {
    fn default() -> Self {
        Desk {
            next: 1,
            open: BTreeMap::new(),
            out: Vec::new(),
        }
    }
}

impl<Why: PartialEq> Desk<Why> {
    pub fn ask(&mut self, why: Why, ask: Ask) {
        let ticket = self.next;
        self.next += 1;
        self.open.insert(ticket, why);
        self.out.push(Asked { ticket, ask });
    }

    /// Asks again for the same reason. An answer to the earlier question doesn't count any more.
    pub fn ask_anew(&mut self, why: Why, ask: Ask) {
        self.forget(|open| *open == why);
        self.ask(why, ask);
    }

    pub fn forget(&mut self, which: impl Fn(&Why) -> bool) {
        let open = &mut self.open;
        // What nobody has carried away yet doesn't have to go at all.
        self.out
            .retain(|asked| !open.get(&asked.ticket).is_some_and(&which));
        open.retain(|_, why| !which(why));
    }

    pub fn is_waiting(&self, which: impl Fn(&Why) -> bool) -> bool {
        self.open.values().any(which)
    }

    /// Why this was asked. `None` if nobody wants to know any more.
    pub fn answered(&mut self, ticket: Ticket) -> Option<Why> {
        self.open.remove(&ticket)
    }

    /// All open questions, which will never be answered.
    pub fn give_up(&mut self) -> Vec<Why> {
        self.out.clear();
        std::mem::take(&mut self.open).into_values().collect()
    }

    /// What has to be carried to the service now.
    pub fn take(&mut self) -> Vec<Asked> {
        std::mem::take(&mut self.out)
    }
}

/// Something that takes a moment and can fail.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Load<T> {
    #[default]
    Loading,
    Ready(T),
    Failed(Failure),
}

impl<T> Load<T> {
    pub fn ready(&self) -> Option<&T> {
        match self {
            Load::Ready(value) => Some(value),
            _ => None,
        }
    }
    pub fn failure(&self) -> Option<&Failure> {
        match self {
            Load::Failed(failure) => Some(failure),
            _ => None,
        }
    }
    pub fn is_loading(&self) -> bool {
        matches!(self, Load::Loading)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_to_a_forgotten_question_goes_nowhere() {
        let mut desk = Desk::default();
        desk.ask("status", Ask::Status);
        let first = desk.take()[0].ticket;
        desk.ask_anew("status", Ask::Status);
        let second = desk.take()[0].ticket;
        assert_eq!(desk.answered(first), None);
        assert_eq!(desk.answered(second), Some("status"));
        assert_eq!(desk.answered(second), None, "only once");
    }

    #[test]
    fn a_question_that_is_replaced_before_it_left_is_never_asked() {
        let mut desk = Desk::default();
        desk.ask("drives", Ask::Drives);
        desk.ask("status", Ask::Status);
        desk.ask_anew("drives", Ask::Drives);
        let asked: Vec<Ask> = desk.take().into_iter().map(|a| a.ask).collect();
        assert_eq!(asked, [Ask::Status, Ask::Drives]);
    }

    #[test]
    fn a_passphrase_is_never_printed() {
        let ask = Ask::Review(ShareRequest::default(), Some(Passphrase::new("lighthouse")));
        assert!(!format!("{ask:?}").contains("lighthouse"));
    }
}
