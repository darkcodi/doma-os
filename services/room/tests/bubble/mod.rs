//! A room without the rest of `doma-room`: a real bubblewrap, a part of the store, and the filter for programs.
#![allow(dead_code)] // Each test uses a part of it.

use doma_permissions::{Asking, From, Gate, Request, Verdict};
use doma_room::outside::Outside;
use doma_room::programs::{self, Rules};
use doma_room::store;
use rustix::net::{
    AddressFamily, RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, SendAncillaryBuffer,
    SendAncillaryMessage, SendFlags, SocketFlags, SocketType, recvmsg, sendmsg, socketpair,
};
use std::collections::{BTreeMap, HashSet};
use std::ffi::OsString;
use std::io::{IoSlice, IoSliceMut};
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

pub const LONG: Duration = Duration::from_secs(60);

/// Whoever is asked. Each question waits until the test answers it.
pub struct TestGate {
    pub answers: Mutex<BTreeMap<String, Verdict>>,
    /// For what isn't in `answers`.
    pub own: Verdict,
    pub looked: Mutex<Vec<Request>>,
    questions: mpsc::UnboundedSender<Question>,
}

pub struct Question {
    pub request: Request,
    answer: oneshot::Sender<Verdict>,
}

impl Question {
    pub fn answer(self, verdict: Verdict) {
        let _ = self.answer.send(verdict);
    }

    /// Whoever has asked is gone.
    pub async fn dropped(mut self) {
        let gone = tokio::time::timeout(LONG, self.answer.closed()).await;
        gone.expect("the question should go with its program");
    }

    /// The program, where it is from, and its command.
    pub fn program(&self) -> (&str, From, &str) {
        match &self.request {
            Request::Program {
                program,
                from,
                command,
            } => (program, *from, command),
            other => panic!("{other:?}"),
        }
    }
}

pub struct Questions(mpsc::UnboundedReceiver<Question>);

impl Questions {
    pub async fn next(&mut self) -> Question {
        let next = tokio::time::timeout(LONG, self.0.recv()).await;
        next.expect("nobody asks").expect("the gate is gone")
    }

    pub fn none(&mut self) {
        assert!(self.0.try_recv().is_err(), "there is a question left");
    }
}

pub fn gate(own: Verdict, answers: &[(&str, Verdict)]) -> (Arc<TestGate>, Questions) {
    let (questions, list) = mpsc::unbounded_channel();
    let answers = answers
        .iter()
        .map(|(name, verdict)| (name.to_string(), *verdict));
    let gate = TestGate {
        answers: Mutex::new(answers.collect()),
        own,
        looked: Mutex::default(),
        questions,
    };
    (Arc::new(gate), Questions(list))
}

impl TestGate {
    /// The programs of the app that were held, in order.
    pub fn seen(&self) -> Vec<String> {
        let looked = self.looked.lock().unwrap();
        let programs = looked.iter().filter_map(|request| match request {
            Request::Program { program, .. } => Some(program.clone()),
            _ => None,
        });
        programs.collect()
    }
}

impl Gate for TestGate {
    fn look(&self, request: &Request) -> Verdict {
        self.looked.lock().unwrap().push(request.clone());
        let name = match request {
            Request::Program { program, .. } => program,
            Request::Open { with, .. } => with,
            Request::File { path, .. } => path,
            other => panic!("{other:?}"),
        };
        *self.answers.lock().unwrap().get(name).unwrap_or(&self.own)
    }

    fn ask(&self, request: Request) -> Asking {
        let (answer, later) = oneshot::channel();
        let _ = self.questions.send(Question { request, answer });
        Box::pin(async move { later.await.unwrap_or(Verdict::No) })
    }
}

/// The folders of the `PATH` of whoever runs the tests. They lead to the store.
pub fn path() -> Vec<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH").unwrap()).collect()
}

/// A program that the test has, without links.
pub fn program(name: &str) -> PathBuf {
    let found = path().into_iter().map(|folder| folder.join(name));
    let mut found = found.filter(|path| path.exists());
    found
        .next()
        .unwrap_or_else(|| panic!("{name} is missing"))
        .canonicalize()
        .unwrap()
}

pub fn package(name: &str) -> PathBuf {
    store::item(&program(name)).unwrap()
}

/// This test itself, for programs that do things that no shell can. See `inside` in the test.
pub const LIAR: &str = "/run/liar";

pub struct Bubble {
    pub gate: Arc<TestGate>,
    pub outside: Arc<Outside>,
    pub rules: Rules,
    /// The packages of the app: these programs, and what they need.
    pub own: Vec<PathBuf>,
    pub binds: Vec<(PathBuf, PathBuf)>,
    pub set: Vec<(String, OsString)>,
    pub folder: tempfile::TempDir,
}

impl Bubble {
    pub fn new(gate: &Arc<TestGate>, programs: &[&str]) -> Bubble {
        let programs: Vec<PathBuf> = programs.iter().map(|name| program(name)).collect();
        let own = store::closure_of(&programs).unwrap();
        let rules = Rules {
            first: 2,
            own: own.clone(),
            ..Rules::default()
        };
        Bubble {
            gate: gate.clone(),
            outside: Arc::default(),
            rules,
            own,
            binds: vec![(std::env::current_exe().unwrap(), LIAR.into())],
            set: Vec::new(),
            folder: tempfile::tempdir().unwrap(),
        }
    }

    fn command(&self, program: &Path, arguments: &[&str]) -> Command {
        let mut command = Command::new(doma_room::tool("bwrap"));
        command.args(["--unshare-all", "--die-with-parent", "--clearenv"]);
        command.args(["--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp"]);
        command.args(["--tmpfs", store::STORE, "--dir", "/run"]);
        let paths: HashSet<PathBuf> = self.own.iter().cloned().collect();
        let system = store::needs_of_doma();
        let system = store::closure_of(&system).unwrap();
        for path in paths.into_iter().chain(system) {
            command.arg("--ro-bind").args([&path, &path]);
        }
        for (from, to) in &self.binds {
            command.arg("--ro-bind").args([from, to]);
        }
        command.args(["--remount-ro", store::STORE, "--chdir", "/tmp"]);
        for (name, value) in &self.set {
            command.arg("--setenv").arg(name).arg(value);
        }
        command.arg("--").arg(program).args(arguments);
        command
    }

    /// Runs a program in the room. Everything that it starts is held.
    pub async fn run(&self, program: &Path, arguments: &[&str]) -> Output {
        let child = self.start(program, arguments).await;
        let output = tokio::task::spawn_blocking(move || child.output());
        let output = tokio::time::timeout(LONG, output).await;
        output.expect("the room hangs").unwrap().unwrap()
    }

    pub async fn sh(&self, script: &str) -> Output {
        self.run(&crate::bubble::program("bash"), &["-c", script])
            .await
    }

    pub async fn start(&self, program: &Path, arguments: &[&str]) -> Running {
        let command = self.command(program, arguments);
        let (child, listener) = start(command);
        let (rules, gate) = (self.rules.clone(), self.gate.clone());
        programs::hold(listener, rules, gate, self.outside.clone()).unwrap();
        tokio::task::spawn_blocking(move || child.join().unwrap())
            .await
            .unwrap()
    }

    /// Without anybody who listens.
    pub fn bare(&self, program: &Path, arguments: &[&str]) -> Command {
        self.command(program, arguments)
    }
}

/// A room, and what keeps it.
pub struct Running {
    pub child: std::process::Child,
    _stays: std::sync::mpsc::Sender<()>,
}

/// The program stops before it becomes bubblewrap, and with it whoever starts it, until somebody answers for the listener.
pub fn start(mut command: Command) -> (std::thread::JoinHandle<Running>, OwnedFd) {
    let pair = |flags| socketpair(AddressFamily::UNIX, SocketType::DGRAM, flags, None).unwrap();
    let (here, there) = pair(SocketFlags::CLOEXEC);
    let send = move || {
        rustix::thread::set_no_new_privs(true)?;
        let listener = programs::before_bubblewrap()?.unwrap();
        let files = [listener.as_fd()];
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
        let mut message = SendAncillaryBuffer::new(&mut space);
        message.push(SendAncillaryMessage::ScmRights(&files));
        sendmsg(
            &there,
            &[IoSlice::new(b"x")],
            &mut message,
            SendFlags::empty(),
        )?;
        Ok(())
    };
    // SAFETY: only calls to the kernel.
    unsafe { command.pre_exec(send) };
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    // Bubblewrap ends with the thread that has started it, so that one stays as long as the room does.
    let (give, child) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let (_stays, end) = std::sync::mpsc::channel::<()>();
        let child = command.spawn().unwrap();
        if give.send(Running { child, _stays }).is_ok() {
            let _ = end.recv();
        }
    });
    let child = std::thread::spawn(move || child.recv().unwrap());
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
    let mut message = RecvAncillaryBuffer::new(&mut space);
    let mut byte = [0];
    let mut parts = [IoSliceMut::new(&mut byte)];
    recvmsg(&here, &mut parts, &mut message, RecvFlags::CMSG_CLOEXEC).unwrap();
    let listener = message.drain().find_map(|message| match message {
        RecvAncillaryMessage::ScmRights(mut files) => files.next(),
        _ => None,
    });
    (child, listener.expect("no listener has come"))
}

pub fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim_end().to_owned()
}

impl Running {
    pub fn output(self) -> std::io::Result<Output> {
        let Running { child, _stays } = self;
        child.wait_with_output()
    }
}
