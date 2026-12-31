//! Reading a repository with the git program, so that nothing in it runs.
//!
//! - Git never makes a working tree. It hands over the contents one by one and Doma writes the files, so filters,
//!   attributes, hooks and submodules have no say.
//! - Git sees neither the owner's settings nor the environment, and may use only the one protocol of the address.
//! - Everything is counted while it arrives.

use crate::address::{self, Remote};
use crate::limits::Budget;
use crate::{Error, Limits, Wanted, bundle};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::process::{
    Pid, PidfdFlags, Resource, Rlimit, Signal, kill_process_group, pidfd_open, prlimit,
};
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

/// What Git needs from outside to reach a host: the SSH agent, certificates of the system, and proxies.
const ENVIRONMENT: &[&str] = &[
    "PATH",
    "SSH_AUTH_SOCK",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "NIX_SSL_CERT_FILE",
    "GIT_SSL_CAINFO",
    "CURL_CA_BUNDLE",
    "http_proxy",
    "https_proxy",
    "HTTPS_PROXY",
    "all_proxy",
    "ALL_PROXY",
    "no_proxy",
    "NO_PROXY",
];

/// Options on the command line win over anything a repository says about itself.
const OPTIONS: &[&str] = &[
    "core.hooksPath=/dev/null",
    "core.fsmonitor=false",
    "core.attributesFile=/dev/null",
    // Larger files go to the disk piece by piece instead of through memory.
    "core.bigFileThreshold=32m",
    "credential.helper=",
    "fetch.fsckObjects=true",
    "fetch.recurseSubmodules=false",
    "fetch.writeCommitGraph=false",
    // One pack instead of many small files, so that the limit on the size of a file covers it all.
    "fetch.unpackLimit=1",
    "gc.auto=0",
    "http.followRedirects=initial",
    // A server that sends next to nothing for a minute is gone.
    "http.lowSpeedLimit=100",
    "http.lowSpeedTime=60",
    "maintenance.auto=false",
    "submodule.recurse=false",
    "transfer.bundleURI=false",
];

/// As much of a list of branches as Doma reads. nixpkgs has less than a tenth of this.
const LONGEST_LIST: u64 = 32 * 1024 * 1024;
const LONGEST_ERROR: u64 = 64 * 1024;
const LONGEST_LINK: u64 = 4095;
/// Memory for unpacking a download. A few kilobytes can describe a file of any size.
const MOST_MEMORY: u64 = 2 * 1024 * 1024 * 1024;

/// A repository to read from, and how.
pub(crate) struct Git<'a> {
    remote: &'a Remote,
    limits: &'a Limits,
    ssh_key: Option<PathBuf>,
    /// An empty home, where Git finds no settings and no stored passwords. Repositories go in here as well.
    home: &'a Path,
    until: Until,
}

/// What a name in a repository stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Pin {
    Commit {
        id: String,
        /// What was left of `main/profiles/amber` after the branch.
        path: Option<String>,
    },
    /// The beginning of a commit's ID. Only the repository itself knows the rest.
    Short(String),
}

/// What came out of a repository.
#[derive(Debug)]
pub(crate) struct Tree {
    pub commit: String,
    /// Submodules, which stay empty.
    pub submodules: Vec<String>,
}

fn refused(message: impl Into<String>) -> Error {
    Error::Source(message.into())
}

/// The git program with a clean environment.
pub(crate) fn command(home: &Path) -> Command {
    let mut command = Command::new("git");
    command.env_clear();
    for name in ENVIRONMENT {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    command
        .env("HOME", home)
        .env("LC_ALL", "C")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", "false")
        .env("SSH_ASKPASS_REQUIRE", "never")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_LITERAL_PATHSPECS", "1")
        // Nothing that isn't about to be allowed for one address.
        .env("GIT_ALLOW_PROTOCOL", "none")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // So that its helpers can be stopped together with it.
        .process_group(0);
    for option in OPTIONS {
        command.arg("-c").arg(option);
    }
    command
}

pub(crate) struct Output {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: String,
    /// It said more than it may.
    pub cut_off: bool,
}

/// How long to wait for Git.
#[derive(Clone)]
pub(crate) struct Until {
    at: Instant,
    wanted: Wanted,
}

impl From<Instant> for Until {
    fn from(at: Instant) -> Until {
        Until {
            at,
            wanted: Wanted::default(),
        }
    }
}

/// Stops a process and its helpers when it goes out of scope, however that happens.
struct Running {
    child: Child,
    ended: Option<ExitStatus>,
}

impl Running {
    fn start(command: &mut Command) -> Result<Running, Error> {
        command
            .spawn()
            .map(|child| Running { child, ended: None })
            .map_err(|error| match error.kind() {
                std::io::ErrorKind::NotFound => {
                    refused("Git isn't installed, and Doma needs it to read repositories.")
                }
                _ => refused(format!("Git didn't start: {error}.")),
            })
    }

    fn pid(&self) -> Pid {
        Pid::from_child(&self.child)
    }

    /// Ends the process and whatever it started. The group can't be anyone else's before the process was waited for.
    fn stop(&mut self) -> std::io::Result<ExitStatus> {
        if let Some(status) = self.ended {
            return Ok(status);
        }
        let _ = kill_process_group(self.pid(), Signal::KILL);
        let status = self.child.wait()?;
        self.ended = Some(status);
        Ok(status)
    }

    /// Waits for the end, but not forever. `None` if it had to be stopped.
    fn wait(&mut self, until: &Until) -> Result<Option<ExitStatus>, Error> {
        let failed = |error: std::io::Error| refused(format!("Doma lost track of Git: {error}."));
        if let Some(status) = self.ended {
            return Ok(Some(status));
        }
        let handle =
            pidfd_open(self.pid(), PidfdFlags::empty()).map_err(|error| failed(error.into()))?;
        loop {
            let left = until.at.saturating_duration_since(Instant::now());
            if left.is_zero() {
                self.stop().map_err(failed)?;
                return Ok(None);
            }
            let left = Timespec::try_from(left).unwrap_or(Timespec {
                tv_sec: 3600,
                tv_nsec: 0,
            });
            let mut both = vec![PollFd::new(&handle, PollFlags::IN)];
            // Somebody who hangs up is always heard.
            both.extend(
                until
                    .wanted
                    .line()
                    .map(|line| PollFd::from_borrowed_fd(line, PollFlags::empty())),
            );
            match poll(&mut both, Some(&left)) {
                Ok(0) | Err(rustix::io::Errno::INTR) => continue,
                Ok(_) if both[0].revents().is_empty() => {
                    self.stop().map_err(failed)?;
                    return Ok(None);
                }
                // It has ended with this status. A helper that is left over would keep its output open.
                Ok(_) => return self.stop().map(Some).map_err(failed),
                Err(error) => return Err(failed(error.into())),
            }
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

/// Reads up to a limit. The rest makes the writer fail, which is what it's for.
fn read_some(from: Option<impl Read>, limit: u64) -> (Vec<u8>, bool) {
    let mut bytes = Vec::new();
    if let Some(from) = from {
        let _ = from.take(limit + 1).read_to_end(&mut bytes);
    }
    let cut_off = bytes.len() as u64 > limit;
    bytes.truncate(limit as usize);
    (bytes, cut_off)
}

/// Runs a command that says little. `input` is written once `prepare` has seen the process.
pub(crate) fn run(
    command: &mut Command,
    input: Option<&[u8]>,
    until: impl Into<Until>,
    limit: u64,
    prepare: impl FnOnce(Pid) -> Result<(), Error>,
) -> Result<Option<Output>, Error> {
    let until = until.into();
    if input.is_some() {
        command.stdin(Stdio::piped());
    }
    let mut child = Running::start(command)?;
    prepare(child.pid())?;
    let (stdin, stdout, stderr) = (
        child.child.stdin.take(),
        child.child.stdout.take(),
        child.child.stderr.take(),
    );
    std::thread::scope(|scope| {
        let out = scope.spawn(move || read_some(stdout, limit));
        let err = scope.spawn(move || {
            let mut stderr = stderr;
            let said = read_some(stderr.as_mut(), LONGEST_ERROR).0;
            // Git keeps talking while it works. It must not stop because nobody listens.
            if let Some(mut rest) = stderr {
                let _ = std::io::copy(&mut rest, &mut std::io::sink());
            }
            said
        });
        if let (Some(mut stdin), Some(input)) = (stdin, input) {
            // If Git has already given up, its exit status says so.
            let _ = stdin.write_all(input);
        }
        let status = child.wait(&until);
        let (stdout, cut_off) = out.join().unwrap_or_default();
        let stderr = String::from_utf8_lossy(&err.join().unwrap_or_default()).into_owned();
        Ok(status?.map(|status| Output {
            status,
            stdout,
            stderr,
            cut_off,
        }))
    })
}

/// Quotes a word for the shell that Git starts ssh with.
fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

impl<'a> Git<'a> {
    pub fn new(
        remote: &'a Remote,
        limits: &'a Limits,
        ssh_key: Option<PathBuf>,
        home: &'a Path,
    ) -> Git<'a> {
        Git {
            remote,
            limits,
            ssh_key,
            home,
            until: Until {
                at: Instant::now() + limits.time,
                wanted: limits.wanted.clone(),
            },
        }
    }

    fn command(&self) -> Command {
        let mut command = command(self.home);
        command.current_dir(self.home);
        let protocol = match self.remote {
            Remote::Web(url) if url.scheme() == "http" => "http",
            Remote::Web(_) => "https",
            Remote::Ssh { .. } => "ssh",
            Remote::Folder(_) => "file",
        };
        command.env("GIT_ALLOW_PROTOCOL", protocol);
        if protocol == "http" {
            // This computer itself. A proxy would look for it somewhere else.
            command.env("no_proxy", "*");
        }
        if protocol == "ssh" {
            // Never ask, never wait forever, and give the host nothing but a signature. As when Doma pushes, the first
            // contact with a host is trusted, and one with another key than before never is: a new computer knows no host
            // yet, and opens the owner's repository all the same.
            let mut ssh = String::from(
                "ssh -o BatchMode=yes -o StrictHostKeyChecking=accept-new -o ConnectTimeout=20 \
                 -o ServerAliveInterval=20 -o ServerAliveCountMax=3 \
                 -o ForwardAgent=no -o ForwardX11=no -o ClearAllForwardings=yes -o PermitLocalCommand=no",
            );
            if let Some(key) = self.ssh_key.as_deref().and_then(Path::to_str) {
                ssh += &format!(" -i {}", quoted(key));
            }
            command
                .env("GIT_SSH_COMMAND", ssh)
                .env("GIT_SSH_VARIANT", "ssh");
        }
        command
    }

    fn address(&self) -> &OsStr {
        match self.remote {
            Remote::Web(url) => url.as_str().as_ref(),
            Remote::Ssh { address, .. } => address.as_ref(),
            Remote::Folder(path) => path.as_os_str(),
        }
    }

    /// Finds out what a branch or tag stands for right now. Without a name, it is the branch the repository opens
    /// with. A commit needs no question.
    pub fn pin(&self, revision: Option<&str>, may_have_path: bool) -> Result<Pin, Error> {
        // What the repository calls its main branch.
        let revision = revision.filter(|name| *name != "HEAD");
        if let Some(name) = revision {
            if let Some(id) = address::commit(name) {
                return Ok(Pin::Commit { id, path: None });
            }
            check_name(name)?;
        }
        let mut command = self.command();
        command.arg("ls-remote");
        match revision {
            None => command
                .arg("--end-of-options")
                .arg(self.address())
                .arg("HEAD"),
            Some(_) => command
                .args(["--heads", "--tags", "--end-of-options"])
                .arg(self.address()),
        };
        let output = run(&mut command, None, self.until.clone(), LONGEST_LIST, |_| {
            Ok(())
        })?
        .ok_or_else(|| self.too_slow())?;
        if output.cut_off {
            return Err(refused(format!(
                "{} has too many branches to list. Name a commit instead.",
                self.remote
            )));
        }
        if !output.status.success() {
            return Err(self.explain(&output.stderr));
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let refs: Vec<(&str, String)> = text
            .lines()
            .filter_map(|line| line.split_once('\t'))
            .filter_map(|(id, name)| Some((name, address::commit(id)?)))
            .collect();
        let find = |name: &str| {
            refs.iter()
                .find(|(other, _)| *other == name)
                .map(|(_, id)| id.clone())
        };
        let Some(name) = revision else {
            return match find("HEAD") {
                Some(id) => Ok(Pin::Commit { id, path: None }),
                None => Err(refused(format!(
                    "The repository at {} is empty or has no main branch. If it has others, name one: {}#branch",
                    self.remote, self.remote
                ))),
            };
        };
        let named = |name: &str| {
            let branch = name.strip_prefix("refs/heads/").unwrap_or(name);
            let tag = name.strip_prefix("refs/tags/").unwrap_or(name);
            find(&format!("refs/heads/{branch}"))
                // The commit behind a signed tag, not the tag itself.
                .or_else(|| find(&format!("refs/tags/{tag}^{{}}")))
                .or_else(|| find(&format!("refs/tags/{tag}")))
        };
        if let Some(id) = named(name) {
            return Ok(Pin::Commit { id, path: None });
        }
        if may_have_path {
            for (at, _) in name.rmatch_indices('/') {
                if let Some(id) = named(&name[..at]) {
                    return Ok(Pin::Commit {
                        id,
                        path: Some(name[at + 1..].to_owned()).filter(|path| !path.is_empty()),
                    });
                }
            }
        }
        if (7..40).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Ok(Pin::Short(name.to_ascii_lowercase()));
        }
        let mut branches: Vec<&str> = refs
            .iter()
            .filter_map(|(name, _)| name.strip_prefix("refs/heads/"))
            .collect();
        let more = branches.len() > 5;
        branches.truncate(5);
        Err(refused(format!(
            "{} has no branch, tag or commit named \"{name}\".{}",
            self.remote,
            match (branches.is_empty(), more) {
                (true, _) => String::new(),
                (_, false) => format!(" Its branches are {}.", clean(&branches.join(", "))),
                (_, true) => format!(" Some of its branches are {}.", clean(&branches.join(", "))),
            }
        )))
    }

    /// Downloads one commit and writes its files into `into`, an empty folder.
    pub fn fetch(&self, pin: &Pin, into: &Path) -> Result<Tree, Error> {
        let repository = self.home.join("repository.git");
        let wanted = match pin {
            Pin::Commit { id, .. } => id,
            Pin::Short(id) => id,
        };
        let format = if wanted.len() == 64 { "sha256" } else { "sha1" };
        let mut command = self.command();
        command
            .args(["init", "--quiet", "--bare", "--template="])
            .arg(format!("--object-format={format}"))
            .arg(&repository);
        self.expect(&mut command)?;

        // Just this commit, without its history. Not every server does that, and none knows half an ID. Then
        // everything is fetched, and the commit has to be in it.
        let mut done = false;
        if let Pin::Commit { id, .. } = pin {
            let output = self.download(
                &repository,
                &["--depth=1"],
                &format!("{id}:refs/doma/wanted\n"),
            )?;
            done = output.status.success();
            if !done && !is_about_the_commit(&output.stderr) {
                return Err(self.explain(&output.stderr));
            }
        }
        if !done {
            let output = self.download(
                &repository,
                &[],
                "+refs/heads/*:refs/doma/heads/*\n+refs/tags/*:refs/doma/tags/*\n",
            )?;
            if !output.status.success() {
                return Err(self.explain(&output.stderr));
            }
        }

        let mut command = self.command();
        command
            .arg("--git-dir")
            .arg(&repository)
            .args(["rev-parse", "--verify", "--quiet", "--end-of-options"])
            .arg(format!("{wanted}^{{commit}}"));
        let output = run(&mut command, None, self.until.clone(), 1024, |_| Ok(()))?
            .ok_or_else(|| self.too_slow())?;
        let commit = address::commit(String::from_utf8_lossy(&output.stdout).trim())
            .filter(|_| output.status.success())
            .ok_or_else(|| {
                refused(format!(
                    "{} has no commit {wanted}. It may have been removed since.",
                    self.remote
                ))
            })?;
        let submodules = self.write_files(&repository, &commit, into)?;
        std::fs::remove_dir_all(&repository).map_err(Error::io(&repository))?;
        Ok(Tree { commit, submodules })
    }

    /// Fetches with a limit on what may be written, which the kernel enforces.
    fn download(&self, repository: &Path, options: &[&str], refs: &str) -> Result<Output, Error> {
        let mut command = self.command();
        command
            .arg("--git-dir")
            .arg(repository)
            .args([
                "fetch",
                "--quiet",
                "--no-tags",
                "--no-recurse-submodules",
                "--no-write-fetch-head",
                "--no-auto-maintenance",
            ])
            .args(options)
            .args(["--stdin", "--end-of-options"])
            .arg(self.address());
        let limit = |most| Rlimit {
            current: Some(most),
            maximum: Some(most),
        };
        // Git waits for the names of the branches before it contacts anyone. By then, the limit is in place.
        let output = run(
            &mut command,
            Some(refs.as_bytes()),
            self.until.clone(),
            1024,
            |pid| {
                prlimit(Some(pid), Resource::Fsize, limit(self.limits.bytes))
                    .and_then(|_| prlimit(Some(pid), Resource::Data, limit(MOST_MEMORY)))
                    .map(drop)
                    .map_err(|error| {
                        refused(format!(
                            "Doma couldn't limit the size of the download: {error}."
                        ))
                    })
            },
        )?
        .ok_or_else(|| self.too_slow())?;
        if !output.status.success() && self.reached_the_limit(repository) {
            return Err(Budget::new(self.remote.to_string(), self.limits).too_large());
        }
        Ok(output)
    }

    fn reached_the_limit(&self, repository: &Path) -> bool {
        std::fs::read_dir(repository.join("objects/pack"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| entry.metadata().ok())
            .any(|metadata| metadata.len() >= self.limits.bytes)
    }

    fn expect(&self, command: &mut Command) -> Result<Output, Error> {
        let output = run(command, None, self.until.clone(), LONGEST_ERROR, |_| Ok(()))?
            .ok_or_else(|| self.too_slow())?;
        match output.status.success() {
            true => Ok(output),
            false => Err(self.explain(&output.stderr)),
        }
    }

    /// Writes the files of a commit. Returns the submodules.
    fn write_files(
        &self,
        repository: &Path,
        commit: &str,
        into: &Path,
    ) -> Result<Vec<String>, Error> {
        let mut budget = Budget::new(self.remote.to_string(), self.limits);
        let (files, submodules) = self.list(repository, commit, &mut budget)?;
        let unreadable = || {
            refused(format!(
                "Git couldn't read all files of {}. Try again.",
                self.remote
            ))
        };

        let mut command = self.command();
        command
            .arg("--git-dir")
            .arg(repository)
            .args(["cat-file", "--batch", "--buffer"])
            .stdin(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = Running::start(&mut command)?;
        let (Some(mut stdin), Some(stdout)) = (child.child.stdin.take(), child.child.stdout.take())
        else {
            return Err(unreadable());
        };
        let mut links = Vec::new();
        std::thread::scope(|scope| {
            // In a thread of its own: Git answers before it has read all questions.
            let ids: Vec<&str> = files.iter().map(|file| file.id.as_str()).collect();
            scope.spawn(move || {
                for id in ids {
                    if stdin.write_all(format!("{id}\n").as_bytes()).is_err() {
                        return;
                    }
                }
            });
            // If anything goes wrong, Git has to stop first. Otherwise, the thread would wait for it forever.
            let result = (|| {
                let mut stdout = BufReader::with_capacity(128 * 1024, stdout);
                for file in &files {
                    let mut header = String::new();
                    (&mut stdout)
                        .take(256)
                        .read_line(&mut header)
                        .map_err(|_| unreadable())?;
                    let size: u64 = header
                        .trim_end()
                        .strip_prefix(&format!("{} blob ", file.id))
                        .and_then(|size| size.parse().ok())
                        .ok_or_else(unreadable)?;
                    if size != file.size {
                        return Err(unreadable());
                    }
                    let mut content = (&mut stdout).take(size);
                    if file.kind == Kind::Link {
                        let mut target = Vec::new();
                        content.read_to_end(&mut target).map_err(|_| unreadable())?;
                        links.push((&file.path, target));
                    } else {
                        write_file(into, file, &mut content, &mut budget)?;
                    }
                    if content.limit() != 0 {
                        return Err(unreadable());
                    }
                    let mut end = [0];
                    stdout.read_exact(&mut end).map_err(|_| unreadable())?;
                }
                Ok(())
            })();
            if result.is_err() {
                let _ = child.stop();
            }
            result
        })?;
        // Last, so that no file is ever written through one of them.
        for (path, target) in links {
            let path = into.join(path);
            create_folder_of(&path)?;
            std::os::unix::fs::symlink(OsStr::from_bytes(&target), &path)
                .map_err(Error::io(&path))?;
        }
        child.wait(&self.until)?;
        Ok(submodules)
    }

    /// The files of a commit, checked. Stops at the limit: a small repository can describe billions of files.
    fn list(
        &self,
        repository: &Path,
        commit: &str,
        budget: &mut Budget,
    ) -> Result<(Vec<TreeFile>, Vec<String>), Error> {
        let mut command = self.command();
        command
            .arg("--git-dir")
            .arg(repository)
            .args(["ls-tree", "-r", "-z", "-l", "--full-tree", commit])
            .stderr(Stdio::null());
        let mut child = Running::start(&mut command)?;
        let stdout = child.child.stdout.take();
        let damaged = || {
            refused(format!(
                "The repository at {} is damaged, so Doma doesn't open it.",
                self.remote
            ))
        };
        let mut stdout = BufReader::new(stdout.ok_or_else(damaged)?);
        let mut files = Vec::new();
        let mut submodules = Vec::new();
        let mut total = 0_u64;
        loop {
            let mut line = Vec::new();
            (&mut stdout)
                .take(16 * 1024)
                .read_until(0, &mut line)
                .map_err(|_| damaged())?;
            if line.is_empty() {
                break;
            }
            if line.pop() != Some(0) {
                return Err(damaged());
            }
            let tab = line.iter().position(|b| *b == b'\t').ok_or_else(damaged)?;
            let path = &line[tab + 1..];
            let head = std::str::from_utf8(&line[..tab]).map_err(|_| damaged())?;
            let mut head = head.split_ascii_whitespace();
            let (Some(mode), Some(_), Some(id), Some(size)) =
                (head.next(), head.next(), head.next(), head.next())
            else {
                return Err(damaged());
            };
            check_path(path).map_err(|why| {
                refused(format!(
                    "Doma doesn't open {}, because its file \"{}\" {why}.",
                    self.remote,
                    clean(&String::from_utf8_lossy(path))
                ))
            })?;
            budget.file()?;
            let kind = match mode {
                "100755" => Kind::Program,
                "120000" => Kind::Link,
                "160000" => {
                    submodules.push(clean(&String::from_utf8_lossy(path)));
                    continue;
                }
                mode if mode.starts_with("100") => Kind::File,
                _ => return Err(damaged()),
            };
            let size: u64 = size.parse().map_err(|_| damaged())?;
            total = total.saturating_add(size);
            if total > self.limits.bytes || (kind == Kind::Link && size > LONGEST_LINK) {
                return Err(budget.too_large());
            }
            files.push(TreeFile {
                path: PathBuf::from(OsStr::from_bytes(path)),
                id: id.to_owned(),
                size,
                kind,
            });
        }
        if !child
            .wait(&self.until)?
            .is_some_and(|status| status.success())
        {
            return Err(damaged());
        }
        // A file can't be in another file, or behind a link. Git's own check should have caught this.
        let all: BTreeSet<&Path> = files.iter().map(|file| file.path.as_path()).collect();
        if all.len() != files.len()
            || files.iter().any(|file| {
                file.path
                    .ancestors()
                    .skip(1)
                    .any(|above| all.contains(above))
            })
        {
            return Err(damaged());
        }
        Ok((files, submodules))
    }

    fn too_slow(&self) -> Error {
        refused(format!(
            "{} took longer than {} minutes, so Doma stopped waiting.",
            self.remote,
            self.limits.time.as_secs() / 60
        ))
    }

    /// Git's words in Doma's.
    fn explain(&self, said: &str) -> Error {
        let remote = self.remote;
        let host = remote.host();
        let has = |needles: &[&str]| needles.iter().any(|needle| said.contains(needle));
        refused(if has(&["Permission denied (", "publickey"]) {
            format!(
                "{host} didn't accept this computer's SSH key. Add the key to your account there, or check the address."
            )
        } else if has(&["Host key verification failed"]) {
            format!(
                "{host} isn't the computer it was before, so Doma opened nothing from it. If its owner announced a new key, remove the old one from ~/.ssh/known_hosts."
            )
        } else if has(&[
            "could not read Username",
            "Authentication failed",
            "error: 403",
            "error: 401",
        ]) {
            format!(
                "The repository at {remote} is private or doesn't exist. Doma signs in with an SSH key, so open a private one by its SSH address, such as git@{host}:owner/repository.git."
            )
        } else if has(&[
            "Could not resolve host",
            "Could not resolve hostname",
            "Name or service not known",
        ]) {
            format!("Doma can't find {host}. Check the address and your network connection.")
        } else if has(&[
            "Failed to connect",
            "Couldn't connect",
            "Connection refused",
            "Connection timed out",
            "Operation timed out",
            "Operation too slow",
            "No route to host",
        ]) {
            format!("{host} doesn't answer. Check your network connection, or try again later.")
        } else if has(&[
            "SSL certificate problem",
            "certificate verify",
            "SSL: no alternative certificate",
        ]) {
            format!(
                "{host} can't prove who it is, because its certificate isn't valid. Doma didn't open anything."
            )
        } else if has(&["dubious ownership"]) {
            format!(
                "The repository at {remote} belongs to another user. Copy it into your home folder and open the copy."
            )
        } else if has(&[
            "not found",
            "does not appear to be a git repository",
            "error: 404",
            "does not exist",
        ]) {
            format!("There is no repository at {remote}, or it is private.")
        } else if has(&[
            "Out of memory",
            "out of memory",
            "malloc failed",
            "unable to create thread",
        ]) {
            format!(
                "{remote} holds a file that takes too much memory to unpack, so Doma doesn't open it."
            )
        } else if has(&[
            "fsck error",
            "invalid object",
            "fatal: fsck",
            "bad object",
            "error in object",
            "error in packed object",
        ]) {
            format!(
                "The repository at {remote} holds damaged or unsafe data, so Doma doesn't open it."
            )
        } else {
            let line = said
                .lines()
                .rev()
                .map(str::trim)
                .find(|line| line.starts_with("fatal: ") || line.starts_with("error: "))
                .or_else(|| {
                    said.lines()
                        .rev()
                        .map(str::trim)
                        .find(|line| !line.is_empty())
                })
                .unwrap_or("it gave no reason");
            let line = line
                .trim_start_matches("fatal: ")
                .trim_start_matches("error: ");
            format!("Git couldn't read {remote}: {}", clean(line))
        })
    }
}

/// Whether a download failed because of how it was asked for. Asking for everything can then still work.
fn is_about_the_commit(said: &str) -> bool {
    [
        "unadvertised object",
        "dumb http transport",
        "not our ref",
        "couldn't find remote ref",
        "remote did not send all necessary objects",
        "shallow",
    ]
    .iter()
    .any(|needle| said.contains(needle))
}

/// Text from a stranger, on its way to a window or terminal.
pub(crate) fn clean(text: &str) -> String {
    let mut text: String = text
        .chars()
        .map(|c| if c.is_control() { '\u{fffd}' } else { c })
        .collect();
    if let Some((end, _)) = text.char_indices().nth(300) {
        text.truncate(end);
        text.push('…');
    }
    text
}

/// The names Git allows for a branch or tag.
fn check_name(name: &str) -> Result<(), Error> {
    let fine = !name.is_empty()
        && name.len() <= 1000
        && !name.starts_with(['-', '/', '.'])
        && !name.contains("..")
        && !name.contains("@{")
        && !name.contains("//")
        && !name
            .chars()
            .any(|c| c.is_control() || " ~^:?*[\\".contains(c));
    match fine {
        true => Ok(()),
        false => Err(refused(format!(
            "\"{}\" can't be the name of a branch, tag or commit.",
            clean(name)
        ))),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    File,
    Program,
    Link,
}

#[derive(Debug)]
struct TreeFile {
    path: PathBuf,
    id: String,
    size: u64,
    kind: Kind,
}

fn check_path(path: &[u8]) -> Result<(), &'static str> {
    if path.len() > 4095 {
        return Err("has a name that is too long");
    }
    for name in path.split(|b| *b == b'/') {
        match name {
            b"" | b"." | b".." => return Err("leads out of the repository"),
            _ if bundle::is_git_folder(name) => return Err("is in a folder called .git"),
            _ if name.len() > 255 => return Err("has a name that is too long"),
            _ => {}
        }
    }
    Ok(())
}

fn create_folder_of(path: &Path) -> Result<(), Error> {
    match path.parent() {
        Some(folder) => std::fs::create_dir_all(folder).map_err(Error::io(folder)),
        None => Ok(()),
    }
}

/// `into` belongs to Doma alone, and holds no links while files are written.
fn write_file(
    into: &Path,
    file: &TreeFile,
    content: &mut dyn Read,
    budget: &mut Budget,
) -> Result<(), Error> {
    let path = into.join(&file.path);
    create_folder_of(&path)?;
    let mode = if file.kind == Kind::Program {
        0o755
    } else {
        0o644
    };
    let mut to = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(&path)
        .map_err(Error::io(&path))?;
    budget
        .copy(content, &mut to)?
        .map(drop)
        .map_err(Error::io(&path))
}

/// Files of a working tree, relative to `folder`.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct WorkingTree {
    /// What Git tracks. Some may be gone from the disk.
    pub tracked: Vec<PathBuf>,
    /// New files that Git neither tracks nor ignores.
    pub new: Vec<PathBuf>,
    pub submodules: Vec<PathBuf>,
}

/// Lists a local working tree without staging anything. `None` if the folder isn't in a repository.
pub(crate) fn working_tree(folder: &Path, home: &Path) -> Result<Option<WorkingTree>, Error> {
    let until = Instant::now() + Duration::from_secs(120);
    let ask = |arguments: &[&str]| {
        let mut command = command(home);
        command.arg("-C").arg(folder).args(arguments);
        run(&mut command, None, until, 256 * 1024 * 1024, |_| Ok(()))?
            .ok_or_else(|| refused(format!("Git took too long to list {}.", folder.display())))
    };
    let failed = |said: &str| {
        refused(match said.contains("dubious ownership") {
            true => format!(
                "{} belongs to another user. Copy it into your home folder and open the copy.",
                folder.display()
            ),
            false => format!(
                "Git couldn't list {}: {}",
                folder.display(),
                clean(said.trim())
            ),
        })
    };
    let inside = ask(&["rev-parse", "--is-inside-work-tree"])?;
    if !inside.status.success() {
        if inside.stderr.contains("not a git repository") {
            return Ok(None);
        }
        return Err(failed(&inside.stderr));
    }
    if inside.stdout.trim_ascii() != b"true" {
        return Ok(None);
    }
    let list = |arguments: &[&str]| -> Result<Vec<Vec<u8>>, Error> {
        let output = ask(arguments)?;
        if !output.status.success() || output.cut_off {
            return Err(failed(&output.stderr));
        }
        Ok(output
            .stdout
            .split(|b| *b == 0)
            .filter(|line| !line.is_empty())
            .map(<[u8]>::to_vec)
            .collect())
    };
    let path = |bytes: &[u8]| PathBuf::from(OsStr::from_bytes(bytes));
    let mut tree = WorkingTree::default();
    for line in list(&["ls-files", "-z", "--cached", "--stage"])? {
        let Some(tab) = line.iter().position(|b| *b == b'\t') else {
            continue;
        };
        let file = path(&line[tab + 1..]);
        match line.starts_with(b"160000 ") {
            true => tree.submodules.push(file),
            false => tree.tracked.push(file),
        }
    }
    // An unfinished merge lists a file up to three times.
    tree.tracked.dedup();
    tree.new = list(&["ls-files", "-z", "--others", "--exclude-standard"])?
        .iter()
        .map(|line| path(line))
        .collect();
    Ok(Some(tree))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_that_git_would_misread_are_refused() {
        for name in [
            "--upload-pack=evil",
            "a..b",
            "a b",
            "HEAD~1",
            "HEAD^",
            "a:b",
            "@{-1}",
            "*",
            "",
            "a\nb",
        ] {
            assert!(check_name(name).is_err(), "{name:?}");
        }
        for name in ["main", "feature/x", "v1.0", "refs/heads/main", "ada/größe"] {
            check_name(name).unwrap();
        }
    }

    #[test]
    fn paths_that_leave_or_run_are_refused() {
        for path in [
            &b"../x"[..],
            b"a/../../x",
            b"/etc/passwd",
            b"a//b",
            b"./a",
            b".git/hooks/post-checkout",
            b"a/.GIT/config",
        ] {
            assert!(check_path(path).is_err());
        }
        check_path(b".gitignore").unwrap();
        check_path(b"assets/harbor.jpg").unwrap();
        check_path(b"home/caf\xe9").unwrap();
    }

    #[test]
    fn a_stranger_cannot_draw_on_the_terminal() {
        assert_eq!(clean("a\u{1b}[31mb\nc"), "a\u{fffd}[31mb\u{fffd}c");
        assert_eq!(clean(&"x".repeat(1000)).chars().count(), 301);
    }

    #[test]
    fn a_program_that_does_not_end_is_stopped_with_its_helpers() {
        let started = Instant::now();
        let mut command = Command::new("sh");
        command
            .args(["-c", "sleep 1000 & sleep 1000"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0);
        let until = Instant::now() + Duration::from_millis(50);
        // The helper holds the pipes open, so this would hang if only the shell were stopped.
        assert!(
            run(&mut command, None, until, 10, |_| Ok(()))
                .unwrap()
                .is_none()
        );
        assert!(started.elapsed() < Duration::from_secs(30));
        // So does somebody who doesn't want it any more, long before it is late.
        let (wanted, kept) = Wanted::while_kept().unwrap();
        let until = Until {
            at: Instant::now() + Duration::from_secs(1000),
            wanted,
        };
        let stops = std::thread::spawn(move || drop(kept));
        assert!(
            run(&mut command, None, until, 10, |_| Ok(()))
                .unwrap()
                .is_none()
        );
        stops.join().unwrap();
        assert!(started.elapsed() < Duration::from_secs(60));
    }

    #[test]
    fn a_program_that_never_stops_talking_is_cut_off() {
        let mut command = Command::new("sh");
        command
            .args(["-c", "yes >&2 & yes; kill $!; exit 3"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0);
        let until = Instant::now() + Duration::from_secs(30);
        let output = run(&mut command, None, until, 10, |_| Ok(()))
            .unwrap()
            .unwrap();
        assert!(output.cut_off);
        assert_eq!(output.stdout.len(), 10);
    }

    #[test]
    fn the_key_is_one_word_for_the_shell() {
        assert_eq!(quoted("/home/a b/it's"), r"'/home/a b/it'\''s'");
    }
}
