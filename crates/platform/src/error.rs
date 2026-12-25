//! What can go wrong, in sentences for the owner.

/// Why a request to the system didn't work. The text is a sentence for the owner.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// The service behind it isn't running, or this computer doesn't have one.
    #[error("{0}")]
    Unavailable(String),
    /// This account may not do it.
    #[error("{0}")]
    Denied(String),
    /// No answer in time. The request may still have worked, and the state shows whether it did.
    #[error("{0}")]
    Timeout(String),
    /// The device, network or drive isn't there any more.
    #[error("{0}")]
    NotFound(String),
    /// The password is missing or wrong. Ask for it and try again.
    #[error("{0}")]
    WrongPassword(String),
    /// Something else is using it, or is in the way.
    #[error("{0}")]
    Busy(String),
    /// It can't be done like this, whoever asks.
    #[error("{0}")]
    Refused(String),
    /// Anything else. The text has what the service said.
    #[error("{0}")]
    Failed(String),
}

/// The result of a request to the system.
pub type Result<T> = std::result::Result<T, Error>;
