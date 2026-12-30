//! The middle of the service, as the parts around it see it: the socket of the owner, `ssh`, Firefox, and the Secret Service for apps.
//!
//! Each of these parts knows the language of whoever calls, and nothing about files, keys or questions. [`Core`] is the other half, and the
//! only one that opens an entry. So each part can be built and tested with [`crate::fake::Fake`] in its place.
//!
//! Everything here may wait: for the owner, or for the disk. Call it from a thread of its own, or with `spawn_blocking`.

use crate::entry::{Details, NewEntry, Row};
use crate::firefox::{Move, Offer};
use crate::request::{Compared, Event, Kept, Refusal, Reply, Request};
use crate::{Asker, Id, Secret, Status, Use};
use std::collections::VecDeque;
use std::os::fd::OwnedFd;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

/// Fields with their values.
pub type Values = Vec<(String, Secret)>;

pub trait Core: Send + Sync {
    fn status(&self) -> Status;

    /// Waits while somebody signs in, at most so long. With `apps`, for the passwords of apps, which stay open longer. `false` if it is
    /// still locked. **Never say then that there is nothing:** an app would make a new key and write it over the old one.
    fn wait_open(&self, apps: bool, patience: Duration) -> bool;

    /// All entries but the passwords of apps. While it is locked, only those that a permission still covers.
    fn rows(&self) -> Vec<Row>;

    /// The passwords of apps, with their attributes. The secrets come with [`Core::use_it`] or [`Core::click`].
    fn apps(&self) -> Result<Vec<Details>, Refusal>;

    fn details(&self, id: &Id) -> Result<Details, Refusal>;

    /// Somebody wants to do this with an entry. Asks the owner unless [`Asker::is_free`] says otherwise or a permission covers it, writes
    /// it down, and gives these fields after a yes. The other fields stay out of the answer, and so do those that aren't there.
    fn use_it(&self, by: &Asker, id: &Id, what: &Use, fields: &[&str]) -> Result<Values, Refusal>;

    /// The same for something that the owner has just clicked, or that needs no question by a rule. `answer` is what the log says.
    ///
    /// **Whoever calls this vouches for the click.** Those are the socket of the owner after [`crate::may`], Firefox after
    /// [`Core::offer`], and the Secret Service for an app that gets back what it has saved itself.
    fn click(&self, by: &Asker, id: &Id, what: &Use, fields: &[&str]) -> Result<Values, Refusal>;

    /// Puts an entry in, see [`Request::Keep`]. `what` is for the log, and with `asks` the owner has to say yes first.
    fn keep(
        &self,
        by: &Asker,
        entry: NewEntry,
        replaces: bool,
        what: &Use,
        asks: bool,
    ) -> Result<Kept, Refusal>;

    /// See [`Request::Compare`]. [`Compared::of`] does the work.
    fn compare(&self, entry: &NewEntry) -> Result<Compared, Refusal>;

    fn change(&self, id: &Id, fields: Vec<(String, Option<Secret>)>) -> Result<(), Refusal>;

    fn delete(&self, ids: &[Id]) -> Result<(), Refusal>;

    /// Shows a list on the desktop and waits for the click. `None` if it was closed, or if there is no desktop.
    fn offer(&self, offer: Offer) -> Option<usize>;

    /// For a list that is open.
    fn press(&self, offer: u64, key: Move);
    fn close(&self, offer: u64);

    /// *Not for this site*, in the balloon after a sign-in.
    fn never_saves(&self, site: &str) -> bool;
    fn never_save(&self, site: &str);

    /// What happens from now on. [`Feed::close`] ends it.
    fn watch(&self) -> Arc<Feed>;

    /// The part on the desktop has come, with the session bus and the files of oo7. It gets the lists.
    fn desk(&self, files: Vec<OwnedFd>) -> Arc<Feed>;

    /// What only the socket of the owner asks for. [`crate::may`] has said yes already.
    fn more(&self, by: &Asker, request: Request) -> Result<Reply, Refusal>;
}

/// Events on their way to one program.
#[derive(Default)]
pub struct Feed {
    inside: Mutex<(VecDeque<Event>, bool)>,
    rings: Condvar,
}

/// Whoever doesn't read hears later that something has changed. More than this says the same.
const MOST: usize = 256;

impl Feed {
    /// `false` if nobody listens any more.
    pub fn send(&self, event: Event) -> bool {
        let mut inside = self.inside.lock().unwrap_or_else(PoisonError::into_inner);
        let (events, closed) = &mut *inside;
        if *closed {
            return false;
        }
        if events.back() != Some(&event) && events.len() < MOST {
            events.push_back(event);
        }
        self.rings.notify_all();
        true
    }

    /// Waits for the next one. `None` once it is closed.
    pub fn next(&self) -> Option<Event> {
        let mut inside = self.inside.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if inside.1 {
                return None;
            }
            if let Some(event) = inside.0.pop_front() {
                return Some(event);
            }
            inside = self
                .rings
                .wait(inside)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    pub fn close(&self) {
        let mut inside = self.inside.lock().unwrap_or_else(PoisonError::into_inner);
        inside.1 = true;
        self.rings.notify_all();
    }
}
