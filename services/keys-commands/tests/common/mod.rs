//! A made-up Doma Keys for the real `cargo` and `git`, in a home folder of their own.

#![allow(dead_code)]

use doma_keys::Role;
use doma_keys::fake::Fake;
use std::path::{Path, PathBuf};
use std::process::Command;

pub struct Home {
    pub folder: tempfile::TempDir,
    pub keys: Fake,
}

impl Home {
    pub fn new() -> Home {
        let folder = tempfile::tempdir().unwrap();
        let keys = Fake::new();
        std::fs::create_dir_all(folder.path().join("keys")).unwrap();
        let socket = folder.path().join("keys/owner");
        keys.serve(&socket, Role::Program).unwrap();
        Home { folder, keys }
    }

    pub fn path(&self) -> &Path {
        self.folder.path()
    }

    pub fn write(&self, file: &str, text: &str) {
        let file = self.path().join(file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    /// A program with settings of its own, which finds the helpers and the made-up Doma Keys.
    pub fn command(&self, program: impl AsRef<std::ffi::OsStr>) -> Command {
        let mut command = Command::new(program);
        let helpers = helper("git-credential-doma");
        let helpers = helpers.parent().unwrap().display();
        let path = std::env::var("PATH").unwrap_or_default();
        command
            .env("HOME", self.path())
            .env("XDG_CONFIG_HOME", self.path().join(".config"))
            .env("CARGO_HOME", self.path().join(".cargo"))
            // The build server has no network. This registry is on the same computer.
            .env("CARGO_NET_OFFLINE", "false")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("DOMA_KEYS", self.path().join("keys"))
            .env("PATH", format!("{helpers}:{path}"))
            .current_dir(self.path());
        for name in ["GIT_ASKPASS", "SSH_ASKPASS", "CARGO_REGISTRY_TOKEN"] {
            command.env_remove(name);
        }
        command
    }
}

/// Where Cargo has built it, also if the build server has done that and the test runs somewhere else.
pub fn helper(name: &str) -> PathBuf {
    let at = std::env::var_os(format!("CARGO_BIN_EXE_{name}"));
    let built = match name {
        "cargo-credential-doma" => env!("CARGO_BIN_EXE_cargo-credential-doma"),
        _ => env!("CARGO_BIN_EXE_git-credential-doma"),
    };
    at.map_or_else(|| built.into(), Into::into)
}

pub fn text(output: &std::process::Output) -> String {
    [&output.stdout, &output.stderr]
        .map(|text| String::from_utf8_lossy(text).into_owned())
        .concat()
}
