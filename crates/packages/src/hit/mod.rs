//! Was I hit? One question for the day when the news breaks: was this version of a package ever on this computer, when, who built
//! it, and what could it read?
//!
//! [`look`] reads lock files and their whole history in Git, Cargo's cache and build folders, the reports of the build server, the
//! caches of npm, pnpm and uv, and the Nix store. It only reads, asks nobody and stays offline.
//!
//! **What it finds comes from strangers:** projects, archives and programs. So nothing here runs a program that a project names, each
//! file has a limit, and text is cleaned before it is shown. **A no must be honest.** What couldn't be read is a [gap](Answers::gaps),
//! and then the answer is never no.

mod asked;
mod built;
mod crates;
mod history;
mod keys;
mod npm;
mod programs;
mod reports;
mod sqlite;
mod store;
mod who;
mod words;

pub use asked::{Asked, IsIn, NoSense, Versions, prefix};
pub use keys::{Exposed, Key, Keys, Moved, Reach, Unprotected, Used};
pub use words::traces;

use crate::find::{self, Limits, Project};
use jiff::{Timestamp, tz::TimeZone};
use serde::Serialize;
use std::collections::{BTreeSet, HashSet};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Where to look on this computer.
#[derive(Debug, Clone)]
pub struct Places {
    pub home: PathBuf,
    /// Cargo homes. The one of the build server is among them.
    pub cargo: Vec<PathBuf>,
    /// The folder of the build server, with its reports and its cache.
    pub builds: Vec<PathBuf>,
    /// `/nix/store`
    pub store: PathBuf,
    /// `/nix/var/nix/profiles`, with a link for each version of the system.
    pub systems: PathBuf,
    pub proc: PathBuf,
    /// Folders with programs that somebody can start by their name.
    pub path: Vec<PathBuf>,
    /// `git`, or the whole path of it.
    pub git: PathBuf,
    /// After that, whatever is still open counts as not looked at.
    pub time: Duration,
    /// For the sentences.
    pub now: Timestamp,
    pub zone: TimeZone,
}

impl Places {
    /// Those of the person who asks. `None` without a home folder.
    pub fn here() -> Option<Places> {
        let var = |name: &str| {
            std::env::var_os(name)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        };
        let home = var("HOME")?;
        let state = var("DOMA_BUILD_STATE").unwrap_or_else(|| {
            var("XDG_STATE_HOME")
                .unwrap_or_else(|| home.join(".local/state"))
                .join("doma/builds")
        });
        let cache = var("DOMA_BUILD_CACHE").unwrap_or_else(|| {
            var("XDG_CACHE_HOME")
                .unwrap_or_else(|| home.join(".cache"))
                .join("doma/builds")
        });
        let mut cargo = vec![home.join(".cargo")];
        cargo.extend(var("CARGO_HOME").filter(|own| *own != cargo[0]));
        let mut path: Vec<PathBuf> =
            std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).collect();
        path.extend([home.join(".cargo/bin"), home.join(".local/bin")]);
        Some(Places {
            home,
            cargo,
            // Its cache can be below its state or in a folder of its own.
            builds: vec![state.join("cache"), state, cache],
            store: "/nix/store".into(),
            systems: "/nix/var/nix/profiles".into(),
            proc: "/proc".into(),
            path,
            git: "git".into(),
            time: Duration::from_secs(120),
            now: Timestamp::now(),
            zone: TimeZone::system(),
        })
    }
}

/// What a trace shows, from the weakest to the strongest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum What {
    /// A lock file names it. That alone runs nothing.
    #[default]
    Named,
    /// It is on the disk, or was.
    Downloaded,
    /// It was compiled, or put into a project. Its code ran if somebody then started the program or its tests.
    Built,
    /// Its build script, macro or install script ran.
    Ran,
    /// It is in a finished program.
    Program,
}

/// Where a version in a lock file is now.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Ending {
    /// This isn't about a lock file.
    #[default]
    None,
    /// The file that lies there names it.
    Still,
    /// Only the ends of these branches have it. `HEAD` is what the project shows.
    InBranches(Vec<String>),
    /// Another commit took it out.
    Replaced,
    /// The commit that had it is in no branch any more.
    Dropped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct Commit {
    pub id: String,
    pub time: Timestamp,
    /// Claude Code, if it has helped. Otherwise the author.
    pub by: String,
    pub subject: String,
}

fn is_no(value: &bool) -> bool {
    !value
}

fn is_none(value: &usize) -> bool {
    *value == 0
}

/// One place where the package is or was.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct Trace {
    /// Which of the questions this answers.
    #[serde(skip)]
    pub(crate) asked: usize,
    pub what: What,
    pub version: String,
    /// The name of the project, or of the program that it is in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// Where the project is. For a worktree, where its main folder is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<PathBuf>,
    /// Another folder with the same project, mostly made by an agent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub place: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<Timestamp>,
    /// The last that is known. Nothing if it is still like that.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<Timestamp>,
    /// `place` has it at this moment.
    pub is_there: bool,
    /// How often the build server has built it.
    #[serde(skip_serializing_if = "is_none")]
    pub times: usize,
    /// Who built it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// It was built by the build server, which shows a build nothing but the project.
    #[serde(skip_serializing_if = "is_no")]
    pub is_closed: bool,
    /// The program is installed.
    #[serde(skip_serializing_if = "is_no")]
    pub is_used: bool,
    /// The program runs now.
    #[serde(skip_serializing_if = "is_no")]
    pub is_running: bool,
    /// It runs as root, or a part of it does.
    #[serde(skip_serializing_if = "is_no")]
    pub is_root: bool,
    #[serde(skip_serializing_if = "is_no")]
    pub is_store: bool,
    #[serde(skip_serializing_if = "is_no")]
    pub is_doma: bool,
    /// The commits that brought it and took it away.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub came: Option<Commit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub went: Option<Commit>,
    #[serde(skip)]
    pub ending: Ending,
}

/// How much there was to look at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct Looked {
    pub projects: usize,
    pub locks: usize,
    /// Versions of lock files that are only in Git.
    pub old_locks: usize,
    pub crates: usize,
    pub builds: usize,
    pub reports: usize,
    pub npm: usize,
    pub store: usize,
    pub programs: usize,
    /// Versions of the system that say what Doma was built with.
    pub systems: usize,
}

/// What one place has said.
#[derive(Debug, Default)]
pub(crate) struct Part {
    traces: Vec<Trace>,
    looked: Looked,
    gaps: Vec<String>,
    unknown: Vec<String>,
    /// Projects that were fetched without their whole history.
    cut_off: Vec<String>,
    /// Those whose history is gone, such as a worktree of a repository that somebody has deleted.
    lost: Vec<String>,
}

impl Part {
    fn add(&mut self, other: Part) {
        self.traces.extend(other.traces);
        self.gaps.extend(other.gaps);
        self.unknown.extend(other.unknown);
        self.cut_off.extend(other.cut_off);
        self.lost.extend(other.lost);
        let (all, new) = (&mut self.looked, other.looked);
        for (all, new) in [
            (&mut all.projects, new.projects),
            (&mut all.locks, new.locks),
            (&mut all.old_locks, new.old_locks),
            (&mut all.crates, new.crates),
            (&mut all.builds, new.builds),
            (&mut all.reports, new.reports),
            (&mut all.npm, new.npm),
            (&mut all.store, new.store),
            (&mut all.programs, new.programs),
            (&mut all.systems, new.systems),
        ] {
            *all += new;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    Yes,
    No,
    /// Nothing was found, but a place couldn't be read.
    Unsure,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct Answer {
    pub asked: Asked,
    pub answer: Verdict,
    /// The answer in sentences, one for each line. The first begins with it.
    pub words: Vec<String>,
    pub traces: Vec<Trace>,
    #[serde(flatten)]
    pub exposed: Exposed,
    /// Folders that are projects of their own, and no worktrees.
    #[serde(skip)]
    projects: BTreeSet<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct Answers {
    pub answers: Vec<Answer>,
    pub looked: Looked,
    /// What couldn't be read, in sentences.
    pub gaps: Vec<String>,
    /// What nobody can tell from this computer, in sentences.
    pub unknown: Vec<String>,
    /// Where Doma looked, with the gaps and the unknown, one sentence for each line. A no is only honest with them.
    pub words: Vec<String>,
}

/// Looks into one place for everything that was asked.
type Look = Box<dyn FnOnce(&[Asked]) -> Part + Send>;
/// Work for the threads, with a name for whoever has to say that it wasn't done.
type Job = (String, Box<dyn FnOnce() -> Part + Send>);

/// Some threads that take one piece of work after another. They are left alone when the time is up, and end with the program.
struct Pool {
    jobs: Sender<Job>,
    done: Receiver<(String, Part)>,
    open: Vec<String>,
}

impl Pool {
    fn new() -> Pool {
        let (jobs, next) = channel::<Job>();
        let (send, done) = channel();
        let next = Arc::new(Mutex::new(next));
        let workers = std::thread::available_parallelism()
            .map_or(4, |n| n.get())
            .clamp(4, 16);
        for _ in 0..workers {
            let (next, send) = (next.clone(), send.clone());
            std::thread::spawn(move || {
                loop {
                    let job = next.lock().map(|next| next.recv());
                    let Ok(Ok((name, job))) = job else { break };
                    // A mistake of ours in one place is a gap, and no silent no.
                    let part = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
                    let part = part.unwrap_or_else(|_| Part {
                        gaps: vec![format!("Doma made a mistake while it looked at {name}.")],
                        ..Part::default()
                    });
                    if send.send((name, part)).is_err() {
                        break;
                    }
                }
            });
        }
        Pool {
            jobs,
            done,
            open: Vec::new(),
        }
    }

    fn start(&mut self, name: impl Into<String>, job: impl FnOnce() -> Part + Send + 'static) {
        let name = name.into();
        self.open.push(name.clone());
        let _ = self.jobs.send((name, Box::new(job)));
    }

    /// Waits for everything that was started, at most until then.
    fn finish(mut self, whole: &mut Part, ends: Instant) {
        while !self.open.is_empty() {
            match self
                .done
                .recv_timeout(ends.saturating_duration_since(Instant::now()))
            {
                Ok((name, part)) => {
                    if let Some(at) = self.open.iter().position(|open| *open == name) {
                        self.open.swap_remove(at);
                    }
                    whole.add(part);
                }
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {
                    let names: BTreeSet<String> = self.open.drain(..).collect();
                    for name in names {
                        whole.gaps.push(format!("Looking at {name} took too long."));
                    }
                }
            }
        }
    }
}

/// Looks everywhere for all of them at once.
pub fn look(asked: &[Asked], places: &Places, keys: &dyn Keys) -> Answers {
    let ends = Instant::now() + places.time;
    let shared: Arc<[Asked]> = asked.into();
    let mut pool = Pool::new();
    let mut whole = Part::default();

    let start = |pool: &mut Pool, name: &str, look: Look| {
        let asked = shared.clone();
        pool.start(name, move || look(&asked));
    };
    {
        let (store, path, proc) = (
            places.store.clone(),
            places.path.clone(),
            places.proc.clone(),
        );
        start(
            &mut pool,
            "programs",
            Box::new(move |asked| store::finished(asked, &store, &path, &proc)),
        );
        let store = places.store.clone();
        start(
            &mut pool,
            "the Nix store",
            Box::new(move |asked| store::sources(asked, &store)),
        );
        let systems = places.systems.clone();
        start(
            &mut pool,
            "earlier versions of Doma",
            Box::new(move |asked| store::doma(asked, &systems)),
        );
        let home = places.home.clone();
        start(
            &mut pool,
            "the caches of npm",
            Box::new(move |asked| npm::caches(asked, &home)),
        );
    }
    // The cache of the build server is no project, although it has copies of them.
    let mut skip: HashSet<PathBuf> = keys::folders(&places.home).into_iter().collect();
    // Copies of what the system was built from. `store::doma` says what is in that.
    skip.insert(places.home.join(".local/state/doma/snapshots"));
    // Home folders of virtual screens, with made-up projects for tests.
    skip.insert(places.home.join(".local/state/doma/screens"));
    // The toolchains of Rust, with the lock file of its own library.
    skip.insert(places.home.join(".rustup"));
    let mut homes: BTreeSet<PathBuf> = places.cargo.iter().cloned().collect();
    let builds: BTreeSet<PathBuf> = places
        .builds
        .iter()
        .filter_map(|folder| folder.canonicalize().ok())
        .collect();
    for folder in &builds {
        skip.insert(folder.clone());
        homes.insert(folder.join("engine"));
        let history = folder.join("history");
        start(
            &mut pool,
            "reports of the build server",
            Box::new(move |asked| reports::look(asked, &history)),
        );
        for client in crates::entries(&folder.join("clients")) {
            for tree in crates::entries(&client.join("trees")) {
                let target = tree.join("target");
                start(
                    &mut pool,
                    "folders of the build server",
                    Box::new(move |asked| built::look(asked, &target, None, true)),
                );
            }
        }
    }

    // Everything else hangs on what is in the home folder.
    let limits = Limits {
        hidden: true,
        skip,
        depth: 64,
        time: places.time / 2,
        ..Limits::default()
    };
    let mut found = find::projects(&places.home, &limits);
    if found.is_cut_off {
        whole
            .gaps
            .push("Your home folder has more in it than Doma could look through.".into());
    }
    let mut made: BTreeSet<PathBuf> = found.made.drain(..).collect();
    for home in homes.iter() {
        let (folders, projects) = crates::places(home);
        made.extend(folders.into_iter().filter(|folder| folder.is_dir()));
        for project in projects
            .into_iter()
            .filter(|project| !project.starts_with(&places.home))
        {
            found.projects.extend(find::one(&project));
        }
    }
    // Cargo homes that are somewhere else, such as that of an app in a room.
    for registry in made
        .iter()
        .filter(|folder| folder.ends_with("registry") && folder.join("cache").is_dir())
    {
        homes.extend(registry.parent().map(Path::to_owned));
    }
    for home in homes {
        start(
            &mut pool,
            "Cargo's cache",
            Box::new(move |asked| crates::look(asked, &home)),
        );
    }

    whole.looked.projects = found
        .projects
        .iter()
        .filter(|project| project.worktree_of.is_none())
        .count();
    let names: BTreeSet<String> = found
        .projects
        .iter()
        .filter(|project| project.worktree_of.is_none())
        .map(Project::name)
        .collect();
    let mut histories = HashSet::new();
    let projects: Arc<[Project]> = found.projects.into();
    for (at, project) in projects.iter().enumerate() {
        let name = asked::clean(&project.name());
        let all = projects.clone();
        start(
            &mut pool,
            &name,
            Box::new(move |asked| with_worktree(history::look_now(asked, &all[at]), &all[at])),
        );
    }
    // A history that several worktrees share is read once, for the main one if it is there.
    let mut order: Vec<usize> = (0..projects.len()).collect();
    order.sort_by_key(|at| projects[*at].worktree_of.is_some());
    for at in order {
        let name = asked::clean(&projects[at].name());
        if history::whose(&projects[at]).is_some_and(|folder| histories.insert(folder)) {
            let (all, git) = (projects.clone(), places.git.clone());
            let look = move |asked: &[Asked]| {
                let project = &all[at];
                with_worktree(history::look(asked, project, &git, ends), project)
            };
            start(&mut pool, &name, Box::new(look));
        }
    }
    for folder in made {
        let all = projects.clone();
        let is_inside = |project: &&Project| folder.starts_with(&project.folder);
        let at = projects
            .iter()
            .filter(is_inside)
            .max_by_key(|project| project.folder.as_os_str().len());
        let at = at.and_then(|project| projects.iter().position(|other| other == project));
        let name = words::place(&folder);
        let look = move |asked: &[Asked]| {
            let project = at.map(|at| &all[at]);
            let name = project.map(Project::name);
            // Of the others, only what Cargo built says something about versions.
            let part = match folder.file_name().and_then(|name| name.to_str()) {
                Some("node_modules" | "venv" | ".venv" | "site-packages") => {
                    npm::modules(asked, &folder, name)
                }
                Some("registry" | "git" | "vendor" | "bower_components" | "__pycache__") => {
                    Part::default()
                }
                _ => built::look(asked, &folder, name, false),
            };
            match project {
                Some(project) => with_worktree(part, project),
                None => part,
            }
        };
        start(&mut pool, &name, Box::new(look));
    }
    pool.finish(&mut whole, ends);
    answers(asked, whole, names, places, keys)
}

/// People know a project by its name, and not by that of a folder which an agent has made for a day.
fn with_worktree(mut part: Part, project: &Project) -> Part {
    if let Some(main) = &project.worktree_of {
        for trace in &mut part.traces {
            trace.worktree = trace.project.take();
            trace.folder = trace.folder.is_some().then(|| main.clone());
            trace.project = main
                .file_name()
                .map(|name| name.to_string_lossy().into_owned());
        }
    }
    part
}

fn answers(
    asked: &[Asked],
    whole: Part,
    projects: BTreeSet<String>,
    places: &Places,
    keys: &dyn Keys,
) -> Answers {
    let sorted = |all: Vec<String>| -> Vec<String> {
        let all: BTreeSet<String> = all
            .iter()
            .map(|text| words::short(text, &places.home))
            .collect();
        all.into_iter().collect()
    };
    let (gaps, mut unknown) = (sorted(whole.gaps), sorted(whole.unknown));
    unknown.extend(words::without_history(
        &whole.cut_off,
        "is cut off",
        "are cut off",
    ));
    unknown.extend(words::without_history(&whole.lost, "is gone", "are gone"));
    let one = |(index, asked): (usize, &Asked)| {
        let mut traces: Vec<Trace> = whole
            .traces
            .iter()
            .filter(|trace| trace.asked == index)
            .cloned()
            .collect();
        traces.sort_by(|a, b| (a.what, a.from, &a.place).cmp(&(b.what, b.from, &b.place)));
        let mut answer = Answer {
            asked: asked.clone(),
            answer: match (traces.is_empty(), gaps.is_empty()) {
                (false, _) => Verdict::Yes,
                (true, true) => Verdict::No,
                (true, false) => Verdict::Unsure,
            },
            exposed: keys::exposed(&traces, places, keys),
            traces,
            words: Vec::new(),
            projects: projects.clone(),
        };
        let words = words::lines(&answer, places.now, &places.zone);
        answer.words = words
            .iter()
            .map(|line| words::short(line, &places.home))
            .collect();
        answer
    };
    Answers {
        answers: asked.iter().enumerate().map(one).collect(),
        looked: whole.looked,
        words: words::about(asked, &whole.looked, &gaps, &unknown),
        gaps,
        unknown,
    }
}

// What every place needs.

/// Whether a word is in there, in capitals or not.
pub(crate) fn contains(content: &[u8], word: &[u8]) -> bool {
    let Some((first, rest)) = word.split_first() else {
        return true;
    };
    let (small, large) = (first.to_ascii_lowercase(), first.to_ascii_uppercase());
    memchr::memchr2_iter(small, large, content).any(|at| {
        let after = &content[at + 1..];
        after
            .get(..rest.len())
            .is_some_and(|after| after.eq_ignore_ascii_case(rest))
    })
}

/// A plain file, opened without waiting for whatever else is in its place.
pub(crate) fn plain(path: &Path) -> Option<File> {
    use rustix::fs::{Mode, OFlags};
    let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let file = File::from(rustix::fs::open(path, flags, Mode::empty()).ok()?);
    file.metadata()
        .is_ok_and(|known| known.is_file())
        .then_some(file)
}

/// The whole of a file that has at most this size.
pub(crate) fn small(path: &Path, most: u64) -> Option<Vec<u8>> {
    let mut content = Vec::new();
    plain(path)?.take(most + 1).read_to_end(&mut content).ok()?;
    (content.len() as u64 <= most).then_some(content)
}

/// The beginning of a file.
pub(crate) fn start(path: &Path, most: u64) -> Option<Vec<u8>> {
    let mut content = Vec::new();
    plain(path)?.take(most).read_to_end(&mut content).ok()?;
    Some(content)
}

pub(crate) fn clean_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

pub(crate) fn changed(path: &Path) -> Option<Timestamp> {
    Timestamp::try_from(path.symlink_metadata().ok()?.modified().ok()?).ok()
}

/// When a file came to this disk. Everything in the Nix store says that it was changed in 1970.
pub(crate) fn created(path: &Path) -> Option<Timestamp> {
    Timestamp::try_from(path.symlink_metadata().ok()?.created().ok()?).ok()
}
