//! How Git is called here. It only reads.

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Clone)]
pub struct Git {
    program: PathBuf,
    /// The folder with Git's own files. `None`: Git has said it already, because it runs the hook.
    folder: Option<PathBuf>,
}

impl Git {
    /// For a hook. Git has set everything it needs.
    pub fn of_hook() -> Git {
        Git {
            program: "git".into(),
            folder: None,
        }
    }

    /// For a repository of Doma, with nothing of the owner's settings.
    pub fn at(program: &Path, folder: &Path) -> Git {
        Git {
            program: program.into(),
            folder: Some(folder.into()),
        }
    }

    pub fn call(&self, words: &[&str]) -> Command {
        let mut command = Command::new(&self.program);
        command
            .args(["-c", "core.quotePath=false", "-c", "core.fsmonitor=false"])
            .args(words)
            // A clone without all files doesn't get them now.
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_TERMINAL_PROMPT", "0")
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        if let Some(folder) = &self.folder {
            command
                .env("GIT_DIR", folder)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null");
        }
        command
    }

    /// Without this repository and without anything that signs in: for what a stranger sees.
    pub fn as_stranger(&self) -> Command {
        let mut command = Command::new(&self.program);
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().starts_with("GIT_") {
                command.env_remove(name);
            }
        }
        command
            .current_dir("/")
            .env("GIT_CEILING_DIRECTORIES", "/")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_ALLOW_PROTOCOL", "https:http")
            .env("GIT_ASKPASS", "true")
            .env("SSH_AUTH_SOCK", "")
            .env("HOME", "/nonexistent")
            .env("XDG_CONFIG_HOME", "/nonexistent")
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        command
    }

    /// What it prints, if it worked.
    pub fn ask(&self, words: &[&str]) -> io::Result<Option<Vec<u8>>> {
        let output = self.call(words).output()?;
        Ok(output.status.success().then_some(output.stdout))
    }

    /// The first line of what it prints.
    pub fn line(&self, words: &[&str]) -> Option<String> {
        let text = self.ask(words).ok()??;
        let line = text.split(|b| *b == b'\n').next().unwrap_or_default();
        (!line.is_empty()).then(|| String::from_utf8_lossy(line).into_owned())
    }
}
