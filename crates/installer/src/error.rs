//! What can go wrong, in sentences for the owner.

use std::path::Path;

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Why something didn't work: one sentence, and what to do about it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}{}{fix}", if fix.is_empty() { "" } else { " " })]
pub struct Error {
    pub kind: Kind,
    /// What happened.
    pub message: String,
    /// What to do about it. May be empty.
    pub fix: String,
    /// The last lines of a program that failed, for **Show details**. May be empty.
    pub details: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Other,
    /// No connection, or it broke.
    Network,
    /// The Git host doesn't know this computer's key yet.
    UnknownKey,
    /// That isn't the passphrase or the recovery key.
    WrongSecret,
    /// What was asked about isn't there any more, such as a drive that was pulled out.
    Gone,
    /// Another program is using it.
    Busy,
    /// Something comes first, such as a step that hasn't been done yet.
    Refused,
    Cancelled,
}

impl Error {
    pub fn new(kind: Kind, message: impl Into<String>, fix: impl Into<String>) -> Error {
        Error {
            kind,
            message: message.into(),
            fix: fix.into(),
            details: String::new(),
        }
    }

    pub(crate) fn other(message: impl Into<String>) -> Error {
        Error::new(Kind::Other, message, "")
    }

    pub(crate) fn refused(message: impl Into<String>, fix: impl Into<String>) -> Error {
        Error::new(Kind::Refused, message, fix)
    }

    pub(crate) fn cancelled() -> Error {
        Error::new(Kind::Cancelled, "Canceled.", "")
    }

    pub(crate) fn with_details(mut self, details: impl Into<String>) -> Error {
        self.details = details.into();
        self
    }

    pub(crate) fn with_fix(mut self, fix: impl Into<String>) -> Error {
        self.fix = fix.into();
        self
    }

    pub fn is_cancelled(&self) -> bool {
        self.kind == Kind::Cancelled
    }
}

/// For `map_err`: says which file it was.
pub(crate) fn at<E: Into<std::io::Error>>(path: impl AsRef<Path>) -> impl FnOnce(E) -> Error {
    let path = path.as_ref().display().to_string();
    move |error| {
        let error: std::io::Error = error.into();
        match error.kind() {
            std::io::ErrorKind::StorageFull => {
                Error::other(format!("There is no space left for {path}."))
            }
            _ => Error::other(format!("{path}: {error}")),
        }
    }
}

impl From<doma_profile::Problems> for Error {
    fn from(problems: doma_profile::Problems) -> Error {
        Error::other(format!("This profile can't be used:\n{problems}"))
    }
}

impl From<doma_profile::Problem> for Error {
    fn from(problem: doma_profile::Problem) -> Error {
        doma_profile::Problems::from(problem).into()
    }
}

impl From<doma_snapshot::Error> for Error {
    fn from(error: doma_snapshot::Error) -> Error {
        Error::other(error.to_string())
    }
}

impl From<doma_snapshot::bundle::Error> for Error {
    fn from(error: doma_snapshot::bundle::Error) -> Error {
        use doma_snapshot::bundle::Error as E;
        let kind = match &error {
            E::WrongPassphrase | E::PassphraseNeeded => Kind::WrongSecret,
            E::Cancelled => return Error::cancelled(),
            _ => Kind::Other,
        };
        Error::new(kind, error.to_string(), "")
    }
}

impl From<doma_history::Error> for Error {
    fn from(error: doma_history::Error) -> Error {
        use doma_history::Error as E;
        match &error {
            E::Cancelled => Error::cancelled(),
            // The words of that crate send people to Control Panel, which isn't there yet during an installation.
            E::NotLetIn { host } => Error::new(
                Kind::UnknownKey,
                format!("{host} didn't let Doma in."),
                "Add the key shown here to your account there, and try again.",
            ),
            E::Unreachable { host } => Error::new(
                Kind::Network,
                format!("{host} can't be reached."),
                "Check your network connection.",
            ),
            E::NoRepository(address) => Error::new(
                Kind::UnknownKey,
                format!(
                    "There is no repository at {address}, or this computer's key may not open it."
                ),
                "Check the address, and add the key shown here to your account there.",
            ),
            _ => Error::other(error.to_string()),
        }
    }
}

impl From<doma_secrets::Error> for Error {
    fn from(error: doma_secrets::Error) -> Error {
        use doma_secrets::Error as E;
        let kind = match &error {
            E::WrongRecoveryKey | E::MistypedRecoveryKey(_) => Kind::WrongSecret,
            _ => Kind::Other,
        };
        Error::new(kind, error.to_string(), "")
    }
}

impl From<doma_activation_helper::error::Error> for Error {
    fn from(error: doma_activation_helper::error::Error) -> Error {
        Error::other(error.text)
    }
}
