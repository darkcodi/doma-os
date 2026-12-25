//! Running the case again after every edit. Newer edits cancel older work, and what arrives late is thrown away.

use crate::changes::everything;
use crate::check::{case_outcome, cases, ms};
use crate::engine::Engine;
use crate::error::{Error, Result};
use crate::git::Git;
use crate::map::{MAP, Map};
use crate::packages::Packages;
use crate::places::{Lock, make_folder, new_run_id, read_json, write_json};
use crate::plan::{Change, plan};
use crate::process::{Cancel, Deadline, Stream, run};
use crate::result::{Failure, from_compiler};
use crate::sandbox::{HOME, Sandbox};
use crate::surroundings::{Room, Surroundings};
use crate::task::Task;
use notify::{RecursiveMode, Watcher};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// One line of `doma dev watch`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct WatchEvent {
    /// Counts up with every edit.
    pub edit: u64,
    pub state: State,
    /// Identifies the programs that this edit made.
    pub build: Option<String>,
    pub run: Option<String>,
    /// The last frame there is. Look at `stale` before you believe it.
    pub frame: Option<Frame>,
    pub failure: Option<Failure>,
    /// Since the first file was saved.
    pub ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    Building,
    Running,
    Passed,
    Failed,
    /// It didn't build, so the frame shows an earlier edit.
    Stale,
    /// A newer edit has replaced this one.
    Cancelled,
}

/// A picture of what an edit did, and where it came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Frame {
    /// The screen counts its frames. A picture of a screen that is gone by now has no number.
    pub number: Option<u64>,
    pub picture: Option<String>,
    pub edit: u64,
    pub build: String,
    pub run: String,
    /// The files have changed since.
    pub stale: bool,
}

/// What a [`Runner`] is asked to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Work {
    pub edit: u64,
    pub build: String,
    pub run: String,
    pub case: Option<String>,
    /// Programs that are different now and have to be started again.
    pub programs: Vec<String>,
    /// Only colors, fonts or spacing changed. The running programs can load them again, and nothing was built.
    pub reload: bool,
}

/// What came out of it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Shown {
    pub passed: bool,
    pub frame: Option<u64>,
    pub picture: Option<String>,
    pub failure: Option<Failure>,
}

/// Puts the fixture back, starts the programs again and runs the case. The one that comes with Doma uses the command
/// on the map. A warm screen can take its place.
pub trait Runner: Sync {
    /// Should end soon after `inside` is cancelled. If it doesn't, nobody waits for it, and its result is thrown away.
    fn run(&self, work: &Work, inside: &Inside) -> Result<Shown>;
}

/// The sandbox of a task, with the worktree, the finished programs, and the home and runtime folders of its shell.
pub struct Inside<'a> {
    sandbox: Sandbox,
    map: &'a Map,
    source: &'a Path,
    room: &'a Path,
    cancel: &'a Cancel,
}

impl Inside<'_> {
    /// Where a file from the home folder in there is for everybody else. `None` if it isn't there any more.
    pub fn outside(&self, path: &str) -> Option<String> {
        let path = self
            .room
            .join("home")
            .join(Path::new(path).strip_prefix(HOME).ok()?);
        path.is_file().then(|| path.display().to_string())
    }

    /// Runs a command to its end and passes on what it prints.
    pub fn run(
        &self,
        program: &str,
        args: &[String],
        on_line: &mut dyn FnMut(&str),
    ) -> Result<ExitStatus> {
        self.lines(program, args, &mut |_, line| on_line(line))
    }

    fn lines(
        &self,
        program: &str,
        args: &[String],
        on_line: &mut dyn FnMut(Stream, &str),
    ) -> Result<ExitStatus> {
        run(
            self.sandbox.command(program, args),
            self.cancel,
            Deadline::after(LONGEST),
            on_line,
        )
    }

    pub fn cancel(&self) -> &Cancel {
        self.cancel
    }
}

const LONGEST: Duration = Duration::from_secs(30 * 60);
/// An editor writes a file in several steps. It is one edit if it is quiet afterwards for this long.
const QUIET: Duration = Duration::from_millis(40);
/// Whatever writes all the time still counts as an edit now and then.
const PATIENCE: Duration = Duration::from_millis(400);

/// Uses the command for cases on the map.
struct ByCommand;

impl Runner for ByCommand {
    fn run(&self, work: &Work, inside: &Inside) -> Result<Shown> {
        let Some(case) = &work.case else {
            return Ok(Shown {
                passed: true,
                ..Shown::default()
            });
        };
        let cases = &inside.map.cases;
        let command = match work.reload && !cases.reload.is_empty() {
            true => &cases.reload,
            false => &cases.command,
        };
        let command: Vec<String> = command
            .iter()
            .map(|arg| arg.replace("{case}", case))
            .collect();
        let Some((program, args)) = command.split_first() else {
            return Err(Error::refused(format!(
                "Doma doesn't know how to run the case {case}. Add a command to [cases] in {MAP}."
            )));
        };
        let (mut out, mut err) = (String::new(), String::new());
        let status = inside.lines(program, args, &mut |stream, line| {
            let text = if stream == Stream::Out {
                &mut out
            } else {
                &mut err
            };
            text.push_str(line);
            text.push('\n');
        })?;
        /// A warm screen says what it shows. `doma test` leaves a folder with the last picture of the case.
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Picture {
            frame: Option<u64>,
            picture: Option<String>,
            cases: Vec<Left>,
        }
        #[derive(Deserialize)]
        struct Left {
            folder: Option<String>,
        }
        let last = out.lines().last().unwrap_or_default();
        let picture: Picture = serde_json::from_str(&out)
            .or_else(|_| serde_json::from_str(last))
            .unwrap_or_default();
        let left = picture.cases.into_iter().rev().find_map(|case| {
            let folder = case.folder?;
            Some(format!("{folder}/pictures/last.png"))
        });
        // Every edit has a snapshot with the whole source in it, and nobody needs it any more. In the sandbox, because a
        // link in the home folder could lead anywhere outside.
        let clean = "cd \"$DOMA_STATE/snapshots\" 2> /dev/null && chmod -R u+w . && rm -rf ./*";
        inside.run("sh", &["-c".into(), clean.into()], &mut |_| {})?;
        let mut found = case_outcome(inside.source, inside.map, case, status, &out, &err).found;
        if let Some(failure) = &mut found.failure {
            failure.picture = failure
                .picture
                .take()
                .and_then(|path| inside.outside(&path));
        }
        Ok(Shown {
            passed: found.passed,
            frame: picture.frame,
            picture: (picture.picture.or(left)).and_then(|path| inside.outside(&path)),
            failure: found.failure,
        })
    }
}

enum Message {
    /// Something in the worktree was touched.
    Files,
    /// Cargo or the case begins.
    Now {
        edit: u64,
        state: State,
    },
    Done {
        edit: u64,
        outcome: Box<Outcome>,
    },
    Stop,
    Broken(notify::Error),
}

enum Outcome {
    NotBuilt(Failure),
    Shown(Shown),
    Error(Error),
}

/// The edit that is being worked on, or that was the last one.
struct Current {
    edit: u64,
    tree: String,
    build: String,
    run: String,
    since: Instant,
    cancel: Cancel,
    finished: bool,
}

/// What Cargo said last time. Most edits don't change it.
#[derive(Default)]
struct Known {
    key: String,
    packages: Packages,
    surroundings: Option<Surroundings>,
}

/// What every edit is worked on with.
struct Bench<'a> {
    engine: &'a Engine,
    task: &'a Task,
    git: &'a Git,
    runner: &'a dyn Runner,
    known: Mutex<Known>,
    target: PathBuf,
    room: PathBuf,
    view: PathBuf,
}

impl Engine {
    /// Watches the worktree until it is cancelled or [`Engine::stop_watch`] is called. Runs the case once at the
    /// beginning. `runner` replaces the command on the map.
    pub fn watch(
        &self,
        task: &Task,
        runner: Option<&dyn Runner>,
        on_event: &mut dyn FnMut(&WatchEvent),
        cancel: &Cancel,
    ) -> Result<()> {
        let place = self.watch_folder(&task.task);
        make_folder(&place.join("control"))?;
        let lock = Lock::try_take(&place.join("lock"))?;
        let _lock = lock
            .ok_or_else(|| Error::Busy(format!("Somebody is watching {} already.", task.task)))?;
        let stop = place.join("control/stop");
        let log_path = place.join("events.jsonl");
        let mut log = fs::File::create(&log_path).map_err(Error::writing(&log_path))?;
        let last = place.join("last.json");
        let _ = fs::remove_file(&last);
        let mut tell = |event: &WatchEvent| -> Result<()> {
            let mut line = serde_json::to_vec(event)
                .map_err(|error| Error::writing(&log_path)(error.into()))?;
            line.push(b'\n');
            log.write_all(&line).map_err(Error::writing(&log_path))?;
            write_json(&last, event)?;
            on_event(event);
            Ok(())
        };

        let git = self.git(task)?;
        let index_folder = place.join("index");
        crate::places::remove_folder(&index_folder)?;
        make_folder(&index_folder)?;
        let index = index_folder.join("index");
        let (target, room) = self.room(task)?;
        let bench = Bench {
            engine: self,
            task,
            git: &git,
            runner: runner.unwrap_or(&ByCommand),
            known: Mutex::default(),
            target,
            room,
            view: self.show_git(&git, task)?,
        };

        let (sender, receiver) = mpsc::channel();
        let files = sender.clone();
        let stop_file = stop.clone();
        let config = notify::Config::default().with_follow_symlinks(false);
        let watching = |error: notify::Error| Error::Io {
            what: format!("Can't watch {}", task.worktree.display()),
            error: std::io::Error::other(error),
        };
        let handler = move |event: notify::Result<notify::Event>| {
            let message = match event {
                Ok(event) if event.kind.is_access() => return,
                Ok(event) if event.paths.contains(&stop_file) => Message::Stop,
                Ok(_) => Message::Files,
                Err(error) => Message::Broken(error),
            };
            // Nobody listens any more once the watch has ended.
            let _ = files.send(message);
        };
        let mut watcher = notify::RecommendedWatcher::new(handler, config).map_err(watching)?;
        watcher
            .watch(&task.worktree, RecursiveMode::Recursive)
            .map_err(watching)?;
        watcher
            .watch(&place.join("control"), RecursiveMode::NonRecursive)
            .map_err(watching)?;

        // Somebody may have been quicker than the watcher.
        if stop.exists() {
            let _ = sender.send(Message::Stop);
        }

        // Ends with the scope, whatever happens in there.
        let ended = Cancel::new();
        std::thread::scope(|scope| {
            let stopper = sender.clone();
            let end = &ended;
            scope.spawn(move || {
                wait_for_either(cancel, end);
                let _ = stopper.send(Message::Stop);
            });
            let mut current: Option<Current> = None;
            let mut frame: Option<Frame> = None;
            let mut shown: Option<String> = None;
            let mut quiet: Option<(Instant, Instant)> = Some((Instant::now(), Instant::now()));
            let result = loop {
                let message = match quiet {
                    None => receiver.recv().unwrap_or(Message::Stop),
                    Some((end, _)) => match receiver
                        .recv_timeout(end.saturating_duration_since(Instant::now()))
                    {
                        Ok(message) => message,
                        Err(RecvTimeoutError::Disconnected) => Message::Stop,
                        Err(RecvTimeoutError::Timeout) => {
                            let since = quiet.take().map_or_else(Instant::now, |(_, first)| first);
                            let next = look(
                                &bench,
                                &index,
                                since,
                                &mut current,
                                &mut frame,
                                &shown,
                                &mut tell,
                            );
                            match next {
                                Ok(None) => {}
                                Ok(Some(work)) => {
                                    let (bench, sender) = (&bench, sender.clone());
                                    scope.spawn(move || bench.work_on(work, &sender));
                                }
                                Err(error) => break Err(error),
                            }
                            continue;
                        }
                    },
                };
                let told = match message {
                    Message::Stop => break Ok(()),
                    Message::Broken(error) => break Err(watching(error)),
                    Message::Files => {
                        let now = Instant::now();
                        let first = quiet.map_or(now, |(_, first)| first);
                        quiet = Some(((now + QUIET).min(first + PATIENCE), first));
                        Ok(())
                    }
                    Message::Now { edit, state } => match &current {
                        Some(now) if now.edit == edit => tell(&now.event(state, &frame, None)),
                        _ => Ok(()),
                    },
                    Message::Done { edit, outcome } => match &mut current {
                        // Late. A newer edit has taken over.
                        Some(now) if now.edit != edit => Ok(()),
                        None => Ok(()),
                        Some(now) => {
                            // An edit may have been made while this one was built, and its message is still on the way.
                            match everything(
                                &git,
                                &self.tip(&git, task).unwrap_or_default(),
                                &index,
                            ) {
                                Ok(tree) if tree != now.tree => {
                                    quiet = quiet.or(Some((Instant::now(), Instant::now())));
                                    Ok(())
                                }
                                Err(error) => Err(error),
                                Ok(_) => now.finish(*outcome, &mut frame, &mut shown, &mut tell),
                            }
                        }
                    },
                };
                if let Err(error) = told {
                    break Err(error);
                }
            };
            if let Some(now) = &current {
                now.cancel.cancel();
            }
            ended.cancel();
            let _ = fs::remove_file(&stop);
            result
        })
    }

    /// The last thing a watch has said, if one is running.
    pub fn watched(&self, task: &Task) -> Result<Option<WatchEvent>> {
        let place = self.watch_folder(&task.task);
        if !place.is_dir() || Lock::try_take(&place.join("lock"))?.is_some() {
            return Ok(None);
        }
        read_json(&place.join("last.json"))
    }

    /// Ends the watch of a task and waits until everything it had started is gone.
    pub fn stop_watch(&self, name: &str) -> Result<()> {
        let place = self.watch_folder(name);
        if !place.join("control").is_dir() {
            return Ok(());
        }
        if Lock::try_take(&place.join("lock"))?.is_none() {
            let stop = place.join("control/stop");
            fs::write(&stop, "").map_err(Error::writing(&stop))?;
            let _lock = Lock::take(&place.join("lock"))?;
            // It may have ended just before, and the next one must not stop because of this.
            let _ = fs::remove_file(&stop);
        }
        Ok(())
    }

    /// Every event of the watch, one JSON object per line.
    pub fn watch_log(&self, task: &Task) -> PathBuf {
        self.watch_folder(&task.task).join("events.jsonl")
    }

    fn watch_folder(&self, task: &str) -> PathBuf {
        self.places.tasks().join(task).join("watch")
    }

    /// Where a task builds while somebody works on it, and the home and runtime folders of its shell.
    pub(crate) fn room(&self, task: &Task) -> Result<(PathBuf, PathBuf)> {
        let place = self.places.tasks().join(&task.task);
        let (target, room) = (place.join("target"), place.join("room"));
        for folder in [target.clone(), room.join("home"), room.join("runtime")] {
            make_folder(&folder)?;
        }
        Ok((target, room))
    }
}

/// Something to build and show.
struct Order {
    edit: u64,
    tree: String,
    /// The tree that the running programs were made from.
    shown: Option<String>,
    build: String,
    run: String,
    cancel: Cancel,
}

/// Compares the worktree with the last edit. If it is different, that is a new edit.
fn look(
    bench: &Bench,
    index: &Path,
    since: Instant,
    current: &mut Option<Current>,
    frame: &mut Option<Frame>,
    shown: &Option<String>,
    tell: &mut dyn FnMut(&WatchEvent) -> Result<()>,
) -> Result<Option<Order>> {
    let tip = bench.engine.tip(bench.git, bench.task)?;
    let tree = everything(bench.git, &tip, index)?;
    if current.as_ref().is_some_and(|now| now.tree == tree) {
        return Ok(None);
    }
    if let Some(frame) = frame {
        frame.stale = true;
    }
    if let Some(old) = current.as_ref().filter(|old| !old.finished) {
        old.cancel.cancel();
        tell(&old.event(State::Cancelled, frame, None))?;
    }
    let now = Current {
        edit: current.as_ref().map_or(1, |old| old.edit + 1),
        build: crate::hash(&[tree.as_bytes(), b"watch"])[..12].into(),
        tree,
        run: new_run_id()?,
        since,
        cancel: Cancel::new(),
        finished: false,
    };
    let order = Order {
        edit: now.edit,
        tree: now.tree.clone(),
        shown: shown.clone(),
        build: now.build.clone(),
        run: now.run.clone(),
        cancel: now.cancel.clone(),
    };
    *current = Some(now);
    Ok(Some(order))
}

impl Current {
    fn event(&self, state: State, frame: &Option<Frame>, failure: Option<Failure>) -> WatchEvent {
        WatchEvent {
            edit: self.edit,
            state,
            build: (state != State::Stale).then(|| self.build.clone()),
            run: matches!(state, State::Running | State::Passed | State::Failed)
                .then(|| self.run.clone()),
            frame: frame.clone(),
            failure,
            ms: ms(self.since),
        }
    }

    fn finish(
        &mut self,
        outcome: Outcome,
        frame: &mut Option<Frame>,
        shown: &mut Option<String>,
        tell: &mut dyn FnMut(&WatchEvent) -> Result<()>,
    ) -> Result<()> {
        self.finished = true;
        match outcome {
            Outcome::NotBuilt(failure) => {
                tell(&WatchEvent {
                    run: None,
                    ..self.event(State::Failed, frame, Some(failure))
                })?;
                // Whatever is on the screen shows an earlier edit.
                match frame {
                    Some(_) => tell(&self.event(State::Stale, frame, None)),
                    None => Ok(()),
                }
            }
            Outcome::Shown(result) => {
                *shown = Some(self.tree.clone());
                if result.frame.is_some() || result.picture.is_some() {
                    *frame = Some(Frame {
                        number: result.frame,
                        picture: result.picture,
                        edit: self.edit,
                        build: self.build.clone(),
                        run: self.run.clone(),
                        stale: false,
                    });
                }
                let state = if result.passed {
                    State::Passed
                } else {
                    State::Failed
                };
                tell(&self.event(state, frame, result.failure))
            }
            Outcome::Error(error) => {
                let failure = Failure {
                    name: "doma dev watch".into(),
                    code: error.code().into(),
                    message: error.to_string(),
                    ..Failure::default()
                };
                tell(&self.event(State::Failed, frame, Some(failure)))
            }
        }
    }
}

impl Bench<'_> {
    fn work_on(&self, order: Order, sender: &Sender<Message>) {
        let edit = order.edit;
        let outcome = self
            .build_and_show(&order, sender)
            .unwrap_or_else(Outcome::Error);
        let outcome = Box::new(outcome);
        let _ = sender.send(Message::Done { edit, outcome });
    }

    fn build_and_show(&self, order: &Order, sender: &Sender<Message>) -> Result<Outcome> {
        let (engine, git, tree) = (self.engine, self.git, order.tree.as_str());
        let map = match git.file(tree, MAP)? {
            Some(text) => Map::read(&String::from_utf8_lossy(&text))?,
            None => Map::default(),
        };
        let (packages, surroundings) = match self.packages(order)? {
            Ok(found) => found,
            Err(failure) => return Ok(Outcome::NotBuilt(failure)),
        };
        let files = match &order.shown {
            Some(shown) => git.changed(shown, tree)?,
            None => Vec::new(),
        };
        let lock = |tree: &str| -> Result<Option<String>> {
            Ok(git
                .file(tree, "Cargo.lock")?
                .map(|text| String::from_utf8_lossy(&text).into_owned()))
        };
        let plan = plan(&Change {
            everything: order.shown.is_none().then_some("This is the first time"),
            files: &files,
            packages: &packages,
            map: &map,
            cases: &cases(git, tree, &map)?,
            locks: (
                order.shown.as_deref().map(lock).transpose()?.flatten(),
                lock(tree)?,
            ),
            case: self.task.case.as_deref(),
            failed: &[],
        })?;
        order.cancel.check()?;

        let room = Room {
            source: &self.task.worktree,
            at: &self.task.worktree,
            write: true,
            home: Some(&self.room),
            git: Some(&self.view),
        };
        let sandbox =
            surroundings.sandbox(&engine.programs, &room, &self.target, &engine.slots, true)?;
        // Running programs load a color by themselves, even if a check would test some package for it.
        let reload = plan.reload && order.shown.is_some();
        // Only the programs that the case uses, if the map knows them.
        let used: Option<BTreeSet<&str>> = self
            .task
            .case
            .as_deref()
            .and_then(|case| map.used_by_case(case));
        let affected = packages.iter().filter(|package| {
            !reload
                && plan.packages.contains(&package.name)
                && !package.programs.is_empty()
                && used
                    .as_ref()
                    .is_none_or(|used| used.contains(package.name.as_str()))
        });
        let affected: Vec<_> = affected.collect();
        if !affected.is_empty() {
            let _ = sender.send(Message::Now {
                edit: order.edit,
                state: State::Building,
            });
            let mut args: Vec<String> = ["build", "--locked", "--bins"].map(Into::into).into();
            args.extend(
                affected
                    .iter()
                    .flat_map(|package| ["--package".into(), package.name.clone()]),
            );
            let mut err = String::new();
            let command = sandbox.command("cargo", &args);
            let status = run(
                command,
                &order.cancel,
                Deadline::after(LONGEST),
                &mut |_, line| {
                    err.push_str(line);
                    err.push('\n');
                },
            )?;
            if !status.success() {
                return Ok(Outcome::NotBuilt(from_compiler("cargo build", &err)));
            }
        }
        let _ = sender.send(Message::Now {
            edit: order.edit,
            state: State::Running,
        });
        let work = Work {
            edit: order.edit,
            build: order.build.clone(),
            run: order.run.clone(),
            case: self.task.case.clone(),
            programs: affected
                .iter()
                .flat_map(|package| package.programs.clone())
                .collect(),
            reload,
        };
        let inside = Inside {
            // Not where `doma test` in the shell of the task keeps its own.
            sandbox: sandbox.set("DOMA_STATE", format!("{HOME}/.local/state/doma-watch")),
            map: &map,
            source: &self.task.worktree,
            room: &self.room,
            cancel: &order.cancel,
        };
        Ok(Outcome::Shown(self.runner.run(&work, &inside)?))
    }

    /// Asks Cargo only if a manifest, a lock file or the toolchain has changed.
    fn packages(&self, order: &Order) -> Result<Result<(Packages, Surroundings), Failure>> {
        let list = ["ls-tree", "-r", "--full-tree", &order.tree];
        let files = self.git.call("list the files").args(list).text()?;
        let matters = |line: &&str| {
            let path = line.rsplit('\t').next().unwrap_or_default();
            let name = path.rsplit('/').next().unwrap_or_default();
            matches!(
                name,
                "Cargo.toml" | "Cargo.lock" | "rust-toolchain.toml" | "flake.nix" | "flake.lock"
            )
        };
        let programs = files.lines().filter_map(|line| line.rsplit('\t').next());
        let programs =
            programs.filter(|path| path.ends_with("src/main.rs") || path.contains("src/bin/"));
        let key: Vec<&str> = files.lines().filter(matters).chain(programs).collect();
        let key = key.join("\n");
        {
            let known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(surroundings) = known.surroundings.as_ref().filter(|_| known.key == key) {
                return Ok(Ok((known.packages.clone(), surroundings.clone())));
            }
        }
        let source = &self.task.worktree;
        let surroundings = Surroundings::find(&self.engine.programs, source, &order.cancel)?;
        let packages = match self.engine.packages(&surroundings, source, &order.cancel)? {
            Ok(packages) => packages,
            Err(failure) => return Ok(Err(failure)),
        };
        *self.known.lock().unwrap_or_else(PoisonError::into_inner) = Known {
            key,
            packages: packages.clone(),
            surroundings: Some(surroundings.clone()),
        };
        Ok(Ok((packages, surroundings)))
    }
}

fn wait_for_either(one: &Cancel, other: &Cancel) {
    use rustix::event::{PollFd, PollFlags, poll};
    let signals: Vec<_> = [one, other]
        .into_iter()
        .filter_map(Cancel::signal)
        .collect();
    while !one.is_cancelled() && !other.is_cancelled() {
        let mut fds: Vec<_> = signals
            .iter()
            .map(|signal| PollFd::new(*signal, PollFlags::IN))
            .collect();
        match poll(&mut fds, None) {
            Ok(_) | Err(rustix::io::Errno::INTR) => {}
            Err(_) => return,
        }
    }
}

impl WatchEvent {
    /// Whether the files as they are now have passed.
    pub fn passed(&self) -> bool {
        self.state == State::Passed && self.frame.as_ref().is_none_or(|frame| !frame.stale)
    }
}
