//! Case files: a starting point, steps, and what has to be true at the end (docs/TESTING.md, "Cases and fixtures").
//!
//! `tests/cases/explorer/persistence.toml` is the case `explorer.persistence`. Its steps are the actions of `doma screen`,
//! word for word, and a few checks that no screen can answer.

use crate::error::{Error, Result, did_you_mean};
use crate::fixture::below_home;
use crate::picture::Tolerance;
use crate::protocol::{Action, Target};
use crate::strict::{ACTIONS, read_action, unknown_key};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use toml::de::{DeTable, DeValue};

/// One case, read and checked.
#[derive(Debug, Clone, PartialEq)]
pub struct Case {
    /// `explorer.persistence`
    pub name: String,
    pub file: PathBuf,
    /// The file as it is, for a replay bundle.
    pub text: String,
    pub title: String,
    pub fixture: String,
    pub runs: Vec<RunsOn>,
    /// Stop at the first failure.
    pub steps: Vec<Step>,
    /// Checked after the steps, all of them.
    pub expect: Vec<Step>,
}

/// What a case can run on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RunsOn {
    Screen,
    Vm,
}

/// One `[[step]]` or `[[expect]]`.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    /// Its line in the case file.
    pub line: usize,
    pub what: What,
}

/// What a step does.
#[derive(Debug, Clone, PartialEq)]
pub enum What {
    /// Sent to the screen as it is.
    Act(Action),
    /// Something the screen itself can't answer.
    Check(Check),
}

/// The values of `do` that exist only in cases.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "do",
    rename_all = "kebab-case",
    rename_all_fields = "kebab-case"
)]
pub enum Check {
    /// A setting in the profile, or the exact list of settings that aren't what the fixture had.
    Profile {
        #[serde(default)]
        key: Option<String>,
        #[serde(default)]
        is: Option<Value>,
        /// One item of a list.
        #[serde(default)]
        contains: Option<Value>,
        /// Exactly what a list has now and didn't have at the start, whatever else is in it.
        #[serde(default)]
        gains: Option<Vec<Value>>,
        #[serde(default)]
        absent: bool,
        #[serde(default)]
        changed: Option<Vec<String>>,
        /// How long to wait for it. At once, unless given.
        #[serde(default)]
        timeout_ms: u64,
    },
    File {
        /// `~/…` or an absolute path. On a virtual screen only `~/…`.
        path: String,
        #[serde(default)]
        exists: Option<bool>,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        contains: Option<String>,
        #[serde(default)]
        sha256: Option<String>,
        #[serde(default)]
        timeout_ms: u64,
    },
    /// A window looks like its approved picture in `tests/pictures/`.
    Picture {
        #[serde(default)]
        window: Option<String>,
        same_as: String,
        #[serde(default)]
        tolerance: Tolerance,
    },
    /// Upper limits for what the screen and its programs do in a while (docs/PERFORMANCE.md).
    Stats {
        for_ms: u64,
        #[serde(default)]
        frames: Option<u64>,
        /// Of any one program.
        #[serde(default)]
        wakeups: Option<u64>,
        #[serde(default)]
        private_kib: Option<u64>,
        #[serde(default)]
        cpu_ms: Option<f64>,
        /// Only this program counts for the limits above, `frames` included.
        #[serde(default)]
        program: Option<String>,
    },
    /// Somebody can get at every window, and the taskbar is on a display. While it is locked, nothing else shows.
    Places {
        /// Remembers them under this name.
        #[serde(default)]
        keep: Option<String>,
        /// Every window is where it was then.
        #[serde(default)]
        same_as: Option<String>,
        /// How long to wait for it.
        #[serde(default)]
        timeout_ms: u64,
    },
    /// Starts one part of the desktop again, with its saved state.
    Restart {
        part: String,
    },
    Reboot,
    CutPower,
    Boot {
        entry: String,
    },
    SignIn {
        user: String,
        password: String,
    },
    Shell {
        command: String,
        #[serde(default, rename = "as")]
        user: Option<String>,
        #[serde(default)]
        output: Option<String>,
    },
}

const CHECKS: &[&str] = &[
    "profile",
    "file",
    "picture",
    "stats",
    "places",
    "restart",
    "reboot",
    "cut-power",
    "boot",
    "sign-in",
    "shell",
];

impl Check {
    /// Its name in `do`.
    pub fn name(&self) -> &'static str {
        match self {
            Check::Profile { .. } => "profile",
            Check::File { .. } => "file",
            Check::Picture { .. } => "picture",
            Check::Stats { .. } => "stats",
            Check::Places { .. } => "places",
            Check::Restart { .. } => "restart",
            Check::Reboot => "reboot",
            Check::CutPower => "cut-power",
            Check::Boot { .. } => "boot",
            Check::SignIn { .. } => "sign-in",
            Check::Shell { .. } => "shell",
        }
    }

    /// Only a whole computer can do these.
    pub fn needs_vm(&self) -> bool {
        matches!(
            self,
            Check::Reboot
                | Check::CutPower
                | Check::Boot { .. }
                | Check::SignIn { .. }
                | Check::Shell { .. }
        )
    }

    fn checks_something(&self) -> bool {
        matches!(
            self,
            Check::Profile { .. }
                | Check::File { .. }
                | Check::Picture { .. }
                | Check::Stats { .. }
                | Check::Places { .. }
        ) || matches!(
            self,
            Check::Shell {
                output: Some(_),
                ..
            }
        )
    }
}

impl What {
    /// Its name in `do`.
    pub fn name(&self) -> &'static str {
        match self {
            What::Act(action) => action.name(),
            What::Check(check) => check.name(),
        }
    }

    fn checks_something(&self) -> bool {
        match self {
            What::Act(action) => matches!(action, Action::Wait { .. } | Action::Check { .. }),
            What::Check(check) => check.checks_something(),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
struct CaseFile {
    schema: u32,
    title: String,
    fixture: String,
    #[serde(default = "on_a_screen")]
    runs: Vec<RunsOn>,
    #[serde(default)]
    step: Vec<toml::Value>,
    #[serde(default)]
    expect: Vec<toml::Value>,
}

fn on_a_screen() -> Vec<RunsOn> {
    vec![RunsOn::Screen]
}

impl Case {
    /// Reads a case file. [`Cases`] knows which name belongs to it.
    pub fn load(file: &Path, name: &str) -> Result<Case> {
        let text = fs::read_to_string(file).map_err(Error::reading(file))?;
        Case::parse(&text, file, name)
    }

    /// `file` is only named in messages.
    pub fn parse(text: &str, file: &Path, name: &str) -> Result<Case> {
        let at = |line: usize, message: &str| {
            Error::refused(format!("{}:{line}: {message}", file.display()))
        };
        let parsed: CaseFile =
            toml::from_str(text).map_err(|e| Error::refused(toml_problem(file, text, &e)))?;
        if parsed.schema != 1 {
            return Err(at(
                1,
                &format!(
                    "This Doma reads cases with schema 1, and this one has {}.",
                    parsed.schema
                ),
            ));
        }
        if parsed.runs.is_empty() {
            return Err(at(
                1,
                "\"runs\" says where a case runs: \"screen\", \"vm\" or both.",
            ));
        }
        let read = |list: Vec<toml::Value>, table: &str| -> Result<Vec<Step>> {
            let lines = lines_of(text, table);
            list.iter()
                .enumerate()
                .map(|(i, value)| {
                    let line = lines.get(i).copied().unwrap_or(1);
                    let what =
                        read_step(&crate::profile::to_json(value)).map_err(|e| at(line, &e))?;
                    Ok(Step { line, what })
                })
                .collect()
        };
        let steps = read(parsed.step, "step")?;
        let expect = read(parsed.expect, "expect")?;
        let all = || steps.iter().chain(&expect);
        if parsed.runs.contains(&RunsOn::Screen)
            && let Some(step) = all().find(|s| matches!(&s.what, What::Check(c) if c.needs_vm()))
        {
            return Err(at(
                step.line,
                &format!(
                    "\"{}\" needs a whole computer. Say runs = [\"vm\"], or leave it out.",
                    step.what.name()
                ),
            ));
        }
        if !all().any(|step| step.what.checks_something()) {
            return Err(at(
                1,
                "This case checks nothing, so it could never fail. Add an [[expect]].",
            ));
        }
        Ok(Case {
            name: name.to_owned(),
            file: file.to_owned(),
            text: text.to_owned(),
            title: parsed.title,
            fixture: parsed.fixture,
            runs: parsed.runs,
            steps,
            expect,
        })
    }

    /// Every control it names.
    pub fn targets(&self) -> Vec<&Target> {
        self.steps
            .iter()
            .chain(&self.expect)
            .filter_map(|step| match &step.what {
                What::Act(action) => Some(action.targets()),
                What::Check(_) => None,
            })
            .flatten()
            .collect()
    }
}

/// Reads one step of a case: an action, or a check.
fn read_step(value: &Value) -> Result<What, String> {
    let name = value.get("do").and_then(Value::as_str).unwrap_or_default();
    // `stats` is an action on a screen. In a case it has limits, and without any it would check nothing.
    let limited = ["frames", "wakeups", "private-kib", "cpu-ms", "program"]
        .iter()
        .any(|limit| value.get(limit).is_some());
    if !CHECKS.contains(&name) || (name == "stats" && !limited) {
        if !name.is_empty() && !ACTIONS.contains(&name) {
            let known = ACTIONS.iter().chain(CHECKS).copied();
            return Err(format!(
                "There is no action \"{name}\".{}",
                did_you_mean(name, known)
            ));
        }
        return read_action(value).map(What::Act);
    }
    let check: Check = serde_json::from_value(value.clone()).map_err(|e| {
        let error = e.to_string().replace('`', "\"");
        format!("\"{name}\" can't be read: {error}.")
    })?;
    let understood = serde_json::to_value(&check).map_err(|e| e.to_string())?;
    // What a setting has to be is up to the case. Only the keys beside it are ours.
    let mut given = value.clone();
    if let Some(fields) = given.as_object_mut() {
        fields.remove("is");
        if name == "profile" {
            fields.remove("contains");
            fields.remove("gains");
        }
    }
    if let Some((key, known)) = unknown_key(&given, &understood) {
        return Err(format!(
            "Unknown key \"{key}\" in \"{name}\".{}",
            did_you_mean(&key, known.iter().map(String::as_str))
        ));
    }
    check_check(&check)?;
    Ok(What::Check(check))
}

fn check_check(check: &Check) -> Result<(), String> {
    match check {
        Check::Profile {
            key,
            is,
            contains,
            gains,
            absent,
            changed,
            ..
        } => {
            let ways = usize::from(is.is_some())
                + usize::from(contains.is_some())
                + usize::from(gains.is_some())
                + usize::from(*absent)
                + usize::from(changed.is_some());
            if ways != 1 || key.is_none() != changed.is_some() {
                return Err(
                    "Check a profile with \"key\" and one of \"is\", \"contains\", \"gains\" and \"absent\", or with \"changed\" alone."
                        .into(),
                );
            }
            if let Some(key) = key {
                crate::profile::canonical_key(key).map_err(|e| e.to_string())?;
            }
            for name in changed.iter().flatten() {
                crate::profile::changed_name(name).map_err(|e| e.to_string())?;
            }
            Ok(())
        }
        Check::File {
            path,
            exists,
            text,
            contains,
            sha256,
            ..
        } => {
            if !path.starts_with('/') {
                below_home(path)?;
            }
            let content = text.is_some() || contains.is_some() || sha256.is_some();
            if exists.is_none() && !content {
                return Err("Say what is true about the file: \"exists\", \"text\", \"contains\" or \"sha256\".".into());
            }
            if *exists == Some(false) && content {
                return Err("A file that doesn't exist has no content to check.".into());
            }
            Ok(())
        }
        Check::Picture { same_as, .. } => {
            let path = Path::new(same_as);
            let plain = path
                .components()
                .all(|part| matches!(part, std::path::Component::Normal(_)));
            if !plain || path.extension().is_none_or(|e| e != "png") {
                return Err(format!(
                    "\"{same_as}\" isn't a picture in tests/pictures, such as explorer/kept.png."
                ));
            }
            Ok(())
        }
        Check::Stats { for_ms: 0, .. } => {
            Err("Say how long to measure, such as for-ms = 10000.".into())
        }
        Check::Restart { part } if part.is_empty() => Err("Name the part to restart.".into()),
        Check::Boot { entry } if entry != "previous" && entry != "current" => {
            Err("\"entry\" is \"previous\" or \"current\".".into())
        }
        Check::Shell { command, .. } if command.is_empty() => {
            Err("Name the command to run.".into())
        }
        _ => Ok(()),
    }
}

/// The lines that the tables of a list begin at.
fn lines_of(text: &str, table: &str) -> Vec<usize> {
    let Ok(document) = DeTable::parse(text) else {
        return Vec::new();
    };
    let Some(DeValue::Array(items)) = document.get_ref().get(table).map(|v| v.get_ref()) else {
        return Vec::new();
    };
    items
        .iter()
        .map(|item| line_at(text, item.span().start))
        .collect()
}

fn line_at(text: &str, offset: usize) -> usize {
    text.as_bytes()
        .iter()
        .take(offset)
        .filter(|b| **b == b'\n')
        .count()
        + 1
}

/// `tests/cases/explorer/persistence.toml:7: unknown key…`, on one line.
pub(crate) fn toml_problem(file: &Path, text: &str, error: &toml::de::Error) -> String {
    let line = error.span().map_or(1, |span| line_at(text, span.start));
    let message = error.message().replace('`', "\"").replace('\n', " ");
    let mut chars = message.trim_end_matches('.').chars();
    let message: String = chars
        .next()
        .into_iter()
        .flat_map(char::to_uppercase)
        .chain(chars)
        .collect();
    format!("{}:{line}: {message}.", file.display())
}

/// All cases in a folder such as `tests/cases`, by name.
#[derive(Debug, Clone, Default)]
pub struct Cases {
    files: BTreeMap<String, PathBuf>,
}

impl Cases {
    /// Finds the files. They are read when they are chosen, so that a broken one only stops itself.
    pub fn find(root: &Path) -> Result<Cases> {
        let mut files = BTreeMap::new();
        let mut open = vec![(root.to_owned(), String::new())];
        while let Some((folder, prefix)) = open.pop() {
            for entry in fs::read_dir(&folder).map_err(Error::reading(&folder))? {
                let entry = entry.map_err(Error::reading(&folder))?;
                let path = entry.path();
                let kind = entry.file_type().map_err(Error::reading(&path))?;
                let file_name = entry.file_name().to_string_lossy().into_owned();
                if file_name.starts_with('.') {
                    continue;
                }
                let name = if kind.is_dir() {
                    &file_name
                } else if let Some(name) = file_name.strip_suffix(".toml") {
                    name
                } else {
                    continue;
                };
                let fits = !name.is_empty()
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
                if !fits {
                    return Err(Error::refused(format!(
                        "{} can't be the name of a case. Use small letters, digits and hyphens.",
                        path.display()
                    )));
                }
                if kind.is_dir() {
                    open.push((path.clone(), format!("{prefix}{name}.")));
                } else {
                    files.insert(format!("{prefix}{name}"), path);
                }
            }
        }
        Ok(Cases { files })
    }

    /// Every case, in alphabetical order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.files.keys().map(String::as_str)
    }

    /// `explorer.persistence` is one case, `explorer` is everything in that folder.
    pub fn select(&self, name: &str) -> Result<Vec<Case>> {
        let inside = format!("{name}.");
        let chosen: Vec<_> = self
            .files
            .iter()
            .filter(|(case, _)| *case == name || case.starts_with(&inside))
            .collect();
        if chosen.is_empty() {
            let folders = self
                .names()
                .filter_map(|case| case.rsplit_once('.').map(|(folder, _)| folder));
            return Err(Error::refused(format!(
                "There is no case \"{name}\".{}",
                did_you_mean(name, self.names().chain(folders))
            )));
        }
        chosen
            .into_iter()
            .map(|(name, file)| Case::load(file, name))
            .collect()
    }

    /// Cases that use a control, the ones that use it most first. For `doma dev inspect`.
    pub fn about(&self, id: &str) -> Vec<String> {
        let mut found: Vec<(usize, &String)> = self
            .files
            .iter()
            .filter_map(|(name, file)| {
                let case = Case::load(file, name).ok()?;
                let uses = case
                    .targets()
                    .iter()
                    .filter(|t| t.id.as_deref() == Some(id))
                    .count();
                (uses > 0).then_some((uses + usize::from(name == id) * 1000, name))
            })
            .collect();
        found.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(b.1)));
        found.into_iter().map(|(_, name)| name.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = r#"schema = 1
title = "A subfolder is kept with its parent"
fixture = "temporary-home"

[[step]]
do = "run"
command = ["explorer"]
wait-ready = true

[[step]]
do = "click"
target = { role = "folder", name = "Sample" }
button = "right"

[[expect]]
do = "wait"
target = { id = "explorer.persistence" }
until = { value = "inherited" }
timeout-ms = 10000

[[expect]]
do = "profile"
key = "keep.folders"
is = ["~/Sample"]
"#;

    fn parse(text: &str) -> Result<Case> {
        Case::parse(text, Path::new("case.toml"), "explorer.persistence")
    }

    #[test]
    fn steps_are_the_actions_of_the_protocol() {
        let case = parse(GOOD).unwrap();
        assert_eq!(case.steps.len(), 2);
        assert_eq!(case.steps[1].line, 10);
        assert_eq!(case.expect[1].line, 21);
        assert!(
            matches!(&case.steps[1].what, What::Act(Action::Click { button, .. }) if *button == crate::protocol::Button::Right)
        );
        assert!(matches!(
            &case.expect[1].what,
            What::Check(Check::Profile { .. })
        ));
        assert_eq!(case.runs, [RunsOn::Screen]);
        assert_eq!(case.targets().len(), 2);
    }

    #[test]
    fn a_mistake_names_its_line() {
        for (from, to, says) in [
            (
                "button = ",
                "buton = ",
                "case.toml:10: Unknown key \"buton\" in \"click\". Did you mean \"button\"?",
            ),
            (
                "title = ",
                "titel = ",
                "case.toml:2: Unknown field \"titel\"",
            ),
            (
                "do = \"click\"",
                "do = \"klick\"",
                "case.toml:10: There is no action \"klick\". Did you mean \"click\"?",
            ),
            (
                "timeout-ms = 10000",
                "",
                "case.toml:15: \"wait\" needs \"timeout-ms\".",
            ),
            (
                "do = \"profile\"",
                "do = \"profil\"",
                "Did you mean \"profile\"?",
            ),
            ("is = [", "si = [", "Unknown key \"si\""),
            ("schema = 1", "schema = 7", "schema 1, and this one has 7"),
            ("schema = 1", "schema = ", "case.toml:1: "),
            (
                "key = \"keep.folders\"\n",
                "",
                "Check a profile with \"key\"",
            ),
        ] {
            let error = parse(&GOOD.replacen(from, to, 1)).unwrap_err().to_string();
            assert!(error.contains(says), "{to}: {error}");
        }
    }

    #[test]
    fn a_case_that_checks_nothing_is_refused() {
        let text = &GOOD[..GOOD.find("[[expect]]").unwrap()];
        let error = parse(text).unwrap_err().to_string();
        assert!(error.contains("could never fail"), "{error}");
    }

    #[test]
    fn steps_for_a_whole_computer_say_so() {
        let text = GOOD.replacen("[[expect]]", "[[step]]\ndo = \"reboot\"\n\n[[expect]]", 1);
        let error = parse(&text).unwrap_err().to_string();
        assert!(error.contains("needs a whole computer"), "{error}");
        let text = text.replace("fixture = ", "runs = [\"vm\"]\nfixture = ");
        assert_eq!(parse(&text).unwrap().steps.len(), 3);
    }

    #[test]
    fn stats_with_limits_are_a_check() {
        let with = |limits: &str| {
            parse(&format!(
                "{GOOD}\n[[expect]]\ndo = \"stats\"\nfor-ms = 100\n{limits}\n"
            ))
        };
        let case = with("frames = 0\nwakeups = 0").unwrap();
        assert!(matches!(
            case.expect[2].what,
            What::Check(Check::Stats { .. })
        ));
        assert!(matches!(
            with("").unwrap().expect[2].what,
            What::Act(Action::Stats { .. })
        ));
        assert!(with("frame = 0").is_err());
    }

    #[test]
    fn files_and_pictures_stay_where_they_belong() {
        let with = |check: &str| parse(&format!("{GOOD}\n[[expect]]\n{check}\n"));
        assert!(with("do = \"file\"\npath = \"~/Sample/notes.txt\"\nexists = true").is_ok());
        assert!(with("do = \"file\"\npath = \"~/../x\"\nexists = true").is_err());
        assert!(with("do = \"file\"\npath = \"~/x\"").is_err());
        assert!(with("do = \"picture\"\nsame-as = \"explorer/kept.png\"").is_ok());
        assert!(with("do = \"picture\"\nsame-as = \"../kept.png\"").is_err());
        assert!(
            with("do = \"picture\"\nsame-as = \"explorer/kept.png\"\ntolerance = { colour = 1 }")
                .is_err()
        );
    }

    #[test]
    fn cases_are_named_after_their_place() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("explorer");
        fs::create_dir_all(folder.join("deep")).unwrap();
        fs::write(folder.join("persistence.toml"), GOOD).unwrap();
        fs::write(folder.join("deep/other.toml"), GOOD).unwrap();
        fs::write(folder.join("notes.md"), "not a case").unwrap();
        let cases = Cases::find(root.path()).unwrap();
        assert_eq!(
            cases.names().collect::<Vec<_>>(),
            ["explorer.deep.other", "explorer.persistence"]
        );
        assert_eq!(cases.select("explorer").unwrap().len(), 2);
        assert_eq!(cases.select("explorer.persistence").unwrap().len(), 1);
        let error = cases
            .select("explorer.persistance")
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("Did you mean \"explorer.persistence\"?"),
            "{error}"
        );
        assert!(cases.select("fil").is_err());
        assert_eq!(
            cases.about("explorer.persistence"),
            ["explorer.persistence", "explorer.deep.other"]
        );
        assert!(cases.about("explorer.nothing").is_empty());
        fs::write(folder.join("My Case.toml"), GOOD).unwrap();
        assert!(Cases::find(root.path()).is_err());
    }
}
