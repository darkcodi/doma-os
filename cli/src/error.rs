//! One set of codes everywhere: in JSON, on the bus and as the exit code of `doma`.

use doma_profile::{Problem, Problems};
use serde::Serialize;
use serde_json::{Value, json};
use std::path::Path;

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Why a command didn't do what it was asked to.
#[derive(Debug)]
pub struct Error {
    /// Such as `not-found`. Decides the exit code.
    pub code: String,
    /// Full sentences for the person at the terminal.
    pub message: String,
    /// What else a program would want to know, beside `error` in the JSON.
    pub more: Vec<(&'static str, Value)>,
    /// The profile itself has problems. Their codes are too many for a list.
    in_profile: bool,
}

impl Error {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Error {
        Error {
            code: code.into(),
            message: message.into(),
            more: Vec::new(),
            in_profile: false,
        }
    }

    pub fn refused(message: impl Into<String>) -> Error {
        Error::new("refused", message)
    }

    pub fn not_found(message: impl Into<String>) -> Error {
        Error::new("not-found", message)
    }

    pub fn failed(message: impl Into<String>) -> Error {
        Error::new("failed", message)
    }

    pub fn reading(path: &Path) -> impl FnOnce(std::io::Error) -> Error {
        let path = path.display().to_string();
        move |e| Error::new(io_code(&e), format!("{path} can't be read: {e}."))
    }

    pub fn writing(path: &Path) -> impl FnOnce(std::io::Error) -> Error {
        let path = path.display().to_string();
        move |e| Error::new("cannot-write", format!("{path} can't be written: {e}."))
    }

    pub fn with(mut self, name: &'static str, value: &impl Serialize) -> Error {
        self.more
            .push((name, serde_json::to_value(value).unwrap_or_default()));
        self
    }

    /// What the command prints with `--json`.
    pub fn json(&self) -> Value {
        let mut whole = json!({"error": {"code": self.code, "message": self.message}});
        for (name, value) in &self.more {
            whole[*name] = value.clone();
        }
        whole
    }

    /// The table in the contracts, "Errors". 2 is for a command that makes no sense, and clap answers that.
    pub fn exit_code(&self) -> u8 {
        match self.code.as_str() {
            "not-true" | "crashed" | "not-equal" => 1,
            "refused" | "ambiguous" | "stale" | "covered" | "disabled" | "denied"
            | "unsupported" | "busy" | "not-allowed" | "folder-is-link" | "not-a-folder"
            | "kept-with-parent" | "always-kept" => 3,
            "not-found" | "no-folder" | "no-repository" => 4,
            "timeout" => 5,
            "needs-answer" | "needs-changes" | "changed" | "changed-by-hand" | "on-a-visit"
            | "choose-computer" | "keeps-changing" => 6,
            "profile-has-problems" | "invalid-profile" | "newer-schema" => 7,
            "build-failed" => 8,
            "unavailable" | "not-reachable" => 9,
            "cannot-write" | "edit-failed" | "failed" => 10,
            _ if self.in_profile => 7,
            _ => 10,
        }
    }
}

fn io_code(error: &std::io::Error) -> &'static str {
    match error.kind() {
        std::io::ErrorKind::NotFound => "not-found",
        _ => "failed",
    }
}

impl From<Problem> for Error {
    fn from(problem: Problem) -> Error {
        Error {
            message: problem.to_string(),
            code: problem.code,
            more: Vec::new(),
            in_profile: true,
        }
    }
}

impl From<Problems> for Error {
    fn from(problems: Problems) -> Error {
        if let [only] = problems.0.as_slice() {
            // A profile that a newer Doma made, or a computer that isn't in it, says more than "has problems".
            if ["newer-schema", "unknown-computer"].contains(&only.code.as_str()) {
                return only.clone().into();
            }
        }
        let error = Error::new("profile-has-problems", problems.to_string());
        error.with("problems", &problems.0)
    }
}

impl From<doma_history::Error> for Error {
    fn from(error: doma_history::Error) -> Error {
        use doma_history::Error as E;
        let code = match &error {
            E::Visiting => "on-a-visit",
            E::KeepsChanging(_) => "keeps-changing",
            E::NoRemote => "no-repository",
            E::Unreachable { .. } => "not-reachable",
            E::NotLetIn { .. } => "not-allowed",
            other => other.code(),
        };
        Error::new(code, error.to_string())
    }
}

/// `os.doma.Error.NeedsChanges` is `needs-changes`.
pub fn from_bus(error: &zbus::Error) -> Error {
    match error {
        zbus::Error::MethodError(name, text, _) => {
            let text = text.clone().unwrap_or_default();
            match name.as_str().strip_prefix("os.doma.Error.") {
                Some(code) => Error::new(kebab(code), text),
                None => Error::failed(format!("Doma's profile service failed: {text}")),
            }
        }
        zbus::Error::FDO(error) => match &**error {
            zbus::fdo::Error::ServiceUnknown(_)
            | zbus::fdo::Error::NameHasNoOwner(_)
            | zbus::fdo::Error::NoReply(_)
            | zbus::fdo::Error::Disconnected(_) => Error::new(
                "unavailable",
                "Doma's profile service doesn't answer. Sign out and in again, or look at its log with \"journalctl --user\".",
            ),
            zbus::fdo::Error::UnknownMethod(_) => Error::new(
                "unavailable",
                "Doma's profile service is older than this command. Sign out and in again.",
            ),
            other => Error::failed(format!("Doma's profile service failed: {other}")),
        },
        zbus::Error::InputOutput(_) => Error::new(
            "unavailable",
            "The connection to Doma's profile service is gone.",
        ),
        other => Error::failed(format!("Doma's profile service can't be used: {other}")),
    }
}

fn kebab(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_uppercase() && !out.is_empty() {
            out.push('-');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_on_the_bus_are_the_same_words() {
        assert_eq!(kebab("NotFound"), "not-found");
        assert_eq!(kebab("Failed"), "failed");
        assert_eq!(kebab("InvalidProfile"), "invalid-profile");
    }

    #[test]
    fn exit_codes_follow_the_table() {
        for (code, exit) in [
            ("not-true", 1),
            ("ambiguous", 3),
            ("no-folder", 4),
            ("timeout", 5),
            ("needs-changes", 6),
            ("newer-schema", 7),
            ("build-failed", 8),
            ("unavailable", 9),
            ("failed", 10),
            ("something-new", 10),
        ] {
            assert_eq!(Error::new(code, "").exit_code(), exit, "{code}");
        }
        let problem = |code: &str| {
            Error::from(Problem {
                code: code.into(),
                file: None,
                line: None,
                message: String::new(),
            })
        };
        assert_eq!(problem("unknown-key").exit_code(), 7);
        assert_eq!(problem("folder-is-link").exit_code(), 3);
    }
}
