//! What stands between a room and the owner.

use crate::questions::{Request, Verdict};
use std::future::Future;
use std::pin::Pin;

pub type Asking = Pin<Box<dyn Future<Output = Verdict> + Send>>;

/// Whoever lets something through asks this first: the files, the internet and the programs of a room. `doma-room` has the real one,
/// which asks the service. Tests have one of their own.
pub trait Gate: Send + Sync + 'static {
    /// What the answers so far say. At once, and without a question. Also notes that it was used.
    fn look(&self, request: &Request) -> Verdict;

    /// Waits until the owner has decided. Never returns [`Verdict::Ask`]. The same request asked twice at once is one question.
    fn ask(&self, request: Request) -> Asking;

    /// [`Gate::look`], and [`Gate::ask`] if nobody has decided.
    fn may(&self, request: Request) -> Asking {
        match self.look(&request) {
            Verdict::Ask => self.ask(request),
            verdict => Box::pin(std::future::ready(verdict)),
        }
    }

    /// Whether something below this folder is more closed than the folder itself, as [`crate::App::has_closed_inside`] says it. `None`:
    /// this gate doesn't know it, and whoever wants to move the folder has to look at everything in it.
    fn closed_inside(&self, folder: &str) -> Option<bool> {
        let _ = folder;
        None
    }
}
