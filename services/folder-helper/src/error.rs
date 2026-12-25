//! Errors as sentences for the owner, with the code that travels over the bus.

use rustix::io::Errno;
use std::fmt;

/// What the helper's functions return.
pub type Result<T> = std::result::Result<T, Error>;

/// The kinds of errors other programs can tell apart. Each has the name of one in [`doma_bus::Error`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    /// The helper won't do it.
    Refused,
    /// The caller may not do this.
    Denied,
    /// Something else is going on with this folder.
    Busy,
    /// No such folder, file or rule.
    NotFound,
    /// It should have worked.
    Failed,
}

/// A code for programs and a sentence for people.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub code: Code,
    pub message: String,
}

impl Error {
    pub fn refused(message: impl Into<String>) -> Self {
        Self::new(Code::Refused, message)
    }
    pub fn denied(message: impl Into<String>) -> Self {
        Self::new(Code::Denied, message)
    }
    pub fn busy(message: impl Into<String>) -> Self {
        Self::new(Code::Busy, message)
    }
    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(Code::NotFound, message)
    }
    pub fn failed(message: impl Into<String>) -> Self {
        Self::new(Code::Failed, message)
    }
    fn new(code: Code, message: impl Into<String>) -> Self {
        Error {
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

impl From<Error> for doma_bus::Error {
    fn from(e: Error) -> Self {
        match e.code {
            Code::Refused => doma_bus::Error::Refused(e.message),
            Code::Denied => doma_bus::Error::Denied(e.message),
            Code::Busy => doma_bus::Error::Busy(e.message),
            Code::NotFound => doma_bus::Error::NotFound(e.message),
            Code::Failed => doma_bus::Error::Failed(e.message),
        }
    }
}

/// Turns the system's error into a sentence that starts with what went wrong.
pub trait Say<T> {
    /// `what` is a sentence without its end: `~/Sample can't be copied`.
    fn or_say(self, what: impl FnOnce() -> String) -> Result<T>;
}

impl<T> Say<T> for rustix::io::Result<T> {
    fn or_say(self, what: impl FnOnce() -> String) -> Result<T> {
        self.map_err(|e| Error::failed(format!("{}: {}.", what(), reason(e))))
    }
}

/// The system's reason in plain words, with a fix where there is one.
pub fn reason(e: Errno) -> String {
    match e {
        Errno::NOSPC | Errno::DQUOT => {
            "the disk is full. Free some space and try again".to_string()
        }
        Errno::IO => "the disk reports an error, so it may be failing".to_string(),
        Errno::ROFS => "the disk is read-only".to_string(),
        Errno::MFILE | Errno::NFILE => "too many files are open. Try again".to_string(),
        Errno::ACCESS | Errno::PERM => "the system doesn't allow it".to_string(),
        Errno::XDEV => "it is on another drive".to_string(),
        Errno::LOOP => "a symbolic link is in the way".to_string(),
        Errno::NAMETOOLONG => "a name is too long".to_string(),
        // "No such file or directory (os error 2)" without the number.
        e => {
            let text = std::io::Error::from(e).to_string();
            let text = text.split(" (os error").next().unwrap_or_default();
            let mut letters = text.chars();
            match letters.next() {
                Some(first) => first.to_lowercase().chain(letters).collect(),
                None => format!("error {}", e.raw_os_error()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_disk_comes_with_a_fix() {
        let e = Err::<(), _>(Errno::NOSPC)
            .or_say(|| "~/Sample can't be copied".into())
            .unwrap_err();
        assert_eq!(e.code, Code::Failed);
        assert_eq!(
            e.message,
            "~/Sample can't be copied: the disk is full. Free some space and try again."
        );
    }

    #[test]
    fn other_errors_read_like_a_sentence() {
        assert_eq!(reason(Errno::NOENT), "no such file or directory");
    }
}
