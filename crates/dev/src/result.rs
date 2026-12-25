//! What a run says about itself, as JSON for people's tools and for agents.

use serde::{Deserialize, Serialize};

/// The result of one check. The same shape as `doma test` prints, with a few more fields.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct RunResult {
    /// `run-20261224T140500Z-3f2a`
    pub run: String,
    /// Of the profile, if a case used one.
    pub snapshot: Option<String>,
    /// Identifies the programs that ran.
    pub build: Option<String>,
    /// The Git tree that was tested.
    pub tree: Option<String>,
    /// The commit it would be committed on top of.
    pub base: Option<String>,
    pub passed: bool,
    pub cases: Vec<CaseResult>,
    pub tests: Tests,
    /// The first failure to look at.
    pub failure: Option<Failure>,
    /// Changed files that this run doesn't contain, because nobody selected them.
    pub left_out: Vec<String>,
    /// Which tests ran and why, one sentence each.
    pub why: Vec<String>,
    /// Earlier runs of exactly the same thing that failed. It may be a test that fails now and then.
    pub failed_before: Vec<String>,
    /// Nothing ran, because this run had tested exactly the same before.
    pub reused: bool,
    pub ms: Times,
    /// Nothing had been built here before, so the times say little about everyday work.
    pub cold: bool,
    pub screen: Option<String>,
    /// Everything to run a failure again elsewhere. Private until somebody has looked through it.
    pub bundle: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Tests {
    pub passed: u64,
    pub failed: Vec<Failure>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct CaseResult {
    pub case: String,
    pub passed: bool,
    pub ms: u64,
    pub failure: Option<Failure>,
    /// What the case left behind when it failed: input events, controls, pictures and logs. `doma replay` runs it again
    /// with programs that are there already.
    pub bundle: Option<String>,
}

/// Something to act on: where it is, what was expected and how to run it again.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Failure {
    /// The test or case, such as `doma-profile::doma_profile$folders::inherited`.
    pub name: String,
    /// `crates/profile/src/folders.rs:120:9`, or the line of a case.
    pub at: Option<String>,
    pub step: Option<usize>,
    /// `not-true`, `build-failed`, `timeout`, `crashed`, or the code of a failed step.
    pub code: String,
    pub message: String,
    /// The control's own source, if the case knows it.
    pub source: Option<String>,
    pub expected: Option<String>,
    pub actual: Option<String>,
    pub picture: Option<String>,
    /// It failed before this task changed anything, too.
    pub known: bool,
    /// The command that runs it again.
    pub replay: Option<String>,
}

/// Where the time went.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Times {
    /// Freezing the files and picking the tests.
    pub prepare: u64,
    pub build: u64,
    pub test: u64,
    pub cases: u64,
    pub total: u64,
    /// How long compilers waited for room on this computer, all of them added up.
    pub queue: u64,
}

impl Failure {
    /// Two runs failed in the same way. Times, process numbers and pictures may differ.
    pub(crate) fn same_as(&self, other: &Failure) -> bool {
        let key = |f: &Failure| {
            (
                f.name.clone(),
                f.at.clone(),
                f.step,
                f.code.clone(),
                f.message.clone(),
                f.expected.clone(),
                f.actual.clone(),
            )
        };
        key(self) == key(other)
    }
}

impl RunResult {
    pub(crate) fn all_failures(&mut self) -> impl Iterator<Item = &mut Failure> {
        let cases = self
            .cases
            .iter_mut()
            .filter_map(|case| case.failure.as_mut());
        (self.tests.failed.iter_mut())
            .chain(cases)
            .chain(self.failure.as_mut())
    }

    /// Every failure, the tests first.
    pub fn failures(&self) -> impl Iterator<Item = &Failure> {
        self.tests
            .failed
            .iter()
            .chain(self.cases.iter().filter_map(|case| case.failure.as_ref()))
    }
}

/// What a panicking test printed.
pub(crate) fn from_panic(name: &str, output: &str) -> Failure {
    let mut failure = Failure {
        name: name.into(),
        code: "not-true".into(),
        ..Failure::default()
    };
    let mut lines = output
        .lines()
        .skip_while(|line| !line.contains("panicked at "));
    let Some(first) = lines.next() else {
        failure.code = "crashed".into();
        let last = output.lines().rev().find(|line| !line.trim().is_empty());
        failure.message = last.unwrap_or("It ended without saying why.").trim().into();
        return failure;
    };
    failure.at = first
        .split_once("panicked at ")
        .map(|(_, at)| at.trim_end_matches(':').into());
    let mut message = Vec::new();
    for line in lines
        .take_while(|line| !line.starts_with("note: ") && !line.starts_with("stack backtrace:"))
    {
        // The usual order is what came out, then what should have.
        if let Some(actual) = line.strip_prefix("  left: ") {
            failure.actual = Some(actual.into());
        } else if let Some(expected) = line.strip_prefix(" right: ") {
            failure.expected = Some(expected.into());
        } else if !line.trim().is_empty() {
            message.push(line.trim_end());
        }
    }
    failure.message = match message.is_empty() {
        true => "It panicked without a message.".into(),
        false => message.join("\n"),
    };
    failure
}

/// The first error of a compiler, with its place.
pub(crate) fn from_compiler(name: &str, output: &str) -> Failure {
    let mut lines = output.lines().skip_while(|line| !line.starts_with("error"));
    let message = lines
        .next()
        .unwrap_or("It didn't build, and nothing says why.");
    let at = lines
        .take_while(|line| !line.starts_with("error") && !line.starts_with("warning"))
        .find_map(|line| line.trim_start().strip_prefix("--> "));
    Failure {
        name: name.into(),
        at: at.map(Into::into),
        code: "build-failed".into(),
        message: message.trim_start_matches("error: ").into(),
        ..Failure::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_says_where_and_what() {
        let output = "hello\n\nthread 'tests::bad' (675) panicked at src/lib.rs:5:41:\nassertion `left == right` failed: numbers\n  left: 1\n right: 2\nnote: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\n";
        let failure = from_panic("p::p$tests::bad", output);
        assert_eq!(failure.at.as_deref(), Some("src/lib.rs:5:41"));
        assert_eq!(failure.message, "assertion `left == right` failed: numbers");
        assert_eq!(failure.actual.as_deref(), Some("1"));
        assert_eq!(failure.expected.as_deref(), Some("2"));
        assert_eq!(failure.code, "not-true");
    }

    #[test]
    fn a_crash_has_no_place() {
        let failure = from_panic(
            "x",
            "starting\nprocess didn't exit successfully (signal: 11, SIGSEGV)\n\n",
        );
        assert_eq!((failure.code.as_str(), failure.at), ("crashed", None));
        assert!(failure.message.contains("SIGSEGV"));
        assert!(!from_panic("x", "").message.is_empty());
    }

    #[test]
    fn a_compiler_error_has_a_place() {
        let output = "   Compiling p v0.1.0\nwarning: unused\n --> src/a.rs:1:1\nerror[E0308]: mismatched types\n --> crates/p/src/lib.rs:7:6\n  |\nerror: could not compile `p`\n";
        let failure = from_compiler("p", output);
        assert_eq!(failure.at.as_deref(), Some("crates/p/src/lib.rs:7:6"));
        assert_eq!(failure.message, "error[E0308]: mismatched types");
    }
}
