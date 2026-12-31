//! The middle of the service, as the parts around it see it: the socket of the owner, `ssh`, Firefox, and the Secret Service for apps.
//!
//! Each of these parts knows the language of whoever calls, and nothing about files, keys or questions. [`Core`] is the other half, and the
//! only one that opens an entry. So each part can be built and tested with [`crate::fake::Fake`] in its place.
//!
//! Everything here may wait: for the owner, or for the disk. Call it from a thread of its own, or with `spawn_blocking`.

use crate::entry::{Details, NewEntry, Row};
use crate::firefox::Offer;
use crate::request::{Compared, Event, Kept, Refusal, Reply, Request};
use crate::{Asker, Id, Secret, Status, Use};
use std::collections::VecDeque;
use std::os::fd::OwnedFd;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

/// Fields with their values.
pub type Values = Vec<(String, Secret)>;

/// A file in which oo7 has passwords of apps. It is encrypted with the password of the sign-in.
#[derive(Clone, PartialEq, Eq)]
pub struct OldFile {
    /// `login.keyring`
    pub name: String,
    pub bytes: Vec<u8>,
}

/// **What is open when.** Passwords of apps ([`crate::Kind::App`]) follow [`Status::apps_open`], and everything else follows
/// [`Status::is_open`]. That counts for every method here: `details`, `change`, `delete`, `keep` and `click` say [`Refusal::Locked`]
/// otherwise. Only `use_it` goes on with what a running permission covers.
pub trait Core: Send + Sync {
    fn status(&self) -> Status;

    /// Waits while somebody signs in, at most so long. With `apps`, for the passwords of apps, which stay open longer. `false` if it is
    /// still locked. **Never say then that there is nothing:** an app would make a new key and write it over the old one.
    fn wait_open(&self, apps: bool, patience: Duration) -> bool;

    // ---- Who asks ----

    /// Finds out through the guard who this process is. Every front end takes its [`Asker`] from here: the process at the other end of a
    /// socket ([`crate::door::Peer`]), or of a message on the session bus. `None` if it has ended or nobody can tell.
    fn who(&self, process: Arc<OwnedFd>) -> Option<Asker>;

    /// What `doma-key-look` says about this process, such as which commits are about to be pushed. It is what the program says, and no proof.
    fn look(&self, by: &Asker) -> Option<String>;

    // ---- What there is ----

    /// All entries but the passwords of apps. While it is locked, those that a permission still covers, and **every SSH key**, because names
    /// and public halves are no secret. So the agent can say that it is locked, and `ssh` doesn't tell somebody that their key is wrong.
    fn rows(&self) -> Vec<Row>;

    /// The passwords of apps, with their attributes. The secrets come with [`Core::use_apps`] or [`Core::click`]. Their field `app` is
    /// [`crate::apps::name`] of the app that has saved them, and empty for what came from oo7.
    fn apps(&self) -> Result<Vec<Details>, Refusal>;

    fn details(&self, id: &Id) -> Result<Details, Refusal>;

    /// Whether this field has this very value. It is only compared, nothing leaves and nothing is written down, so **nobody may hear the answer
    /// as often as they like.** For Firefox, which offers to save what isn't there yet.
    fn has(&self, id: &Id, field: &str, value: &Secret) -> bool {
        let _ = (id, field, value);
        false
    }

    /// The entry that this server took last, by the checksum of its key. It goes first, because the first key that fits decides the account.
    /// The SSH agent keeps more of the kind under names of its own, such as `git@SHA256:… <number>` for an account where this entry was used.
    fn takes(&self, server: &str) -> Option<Id>;
    fn took(&self, server: &str, id: &Id);

    // ---- Using it ----

    /// Somebody wants to do this with an entry. Asks the owner unless [`Asker::is_free`] says otherwise or a permission covers it, writes
    /// it down, and gives these fields after a yes. The other fields stay out of the answer, and so do those that aren't there.
    ///
    /// A [`crate::Free::once_for`] counts only once. For [`Use::GitHub`] without a change of its own, **Once** counts for the same
    /// [run](Asker::run) of `gh` until it ends.
    fn use_it(&self, by: &Asker, id: &Id, what: &Use, fields: &[&str]) -> Result<Values, Refusal>;

    /// The same for several passwords of one app, with one question for all of them. `what` is [`Use::AppPassword`].
    fn use_apps(&self, by: &Asker, ids: &[Id], what: &Use) -> Result<Vec<(Id, Secret)>, Refusal>;

    /// The same for something that the owner has just clicked, or that needs no question by a rule. `answer` is what the log says.
    ///
    /// **Whoever calls this vouches for the click.** Those are the socket of the owner after [`crate::may`], Firefox after
    /// [`Core::offer`], and the Secret Service for an app that gets back what it has saved itself.
    fn click(&self, by: &Asker, id: &Id, what: &Use, fields: &[&str]) -> Result<Values, Refusal>;

    /// An app gets back what it has saved itself, see [`crate::apps::may`]. Nobody is asked, and **it isn't in the log:** Mail does this every
    /// few minutes. When it was used last is worth writing down once an hour.
    fn own_app(&self, by: &Asker, id: &Id) -> Result<Secret, Refusal>;

    /// This came from oo7, and now it is known whose it is: the field [`crate::field::APP`] gets this name. The line in the log is there
    /// already.
    fn give_to_app(&self, id: &Id, app: &str) -> Result<(), Refusal>;

    /// Writes down that somebody wanted this and that nobody was asked, because a rule says no: [`Use::Forwarded`].
    fn refuse(&self, _by: &Asker, _id: &Id, _what: &Use) {}

    /// It is locked, and no permission covers what somebody wants. This writes it down and tells the owner later. `id`, if its name is known.
    fn is_locked_for(&self, _by: &Asker, _id: Option<&Id>, _what: &Use) {}

    /// Asks about something that isn't about one entry, such as [`Use::Export`], and writes it down.
    fn consent(&self, by: &Asker, what: &Use) -> Result<(), Refusal>;

    // ---- Changing it. A yes means that it is on the disk, with its folder. ----

    /// Puts an entry in, see [`Request::Keep`]. `what` is for the log. With `asks`, the owner has to say yes first, and the question names
    /// that row. **Whether another value is there is said only after the yes.**
    fn keep(
        &self,
        by: &Asker,
        entry: NewEntry,
        replaces: bool,
        what: &Use,
        asks: Option<&Row>,
    ) -> Result<Kept, Refusal>;

    /// See [`Request::Compare`]. [`Compared::of`] does the work, and this adds [`Compared::file_may_go`].
    fn compare(&self, entry: &NewEntry) -> Result<Compared, Refusal>;

    fn change(
        &self,
        by: &Asker,
        id: &Id,
        fields: Vec<(String, Option<Secret>)>,
        what: &Use,
    ) -> Result<(), Refusal>;

    fn delete(&self, by: &Asker, ids: &[Id]) -> Result<(), Refusal>;

    // ---- The desktop ----

    /// Shows a list on the desktop and waits for the click. `None` if it was closed, if there is no desktop, after
    /// [`crate::firefox::Place::patience`], and if another one takes its place. A list takes the place of a list, and a balloon that of a
    /// balloon. Whoever waited for the old one hears `None` right away.
    fn offer(&self, offer: Offer) -> Option<usize>;
    /// Somebody is at a field of this site, and nothing here fits. Whether something could come from elsewhere in the next seconds, such as a
    /// login that was made on the phone a moment ago. [`Event::Changed`] says when it is here.
    ///
    /// **After a yes, [`Status::one_password`] is `Looks` until the look is over,** also while that one still waits for its turn. So whoever
    /// has called [`Core::watch`] before this hears from [`Event::Status`] that nothing more comes.
    fn looks_elsewhere(&self, site: &str) -> bool {
        let _ = site;
        false
    }

    /// More rows for a list that is open, such as a login that has just come from the phone. Those that are there keep their place, also under
    /// the pointer, and [`Core::offer`] can give a number behind the old ones. Nothing happens if the list is closed. **Without any rows, it
    /// says that nothing more comes,** see [`crate::firefox::What::Looks`].
    fn add_rows(&self, offer: u64, more: Vec<crate::firefox::Choice>) {
        let _ = (offer, more);
    }
    /// Also one that hasn't opened yet: then it never does, and [`Core::offer`] gives `None` at once. A page can stop waiting at any moment.
    fn close(&self, offer: u64);

    /// Opens the window at this place. See [`crate::window`] for programs that aren't the service.
    fn open(&self, id: Option<Id>);
    /// The same, at the field for the password.
    fn open_to_unlock(&self);
    /// The add-on has started Doma's messenger, so it is in Firefox, wherever it came from.
    fn has_add_on(&self);
    /// And it came with the start of Firefox, so it does that next time, too. A service that doesn't keep that hears nothing of it.
    fn add_on_begins(&self) {}

    /// *Not for this site*, in the balloon after a sign-in.
    fn never_saves(&self, site: &str) -> bool;
    fn never_save(&self, site: &str);
    /// *Offer to save here again*, in the list for this site.
    fn save_again(&self, site: &str);
    /// Somebody has clicked something, and it couldn't be saved. The part on the desktop says so, see [`Event::NotSaved`].
    fn not_saved(&self, said: &str);

    /// What happens from now on. [`Feed::close`] ends it.
    fn watch(&self) -> Arc<Feed>;

    /// The part on the desktop has come, with the session bus and the files of oo7. It gets the lists. If it goes and no new one comes within
    /// 10 seconds, everything is locked: nobody would say any more that the screen is.
    fn desk(&self, files: Vec<OwnedFd>) -> Arc<Feed>;

    /// The program that can reach the app of 1Password has come. It takes the place of the one before.
    fn link(&self, link: crate::link::Link) {
        drop(link);
    }

    /// For the Secret Service: waits for the next desk, and gives the files that it has brought, the open session bus first. `None` once the
    /// service ends.
    fn next_bus(&self) -> Option<Vec<OwnedFd>>;

    /// What was in the files of oo7 that came with the desk. They are sealed and kept, and those that the password of the last sign-in opens
    /// are taken over. That takes up to a second for each new one, and nothing for one that is known.
    fn take_old(&self, files: Vec<OldFile>);

    /// Whether oo7 has files here that nothing has opened yet. **Then an app that finds nothing must not hear that there is nothing.**
    fn old_waits(&self) -> bool;

    /// What only the socket of the owner asks for. [`crate::may`] has said yes already.
    fn more(&self, by: &Asker, request: Request) -> Result<Reply, Refusal>;
}

/// Events on their way to one program.
#[derive(Default)]
pub struct Feed {
    inside: Mutex<(VecDeque<Event>, bool)>,
    rings: Condvar,
}

/// Of lists that wait for a desk.
const MOST: usize = 256;

impl Feed {
    /// `false` if nobody listens any more.
    pub fn send(&self, event: Event) -> bool {
        let mut inside = self.inside.lock().unwrap_or_else(PoisonError::into_inner);
        let (events, closed) = &mut *inside;
        if *closed {
            return false;
        }
        match event {
            // Only the newest one counts. **A window must never miss that everything was locked,** however busy it is.
            Event::Status(_) => {
                events.retain(|other| !matches!(other, Event::Status(_)));
                events.push_back(event);
            }
            // These say the same however often they come.
            Event::Changed | Event::Send | Event::Look | Event::Closing => {
                if !events.contains(&event) {
                    events.push_back(event);
                }
            }
            // A list that is too old for a desk that has stopped reading. Whoever waits for it hears that after its time.
            Event::Offer(_) | Event::Rows { .. } if events.len() >= MOST => {}
            event => events.push_back(event),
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

    /// Waits until nobody listens any more.
    pub fn wait_closed(&self) {
        let mut inside = self.inside.lock().unwrap_or_else(PoisonError::into_inner);
        while !inside.1 {
            inside = self
                .rings
                .wait(inside)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::State;

    #[test]
    fn a_busy_window_hears_that_it_is_locked() {
        let feed = Feed::default();
        let status = |state| {
            Event::Status(Status {
                state,
                ..Status::default()
            })
        };
        for _ in 0..400 {
            feed.send(status(State::Open));
            feed.send(Event::Changed);
        }
        feed.send(status(State::Locked));
        assert_eq!(feed.next(), Some(Event::Changed));
        assert_eq!(feed.next(), Some(status(State::Locked)));
        feed.close();
        assert_eq!(feed.next(), None);
        assert!(!feed.send(Event::Changed));
    }
}
