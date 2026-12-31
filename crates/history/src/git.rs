//! Running the git program, the only thing in Doma that touches Git's own files.
//!
//! Every call has a clean environment and settings of its own, so neither the owner's Git settings nor a file in the
//! repository changes what Doma does: no hooks, no filters, no pager, no editor, no prompt, no helper programs.

use crate::beneath::Root;
use crate::cancel::Cancel;
use crate::error::{Error, Result};
use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

/// Settings for every call. They win over those in the repository.
const SETTINGS: &[&str] = &[
    // Nothing from elsewhere runs.
    "core.hooksPath=/dev/null",
    "core.fsmonitor=false",
    "credential.helper=",
    "protocol.ext.allow=never",
    "core.excludesFile=/dev/null",
    "core.attributesFile=/dev/null",
    "submodule.recurse=false",
    "fetch.recurseSubmodules=false",
    "push.recurseSubmodules=no",
    // Files are stored byte for byte, under whatever name they have.
    "core.autocrlf=false",
    "core.safecrlf=false",
    "core.symlinks=true",
    "core.fileMode=true",
    "core.ignoreCase=false",
    "core.precomposeUnicode=false",
    "core.protectNTFS=false",
    "core.protectHFS=false",
    "core.quotePath=false",
    "core.sparseCheckout=false",
    "index.sparse=false",
    "core.splitIndex=false",
    "core.untrackedCache=false",
    // A repository that lost power is still a repository.
    "core.fsync=all",
    // Tidying up happens when Doma says so, never behind its back.
    "gc.auto=0",
    "maintenance.auto=false",
    "commit.gpgSign=false",
    "push.gpgSign=false",
    "push.followTags=false",
    "diff.renames=false",
    "diff.noprefix=false",
    "diff.mnemonicPrefix=false",
    "log.showSignature=false",
    "color.ui=false",
    // A server that stops answering doesn't keep a job running for ever.
    "http.lowSpeedLimit=100",
    "http.lowSpeedTime=60",
];

/// Variables that a child gets from Doma: how to find programs, the network and an SSH agent.
const PASSED_ON: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "TMPDIR",
    "SSH_AUTH_SOCK",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "NIX_SSL_CERT_FILE",
    "http_proxy",
    "https_proxy",
    "HTTPS_PROXY",
    "all_proxy",
    "ALL_PROXY",
    "no_proxy",
    "NO_PROXY",
];

#[derive(Debug, Clone)]
pub(crate) struct Git {
    program: PathBuf,
    /// The profile folder.
    pub(crate) work: PathBuf,
    /// The folder with Git's own files, `.git` as a rule.
    pub(crate) dir: PathBuf,
    pub(crate) prefix: Option<String>,
}

pub(crate) struct Output {
    pub success: bool,
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    /// What Git said, without its indentation and empty lines.
    pub said: String,
}

impl Output {
    pub(crate) fn text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).trim_end().into()
    }
}

/// One run of git that hasn't started yet.
pub(crate) struct Call<'a> {
    git: &'a Git,
    /// With settings and environment.
    command: Command,
    /// The subcommand and what follows it.
    args: Vec<OsString>,
    /// For error messages: "Doma couldn't …".
    doing: &'a str,
    input: Vec<u8>,
    cancel: Option<&'a Cancel>,
}

/// When it is on a virtual screen, whose clock stands still: `DOMA_CLOCK`. So pictures of History are the same every time.
pub fn standing_clock() -> Option<String> {
    std::env::var_os("DOMA_SCREEN")?;
    let time = std::env::var("DOMA_CLOCK").ok()?;
    // Git would refuse to work with anything that isn't a time.
    let is_time = time.starts_with(|c: char| c.is_ascii_digit()) && time.contains('T');
    is_time.then_some(time)
}

impl Git {
    pub(crate) fn new(program: &Path, work: &Path, dir: &Path) -> Git {
        Git {
            program: program.into(),
            work: work.into(),
            dir: dir.into(),
            prefix: None,
        }
    }

    /// Git's own folder. `dir` has no links, because Git has followed them.
    pub(crate) fn folder(&self) -> Result<Root> {
        Root::exactly(&self.dir)
    }

    /// The folder that these versions are of. It is the one that has this `.git` in it: where its path leads by now says nothing.
    pub(crate) fn root(&self) -> Result<Root> {
        let checkout = self.checkout().work;
        let root = Root::open(&checkout)?;
        // The owner may keep Git's files somewhere else, behind a link or a file with the path.
        let there = match root.read(".git") {
            Ok(Some(text)) => {
                let path = text.strip_prefix(b"gitdir: ").unwrap_or_default();
                OsStr::from_bytes(path.trim_ascii_end()).to_owned()
            }
            _ => ".git".into(),
        };
        let there = Root::open(&root.way().join(there));
        if !there.is_ok_and(|there| {
            self.folder()
                .and_then(|dir| dir.is(&there))
                .unwrap_or(false)
        }) {
            return Err(Error::KeepsChanging(checkout));
        }
        match &self.prefix {
            Some(prefix) => (root.folder(prefix)?)
                .ok_or_else(|| crate::error::at(&self.work)(std::io::ErrorKind::NotFound.into())),
            None => Ok(root),
        }
    }

    /// `doing` completes the sentence "Doma couldn't …".
    pub(crate) fn call<'a>(&'a self, doing: &'a str) -> Call<'a> {
        let mut command = Command::new(&self.program);
        command.env_clear();
        for name in PASSED_ON {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
        // A journaled rename removes the old working folder before updating
        // the branch and index. Those last commands only need the checkout.
        let work = if self.prefix.is_some() && !self.work.exists() {
            self.dir.parent().unwrap_or(&self.work)
        } else {
            &self.work
        };
        command
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .env("GIT_NO_LAZY_FETCH", "1")
            // Some messages are recognized, so they have to be in English.
            .env("LC_ALL", "C")
            .env("GIT_DIR", &self.dir)
            .env("GIT_WORK_TREE", work)
            .current_dir(work)
            .arg("--no-pager");
        if let Some(time) = standing_clock() {
            command
                .env("GIT_AUTHOR_DATE", &time)
                .env("GIT_COMMITTER_DATE", &time);
        }
        for setting in SETTINGS {
            command.arg("-c").arg(setting);
        }
        Call {
            git: self,
            command,
            args: Vec::new(),
            doing,
            input: Vec::new(),
            cancel: None,
        }
    }
}

impl<'a> Call<'a> {
    pub(crate) fn arg(mut self, arg: impl AsRef<OsStr>) -> Self {
        self.args.push(arg.as_ref().into());
        self
    }

    pub(crate) fn args<S: AsRef<OsStr>>(mut self, args: impl IntoIterator<Item = S>) -> Self {
        self.args
            .extend(args.into_iter().map(|a| a.as_ref().into()));
        self
    }

    pub(crate) fn env(mut self, name: &str, value: impl AsRef<OsStr>) -> Self {
        self.command.env(name, value);
        self
    }

    pub(crate) fn input(mut self, input: impl Into<Vec<u8>>) -> Self {
        self.input = input.into();
        self
    }

    /// A setting for this call only.
    pub(crate) fn setting(mut self, setting: &str) -> Self {
        self.command.args(["-c", setting]);
        self
    }

    /// Another index than the owner's.
    pub(crate) fn index(self, index: &Path) -> Self {
        self.env("GIT_INDEX_FILE", index)
    }

    /// Writes new objects into `objects` instead of the repository. Those in the repository can still be read.
    pub(crate) fn objects(mut self, objects: &Path) -> Self {
        // A list that Git splits at colons, unless the entry is in quotes.
        let mut quoted = vec![b'"'];
        for &byte in self.git.dir.join("objects").as_os_str().as_bytes() {
            if matches!(byte, b'"' | b'\\') {
                quoted.push(b'\\');
            }
            quoted.push(byte);
        }
        quoted.push(b'"');
        self.command
            .env("GIT_OBJECT_DIRECTORY", objects)
            .env(
                "GIT_ALTERNATE_OBJECT_DIRECTORIES",
                OsString::from_vec(quoted),
            )
            // Thrown away in a moment. No need to wait for the disk.
            .args(["-c", "core.fsync=none"]);
        self
    }

    /// Can be stopped from another thread, together with the programs that Git starts.
    pub(crate) fn cancel(mut self, cancel: &'a Cancel) -> Self {
        self.cancel = Some(cancel);
        self.command.process_group(0);
        self
    }

    /// Runs it. A failure of git is for the caller to understand.
    pub(crate) fn output(mut self) -> Result<Output> {
        if self.cancel.is_some_and(Cancel::is_cancelled) {
            return Err(Error::Cancelled);
        }
        self.command
            .args(&self.args)
            .stdin(if self.input.is_empty() {
                Stdio::null()
            } else {
                Stdio::piped()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = self.command.spawn().map_err(Error::NoGit)?;
        if let Some(cancel) = self.cancel {
            cancel.watch(&child);
        }
        let (stdin, stdout, stderr) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take());
        let input = std::mem::take(&mut self.input);
        // All three at once: Git may write before it has read everything, and would wait for ever.
        let (out, err) = std::thread::scope(|scope| {
            scope.spawn(move || {
                if let Some(mut stdin) = stdin {
                    // Git ends early when it doesn't like what it reads. Its exit code says so.
                    let _ = stdin.write_all(&input);
                }
            });
            let err = scope.spawn(move || read_all(stderr));
            (read_all(stdout), err.join().unwrap_or_default())
        });
        let status = match self.cancel {
            Some(cancel) => cancel.wait(&mut child),
            None => child.wait(),
        }
        .map_err(Error::NoGit)?;
        if !status.success() && self.cancel.is_some_and(Cancel::is_cancelled) {
            return Err(Error::Cancelled);
        }
        Ok(Output {
            success: status.success(),
            code: status.code(),
            stdout: out,
            said: said(&err),
        })
    }

    /// Runs it. Anything but success is an error.
    pub(crate) fn run(self) -> Result<Output> {
        let (git, doing) = (self.git, self.doing);
        let output = self.output()?;
        if output.success {
            Ok(output)
        } else {
            Err(git.failed(doing, &output))
        }
    }

    pub(crate) fn text(self) -> Result<String> {
        Ok(self.run()?.text())
    }

    /// Starts it for a conversation, such as `cat-file --batch`.
    pub(crate) fn talk(mut self) -> Result<Talk<'a>> {
        self.command
            .args(&self.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = self.command.spawn().map_err(Error::NoGit)?;
        let (stdin, stdout) = (child.stdin.take(), child.stdout.take());
        Ok(Talk {
            git: self.git,
            doing: self.doing,
            child,
            stdin,
            stdout,
        })
    }
}

impl Git {
    pub(crate) fn failed(&self, doing: &str, output: &Output) -> Error {
        if output.said.contains(".lock': File exists") {
            return Error::Busy(self.work.clone());
        }
        let said = match (output.said.as_str(), output.code) {
            ("", Some(code)) => format!("nothing, but it ended with code {code}."),
            ("", None) => "nothing, it was stopped.".into(),
            (said, _) => said.into(),
        };
        Error::Git {
            doing: doing.into(),
            said,
        }
    }
}

/// A git that answers while it is asked.
pub(crate) struct Talk<'a> {
    git: &'a Git,
    doing: &'a str,
    child: Child,
    pub(crate) stdin: Option<ChildStdin>,
    pub(crate) stdout: Option<ChildStdout>,
}

impl Talk<'_> {
    /// Waits for the end. Close both sides first.
    pub(crate) fn end(mut self) -> Result<()> {
        self.stdin.take();
        self.stdout.take();
        let err = read_all(self.child.stderr.take());
        let status = self.child.wait().map_err(Error::NoGit)?;
        if status.success() {
            return Ok(());
        }
        let output = Output {
            success: false,
            code: status.code(),
            stdout: Vec::new(),
            said: said(&err),
        };
        Err(self.git.failed(self.doing, &output))
    }
}

impl Drop for Talk<'_> {
    fn drop(&mut self) {
        // After an error in between. A git that has ended already doesn't mind.
        self.stdin.take();
        self.stdout.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn read_all(from: Option<impl Read>) -> Vec<u8> {
    let mut all = Vec::new();
    if let Some(mut from) = from {
        // What was read before an error is still worth showing.
        let _ = from.read_to_end(&mut all);
    }
    all
}

/// Git's words without `fatal:`, hints and empty lines, and without a password that was part of an address.
fn said(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    // Progress is written over itself with carriage returns.
    let lines = text.split(['\n', '\r']).map(str::trim);
    let lines = lines.filter(|line| !line.is_empty() && !line.starts_with("hint:"));
    let lines = lines.map(|line| {
        let line = ["fatal: ", "error: ", "remote: "]
            .iter()
            .fold(line, |line, start| line.strip_prefix(start).unwrap_or(line));
        without_passwords(line)
    });
    lines.collect::<Vec<_>>().join("\n")
}

/// `https://amber:secret@example.org/x` becomes `https://example.org/x`.
pub(crate) fn without_passwords(text: &str) -> String {
    let mut safe = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let (before, after) = rest.split_at(at + 3);
        safe.push_str(before);
        let host = after
            .find(|c: char| c == '/' || c == '\'' || c == '"' || c.is_whitespace())
            .unwrap_or(after.len());
        rest = match after[..host].rfind('@') {
            // `ssh://git@example.org` holds no secret, and without the name it would be another address.
            Some(end) if after[..end].contains(':') || !before.ends_with("ssh://") => {
                &after[end + 1..]
            }
            _ => after,
        };
    }
    safe.push_str(rest);
    safe
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passwords_never_show() {
        for (text, shown) in [
            (
                "Authentication failed for 'https://amber:s3cret@example.org/doma.git/'",
                "Authentication failed for 'https://example.org/doma.git/'",
            ),
            (
                "https://ghp_abc@github.com/a/b and https://x:y@z/w",
                "https://github.com/a/b and https://z/w",
            ),
            (
                "ssh://git@example.org/doma.git",
                "ssh://git@example.org/doma.git",
            ),
            ("ssh://git:pw@example.org/a", "ssh://example.org/a"),
            ("https://a:b@c@example.org/", "https://example.org/"),
            (
                "https://example.org/a@b/c.git",
                "https://example.org/a@b/c.git",
            ),
            ("nothing here", "nothing here"),
        ] {
            assert_eq!(without_passwords(text), shown);
        }
    }

    #[test]
    fn git_speaks_plainly() {
        let stderr = b"remote: Counting\rfatal: Could not read\n\nhint: try this\nerror: broken\n";
        assert_eq!(said(stderr), "Counting\nCould not read\nbroken");
    }
}
