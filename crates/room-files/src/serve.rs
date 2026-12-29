//! Threads that read what the kernel asks and answer it, and the calls that wait for the owner.

use crate::calls::Files;
use crate::fs::Stop;
use crate::wire::{Answer, Header, IN_HEADER, MOST, Reader, op};
use doma_permissions::Verdict;
use rustix::event::{EventfdFlags, epoll};
use rustix::io::Errno;
use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::os::fd::OwnedFd;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{Notify, oneshot, watch};

/// More threads come when all are busy, for example with a slow drive.
const THREADS: usize = 16;
/// Calls that wait for the owner at once. More than that isn't somebody who wants an answer.
const WAITING: usize = 512;

/// The calls that wait, by their number.
#[derive(Default)]
struct Waits {
    turns: HashMap<u64, Arc<Notify>>,
    /// Interrupts for calls that weren't waiting yet. Numbers are never used again.
    early: VecDeque<u64>,
}

pub struct Server {
    pub files: Files,
    fuse: OwnedFd,
    events: OwnedFd,
    ending: OwnedFd,
    stopped: AtomicBool,
    threads: AtomicUsize,
    idle: AtomicUsize,
    waits: Mutex<Waits>,
    runtime: tokio::runtime::Handle,
    pub ended: watch::Sender<bool>,
}

/// What else a waiting thread has to do.
enum Signals {
    /// It is being killed, or somebody wants to freeze it. Either way it has to go out of the call.
    MustLeave,
    /// Something that its program will handle afterwards.
    CanWait,
}

impl Server {
    pub fn start(
        files: Files,
        fuse: OwnedFd,
        runtime: tokio::runtime::Handle,
    ) -> std::io::Result<Arc<Server>> {
        let flags = rustix::fs::fcntl_getfl(&fuse)? | rustix::fs::OFlags::NONBLOCK;
        rustix::fs::fcntl_setfl(&fuse, flags)?;
        let events = epoll::create(epoll::CreateFlags::CLOEXEC)?;
        let ending = rustix::event::eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?;
        for (fd, n) in [(&fuse, 0), (&ending, 1)] {
            let data = epoll::EventData::new_u64(n);
            epoll::add(&events, fd, data, epoll::EventFlags::IN)?;
        }
        let server = Arc::new(Server {
            files,
            fuse,
            events,
            ending,
            stopped: AtomicBool::new(false),
            threads: AtomicUsize::new(0),
            idle: AtomicUsize::new(0),
            waits: Mutex::default(),
            runtime,
            ended: watch::Sender::new(false),
        });
        server.another()?;
        Ok(server)
    }

    /// Ends all threads and everything that waits. When the last of them is gone, so is the descriptor, and the kernel gives an error to
    /// whoever still has something open.
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        let _ = rustix::io::write(&self.ending, &1u64.to_ne_bytes());
        for turn in self.waits.lock().unwrap().turns.values() {
            turn.notify_one();
        }
        self.ended.send_replace(true);
    }

    fn another(self: &Arc<Self>) -> std::io::Result<()> {
        self.threads.fetch_add(1, Ordering::SeqCst);
        let server = self.clone();
        let thread = std::thread::Builder::new().name("files".into());
        let started = thread.spawn(move || server.work());
        if started.is_err() {
            self.threads.fetch_sub(1, Ordering::SeqCst);
        }
        started.map(|_| ())
    }

    fn work(self: Arc<Self>) {
        let mut request = vec![0; IN_HEADER + MOST + 4096];
        let mut answer = Answer::default();
        while !self.stopped.load(Ordering::SeqCst) {
            match rustix::io::read(&self.fuse, &mut request[..]) {
                Ok(n) => {
                    let threads = self.threads.load(Ordering::SeqCst);
                    if self.idle.load(Ordering::SeqCst) == 0
                        && threads < THREADS
                        && let Err(error) = self.another()
                    {
                        tracing::warn!("no thread for the files of a room: {error}");
                    }
                    self.one(&request[..n], &mut answer);
                }
                Err(Errno::AGAIN) => {
                    self.idle.fetch_add(1, Ordering::SeqCst);
                    let mut found = [epoll::Event {
                        flags: epoll::EventFlags::empty(),
                        data: epoll::EventData::new_u64(0),
                    }];
                    let _ = epoll::wait(&self.events, &mut found, None);
                    self.idle.fetch_sub(1, Ordering::SeqCst);
                }
                // The call was given up before anybody has read it.
                Err(Errno::INTR | Errno::NOENT) => {}
                // The mount is gone.
                Err(error) => {
                    if error != Errno::NODEV {
                        tracing::warn!("the files of a room have ended: {error}");
                    }
                    self.stop();
                }
            }
        }
    }

    fn one(self: &Arc<Self>, request: &[u8], answer: &mut Answer) {
        let mut body = Reader(request);
        let Ok(header) = body.header() else { return };
        match header.opcode {
            op::FORGET | op::BATCH_FORGET => {
                let _ = self.files.forget(&header, body);
                return;
            }
            op::INTERRUPT => {
                if let Ok(unique) = body.u64() {
                    self.interrupt(unique);
                }
                return;
            }
            _ => {}
        }
        answer.clear();
        match self.files.call(&header, body, &[], answer) {
            Ok(()) => self.reply(&header, Ok(()), answer),
            Err(Stop::Error(error)) => self.reply(&header, Err(error), answer),
            Err(wait) => {
                let body = body.0.to_vec();
                let server = self.clone();
                self.runtime.spawn(server.wait(header, body, wait));
            }
        }
    }

    fn reply(&self, header: &Header, result: Result<(), Errno>, answer: &mut Answer) {
        let bytes = answer.finish(header.unique, result);
        // `NOENT`: nobody waits for it any more.
        match rustix::io::write(&self.fuse, bytes) {
            Ok(_) | Err(Errno::NOENT | Errno::NODEV) => {}
            Err(error) => tracing::warn!("call {} of a room has no answer: {error}", header.opcode),
        }
    }

    // Waiting

    fn interrupt(&self, unique: u64) {
        let mut waits = self.waits.lock().unwrap();
        match waits.turns.get(&unique) {
            Some(turn) => turn.notify_one(),
            None => {
                if waits.early.len() == 1024 {
                    waits.early.pop_front();
                }
                waits.early.push_back(unique);
            }
        }
    }

    /// Only this call waits. The threads go on with all others.
    async fn wait(self: Arc<Self>, header: Header, body: Vec<u8>, mut stop: Stop) {
        let turn = Arc::new(Notify::new());
        let fits = {
            let mut waits = self.waits.lock().unwrap();
            if waits.early.contains(&header.unique) || self.stopped.load(Ordering::SeqCst) {
                turn.notify_one();
            }
            let fits = waits.turns.len() < WAITING;
            if fits {
                waits.turns.insert(header.unique, turn.clone());
            }
            fits
        };
        let mut answers = Vec::new();
        let result = loop {
            match stop {
                _ if !fits => break Err(Errno::ACCESS),
                Stop::Error(error) => break Err(error),
                Stop::Ask(request) => {
                    let asking = self.files.fs.gate.ask(request.clone());
                    let Some(verdict) = self.unless_killed(&turn, header.thread, asking).await
                    else {
                        break Err(Errno::INTR);
                    };
                    let verdict = match verdict {
                        Verdict::Ask => Verdict::No,
                        verdict => verdict,
                    };
                    answers.push((request, verdict));
                }
                Stop::Locked(wait) => {
                    let (done, free) = oneshot::channel();
                    // Not one of the runtime's threads, because it waits for those when it ends.
                    let thread = std::thread::Builder::new().name("lock".into());
                    let started = thread.spawn(move || done.send(wait.block()));
                    if started.is_err() {
                        break Err(Errno::NOLCK);
                    }
                    tokio::select! {
                        result = free => match result {
                            Ok(Ok(())) => {}
                            Ok(Err(error)) => break Err(error),
                            Err(_) => break Err(Errno::NOLCK),
                        },
                        () = turn.notified() => break Err(Errno::INTR),
                    }
                }
            }
            if self.stopped.load(Ordering::SeqCst) {
                break Err(Errno::INTR);
            }
            // The whole call once more, now with the answers.
            let (server, call) = (self.clone(), (body.clone(), answers.clone()));
            let again = tokio::task::spawn_blocking(move || {
                let mut answer = Answer::default();
                let (body, answers) = call;
                let result = server
                    .files
                    .call(&header, Reader(&body), &answers, &mut answer);
                if result.is_ok() {
                    server.reply(&header, Ok(()), &mut answer);
                }
                result
            });
            match again.await {
                Ok(Ok(())) => break Ok(()),
                Ok(Err(next)) => stop = next,
                Err(_) => break Err(Errno::IO),
            }
        };
        if fits {
            self.waits.lock().unwrap().turns.remove(&header.unique);
        }
        if let Err(error) = result {
            self.reply(&header, Err(error), &mut Answer::default());
        }
    }

    /// The answer, or `None` if the app doesn't live to hear it.
    ///
    /// The kernel says only once that a signal has come, and not whether it kills. If the app only gets a signal that it handles, then
    /// it goes on waiting, because few programs expect that opening a file is interrupted. From then on, somebody has to look whether
    /// it was killed after all: once a second, and only as long as this question is open.
    async fn unless_killed(
        &self,
        turn: &Notify,
        thread: u32,
        mut asking: impl Future<Output = Verdict> + Unpin,
    ) -> Option<Verdict> {
        let mut looks = false;
        loop {
            tokio::select! {
                biased;
                verdict = &mut asking => return Some(verdict),
                () = turn.notified() => looks = true,
                () = tokio::time::sleep(Duration::from_secs(1)), if looks => {}
            }
            let stopped = self.stopped.load(Ordering::SeqCst);
            if stopped || matches!(signals(thread), Signals::MustLeave) {
                return None;
            }
        }
    }
}

/// Looks at the signals that wait for a thread. The kernel gives `SIGKILL` to every thread of a process that is killed, by whatever
/// signal. A thread that is woken without any is about to be frozen, and as long as it is in our call, the computer can't sleep.
fn signals(thread: u32) -> Signals {
    let status = std::fs::read_to_string(format!("/proc/{thread}/status")).unwrap_or_default();
    let pending = |name: &str| {
        let line = status.lines().find_map(|line| line.strip_prefix(name));
        u64::from_str_radix(line.unwrap_or("0").trim(), 16).unwrap_or(0)
    };
    let all = pending("SigPnd:") | pending("ShdPnd:");
    let kill = 1 << (libc::SIGKILL - 1);
    match all == 0 || all & kill != 0 {
        true => Signals::MustLeave,
        false => Signals::CanWait,
    }
}
