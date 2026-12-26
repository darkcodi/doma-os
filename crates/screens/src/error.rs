//! What can go wrong around a screen, in plain sentences.

use crate::protocol::Failure;
use std::io;
use std::path::Path;

/// Everything that can go wrong. Its text is for the owner.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// A full sentence with the place and a way out.
    #[error("{0}")]
    Refused(String),
    /// `what` says what was being done, such as `Can't read tests/cases/explorer/persistence.toml`.
    #[error("{what}: {error}")]
    Io { what: String, error: io::Error },
    /// The programs of a screen didn't come up. For a test, that is a failure like any other.
    #[error("{0}")]
    DidntStart(String),
    /// A step failed. The screen is still open.
    #[error("{}", .0.message)]
    Step(Box<Failure>),
}

/// What nearly everything here returns.
pub type Result<T, E = Error> = std::result::Result<T, E>;

impl Error {
    /// For something that can't be done as asked.
    pub fn refused(message: impl Into<String>) -> Error {
        Error::Refused(message.into())
    }

    /// For something that the system refused.
    pub fn io(what: impl Into<String>, error: impl Into<io::Error>) -> Error {
        Error::Io {
            what: what.into(),
            error: error.into(),
        }
    }

    pub(crate) fn reading(path: &Path) -> impl FnOnce(io::Error) -> Error {
        let what = format!("Can't read {}", path.display());
        move |error| Error::Io { what, error }
    }

    pub(crate) fn writing(path: &Path) -> impl FnOnce(io::Error) -> Error {
        let what = format!("Can't write {}", path.display());
        move |error| Error::Io { what, error }
    }
}

/// ` Did you mean "wallpaper"?`, or nothing if no name is close.
pub(crate) fn did_you_mean<'a>(given: &str, known: impl IntoIterator<Item = &'a str>) -> String {
    let given = given.to_lowercase();
    known
        .into_iter()
        .map(|name| (strsim::jaro_winkler(&given, &name.to_lowercase()), name))
        .filter(|(likeness, _)| *likeness > 0.8)
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, name)| format!(" Did you mean \"{name}\"?"))
        .unwrap_or_default()
}

/// `a`, `a and b`, `a, b and c`.
pub(crate) fn listed(names: &[String]) -> String {
    match names {
        [] => "none".into(),
        [one] => one.clone(),
        [most @ .., last] => format!("{} and {last}", most.join(", ")),
    }
}
