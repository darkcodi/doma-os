//! The shell of a task. The agent and its programs run in one sandbox, with the worktree and nothing else of the owner's
//! (docs/SECURITY.md, "Agents and tests").
//!
//! Git's own files stay outside. So `doma dev check` and the others can't do their work in there. They ask the program
//! that opened the shell, over a socket that belongs to this one task: whoever is inside can't name another one.

use crate::check::CheckOptions;
use crate::engine::{Engine, Progress};
use crate::error::{Error, Result};
use crate::inspect::{Control, NewCase};
use crate::places::make_folder;
use crate::process::{Cancel, Deadline, wait, which};
use crate::result::RunResult;
use crate::sandbox::{HOME, PROGRAMS};
use crate::surroundings::{Room, Surroundings};
use crate::task::Task;
use crate::watch::WatchEvent;
use rustix::event::{PollFd, PollFlags, poll};
use rustix::fs::{Mode, OFlags, open};
use rustix::io::Errno;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::Shutdown;
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::time::Duration;

const SOCKET: &str = "/doma/task/socket";
/// Pictures of the last check, for programs inside. They can't change anything there.
const PICTURES: &str = "/doma/task/pictures";
/// Names the socket for programs inside.
const VARIABLE: &str = "DOMA_TASK";
/// Edits travel as files, not over the socket.
const LONGEST_REQUEST: u64 = 16 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ShellOptions {
    /// Instead of a shell.
    pub command: Vec<String>,
    /// Lets the agent reach the internet, and with it every server on this computer that listens for connections.
    pub network: bool,
    /// Everything inside is stopped after this many seconds, and the home folder of the task is emptied.
    pub seconds: Option<u64>,
}

/// What a program inside a task can ask for. Always about this task.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "do",
    rename_all = "kebab-case",
    rename_all_fields = "kebab-case"
)]
pub enum Request {
    /// Answers with a [`RunResult`].
    Check {
        options: CheckOptions,
    },
    /// Answers with [`crate::Committed`].
    Commit {
        run: String,
        message: String,
    },
    /// Answers with [`crate::Status`].
    Status,
    /// Answers with [`crate::Inspected`].
    Inspect {
        id: String,
        control: Option<Control>,
    },
    /// Answers with the path of the new case.
    RecordCase {
        case: NewCase,
    },
    /// Downloads new dependencies and updates the lock file for them.
    Fetch,
    /// Starts a watch that goes on until `StopWatch` or until the shell ends.
    Watch,
    /// Answers with the last [`crate::WatchEvent`], or `null`.
    Watched,
    StopWatch,
}

/// One line of an answer.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Line {
    Progress(Progress),
    Done(Value),
    Error {
        code: String,
        message: String,
        result: Option<Box<RunResult>>,
    },
}

impl Line {
    fn error(error: Error) -> Line {
        Line::Error {
            code: error.code().into(),
            message: error.to_string(),
            result: match error {
                Error::DidNotPass(result) => Some(result),
                _ => None,
            },
        }
    }
}

/// For programs inside the shell of a task.
pub struct Client {
    socket: UnixStream,
}

/// The way out, if this program runs inside the shell of a task.
pub fn connect() -> Option<Result<Client>> {
    let path = std::env::var_os(VARIABLE)?;
    let socket = UnixStream::connect(&path).map_err(|error| Error::Io {
        what: "The program that opened this shell doesn't answer".into(),
        error,
    });
    Some(socket.map(|socket| Client { socket }))
}

impl Client {
    /// Waits for the answer. Dropping the connection, for example because this program is stopped, stops the work.
    pub fn ask(mut self, request: &Request, report: &mut dyn FnMut(Progress)) -> Result<Value> {
        let failed = |error: std::io::Error| Error::Io {
            what: "The program that opened this shell doesn't answer".into(),
            error,
        };
        let mut line = serde_json::to_vec(request).map_err(|error| failed(error.into()))?;
        line.push(b'\n');
        self.socket.write_all(&line).map_err(failed)?;
        for line in BufReader::new(&self.socket).lines() {
            match serde_json::from_str(&line.map_err(failed)?)
                .map_err(|error| failed(error.into()))?
            {
                Line::Progress(progress) => report(progress),
                Line::Done(value) => return Ok(value),
                Line::Error {
                    result: Some(result),
                    ..
                } => return Err(Error::DidNotPass(result)),
                Line::Error { code, message, .. } => return Err(from_code(&code, message)),
            }
        }
        Err(failed(std::io::ErrorKind::UnexpectedEof.into()))
    }
}

/// The other half of [`Error::code`].
fn from_code(code: &str, message: String) -> Error {
    match code {
        "busy" => Error::Busy(message),
        "not-found" => Error::NotFound(message),
        "unavailable" => Error::Unavailable(message),
        "keeps-changing" => Error::KeepsChanging(message),
        "cancelled" => Error::Cancelled,
        _ => Error::Refused(message),
    }
}

impl Engine {
    /// Opens a shell for a task and answers it until it ends. The caller has to ignore Ctrl+C meanwhile, because it is
    /// meant for the programs inside.
    pub fn shell(
        &self,
        task: &Task,
        options: &ShellOptions,
        cancel: &Cancel,
    ) -> Result<ExitStatus> {
        let surroundings = Surroundings::find(&self.programs, &task.worktree, cancel)?;
        let (target, room) = self.room(task)?;
        let view = self.show_git(&self.git(task)?, task)?;
        let place = self.shared(&task.task);
        make_folder(&place)?;
        let listener = listen(&place)?;
        let sandbox_room = Room {
            source: &task.worktree,
            at: &task.worktree,
            write: true,
            home: Some(&room),
            git: Some(&view),
        };
        let mut sandbox = surroundings
            .sandbox(&self.programs, &sandbox_room, &target, &self.slots, true)?
            .read(&place, "/doma/task")
            .set(VARIABLE, SOCKET)
            .set("DOMA_TASK_NAME", &task.task)
            .set(
                "TERM",
                std::env::var_os("TERM").unwrap_or_else(|| "dumb".into()),
            )
            .network(options.network)
            .terminal();
        if let Some(doma) = &self.programs.doma {
            sandbox = sandbox.read(doma, format!("{PROGRAMS}/doma"));
        }
        let mut command = options.command.clone();
        if command.is_empty() {
            let bash = which(Path::new("bash"), surroundings.path());
            command.push(bash.map_or("/bin/sh".into(), |bash| bash.display().to_string()));
        }
        // A message bus of its own, for as long as the shell lives.
        if let Some(bus) = which(Path::new("dbus-run-session"), surroundings.path()) {
            command.splice(0..0, [bus.display().to_string(), "--".into()]);
        }
        let command = sandbox.command(&command[0], &command[1..]);

        let ended = Cancel::new();
        std::thread::scope(|scope| {
            let end = &ended;
            scope.spawn(move || self.serve(&task.task, &listener, end));
            // In a thread of its own, because the limits for the network hold for a thread and all it starts.
            let deadline = options
                .seconds
                .map(|seconds| Deadline::after(Duration::from_secs(seconds)));
            let shell = scope.spawn(move || start(command, options.network, cancel, deadline));
            let status = shell.join().unwrap_or(Err(Error::Cancelled));
            ended.cancel();
            if matches!(status, Err(Error::Timeout(_))) {
                crate::places::remove_folder(&room)?;
            }
            status
        })
    }

    /// What the shell of a task can read besides its worktree.
    fn shared(&self, task: &str) -> PathBuf {
        self.places.tasks().join(task).join("socket")
    }

    /// Runs are outside, together with those of other tasks. So the pictures of a failure are copied to where programs
    /// inside can open them, and what they can do about it is another check.
    fn for_inside(&self, task: &str, result: &mut RunResult) -> Result<()> {
        let place = self.shared(task).join("pictures");
        crate::places::remove_folder(&place)?;
        make_folder(&place)?;
        for (number, failure) in result.all_failures().enumerate() {
            failure.replay = failure.replay.take().map(|_| "doma dev check".into());
            if let Some(picture) = failure.picture.take() {
                let name = format!("{number}.png");
                // One that isn't there can't be shown.
                if std::fs::copy(&picture, place.join(&name)).is_ok() {
                    failure.picture = Some(format!("{PICTURES}/{name}"));
                }
            }
        }
        Ok(())
    }

    fn serve(&self, task: &str, listener: &UnixListener, end: &Cancel) {
        let Some(signal) = end.signal() else { return };
        std::thread::scope(|scope| {
            loop {
                let mut fds = [
                    PollFd::new(listener, PollFlags::IN),
                    PollFd::new(signal, PollFlags::IN),
                ];
                match poll(&mut fds, None) {
                    Ok(_) | Err(Errno::INTR) => {}
                    Err(_) => return,
                }
                if end.is_cancelled() {
                    return;
                }
                if let Ok((socket, _)) = listener.accept() {
                    scope.spawn(move || self.answer(task, socket, end));
                }
            }
        });
    }

    fn answer(&self, task: &str, socket: UnixStream, end: &Cancel) {
        let Ok(mut out) = socket.try_clone() else {
            return;
        };
        let mut line = String::new();
        let mut from = BufReader::new((&socket).take(LONGEST_REQUEST));
        if from.read_line(&mut line).is_err() {
            return;
        }
        let mut send = |line: &Line| {
            let mut text = serde_json::to_vec(line).unwrap_or_default();
            text.push(b'\n');
            let _ = out.write_all(&text);
        };
        let request = match serde_json::from_str::<Request>(&line) {
            Ok(request) => request,
            Err(error) => {
                let error = Error::refused(format!(
                    "This isn't something that a task can ask for: {error}"
                ));
                return send(&Line::error(error));
            }
        };
        if request == Request::Watch {
            // The answer comes with the first event, and the watch goes on here until the shell ends.
            let mut answered = false;
            let watch = self.task(task).and_then(|task| {
                let mut on_event = |_: &WatchEvent| {
                    if !std::mem::replace(&mut answered, true) {
                        send(&Line::Done(Value::Null));
                        let _ = socket.shutdown(Shutdown::Both);
                    }
                };
                self.watch(&task, None, &mut on_event, end)
            });
            if !answered {
                send(&watch.map_or_else(Line::error, |()| Line::Done(Value::Null)));
            }
            return;
        }
        let cancel = Cancel::new();
        std::thread::scope(|scope| {
            // Whoever hangs up isn't interested any more. The same goes for the end of the shell.
            let (hung_up, stop) = (&socket, &cancel);
            scope.spawn(move || {
                let Some(signal) = end.signal() else { return };
                let mut fds = [
                    PollFd::new(hung_up, PollFlags::RDHUP),
                    PollFd::new(signal, PollFlags::IN),
                ];
                while let Err(Errno::INTR) = poll(&mut fds, None) {}
                stop.cancel();
            });
            let result = self.handle(task, request, &cancel, &mut |progress| {
                send(&Line::Progress(progress));
            });
            send(&result.map_or_else(Line::error, Line::Done));
            // Also wakes the thread above.
            let _ = socket.shutdown(Shutdown::Both);
        });
    }

    fn handle(
        &self,
        task: &str,
        request: Request,
        cancel: &Cancel,
        report: &mut dyn FnMut(Progress),
    ) -> Result<Value> {
        let task = self.task(task)?;
        let json = |value: serde_json::Result<Value>| {
            value.map_err(|error| Error::Io {
                what: "Can't answer".into(),
                error: error.into(),
            })
        };
        match request {
            Request::Check { options } => {
                let mut result = self.check(&task, &options, report, cancel)?;
                self.for_inside(&task.task, &mut result)?;
                json(serde_json::to_value(result))
            }
            Request::Commit { run, message } => {
                match self.commit(&task, &run, &message, report, cancel) {
                    Err(Error::DidNotPass(mut result)) => {
                        self.for_inside(&task.task, &mut result)?;
                        Err(Error::DidNotPass(result))
                    }
                    committed => json(serde_json::to_value(committed?)),
                }
            }
            Request::Status => json(serde_json::to_value(self.status(&task)?)),
            Request::Inspect { id, control } => json(serde_json::to_value(self.inspect(
                &task,
                &id,
                control.as_ref(),
            )?)),
            Request::RecordCase { case } => {
                Ok(self.record_case(&task, &case)?.display().to_string().into())
            }
            Request::Fetch => {
                self.fetch(&task, report, cancel)?;
                Ok(Value::Null)
            }
            // Has been answered already.
            Request::Watch => Ok(Value::Null),
            Request::Watched => {
                let (_, room) = self.room(&task)?;
                let home = room.join("home");
                // The pictures are in the home folder that both sides see, each under its own name.
                let inside = |path: &mut Option<String>| {
                    if let Some(path) = path
                        && let Ok(rest) = Path::new(path).strip_prefix(&home)
                    {
                        *path = Path::new(HOME).join(rest).display().to_string();
                    }
                };
                let mut event = self.watched(&task)?;
                if let Some(event) = &mut event {
                    (event.frame.iter_mut()).for_each(|frame| inside(&mut frame.picture));
                    (event.failure.iter_mut()).for_each(|failure| inside(&mut failure.picture));
                }
                json(serde_json::to_value(event))
            }
            Request::StopWatch => {
                self.stop_watch(&task.task)?;
                Ok(Value::Null)
            }
        }
    }
}

fn listen(place: &Path) -> Result<UnixListener> {
    let socket = place.join("socket");
    let _ = std::fs::remove_file(&socket);
    // The name of a socket may only have about 100 letters. The folder has a short one through this program.
    let folder: OwnedFd = open(
        place,
        OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|error| Error::writing(place)(error.into()))?;
    let short: PathBuf = format!("/proc/self/fd/{}/socket", folder.as_raw_fd()).into();
    UnixListener::bind(short).map_err(Error::writing(&socket))
}

/// Starts the shell and waits for it, on a thread that ends afterwards.
fn start(
    mut command: Command,
    network: bool,
    cancel: &Cancel,
    deadline: Option<Deadline>,
) -> Result<ExitStatus> {
    let program = PathBuf::from(command.get_program());
    if network {
        keep_from_the_session()?;
    }
    let mut child = command.spawn().map_err(Error::starting(program))?;
    wait(&mut child, cancel, deadline)
}

/// With the network of this computer come its abstract sockets, and the X server of the owner's desktop listens on
/// one. The kernel can keep a thread and everything it starts away from those.
fn keep_from_the_session() -> Result<()> {
    use landlock::{CompatLevel, Compatible, Ruleset, RulesetAttr, RulesetStatus, Scope};
    let ruleset = Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .scope(Scope::AbstractUnixSocket);
    let status = ruleset
        .and_then(|ruleset| ruleset.create())
        .and_then(|ruleset| ruleset.restrict_self());
    match status {
        Ok(status) if status.ruleset != RulesetStatus::NotEnforced => Ok(()),
        _ => Err(Error::Unavailable(
            "This kernel can't keep a program with a network away from your desktop. Use Linux 6.12 or newer with Landlock, or open the shell without a network.".into(),
        )),
    }
}
