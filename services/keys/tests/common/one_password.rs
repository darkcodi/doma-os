//! What stands around the service for 1Password: something that starts the program with the network as systemd does, with each connection a
//! new one, and a program between it and 1Password that a test can cut.

// Each test uses its own part.
#![allow(dead_code)]

use super::{Pc, ask};
use doma_keys::one_password::{
    Fate, Got, Item, Key, List, Now, OnePassword, Said, SignIn, Trouble, Wish, Write,
};
use doma_keys::{Event, Feed, Refusal, Reply, Request, Role, Secret};
use doma_keys_service::one_password;
use doma_keys_service::service::Service;
use doma_one_password::{Account, There, serve};
use std::io;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;

/// How often it was started, how many run now, and how many jobs are left before the power fails.
#[derive(Clone, Default)]
pub struct Starts {
    pub started: Arc<AtomicUsize>,
    pub now: Arc<AtomicUsize>,
    /// Below zero: it never fails.
    left: Arc<AtomicI64>,
}

impl Starts {
    pub fn started(&self) -> usize {
        self.started.load(Ordering::SeqCst)
    }

    pub fn runs(&self) -> bool {
        self.now.load(Ordering::SeqCst) > 0
    }

    /// After so many jobs, the work is done and nobody hears of it.
    pub fn is_cut_after(&self, jobs: i64) {
        self.left.store(jobs, Ordering::SeqCst);
    }
}

/// An account that is cut off after so many jobs.
struct Cut<'a, A> {
    inner: A,
    stream: &'a UnixStream,
    runs: Starts,
}

impl<A> Cut<'_, A> {
    fn after<T>(&self, done: Result<T, Trouble>) -> Result<T, Trouble> {
        if self.runs.left.load(Ordering::SeqCst) >= 0
            && self.runs.left.fetch_sub(1, Ordering::SeqCst) == 0
        {
            self.runs.left.store(-1, Ordering::SeqCst);
            let _ = self.stream.shutdown(std::net::Shutdown::Both);
        }
        done
    }
}

impl<A: Account> There for Cut<'_, A> {
    fn list(&mut self) -> Result<List, Trouble> {
        let done = self.inner.list();
        self.after(done)
    }

    fn get(&mut self, keys: &[Key]) -> Result<Vec<Got>, Trouble> {
        let done = self.inner.get(keys);
        self.after(done)
    }

    fn check(&mut self, keys: &[Key]) -> Result<Vec<Fate>, Trouble> {
        let done = self.inner.check(keys);
        self.after(done)
    }

    fn write(&mut self, write: &Write) -> Result<Item, Trouble> {
        let done = self.inner.write(write);
        self.after(done)
    }
}

impl<A: Account> Account for Cut<'_, A> {
    fn is_signed_in(&self) -> bool {
        self.inner.is_signed_in()
    }

    fn sign_in(&mut self, sign_in: SignIn, tell: &mut dyn FnMut(Said)) -> Result<Said, Trouble> {
        self.inner.sign_in(sign_in, tell)
    }

    fn code(&mut self, code: Secret) -> Result<Said, Trouble> {
        self.inner.code(code)
    }

    fn wait_for_network(&mut self, stream: &UnixStream) -> io::Result<Said> {
        self.inner.wait_for_network(stream)
    }
}

/// Starts the program for each connection, as systemd does. `program` serves one until its end.
pub fn socket(
    computer: &Pc,
    name: &str,
    program: impl Fn(&UnixStream, &Starts) + Send + Sync + 'static,
) -> (PathBuf, Starts) {
    let place = computer.folder.path().join(name);
    let listener = UnixListener::bind(&place).unwrap();
    let runs = Starts::default();
    runs.is_cut_after(-1);
    let (own, program) = (runs.clone(), Arc::new(program));
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { return };
            own.started.fetch_add(1, Ordering::SeqCst);
            own.now.fetch_add(1, Ordering::SeqCst);
            let (program, runs) = (program.clone(), own.clone());
            std::thread::spawn(move || {
                program(&stream, &runs);
                runs.now.fetch_sub(1, Ordering::SeqCst);
            });
        }
    });
    (place, runs)
}

/// Serves an account that can be cut off.
pub fn serves(stream: &UnixStream, runs: &Starts, account: impl Account) {
    let mut account = Cut {
        inner: account,
        stream,
        runs: runs.clone(),
    };
    let _ = serve(stream, &mut account);
}

/// The thread of the service, as `main.rs` starts it.
pub fn begins(service: &Arc<Service>, place: &std::path::Path) {
    let (service, place) = (service.clone(), place.to_owned());
    std::thread::spawn(move || one_password::serve(&service, &place));
}

pub fn wish(service: &Service, wish: Wish) -> Result<OnePassword, Refusal> {
    match ask(service, Role::Window, Request::OnePassword(wish))? {
        Reply::OnePassword(state) => Ok(*state),
        other => panic!("{other:?}"),
    }
}

pub fn state(service: &Service) -> OnePassword {
    wish(service, Wish::State).unwrap()
}

/// Waits for this state, and says which one there is if it never comes.
pub fn until(
    service: &Service,
    feed: &Feed,
    what: &str,
    fits: impl Fn(&OnePassword) -> bool,
) -> OnePassword {
    let (done, waits) = std::sync::mpsc::channel::<()>();
    std::thread::scope(|scope| {
        scope.spawn(move || {
            if waits.recv_timeout(Duration::from_secs(60)) == Err(RecvTimeoutError::Timeout) {
                feed.close();
            }
        });
        let _done = done;
        loop {
            let now = state(service);
            if fits(&now) {
                return now;
            }
            // Whoever changes the state says so.
            loop {
                match feed.next() {
                    Some(Event::Status(_) | Event::Changed) => break,
                    Some(_) => {}
                    None => panic!("{what} never comes: {now:?}"),
                }
            }
        }
    })
}

pub fn is_over(now: &OnePassword) -> bool {
    !matches!(
        now.now,
        Now::Looks | Now::Begins { .. } | Now::Fetches { .. }
    )
}

/// **Look now**, until its end.
pub fn looks(service: &Service, feed: &Feed) -> OnePassword {
    wish(service, Wish::Look).unwrap();
    until(service, feed, "a look", is_over)
}
