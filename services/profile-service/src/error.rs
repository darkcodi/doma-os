//! What can go wrong, as a code for programs and a sentence for the owner.

use doma_profile::{Problem, Problems};
use std::borrow::Cow;
use std::fmt;
use std::path::Path;

pub type Result<T, E = Failure> = std::result::Result<T, E>;

/// Travels over the bus as [`doma_bus::Error`], and in a [`Job`](doma_bus::types::Job) as its `error` and `code`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    /// Stable, for programs: `refused`, `needs-changes`, `kept-with-parent`…
    pub code: Cow<'static, str>,
    pub text: String,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

impl std::error::Error for Failure {}

impl Failure {
    pub fn new(code: impl Into<Cow<'static, str>>, text: impl Into<String>) -> Failure {
        Failure {
            code: code.into(),
            text: text.into(),
        }
    }

    pub fn refused(text: impl Into<String>) -> Failure {
        Failure::new("refused", text)
    }

    pub fn not_found(text: impl Into<String>) -> Failure {
        Failure::new("not-found", text)
    }

    pub fn denied(text: impl Into<String>) -> Failure {
        Failure::new("denied", text)
    }

    pub fn failed(text: impl Into<String>) -> Failure {
        Failure::new("failed", text)
    }

    /// A program that Doma needs isn't running.
    pub fn unavailable(text: impl Into<String>) -> Failure {
        Failure::new("unavailable", text)
    }

    /// The owner stopped it, so nobody has to be told.
    pub fn cancelled() -> Failure {
        Failure::new("cancelled", "Cancelled.")
    }

    pub fn is_cancelled(&self) -> bool {
        self.code == "cancelled"
    }

    pub fn no_profile() -> Failure {
        Failure::not_found("There is no profile on this computer yet.")
    }

    pub fn on_a_visit() -> Failure {
        Failure::new(
            "on-a-visit",
            "You are looking at an older version. Keep this version first, or return.",
        )
    }

    /// For `map_err`: says which file it was.
    pub fn io(path: impl AsRef<Path>) -> impl FnOnce(std::io::Error) -> Failure {
        let path = path.as_ref().display().to_string();
        move |error| Failure::failed(format!("{path}: {error}"))
    }

    /// The same for errors of system calls.
    pub fn os(path: impl AsRef<Path>) -> impl FnOnce(rustix::io::Errno) -> Failure {
        let say = Failure::io(path);
        move |error| say(error.into())
    }

    /// The nearest name that the bus has.
    fn on_the_bus(&self) -> &str {
        match &*self.code {
            "not-found" | "no-folder" | "no-repository" | "missing-entry" => "not-found",
            "denied" | "not-allowed" => "denied",
            "busy" | "keeps-changing" => "busy",
            "timeout" => "timeout",
            "needs-answer" => "needs-answer",
            "needs-changes" => "needs-changes",
            "changed" | "changed-by-hand" => "changed",
            "invalid-profile" | "profile-has-problems" => "invalid-profile",
            "newer-schema" => "newer-schema",
            "build-failed" => "build-failed",
            "unavailable" | "not-reachable" => "unavailable",
            "failed" | "cannot-write" | "edit-failed" => "failed",
            "cancelled" => "cancelled",
            // Everything else is a wish that can't be granted, and the sentence says why.
            _ => "refused",
        }
    }
}

impl From<Failure> for doma_bus::Error {
    fn from(failure: Failure) -> doma_bus::Error {
        use doma_bus::Error;
        let make: fn(String) -> Error = match failure.on_the_bus() {
            "not-found" => Error::NotFound,
            "denied" => Error::Denied,
            "busy" => Error::Busy,
            "timeout" => Error::Timeout,
            "needs-answer" => Error::NeedsAnswer,
            "needs-changes" => Error::NeedsChanges,
            "changed" => Error::Changed,
            "invalid-profile" => Error::InvalidProfile,
            "newer-schema" => Error::NewerSchema,
            "build-failed" => Error::BuildFailed,
            "unavailable" => Error::Unavailable,
            "failed" => Error::Failed,
            "cancelled" => Error::Cancelled,
            _ => Error::Refused,
        };
        make(failure.text)
    }
}

/// Why another program of Doma said no. Its sentence is for the owner as well.
impl From<doma_bus::Error> for Failure {
    fn from(error: doma_bus::Error) -> Failure {
        use doma_bus::Error;
        let (code, text) = match error {
            Error::Bus(error) => return error.into(),
            Error::NotFound(text) => ("not-found", text),
            Error::Refused(text) => ("refused", text),
            Error::Denied(text) => ("denied", text),
            Error::Busy(text) => ("busy", text),
            Error::Timeout(text) => ("timeout", text),
            Error::NeedsAnswer(text) => ("needs-answer", text),
            Error::NeedsChanges(text) => ("needs-changes", text),
            Error::Changed(text) => ("changed", text),
            Error::InvalidProfile(text) => ("invalid-profile", text),
            Error::NewerSchema(text) => ("newer-schema", text),
            Error::BuildFailed(text) => ("build-failed", text),
            Error::Unavailable(text) => ("unavailable", text),
            Error::Failed(text) => ("failed", text),
            Error::Cancelled(text) => ("cancelled", text),
        };
        Failure::new(code, text)
    }
}

impl From<zbus::Error> for Failure {
    fn from(error: zbus::Error) -> Failure {
        // The other program's own words, if it is one of Doma's.
        if let zbus::Error::MethodError(name, text, _) = &error {
            let text = text.clone().unwrap_or_default();
            if let Some(code) = name.as_str().strip_prefix("os.doma.Error.") {
                return Failure::new(kebab(code), text);
            }
            let gone = ["ServiceUnknown", "NameHasNoOwner", "NoReply", "Spawn"];
            if gone.iter().any(|part| name.as_str().contains(part)) {
                return Failure::unavailable(format!(
                    "A part of Doma that this needs isn't running: {text}"
                ));
            }
        }
        Failure::failed(format!("The message bus: {error}"))
    }
}

/// `NeedsChanges` is `needs-changes`.
fn kebab(name: &str) -> String {
    let mut code = String::new();
    for letter in name.chars() {
        if letter.is_ascii_uppercase() && !code.is_empty() {
            code.push('-');
        }
        code.push(letter.to_ascii_lowercase());
    }
    code
}

/// A wish that the profile's rules refuse. If it names a file, something is wrong in there.
impl From<Problem> for Failure {
    fn from(problem: Problem) -> Failure {
        let keeps = [
            "newer-schema",
            "keeps-changing",
            "changed-by-hand",
            "cannot-write",
            "edit-failed",
        ];
        if problem.file.is_some() && !keeps.contains(&&*problem.code) {
            return Problems(vec![problem]).into();
        }
        Failure::new(problem.code.clone(), problem.to_string())
    }
}

impl From<Problems> for Failure {
    fn from(problems: Problems) -> Failure {
        if let Some(newer) = problems.0.iter().find(|p| p.code == "newer-schema") {
            return Failure::new("newer-schema", newer.to_string());
        }
        // A wish that was refused, such as creating a profile where there is one.
        if let [only] = problems.0.as_slice()
            && only.file.is_none()
        {
            return Failure::new(only.code.clone(), only.to_string());
        }
        Failure::new("profile-has-problems", problems.to_string())
    }
}

impl From<doma_history::Error> for Failure {
    fn from(error: doma_history::Error) -> Failure {
        use doma_history::Error;
        let code = match &error {
            Error::Visiting => "on-a-visit",
            Error::Cancelled => return Failure::cancelled(),
            Error::NoRemote => "no-repository",
            Error::NotLetIn { .. } => "not-allowed",
            Error::Unreachable { .. } => "not-reachable",
            _ => error.code(),
        };
        Failure::new(code, error.to_string())
    }
}

impl From<doma_snapshot::Error> for Failure {
    fn from(error: doma_snapshot::Error) -> Failure {
        use doma_snapshot::Error;
        match error {
            Error::Profile(problems) => problems.into(),
            Error::ChooseComputer(_) => Failure::new("choose-computer", error.to_string()),
            Error::Source(text) => Failure::refused(text),
            Error::Io { .. } => Failure::failed(error.to_string()),
        }
    }
}

impl From<doma_activation_helper::error::Error> for Failure {
    fn from(error: doma_activation_helper::error::Error) -> Failure {
        doma_bus::Error::from(error).into()
    }
}

impl From<serde_json::Error> for Failure {
    fn from(error: serde_json::Error) -> Failure {
        Failure::refused(format!("This request can't be read: {error}."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finer_code_travels_as_the_nearest_one() {
        for (code, name) in [
            ("kept-with-parent", "Refused"),
            ("on-a-visit", "Refused"),
            ("no-folder", "NotFound"),
            ("profile-has-problems", "InvalidProfile"),
            ("keeps-changing", "Busy"),
            ("needs-changes", "NeedsChanges"),
            ("cannot-write", "Failed"),
            ("not-reachable", "Unavailable"),
        ] {
            let error = doma_bus::Error::from(Failure::new(code, "Because."));
            let shown = format!("{error:?}");
            assert!(shown.starts_with(name), "{code}: {shown}");
        }
    }

    #[test]
    fn what_another_program_says_keeps_its_code() {
        let there = doma_bus::Error::NeedsChanges("Get them first.".into());
        assert_eq!(
            Failure::from(there),
            Failure::new("needs-changes", "Get them first.")
        );
        assert_eq!(kebab("InvalidProfile"), "invalid-profile");
    }
}
