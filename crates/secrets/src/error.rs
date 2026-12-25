use std::path::{Path, PathBuf};

/// What can go wrong, in plain sentences for the owner. None of them contains the content of a secret.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    #[error(
        "This computer can't open {0} yet. Allow it from another of your computers, or use your recovery key."
    )]
    NotAllowed(String),
    #[error("That isn't the recovery key of this profile.")]
    WrongRecoveryKey,
    /// What was typed can't be a recovery key. Says which word to look at, and may suggest one. It is meant for the
    /// screen and not for a log, because the suggestion is probably right.
    #[error("{0}")]
    MistypedRecoveryKey(String),
    #[error(
        "This profile has no recovery key yet. Make one first, so that you can always open your secrets."
    )]
    NotSetUp,
    #[error("This profile already has a recovery key.")]
    AlreadySetUp,
    /// The key behind a request is another one than when its code was shown.
    #[error(
        "The key of {0} has changed since you compared the code. Compare the new code on both screens."
    )]
    KeyChanged(String),
    /// A secret for a single computer that has no key yet. Nobody could open it later but the recovery key.
    #[error("{0} can't read secrets yet. Allow it first, and then choose what it gets.")]
    NoKey(String),
    #[error("There is no encrypted {0} in your repository.")]
    NotFound(String),
    #[error("{0} is damaged and can't be opened. Bring back an earlier version of it.")]
    Damaged(String),
    #[error(
        "secrets/keys.toml was written by a newer Doma. Update this computer before you change its secrets."
    )]
    Newer,
    /// Another computer has stored a version that this one can't open. It may be the newer one.
    #[error(
        "Your repository has a version of {0} that this computer can't open yet, so it wasn't replaced. Allow this \
         computer from another of yours, or use your recovery key."
    )]
    Unseen(String),
    #[error("{0} is being written to by a program right now. Try again once the program is done.")]
    BeingWritten(String),
    #[error("{path}: {error}")]
    Io {
        path: PathBuf,
        error: std::io::Error,
    },
    #[error("{0}")]
    Other(String),
}

impl Error {
    pub(crate) fn io(path: &Path, error: impl Into<std::io::Error>) -> Error {
        Error::Io {
            path: path.to_owned(),
            error: error.into(),
        }
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;
