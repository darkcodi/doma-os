//! Only a separate Cargo run on placeholders can populate this cache. A project's
//! real build scripts, tests and edited target directory are never donors.
//! Cargo 1.100 keeps a whole unit (including its fingerprints) in one directory.
//! Older or unknown layouts fall back to the worktree's ordinary Cargo build.

use crate::downloads::{PUBLIC, Plan};
use crate::output::Output;
use crate::request::{Request, open_regular};
use crate::{Cancellation, Engine, Job, Lockfile, Report, cache, selection::Selection, skeleton};
use anyhow::{Context, Result, ensure};
use rustix::fs::{
    AtFlags, CWD, Mode, OFlags, RenameFlags, ResolveFlags, ioctl_ficlone, mkdirat, openat, openat2,
    renameat_with, statat,
};
use rustix::io::Errno;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::fs::{self, File, Permissions};
use std::io::{self, Read};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use tempfile::{NamedTempFile, TempDir};
use walkdir::WalkDir;

mod graph;
#[cfg(test)]
pub(crate) mod tests;

const MAX_UNITS: usize = 32_768;

pub(crate) fn eligible(job: &Job, request: &Request) -> Option<Vec<String>> {
    skeleton::args(job, request)
}

pub(crate) fn graph(job: &Job) -> Option<[u8; 32]> {
    Some(graph::resolve(job, &[])?.key)
}

#[derive(Default)]
pub(crate) struct Units(BTreeSet<PathBuf>);

fn package(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn hex(value: &str, len: usize) -> bool {
    value.len() == len && value.bytes().all(|b| b.is_ascii_hexdigit())
}

impl Units {
    // Cargo output is input from a sandbox. Admit just the two components
    // needed to identify a registry unit, never a path supplied by a process.
    pub(crate) fn message(&mut self, message: &Value) {
        let Some((name, _)) = message["package_id"]
            .as_str()
            .and_then(|id| id.strip_prefix(PUBLIC)?.strip_prefix('#')?.split_once('@'))
        else {
            return;
        };
        if !package(name) || self.0.len() >= MAX_UNITS {
            return;
        }
        let path = match message["reason"].as_str() {
            Some("compiler-artifact") => message["filenames"][0].as_str(),
            Some("build-script-executed") => message["out_dir"].as_str(),
            _ => None,
        };
        let Some(path) = path.and_then(|p| p.strip_prefix("/target/.doma/")) else {
            return;
        };
        let mut parts = path.split('/');
        if let (Some(tool), Some("debug"), Some("build"), Some(dir), Some(id), Some("out")) = (
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
            parts.next(),
        ) && hex(tool, 64)
            && dir == name
            && hex(id, 16)
        {
            self.0.insert(Path::new(name).join(id));
        }
    }
}

pub(crate) struct Seed {
    scope: PathBuf,
    command: Option<PathBuf>,
    build: PathBuf,
    args: Vec<String>,
    state: PathBuf,
    gib: u32,
    registry: BTreeSet<PathBuf>,
    // Holds both the private scratch space and the in-flight claim until
    // the caller is finished with the dependency sandbox.
    preparing: OnceLock<(TempDir, File)>,
    lease: cache::Lease,
}

fn digest(value: &impl serde::Serialize) -> Option<String> {
    let bytes = Sha256::digest(serde_json::to_vec(value).ok()?);
    Some(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

impl Seed {
    pub(crate) fn new(
        engine: &Engine,
        job: &Job,
        request: &Request,
        plan: Option<&Plan>,
        locks: &[Lockfile],
        selection: &Selection,
        report: &Report,
    ) -> Option<Self> {
        let state = &engine.state;
        let gib = engine.config.cache_gib;
        if gib == 0
            || report
                .toolchain
                .strip_prefix("rustc 1.")?
                .split('.')
                .next()?
                .parse::<usize>()
                .ok()?
                < 100
        {
            return None;
        }
        let args = eligible(job, request)?;
        let build = selection.build_dir(report).ok()?;
        let plan = plan?;
        let plan_key = plan.key?;
        let graph = graph::resolve(job, locks)?;
        // A new local package can borrow compatible dependency units.
        // Only a matching full manifest and lock digest can skip its own
        // preparation. The build directory includes the exact compiler,
        // resolved backend, package overrides and linker.
        let key = digest(&(
            &job.project_key,
            job.permissions,
            &plan.host,
            graph.key,
            &build,
            &job.env,
        ))?;
        let scope = state.join("seeds").join(key);
        // After fetch changes Cargo.lock the plan still describes the old
        // file. Borrow units from the matching graph, but neither read nor
        // publish an exact command index until the client sends the new lock.
        let command = if locks.is_empty() {
            Some(scope.join("jobs").join(digest(&(plan_key, &args))?))
        } else {
            None
        };
        let lease = cache::Lease::acquire(state, &scope, gib).ok()?;
        Some(Self {
            scope,
            command,
            build: Path::new(&build)
                .strip_prefix("/target")
                .ok()?
                .join("debug/build"),
            args,
            state: state.to_owned(),
            gib,
            registry: graph.registry,
            preparing: OnceLock::new(),
            lease,
        })
    }

    pub(crate) fn ready(&self) -> bool {
        self.command.as_ref().is_some_and(|path| path.is_file())
    }

    pub(crate) fn job(&self, job: &Job, stop: &Cancellation) -> Option<Job> {
        let command = self.command.as_ref()?;
        // Existing targets must never recompile their dependencies merely
        // to fill a new cache. They can still import missing units below.
        if stop.cancelled()
            || self.ready()
            || openat2(
                File::open(&job.target).ok()?,
                &self.build,
                OFlags::DIRECTORY | OFlags::RDONLY | OFlags::CLOEXEC,
                Mode::empty(),
                ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS,
            )
            .is_ok()
        {
            return None;
        }
        fs::create_dir_all(command.parent()?).ok()?;
        let claim = File::options()
            .create(true)
            .append(true)
            .open(command.with_extension("lock"))
            .ok()?;
        claim.try_lock().ok()?;
        if self.ready() {
            return None;
        }
        let dir = tempfile::Builder::new()
            .prefix("dependencies-")
            .tempdir_in(self.state.join("scratch"))
            .ok()?;
        let warm = skeleton::make(job, self.args.clone(), dir.path())?;
        self.preparing.set((dir, claim)).ok()?;
        // Different packages and features can still have most of their graph
        // in common. Only new commands need to consider the whole scope.
        self.available(&warm.target, stop);
        (!stop.cancelled()).then_some(warm)
    }

    fn available(&self, target: &Path, stop: &Cancellation) -> bool {
        let mut found = false;
        if let Ok(entries) = fs::read_dir(self.scope.join("units")) {
            for package in entries.flatten() {
                if stop.cancelled() {
                    return false;
                }
                if let Ok(ids) = fs::read_dir(package.path()) {
                    for id in ids.flatten() {
                        if stop.cancelled() {
                            return false;
                        }
                        let unit = PathBuf::from(package.file_name()).join(id.file_name());
                        found |= self.install(target, &unit, stop).is_ok();
                    }
                }
            }
        }
        found
    }

    pub(crate) fn publish(&self, target: &Path, output: &Output, stop: &Cancellation) -> bool {
        let Some((dir, _)) = self.preparing.get() else {
            return false;
        };
        if stop.cancelled()
            || !output.finished
            || output.report.status != 0
            || output.report.cancelled
            || dir.path().join("target") != target
        {
            return false;
        }
        self.lease.changed();
        let mut ready = Vec::new();
        let mut remaining = u64::from(self.gib) << 30;
        for unit in &output.registry.0 {
            if stop.cancelled() {
                return false;
            }
            if unit
                .parent()
                .is_none_or(|name| !self.registry.contains(name))
            {
                continue;
            }
            if remaining == 0 {
                break;
            }
            if transfer(
                &self.state,
                target,
                &self.build.join(unit),
                &self.scope,
                &Path::new("units").join(unit),
                &mut remaining,
                stop,
            )
            .is_ok()
            {
                ready.push(unit);
            }
        }
        !stop.cancelled() && !ready.is_empty() && self.index(&ready).is_ok()
    }

    fn index(&self, units: &[&PathBuf]) -> Result<()> {
        let mut index = NamedTempFile::new_in(&self.scope)?;
        serde_json::to_writer(&mut index, units)?;
        index.persist_noclobber(self.command.as_ref().context("Missing command index.")?)?;
        Ok(())
    }

    fn install(&self, target: &Path, unit: &Path, stop: &Cancellation) -> Result<()> {
        let Some((name, id)) = unit.to_str().and_then(|u| u.split_once('/')) else {
            anyhow::bail!("Invalid unit.");
        };
        ensure!(
            package(name) && hex(id, 16) && self.registry.contains(Path::new(name)),
            "Invalid unit."
        );
        let mut remaining = u64::MAX;
        transfer(
            &self.state,
            &self.scope,
            &Path::new("units").join(unit),
            target,
            &self.build.join(unit),
            &mut remaining,
            stop,
        )
    }

    pub(crate) fn restore(&self, target: &Path, stop: &Cancellation) -> bool {
        // For a known command, a small index replaces a recursive cache walk.
        let Some(file) = self.command.as_ref().and_then(|path| File::open(path).ok()) else {
            return self.available(target, stop);
        };
        let Ok(units) = serde_json::from_reader::<_, Vec<PathBuf>>(io::BufReader::new(file)) else {
            return false;
        };
        let mut found = false;
        for unit in units {
            if stop.cancelled() {
                return false;
            }
            found |= self.install(target, &unit, stop).is_ok();
        }
        found
    }
}

// A previous sandbox can have left a link at any level of its private target.
// Walk one component at a time and retain the actual parent for the rename.
fn parent(root: &Path, path: &Path) -> Result<File> {
    let mut dir = File::open(root)?;
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    for name in path.parent().unwrap().iter() {
        dir = match openat(&dir, name, flags, Mode::empty()) {
            Err(Errno::NOENT) => {
                match mkdirat(&dir, name, Mode::RWXU) {
                    Ok(()) | Err(Errno::EXIST) => {}
                    Err(e) => return Err(e.into()),
                }
                openat(&dir, name, flags, Mode::empty())?
            }
            result => result?,
        }
        .into();
    }
    Ok(dir)
}

fn transfer(
    state: &Path,
    source: &Path,
    from: &Path,
    destination: &Path,
    to: &Path,
    remaining: &mut u64,
    stop: &Cancellation,
) -> Result<()> {
    ensure!(!stop.cancelled(), "Build cancelled.");
    let dir = parent(destination, to)?;
    let id = to.file_name().unwrap();
    if let Ok(info) = statat(&dir, id, AtFlags::SYMLINK_NOFOLLOW) {
        // Never repair or overwrite even part of an existing private unit.
        ensure!(
            rustix::fs::FileType::from_raw_mode(info.st_mode) == rustix::fs::FileType::Directory,
            "Invalid unit destination."
        );
        return Ok(());
    }
    let _source_dir = openat2(
        File::open(source)?,
        from,
        OFlags::DIRECTORY | OFlags::RDONLY | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS,
    )?;
    let input = source.join(from);
    let stage = tempfile::tempdir_in(state.join("scratch"))?;
    // Source is either the just-reaped private warm-up or a server-only
    // completed unit. The real project's target is never read here.
    for (count, entry) in WalkDir::new(&input)
        .follow_root_links(false)
        .into_iter()
        .enumerate()
    {
        ensure!(!stop.cancelled(), "Build cancelled.");
        let entry = entry?;
        ensure!(count < 16_384 && entry.depth() < 64, "Unit too large.");
        let path = entry.path().strip_prefix(&input)?;
        let dest = stage.path().join(path);
        if entry.file_type().is_dir() {
            if !path.as_os_str().is_empty() {
                fs::create_dir(dest)?;
            }
            continue;
        }
        ensure!(entry.file_type().is_file(), "Not a regular file.");
        let mut file = open_regular(&input, path)?;
        let meta = file.metadata()?;
        ensure!(
            meta.nlink() == 1 && meta.len() <= *remaining,
            "Invalid unit file."
        );
        *remaining -= meta.len();
        let mut copy = File::create_new(dest)?;
        if ioctl_ficlone(&copy, &file).is_err() {
            let mut left = meta.len();
            while left != 0 {
                ensure!(!stop.cancelled(), "Build cancelled.");
                let len = left.min(8 * 1024 * 1024);
                ensure!(
                    io::copy(&mut file.by_ref().take(len), &mut copy)? == len,
                    "Short copy."
                );
                left -= len;
            }
        }
        let mode = if meta.mode() & 0o111 != 0 {
            0o700
        } else {
            0o600
        };
        copy.set_permissions(Permissions::from_mode(mode))?;
        copy.set_modified(meta.modified()?)?;
    }
    // Cargo sees a whole directory or nothing, even after interruption or
    // when another worktree finished the same dependency in the meantime.
    ensure!(!stop.cancelled(), "Build cancelled.");
    match renameat_with(CWD, stage.path(), &dir, id, RenameFlags::NOREPLACE) {
        Ok(()) | Err(Errno::EXIST) => Ok(()),
        Err(e) => Err(e.into()),
    }
}
