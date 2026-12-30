//! What can go wrong, in sentences for the owner.

use doma_profile::Problems;
use std::path::{Path, PathBuf};

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Every error leaves the repository usable, and either everything or nothing of what was asked has happened.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{}: {error}", path.display())]
    Io {
        path: PathBuf,
        error: std::io::Error,
    },
    #[error("Git can't be started: {0}. Doma needs it to keep versions of your profile.")]
    NoGit(std::io::Error),
    /// `said` is what Git printed, for the log and for the curious.
    #[error("Doma couldn't {doing}. Git says: {said}")]
    Git { doing: String, said: String },
    #[error("Another program is using Git in {}. Try again when it is done.", .0.display())]
    Busy(PathBuf),
    /// The owner is in the middle of something with Git by hand.
    #[error("A {what} is under way in {}. Finish it with Git first.", folder.display())]
    UnderWay { what: &'static str, folder: PathBuf },
    #[error(
        "Something keeps changing the files in {}. Try again when it is done.",
        .0.display()
    )]
    KeepsChanging(PathBuf),
    /// A file in the profile folder can't be read or replaced.
    #[error("{} is in the way. Move it somewhere else and try again.", .0.display())]
    InTheWay(PathBuf),

    #[error("Your profile can't be read:\n{0}")]
    Broken(Problems),
    /// The version somebody asked for, not the profile on the disk.
    #[error("That version can't be used:\n{0}")]
    BrokenVersion(Problems),
    #[error(
        "The new versions can't be used, so nothing has changed here. Correct them on {computer} and push again:\n{problems}"
    )]
    BrokenThere {
        computer: String,
        problems: Problems,
    },
    #[error(
        "{what} was made with a newer Doma than the one that is running. Update Doma on this computer first."
    )]
    NewerSchema { what: String },

    /// Doma was installed on another computer, which took the place of this one.
    #[error(
        "Another computer has taken the place of this one in your repository, so what is new there isn't for this one. Nothing has changed here. Give this computer a repository of its own in Control Panel, under Git."
    )]
    Replaced,

    #[error("There is no version {0}.")]
    NoSuchVersion(String),
    #[error("The change \"{0}\" isn't there any more. Look at your changes again.")]
    NoSuchChange(String),
    /// Two changes in one line, for example. The file is named.
    #[error(
        "This change can't be told apart from the others in {0}. Take all changes in that file together."
    )]
    NotAlone(String),
    /// The picked changes only work together with others that weren't picked.
    #[error("These changes need another one that isn't among them:\n{0}")]
    Needs(Problems),
    #[error("There is nothing to commit.")]
    NothingToCommit,
    #[error("{0}")]
    InvalidAuthor(&'static str),
    #[error("You are looking at an earlier version. Return or keep this version first.")]
    Visiting,
    #[error("You aren't looking at another version.")]
    NotVisiting,

    #[error(
        "Your profile has no repository to push to yet. Enter its address in Control Panel, under Git."
    )]
    NoRemote,
    #[error("\"{0}\" isn't an address of a Git repository.")]
    BadAddress(String),
    #[error(
        "The SSH key {} isn't there. Choose or create one in Control Panel, under Git.",
        .0.display()
    )]
    NoKey(PathBuf),
    #[error(
        "{host} didn't let Doma in. Add this computer's SSH key to your account there, and check the address in Control Panel, under Git."
    )]
    NotLetIn { host: String },
    #[error(
        "{host} identifies itself with another key than before. If the owner of the server announced a new key, remove the old one with \"ssh-keygen -R {host}\". If not, somebody may be pretending to be {host}."
    )]
    OtherHostKey { host: String },
    #[error("{host} can't be reached. Check your network connection.")]
    Unreachable { host: String },
    #[error("There is no repository at {0}, or this computer's SSH key may not open it.")]
    NoRepository(String),
    #[error("Your repository doesn't accept the push: {0}")]
    PushRefused(String),
    /// Something in the versions has to stay here. The sentence says what.
    #[error("{0}")]
    Held(String),
    #[error("Cancelled.")]
    Cancelled,
}

/// Whether a newer Doma made the profile. Then all other problems would be guesses.
pub(crate) fn is_newer(problems: &Problems) -> bool {
    problems.0.iter().any(|p| p.code == "newer-schema")
}

impl Error {
    /// The profile in the folder can't be used.
    pub(crate) fn broken(problems: Problems) -> Error {
        if is_newer(&problems) {
            let what = "Your profile".into();
            return Error::NewerSchema { what };
        }
        Error::Broken(problems)
    }

    /// A version that somebody asked for can't be used.
    pub(crate) fn broken_version(problems: Problems) -> Error {
        if is_newer(&problems) {
            let what = "That version".into();
            return Error::NewerSchema { what };
        }
        Error::BrokenVersion(problems)
    }

    /// The code that travels over the bus. The same words as everywhere in Doma.
    pub fn code(&self) -> &'static str {
        match self {
            Error::Busy(_) | Error::UnderWay { .. } => "busy",
            Error::KeepsChanging(_) => "changed",
            Error::Broken(_) | Error::BrokenVersion(_) | Error::BrokenThere { .. } => {
                "invalid-profile"
            }
            Error::NewerSchema { .. } => "newer-schema",
            Error::NoSuchVersion(_) | Error::NoSuchChange(_) => "not-found",
            Error::NothingToCommit
            | Error::InvalidAuthor(_)
            | Error::NotAlone(_)
            | Error::Needs(_)
            | Error::Visiting
            | Error::NotVisiting
            | Error::InTheWay(_) => "refused",
            Error::NoGit(_) => "unavailable",
            _ => "failed",
        }
    }
}

/// For `map_err`: says which file it was.
pub(crate) fn at(path: impl AsRef<Path>) -> impl FnOnce(std::io::Error) -> Error {
    let path = path.as_ref().to_path_buf();
    move |error| Error::Io { path, error }
}

/// The same for errors of system calls.
pub(crate) fn at_os(path: impl AsRef<Path>) -> impl FnOnce(rustix::io::Errno) -> Error {
    let path = path.as_ref().to_path_buf();
    move |error| Error::Io {
        path,
        error: error.into(),
    }
}
