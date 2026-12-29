//! Testing one frozen tree in isolation, and writing down exactly what was tested.

use crate::changes::Frozen;
use crate::desk::Desk;
use crate::engine::{Engine, Progress, Report, step};
use crate::error::{Error, Result};
use crate::git::Git;
use crate::map::{MAP, Map};
use crate::packages::Packages;
use crate::places::{is_run_id, make_folder, new_run_id, now, read_json, write_json};
use crate::plan::{Case, Change, Plan, one_by_one, plan};
use crate::process::{Cancel, Deadline, Stream, run};
use crate::result::{CaseResult, Failure, RunResult, Tests, from_compiler, from_panic};
use crate::sandbox::{SOURCE, Sandbox, TARGET};
use crate::surroundings::{Room, Surroundings};
use crate::task::Task;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::ExitStatus;
use std::time::{Duration, Instant};

/// Everything that decides the result of a check. An earlier result counts only if all of it is the same.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Identity {
    pub tree: String,
    /// The commit below it.
    pub base: String,
    /// `x86_64-unknown-linux-gnu`
    pub target: String,
    pub toolchain: String,
    /// The lock files.
    pub locks: String,
    pub features: Vec<String>,
    /// All fixtures.
    pub fixture: String,
    /// The tests that were picked.
    pub plan: String,
}

/// How to check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct CheckOptions {
    pub selection: crate::Selection,
    /// Cargo features to turn on, such as `doma-explorer/debug`.
    pub features: Vec<String>,
    /// Everything is stopped after this many seconds.
    pub seconds: u64,
    /// Run the tests even if exactly the same has passed before.
    pub again: bool,
    /// Run the full suite, whatever has changed. Finds gaps in the map.
    pub everything: bool,
}

impl Default for CheckOptions {
    fn default() -> Self {
        CheckOptions {
            selection: crate::Selection::default(),
            features: Vec::new(),
            seconds: 60 * 60,
            again: false,
            everything: false,
        }
    }
}

const LOCK: &str = "Cargo.lock";

/// What gets written down about a run, in `runs/<run>/run.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) struct Record {
    pub(crate) version: u32,
    pub(crate) started: String,
    /// `None` for a combined tree and for a replay.
    pub(crate) task: Option<String>,
    /// The `.git` folder it belongs to.
    pub(crate) repository: PathBuf,
    pub(crate) options: CheckOptions,
    pub(crate) identity: Identity,
    pub(crate) plan: Plan,
    pub(crate) result: RunResult,
    /// The branches in a combined tree, with the commits they were at, the target first.
    #[serde(default)]
    pub(crate) branches: Vec<(String, String)>,
}

/// A tree and everything around it that matters for a check.
pub(crate) struct Subject<'a> {
    pub(crate) git: &'a Git,
    pub(crate) desk: &'a Desk,
    pub(crate) task: Option<&'a str>,
    pub(crate) frozen: Frozen,
    /// The commit below the tree.
    pub(crate) base: String,
    /// The last tree that is known to pass. What differs from it decides which tests run.
    pub(crate) passed: Option<String>,
    pub(crate) case: Option<&'a str>,
    pub(crate) failed: &'a [String],
    pub(crate) known: &'a [String],
    pub(crate) branches: Vec<(String, String)>,
    /// A commit that others are likely to have, for patches.
    pub(crate) origin: String,
    pub(crate) pick: Pick,
}

/// How the tests are chosen.
pub(crate) enum Pick {
    /// By what changed.
    Changes,
    /// Only the case.
    Case,
    /// Only these.
    Named(Vec<String>),
    /// What another run had picked.
    Again(Plan),
}

/// Ready to run.
pub(crate) struct Prepared {
    pub(crate) identity: Identity,
    pub(crate) plan: Plan,
    map: Map,
    packages: Packages,
    surroundings: Surroundings,
    /// The source is broken in a way that keeps Cargo from even listing the packages.
    broken: Option<Failure>,
    started: Instant,
}

/// What `runs/by-identity/<key>.json` remembers.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Seen {
    passed: Option<String>,
    failed: Vec<String>,
}

impl Engine {
    /// Lays the tree out and works out what to run.
    pub(crate) fn prepare(
        &self,
        subject: &Subject,
        options: &CheckOptions,
        cancel: &Cancel,
    ) -> Result<Prepared> {
        let started = Instant::now();
        let (git, tree) = (subject.git, subject.frozen.tree.as_str());
        subject.desk.lay_out(git, &self.programs.bwrap, tree)?;
        let source = subject.desk.source();
        let mut surroundings = Surroundings::find(&self.programs, &source, cancel)?;
        if let Some(remote) = &mut surroundings.remote {
            let project = git
                .common
                .parent()
                .and_then(Path::file_name)
                .unwrap_or_default();
            let branch = subject
                .task
                .map(|task| format!("task/{task}"))
                .unwrap_or_default();
            remote.frozen(
                project.to_string_lossy().into_owned(),
                branch,
                subject.base.clone(),
            );
        }

        let map = match git.file(tree, MAP)? {
            Some(text) => Map::read(&String::from_utf8_lossy(&text))?,
            None => Map::default(),
        };
        let cases = cases(git, tree, &map)?;
        let (packages, broken) = match self.packages(&surroundings, &source, cancel)? {
            Ok(packages) => (packages, None),
            Err(failure) => (Packages::default(), Some(failure)),
        };
        let plan = match (&subject.pick, &broken) {
            (_, Some(_)) => Plan::default(),
            (Pick::Again(plan), None) => plan.clone(),
            (Pick::Changes, None) => {
                let files = match &subject.passed {
                    Some(passed) => git.changed(passed, tree)?,
                    None => Vec::new(),
                };
                let everything = match (options.everything, &subject.passed) {
                    (true, _) => Some("You asked for it"),
                    (false, None) => Some("Nobody knows which earlier version has passed"),
                    (false, Some(_)) => None,
                };
                let lock = |tree: &str| -> Result<Option<String>> {
                    Ok(git
                        .file(tree, "Cargo.lock")?
                        .map(|text| String::from_utf8_lossy(&text).into_owned()))
                };
                plan(&Change {
                    everything,
                    files: &files,
                    packages: &packages,
                    map: &map,
                    cases: &cases,
                    locks: (
                        subject.passed.as_deref().map(lock).transpose()?.flatten(),
                        lock(tree)?,
                    ),
                    case: subject.case,
                    failed: subject.failed,
                })?
            }
            (Pick::Case, None) => {
                Plan::one_case(pick_cases(&cases, subject.case.unwrap_or_default())?)
            }
            (Pick::Named(names), None) => {
                let cases = names.iter().filter(|name| !name.contains("::"));
                Plan {
                    first: names.clone(),
                    ..Plan::one_case(cases.cloned().collect())
                }
            }
        };
        let ids = |paths: &[&str]| -> Result<String> {
            let ids: Vec<_> = paths
                .iter()
                .map(|path| git.id(tree, path))
                .collect::<Result<_>>()?;
            Ok(crate::hash(
                &[&serde_json::to_vec(&ids).unwrap_or_default()],
            ))
        };
        let mut features = options.features.clone();
        features.sort();
        let identity = Identity {
            tree: tree.into(),
            base: subject.base.clone(),
            target: surroundings.target.clone(),
            toolchain: surroundings.toolchain.clone(),
            locks: ids(&["Cargo.lock", "flake.lock"])?,
            features,
            fixture: ids(&[map.cases.fixtures.trim_end_matches('/')])?,
            plan: plan.key(),
        };
        Ok(Prepared {
            identity,
            plan,
            map,
            packages,
            surroundings,
            broken,
            started,
        })
    }

    /// Asks Cargo, and downloads what is missing first. The inner error is about the source.
    pub(crate) fn packages(
        &self,
        surroundings: &Surroundings,
        source: &Path,
        cancel: &Cancel,
    ) -> Result<Result<Packages, Failure>> {
        let deadline = Deadline::after(Duration::from_secs(30 * 60));
        let ask = || -> Result<(ExitStatus, String, String)> {
            let (mut out, mut err) = (String::new(), String::new());
            let sandbox = surroundings.reading(&self.programs, source);
            let command = sandbox.command(
                "cargo",
                ["metadata", "--format-version", "1", "--locked", "--offline"],
            );
            let status = run(command, cancel, deadline, &mut |stream, line| {
                let text = if stream == Stream::Out {
                    &mut out
                } else {
                    &mut err
                };
                text.push_str(line);
                text.push('\n');
            })?;
            Ok((status, out, err))
        };
        let (mut status, mut out, mut err) = ask()?;
        if !status.success() {
            let mut said = String::new();
            let command = surroundings.fetch(&self.programs, source)?;
            let fetched = run(command, cancel, deadline, &mut |_, line| {
                said.push_str(line);
                said.push('\n');
            })?;
            if fetched.success() {
                (status, out, err) = ask()?;
            } else {
                err = said;
            }
        }
        if status.success() {
            return Ok(Ok(Packages::read(out.as_bytes(), Path::new(SOURCE))?));
        }
        let mut failure = from_compiler("cargo", &err);
        let rest: Vec<_> = err
            .lines()
            .skip_while(|line| !line.starts_with("error"))
            .skip(1)
            .collect();
        let rest = rest
            .iter()
            .map(|line| line.trim())
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>();
        if !rest.is_empty() {
            failure.message = format!("{}\n{}", failure.message, rest.join("\n"));
        }
        if err.contains("--locked") {
            failure.message.push_str("\nRun \"cargo update --workspace\" to bring Cargo.lock up to date, and include it.");
        }
        Ok(Err(failure))
    }

    /// Downloads what new entries in the manifests need, and brings the lock file up to date. Runs nothing from the
    /// source.
    pub fn fetch(
        &self,
        task: &Task,
        report: &mut dyn FnMut(Progress),
        cancel: &Cancel,
    ) -> Result<()> {
        let surroundings = Surroundings::find(&self.programs, &task.worktree, cancel)?;
        let command = surroundings.update(&self.programs, &task.worktree)?;
        let mut said = String::new();
        let status = run(
            command,
            cancel,
            Deadline::after(Duration::from_secs(30 * 60)),
            &mut |_, line| {
                said.push_str(line);
                said.push('\n');
                report(Progress::Output { text: line.into() });
            },
        )?;
        if !status.success() {
            return Err(Error::Unavailable(format!(
                "The dependencies can't be downloaded. Cargo says: {}",
                said.trim()
            )));
        }
        Ok(())
    }

    /// Runs what was prepared, unless exactly the same has passed before, and writes the result down.
    pub(crate) fn run_prepared(
        &self,
        subject: &Subject,
        prepared: Prepared,
        options: &CheckOptions,
        report: Report,
        cancel: &Cancel,
    ) -> Result<Record> {
        report(Progress::Planned {
            why: prepared.plan.why.clone(),
        });
        if !subject.frozen.left_out.is_empty() {
            report(Progress::LeftOut {
                files: subject.frozen.left_out.clone(),
            });
        }
        let seen_folder = self.places.runs().join("by-identity");
        make_folder(&seen_folder)?;
        // A run belongs to its task, or to the branches that were put together.
        let key = (&prepared.identity, subject.task, &subject.branches);
        let key = crate::hash(&[&serde_json::to_vec(&key).unwrap_or_default()]);
        let seen_file = seen_folder.join(format!("{key}.json"));
        let mut seen: Seen = read_json(&seen_file)?.unwrap_or_default();
        if let Some(run) = seen.passed.as_ref().filter(|_| !options.again)
            && let Some(mut record) = self.record(run)?
            && record.identity == prepared.identity
            && record.result.passed
        {
            step(report, format!("Exactly this has passed before, as {run}"));
            record.result.reused = true;
            record.result.left_out = subject.frozen.left_out.clone();
            return Ok(record);
        }

        let id = new_run_id()?;
        let folder = self.places.runs().join(&id);
        make_folder(&folder)?;
        let mut result = RunResult {
            run: id.clone(),
            tree: Some(prepared.identity.tree.clone()),
            base: Some(prepared.identity.base.clone()),
            build: Some(build_id(&prepared.identity)),
            left_out: subject.frozen.left_out.clone(),
            why: prepared.plan.why.clone(),
            failed_before: seen.failed.clone(),
            cold: !subject.desk.target().join("debug").is_dir(),
            ..RunResult::default()
        };
        result.ms.prepare = ms(prepared.started);
        let outcome = self.run_stages(
            subject,
            &prepared,
            options,
            &folder,
            &mut result,
            report,
            cancel,
        );
        // Each profile that a case used is in there, together with the whole source. A failed case has them in its bundle.
        let _ = crate::places::remove_folder(&folder.join("state/snapshots"));
        let outcome = outcome.and_then(|()| cancel.check());
        if let Err(error) = outcome {
            // Nothing is left of a run that somebody stopped.
            crate::places::remove_folder(&folder)?;
            return Err(error);
        }
        for failure in result
            .tests
            .failed
            .iter_mut()
            .chain(result.cases.iter_mut().filter_map(|c| c.failure.as_mut()))
        {
            failure.known = subject.known.contains(&failure.name);
        }
        let first = result.failures().next().cloned();
        result.failure = first;
        result.passed = result.failure.is_none();
        result.ms.total = ms(prepared.started);

        let mut record = Record {
            version: 1,
            started: now(),
            task: subject.task.map(Into::into),
            repository: subject.git.common.clone(),
            options: options.clone(),
            identity: prepared.identity,
            plan: prepared.plan,
            result,
            branches: subject.branches.clone(),
        };
        if !record.result.passed {
            crate::replay::pack(subject.git, &folder, &subject.origin, &mut record)?;
        }
        write_json(&folder.join("run.json"), &record)?;
        match record.result.passed {
            true => seen.passed = Some(id),
            // Stays on record, even if the next try passes.
            false => seen.failed.push(id),
        }
        write_json(&seen_file, &seen)?;
        Ok(record)
    }

    #[expect(clippy::too_many_arguments)]
    fn run_stages(
        &self,
        subject: &Subject,
        prepared: &Prepared,
        options: &CheckOptions,
        folder: &Path,
        result: &mut RunResult,
        report: Report,
        cancel: &Cancel,
    ) -> Result<()> {
        if let Some(failure) = &prepared.broken {
            result.tests.failed.push(failure.clone());
            return Ok(());
        }
        let log_path = folder.join("log");
        let log = File::create(&log_path).map_err(Error::writing(&log_path))?;
        let target = subject.desk.target();
        let source = subject.desk.source();
        let waited = target.join("waited");
        let state = folder.join("state");
        make_folder(&state)?;
        let mut sandbox = prepared.surroundings.sandbox(
            &self.programs,
            &Room::reading(&source),
            &target,
            &self.slots,
            false,
        )?;
        // Cargo tidies this file up whenever it can, and refuses to work if it can't. It fits already, so a test that calls
        // Cargo gets a copy for that.
        if source.join(LOCK).is_file() {
            let copy = folder.join(LOCK);
            fs::copy(source.join(LOCK), &copy).map_err(Error::writing(&copy))?;
            sandbox = sandbox.write(&copy, format!("{SOURCE}/{LOCK}"));
        }
        let mut stages = Stages {
            sandbox: sandbox.set("DOMA_SLOTS_LOG", format!("{TARGET}/waited")),
            deadline: Deadline::after(Duration::from_secs(options.seconds)),
            log: BufWriter::new(log),
            report,
            cancel,
            features: &options.features,
        };
        let plan = &prepared.plan;

        // All cases use the same programs. After this, the next one would only try to build them again.
        let nothing_builds = |result: &RunResult| {
            let failure = result.cases.last().and_then(|last| last.failure.as_ref());
            failure.is_some_and(|failure| failure.code == "build-failed")
        };

        // 1. What failed last time. If it fails again, nobody wants to wait for the rest.
        if let Some((args, filter)) = plan.nextest_first() {
            step(stages.report, "Running what failed last time");
            stages.nextest(&args, Some(&filter), result)?;
        }
        let mut done = BTreeSet::new();
        if result.tests.failed.is_empty() {
            for case in plan.first.iter().filter(|name| !name.contains("::")) {
                done.insert(case.clone());
                stages.case(prepared, case, &state, result)?;
                if nothing_builds(result) {
                    break;
                }
            }
        }
        let failed = |result: &RunResult| {
            !result.tests.failed.is_empty() || result.cases.iter().any(|case| !case.passed)
        };

        // 2. Everything else, the quick ones first.
        if !failed(result)
            && let Some((args, filter)) = plan.nextest()
        {
            step(stages.report, "Building and testing");
            // The ones above are part of this and shouldn't count twice.
            result.tests = Tests::default();
            stages.nextest(&args, filter.as_deref(), result)?;
        }
        if !failed(result) {
            let documented = documented(
                subject.git,
                &prepared.identity.tree,
                &prepared.packages,
                plan,
            )?;
            if !documented.is_empty() {
                step(stages.report, "Testing the examples in the documentation");
                stages.doc_tests(&documented, result)?;
            }
        }
        if !failed(result) {
            // The one this task is about says the most.
            let mut cases: Vec<_> = plan.cases.difference(&done).collect();
            cases.sort_by_key(|case| Some(case.as_str()) != subject.case);
            for case in cases {
                stages.case(prepared, case, &state, result)?;
                if nothing_builds(result) {
                    break;
                }
            }
        }
        stages.log.flush().map_err(Error::writing(&log_path))?;
        result.ms.queue = crate::slots::waited(&waited);
        Ok(())
    }

    pub(crate) fn record(&self, run: &str) -> Result<Option<Record>> {
        if !is_run_id(run) {
            return Err(Error::NotFound(format!("\"{run}\" isn't the ID of a run.")));
        }
        read_json(&self.places.runs().join(run).join("run.json"))
    }

    /// What an earlier run found out.
    pub fn result(&self, run: &str) -> Result<RunResult> {
        let record = self.record(run)?;
        Ok(record
            .ok_or_else(|| Error::NotFound(format!("There is no run {run}.")))?
            .result)
    }

    /// Everything that programs printed during a run.
    pub fn log(&self, run: &str) -> Result<PathBuf> {
        self.result(run)?;
        Ok(self.places.runs().join(run).join("log"))
    }
}

struct Stages<'a> {
    sandbox: Sandbox,
    deadline: Deadline,
    log: BufWriter<File>,
    report: Report<'a>,
    cancel: &'a Cancel,
    features: &'a [String],
}

/// What a program said, for finding out why it failed. The beginning matters most: that is where the first error is.
const KEPT_OUTPUT: usize = 8 * 1024 * 1024;

impl Stages<'_> {
    /// Runs a program and keeps what it says. `None` if it took too long.
    fn run(
        &mut self,
        program: &str,
        args: &[String],
        sandbox: Option<&Sandbox>,
        on_out: &mut dyn FnMut(&str) -> bool,
    ) -> Result<(Option<ExitStatus>, String, String)> {
        let command = sandbox.unwrap_or(&self.sandbox).command(program, args);
        let (mut out, mut err) = (String::new(), String::new());
        let (log, report) = (&mut self.log, &mut self.report);
        let _ = writeln!(log, "$ {program} {}", args.join(" "));
        let status = run(command, self.cancel, self.deadline, &mut |stream, line| {
            let _ = writeln!(log, "{line}");
            let text = match stream {
                Stream::Out if on_out(line) => return,
                Stream::Out => &mut out,
                Stream::Err => &mut err,
            };
            if text.len() < KEPT_OUTPUT {
                text.push_str(line);
                text.push('\n');
            }
            report(Progress::Output { text: line.into() });
        });
        match status {
            Ok(status) => Ok((Some(status), out, err)),
            Err(Error::Timeout(_)) => Ok((None, out, err)),
            Err(error) => Err(error),
        }
    }

    fn timeout(&self, name: &str) -> Failure {
        Failure {
            name: name.into(),
            code: "timeout".into(),
            message: "It was still running when the time for this check was up. Find out what it waits for, or give it more time.".into(),
            ..Failure::default()
        }
    }

    fn features(&self) -> Vec<String> {
        match self.features {
            [] => Vec::new(),
            features => vec!["--features".into(), features.join(",")],
        }
    }

    fn nextest(
        &mut self,
        packages: &[String],
        filter: Option<&str>,
        result: &mut RunResult,
    ) -> Result<()> {
        let mut args: Vec<String> = [
            "nextest",
            "run",
            "--locked",
            "--no-fail-fast",
            "--retries",
            "0",
            "--no-tests",
            "pass",
            "--message-format",
            "libtest-json-plus",
            "--message-format-version",
            "0.1",
        ]
        .map(Into::into)
        .into();
        args.extend(packages.iter().cloned());
        args.extend(self.features());
        args.extend(
            filter
                .into_iter()
                .flat_map(|filter| ["-E".into(), filter.into()]),
        );

        let started = Instant::now();
        let mut built = None;
        let mut running = BTreeSet::new();
        let tests = &mut result.tests;
        let (status, _, err) = self.run("cargo-nextest", &args, None, &mut |line| {
            let Ok(event) = serde_json::from_str::<Event>(line) else {
                return false;
            };
            built.get_or_insert_with(|| ms(started));
            if event.kind != "test" {
                return true;
            }
            match event.event.as_str() {
                "started" => {
                    running.insert(event.name);
                }
                "ok" => {
                    running.remove(&event.name);
                    tests.passed += 1;
                }
                "failed" | "timeout" => {
                    running.remove(&event.name);
                    let mut failure = from_panic(&event.name, &event.stdout);
                    if event.event == "timeout" {
                        failure.code = "timeout".into();
                    }
                    tests.failed.push(failure);
                }
                _ => {
                    running.remove(&event.name);
                }
            }
            true
        })?;
        let total = ms(started);
        // Without any test, all of the time went into building.
        let build = built.unwrap_or(total);
        result.ms.build += build;
        result.ms.test += total - build;
        let failure = match status.map(|status| status.code()) {
            // 4: there was nothing to run.
            Some(Some(0 | 4)) => return Ok(()),
            Some(Some(100)) if !result.tests.failed.is_empty() => return Ok(()),
            Some(Some(101)) => from_compiler("cargo build", &err),
            None => self.timeout(running.first().map_or("cargo nextest", String::as_str)),
            Some(_) => from_panic("cargo nextest", &err),
        };
        result.tests.failed.push(failure);
        Ok(())
    }

    /// Nextest doesn't run these.
    fn doc_tests(&mut self, packages: &[String], result: &mut RunResult) -> Result<()> {
        let mut args: Vec<String> = ["test", "--doc", "--locked", "--no-fail-fast"]
            .map(Into::into)
            .into();
        args.extend(
            packages
                .iter()
                .flat_map(|package| ["--package".into(), package.clone()]),
        );
        args.extend(self.features());
        let started = Instant::now();
        let (status, out, err) = self.run("cargo", &args, None, &mut |_| false)?;
        result.ms.test += ms(started);
        let Some(status) = status else {
            result.tests.failed.push(self.timeout("cargo test --doc"));
            return Ok(());
        };
        result.tests.passed += out
            .lines()
            .filter(|line| line.starts_with("test ") && line.ends_with("... ok"))
            .count() as u64;
        if status.success() {
            return Ok(());
        }
        let failed = out
            .lines()
            .filter_map(|line| line.strip_prefix("test ")?.strip_suffix(" ... FAILED"));
        // One that fails to compile is reported in the same way.
        let failed: Vec<_> = failed.map(|name| doc_failure(name, &out)).collect();
        match failed.is_empty() {
            true => result
                .tests
                .failed
                .push(from_compiler("cargo test --doc", &err)),
            false => result.tests.failed.extend(failed),
        }
        Ok(())
    }

    /// The case runs in the same sandbox, by the command on the map.
    fn case(
        &mut self,
        prepared: &Prepared,
        case: &str,
        state: &Path,
        result: &mut RunResult,
    ) -> Result<()> {
        step(self.report, format!("Running the case {case}"));
        let started = Instant::now();
        let map = &prepared.map;
        let inside = "/doma/state";
        let sandbox = (self.sandbox.clone())
            .write(state, inside)
            .set("DOMA_STATE", inside);
        let outcome = self.run_case(map, case, &sandbox)?;
        let path = |path: Option<String>| {
            // What the case wrote is outside of the sandbox now.
            path.map(|path| match path.strip_prefix(inside) {
                Some(rest) => format!("{}{rest}", state.display()),
                None => path,
            })
        };
        let mut found = outcome.found;
        if let Some(failure) = &mut found.failure {
            failure.picture = path(failure.picture.take());
        }
        found.bundle = path(found.bundle.take());
        found.ms = ms(started);
        result.ms.cases += found.ms;
        result.snapshot = outcome.result.snapshot.or(result.snapshot.take());
        result.screen = outcome.result.screen.or(result.screen.take());
        result.cases.push(found);
        Ok(())
    }

    fn run_case(&mut self, map: &Map, case: &str, sandbox: &Sandbox) -> Result<CaseOutcome> {
        let command: Vec<String> = map
            .cases
            .command
            .iter()
            .map(|arg| arg.replace("{case}", case))
            .collect();
        let Some((program, args)) = command.split_first() else {
            return Err(Error::refused(format!(
                "Doma doesn't know how to run the case {case}. Add a command to [cases] in {MAP}."
            )));
        };
        let (status, out, err) = self.run(program, args, Some(sandbox), &mut |_| false)?;
        Ok(match status {
            Some(status) => case_outcome(Path::new(SOURCE), map, case, status, &out, &err),
            None => CaseOutcome {
                found: CaseResult {
                    case: case.into(),
                    failure: Some(self.timeout(case)),
                    ..CaseResult::default()
                },
                result: RunResult::default(),
            },
        })
    }
}

pub(crate) struct CaseOutcome {
    pub(crate) found: CaseResult,
    /// Everything else the command said, if it speaks JSON.
    pub(crate) result: RunResult,
}

/// `{"error":{"code":"not-found","message":"…"}}`
#[derive(Deserialize)]
struct Refused {
    error: Said,
}

#[derive(Deserialize)]
struct Said {
    code: String,
    message: String,
}

/// Reads what the command for a case printed. Its exit code has the last word: 0 means that the case passed. `source` is
/// where the command found the source.
pub(crate) fn case_outcome(
    source: &Path,
    map: &Map,
    case: &str,
    status: ExitStatus,
    out: &str,
    err: &str,
) -> CaseOutcome {
    let last = out
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or_default();
    let result: RunResult = serde_json::from_str(out)
        .or_else(|_| serde_json::from_str(last))
        .unwrap_or_default();
    let mut found = CaseResult {
        case: case.into(),
        passed: status.success(),
        ..CaseResult::default()
    };
    if !found.passed {
        let failure = result
            .failures()
            .next()
            .or(result.failure.as_ref())
            .cloned();
        found.failure = Some(failure.unwrap_or_else(|| {
            let said = err
                .lines()
                .chain(out.lines())
                .filter(|line| !line.trim().is_empty());
            let said: Vec<_> = said.collect();
            let mut failure = Failure {
                code: match status.code() {
                    Some(1) => "not-true",
                    Some(5) => "timeout",
                    Some(8) => "build-failed",
                    Some(_) => "failed",
                    None => "crashed",
                }
                .into(),
                message: said[said.len().saturating_sub(5)..].join("\n"),
                ..Failure::default()
            };
            // `doma test` says it in one sentence if it couldn't even begin.
            if let Ok(Refused { error }) = serde_json::from_str(last) {
                failure.code = error.code;
                failure.message = error.message;
            }
            if err.contains("error: could not compile") {
                failure = from_compiler(case, err);
            }
            if failure.message.is_empty() {
                failure.message = format!("It failed without saying why ({status}).");
            }
            failure
        }));
        found.bundle.clone_from(&result.bundle);
        if let Some(failure) = &mut found.failure {
            failure.name = case.into();
            for place in [&mut failure.at, &mut failure.source].into_iter().flatten() {
                if let Ok(inside) = Path::new(place.as_str()).strip_prefix(source) {
                    *place = inside.display().to_string();
                }
            }
            failure.at.get_or_insert_with(|| map.case_file(case));
        }
    }
    CaseOutcome { found, result }
}

#[derive(Deserialize)]
struct Event {
    #[serde(rename = "type")]
    kind: String,
    event: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    stdout: String,
}

/// `crates/a/src/lib.rs - greet (line 3)`
fn doc_failure(name: &str, out: &str) -> Failure {
    let head = format!("---- {name} stdout ----");
    let section = out.split_once(&head).map_or("", |(_, rest)| rest);
    let section = section
        .split_once("\n---- ")
        .map_or(section, |(section, _)| section);
    let mut failure = from_panic(name, section);
    if failure.code == "crashed" && section.contains("error") {
        failure = from_compiler(name, section);
    }
    // The place inside the example says less than the line it starts at.
    let line = name
        .rsplit_once("(line ")
        .and_then(|(_, line)| line.split(')').next());
    let file = name.split(" - ").next();
    failure.at = file.zip(line).map(|(file, line)| format!("{file}:{line}"));
    failure
}

/// Packages in the plan with examples in their documentation.
fn documented(git: &Git, tree: &str, packages: &Packages, plan: &Plan) -> Result<Vec<String>> {
    let has_library = |name: &&String| packages.get(name).is_some_and(|package| package.documented);
    if !plan.packages.iter().any(|name| has_library(&name)) {
        return Ok(Vec::new());
    }
    let pattern = r"^\s*(//[/!]|\*).*(```|~~~)|doc *= *include_str";
    let args = ["grep", "-l", "-z", "-E", "-e", pattern, tree, "--"];
    let found = git.call("look for examples").args(args).output()?;
    let files = crate::git::names(&found.stdout);
    let files = files
        .iter()
        .filter_map(|file| file.split_once(':'))
        .map(|(_, path)| path);
    let with: BTreeSet<_> = files
        .filter(|path| path.ends_with(".rs"))
        .filter_map(|path| packages.owner(path))
        .collect::<Vec<_>>()
        .into_iter()
        .map(|p| p.name.clone())
        .collect();
    Ok(plan
        .packages
        .iter()
        .filter(has_library)
        .filter(|name| with.contains(*name))
        .cloned()
        .collect())
}

pub(crate) fn cases(git: &Git, tree: &str, map: &Map) -> Result<Vec<Case>> {
    #[derive(Deserialize, Default)]
    struct CaseFile {
        fixture: Option<String>,
    }
    let files = git.list(tree, map.cases.folder.trim_end_matches('/'))?;
    let cases = files
        .iter()
        .filter_map(|path| Some((path, map.case_name(path)?)));
    let cases = cases.map(|(path, name)| {
        let text = git.file(tree, path)?.unwrap_or_default();
        // A case that can't be read says so when it runs.
        let file: CaseFile = toml::from_str(&String::from_utf8_lossy(&text)).unwrap_or_default();
        Ok(Case {
            name,
            fixture: file.fixture,
        })
    });
    cases.collect()
}

/// The case with this name, or all in the folder.
pub(crate) fn pick_cases(cases: &[Case], name: &str) -> Result<BTreeSet<String>> {
    let found = cases
        .iter()
        .filter(|case| crate::map::case_in(&case.name, name))
        .map(|case| case.name.clone());
    let found: BTreeSet<_> = found.collect();
    if found.is_empty() {
        let known = cases.iter().map(|case| case.name.as_str());
        return Err(Error::NotFound(format!(
            "There is no case {name}.{}",
            crate::error::did_you_mean(name, known)
        )));
    }
    Ok(found)
}

pub(crate) fn build_id(identity: &Identity) -> String {
    let what = [
        &identity.tree,
        &identity.toolchain,
        &identity.target,
        &identity.features.join(","),
    ];
    crate::hash(&what.map(|part| part.as_bytes()))[..12].into()
}

pub(crate) fn ms(since: Instant) -> u64 {
    u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// Whether tests that failed in one run are worth running alone. A failed build has no test to name.
pub(crate) fn names_to_repeat(result: &RunResult) -> Vec<String> {
    let names: Vec<String> = result
        .failures()
        .map(|failure| failure.name.clone())
        .collect();
    let tests: Vec<_> = names
        .iter()
        .filter(|name| name.contains('$'))
        .cloned()
        .collect();
    let cases = result
        .cases
        .iter()
        .filter(|case| !case.passed)
        .map(|case| case.case.clone());
    match one_by_one(&tests) {
        Some(_) => tests.into_iter().chain(cases).collect(),
        None => cases.collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;

    #[test]
    fn a_case_that_fails_says_why() {
        let read = |code: i32, out: &str, err: &str| {
            let status = ExitStatus::from_raw(code << 8);
            case_outcome(
                Path::new("/s"),
                &Map::default(),
                "explorer.open",
                status,
                out,
                err,
            )
            .found
        };
        assert!(read(0, "{\"passed\":true}", "").passed);
        // The exit code has the last word.
        assert!(!read(1, "{\"passed\":true}", "").passed);

        let refused =
            "{\"error\":{\"code\":\"not-found\",\"message\":\"There is no fixture x.\"}}\n";
        let failure = read(4, refused, "noise\n").failure.unwrap();
        assert_eq!(
            (failure.code.as_str(), failure.message.as_str()),
            ("not-found", "There is no fixture x.")
        );
        assert_eq!(
            failure.at.as_deref(),
            Some("tests/cases/explorer/open.toml")
        );

        let compiler = "error[E0425]: cannot find value `x`\n --> apps/explorer/src/a.rs:3:1\nerror: could not compile `explorer`\n";
        let failure = read(8, refused, compiler).failure.unwrap();
        assert_eq!(
            (failure.code.as_str(), failure.at.as_deref()),
            ("build-failed", Some("apps/explorer/src/a.rs:3:1"))
        );

        let failure = read(5, "", "").failure.unwrap();
        assert_eq!(failure.code, "timeout");
        assert!(!failure.message.is_empty());
    }
}
