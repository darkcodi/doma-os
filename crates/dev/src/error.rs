//! What can go wrong, in plain sentences.

use crate::result::RunResult;
use std::io;
use std::path::Path;

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// After an error, no branch and no index has changed.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// `what` says what was being done, such as `Can't read …/task.json`.
    #[error("{what}: {error}")]
    Io { what: String, error: io::Error },
    #[error(
        "Git can't be started: {0}. Install it, or open the development environment with \"nix develop\"."
    )]
    NoGit(io::Error),
    /// `said` is what Git printed.
    #[error("Doma couldn't {doing}. Git says: {said}")]
    Git { doing: String, said: String },
    /// Something else is in the middle of the same work.
    #[error("{0}")]
    Busy(String),
    /// A full sentence with a way out.
    #[error("{0}")]
    Refused(String),
    #[error("{0}")]
    NotFound(String),
    /// The files changed again during every check.
    #[error("{0}")]
    KeepsChanging(String),
    /// A program that is needed isn't there.
    #[error("{0}")]
    Unavailable(String),
    #[error("Stopped after {0} minutes. Everything it had started has been stopped too.")]
    Timeout(u64),
    #[error("Cancelled.")]
    Cancelled,
    /// The checks ran and failed, so nothing was committed.
    #[error("{}", did_not_pass(.0))]
    DidNotPass(Box<RunResult>),
}

impl Error {
    /// The word that programs look at. The same ones as everywhere in Doma.
    pub fn code(&self) -> &'static str {
        match self {
            Error::Io { .. } | Error::Git { .. } => "failed",
            Error::NoGit(_) | Error::Unavailable(_) => "unavailable",
            Error::Busy(_) => "busy",
            Error::Refused(_) => "refused",
            Error::NotFound(_) => "not-found",
            Error::KeepsChanging(_) => "keeps-changing",
            Error::Timeout(_) => "timeout",
            Error::Cancelled => "cancelled",
            Error::DidNotPass(result) => match &result.failure {
                Some(failure) if failure.code == "build-failed" => "build-failed",
                _ => "not-true",
            },
        }
    }

    pub(crate) fn refused(message: impl Into<String>) -> Error {
        Error::Refused(message.into())
    }

    pub(crate) fn reading(path: impl AsRef<Path>) -> impl FnOnce(io::Error) -> Error {
        let what = format!("Can't read {}", path.as_ref().display());
        move |error| Error::Io { what, error }
    }

    pub(crate) fn writing(path: impl AsRef<Path>) -> impl FnOnce(io::Error) -> Error {
        let what = format!("Can't write {}", path.as_ref().display());
        move |error| Error::Io { what, error }
    }

    pub(crate) fn starting(program: impl AsRef<Path>) -> impl FnOnce(io::Error) -> Error {
        let what = format!("Can't start {}", program.as_ref().display());
        move |error| Error::Io { what, error }
    }
}

fn did_not_pass(result: &RunResult) -> String {
    let what = match &result.failure {
        Some(failure) => format!("{}: {}", failure.name, failure.message),
        None => "something failed".into(),
    };
    format!(
        "Nothing was committed, because the check {} didn't pass. {what}",
        result.run
    )
}

/// ` Did you mean "explorer.persistence"?`, or nothing if no name is close.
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
pub(crate) fn listed<S: AsRef<str>>(names: &[S]) -> String {
    match names {
        [] => "none".into(),
        [one] => one.as_ref().into(),
        [most @ .., last] => {
            let most: Vec<_> = most.iter().map(AsRef::as_ref).collect();
            format!("{} and {}", most.join(", "), last.as_ref())
        }
    }
}
