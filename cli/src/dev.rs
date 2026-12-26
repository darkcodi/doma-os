//! `doma dev`: takes one change from a failing case to a commit (docs/DEVELOPMENT.md).
//!
//! Inside the shell of a task, nothing can reach Git's own files. Commands there ask the program that opened the shell.

use crate::error::{Error, Result};
use crate::output::{Said, line, note};
use crate::screen;
use clap::Subcommand;
use doma_dev::{
    Cancel, CheckOptions, Control, Engine, NewCase, Progress, Replayed, Request, RunResult,
    Selection, ShellOptions, StartOptions, Task, WatchEvent,
};
use doma_screens::protocol::Action;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, clap::Args)]
pub struct Args {
    /// Another task than the one of this shell or folder
    #[arg(long, value_name = "NAME", global = true)]
    task: Option<String>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Clone, clap::Args)]
struct Checking {
    /// Say which tests run and why
    #[arg(long)]
    explain: bool,
    /// Cargo features to turn on
    #[arg(long, value_name = "FEATURE", value_delimiter = ',')]
    features: Vec<String>,
    /// Stop after this time, such as 10m
    #[arg(long, value_name = "TIME", default_value = "60m", value_parser = screen::time)]
    timeout: Duration,
    /// Run the full suite, whatever has changed
    #[arg(long)]
    everything: bool,
    /// Run the tests even if exactly the same has passed before
    #[arg(long)]
    again: bool,
    /// Print nothing but the ID of a run that passed
    #[arg(long)]
    print_run_id: bool,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Open a task with a worktree and a branch of its own, and a shell in it
    Start {
        /// Small letters, digits and dashes
        name: String,
        /// The case it is about. Runs once as it is
        #[arg(long, value_name = "CASE")]
        case: Option<String>,
        /// What the task is about. The title of the case, unless given
        #[arg(long, value_name = "TEXT")]
        scope: Option<String>,
        /// The commit to start from. The last one here, unless given
        #[arg(long, value_name = "COMMIT")]
        base: Option<String>,
        /// Don't open a shell
        #[arg(long)]
        no_shell: bool,
        #[command(flatten)]
        shell: Shell,
    },
    /// Open the shell of a task again
    Shell(Shell),
    /// All tasks
    List,
    /// Where a task stands, for whoever goes on with it
    Status,
    /// From a control to its source, its profile key and the closest case
    Inspect {
        /// Such as explorer.persistence
        #[arg(long)]
        id: String,
        /// The screen with the running app. The only one there is, unless given
        #[arg(long, value_name = "SCREEN")]
        screen: Option<String>,
    },
    /// Make a new case of what was done on a screen
    Record {
        /// Such as explorer.rename
        case: String,
        #[arg(long, value_name = "SCREEN")]
        screen: String,
        /// One line that says what the case shows
        #[arg(long, value_name = "TEXT")]
        title: String,
    },
    /// Run the case again after every edit
    Watch {
        /// Go on in the background until --stop, or until the shell ends
        #[arg(long)]
        background: bool,
        /// Show what the watch in the background has said last
        #[arg(long, conflicts_with = "background")]
        last: bool,
        #[arg(long, conflicts_with_all = ["background", "last"])]
        stop: bool,
    },
    /// Freeze the selected changes, and run the tests they need
    Check {
        /// A new file that belongs to the change
        #[arg(long, value_name = "FILE")]
        include: Vec<String>,
        /// An edit that doesn't
        #[arg(long, value_name = "FILE")]
        exclude: Vec<String>,
        #[command(flatten)]
        how: Checking,
    },
    /// Commit exactly what a run has tested
    Commit {
        #[arg(long, value_name = "RUN")]
        run: String,
        #[arg(short, long, value_name = "TEXT")]
        message: String,
    },
    /// Download what new dependencies need
    Fetch,
    /// Test several branches together, before they are merged
    Combine {
        #[arg(required = true)]
        branch: Vec<String>,
        /// The branch they go to
        #[arg(long, value_name = "BRANCH", default_value = "main")]
        onto: String,
        #[command(flatten)]
        how: Checking,
    },
    /// Move the branch to a combined tree that has passed
    Merge {
        #[arg(long, value_name = "RUN")]
        run: String,
    },
    /// Remove the worktree of a task. Its branch stays
    Finish {
        /// Also with edits that aren't committed
        #[arg(long)]
        throw_away: bool,
    },
}

#[derive(Debug, Clone, clap::Args)]
struct Shell {
    /// Let the shell reach the internet, and every server on this computer
    #[arg(long)]
    network: bool,
    /// End everything in there after this time, such as 2h
    #[arg(long, value_name = "TIME", value_parser = screen::time)]
    timeout: Option<Duration>,
    /// Instead of a shell
    #[arg(last = true, value_name = "COMMAND")]
    command: Vec<String>,
}

impl From<doma_dev::Error> for Error {
    fn from(error: doma_dev::Error) -> Error {
        let shown = Error::new(error.code(), error.to_string());
        match error {
            doma_dev::Error::DidNotPass(result) => shown.with("result", &result),
            _ => shown,
        }
    }
}

/// The engine outside of the sandbox, or a way to reach it from the inside.
enum Way {
    Inside,
    Outside(Box<Engine>, Box<Task>),
}

fn engine() -> Result<Engine> {
    Ok(Engine::from_environment()?)
}

fn here() -> Result<PathBuf> {
    crate::paths::absolute(Path::new("."))
}

impl Way {
    fn find(task: Option<&str>) -> Result<Way> {
        if task.is_none() && doma_dev::connect().is_some() {
            return Ok(Way::Inside);
        }
        let engine = engine()?;
        let task = match task {
            Some(name) => engine.task(name)?,
            None => engine.task_at(&here()?)?,
        };
        Ok(Way::Outside(Box::new(engine), Box::new(task)))
    }

    /// Asks the program that opened this shell. Every question has a connection of its own.
    fn ask<T: DeserializeOwned>(request: &Request, explain: bool) -> Result<T> {
        let client = doma_dev::connect().ok_or_else(|| {
            Error::new("unavailable", "The program that opened this shell is gone.")
        })??;
        let answer = client.ask(request, &mut |progress| say(progress, explain))?;
        serde_json::from_value(answer).map_err(|e| {
            Error::failed(format!(
                "The answer can't be read: {e}. Open the shell again with this version."
            ))
        })
    }
}

/// For people who wait. The answer itself is on stdout.
fn say(progress: Progress, explain: bool) {
    match progress {
        Progress::Step { text } => note(&text),
        Progress::Output { text } => note(&text),
        Progress::Planned { why } if explain => {
            for reason in why {
                note(&reason);
            }
        }
        Progress::Planned { .. } => {}
        // Nobody should take a pass for more than it was.
        Progress::LeftOut { files } if !files.is_empty() => {
            note(&format!("Not part of this check: {}", files.join(", ")));
        }
        Progress::LeftOut { .. } => {}
    }
}

/// Ctrl+C stops the work and leaves everything as it was.
fn stoppable() -> Result<Cancel> {
    let cancel = Cancel::new();
    let theirs = cancel.clone();
    let runtime = crate::runtime()?;
    std::thread::spawn(move || {
        if runtime.block_on(tokio::signal::ctrl_c()).is_ok() {
            theirs.cancel();
        }
    });
    Ok(cancel)
}

/// In a shell, Ctrl+C is for the programs in there. This one goes on.
fn leave_ctrl_c_to_the_shell() -> Result<()> {
    let runtime = crate::runtime()?;
    std::thread::spawn(move || {
        runtime.block_on(async { while tokio::signal::ctrl_c().await.is_ok() {} });
    });
    Ok(())
}

pub fn run(args: Args, json: bool) -> Result<Said> {
    let task = args.task.as_deref();
    match args.command {
        Command::Start {
            name,
            case,
            scope,
            base,
            no_shell,
            shell,
        } => {
            let engine = engine()?;
            let options = StartOptions {
                name,
                case,
                scope,
                base,
            };
            let mut report = |progress| say(progress, false);
            let started = engine.start(&here()?, &options, &mut report, &stoppable()?)?;
            let said = Said::new(&started, start_text(&started));
            if no_shell {
                return Ok(said);
            }
            said.print(json);
            open_shell(&engine, &started.task, shell)
        }
        Command::Shell(shell) => match Way::find(task)? {
            Way::Inside => Err(Error::refused("This is the shell of the task already.")),
            Way::Outside(engine, task) => open_shell(&engine, &task, shell),
        },
        Command::List => {
            let tasks = engine()?.tasks()?;
            let one = |task: &Task| format!("{}  {}\n", task.task, task.scope);
            let text: String = tasks.iter().map(one).collect();
            Ok(Said::new(&tasks, text))
        }
        Command::Status => {
            let status: doma_dev::Status = match Way::find(task)? {
                Way::Inside => Way::ask(&Request::Status, false)?,
                Way::Outside(engine, task) => engine.status(&task)?,
            };
            let mut text = format!("{}: {}\n", status.task.task, status.task.scope);
            text += &match status.changed.as_slice() {
                [] => "Everything is committed.\n".into(),
                changed => format!("Not committed: {}\n", changed.join(", ")),
            };
            if let Some(result) = &status.last_result {
                text += &format!("{}\n", result_text(result));
            }
            text += &format!("Next: {}", status.task.next);
            Ok(Said::new(&status, text))
        }
        Command::Inspect { id, screen } => {
            let control = control(&id, screen.as_deref())?;
            let found: doma_dev::Inspected = match Way::find(task)? {
                Way::Inside => Way::ask(&Request::Inspect { id, control }, false)?,
                Way::Outside(engine, task) => engine.inspect(&task, &id, control.as_ref())?,
            };
            let mut text = String::new();
            for (name, value) in [
                ("Control", Some(&found.id)),
                ("Value", found.value.as_ref()),
                ("Source", found.source.as_ref()),
                ("Crate", found.package.as_ref()),
                ("Profile key", found.key.as_ref()),
            ] {
                if let Some(value) = value {
                    text += &format!("{name}: {value}\n");
                }
            }
            if !found.cases.is_empty() {
                text += &format!("Cases: {}\n", found.cases.join(", "));
            }
            Ok(Said::new(&found, text))
        }
        Command::Record {
            case,
            screen,
            title,
        } => {
            let new = recorded(case, &screen, title)?;
            let path: PathBuf = match Way::find(task)? {
                Way::Inside => Way::ask(&Request::RecordCase { case: new }, false)?,
                Way::Outside(engine, task) => engine.record_case(&task, &new)?,
            };
            let text = format!("Recorded in {}.", path.display());
            Ok(Said::new(&json!({"path": path}), text))
        }
        Command::Watch {
            background,
            last,
            stop,
        } => watch(&Way::find(task)?, background, last, stop),
        Command::Check {
            include,
            exclude,
            how,
        } => {
            let options = CheckOptions {
                selection: Selection { include, exclude },
                features: how.features.clone(),
                seconds: how.timeout.as_secs(),
                again: how.again,
                everything: how.everything,
            };
            let result: RunResult = match Way::find(task)? {
                Way::Inside => Way::ask(&Request::Check { options }, how.explain)?,
                Way::Outside(engine, task) => engine.check(
                    &task,
                    &options,
                    &mut |progress| say(progress, how.explain),
                    &stoppable()?,
                )?,
            };
            Ok(checked(&result, how.print_run_id))
        }
        Command::Commit { run, message } => {
            let done: doma_dev::Committed = match Way::find(task)? {
                Way::Inside => Way::ask(&Request::Commit { run, message }, false)?,
                Way::Outside(engine, task) => engine.commit(
                    &task,
                    &run,
                    &message,
                    &mut |progress| say(progress, false),
                    &stoppable()?,
                )?,
            };
            let text = format!(
                "{} on the task's branch: {}",
                done.commit,
                done.files.join(", ")
            );
            Ok(Said::new(&done, text))
        }
        Command::Fetch => {
            match Way::find(task)? {
                Way::Inside => Way::ask::<Value>(&Request::Fetch, false)?,
                Way::Outside(engine, task) => {
                    engine.fetch(&task, &mut |progress| say(progress, false), &stoppable()?)?;
                    Value::Null
                }
            };
            Ok(Said::new(
                &json!({"ok": true}),
                "Everything that the lock file names is here.",
            ))
        }
        Command::Combine { branch, onto, how } => {
            let options = CheckOptions {
                selection: Selection::default(),
                features: how.features.clone(),
                seconds: how.timeout.as_secs(),
                again: how.again,
                everything: how.everything,
            };
            let mut report = |progress| say(progress, how.explain);
            let cancel = stoppable()?;
            let done =
                engine()?.combine(&here()?, &onto, &branch, &options, &mut report, &cancel)?;
            if how.print_run_id
                && let Some(result) = &done.result
            {
                return Ok(checked(result, true));
            }
            let text = match (&done.conflicting_branch, &done.result) {
                (Some(branch), _) => format!(
                    "{branch} doesn't fit together with the others in: {}",
                    done.conflicts.join(", ")
                ),
                (None, Some(result)) => result_text(result),
                (None, None) => format!("{onto} has all of it already."),
            };
            let exit = u8::from(!done.ready);
            Ok(Said::new(&done, text).exit(exit))
        }
        Command::Merge { run } => {
            let done = engine()?.merge(&here()?, &run)?;
            let mut text = format!("{} is {}.", done.branch, done.commit);
            if let Some(next) = &done.next {
                text = format!("{} is ready. Finish it with: {next}", done.commit);
            }
            Ok(Said::new(&done, text))
        }
        Command::Finish { throw_away } => match Way::find(task)? {
            Way::Inside => Err(Error::refused(
                "Leave this shell first. The worktree it is in goes away.",
            )),
            Way::Outside(engine, task) => {
                engine.finish(&task, throw_away)?;
                let text = format!("{} is gone. Its commits are on {}.", task.task, task.branch);
                Ok(Said::new(&json!({"ok": true, "branch": task.branch}), text))
            }
        },
    }
}

fn start_text(started: &doma_dev::Started) -> String {
    let task = &started.task;
    let mut text = format!(
        "{} is in {}, on the branch {}.\n",
        task.task,
        task.worktree.display(),
        task.branch
    );
    for thing in started.prerequisites.iter().filter(|thing| !thing.found) {
        text += &format!("{} is missing: {}\n", thing.name, thing.details);
    }
    if !started.not_committed.is_empty() {
        text += &format!(
            "These edits of yours aren't committed, so the task doesn't have them: {}\n",
            started.not_committed.join(", ")
        );
    }
    if let Some(baseline) = &task.baseline {
        text += &format!("Before any change: {}\n", result_text(baseline));
    }
    text + &format!("Next: {}", task.next)
}

fn open_shell(engine: &Engine, task: &Task, shell: Shell) -> Result<Said> {
    leave_ctrl_c_to_the_shell()?;
    let options = ShellOptions {
        command: shell.command,
        network: shell.network,
        seconds: shell.timeout.map(|time| time.as_secs()),
    };
    let status = engine.shell(task, &options, &Cancel::new())?;
    // The command in the shell has spoken for itself.
    let exit = status.code().and_then(|code| u8::try_from(code).ok());
    Ok(Said::nothing().exit(exit.unwrap_or(1)))
}

fn result_text(result: &RunResult) -> String {
    if result.passed {
        let reused = match result.reused {
            true => " Nothing ran, because exactly this has passed before.",
            false => "",
        };
        return format!("{} passed.{reused}", result.run);
    }
    let mut text = format!("{} failed.", result.run);
    if let Some(failure) = &result.failure {
        let at = failure
            .at
            .as_deref()
            .map(|at| format!(" at {at}"))
            .unwrap_or_default();
        text += &format!("\n{}{at}: {}", failure.name, failure.message);
        if let Some(replay) = &failure.replay {
            text += &format!("\nRun it again with: {replay}");
        }
    }
    text
}

fn checked(result: &RunResult, only_id: bool) -> Said {
    let broken = result
        .failure
        .as_ref()
        .is_some_and(|f| f.code == "build-failed");
    let exit = match (result.passed, broken) {
        (true, _) => 0,
        (false, true) => 8,
        (false, false) => 1,
    };
    if !only_id {
        return Said::new(result, result_text(result)).exit(exit);
    }
    // `RUN_ID=$(doma dev check --print-run-id) && …` goes on only with a run that passed.
    if result.passed {
        return Said::plain(&result.run);
    }
    note(&result_text(result));
    Said::nothing().exit(exit)
}

fn watch(way: &Way, background: bool, last: bool, stop: bool) -> Result<Said> {
    if last {
        let event: Option<WatchEvent> = match way {
            Way::Inside => Way::ask(&Request::Watched, false)?,
            Way::Outside(engine, task) => engine.watched(task)?,
        };
        return match event {
            Some(event) => Ok(Said::plain(
                &serde_json::to_string(&event).unwrap_or_default(),
            )),
            None => Err(Error::not_found(
                "Nothing is being watched. Start with: doma dev watch --background",
            )),
        };
    }
    if stop {
        match way {
            Way::Inside => drop(Way::ask::<Value>(&Request::StopWatch, false)?),
            Way::Outside(engine, task) => engine.stop_watch(&task.task)?,
        }
        return Ok(Said::new(
            &json!({"watching": false}),
            "Nobody is watching any more.",
        ));
    }
    match (way, background) {
        (Way::Inside, _) => {
            Way::ask::<Value>(&Request::Watch, false)?;
            if background {
                let text = "Every edit is tested. See what came of it with: doma dev watch --last";
                return Ok(Said::new(&json!({"watching": true}), text));
            }
            Err(Error::new(
                "unsupported",
                "It goes on in the background, because this shell can't show it. See the last word with: doma dev watch --last",
            ))
        }
        (Way::Outside(_, task), true) => {
            // A program of its own, which ends with --stop. This one's terminal is not its business.
            use std::os::unix::process::CommandExt;
            let own = std::env::current_exe().map_err(|e| Error::failed(e.to_string()))?;
            std::process::Command::new(own)
                .args(["dev", "watch", "--task", &task.task])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .process_group(0)
                .spawn()
                .map_err(|e| Error::failed(format!("The watch can't start: {e}.")))?;
            let text = "Every edit is tested. See what came of it with: doma dev watch --last";
            Ok(Said::new(&json!({"watching": true}), text))
        }
        (Way::Outside(engine, task), false) => {
            engine.watch(task, None, &mut |event| line(event), &stoppable()?)?;
            Ok(Said::nothing())
        }
    }
}

/// The control in a running app, which knows more about it than the source.
fn control(id: &str, screen: Option<&str>) -> Result<Option<Control>> {
    let name = match screen {
        Some(name) => name.to_owned(),
        None => {
            let screens = doma_screens::Screens::of_this_user().and_then(|screens| screens.list());
            let running = screens
                .unwrap_or_default()
                .into_iter()
                .filter(|s| s.running);
            match running
                .map(|screen| screen.name)
                .collect::<Vec<_>>()
                .as_slice()
            {
                [only] => only.clone(),
                _ => return Ok(None),
            }
        }
    };
    let tree = screen::client(&name)?
        .step(Action::Tree { window: None })?
        .tree;
    let whole: Option<Control> = serde_json::to_value(tree)
        .ok()
        .and_then(|tree| serde_json::from_value(tree).ok());
    let found = whole.and_then(|whole| whole.find(id).cloned());
    match (found, screen) {
        // Whoever names a screen means the control on it.
        (None, Some(screen)) => Err(Error::not_found(format!(
            "There is no control {id} on the screen {screen}."
        ))),
        (found, _) => Ok(found),
    }
}

/// What `doma screen` did on this screen so far, and what is true now.
fn recorded(name: String, screen: &str, title: String) -> Result<NewCase> {
    let live = screen::open(screen)?;
    let mut steps = screen::steps_so_far(&live)?;
    let waits = |step: &Value| step["do"] == "wait" || step["do"] == "check";
    let mut expect: Vec<Value> = Vec::new();
    // What somebody waited for at the very end is what the case is about.
    while steps.last().is_some_and(waits) {
        expect.extend(steps.pop());
    }
    expect.reverse();
    let changes = live.profile_changes()?;
    let changed: Vec<String> = changes
        .differences
        .iter()
        .filter(|difference| !difference.key.is_empty())
        .map(|difference| difference.key.clone())
        .collect();
    if !changed.is_empty() {
        expect.push(json!({"do": "profile", "changed": changed}));
    }
    if expect.is_empty() {
        return Err(Error::refused(
            "This case would check nothing. Wait for what should be true at the end with \"doma screen wait\", then record it.",
        ));
    }
    Ok(NewCase {
        name,
        title,
        fixture: live.info.fixture,
        steps,
        expect,
    })
}

/// Bundles of `doma dev check` hold source and no screen.
pub fn is_source_bundle(file: &Path) -> Result<bool> {
    const FIRST: &[u8] = b"doma-source-replay.json";
    let mut name = [0; FIRST.len()];
    let mut bundle = File::open(file).map_err(Error::reading(file))?;
    // The first entry of a tar archive begins with its name.
    Ok(bundle.read_exact(&mut name).is_ok() && name == FIRST)
}

pub fn replay(file: &Path) -> Result<Said> {
    let mut report = |progress| say(progress, true);
    let again: Replayed = engine()?.replay(&here()?, file, &mut report, &stoppable()?)?;
    let mut whole = serde_json::to_value(&again.result).unwrap_or_default();
    whole["same-failure"] = again.same_failure.into();
    whole["original"] = serde_json::to_value(&again.original).unwrap_or_default();
    Ok(Said::new(&whole, "").exit(u8::from(!again.result.passed)))
}
