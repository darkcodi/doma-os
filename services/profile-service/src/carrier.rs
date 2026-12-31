//! Carries the sealed entries of Doma Keys (`docs/DOMA_KEYS.md`) between this computer and the owner's repository.
//!
//! It can't open anything and decides nothing. `doma-keys-service` says what the set should be, and this part has the address, the SSH key
//! and the network. **It says that something was sent, and only a look afterwards shows that it has arrived.**
//!
//! Two events of Doma Keys make it move: something is new here ([`Event::Send`]), and somebody wants to know what is new there
//! ([`Event::Look`]). Beside that, it looks once more when a look had no network. Nothing repeats by itself.

use crate::error::Result;
use crate::others::git_host;
use crate::service::{Now, Service};
use doma_history::{Cancel, Error, SealedSent};
use doma_keys::{Bytes, Client, Event, Files, Refusal, Reply, Request, State as Is, Why};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::sync::Notify;
use tokio::time::Instant;

/// Somebody who changes something mostly changes more.
const QUIET: Duration = Duration::from_secs(30);
/// Between two times that something is sent. Each one stays in the repository for good.
const APART: Duration = Duration::from_secs(120);
/// So often, another computer may be faster in a row.
const TRIES: usize = 5;
/// If Doma Keys ends so soon, it isn't there or can't run.
const SOON: Duration = Duration::from_secs(5);
const FAILS: u32 = 3;

pub struct Carrier {
    state: Mutex<State>,
    changed: Notify,
    /// Wakes the thread that listens, after Doma Keys wasn't there.
    again: Mutex<Option<Sender<()>>>,
}

#[derive(Debug, Default)]
struct State {
    /// Something has to go there, at this moment.
    due: Option<Instant>,
    /// Somebody wants to know what is there.
    look: bool,
    /// There was no network. Then it looks once there is one.
    missed: bool,
    leaving: bool,
    sent: Option<Instant>,
    /// Where it has looked last.
    address: Option<String>,
    /// What Doma Keys knows of this computer's key at the Git host.
    line: String,
}

/// What came of it.
#[derive(Debug, PartialEq, Eq)]
enum Came {
    /// The repository has what this computer has. `true`: something was sent for that.
    Together(bool),
    /// It is locked or isn't there. It says when that is over.
    Later,
    Stays(Why),
}

impl Default for Carrier {
    fn default() -> Carrier {
        Carrier {
            state: Mutex::default(),
            changed: Notify::new(),
            again: Mutex::default(),
        }
    }
}

impl Carrier {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn heard(&self, event: &Event) {
        {
            let mut state = self.state();
            match event {
                Event::Send => state.is_due(Instant::now()),
                Event::Look => state.look = true,
                _ => return,
            }
        }
        self.changed.notify_one();
    }

    /// There may be a network now, or the computer was asleep.
    pub(crate) fn retry(&self) {
        {
            let mut state = self.state();
            state.look |= std::mem::take(&mut state.missed);
        }
        self.wake();
    }

    /// The same after the computer was asleep, when the others had time to do something.
    pub(crate) fn woke_up(&self) {
        self.state().look = true;
        self.wake();
    }

    fn wake(&self) {
        let again = self.again.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(again) = &*again {
            let _ = again.send(());
        }
        self.changed.notify_one();
    }

    /// The profile may have another repository now.
    pub(crate) fn address_matters(&self, address: Option<&str>) {
        {
            let mut state = self.state();
            if state.address.as_deref() == address {
                return;
            }
            state.look = true;
        }
        self.changed.notify_one();
    }

    /// Somebody signs out. What is ready goes now.
    pub(crate) fn signing_out(&self) {
        self.state().leaving = true;
        self.changed.notify_one();
    }
}

impl State {
    /// A change has come. 30 seconds after the last one it goes, and not right after another time.
    fn is_due(&mut self, now: Instant) {
        let quiet = now + QUIET;
        let apart = self.sent.map_or(quiet, |sent| sent + APART);
        self.due = Some(quiet.max(apart));
    }

    /// Whether there is something to do right now. If not, when.
    fn next(&self, now: Instant) -> (bool, Option<Instant>) {
        let is_due = self.due.is_some_and(|due| self.leaving || due <= now);
        (self.look || is_due, self.due)
    }
}

/// Hears what happens in Doma Keys, in a thread of its own. Ends with the program.
fn listen(service: &Arc<Service>) {
    let (send, again) = channel();
    let carrier = &service.carrier;
    *carrier.again.lock().unwrap_or_else(PoisonError::into_inner) = Some(send);
    let service = Arc::downgrade(service);
    let heard = move |event: &Event| match service.upgrade() {
        Some(service) => {
            service.carrier.heard(event);
            true
        }
        None => false,
    };
    let thread = std::thread::Builder::new().name("doma-keys".into());
    if let Err(error) = thread.spawn(move || listens(&again, heard)) {
        tracing::warn!("Nobody carries the entries of Doma Keys: {error}");
    }
}

fn listens(again: &Receiver<()>, heard: impl Fn(&Event) -> bool) {
    let mut fails = 0;
    loop {
        let began = std::time::Instant::now();
        if let Ok(events) = Client::connect().and_then(Client::watch) {
            // It says first how it is. If it is open already, nobody will say that it was opened.
            let mut is_first = true;
            for event in events {
                let is_open = matches!(&event, Event::Status(status) if status.state == Is::Open);
                if std::mem::take(&mut is_first) && is_open && !heard(&Event::Look) {
                    return;
                }
                if !heard(&event) {
                    return;
                }
            }
        }
        // systemd starts it again for whoever connects, such as after an update.
        fails = match began.elapsed() < SOON {
            true => fails + 1,
            false => 0,
        };
        if fails >= FAILS {
            // Doma Keys is turned off, or it can't run. The next network or the next morning is early enough.
            if again.recv().is_err() {
                return;
            }
            while again.try_recv().is_ok() {}
            fails = 0;
        }
    }
}

/// Never ends.
pub async fn follow(service: Arc<Service>) {
    listen(&service);
    let carrier = &service.carrier;
    loop {
        let (is_now, at) = carrier.state().next(Instant::now());
        if is_now {
            let (look, _) = {
                let mut state = carrier.state();
                // What comes while it is on its way counts for the next time.
                (std::mem::take(&mut state.look), state.due.take())
            };
            // Whoever has opened the window or unlocked the screen waits for it, and a look is small.
            if !look && service.is_metered().await {
                carrier.state().missed = true;
                continue;
            }
            carry(&service).await;
            continue;
        }
        match at {
            Some(at) => tokio::select! {
                () = tokio::time::sleep_until(at) => {}
                () = carrier.changed.notified() => {}
            },
            None => carrier.changed.notified().await,
        }
    }
}

async fn carry(service: &Arc<Service>) {
    let came = service
        .apart(|service| Ok(carry_now(service, &Cancel::new())))
        .await;
    let mut state = service.carrier.state();
    match came.unwrap_or(Ok(Came::Later)) {
        Ok(Came::Together(has_sent)) => {
            state.missed = false;
            if has_sent {
                state.sent = Some(Instant::now());
            }
        }
        Ok(Came::Later) => {}
        Ok(Came::Stays(why)) => tracing::info!("The entries of Doma Keys stay here: {why:?}"),
        Err(error) => {
            tracing::info!("The entries of Doma Keys wait: {error}");
            state.missed = true;
        }
    }
}

fn to_carry(files: std::collections::BTreeMap<String, Vec<u8>>) -> Files {
    let files = files.into_iter();
    Files(files.map(|(path, file)| (path, Bytes(file))).collect())
}

/// Looks, sends what comes out of that, and looks once more. An error is one of the network.
fn carry_now(service: &Service, cancel: &Cancel) -> Result<Came> {
    let Now::Good(loaded) = service.now() else {
        return Ok(Came::Later);
    };
    let Ok(mut keys) = Client::connect() else {
        return Ok(Came::Later);
    };
    let address = loaded.setup.git.private.clone();
    service.carrier.state().address = address.clone();
    let Some(address) = address else {
        return Ok(stays(&mut keys, Why::NoRepository));
    };
    // Another computer can take it away at the Git host if this one is lost.
    if let Some(key) = git_host::state(&service.places).key
        && service.carrier.state().line != key.public
    {
        let line = key.public.clone();
        if keys.ask(&Request::OwnKey { line }).is_ok() {
            service.carrier.state().line = key.public;
        }
    }
    let repository = service.repository()?;
    let mut has_sent = false;
    for _ in 0..TRIES {
        let there = match repository.get_sealed(&address, cancel) {
            Ok(there) => there,
            // The key of a new computer isn't at the host yet, or was taken away.
            Err(Error::NotLetIn { .. } | Error::NoRepository(_) | Error::NoKey(_)) => {
                return Ok(stays(&mut keys, Why::MayNotSend));
            }
            Err(error) => return Err(error.into()),
        };
        let brings = Request::Exchange {
            there: to_carry(there.files.clone()),
        };
        let (files, only_i_read_it) = match keys.ask(&brings) {
            Ok(Reply::Exchange {
                files: Some(files),
                only_i_read_it,
            }) => (files, only_i_read_it),
            Ok(Reply::Exchange { files: None, .. }) => return Ok(Came::Together(has_sent)),
            Err(Refusal::Locked | Refusal::NotThere) => return Ok(Came::Later),
            other => {
                tracing::warn!("Doma Keys doesn't take what is in the repository: {other:?}");
                return Ok(Came::Later);
            }
        };
        let bare = files.0.iter();
        let bare = bare.map(|(path, file)| (path.clone(), file.0.clone()));
        let sent =
            repository.send_sealed(&address, &there, &bare.collect(), only_i_read_it, cancel)?;
        match sent {
            SealedSent::Done => {
                has_sent = true;
                if keys.ask(&Request::Sent { files }).is_err() {
                    return Ok(Came::Together(has_sent));
                }
            }
            SealedSent::NeedsTheirs => {}
            SealedSent::NotPrivate => return Ok(stays(&mut keys, Why::NotPrivate)),
            SealedSent::NobodyKnows => return Ok(stays(&mut keys, Why::NobodyKnows)),
            SealedSent::MayNotSend => return Ok(stays(&mut keys, Why::MayNotSend)),
        }
    }
    tracing::warn!("Another computer was always faster. The entries of Doma Keys wait.");
    Ok(Came::Together(has_sent))
}

fn stays(keys: &mut Client, why: Why) -> Came {
    // While it is locked, it asks again after it is open.
    let _ = keys.ask(&Request::Stays { why });
    Came::Stays(why)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn what_changes_goes_after_a_pause_and_not_too_often() {
        let carrier = Carrier::default();
        let start = Instant::now();
        let after = |seconds| start + Duration::from_secs(seconds);
        assert_eq!(carrier.state().next(start), (false, None));
        // What is only different here, or a new state, is nothing for the repository.
        carrier.heard(&Event::Changed);
        carrier.heard(&Event::Status(doma_keys::Status::default()));
        assert_eq!(carrier.state().next(start), (false, None));

        carrier.heard(&Event::Send);
        assert_eq!(carrier.state().next(after(29)), (false, Some(after(30))));
        carrier.state().is_due(after(10));
        assert_eq!(carrier.state().next(after(39)), (false, Some(after(40))));
        assert!(carrier.state().next(after(40)).0);
        carrier.state().due = None;

        carrier.state().sent = Some(after(40));
        carrier.state().is_due(after(50));
        assert_eq!(carrier.state().next(after(159)), (false, Some(after(160))));
        // Nobody waits at the sign-out.
        carrier.signing_out();
        assert!(carrier.state().next(after(60)).0);
        carrier.state().due = None;
        assert!(!carrier.state().next(after(60)).0);
    }

    #[tokio::test(start_paused = true)]
    async fn a_look_that_was_missed_comes_with_the_network() {
        let carrier = Carrier::default();
        carrier.retry();
        assert!(!carrier.state().look, "nothing was missed");
        carrier.state().missed = true;
        carrier.retry();
        assert!(carrier.state().next(Instant::now()).0);
        assert!(!carrier.state().missed);
        carrier.state().look = false;
        carrier.woke_up();
        assert!(carrier.state().look);
        carrier.state().look = false;
        carrier.address_matters(None);
        assert!(!carrier.state().look);
        carrier.address_matters(Some("git@github.com:sam/doma.git"));
        assert!(carrier.state().look);
    }
}
