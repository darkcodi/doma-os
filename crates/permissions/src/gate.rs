//! What stands between a room and the owner.

use crate::questions::{Request, Verdict};
use std::future::Future;
use std::pin::Pin;
use std::time::Instant;

pub type Asking = Pin<Box<dyn Future<Output = Verdict> + Send>>;

/// Whoever lets something through asks this first: the files, the internet and the programs of a room. `doma-room` has the real one,
/// which asks the service. Tests have one of their own.
pub trait Gate: Send + Sync + 'static {
    /// What the answers so far say. At once, and without a question. Also notes that it was used.
    fn look(&self, request: &Request) -> Verdict;

    /// [`Gate::look`] for something that nobody has asked for by its name, such as each line of a folder that is listed. It isn't noted: a no
    /// here is nothing that an app fails at.
    fn peek(&self, request: &Request) -> Verdict {
        self.look(request)
    }

    /// Waits until the owner has decided. Never returns [`Verdict::Ask`]. The same request asked twice at once is one question.
    fn ask(&self, request: Request) -> Asking;

    /// A late answer must never be saved. A gate that can't pass the deadline
    /// to whoever keeps answers must refuse instead of starting an ordinary ask.
    fn ask_until(&self, _request: Request, _deadline: Instant) -> Asking {
        Box::pin(std::future::ready(Verdict::No))
    }

    /// [`Gate::look`], and [`Gate::ask`] if nobody has decided.
    fn may(&self, request: Request) -> Asking {
        match self.look(&request) {
            Verdict::Ask => self.ask(request),
            verdict => Box::pin(std::future::ready(verdict)),
        }
    }

    /// Whether there is a line for exactly this file or folder, as [`crate::App::has_line`] says it.
    fn has_line(&self, path: &str) -> bool {
        let _ = path;
        false
    }

    /// Whether something below this folder is more closed than the folder itself, as [`crate::App::has_closed_inside`] says it. `None`:
    /// this gate doesn't know it, and whoever wants to move the folder has to look at everything in it.
    fn closed_inside(&self, folder: &str) -> Option<bool> {
        let _ = folder;
        None
    }
}
