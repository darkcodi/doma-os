//! Cargo can leave old executables in its target directory. Only executables
//! reported for this invocation and reviewed in the installed recipe may leave
//! the sandbox. The installer sees plain bytes in plan order, never store paths.

use super::*;
use crate::files::{Index, Item};
use crate::store::Store;
use doma_build_engine::Artifact;
use std::io::{self, BufReader};
use std::os::fd::AsRawFd;

#[derive(Serialize)]
struct Program<'a> {
    name: &'a str,
    size: u64,
    sha256: &'a str,
}

fn path(name: &str) -> PathBuf {
    Path::new("debug").join(name)
}

pub(super) fn manifest(
    plan: &Plan,
    target: &Path,
    cache: &Path,
    artifacts: &[Artifact],
) -> Result<Manifest> {
    let mut index = Index::load(&cache.join("outputs"), target)?;
    let root = File::open(target)?;
    let mut files = Manifest::new();
    for name in &plan.outputs {
        let relative = path(name);
        ensure!(
            artifacts.iter().any(|item| {
                item.relative == relative
                    && item.source.is_none()
                    // Cargo calls only a program an executable.
                    && (item.executable || name == recipe::LIBRARY)
                    && item.debug_assertions == Some(false)
            }),
            "Cargo did not produce a system build of {name}."
        );
        files.insert(relative.clone(), index.file(&root, &relative)?);
    }
    index.save()?;
    Ok(files)
}

fn describe<'a>(plan: &'a Plan, files: &'a Manifest) -> Result<Vec<Program<'a>>> {
    files::validate(files, false)?;
    ensure!(
        plan.outputs.len() == files.len(),
        "Invalid list of programs."
    );
    plan.outputs
        .iter()
        .map(|name| {
            let Some(Item::File {
                size,
                hash,
                execute: true,
            }) = files.get(&path(name))
            else {
                bail!("The server did not send the requested programs.");
            };
            ensure!(*size > 0, "A returned program is empty.");
            Ok(Program {
                name,
                size: *size,
                sha256: hash,
            })
        })
        .collect()
}

struct Count<'a, W>(&'a mut W, u64);
impl<W: Write> Write for Count<'_, W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let n = self.0.write(bytes)?;
        self.1 += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

pub(super) fn write(
    wire: &mut (impl Read + Write),
    target: &Path,
    files: &Manifest,
    transfer: &mut Transfer,
) -> Result<()> {
    let wanted: Vec<PathBuf> = receive(wire)?;
    let mut out = Count(wire, 0);
    files::send(&mut out, target, files, &wanted)?;
    transfer.downloaded_files = wanted.len() as u64;
    transfer.downloaded_bytes = out.1;
    Ok(())
}

pub(super) fn read(
    wire: &mut (impl Read + Write),
    plan: &Plan,
    files: &Manifest,
    builder: &Builder,
    stop: &Cancellation,
    job: &mut Recorder,
) -> Result<File> {
    let programs = describe(plan, files)?;
    let cache = &builder.state.cache;
    if builder.remote.is_none() {
        // Both ends of this authenticated Unix socket have the same cache.
        // The server holds the worktree lease until we acknowledge the copy.
        // Ask for no compressed files and never take a host path from the wire.
        let key = client_key("local")?;
        let target = Store::target_path(&key, &key)?;
        send(wire, &Vec::<PathBuf>::new())?;
        let root = File::open(cache)?;
        return handoff(cache, &programs, stop, job, "Returning files", |name| {
            files::open(&root, &target.join(path(name)))
        });
    }
    let saved = cache.join("folder-programs-v3");
    private(&saved)?;
    let root = File::open(&saved)?;
    // Keep one generation of non-executable files. Only changes travel back
    // over the paired connection. Recheck even reused bytes during handoff.
    let mut index = Index::load(&cache.join("outputs"), &saved)?;
    let mut wanted = Vec::new();
    let mut size = 0;
    for program in &programs {
        let relative = path(program.name);
        if !matches!(index.file(&root, &relative), Ok(Item::File { hash, size, .. })
            if hash == program.sha256 && size == program.size)
        {
            size += program.size;
            wanted.push(relative);
        }
    }
    send(wire, &wanted)?;
    let mut received = 0;
    if !wanted.is_empty() {
        job.file_progress("Returning files", 0, wanted.len())?;
    }
    let limit = size + size / 8 + 1024 * 1024;
    let mut input = BufReader::new(wire.take(limit));
    files::receive(&mut input, files, &wanted, |name, hash, _, bytes| {
        ensure!(!stop.cancelled(), "The build was cancelled.");
        files::install(&root, name, hash, false, bytes)?;
        received += 1;
        job.file_progress("Returning files", received, wanted.len())
    })?;
    index.save()?;
    handoff(cache, &programs, stop, job, "Saving the results", |name| {
        files::open(&root, &path(name))
    })
}

fn handoff(
    cache: &Path,
    programs: &[Program<'_>],
    stop: &Cancellation,
    job: &mut Recorder,
    stage: &str,
    open: impl Fn(&str) -> Result<File>,
) -> Result<File> {
    let mut out = tempfile::tempfile_in(cache)?;
    let description = serde_json::to_vec(programs)?;
    out.write_all(&(description.len() as u64).to_be_bytes())?;
    out.write_all(&description)?;
    job.file_progress(stage, 0, programs.len())?;
    for (i, program) in programs.iter().enumerate() {
        ensure!(!stop.cancelled(), "The build was cancelled.");
        let source = open(program.name)?;
        ensure!(
            source.metadata()?.len() == program.size,
            "The returned program changed size."
        );
        let mut body = source.take(program.size);
        out.write_all(&program.size.to_be_bytes())?;
        files::checked_copy(
            &mut guard::executable(program.name, &mut body),
            &mut out,
            program.sha256,
        )?;
        ensure!(body.limit() == 0, "The returned program is incomplete.");
        job.file_progress(stage, i + 1, programs.len())?;
    }
    Ok(File::open(format!("/proc/self/fd/{}", out.as_raw_fd()))?)
}
