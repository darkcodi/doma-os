//! Runs cases on screens of their own and reports the first failure someone can act on (docs/TESTING.md, "When a test
//! fails").

use crate::case::{Case, Check, RunsOn, Step, What};
use crate::client::Client;
use crate::compare::{LAST_PICTURE, LAST_PROFILE, LAST_TREE};
use crate::error::{Error, Result};
use crate::files::{copy_folder, hash_file, random_id, wait_until};
use crate::fixture::{Fixture, below_home};
use crate::matching::expectation;
use crate::picture::{Against, Picture, Tolerance, against_reference};
use crate::places::{self, Place};
use crate::profile::changed_name;
use crate::programs::last_lines;
use crate::protocol::{Action, Display, Failure, Node, Outcome};
use crate::sandbox::SandboxMode;
use crate::screen::{Code, Refusal};
use crate::screens::{Compositor, Create, LiveScreen, Screens};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How many milliseconds a window has, before a case measures anything, to hear of what happened earlier.
const ARRIVES: u64 = 200;

/// Everything a run needs to know besides its cases.
#[derive(Debug, Clone)]
pub struct Runner {
    pub screens: Screens,
    /// `tests/fixtures`
    pub fixtures: PathBuf,
    /// `tests/pictures`, the approved ones.
    pub pictures: PathBuf,
    /// Where runs are kept, each in a folder with its ID. `~/.local/state/doma/runs`
    pub runs: PathBuf,
    pub compositor: Compositor,
    /// Folders with the programs under test.
    pub programs: Vec<PathBuf>,
    /// Identifies them.
    pub build: Option<String>,
    /// What is being tested, for the result and the replay bundle.
    pub snapshot: Option<Frozen>,
    /// Edits to Doma's source that aren't committed, for the replay bundle.
    pub source: Option<PathBuf>,
    /// Empty: the display each fixture is made for.
    pub displays: Vec<Display>,
    pub sandbox: SandboxMode,
    pub network: bool,
    pub environment: BTreeMap<String, String>,
    /// How often a case that fails is tried again. The first failure stays on record.
    pub retries: u32,
    pub keep: Keep,
}

/// A snapshot from `doma-snapshot`: its ID, and the folder with everything in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Frozen {
    pub id: String,
    pub folder: PathBuf,
}

/// Which screens stay open for a look, until someone destroys them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Keep {
    #[default]
    None,
    Failed,
    All,
}

/// What `doma test` prints.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct RunResult {
    pub run: String,
    pub snapshot: Option<String>,
    pub build: Option<String>,
    /// The Git tree that was tested, for `doma dev commit`.
    #[serde(default)]
    pub tree: Option<String>,
    pub passed: bool,
    pub cases: Vec<CaseResult>,
    /// Edits that weren't tested.
    #[serde(default)]
    pub left_out: Vec<String>,
    /// Why these cases were chosen.
    #[serde(default)]
    pub why: Vec<String>,
    /// The last screen that is still open.
    pub screen: Option<String>,
    /// The replay bundle of the first case that failed.
    pub bundle: Option<PathBuf>,
}

/// How one case went.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct CaseResult {
    pub case: String,
    pub passed: bool,
    pub ms: u64,
    /// How often it ran.
    pub attempts: u32,
    /// The first one that someone can act on. It is there even if a later attempt passed.
    pub failure: Option<CaseFailure>,
    /// The others at the end of the case.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub more: Vec<CaseFailure>,
    /// What the case ended with: pictures, controls, profile and logs.
    pub folder: PathBuf,
    pub screen: Option<String>,
    pub bundle: Option<PathBuf>,
}

/// One failure, with everything needed to look into it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct CaseFailure {
    /// `tests/cases/explorer/persistence.toml:18`
    pub at: String,
    /// Counted from 0, the steps first and then what is expected.
    pub step: usize,
    #[serde(rename = "do")]
    pub action: String,
    pub code: String,
    pub message: String,
    /// Where the control is made, in development builds: `apps/explorer/src/view.rs:120`.
    pub source: Option<String>,
    pub expected: Option<String>,
    pub actual: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub near: Vec<Node>,
    pub picture: Option<String>,
    /// The command that runs it again.
    pub replay: Option<String>,
}

impl CaseFailure {
    /// Whether this is the same failure, on another computer and in other words perhaps.
    pub fn same_as(&self, other: &CaseFailure) -> bool {
        (
            self.step,
            &self.action,
            &self.code,
            &self.expected,
            &self.actual,
        ) == (
            other.step,
            &other.action,
            &other.code,
            &other.expected,
            &other.actual,
        )
    }
}

/// Does what a screen can't: restarting a part of the desktop, or everything about a whole computer.
pub trait Outside {
    /// Does it and returns once it is done.
    fn act(&mut self, screen: &LiveScreen, what: &Check) -> std::result::Result<(), Refusal>;
}

/// Refuses all of it.
pub struct Nothing;

impl Outside for Nothing {
    fn act(&mut self, _: &LiveScreen, what: &Check) -> std::result::Result<(), Refusal> {
        Err(Refusal::unsupported(format!(
            "\"{}\" can't be done on a virtual screen in this build.",
            what.name()
        )))
    }
}

/// `run-20261224T140500Z-3f2a`
fn run_id() -> Result<String> {
    let random = random_id().map_err(|e| Error::io("Can't get a random number", e))?;
    let now = jiff::Timestamp::now().strftime("%Y%m%dT%H%M%SZ");
    Ok(format!("run-{now}-{}", &random[..4]))
}

/// Identifies programs by their content, whatever folder they are in.
pub fn build_id(programs: &[PathBuf]) -> Result<String> {
    let mut hash = Sha256::new();
    let mut sorted: Vec<_> = programs
        .iter()
        .map(|path| (path.file_name().unwrap_or_default().to_owned(), path))
        .collect();
    sorted.sort();
    for (name, path) in sorted {
        let (_, content) = hash_file(path).map_err(Error::reading(path))?;
        hash.update(name.as_encoded_bytes());
        hash.update([0]);
        hash.update(content);
    }
    Ok(hex::encode(&hash.finalize()[..8]))
}

impl Runner {
    /// [`Runner::run_with`] without anything from outside of the screen.
    pub fn run(&self, cases: &[Case]) -> Result<RunResult> {
        self.run_with(cases, &mut Nothing)
    }

    /// Runs the cases one after the other, each on a new screen. An error means that nothing could be tested: a missing
    /// fixture, or a screen that doesn't start. Everything a case finds out is in the result.
    pub fn run_with(&self, cases: &[Case], outside: &mut dyn Outside) -> Result<RunResult> {
        if cases.is_empty() {
            return Err(Error::refused("There is no case to run."));
        }
        let mut prepared = Vec::new();
        for case in cases {
            if !case.runs.contains(&RunsOn::Screen) {
                return Err(Error::refused(format!(
                    "The case {} runs only in a VM.",
                    case.name
                )));
            }
            let fixture = Fixture::named(&self.fixtures, &case.fixture)
                .map_err(|e| Error::refused(format!("{}: {e}", case.file.display())))?;
            prepared.push((case, fixture));
        }
        self.run_all(&prepared, outside)
    }

    /// Runs a case with a fixture that isn't in `fixtures`.
    pub(crate) fn run_prepared(
        &self,
        case: &Case,
        fixture: &Fixture,
        outside: &mut dyn Outside,
    ) -> Result<RunResult> {
        self.run_all(&[(case, fixture.clone())], outside)
    }

    fn run_all(&self, cases: &[(&Case, Fixture)], outside: &mut dyn Outside) -> Result<RunResult> {
        let run = run_id()?;
        let folder = self.runs.join(&run);
        // Runs hold logs and pictures. They are private until someone shares them.
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&folder)
            .map_err(Error::writing(&folder))?;
        let mut results = Vec::new();
        for (case, fixture) in cases {
            results.push(self.run_case(&run, &folder, case, fixture, outside)?);
        }
        let result = RunResult {
            passed: results.iter().all(|r| r.passed),
            snapshot: self.snapshot.as_ref().map(|s| s.id.clone()),
            build: self.build.clone(),
            tree: None,
            left_out: Vec::new(),
            why: Vec::new(),
            screen: results.iter().rev().find_map(|r| r.screen.clone()),
            bundle: results.iter().find_map(|r| r.bundle.clone()),
            cases: results,
            run,
        };
        write_json(&folder.join("result.json"), &result)?;
        Ok(result)
    }

    fn run_case(
        &self,
        run: &str,
        runs: &Path,
        case: &Case,
        fixture: &Fixture,
        outside: &mut dyn Outside,
    ) -> Result<CaseResult> {
        let began = Instant::now();
        let mut first: Option<CaseResult> = None;
        let mut attempt = 1;
        loop {
            let folder = if attempt == 1 {
                runs.join(&case.name)
            } else {
                runs.join(format!("{}-again-{}", case.name, attempt - 1))
            };
            let mut result = self.attempt(run, case, fixture, &folder, outside)?;
            let tried_enough = result.passed || attempt > self.retries;
            // The first failure is the one to look at, whatever happens afterwards.
            if let Some(first) = &first {
                result.failure.clone_from(&first.failure);
                result.more.clone_from(&first.more);
                result.folder.clone_from(&first.folder);
                result.bundle.clone_from(&first.bundle);
                result.screen = result.screen.or(first.screen.clone());
            }
            result.attempts = attempt;
            result.ms = u64::try_from(began.elapsed().as_millis()).unwrap_or(u64::MAX);
            if tried_enough {
                return Ok(result);
            }
            first.get_or_insert(result);
            attempt += 1;
        }
    }

    fn attempt(
        &self,
        run: &str,
        case: &Case,
        fixture: &Fixture,
        folder: &Path,
        outside: &mut dyn Outside,
    ) -> Result<CaseResult> {
        fs::create_dir_all(folder.join("pictures")).map_err(Error::writing(folder))?;
        fs::create_dir_all(folder.join("trees")).map_err(Error::writing(folder))?;
        let random = random_id().map_err(|e| Error::io("Can't get a random number", e))?;
        // Short, because the path of a socket has little room.
        let short: String = case.name.replace('.', "-").chars().take(14).collect();
        let name = format!("{}-{}", short.trim_end_matches('-'), &random[..6]);
        let mut create = Create::new(&name, fixture.clone(), self.compositor.clone());
        create.displays.clone_from(&self.displays);
        create.programs.clone_from(&self.programs);
        create.sandbox = self.sandbox;
        create.network = self.network;
        create.environment.clone_from(&self.environment);
        create.build.clone_from(&self.build);
        let screen = match self.screens.create(&create) {
            Ok(screen) => screen,
            // A build whose compositor doesn't start has failed its test.
            Err(Error::DidntStart(message)) => {
                let failure = CaseFailure {
                    at: format!("{}:1", case.file.display()),
                    step: 0,
                    action: "start".into(),
                    code: Code::Crashed.as_str().into(),
                    message,
                    source: None,
                    expected: Some("a screen".into()),
                    actual: Some("none".into()),
                    near: Vec::new(),
                    picture: None,
                    replay: None,
                };
                return self.finish(run, case, fixture, folder, vec![failure], None);
            }
            Err(error) => return Err(error),
        };
        let mut attempt = Attempt {
            case,
            folder,
            pictures: &self.pictures,
            screen: &screen,
            outcomes: Vec::new(),
            places: BTreeMap::new(),
        };
        let failures = attempt.run(outside);
        let collected = attempt.collect();
        let stays = match self.keep {
            Keep::None => false,
            Keep::Failed => !failures.is_empty(),
            Keep::All => true,
        };
        if !stays {
            self.screens.destroy(&name)?;
        }
        collected?;
        self.finish(run, case, fixture, folder, failures, stays.then_some(name))
    }

    /// Writes the bundle if there is something to replay.
    fn finish(
        &self,
        run: &str,
        case: &Case,
        fixture: &Fixture,
        folder: &Path,
        mut failures: Vec<CaseFailure>,
        screen: Option<String>,
    ) -> Result<CaseResult> {
        let passed = failures.is_empty();
        let name = folder.file_name().unwrap_or_default().to_string_lossy();
        let path = folder.with_file_name(format!("{name}.doma"));
        for failure in &mut failures {
            failure.replay = Some(format!("doma replay {}", in_shell(&path)));
        }
        if let Some(first) = failures.first() {
            crate::replay::write(self, run, case, fixture, folder, first, &path)?;
        }
        let mut failures = failures.into_iter();
        Ok(CaseResult {
            case: case.name.clone(),
            passed,
            ms: 0,
            attempts: 1,
            failure: failures.next(),
            more: failures.collect(),
            folder: folder.to_owned(),
            screen,
            bundle: (!passed).then_some(path),
        })
    }
}

/// One run of a case on one screen.
struct Attempt<'a> {
    case: &'a Case,
    folder: &'a Path,
    pictures: &'a Path,
    screen: &'a LiveScreen,
    /// What every step returned, for the bundle.
    outcomes: Vec<Outcome>,
    /// Where the windows were, by the name that the case has for that.
    places: BTreeMap<String, Vec<Place>>,
}

type Checked = std::result::Result<(), Box<Trouble>>;

/// What a check found, before it is known where in the case that was.
struct Trouble {
    code: Code,
    message: String,
    expected: Option<String>,
    actual: Option<String>,
    picture: Option<PathBuf>,
}

impl Trouble {
    fn new(code: Code, message: impl Into<String>) -> Trouble {
        Trouble {
            code,
            message: message.into(),
            expected: None,
            actual: None,
            picture: None,
        }
    }

    fn not_true(
        message: impl Into<String>,
        expected: impl ToString,
        actual: impl ToString,
    ) -> Box<Trouble> {
        Box::new(Trouble {
            expected: Some(expected.to_string()),
            actual: Some(actual.to_string()),
            ..Trouble::new(Code::NotTrue, message)
        })
    }
}

impl From<Error> for Box<Trouble> {
    fn from(error: Error) -> Box<Trouble> {
        Box::new(match error {
            Error::Step(failure) => Trouble {
                expected: failure.expected,
                actual: failure.actual,
                picture: failure.picture.map(PathBuf::from),
                ..Trouble::new(Code::Refused, failure.message)
            },
            other => Trouble::new(Code::Refused, other.to_string()),
        })
    }
}

impl Attempt<'_> {
    fn run(&mut self, outside: &mut dyn Outside) -> Vec<CaseFailure> {
        let mut client = match self.screen.client() {
            Ok(client) => client,
            Err(error) => return vec![self.lost(0, &error)],
        };
        let steps = &self.case.steps;
        let mut at = 0;
        while at < steps.len() {
            // Steps in a row go in one request, so that nothing gets in between.
            let end = (at..steps.len())
                .find(|i| matches!(steps[*i].what, What::Check(_)))
                .unwrap_or(steps.len());
            if end > at {
                if let Err(failure) = self.act(&mut client, at, &steps[at..end]) {
                    return vec![*failure];
                }
                at = end;
                continue;
            }
            if let Err(failure) = self.check(&mut client, at, &steps[at], outside) {
                return vec![*failure];
            }
            at += 1;
        }
        let mut failures = Vec::new();
        for (i, step) in self.case.expect.iter().enumerate() {
            let nth = steps.len() + i;
            let result = match &step.what {
                What::Act(_) => self.act(&mut client, nth, std::slice::from_ref(step)),
                What::Check(_) => self.check(&mut client, nth, step, outside),
            };
            if let Err(failure) = result {
                failures.push(*failure);
                if !self.screen.is_running() {
                    // Everything after this would fail for the same reason.
                    break;
                }
            }
        }
        failures
    }

    fn act(
        &mut self,
        client: &mut Client,
        first: usize,
        steps: &[Step],
    ) -> std::result::Result<(), Box<CaseFailure>> {
        let actions = steps
            .iter()
            .filter_map(|step| match &step.what {
                What::Act(action) => Some(action.clone()),
                What::Check(_) => None,
            })
            .collect();
        let reply = match client.run(actions) {
            Ok(reply) => reply,
            Err(error) => return Err(Box::new(self.lost(first, &error))),
        };
        self.outcomes.extend(reply.results);
        match reply.failure {
            None => Ok(()),
            Some(failure) => Err(Box::new(self.failed(first + failure.step, failure))),
        }
    }

    fn step(&self, nth: usize) -> Option<&Step> {
        self.case.steps.iter().chain(&self.case.expect).nth(nth)
    }

    fn at(&self, nth: usize) -> (String, String) {
        let line = self.step(nth).map_or(1, |s| s.line);
        let action = self.step(nth).map_or("start", |s| s.what.name());
        (
            format!("{}:{line}", self.case.file.display()),
            action.into(),
        )
    }

    fn failed(&self, nth: usize, failure: Failure) -> CaseFailure {
        let (at, action) = self.at(nth);
        CaseFailure {
            at,
            step: nth,
            action,
            code: failure.code,
            message: failure.message,
            source: failure.near.iter().find_map(|node| node.source.clone()),
            expected: failure.expected,
            actual: failure.actual,
            near: failure.near,
            picture: failure
                .picture
                .and_then(|picture| self.keep_picture(Path::new(&picture))),
            replay: None,
        }
    }

    /// The screen itself is gone or doesn't answer.
    fn lost(&self, nth: usize, error: &Error) -> CaseFailure {
        let (at, action) = self.at(nth);
        let last = last_lines(&self.screen.info.logs.join("compositor.log"));
        let last = if last.is_empty() {
            String::new()
        } else {
            format!(" The compositor said last: {last}")
        };
        CaseFailure {
            at,
            step: nth,
            action,
            code: Code::Crashed.as_str().into(),
            message: format!("{error}{last}"),
            source: None,
            expected: None,
            actual: None,
            near: Vec::new(),
            picture: None,
            replay: None,
        }
    }

    /// Pictures of a screen go with it, so the ones that matter are copied.
    fn keep_picture(&self, picture: &Path) -> Option<String> {
        let name = picture.strip_prefix(&self.screen.info.captures).ok()?;
        let mut from = crate::files::open_below(&self.screen.info.captures, name).ok()?;
        let to = self.folder.join("pictures/failure.png");
        let mut copy = fs::File::create(&to).ok()?;
        std::io::copy(&mut from, &mut copy).ok()?;
        Some(to.to_string_lossy().into_owned())
    }

    fn check(
        &mut self,
        client: &mut Client,
        nth: usize,
        step: &Step,
        outside: &mut dyn Outside,
    ) -> std::result::Result<(), Box<CaseFailure>> {
        let What::Check(check) = &step.what else {
            return Ok(());
        };
        let result = match check {
            Check::Profile { .. } => self.check_profile(check),
            Check::File { .. } => self.check_file(check),
            Check::Picture {
                window,
                same_as,
                tolerance,
            } => self.check_picture(client, window.as_deref(), same_as, tolerance),
            Check::Stats { .. } => self.check_stats(client, check),
            Check::Places {
                keep,
                same_as,
                timeout_ms,
            } => self.check_places(client, keep.as_deref(), same_as.as_deref(), *timeout_ms),
            other => outside
                .act(self.screen, other)
                .map_err(|refusal| Box::new(Trouble::new(refusal.code, refusal.message))),
        };
        result.map_err(|trouble| {
            let (at, action) = self.at(nth);
            Box::new(CaseFailure {
                at,
                step: nth,
                action,
                code: trouble.code.as_str().into(),
                message: trouble.message,
                source: None,
                expected: trouble.expected,
                actual: trouble.actual,
                near: Vec::new(),
                picture: trouble.picture.map(|p| p.to_string_lossy().into_owned()),
                replay: None,
            })
        })
    }

    /// Looks until `look` is satisfied or its time is up. The last disappointment is the answer.
    fn until(&self, folder: PathBuf, timeout_ms: u64, look: impl Fn() -> Checked) -> Checked {
        let last = std::cell::RefCell::new(None);
        let limit = Duration::from_millis(timeout_ms).min(crate::strict::LONGEST_WAIT);
        let found = wait_until(&[folder], Instant::now() + limit, || {
            Ok(match look() {
                Ok(()) => Some(()),
                Err(trouble) => {
                    *last.borrow_mut() = Some(trouble);
                    None
                }
            })
        })?;
        match (found, last.into_inner()) {
            (Some(()), _) | (None, None) => Ok(()),
            (None, Some(trouble)) => Err(trouble),
        }
    }

    fn check_profile(&self, check: &Check) -> Checked {
        let Check::Profile {
            key,
            is,
            contains,
            gains,
            absent,
            changed,
            timeout_ms,
        } = check
        else {
            return Ok(());
        };
        let computer = Some(self.screen.info.computer.as_str());
        self.until(self.screen.info.profile.clone(), *timeout_ms, || {
            let now = self.screen.profile_now()?;
            if let Some(expected) = changed {
                let changes = self.screen.profile_before()?.changes(&now)?;
                let actual: BTreeSet<String> = changes
                    .differences
                    .iter()
                    .map(|d| {
                        if d.key.is_empty() {
                            d.file.clone()
                        } else {
                            d.key.clone()
                        }
                    })
                    .collect();
                let wanted = expected
                    .iter()
                    .map(|name| changed_name(name))
                    .collect::<Result<BTreeSet<_>>>()?;
                if actual == wanted {
                    return Ok(());
                }
                let words = |keys: &BTreeSet<String>| {
                    if keys.is_empty() {
                        "nothing".to_owned()
                    } else {
                        keys.iter().cloned().collect::<Vec<_>>().join(", ")
                    }
                };
                let (wanted, actual) = (words(&wanted), words(&actual));
                return Err(Trouble::not_true(
                    format!("The profile should differ in {wanted}, and it differs in {actual}."),
                    wanted,
                    actual,
                ));
            }
            let key = key.as_deref().unwrap_or_default();
            let value = now.value(key, computer)?;
            if let Some(expected) = gains {
                let list = |value: Option<Value>| match value {
                    Some(Value::Array(list)) => list,
                    _ => Vec::new(),
                };
                let before = list(self.screen.profile_before()?.value(key, computer)?);
                let mut new = list(value);
                new.retain(|item| !before.contains(item));
                if new == *expected {
                    return Ok(());
                }
                let (wanted, actual) = (json!(expected), json!(new));
                return Err(Trouble::not_true(
                    format!("{key} in the profile should have got {wanted}, and it got {actual}."),
                    wanted,
                    actual,
                ));
            }
            let shown = value.as_ref().map_or("not set".into(), Value::to_string);
            let (fits, wanted) = match (is, contains) {
                (Some(is), _) => (value.as_ref() == Some(is), is.to_string()),
                (_, Some(item)) => (
                    value
                        .as_ref()
                        .and_then(Value::as_array)
                        .is_some_and(|list| list.contains(item)),
                    format!("a list with {item}"),
                ),
                _ => (*absent == value.is_none(), "not set".into()),
            };
            if fits {
                return Ok(());
            }
            Err(Trouble::not_true(
                format!("{key} in the profile should be {wanted}, and it is {shown}."),
                wanted,
                shown,
            ))
        })
    }

    fn check_file(&self, check: &Check) -> Checked {
        let Check::File {
            path,
            exists,
            text,
            contains,
            sha256,
            timeout_ms,
        } = check
        else {
            return Ok(());
        };
        if path.starts_with('/') {
            return Err(Box::new(Trouble::new(
                Code::Unsupported,
                "On a virtual screen, only files in the home folder can be checked.",
            )));
        }
        let relative = below_home(path).map_err(Error::Refused)?;
        let home = &self.screen.info.home;
        let folder = home.join(relative.parent().unwrap_or(Path::new("")));
        self.until(folder, *timeout_ms, || {
            let on_disk = home.join(&relative);
            let there = fs::symlink_metadata(&on_disk).is_ok();
            if let Some(expected) = exists
                && there != *expected
            {
                let words = |there: bool| if there { "there" } else { "not there" };
                return Err(Trouble::not_true(
                    format!(
                        "{path} should be {}, and it is {}.",
                        words(*expected),
                        words(there)
                    ),
                    words(*expected),
                    words(there),
                ));
            }
            if text.is_none() && contains.is_none() && sha256.is_none() {
                return Ok(());
            }
            let mut bytes = Vec::new();
            self.screen
                .open_in_home(&relative)
                .and_then(|file| file.take(256 * 1024 * 1024).read_to_end(&mut bytes))
                .map_err(|e| {
                    Trouble::not_true(format!("{path} can't be read: {e}."), "a file", &e)
                })?;
            let actual = String::from_utf8_lossy(&bytes);
            let start: String = actual.chars().take(200).collect();
            if let Some(expected) = text
                && *expected != actual
            {
                return Err(Trouble::not_true(
                    format!("{path} has another text."),
                    expected,
                    start,
                ));
            }
            if let Some(part) = contains
                && !actual.contains(part.as_str())
            {
                return Err(Trouble::not_true(
                    format!("{path} doesn't contain \"{part}\"."),
                    part,
                    start,
                ));
            }
            if let Some(expected) = sha256 {
                let hash = hex::encode(Sha256::digest(&bytes));
                if !expected.eq_ignore_ascii_case(&hash) {
                    return Err(Trouble::not_true(
                        format!("{path} has another content."),
                        expected,
                        hash,
                    ));
                }
            }
            Ok(())
        })
    }

    fn check_picture(
        &mut self,
        client: &mut Client,
        window: Option<&str>,
        same_as: &str,
        tolerance: &Tolerance,
    ) -> Checked {
        let out = self.folder.join("pictures/compared.png");
        client.step(Action::Capture {
            window: window.map(str::to_owned),
            region: None,
            out: Some(out.to_string_lossy().into_owned()),
        })?;
        let picture = Picture::load(&out)?;
        let reference = self.pictures.join(same_as);
        match against_reference(
            &reference,
            &picture,
            tolerance,
            &self.folder.join("pictures"),
        )? {
            Against::Same => Ok(()),
            Against::Missing { new } => Err(Box::new(Trouble {
                expected: Some(same_as.into()),
                actual: Some("no approved picture".into()),
                picture: Some(new.clone()),
                ..Trouble::new(
                    Code::NotFound,
                    format!(
                        "Nobody has approved a picture {same_as} yet. A person has to look at {} first.",
                        new.display()
                    ),
                )
            })),
            Against::Different {
                difference, marked, ..
            } => {
                let mut trouble = Trouble::not_true(
                    format!(
                        "The window doesn't look like {same_as}: {}.",
                        difference.describe()
                    ),
                    same_as,
                    difference.describe(),
                );
                trouble.picture = Some(marked);
                Err(trouble)
            }
        }
    }

    fn check_stats(&mut self, client: &mut Client, check: &Check) -> Checked {
        let Check::Stats {
            for_ms,
            frames,
            wakeups,
            private_kib,
            cpu_ms,
            program,
        } = check
        else {
            return Ok(());
        };
        // The compositor may have woken up for the step before, and sent the windows what it still had for them. On a busy
        // computer they only hear of it now, and that isn't what this step is about.
        client.step(Action::Stats { for_ms: ARRIVES })?;
        let outcome = client.step(Action::Stats { for_ms: *for_ms })?;
        self.outcomes.push(outcome.clone());
        let stats = outcome.stats.unwrap_or_default();
        let mut over = Vec::new();
        let mut limit = |what: String, most: Option<f64>, is: f64| {
            if let Some(most) = most
                && is > most
            {
                over.push((what, most, is));
            }
        };
        if program.is_none() {
            limit(
                "frames".into(),
                frames.map(|f| f as f64),
                stats.frames as f64,
            );
        }
        let mut seen = false;
        for one in &stats.programs {
            if program.as_ref().is_some_and(|name| *name != one.name) {
                continue;
            }
            seen = true;
            let of = |what: &str| format!("{what} of {}", one.name);
            if program.is_some() {
                limit(of("frames"), frames.map(|f| f as f64), one.frames as f64);
            }
            limit(of("wakeups"), wakeups.map(|w| w as f64), one.wakeups as f64);
            limit(
                of("KiB of memory"),
                private_kib.map(|k| k as f64),
                one.private_kib as f64,
            );
            limit(of("ms of CPU"), *cpu_ms, one.cpu_ms);
        }
        if !seen && let Some(name) = program {
            return Err(Box::new(Trouble::new(
                Code::NotFound,
                format!("No program {name} is running on this screen."),
            )));
        }
        let words = |pick: fn(&(String, f64, f64)) -> f64| {
            over.iter()
                .map(|entry| format!("{} {}", pick(entry), entry.0))
                .collect::<Vec<_>>()
                .join(", ")
        };
        if over.is_empty() {
            return Ok(());
        }
        let (most, is) = (words(|e| e.1), words(|e| e.2));
        Err(Trouble::not_true(
            format!(
                "In {} s there were {is}, and at most {most} are allowed.",
                stats.seconds.round()
            ),
            format!("at most {most}"),
            is,
        ))
    }

    /// Looks again after every rest until it is so, or the time is up.
    fn check_places(
        &mut self,
        client: &mut Client,
        keep: Option<&str>,
        same_as: Option<&str>,
        timeout_ms: u64,
    ) -> Checked {
        let before = match same_as {
            Some(name) => Some(self.places.get(name).cloned().ok_or_else(|| {
                let text = format!("No step before this one keeps the places as \"{name}\".");
                Trouble::new(Code::NotFound, text)
            })?),
            None => None,
        };
        let limit = Instant::now() + Duration::from_millis(timeout_ms);
        loop {
            let windows = client.step(Action::Windows)?.windows.unwrap_or_default();
            let now = places::look(&windows).and_then(|now| {
                places::compare(before.as_deref().unwrap_or_default(), &now)?;
                Ok(now)
            });
            match now {
                Ok(now) => {
                    if let Some(name) = keep {
                        self.places.insert(name.to_owned(), now);
                    }
                    return Ok(());
                }
                Err(wrong) if Instant::now() >= limit => {
                    let expected = "every window in reach and in its place";
                    return Err(Trouble::not_true(format!("{wrong}."), expected, &wrong));
                }
                Err(_) => {
                    let _ = client.step(Action::Settle {
                        quiet_ms: 200,
                        timeout_ms: 2000,
                    });
                }
            }
        }
    }

    /// Keeps what the screen ended with, whether the case passed or not.
    fn collect(&self) -> Result<()> {
        write_json(&self.folder.join("trees/steps.json"), &self.outcomes)?;
        // The logs come first. They are there even if the screen isn't any more.
        copy_folder(&self.screen.info.logs, &self.folder.join("logs"))?;
        let journal = self.folder.join("logs/input.jsonl");
        if journal.exists() {
            let to = self.folder.join("input.jsonl");
            fs::rename(&journal, &to).map_err(Error::writing(&to))?;
        }
        let profile = self.folder.join(LAST_PROFILE);
        fs::create_dir_all(&profile).map_err(Error::writing(&profile))?;
        // A program under test can leave a profile that can't be read. The checks have said so already.
        for (path, bytes) in entries_of(self.screen).unwrap_or_default() {
            let to = profile.join(&path);
            if let Some(parent) = to.parent() {
                fs::create_dir_all(parent).map_err(Error::writing(parent))?;
            }
            fs::write(&to, bytes).map_err(Error::writing(&to))?;
        }
        if let Ok(changes) = self.screen.profile_changes() {
            let path = self.folder.join("profile.diff");
            fs::write(&path, changes.diff).map_err(Error::writing(&path))?;
        }
        // A screen that crashed has neither controls nor a picture.
        let Ok(mut client) = self.screen.client() else {
            return Ok(());
        };
        if let Ok(Outcome {
            tree: Some(tree), ..
        }) = client.step(Action::Tree { window: None })
        {
            write_json(&self.folder.join(LAST_TREE), &tree)?;
        }
        let _ = client.step(Action::Capture {
            window: None,
            region: None,
            out: Some(
                self.folder
                    .join(LAST_PICTURE)
                    .to_string_lossy()
                    .into_owned(),
            ),
        });
        Ok(())
    }
}

fn entries_of(screen: &LiveScreen) -> Result<Vec<(String, Vec<u8>)>> {
    let files = screen.profile_now()?;
    Ok(files
        .paths()
        .filter_map(|path| Some((path.to_owned(), files.bytes(path)?.to_vec())))
        .collect())
}

pub(crate) fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    let text = serde_json::to_string_pretty(value).map_err(|e| Error::writing(path)(e.into()))?;
    fs::write(path, text + "\n").map_err(Error::writing(path))
}

/// A path as one word for a shell.
fn in_shell(path: &Path) -> String {
    let text = path.to_string_lossy();
    let plain = text
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"/._-+".contains(&b));
    if plain {
        text.into_owned()
    } else {
        format!("'{}'", text.replace('\'', r"'\''"))
    }
}

/// What a wait asks for, in a sentence, for listing cases.
pub fn describe_step(step: &Step) -> String {
    match &step.what {
        What::Act(action) => {
            let targets: Vec<String> = action
                .targets()
                .into_iter()
                .map(crate::matching::wording)
                .collect();
            let until = match action {
                Action::Wait { until, .. } | Action::Check { until, .. } => {
                    format!(": {}", expectation(until))
                }
                _ => String::new(),
            };
            format!("{} {}{until}", action.name(), targets.join(" to "))
                .trim_end()
                .to_owned()
        }
        What::Check(check) => check.name().to_owned(),
    }
}
