//! Running the git program. Agents never touch Git's own files, so everything that needs them happens here.
//!
//! Every call has a clean environment and settings of its own: no hooks, no filters, no prompts, no helper programs.
//! Calls that read a task's worktree also run in a sandbox that holds nothing but that worktree and the repository.
//! An agent can replace a file with a link at any moment, and this way the link leads nowhere.

use crate::error::{Error, Result};
use crate::process::which;
use crate::sandbox::Sandbox;
use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Settings for every call. They win over those in the repository.
const SETTINGS: &[&str] = &[
    "core.hooksPath=/dev/null",
    "core.fsmonitor=false",
    "credential.helper=",
    "protocol.allow=never",
    "submodule.recurse=false",
    "core.attributesFile=/dev/null",
    // What is tested is what is in the folder, byte for byte.
    "core.autocrlf=false",
    "core.safecrlf=false",
    "core.symlinks=true",
    "core.fileMode=true",
    "core.ignoreCase=false",
    "core.quotePath=false",
    "core.sparseCheckout=false",
    "index.sparse=false",
    "core.splitIndex=false",
    "core.untrackedCache=false",
    "gc.auto=0",
    "maintenance.auto=false",
    "commit.gpgSign=false",
    "diff.renames=false",
    "diff.noprefix=false",
    "diff.mnemonicPrefix=false",
    "color.ui=false",
];

const PASSED_ON: &[&str] = &["PATH", "HOME", "TMPDIR"];

/// The owner's name and address, for commits.
const IDENTITY: &[&str] = &[
    "GIT_AUTHOR_NAME",
    "GIT_AUTHOR_EMAIL",
    "GIT_COMMITTER_NAME",
    "GIT_COMMITTER_EMAIL",
    "EMAIL",
    "XDG_CONFIG_HOME",
    "GIT_CONFIG_GLOBAL",
    "GIT_CONFIG_SYSTEM",
    "GIT_CONFIG_NOSYSTEM",
];

/// One worktree of a repository. Its folders are written down when a task starts and never looked up again, because an
/// agent can change the file that points to them.
#[derive(Debug, Clone)]
pub(crate) struct Git {
    program: PathBuf,
    /// `.git/worktrees/<name>`, or `.git` itself.
    pub(crate) dir: PathBuf,
    /// `.git`, shared by all worktrees.
    pub(crate) common: PathBuf,
    /// Where the files are. Without one, only calls about commits and trees make sense.
    pub(crate) work: Option<PathBuf>,
    guard: Option<PathBuf>,
    /// The owner's own list of files to ignore.
    ignore: Option<PathBuf>,
}

pub(crate) struct Output {
    pub(crate) success: bool,
    pub(crate) code: Option<i32>,
    pub(crate) stdout: Vec<u8>,
    /// What Git said, without empty lines and hints.
    pub(crate) said: String,
}

impl Output {
    pub(crate) fn text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).trim_end().into()
    }
}

impl Git {
    /// Finds the repository around a folder that belongs to the owner.
    pub(crate) fn discover(program: &Path, folder: &Path) -> Result<Git> {
        let mut git = Git {
            program: program.into(),
            dir: PathBuf::new(),
            common: PathBuf::new(),
            work: Some(folder.into()),
            guard: None,
            ignore: None,
        };
        let args = [
            "rev-parse",
            "--path-format=absolute",
            "--show-toplevel",
            "--absolute-git-dir",
            "--git-common-dir",
        ];
        let found = git.call("find the repository").args(args).output()?;
        if !found.success {
            return Err(Error::refused(format!(
                "{} isn't in the source of Doma. Go to a folder with its Git repository first.",
                folder.display()
            )));
        }
        let text = found.text();
        let mut lines = text.lines().map(PathBuf::from);
        if let (Some(work), Some(dir), Some(common)) = (lines.next(), lines.next(), lines.next()) {
            git.work = Some(work);
            git.dir = dir;
            git.common = common;
        }
        git.find_ignore()?;
        Ok(git)
    }

    /// A repository whose `.git` folder is known.
    pub(crate) fn of(program: &Path, common: &Path) -> Result<Git> {
        let mut git = Git {
            program: program.into(),
            dir: common.into(),
            common: common.into(),
            work: None,
            guard: None,
            ignore: None,
        };
        if !common.is_dir() {
            return Err(Error::NotFound(format!(
                "The repository {} isn't there any more.",
                common.display()
            )));
        }
        git.find_ignore()?;
        Ok(git)
    }

    fn find_ignore(&mut self) -> Result<()> {
        let ignore = self.owner(
            "read your Git settings",
            &["config", "--type=path", "--get", "core.excludesFile"],
        )?;
        let set = ignore.success.then(|| PathBuf::from(ignore.text()));
        let folder = |name: &str| {
            std::env::var_os(name)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        };
        let usual = || folder("XDG_CONFIG_HOME").or_else(|| Some(folder("HOME")?.join(".config")));
        let ignore = set.or_else(|| Some(usual()?.join("git/ignore")));
        self.ignore = ignore.filter(|path| path.is_absolute() && path.is_file());
        Ok(())
    }

    /// The same repository, for a worktree that an agent can write to. `bwrap` keeps git away from everything else.
    pub(crate) fn at(&self, dir: &Path, work: &Path, bwrap: &Path) -> Git {
        Git {
            dir: dir.into(),
            work: Some(work.into()),
            guard: Some(bwrap.into()),
            ..self.clone()
        }
    }

    /// The same repository without any worktree, for work on commits and trees.
    pub(crate) fn without_files(&self) -> Git {
        Git {
            dir: self.common.clone(),
            work: None,
            guard: None,
            ..self.clone()
        }
    }

    /// `doing` completes the sentence "Doma couldn't …".
    pub(crate) fn call<'a>(&'a self, doing: &'a str) -> Call<'a> {
        Call {
            git: self,
            args: Vec::new(),
            variables: Vec::new(),
            scratch: None,
            write_work: false,
            doing,
            input: Vec::new(),
        }
    }

    /// Asks git with the owner's own settings, for their name and what they ignore.
    fn owner(&self, doing: &str, args: &[&str]) -> Result<Output> {
        let mut command = Command::new(&self.program);
        command
            .env_clear()
            .env("GIT_DIR", &self.dir)
            .env("LC_ALL", "C");
        for name in PASSED_ON.iter().chain(IDENTITY) {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
        command.args(args);
        finish(command, &[], doing)
    }

    /// The patterns of files to ignore that aren't in the source: those of the repository and the owner's own.
    pub(crate) fn ignored(&self) -> Vec<u8> {
        let files = [Some(self.common.join("info/exclude")), self.ignore.clone()];
        let texts = files.iter().flatten().filter_map(|f| std::fs::read(f).ok());
        texts.collect::<Vec<_>>().join(&b'\n')
    }

    /// `Amber <amber@example.org> 1766580000 +0100`, for both roles.
    pub(crate) fn identity(&self) -> Result<[(&'static str, String); 6]> {
        let who = |role: &str| -> Result<[String; 3]> {
            let output = self.owner("find your name", &["var", role])?;
            let text = output.text();
            let parts = text.rsplit_once("> ").and_then(|(who, date)| {
                let (name, email) = who.split_once(" <")?;
                Some([name.to_string(), email.to_string(), date.to_string()])
            });
            parts.filter(|_| output.success).ok_or_else(|| {
                Error::refused(
                    "Git doesn't know your name yet. Set it with: git config --global user.name \"Your Name\" and git config --global user.email you@example.org",
                )
            })
        };
        let [an, ae, ad] = who("GIT_AUTHOR_IDENT")?;
        let [cn, ce, cd] = who("GIT_COMMITTER_IDENT")?;
        Ok([
            ("GIT_AUTHOR_NAME", an),
            ("GIT_AUTHOR_EMAIL", ae),
            ("GIT_AUTHOR_DATE", ad),
            ("GIT_COMMITTER_NAME", cn),
            ("GIT_COMMITTER_EMAIL", ce),
            ("GIT_COMMITTER_DATE", cd),
        ])
    }

    /// The commit a name stands for, if there is one.
    pub(crate) fn commit(&self, name: &str) -> Result<Option<String>> {
        let name = format!("{name}^{{commit}}");
        let args = [
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            &name,
        ];
        let output = self.call("look up a commit").args(args).output()?;
        Ok(output.success.then(|| output.text()))
    }

    pub(crate) fn tree_of(&self, commit: &str) -> Result<String> {
        self.call("look up a commit")
            .args(["rev-parse", "--verify", &format!("{commit}^{{tree}}")])
            .text()
    }

    pub(crate) fn has(&self, object: &str) -> Result<bool> {
        Ok(self
            .call("look up a tree")
            .args(["cat-file", "-e", object])
            .output()?
            .success)
    }

    /// The content of a file in a tree. `None` if it isn't there. A link reads as the path it points to.
    pub(crate) fn file(&self, tree: &str, path: &str) -> Result<Option<Vec<u8>>> {
        let output = self
            .call("read a file")
            .args(["cat-file", "blob", &format!("{tree}:{path}")])
            .output()?;
        Ok(output.success.then_some(output.stdout))
    }

    /// The ID of a file or folder in a tree.
    pub(crate) fn id(&self, tree: &str, path: &str) -> Result<Option<String>> {
        let args = [
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{tree}:{path}"),
        ];
        let output = self.call("look up a file").args(args).output()?;
        Ok(output.success.then(|| output.text()))
    }

    /// Every file below a folder of a tree.
    pub(crate) fn list(&self, tree: &str, folder: &str) -> Result<Vec<String>> {
        let args = [
            "ls-tree",
            "-r",
            "-z",
            "--name-only",
            "--full-tree",
            tree,
            "--",
            folder,
        ];
        Ok(names(&self.call("list the files").args(args).run()?.stdout))
    }

    /// Paths that differ between two trees.
    pub(crate) fn changed(&self, from: &str, to: &str) -> Result<Vec<String>> {
        let args = [
            "diff-tree",
            "-r",
            "-z",
            "--name-only",
            "--no-renames",
            from,
            to,
        ];
        Ok(names(
            &self.call("compare two versions").args(args).run()?.stdout,
        ))
    }

    /// The difference between two trees, complete enough to make the second one from the first.
    pub(crate) fn patch(&self, from: &str, to: &str) -> Result<Vec<u8>> {
        let args = [
            "diff-tree",
            "-r",
            "-p",
            "--binary",
            "--full-index",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
            from,
            to,
        ];
        Ok(self.call("compare two versions").args(args).run()?.stdout)
    }

    fn failed(&self, doing: &str, output: &Output) -> Error {
        if output.said.contains(".lock': File exists") {
            return Error::Busy(format!(
                "Another program is using Git in {}. Try again when it is done.",
                self.common.display()
            ));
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

/// One run of git that hasn't started yet.
pub(crate) struct Call<'a> {
    git: &'a Git,
    args: Vec<OsString>,
    variables: Vec<(&'a str, OsString)>,
    scratch: Option<&'a Path>,
    write_work: bool,
    doing: &'a str,
    input: Vec<u8>,
}

impl<'a> Call<'a> {
    pub(crate) fn args<S: AsRef<OsStr>>(mut self, args: impl IntoIterator<Item = S>) -> Self {
        self.args
            .extend(args.into_iter().map(|a| a.as_ref().into()));
        self
    }

    pub(crate) fn input(mut self, input: impl Into<Vec<u8>>) -> Self {
        self.input = input.into();
        self
    }

    pub(crate) fn env(mut self, name: &'a str, value: impl Into<OsString>) -> Self {
        self.variables.push((name, value.into()));
        self
    }

    /// Another index than the real one. Git may write into its folder.
    pub(crate) fn index(mut self, index: &'a Path) -> Self {
        self.scratch = index.parent();
        self.env("GIT_INDEX_FILE", index)
    }

    /// This call changes the files in the folder, too.
    pub(crate) fn write_files(mut self) -> Self {
        self.write_work = true;
        self
    }

    fn command(&self) -> Command {
        let git = self.git;
        let mut variables: Vec<(&str, OsString)> = vec![
            ("GIT_CONFIG_NOSYSTEM", "1".into()),
            ("GIT_CONFIG_GLOBAL", "/dev/null".into()),
            ("GIT_TERMINAL_PROMPT", "0".into()),
            ("GIT_OPTIONAL_LOCKS", "0".into()),
            ("GIT_NO_REPLACE_OBJECTS", "1".into()),
            ("GIT_NO_LAZY_FETCH", "1".into()),
            ("GIT_LITERAL_PATHSPECS", "1".into()),
            // Some messages are recognized, so they have to be in English.
            ("LC_ALL", "C".into()),
        ];
        if !git.dir.as_os_str().is_empty() {
            variables.push(("GIT_DIR", git.dir.clone().into()));
            if let Some(work) = &git.work {
                variables.push(("GIT_WORK_TREE", work.clone().into()));
            }
        }
        variables.extend(self.variables.iter().cloned());

        let mut args: Vec<OsString> = vec!["--no-pager".into()];
        for setting in SETTINGS {
            args.extend(["-c".into(), OsString::from(setting)]);
        }
        let ignore = git.ignore.as_deref().unwrap_or(Path::new("/dev/null"));
        let mut setting = OsString::from("core.excludesFile=");
        setting.push(ignore);
        args.extend(["-c".into(), setting]);
        args.extend(self.args.iter().cloned());

        let mut passed_on = PASSED_ON
            .iter()
            .filter_map(|name| Some((*name, std::env::var_os(name)?)));
        let folder = git
            .work
            .as_deref()
            .filter(|work| work.is_dir())
            .unwrap_or(&git.common);
        let Some(bwrap) = &git.guard else {
            let mut command = Command::new(&git.program);
            command
                .env_clear()
                .envs(passed_on)
                .envs(variables)
                .current_dir(folder)
                .args(args);
            return command;
        };

        let mut sandbox = Sandbox::new(bwrap).folder(folder);
        if let Some(work) = &git.work {
            sandbox = if self.write_work {
                sandbox.write(work, work)
            } else {
                sandbox.read(work, work)
            };
        }
        sandbox = sandbox.write(&git.common, &git.common);
        let path = passed_on
            .find(|(name, _)| *name == "PATH")
            .map(|(_, value)| value)
            .unwrap_or_default();
        let program =
            which(&git.program, &path.to_string_lossy()).unwrap_or_else(|| git.program.clone());
        // Only needed when git isn't one of the system's own programs.
        if let Some(folder) = program
            .parent()
            .filter(|_| !program.starts_with("/usr") && !program.starts_with("/nix"))
        {
            sandbox = sandbox.read(folder, folder);
        }
        // A clone can borrow objects from another repository.
        let borrowed =
            std::fs::read(git.common.join("objects/info/alternates")).unwrap_or_default();
        for line in borrowed
            .split(|&b| b == b'\n')
            .filter(|line| line.starts_with(b"/"))
        {
            let folder = Path::new(OsStr::from_bytes(line));
            if folder.is_dir() {
                sandbox = sandbox.read(folder, folder);
            }
        }
        if let Some(ignore) = &git.ignore {
            sandbox = sandbox.read(ignore, ignore);
        }
        if let Some(scratch) = self.scratch {
            sandbox = sandbox.write(scratch, scratch);
        }
        for (name, value) in variables {
            sandbox = sandbox.set(name, value);
        }
        sandbox
            .set("PATH", path)
            .set("HOME", "/home")
            .command(program, args)
    }

    /// Runs it. A failure of git is for the caller to understand.
    pub(crate) fn output(self) -> Result<Output> {
        finish(self.command(), &self.input, self.doing)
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
}

fn finish(mut command: Command, input: &[u8], doing: &str) -> Result<Output> {
    command
        .stdin(if input.is_empty() {
            Stdio::null()
        } else {
            Stdio::piped()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().map_err(Error::NoGit)?;
    let (stdin, stdout, stderr) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
    // All three at once: git may write before it has read everything, and would wait for ever.
    let (stdout, stderr) = std::thread::scope(|scope| {
        scope.spawn(move || {
            if let Some(mut stdin) = stdin {
                // Git ends early when it doesn't like what it reads. Its exit code says so.
                let _ = stdin.write_all(input);
            }
        });
        let stderr = scope.spawn(move || read_all(stderr));
        (read_all(stdout), stderr.join().unwrap_or_default())
    });
    let status = child.wait().map_err(|error| Error::Io {
        what: format!("Doma couldn't {doing}"),
        error,
    })?;
    Ok(Output {
        success: status.success(),
        code: status.code(),
        stdout,
        said: said(&stderr),
    })
}

fn read_all(from: Option<impl Read>) -> Vec<u8> {
    let mut all = Vec::new();
    if let Some(mut from) = from {
        // What was read before an error is still worth showing.
        let _ = from.read_to_end(&mut all);
    }
    all
}

fn said(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let lines = text.lines().map(str::trim);
    let lines = lines.filter(|line| !line.is_empty() && !line.starts_with("hint:"));
    let lines = lines.map(|line| {
        let line = line.strip_prefix("fatal: ").unwrap_or(line);
        line.strip_prefix("error: ").unwrap_or(line)
    });
    lines.collect::<Vec<_>>().join("\n")
}

/// Names that Git separates with zero bytes. One that isn't UTF-8 can't be named in any command either, and shows up
/// with a replacement character.
pub(crate) fn names(list: &[u8]) -> Vec<String> {
    let names = list.split(|&b| b == 0).filter(|name| !name.is_empty());
    names
        .map(|name| String::from_utf8_lossy(name).into_owned())
        .collect()
}
