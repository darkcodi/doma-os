//! Other programs: holding each one before it starts, and noting what was started.
//!
//! What came with the app runs in the same room, so it can do what the app can and nothing more. Holding it is for the owner: he sees
//! what an app starts, and can make each helper a question. An app that wants to hide something from this can, see [`caller`]. The wall
//! is the room, and what has **No** isn't in there from the next start on, see [`covers`].
//!
//! [`crate::outside`] has the programs that didn't come with the app.

pub mod caller;
pub mod covers;
pub mod listener;
pub mod names;

use crate::outside::Outside;
use crate::{Extras, INSIDE, Room};
use anyhow::{Context, Result};
use caller::{Found, Target};
use doma_permissions::{From, Gate, Request, Verdict};
use listener::{Held, Listener};
use std::collections::HashMap;
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Once};
use tokio::runtime::Handle;

/// Lives as long as the room does.
#[derive(Default)]
pub struct Programs {
    outside: Arc<Outside>,
    rules: Rules,
}

/// What passes without a question.
#[derive(Debug, Clone, Default)]
pub struct Rules {
    /// So many programs at the beginning make the room: bubblewrap, and what it starts.
    pub first: u32,
    /// Doma's own program in the room. What it starts is the app.
    pub starter: Option<PathBuf>,
    /// Files in the app's packages that Doma's program for links covers.
    pub openers: Vec<PathBuf>,
    /// What came with the app: its packages, and other folders, as the room sees them.
    pub own: Vec<PathBuf>,
    /// Where to note what was refused, see [`covers::note`].
    pub notes: Option<PathBuf>,
}

/// Before the room is made. Adds the programs that stand in for others to [`Extras::path`], and the socket that they talk to.
pub async fn open(room: &Arc<Room>, extras: &mut Extras) -> Result<Programs> {
    let notes = room.own_home.with_file_name("refused-programs");
    let refused = covers::refused(&room.answers);
    let main = room.program.clone();
    let list = (room.clone(), refused.clone(), notes.clone());
    let (hidden, openers, own) = tokio::task::spawn_blocking(move || {
        let (room, refused, notes) = list;
        let roots = covers::roots(&room.closure.own, &room.trees, &room.app);
        let hidden = covers::find(&refused, &main, &roots, &notes);
        let openers = covers::openers(&roots);
        (
            hidden,
            openers,
            roots.into_iter().map(|root| root.inside).collect(),
        )
    })
    .await?;
    if !hidden.is_empty() {
        let nothing = room.folder.join("no-program");
        std::fs::write(&nothing, "").context("There is no empty file to put over programs")?;
        for path in &hidden {
            extras.read(&nothing, path);
        }
    }
    let outside = Outside::open(room, refused, &openers, extras).await?;
    let rules = Rules {
        first: 2,
        starter: Some(Path::new(INSIDE).join("programs/doma-room")),
        openers,
        own,
        notes: Some(notes),
    };
    Ok(Programs { outside, rules })
}

/// In the process that is about to become bubblewrap, right before that. It has only one thread, and no rights outside of its own
/// namespaces. Puts the filter for `execve` on it and returns the listener, which goes to [`Programs::listen`].
///
/// `no_new_privs` is set already.
pub fn before_bubblewrap() -> io::Result<Option<OwnedFd>> {
    listener::install().map(Some)
}

impl Programs {
    /// Answers for the listener. The first programs that it hears of are bubblewrap and `doma-room inside`, see [`crate::inside`].
    /// Bubblewrap doesn't go on before somebody answers.
    pub fn listen(&self, room: Arc<Room>, listener: OwnedFd) {
        let rules = self.rules.clone();
        if let Err(e) = hold(listener, rules, room.gate.clone(), self.outside.clone()) {
            // The listener is closed then, and nothing starts any more.
            tracing::error!("Nobody can answer for the programs of {}: {e}", room.app);
        }
    }
}

/// Answers for the listener in a thread of its own, which sleeps in the kernel and ends with the room. Questions wait elsewhere, so
/// other programs start meanwhile. Call it inside of a tokio runtime.
pub fn hold(
    listener: OwnedFd,
    rules: Rules,
    gate: Arc<dyn Gate>,
    outside: Arc<Outside>,
) -> io::Result<()> {
    let judge = Judge {
        rules,
        gate,
        outside,
        warned: Once::new(),
    };
    let holder = Holder {
        listener: Arc::new(Listener::new(listener)),
        judge: Arc::new(judge),
        handle: Handle::current(),
        seen: 0,
        apps: HashMap::new(),
    };
    let thread = std::thread::Builder::new().name("programs".into());
    thread.spawn(move || holder.run()).map(drop)
}

struct Holder {
    listener: Arc<Listener>,
    judge: Arc<Judge>,
    handle: Handle,
    /// How many programs have started, up to [`Rules::first`].
    seen: u32,
    /// Processes that Doma has started the app in, and when they began. An app often starts as a script that becomes another
    /// program, and that is no question.
    apps: HashMap<u32, u64>,
}

struct Judge {
    rules: Rules,
    gate: Arc<dyn Gate>,
    outside: Arc<Outside>,
    warned: Once,
}

/// What to do with a program that waits.
#[derive(Debug, PartialEq, Eq)]
enum Way {
    Go,
    /// Its call fails with this number.
    Fail(i32),
    /// The owner has to say. This is the name of the program, and where it is.
    Ask(String, PathBuf),
}

/// One program that waits. Whatever happens to the code that has it, it gets an answer.
struct Waiting {
    listener: Arc<Listener>,
    held: Held,
    is_answered: bool,
}

impl Waiting {
    fn answer(mut self, error: Option<i32>) {
        self.is_answered = true;
        self.listener.answer(self.held.id, error);
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        if !self.is_answered {
            self.listener.answer(self.held.id, Some(libc::EACCES));
        }
    }
}

impl Holder {
    fn run(mut self) {
        loop {
            match self.listener.next() {
                Ok(Some(held)) => self.meet(held),
                Ok(None) => return,
                Err(e) => {
                    tracing::error!("No program can start in this room any more: {e}");
                    return;
                }
            }
        }
    }

    fn meet(&mut self, held: Held) {
        let waiting = Waiting {
            listener: self.listener.clone(),
            held,
            is_answered: false,
        };
        if self.is_of_doma(&held) {
            return waiting.answer(None);
        }
        let target = match self.judge.read(&waiting, "filename", Target::read) {
            Ok(target) => target,
            Err(error) => return waiting.answer(Some(error)),
        };
        let judge = self.judge.clone();
        let handle = self.handle.clone();
        if target.is_quick() {
            let way = judge.way(&target, &waiting);
            return judge.end(waiting, way, &handle);
        }
        self.handle.spawn_blocking(move || {
            let way = judge.way(&target, &waiting);
            judge.end(waiting, way, &handle);
        });
    }

    /// Bubblewrap, what it starts, and the app itself.
    fn is_of_doma(&mut self, held: &Held) -> bool {
        let is_first = self.seen < self.judge.rules.first;
        if is_first {
            self.seen += 1;
            // The last of them is in the room already.
            if let Ok(root) = caller::root(held.pid) {
                self.judge.outside.sees(root);
            }
        }
        let starts_app = match self.judge.rules.starter.as_deref() {
            Some(starter) if !is_first => std::fs::read_link(format!("/proc/{}/exe", held.pid))
                .is_ok_and(|program| program == starter),
            Some(_) => false,
            None => is_first,
        };
        if !starts_app {
            let began = self.apps.get(&held.pid);
            let is_app = began.is_some_and(|began| caller::began(held.pid) == Some(*began));
            return is_first || is_app;
        }
        let began = caller::began(held.pid);
        // The number still belongs to whoever waits, so it was the right process.
        if !self.listener.waits(held.id) {
            return is_first;
        }
        self.apps
            .retain(|pid, began| caller::began(*pid) == Some(*began));
        self.apps.extend(began.map(|began| (held.pid, began)));
        true
    }
}

fn number(error: &io::Error) -> i32 {
    match error.raw_os_error() {
        // Such as a link that leads out of `/proc`. The app hears that it may not.
        None | Some(libc::EXDEV | libc::ESRCH | libc::EPERM | libc::EAGAIN) => libc::EACCES,
        Some(number) => number,
    }
}

/// One warning per room, even if the app keeps trying. Never log the path, arguments or memory addresses.
fn inspection_error(warned: &Once, tid: u32, stage: &'static str, error: &io::Error) -> i32 {
    if let Some(errno @ libc::EPERM) = error.raw_os_error() {
        warned.call_once(|| {
            tracing::warn!(
                supervisor = std::process::id(),
                target_tid = tid,
                stage,
                errno,
                "The room was refused a look at a program before it started"
            );
        });
    }
    number(error)
}

impl Judge {
    fn read<T>(
        &self,
        waiting: &Waiting,
        stage: &'static str,
        read: fn(&Held) -> io::Result<T>,
    ) -> Result<T, i32> {
        let held = &waiting.held;
        waiting
            .listener
            .inspect(held.id, || read(held))
            .ok_or(libc::EACCES)?
            .map_err(|error| inspection_error(&self.warned, held.pid, stage, &error))
    }

    fn way(&self, target: &Target, waiting: &Waiting) -> Way {
        let held = &waiting.held;
        let found = match waiting.listener.inspect(held.id, || target.find(held.pid)) {
            None => return Way::Fail(libc::EACCES),
            Some(Ok(found)) => found,
            // The kernel would say the same. Not to let it look again keeps the list right.
            Some(Err(e)) => return Way::Fail(number(&e)),
        };
        match target {
            Target::Path(path) => self.judge(&found, path),
            Target::Open(_) => self.judge(&found, &found.real),
        }
    }

    fn judge(&self, found: &Found, called: &Path) -> Way {
        let real = &found.real;
        if real.starts_with(INSIDE) {
            // This one would start anything without a question.
            let is_starter = self.rules.starter.as_ref() == Some(real);
            return if is_starter {
                Way::Fail(libc::EACCES)
            } else {
                Way::Go
            };
        }
        if self.rules.openers.contains(real) {
            return Way::Go;
        }
        let is_own = caller::is_in(real, &self.rules.own);
        if !is_own && let Some(name) = self.outside.brought(real, called) {
            // The owner has said yes, and what it needs came along. Meanwhile he may have changed his mind.
            let no = name.is_some_and(|name| self.look(From::YourApps, &name) == Verdict::No);
            return if no { Way::Fail(libc::EACCES) } else { Way::Go };
        }
        // Many wrappers of Nix are scripts, and they came along. A script that the app has made itself can be called anything: what
        // counts is the program that reads it.
        let shared = ["/nix/store", "/usr", "/app"];
        let came_along = is_own || shared.iter().any(|folder| real.starts_with(folder));
        let name = match &found.reader {
            Some(reader) if !came_along => {
                let real = reader.canonicalize();
                names::shown(real.as_deref().unwrap_or(reader), reader)
            }
            _ if real.as_os_str().as_bytes().starts_with(b"/memfd:") => {
                "a program without a file".into()
            }
            _ => names::shown(real, called),
        };
        match self.look(From::App, &name) {
            Verdict::Yes | Verdict::EmptyFolder => Way::Go,
            Verdict::No => {
                self.refuse(&name, real);
                Way::Fail(libc::EACCES)
            }
            Verdict::Ask => Way::Ask(name, real.clone()),
        }
    }

    fn look(&self, from: From, name: &str) -> Verdict {
        self.gate.look(&Request::Program {
            program: name.into(),
            from,
            command: String::new(),
        })
    }

    fn refuse(&self, name: &str, real: &Path) {
        self.outside.refuse(name);
        if let Some(notes) = self.rules.notes.as_deref()
            && caller::is_in(real, &self.rules.own)
        {
            covers::note(notes, real);
        }
    }

    fn end(self: Arc<Self>, waiting: Waiting, way: Way, handle: &Handle) {
        let (program, real) = match way {
            Way::Go => return waiting.answer(None),
            Way::Fail(error) => return waiting.answer(Some(error)),
            Way::Ask(program, real) => (program, real),
        };
        let command = match self.read(&waiting, "arguments", caller::arguments) {
            Ok(arguments) => names::command(&arguments),
            Err(error) => return waiting.answer(Some(error)),
        };
        let gone = Gone::of(waiting.held.pid);
        // What was read until now belongs to whoever waits.
        if !waiting.listener.waits(waiting.held.id) {
            return;
        }
        let question = self.gate.ask(Request::Program {
            program: program.clone(),
            from: From::App,
            command,
        });
        handle.spawn(async move {
            let verdict = tokio::select! {
                verdict = question => verdict,
                () = gone.wait() => return,
            };
            if !waiting.listener.waits(waiting.held.id) {
                return;
            }
            match verdict {
                Verdict::Yes | Verdict::EmptyFolder => waiting.answer(None),
                Verdict::No | Verdict::Ask => {
                    self.refuse(&program, &real);
                    waiting.answer(Some(libc::EACCES));
                }
            }
        });
    }
}

/// Whoever waits can be ended meanwhile. Then nobody needs the answer.
struct Gone(Option<OwnedFd>);

impl Gone {
    fn of(pid: u32) -> Gone {
        // Also for a thread that isn't the first one of its process. Linux before 6.9 knows only those.
        const THREAD: u32 = libc::O_EXCL as u32;
        let open = |flags: u32| -> Option<OwnedFd> {
            // SAFETY: takes numbers and returns a new descriptor.
            let file = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, flags) };
            // SAFETY: as above.
            (file >= 0).then(|| unsafe { std::os::fd::FromRawFd::from_raw_fd(file as i32) })
        };
        Gone(open(THREAD).or_else(|| open(0)))
    }

    async fn wait(self) {
        let file = self.0.map(|file| {
            let what = tokio::io::Interest::READABLE;
            // SAFETY: nothing else has this descriptor, and it is closed only with what is made of it.
            unsafe { tokio::io::unix::AsyncFd::register_with_interest(file, what) }
        });
        match file {
            Some(Ok(file)) => drop(file.readable().await),
            _ => std::future::pending().await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_read_is_reported_before_it_becomes_a_no() {
        let warned = Once::new();
        let failure = |errno| {
            inspection_error(
                &warned,
                123,
                "filename",
                &io::Error::from_raw_os_error(errno),
            )
        };
        assert_eq!(failure(libc::EFAULT), libc::EFAULT);
        assert_eq!(failure(libc::ENOENT), libc::ENOENT);
        assert_eq!(failure(libc::EACCES), libc::EACCES);
        assert!(!warned.is_completed());
        assert_eq!(failure(libc::EPERM), libc::EACCES);
        assert!(warned.is_completed());
        assert_eq!(failure(libc::EPERM), libc::EACCES);
    }
}
