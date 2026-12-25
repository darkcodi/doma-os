//! What can go wrong, in sentences for the owner.

use std::io;
use std::path::Path;

/// Something didn't work. The text is a plain sentence, and on the bus the kind becomes the error's name.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{text}")]
pub struct Error {
    pub kind: Kind,
    pub text: String,
}

/// Why, for programs. The names are the codes that all of Doma's interfaces share.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// This caller may not ask.
    Denied,
    /// The request can't be granted as it is: a folder that isn't a snapshot, or a switch that needs a restart.
    Refused,
    /// No such version on the disk.
    NotFound,
    /// Nix couldn't work out or build the system.
    BuildFailed,
    /// Anything else.
    Failed,
}

impl Error {
    pub fn new(kind: Kind, text: impl Into<String>) -> Error {
        Error {
            kind,
            text: text.into(),
        }
    }

    pub fn denied(text: impl Into<String>) -> Error {
        Error::new(Kind::Denied, text)
    }

    pub fn refused(text: impl Into<String>) -> Error {
        Error::new(Kind::Refused, text)
    }

    pub fn not_found(text: impl Into<String>) -> Error {
        Error::new(Kind::NotFound, text)
    }

    pub fn build(text: impl Into<String>) -> Error {
        Error::new(Kind::BuildFailed, text)
    }

    pub fn failed(text: impl Into<String>) -> Error {
        Error::new(Kind::Failed, text)
    }

    /// For the helper's own files: `<place>: <what the system says>`.
    pub fn io(place: &Path, error: impl Into<io::Error>) -> Error {
        Error::failed(format!("{}: {}", place.display(), error.into()))
    }
}

pub type Result<T> = std::result::Result<T, Error>;
