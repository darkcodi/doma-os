//! One made-up `op` on a computer of its own: a home folder, a place for sessions, and an account in another folder.

use doma_one_password::fake::{Account, FOLDER};
use doma_one_password::hidden::Hidden;
use serde_json::Value;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

pub const OP: &str = env!("CARGO_BIN_EXE_doma-fake-op");

#[allow(dead_code)]
pub struct Computer {
    folder: tempfile::TempDir,
    pub account: Account,
    pub token: String,
}

// Each test file takes what it needs.
#[allow(dead_code)]
impl Computer {
    /// Signed in to a new account.
    pub fn new() -> Computer {
        let folder = tempfile::tempdir().unwrap();
        let account = Account::make(&folder.path().join("account")).unwrap();
        Computer::signed_in(folder, account)
    }

    pub fn signed_in(folder: tempfile::TempDir, account: Account) -> Computer {
        let mut computer = Computer {
            folder,
            account,
            token: String::new(),
        };
        let world = computer.account.world().unwrap();
        let mut add = computer.command();
        add.args(["account", "add", "--address", &world.address]);
        add.args(["--email", &world.email, "--signin", "--raw"]);
        add.env("OP_SECRET_KEY", &world.secret_key);
        let done = with_input(&mut add, Some(&format!("{}\n", world.password)));
        assert!(done.status.success(), "{done:?}");
        computer.token = String::from_utf8(done.stdout).unwrap().trim().to_owned();
        computer
    }

    /// Where the real one has its sessions, too.
    pub fn sessions(&self) -> PathBuf {
        self.folder.path().join("tmp")
    }

    pub fn home(&self) -> PathBuf {
        self.folder.path().join("home")
    }

    fn set_up(&self, command: &mut Command) {
        std::fs::create_dir_all(self.home()).unwrap();
        std::fs::create_dir_all(self.sessions()).unwrap();
        command.env_clear().stdin(Stdio::null());
        command.env("HOME", self.home());
        command.env("TMPDIR", self.sessions());
        command.env(FOLDER, self.folder.path().join("account"));
        if !self.token.is_empty() {
            let user = self.account.world().unwrap().user;
            command.env(format!("OP_SESSION_{user}"), &self.token);
        }
    }

    pub fn command(&self) -> Command {
        let mut command = Command::new(OP);
        self.set_up(&mut command);
        command
    }

    pub fn hidden(&self) -> Hidden {
        let mut hidden = Hidden::new(OP);
        self.set_up(hidden.command());
        hidden
    }

    pub fn op(&self, arguments: &[&str], input: Option<&str>) -> Output {
        with_input(self.command().args(arguments), input)
    }

    /// Has to work, and gives what it says.
    pub fn json(&self, arguments: &[&str]) -> Value {
        let mut arguments = arguments.to_vec();
        arguments.extend(["--format", "json"]);
        let done = self.op(&arguments, None);
        assert!(done.status.success(), "{arguments:?}: {done:?}");
        serde_json::from_slice(&done.stdout).unwrap()
    }
}

/// `Some` is a pipe, and `None` is `/dev/null`.
pub fn with_input(command: &mut Command, input: Option<&str>) -> Output {
    let stdin = if input.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    };
    command
        .stdin(stdin)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command.spawn().unwrap();
    if let Some(input) = input {
        // It doesn't always want it.
        let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    }
    child.wait_with_output().unwrap()
}

pub fn said(done: &Output) -> String {
    String::from_utf8_lossy(&done.stderr).into_owned()
}
