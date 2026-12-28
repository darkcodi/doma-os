//! `doma test` and `doma replay`: a profile and a Doma build together, and a case against them (docs/TESTING.md).

use crate::builds::{self, Build};
use crate::error::{Error, Result};
use crate::nix;
use crate::output::{Said, line, note};
use crate::paths;
use doma_bus::SessionProxy;
use doma_screens::protocol::Action;
use doma_screens::replay::Replay;
use doma_screens::{
    Case, Cases, Check, Code, Fixture, Frozen, Keep, LiveScreen, Outside, Refusal, RunDifference,
    RunResult, Runner, RunsOn, Screens, compare_runs,
};
use doma_snapshot::{Computer, DOMA_SOURCE, Options, Snapshot, Source, parse_source, resolve_with};
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};
use tempfile::TempDir;

#[derive(Debug, Clone, clap::Args)]
pub struct Test {
    /// The profile: a file, folder, bundle, repository or link. The one of each fixture, unless given
    profile: Option<String>,
    /// Compile Doma from this folder, with edits that aren't committed. Otherwise the build that the profile names runs
    #[arg(long, value_name = "FOLDER")]
    source: Option<PathBuf>,
    /// A new file in that folder that Git doesn't track yet
    #[arg(long, value_name = "FILE", requires = "source")]
    include: Vec<PathBuf>,
    /// On a virtual screen. This is what happens unless you say --vm
    #[arg(long, conflicts_with = "vm")]
    screen: bool,
    /// In a clean virtual machine, for anything about starting and keeping files
    #[arg(long)]
    vm: bool,
    /// One of the computers in the profile. Otherwise only what they have in common counts
    #[arg(long, value_name = "COMPUTER", requires = "profile")]
    host: Option<String>,
    /// Test again after every edit, until you press Ctrl+C
    #[arg(long)]
    watch: bool,
    /// Such as explorer.persistence, or explorer for all in that folder. All, unless given
    #[arg(long, value_name = "CASE")]
    case: Vec<String>,
    /// Say what is different from an earlier run, by its ID
    #[arg(long, value_name = "RUN")]
    against: Option<String>,
    /// Screens that stay open for a look, until the same is tested again
    #[arg(long, value_name = "WHICH", default_value = "failed")]
    keep: KeepOpen,
    /// How often a case that fails is tried again. The first failure stays on record
    #[arg(long, value_name = "TIMES", default_value_t = 0)]
    retries: u32,
    #[command(flatten)]
    options: builds::Options,
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
enum KeepOpen {
    None,
    Failed,
    All,
}

#[derive(Debug, clap::Args)]
pub struct Again {
    /// The bundle of a failure, such as amber-failure.doma
    file: PathBuf,
    /// Compile the programs from the source in the bundle. Its build scripts run as you, so know who sent it
    #[arg(long)]
    rebuild: bool,
    /// Keep the screen open for a look
    #[arg(long)]
    keep: bool,
    #[command(flatten)]
    options: builds::Options,
}

/// Ends work early: a newer edit is there.
#[derive(Debug, Clone, Default)]
struct Stop(Arc<Mutex<Stopping>>);

#[derive(Debug, Default)]
struct Stopping {
    stopped: bool,
    /// The group of processes that is compiling.
    compiling: Option<u32>,
}

impl Stop {
    fn is_set(&self) -> bool {
        self.lock().stopped
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Stopping> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn set(&self) {
        let mut state = self.lock();
        state.stopped = true;
        if let Some(group) = state.compiling.take() {
            end_group(group);
        }
    }

    /// Waits for a child that `set` can end.
    fn wait(&self, child: &mut Child) -> std::io::Result<std::process::ExitStatus> {
        {
            let mut state = self.lock();
            match state.stopped {
                true => end_group(child.id()),
                false => state.compiling = Some(child.id()),
            }
        }
        let status = child.wait();
        self.lock().compiling = None;
        status
    }
}

fn end_group(id: u32) {
    if let Some(group) = rustix::process::Pid::from_raw(id.cast_signed()) {
        let _ = rustix::process::kill_process_group(group, rustix::process::Signal::TERM);
    }
}

fn cancelled() -> Error {
    Error::new("cancelled", "A newer edit has replaced this one.")
}

pub fn test(args: &Test) -> Result<Said> {
    if args.vm {
        if args.watch {
            return Err(Error::new(
                "unsupported",
                "A VM takes too long for every edit. Use --screen with --watch, and --vm at the end.",
            ));
        }
        return crate::vm::test(crate::vm::Wanted {
            profile: args.profile.as_deref(),
            source: args.source.as_deref(),
            new_files: &args.include,
            host: args.host.as_deref(),
            cases: &args.case,
        });
    }
    if args.watch {
        return watch(args);
    }
    let result = once(args, &cases(args)?, &BTreeMap::new(), &Stop::default())?;
    let differences = match &args.against {
        Some(run) => Some(compare(&result, run)?),
        None => None,
    };
    let mut whole = serde_json::to_value(&result).unwrap_or_default();
    if let Some(differences) = differences {
        whole["against"] = json!({"run": args.against, "cases": differences});
    }
    Ok(Said::new(&whole, "").exit(u8::from(!result.passed)))
}

/// The folder with cases and fixtures. A source folder has its own.
fn tests(args: &Test) -> Result<PathBuf> {
    let mut options = args.options.clone();
    if options.tests.is_none()
        && let Some(source) = &args.source
        && source.join("tests/fixtures").is_dir()
    {
        options.tests = Some(source.clone());
    }
    options.tests()
}

fn cases(args: &Test) -> Result<Vec<Case>> {
    let folder = tests(args)?.join("cases");
    if !folder.is_dir() {
        return Err(Error::not_found(format!(
            "There are no cases in {}.",
            folder.display()
        )));
    }
    let all = Cases::find(&folder)?;
    let every: Vec<String> = all.names().map(String::from).collect();
    let mut chosen: BTreeMap<String, Case> = BTreeMap::new();
    let wanted = if args.case.is_empty() {
        &every
    } else {
        &args.case
    };
    for name in wanted {
        let known = every.iter().any(|case| {
            case == name
                || case
                    .strip_prefix(name)
                    .is_some_and(|rest| rest.starts_with('.'))
        });
        let found = all.select(name).map_err(|error| match known {
            true => Error::from(error),
            false => Error::not_found(error.to_string()),
        })?;
        chosen.extend(found.into_iter().map(|case| (case.name.clone(), case)));
    }
    // A single one by name gets its own words. In a folder, those for a VM wait for one.
    if chosen.len() > 1 {
        let vm: Vec<String> = chosen
            .values()
            .filter(|case| !case.runs.contains(&RunsOn::Screen))
            .map(|case| case.name.clone())
            .collect();
        if !vm.is_empty() && vm.len() < chosen.len() {
            note(&format!(
                "These run only in a VM and are left out: {}.",
                vm.join(", ")
            ));
            chosen.retain(|name, _| !vm.contains(name));
        }
        if args.profile.is_some() {
            leave_out_those_with_a_profile(&mut chosen, &folder.with_file_name("fixtures"))?;
        }
    }
    Ok(chosen.into_values().collect())
}

/// A case may count on what the profile of its fixture says, such as a folder that is kept already. With the
/// profile of a snapshot instead, it would fail without a defect anywhere.
fn leave_out_those_with_a_profile(
    chosen: &mut BTreeMap<String, Case>,
    fixtures: &Path,
) -> Result<()> {
    let mut own = Vec::new();
    for case in chosen.values() {
        if says_something(
            &Fixture::named(fixtures, &case.fixture)?
                .folder
                .join("profile"),
        ) {
            own.push(case.name.clone());
        }
    }
    if own.is_empty() {
        return Ok(());
    }
    if own.len() == chosen.len() {
        return Err(Error::refused(
            "All of these cases need the profile of their own fixture. Leave out the profile, or choose other cases.",
        ));
    }
    note(&format!(
        "These need the profile of their own fixture and are left out: {}.",
        own.join(", ")
    ));
    chosen.retain(|name, _| !own.contains(name));
    Ok(())
}

/// Whether the profile in this folder has more than a name, or is missing on purpose.
fn says_something(profile: &Path) -> bool {
    let more = fs::read_dir(profile).map_or(0, |files| files.count()) > 1;
    let text = fs::read_to_string(profile.join("doma.toml")).unwrap_or_default();
    let table: toml::Table = text.parse().unwrap_or_default();
    let plain = |key: &String| ["schema", "name", "build"].contains(&key.as_str());
    more || table.is_empty() || !table.keys().all(plain)
}

/// Builds, freezes and runs, once.
fn once(
    args: &Test,
    cases: &[Case],
    environment: &BTreeMap<String, String>,
    stop: &Stop,
) -> Result<RunResult> {
    let source = args.source.as_deref().map(paths::absolute).transpose()?;
    let given = match &args.profile {
        Some(profile) => {
            let computer = args
                .host
                .as_deref()
                .map_or(Computer::Common, Computer::Named);
            let profile = from(profile)?;
            Some(freeze(
                &profile,
                computer,
                source.as_deref(),
                &args.include,
            )?)
        }
        None => None,
    };
    // A release brings no source along. It is what this command belongs to.
    let named = given.as_ref().map(|given| given.folder.join(DOMA_SOURCE));
    let named = named.filter(|named| named.is_dir() && !args.options.is_chosen());
    let build = match (&source, named) {
        (Some(source), _) => compile(source, stop)?,
        (None, Some(named)) => built_by_nix(&nix::program(), &named, stop)?,
        (None, None) => args.options.build()?,
    };
    if stop.is_set() {
        return Err(cancelled());
    }
    let tests = tests(args)?;
    let mut fixtures = tests.join("fixtures");
    let names: BTreeSet<&str> = cases.iter().map(|case| case.fixture.as_str()).collect();
    let scratch = tempfile::tempdir().map_err(Error::writing(&std::env::temp_dir()))?;
    let snapshot = match (given, names.first()) {
        (Some(snapshot), _) => {
            fixtures = with_profile(&fixtures, &names, &snapshot, &scratch)?;
            Some(snapshot)
        }
        // With several fixtures there are several profiles, and no single one was tested.
        (None, Some(only)) if names.len() == 1 => {
            let fixture = Fixture::named(&fixtures, only)?;
            let profile = fixture.folder.join("profile");
            match profile.join("doma.toml").is_file() {
                true => {
                    let known = doma_profile::Profile::load(&profile, None)?.computers();
                    let this = &fixture.settings.computer;
                    let computer = match known.contains(this) {
                        true => Computer::Named(this),
                        false => Computer::Common,
                    };
                    let from = Source::Folder {
                        path: profile,
                        entry: None,
                    };
                    Some(freeze(&from, computer, source.as_deref(), &args.include)?)
                }
                false => None,
            }
        }
        _ => None,
    };
    // What the same command has left open the last time has been looked at by now.
    let kept = kept_by(args);
    end_screens(KEPT, &kept);
    let mut environment = environment.clone();
    environment.insert(KEPT.into(), kept);
    let runner = Runner {
        screens: Screens::of_this_user()?,
        fixtures,
        pictures: tests.join("pictures"),
        runs: runs()?,
        programs: vec![build.programs],
        compositor: build.compositor,
        build: Some(build.id),
        snapshot: snapshot.map(|snapshot| Frozen {
            id: snapshot.id,
            folder: snapshot.folder,
        }),
        // Edits to the source are in the snapshot, together with the rest of it.
        source: None,
        displays: Vec::new(),
        sandbox: args.options.sandbox(),
        network: args.options.network,
        environment,
        retries: args.retries,
        keep: match args.keep {
            KeepOpen::None => Keep::None,
            KeepOpen::Failed => Keep::Failed,
            KeepOpen::All => Keep::All,
        },
    };
    let result = runner.run_with(cases, &mut Desktop);
    if stop.is_set() {
        return Err(cancelled());
    }
    Ok(result?)
}

pub fn runs() -> Result<PathBuf> {
    Ok(paths::state()?.join("runs"))
}

/// `run-20261224T140500Z-3f2a`, as every other run is called.
pub fn new_run() -> Result<String> {
    let mut random = [0u8; 2];
    rustix::rand::getrandom(&mut random, rustix::rand::GetRandomFlags::empty())
        .map_err(|e| Error::failed(format!("There are no random numbers: {e}.")))?;
    let now = jiff::Timestamp::now().strftime("%Y%m%dT%H%M%SZ");
    Ok(format!("run-{now}-{:02x}{:02x}", random[0], random[1]))
}

pub fn from(profile: &str) -> Result<Source> {
    Ok(parse_source(&paths::source(profile)?)?)
}

impl From<doma_snapshot::Error> for Error {
    fn from(error: doma_snapshot::Error) -> Error {
        use doma_snapshot::Error as E;
        match error {
            E::Profile(problems) => problems.into(),
            E::ChooseComputer(_) => Error::new("choose-computer", error.to_string()),
            E::Source(message) => Error::refused(message),
            E::Io { .. } => Error::failed(error.to_string()),
        }
    }
}

pub fn freeze(
    source: &Source,
    computer: Computer<'_>,
    doma: Option<&Path>,
    new_files: &[PathBuf],
) -> Result<Snapshot> {
    let build = doma.map(|folder| folder.to_string_lossy().into_owned());
    let options = Options {
        computer,
        build: build.as_deref(),
        new_files,
        ..Options::default()
    };
    Ok(resolve_with(
        source,
        &paths::state()?.join("snapshots"),
        &options,
    )?)
}

/// The fixtures that these cases use, each with the frozen profile in place of its own.
fn with_profile(
    fixtures: &Path,
    names: &BTreeSet<&str>,
    snapshot: &Snapshot,
    scratch: &TempDir,
) -> Result<PathBuf> {
    // The setup holds everything a profile says for one computer, so it is a profile itself.
    let text = toml::to_string_pretty(&snapshot.setup).map_err(|e| Error::failed(e.to_string()))?;
    for name in names {
        let fixture = Fixture::named(fixtures, name)?;
        let folder = scratch.path().join(name);
        let profile = folder.join("profile");
        make(&profile)?;
        let mut settings = toml::Table::try_from(&fixture.settings)
            .map_err(|e| Error::failed(format!("The fixture {name} can't be copied: {e}.")))?;
        if let Some(computer) = &snapshot.computer {
            settings.insert("computer".into(), computer.clone().into());
        }
        write(
            &folder.join("fixture.toml"),
            settings.to_string().as_bytes(),
        )?;
        write(&profile.join("doma.toml"), text.as_bytes())?;
        for part in ["assets", "flake.lock"] {
            copy(&snapshot.folder.join(part), &profile.join(part))?;
        }
        for file in snapshot.along()? {
            let inside = file.path.trim_start_matches("~/");
            copy(&file.file, &profile.join("home").join(inside))?;
        }
        copy(&fixture.folder.join("home"), &folder.join("home"))?;
    }
    Ok(scratch.path().to_owned())
}

fn make(folder: &Path) -> Result<()> {
    fs::create_dir_all(folder).map_err(Error::writing(folder))
}

fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    fs::write(path, bytes).map_err(Error::writing(path))
}

/// A file, a link or a folder with everything in it. Nothing, if it isn't there.
fn copy(from: &Path, to: &Path) -> Result<()> {
    let Ok(about) = fs::symlink_metadata(from) else {
        return Ok(());
    };
    if about.is_dir() {
        make(to)?;
        for entry in fs::read_dir(from).map_err(Error::reading(from))? {
            let entry = entry.map_err(Error::reading(from))?;
            copy(&entry.path(), &to.join(entry.file_name()))?;
        }
        return Ok(());
    }
    if let Some(folder) = to.parent() {
        make(folder)?;
    }
    if about.is_symlink() {
        let target = fs::read_link(from).map_err(Error::reading(from))?;
        return std::os::unix::fs::symlink(target, to).map_err(Error::writing(to));
    }
    fs::copy(from, to).map_err(Error::writing(to))?;
    Ok(())
}

/// Where the compiler works for a source folder, and where its programs are put together.
fn places_for(source: &Path) -> Result<(PathBuf, PathBuf)> {
    let shared = std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from);
    // Beside what the compiler makes, copies of its programs take no space. Without Git, nobody would leave that folder
    // out when the source is frozen.
    let stages = match &shared {
        Some(target) => target.join("stages"),
        None if source.join(".git").exists() => source.join("target/stages"),
        None => paths::state()?.join("builds"),
    };
    let target = shared.unwrap_or_else(|| source.join("target"));
    make(&stages)?;
    // One place for each source folder, so that two of them don't replace each other's programs.
    let name = source.file_name().unwrap_or_default().to_string_lossy();
    let stage = stages.join(format!("{name}-{:016x}", paths::number_of(source)));
    Ok((target, stage))
}

/// Compiles the programs in a folder with Doma's source, and puts them together like the package.
fn compile(source: &Path, stop: &Stop) -> Result<Build> {
    let script = source.join("tests/stage.sh");
    if !script.is_file() {
        return Err(Error::not_found(format!(
            "{} isn't Doma's source: there is no tests/stage.sh in it.",
            source.display()
        )));
    }
    let (target, stage) = places_for(source)?;
    let mut child = Command::new("bash")
        .arg(&script)
        .args([&target, &stage])
        .current_dir(source)
        .stdin(Stdio::null())
        // What the script says is for people. Ours is JSON.
        .stdout(Stdio::from(std::io::stderr()))
        .process_group(0)
        .spawn()
        .map_err(|e| Error::new("unavailable", format!("bash can't be started: {e}.")))?;
    let status = stop
        .wait(&mut child)
        .map_err(|e| Error::failed(e.to_string()))?;
    if stop.is_set() {
        return Err(cancelled());
    }
    if !status.success() {
        return Err(Error::new(
            "build-failed",
            format!(
                "Doma in {} doesn't compile. The compiler has said why.",
                source.display()
            ),
        ));
    }
    builds::Options::of(stage).build()
}

/// The programs of a fork that a profile names. Somebody else wrote it, so only Nix compiles it, in its sandbox.
fn built_by_nix(nix: &OsString, source: &Path, stop: &Stop) -> Result<Build> {
    note("Building the Doma that this profile names. The first time, that takes a while.");
    let mut command = nix::build(nix);
    command
        .arg("--print-out-paths")
        .arg(format!("{}#doma", nix::flake(source)))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .process_group(0);
    let what = "The profile names a Doma build of its own, and only Nix can make that. Take another one with --build or --source.";
    let mut child = nix::start(&mut command, what)?;
    // One line, which has room in the pipe until Nix has ended.
    let status = stop
        .wait(&mut child)
        .map_err(|e| Error::failed(e.to_string()))?;
    if stop.is_set() {
        return Err(cancelled());
    }
    let mut place = String::new();
    if let Some(mut out) = child.stdout.take() {
        out.read_to_string(&mut place)
            .map_err(|e| Error::failed(e.to_string()))?;
    }
    match place.lines().next() {
        Some(place) if status.success() => builds::Options::of(place.into()).build(),
        _ => Err(Error::new(
            "build-failed",
            "The Doma that this profile names can't be built. Nix has said why.",
        )),
    }
}

/// What only the session of a screen can do.
struct Desktop;

impl Outside for Desktop {
    fn act(&mut self, screen: &LiveScreen, what: &Check) -> Result<(), Refusal> {
        let Check::Restart { part } = what else {
            return doma_screens::Nothing.act(screen, what);
        };
        let failed =
            |error: String| Refusal::refused(format!("{part} can't be restarted: {error}"));
        let runtime = crate::runtime().map_err(|e| failed(e.message))?;
        runtime.block_on(async {
            let bus = zbus::connection::Builder::address(screen.info.bus.as_str());
            let bus = bus.build().await.map_err(|e| failed(e.to_string()))?;
            let session = SessionProxy::new(&bus)
                .await
                .map_err(|e| failed(e.to_string()))?;
            session.restart(part).await.map_err(|error| {
                let error = crate::error::from_bus(&error);
                match error.code.as_str() {
                    "unavailable" => Refusal::unsupported(
                        "This screen has only a compositor, and nothing that starts a part again.",
                    ),
                    "not-found" => Refusal::new(Code::NotFound, error.message),
                    _ => failed(error.message),
                }
            })
        })
    }
}

/// What every case ended with, next to an earlier run of it.
fn compare(result: &RunResult, earlier: &str) -> Result<BTreeMap<String, RunDifference>> {
    let plain = earlier
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-');
    let before = runs()?.join(earlier);
    if !plain || !before.is_dir() {
        return Err(Error::not_found(format!("There is no run {earlier}.")));
    }
    let mut found = BTreeMap::new();
    for case in &result.cases {
        let old = before.join(&case.case);
        if !old.is_dir() {
            note(&format!("{} wasn't in {earlier}.", case.case));
            continue;
        }
        let marked = case.folder.join("pictures/difference.png");
        found.insert(
            case.case.clone(),
            compare_runs(&old, &case.folder, Some(&marked))?,
        );
    }
    Ok(found)
}

// Watching.

/// Names the command that left a screen open, in the environment of that screen.
const KEPT: &str = "DOMA_TEST_KEPT";

/// The same for the same question about the same things.
fn kept_by(args: &Test) -> String {
    let what = format!(
        "{:?} {:?} {:?} {:?}",
        args.profile, args.source, args.host, args.case
    );
    let here = std::env::current_dir().unwrap_or_default();
    format!("{:016x}", paths::number_of(&here.join(what)))
}

/// Names the edit in the environment of its screens, so that they can be found and ended.
const EDIT: &str = "DOMA_TEST_EDIT";
/// An editor writes a file in several steps. It is one edit if it is quiet afterwards for this long.
const QUIET: Duration = Duration::from_millis(60);
/// Whatever writes all the time still counts as an edit now and then.
const PATIENCE: Duration = Duration::from_millis(500);
/// Folders that builds and Git write to.
const NOT_WATCHED: &[&str] = &["target", ".git", "node_modules", ".direnv", "result"];

enum Message {
    Edit(Vec<PathBuf>),
    /// The work on the edit with this number has ended.
    Done(u64, Box<Result<RunResult>>),
    /// Ctrl+C, or nobody can tell us about edits any more.
    End(Option<Error>),
}

/// Prints one line for each edit, until Ctrl+C.
fn watch(args: &Test) -> Result<Said> {
    let (sender, messages) = mpsc::channel();
    let mut eyes = Eyes::open(args, &sender)?;
    end_with_ctrl_c(sender.clone())?;
    let mut number = 0;
    // `None` is all of them.
    let mut chosen: Option<BTreeSet<String>> = None;
    // The screen stays warm between two edits. It goes with the next one that needs new programs.
    let args = &Test {
        keep: KeepOpen::All,
        ..args.clone()
    };
    loop {
        number += 1;
        let stop = Stop::default();
        let mark = format!("{}-{number}", std::process::id());
        start(
            args.clone(),
            chosen.take(),
            number,
            &mark,
            stop.clone(),
            sender.clone(),
        );
        let mut finished = false;
        let mut ended = false;
        let mut warm = None;
        while !ended {
            match messages.recv() {
                Ok(Message::Done(edit, result)) => {
                    finished |= edit == number;
                    match *result {
                        Ok(result) => {
                            line(&result);
                            warm = result.screen;
                        }
                        Err(error) => line(&error.json()),
                    }
                }
                Ok(Message::Edit(paths)) => {
                    let paths =
                        eyes.whole_edit(paths, &messages, number, &mut finished, &mut ended);
                    if let Some(screen) = &warm
                        && let Some(source) = only_the_look(args, &paths)
                    {
                        match show_look(&source, screen) {
                            Ok(shown) => line(&shown),
                            Err(error) => line(&error.json()),
                        }
                        continue;
                    }
                    chosen = affected(args, &paths);
                    // Nobody has to test a sentence in the docs.
                    if chosen.as_ref().is_none_or(|cases| !cases.is_empty()) {
                        break;
                    }
                }
                Ok(Message::End(error)) => {
                    if let Some(error) = error {
                        note(&error.message);
                    }
                    ended = true;
                }
                Err(_) => ended = true,
            }
        }
        // What was asked for is out of date now, or nobody wants it any more.
        stop.set();
        while !finished {
            // A screen can appear until the work has noticed.
            end_screens(EDIT, &mark);
            match messages.recv_timeout(Duration::from_millis(50)) {
                Ok(Message::Done(edit, _)) => finished = edit == number,
                // It is seen again by what it changed: the next run reads all files anew.
                Ok(Message::Edit(_)) => chosen = None,
                Ok(Message::End(_)) => ended = true,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        end_screens(EDIT, &mark);
        if ended {
            return Ok(Said::nothing());
        }
    }
}

/// Colors, fonts, icons and wallpapers. A build has a copy, and a running desktop can read it again.
const LOOK: &str = "crates/look/assets";

/// The source folder, if nothing but the look in it has changed.
fn only_the_look(args: &Test, edited: &[PathBuf]) -> Option<PathBuf> {
    let source = paths::absolute(args.source.as_deref()?).ok()?;
    let look = source.join(LOOK);
    let only = !edited.is_empty() && edited.iter().all(|path| path.starts_with(&look));
    only.then_some(source)
}

/// Shows a new look on the screen that is there. Nothing is compiled and nothing starts again.
fn show_look(source: &Path, screen: &str) -> Result<serde_json::Value> {
    let began = Instant::now();
    let (_, stage) = places_for(source)?;
    copy(&source.join(LOOK), &stage.join("share/doma/look"))?;
    let mut client = crate::screen::client(screen)?;
    let shown = client.step(Action::ReloadLook)?;
    let picture = client.step(Action::Capture {
        window: None,
        region: None,
        out: None,
    })?;
    Ok(json!({
        "reloaded": true,
        "screen": screen,
        "frame": picture.frame,
        "changed": shown.changed,
        "picture": picture.picture,
        "ms": u64::try_from(began.elapsed().as_millis()).unwrap_or(u64::MAX),
    }))
}

fn start(
    args: Test,
    only: Option<BTreeSet<String>>,
    number: u64,
    mark: &str,
    stop: Stop,
    sender: Sender<Message>,
) {
    let environment = BTreeMap::from([(EDIT.to_owned(), mark.to_owned())]);
    std::thread::spawn(move || {
        let result = cases(&args).and_then(|mut cases| {
            cases.retain(|case| only.as_ref().is_none_or(|only| only.contains(&case.name)));
            once(&args, &cases, &environment, &stop)
        });
        // Nobody listens any more once the program ends.
        let _ = sender.send(Message::Done(number, Box::new(result)));
    });
}

fn end_screens(name: &str, value: &str) {
    let Ok(screens) = Screens::of_this_user() else {
        return;
    };
    for screen in screens.list().unwrap_or_default() {
        if screen
            .environment
            .get(name)
            .is_some_and(|found| found == value)
        {
            let _ = screens.destroy(&screen.name);
        }
    }
}

fn end_with_ctrl_c(sender: Sender<Message>) -> Result<()> {
    let runtime = crate::runtime()?;
    std::thread::spawn(move || {
        let pressed = runtime.block_on(tokio::signal::ctrl_c());
        let error = pressed
            .err()
            .map(|e| Error::failed(format!("Ctrl+C can't be noticed: {e}.")));
        let _ = sender.send(Message::End(error));
    });
    Ok(())
}

/// Watches the profile, Doma's source and the tests.
struct Eyes {
    watcher: RecommendedWatcher,
}

impl Eyes {
    fn open(args: &Test, sender: &Sender<Message>) -> Result<Eyes> {
        let sender = sender.clone();
        let handler = move |event: notify::Result<notify::Event>| {
            let message = match event {
                Ok(event) if event.kind.is_access() => return,
                Ok(event) => {
                    let paths = event.paths.into_iter().filter(|path| !is_noise(path));
                    let paths: Vec<PathBuf> = paths.collect();
                    if paths.is_empty() {
                        return;
                    }
                    Message::Edit(paths)
                }
                Err(e) => Message::End(Some(blind(&e))),
            };
            let _ = sender.send(message);
        };
        let watcher = notify::recommended_watcher(handler).map_err(|e| blind(&e))?;
        let mut eyes = Eyes { watcher };
        eyes.add(&tests(args)?)?;
        if let Some(source) = &args.source {
            eyes.add(&paths::absolute(source)?)?;
        }
        match args.profile.as_deref().map(from).transpose()? {
            Some(Source::Folder { path, .. }) => eyes.add(&path)?,
            Some(Source::File { path }) => {
                // Next to a single file, there may be the whole of somebody's downloads.
                let folder = path.parent().unwrap_or(Path::new("/"));
                eyes.look(folder)?;
                for name in ["assets", "hosts"] {
                    eyes.add(&folder.join(name))?;
                }
            }
            // What is on the network has no edits, and a bundle is one file that never changes.
            _ => {}
        }
        Ok(eyes)
    }

    fn look(&mut self, folder: &Path) -> Result<()> {
        let watching = self.watcher.watch(folder, RecursiveMode::NonRecursive);
        watching.map_err(|e| blind(&e))
    }

    /// A folder with all folders in it, as far as somebody edits them.
    fn add(&mut self, folder: &Path) -> Result<()> {
        let mut open = vec![folder.to_owned()];
        while let Some(folder) = open.pop() {
            if !fs::symlink_metadata(&folder).is_ok_and(|about| about.is_dir()) || is_noise(&folder)
            {
                continue;
            }
            self.look(&folder)?;
            let entries = fs::read_dir(&folder).into_iter().flatten().flatten();
            open.extend(entries.map(|entry| entry.path()));
        }
        Ok(())
    }

    /// Waits until the editor is done. Results that arrive meanwhile are about the files as they were.
    fn whole_edit(
        &mut self,
        mut paths: Vec<PathBuf>,
        messages: &Receiver<Message>,
        number: u64,
        finished: &mut bool,
        ended: &mut bool,
    ) -> Vec<PathBuf> {
        let begin = Instant::now();
        while begin.elapsed() < PATIENCE {
            match messages.recv_timeout(QUIET) {
                Ok(Message::Edit(more)) => paths.extend(more),
                Ok(Message::Done(edit, _)) => *finished |= edit == number,
                Ok(Message::End(_)) => *ended = true,
                Err(_) => break,
            }
        }
        for path in &paths {
            // New folders are watched from now on, too.
            let _ = self.add(path);
        }
        paths
    }
}

fn blind(error: &notify::Error) -> Error {
    Error::failed(format!("Doma can't watch for edits: {error}."))
}

/// What builds, Git and editors write, and nobody means as an edit.
fn is_noise(path: &Path) -> bool {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    path.components()
        .any(|part| NOT_WATCHED.iter().any(|name| part.as_os_str() == *name))
        || name.ends_with('~')
        || name.ends_with(".swp")
        || name.starts_with(".#")
        || name == "4913"
}

/// The cases that an edit can make a difference to. `None`: every case that was asked for.
fn affected(args: &Test, paths: &[PathBuf]) -> Option<BTreeSet<String>> {
    let tests = tests(args).ok()?;
    let all = cases(args).ok()?;
    let mut found = BTreeSet::new();
    for path in paths {
        if let Ok(inside) = path.strip_prefix(tests.join("cases")) {
            let hit = |case: &&Case| {
                case.file == *path || case.file.starts_with(tests.join("cases").join(inside))
            };
            found.extend(all.iter().filter(hit).map(|case| case.name.clone()));
        } else if let Ok(inside) = path.strip_prefix(tests.join("fixtures")) {
            let name = inside
                .components()
                .next()?
                .as_os_str()
                .to_string_lossy()
                .into_owned();
            let hit = |case: &&Case| case.fixture == name;
            found.extend(all.iter().filter(hit).map(|case| case.name.clone()));
        } else if path.extension().is_none_or(|end| end != "md") {
            return None;
        }
    }
    Some(found)
}

// Replaying.

pub fn replay(args: &Again) -> Result<Said> {
    fs::metadata(&args.file).map_err(Error::reading(&args.file))?;
    if crate::dev::is_source_bundle(&args.file)? {
        return crate::dev::replay(&args.file);
    }
    let state = paths::state()?.join("replays");
    make(&state)?;
    let place = tempfile::tempdir_in(&state).map_err(Error::writing(&state))?;
    let replay = Replay::open(&args.file, &place.path().join("bundle"))?;
    let frozen = replay.snapshot.as_ref();
    let source = frozen.map(|frozen| frozen.folder.join(doma_snapshot::DOMA_SOURCE));
    let source = source.filter(|source| source.is_dir());
    let build = match (args.rebuild, source) {
        (true, Some(source)) => compile(&source, &Stop::default())?,
        (true, None) => {
            return Err(Error::not_found(format!(
                "{} doesn't hold Doma's source, so there is nothing to compile.",
                args.file.display()
            )));
        }
        (false, _) => args.options.build()?,
    };
    let runner = runner_for(build, &args.options, args.keep)?;
    let again = replay.run_with(&runner, &mut Desktop)?;
    // Compiled in another folder, the same source makes programs that differ in a few names.
    if !again.same_build && !args.rebuild {
        note(
            "These aren't the programs that failed. With --rebuild, those are compiled from the source in the bundle.",
        );
    }
    let exit = u8::from(!again.result.passed);
    Ok(Said::new(&again, "").exit(exit))
}

fn runner_for(build: Build, options: &builds::Options, keep: bool) -> Result<Runner> {
    let Build {
        programs,
        compositor,
        id,
    } = build;
    // The bundle has its own fixture. Only the approved pictures are next to the cases.
    let pictures = options.tests().map(|tests| tests.join("pictures"));
    Ok(Runner {
        screens: Screens::of_this_user()?,
        fixtures: PathBuf::from("/nonexistent"),
        pictures: pictures.unwrap_or_else(|_| "/nonexistent".into()),
        runs: runs()?,
        programs: vec![programs],
        compositor,
        build: Some(id),
        snapshot: None,
        source: None,
        displays: Vec::new(),
        sandbox: options.sandbox(),
        network: options.network,
        environment: BTreeMap::new(),
        retries: 0,
        keep: match keep {
            true => Keep::All,
            false => Keep::None,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_with_only_a_name_can_make_way_for_another() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("doma.toml");
        assert!(says_something(folder.path()));
        fs::write(&file, "schema = 1\nname = \"Home\"\nbuild = \"1.0\"\n").unwrap();
        assert!(!says_something(folder.path()));
        fs::write(&file, "schema = 1\n\n[keep]\nfolders = [\"~/Sample\"]\n").unwrap();
        assert!(says_something(folder.path()));
    }

    #[test]
    fn what_builds_write_is_no_edit() {
        for noise in [
            "/d/target/debug/doma",
            "/d/.git/index",
            "/d/a.rs~",
            "/d/.a.rs.swp",
            "/d/4913",
        ] {
            assert!(is_noise(Path::new(noise)), "{noise}");
        }
        for edit in [
            "/d/apps/explorer/src/view.rs",
            "/d/profiles/amber/doma.toml",
        ] {
            assert!(!is_noise(Path::new(edit)), "{edit}");
        }
    }

    #[test]
    fn the_build_a_profile_names_comes_from_nix() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        let place = |name: &str| folder.path().join(name);
        let script = |path: &Path, text: &str| {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            // Another program makes the file that is started. If this one wrote to it while another test starts something,
            // that would have it open for writing too, and nobody can start such a file.
            let text_file = path.with_extension("text");
            fs::write(&text_file, text).unwrap();
            fs::set_permissions(&text_file, fs::Permissions::from_mode(0o755)).unwrap();
            let copied = Command::new("cp").arg(&text_file).arg(path).status();
            assert!(copied.unwrap().success());
        };
        script(&place("package/bin/doma-compositor"), "#!/bin/sh\n");
        // Stands for Nix: fails for a source with "broken" in it.
        script(
            &place("nix"),
            &format!(
                "#!/bin/sh\nfor last; do :; done\nsource=${{last#path:}}\n[ ! -e \"${{source%#doma}}/broken\" ] && echo '{}'\n",
                place("package").display()
            ),
        );
        let nix = place("nix").into_os_string();
        fs::create_dir(place("source")).unwrap();
        let build = built_by_nix(&nix, &place("source"), &Stop::default()).unwrap();
        assert_eq!(build.programs, place("package/bin"));
        fs::write(place("source/broken"), "").unwrap();
        let error = built_by_nix(&nix, &place("source"), &Stop::default()).unwrap_err();
        assert_eq!(error.code, "build-failed");
        let nowhere = place("nowhere").into_os_string();
        let error = built_by_nix(&nowhere, &place("source"), &Stop::default()).unwrap_err();
        assert_eq!(error.code, "unavailable");
        assert!(error.message.contains("--build"), "{}", error.message);
    }

    #[test]
    fn a_child_that_compiles_can_be_stopped() {
        let stop = Stop::default();
        let mut child = Command::new("sleep")
            .arg("1000")
            .process_group(0)
            .spawn()
            .unwrap();
        let other = stop.clone();
        let ending = std::thread::spawn(move || other.set());
        assert!(!stop.wait(&mut child).unwrap().success());
        ending.join().unwrap();
        // Also when it was stopped before it began.
        let mut child = Command::new("sleep")
            .arg("1000")
            .process_group(0)
            .spawn()
            .unwrap();
        assert!(!stop.wait(&mut child).unwrap().success());
    }
}
