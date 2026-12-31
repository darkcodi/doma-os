//! The window about a project, and waiting for its answer.
//!
//! The window belongs to a program of its own, `doma-project ask`, which ends when it is answered. So it stays when somebody presses
//! `Ctrl+C` in the terminal, and everybody else who needs the answer waits for the same one.

use crate::files::{Got, Root};
use crate::hidden;
use crate::record::{Places, Project, State};
use crate::text::clean;
use crate::{Block, Found, Look};
use rustix::fs::FlockOperation;
use serde_json::{Value, json};
use std::fs::File;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// So many lines stand in the window. Whoever wants to hide something behind hundreds of others hears that there are more.
const ROWS: usize = 40;
/// So many files can be looked at in it, and so much of each.
const FILES: usize = 30;
const PART: usize = 20_000;

/// What stands in the window. `apps/question/src/kinds/project.rs` reads it.
pub fn question(project: &Project, open: &Look) -> Value {
    let rows = open.found.iter().take(ROWS);
    json!({
        "project": open.name(),
        "known": project.is_known(),
        "starts": rows.map(|found| [&found.run, &found.starts]).collect::<Vec<_>>(),
        "notes": notes(open),
        "files": files(open),
    })
}

/// What has to be said besides the list. Only what is true: not everything can be blocked.
pub fn notes(look: &Look) -> Vec<String> {
    let mut notes = Vec::new();
    if look.found.len() > ROWS {
        notes.push(format!("And {} more.", look.found.len() - ROWS));
    }
    for hidden in look.hidden.iter().take(3) {
        let (file, count) = (hidden.file.display(), hidden.count);
        notes.push(match count {
            1 => format!("{file} has a character that you can't see."),
            _ => format!("{file} has {count} characters that you can't see."),
        });
    }
    if look.hidden.len() > 3 {
        notes.push(format!("So do {} more files.", look.hidden.len() - 3));
    }
    let runs = |block: Block| {
        let mut all: Vec<&str> = Vec::new();
        for found in look.found.iter().filter(|found| found.block == block) {
            let run = found.run.split(" in ").next().unwrap_or_default();
            if !all.contains(&run) {
                all.push(run);
            }
        }
        all
    };
    let always = runs(Block::Always);
    if !always.is_empty() {
        notes.push(format!(
            "Doma always blocks what {} would start here.",
            list(&always)
        ));
    }
    let never = runs(Block::Never);
    if !never.is_empty() {
        notes.push(format!("Doma can't block what {} starts.", list(&never)));
    }
    if !look.is_whole {
        notes.push("The project is very large, and Doma hasn't looked at all of it.".into());
    }
    notes
}

fn list(all: &[&str]) -> String {
    match all {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// The files behind **Show the files**: those that say what starts, and the scripts that they name.
fn files(look: &Look) -> Vec<Value> {
    let Ok(root) = Root::open(&look.root) else {
        return Vec::new();
    };
    let mut all: Vec<PathBuf> = Vec::new();
    let mut add = |file: PathBuf| {
        if !all.contains(&file) && all.len() < FILES {
            all.push(file);
        }
    };
    for found in &look.found {
        add(found.file.clone());
        scripts(&root, found).into_iter().for_each(&mut add);
    }
    look.hidden
        .iter()
        .for_each(|hidden| add(hidden.file.clone()));
    let shown = |file: &PathBuf| match root.read(file) {
        Got::Bytes(bytes) if bytes.contains(&0) => {
            Some("This is a program and no text.".to_owned())
        }
        Got::Bytes(bytes) => Some(shown(&bytes)),
        Got::TooLong => Some("This file is too long to show.".into()),
        Got::Outside(to) => Some(format!(
            "This leads out of the project, to {}.",
            clean(&to.to_string_lossy())
        )),
        Got::Refused => Some("Doma can't read this file.".into()),
        Got::Nothing => None,
    };
    let entry =
        |file: &PathBuf| Some(json!({ "name": file.to_string_lossy(), "text": shown(file)? }));
    all.iter().filter_map(entry).collect()
}

/// What an editor would show, and what it wouldn't.
fn shown(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let text = match text.char_indices().nth(PART) {
        Some((end, _)) => format!("{}\n…", &text[..end]),
        None => text.into_owned(),
    };
    hidden::shown(&text)
}

/// Files of the project that a command names, such as `scripts/setup.sh` in `sh scripts/setup.sh`.
fn scripts(root: &Root, found: &Found) -> Vec<PathBuf> {
    let from = found.file.parent().unwrap_or(Path::new(""));
    // The settings of an agent are in a folder of their own, and its commands start in the one around it.
    let around = from.parent().unwrap_or(Path::new(""));
    let is_file = |file: &PathBuf| root.is(file, crate::files::Is::File);
    found
        .starts
        .split(|c: char| c.is_whitespace() || "'\"=;&|()<>".contains(c))
        .filter(|word| !word.is_empty() && word.len() < 500)
        .map(|word| {
            word.trim_start_matches("$CLAUDE_PROJECT_DIR/")
                .trim_start_matches("${CLAUDE_PROJECT_DIR}/")
        })
        .filter_map(|word| {
            let places = [Path::new(""), from, around];
            places
                .iter()
                .filter_map(|at| crate::files::beside(at, word))
                .find(is_file)
        })
        .take(4)
        .collect()
}

/// What a terminal shows instead of the window, and with it.
pub fn as_text(open: &Look) -> String {
    let mut out = String::new();
    if !open.found.is_empty() {
        let runs: Vec<String> = open.found.iter().map(|found| clean(&found.run)).collect();
        let wide = runs
            .iter()
            .map(|run| run.chars().count())
            .max()
            .unwrap_or(0)
            .clamp(12, 40);
        out += &format!("  {:wide$}  This starts, too\n", "When you run");
        for (run, found) in runs.iter().zip(&open.found).take(ROWS) {
            out += &format!("  {run:wide$}  {}\n", clean(&found.starts));
        }
    }
    for note in notes(open) {
        out += &format!("  {}\n", clean(&note));
    }
    out
}

/// The bold sentence, for the terminal.
pub fn head(project: &Project, open: &Look) -> String {
    let name = clean(&open.name());
    match (open.found.is_empty(), project.is_known()) {
        (true, _) => format!("{name} has text that you can't see."),
        (false, true) => format!("{name} starts something new by itself."),
        (false, false) => format!("{name} starts programs by itself."),
    }
}

/// Where a window can open: only the compositor's own socket is good for it.
pub fn runtime() -> Option<PathBuf> {
    let own = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    let usual = || format!("/run/user/{}", rustix::process::getuid().as_raw()).into();
    let runtime = own.unwrap_or_else(usual);
    runtime
        .join("doma/wayland-shell")
        .exists()
        .then_some(runtime)
}

/// How somebody came to wait.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    /// Somebody looks at the project. Whoever has closed the window doesn't get it again for the same thing.
    Once,
    /// Something is about to start.
    Again,
}

/// Opens the window, unless it is open already, and waits so long for the answer. Returns how things stand then.
pub fn wait(places: &Places, project: Project, ask: Ask, most: Duration) -> io::Result<Project> {
    let State::Open(open) = project.state() else {
        return Ok(project);
    };
    if ask == Ask::Once && project.was_seen(&open) {
        return Ok(project);
    }
    let Some(runtime) = runtime() else {
        return Ok(project);
    };
    let file = project.lock_file(places)?;
    let lock = || File::options().create(true).append(true).open(&file);
    let held = lock()?;
    if rustix::fs::flock(&held, FlockOperation::NonBlockingLockExclusive).is_ok() {
        let program = doma_beside::program()?.with_file_name("doma-project");
        // The lock is its standard input, so it lasts as long as that program does.
        Command::new(program)
            .arg("ask")
            .arg(&project.root)
            .env("XDG_RUNTIME_DIR", runtime)
            .stdin(Stdio::from(held))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
    }
    if !most.is_zero() {
        let waiting = lock()?;
        let (done, answered) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            rustix::fs::flock(&waiting, FlockOperation::LockExclusive).ok();
            done.send(()).ok();
        });
        answered.recv_timeout(most).ok();
    }
    Ok(Project::at(places, &project.root)?.unwrap_or(project))
}

/// Shows the window and does what it says. Runs in the program that holds the lock.
pub fn show(places: &Places, folder: &Path) -> io::Result<()> {
    let Some(mut project) = Project::at(places, folder)? else {
        return Ok(());
    };
    // Somebody may have answered while this program started.
    let State::Open(open) = project.state() else {
        return Ok(());
    };
    let program = doma_beside::program()?.with_file_name("doma-question");
    let mut window = Command::new(program)
        .arg("project")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    if let Some(mut asked) = window.stdin.take() {
        asked.write_all(question(&project, &open).to_string().as_bytes())?;
    }
    let mut line = String::new();
    if let Some(said) = window.stdout.take() {
        BufReader::new(said).read_line(&mut line)?;
    }
    window.wait()?;
    let answer: Value = serde_json::from_str(&line).unwrap_or_default();
    match answer["answer"].as_str() {
        Some("allow") => project.allow(places, Some(&open)),
        Some("block") => {
            // What came while the window was open is blocked with the rest.
            project.look = crate::look(&project.root, project.record.came_unpacked)?;
            project.block(places)
        }
        Some("later") => project.closed(places, &open),
        // The window couldn't open, or the session has ended. Nobody has answered.
        _ => Ok(()),
    }
}
