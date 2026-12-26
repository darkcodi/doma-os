//! What can go wrong, in sentences for the owner.

use std::io;
use std::path::{Path, PathBuf};

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// No error touches a file of the owner.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{}: {error}", path.display())]
    Io { path: PathBuf, error: io::Error },
    #[error("{name} can't be started: {error}. Doma needs it to run another desktop.")]
    NoProgram {
        name: &'static str,
        error: io::Error,
    },
    /// Entries that keep a file out of the copy, whose file isn't there any more. Somebody may have renamed it with
    /// another program, and then nothing keeps it out under its new name.
    #[error(
        "The profile keeps these out of a preview, but they are gone: {}. If one was renamed or moved, the preview could \
         read it under its new name. Look for them in Explorer first.",
        .0.join(", ")
    )]
    Gone(Vec<String>),
    #[error("Files were renamed or removed while Doma copied them. Try again when that is done.")]
    KeepsChanging,
    #[error("This system can't be started: {0}")]
    System(String),
    /// `said` is what the programs printed.
    #[error("The preview didn't start. {said}")]
    NotStarted { said: String },
    #[error("The preview is still running. Close it first.")]
    Running,
    #[error("The preview has ended.")]
    Ended,
    #[error("There is no preview {0} any more.")]
    NoSuchPreview(String),
    #[error("{0} isn't in the preview any more.")]
    NotThere(String),
    #[error("{device} can't be used in the preview: {why}")]
    Usb { device: String, why: String },
}

impl Error {
    /// The code that travels over the bus. The same words as everywhere in Doma.
    pub fn code(&self) -> &'static str {
        match self {
            Error::Gone(_) => "needs-answer",
            Error::KeepsChanging => "keeps-changing",
            Error::Running => "busy",
            Error::Usb { .. } | Error::Ended => "refused",
            Error::NoSuchPreview(_) | Error::NotThere(_) => "not-found",
            Error::NoProgram { .. } => "unavailable",
            Error::Io { .. } | Error::System(_) | Error::NotStarted { .. } => "failed",
        }
    }
}

/// For `map_err`: says which file it was.
pub(crate) fn at<E: Into<io::Error>>(path: impl AsRef<Path>) -> impl FnOnce(E) -> Error {
    let path = path.as_ref().to_path_buf();
    move |error| Error::Io {
        path,
        error: error.into(),
    }
}
