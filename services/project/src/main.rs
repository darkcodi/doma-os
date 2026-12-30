//! `doma-project`: looks at a project of somebody else before it can start something, and asks the owner. `crates/starts` finds and
//! blocks, and this says when.
//!
//! | Order | Who gives it | When |
//! | --- | --- | --- |
//! | `git` | Git, for every repository (`/etc/gitconfig`) | After `clone`, `pull`, `switch` and `worktree add` |
//! | `entered FOLDER` | The shell | Somebody goes to a folder for the first time |
//! | `claude PID` | `doma-claude-policy` | Claude Code starts |
//! | `script FILE LINE` | `doma-script-shell` | npm or pnpm is about to run a script of a project |
//! | `shell FOLDER` | The same | `.npmrc` of a project names another shell |
//! | `ask FOLDER` | This program | Shows the window |
//!
//! None of these may ever get in the way of the owner's own work: whatever goes wrong in here, Git, the shell, Claude Code and npm go on.

mod claude;

use doma_starts::ask::{self, Ask};
use doma_starts::record::{Places, Project, State};
use doma_starts::{Block, Look, text};
use std::ffi::OsString;
use std::io::{self, IsTerminal};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

/// So long a command waits that nobody may be looking at, such as one of an agent.
const SHORT: Duration = Duration::from_secs(60);
/// And one of a person, who can end it.
const LONG: Duration = Duration::from_secs(600);
/// `doma-script-shell` leaves out the script then.
const LEAVE_OUT: u8 = 3;

fn main() -> ExitCode {
    let words: Vec<OsString> = std::env::args_os().skip(1).collect();
    let word = |at: usize| words.get(at).cloned().unwrap_or_default();
    let Some(places) = Places::of_owner() else {
        return ExitCode::SUCCESS;
    };
    let order = word(0).to_string_lossy().into_owned();
    if !places.is_on && order != "claude" {
        return ExitCode::SUCCESS;
    }
    let done = match order.as_str() {
        "git" => std::env::current_dir().and_then(|folder| after_git(&places, &folder)),
        "entered" => entered(&places, Path::new(&word(1))),
        "ask" => {
            // It outlives whoever has started it.
            rustix::process::setsid().ok();
            doma_log::start("info");
            ask::show(&places, Path::new(&word(1)))
        }
        "claude" => {
            println!("{}", claude::policy(&places, &word(1).to_string_lossy()));
            Ok(())
        }
        "shell" => return is_quiet(&places, Path::new(&word(1))),
        "script" => match script(&places, Path::new(&word(1)), &word(2).to_string_lossy()) {
            Ok(true) => Ok(()),
            Ok(false) => return ExitCode::from(LEAVE_OUT),
            Err(error) => Err(error),
        },
        _ => {
            eprintln!(
                "doma-project is started by Git, the shell, Claude Code and npm. To look at a project, use doma look."
            );
            return ExitCode::from(2);
        }
    };
    if let Err(error) = done {
        tracing::warn!("{order}: {error}");
    }
    ExitCode::SUCCESS
}

/// Git has just written files. Its own hooks of the project come after this one.
fn after_git(places: &Places, folder: &Path) -> io::Result<()> {
    let Some(mut project) = Project::at(places, folder)? else {
        return Ok(());
    };
    match project.state() {
        State::Quiet => Ok(()),
        // Another branch may have brought back what was put away.
        State::Blocked => project.block(places),
        // Package managers clone, too, into places of their own. What starts there still asks.
        State::Open(_) if !is_a_persons_place(places, &project.root) => Ok(()),
        State::Open(open) if project.was_seen(&open) => Ok(()),
        State::Open(open) => tell_and_wait(places, project, &open, SHORT),
    }
}

/// In the home folder, and not in a hidden folder of a program.
fn is_a_persons_place(places: &Places, root: &Path) -> bool {
    let inside = root.strip_prefix(&places.home);
    inside.is_ok_and(|inside| {
        !inside
            .components()
            .any(|part| part.as_os_str().as_encoded_bytes().starts_with(b"."))
    })
}

/// Prints the folder of the project, and the shell doesn't ask again inside of it.
fn entered(places: &Places, folder: &Path) -> io::Result<()> {
    let Some(mut project) = Project::at(places, folder)? else {
        return Ok(());
    };
    println!("{}", project.root.display());
    match project.state() {
        State::Quiet => Ok(()),
        State::Blocked => project.block(places),
        State::Open(open) if project.was_seen(&open) => Ok(()),
        State::Open(open) => tell_and_wait(places, project, &open, LONG),
    }
}

/// Says it in the terminal, and opens the window. Waits only for what nothing else holds until there is an answer.
fn tell_and_wait(places: &Places, project: Project, open: &Look, most: Duration) -> io::Result<()> {
    eprint!(
        "Doma: {}\n{}",
        ask::head(&project, open),
        ask::as_text(open)
    );
    let root = text::command([&*project.root.to_string_lossy()]);
    // Whoever is somewhere else doesn't see the window.
    let is_far = std::env::var_os("SSH_CONNECTION").is_some();
    if is_far || ask::runtime().is_none() {
        eprintln!(
            "Until you have answered, Claude Code, npm and pnpm start none of it. Answer with doma look {root} --allow or --block."
        );
        let mut project = project;
        return project.closed(places, open);
    }
    let holds = open.hidden.is_empty() && open.found.iter().all(|found| found.block.holds_before());
    if holds {
        eprintln!(
            "There is a window with this question. Until it is answered, none of this starts."
        );
        return ask::wait(places, project, Ask::Once, Duration::ZERO).map(drop);
    }
    let end = if io::stdin().is_terminal() {
        " Press Ctrl+C to go on without an answer."
    } else {
        ""
    };
    eprintln!("Waiting for your answer in the window.{end}");
    let project = ask::wait(places, project, Ask::Once, most)?;
    match project.state() {
        State::Blocked => eprintln!("Doma has blocked it."),
        State::Open(_) => eprintln!(
            "There is no answer yet. Until then, Claude Code, npm and pnpm start none of it."
        ),
        State::Quiet => {}
    }
    Ok(())
}

/// Whether `.npmrc` of this project may choose the shell.
fn is_quiet(places: &Places, folder: &Path) -> ExitCode {
    let project = Project::at(places, folder).ok().flatten();
    match project.map(|project| project.state()) {
        None | Some(State::Quiet) => ExitCode::SUCCESS,
        Some(_) => ExitCode::from(LEAVE_OUT),
    }
}

/// Whether npm or pnpm may run this script of the project with this `package.json`.
fn script(places: &Places, package: &Path, line: &str) -> io::Result<bool> {
    let folder = package.parent().unwrap_or(Path::new("/"));
    let Some(project) = Project::at(places, folder)? else {
        return Ok(true);
    };
    let file: Option<PathBuf> = package
        .canonicalize()
        .ok()
        .and_then(|file| file.strip_prefix(&project.root).ok().map(Path::to_owned));
    let is_this = |look: &Look| {
        look.found.iter().any(|found| {
            found.block == Block::Scripts
                && file.as_ref() == Some(&found.file)
                && found.starts == text::short(line)
        })
    };
    let line = text::clean(&text::short(line));
    let project = match project.state() {
        State::Open(open) if is_this(&open) => {
            eprintln!(
                "Doma: {} Waiting for your answer in the window.",
                ask::head(&project, &open)
            );
            let most = if io::stderr().is_terminal() {
                LONG
            } else {
                SHORT
            };
            ask::wait(places, project, Ask::Again, most)?
        }
        _ => project,
    };
    let (is_blocked, why) = match project.state() {
        State::Quiet => (false, ""),
        State::Blocked => (is_this(&project.look), "you have blocked it"),
        State::Open(open) => (is_this(&open), "nobody has answered"),
    };
    if is_blocked {
        let root = text::command([&*project.root.to_string_lossy()]);
        eprintln!(
            "Doma left out “{line}”, because {why}. To change that, use doma look {root} --ask."
        );
    }
    Ok(!is_blocked)
}
