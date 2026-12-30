//! The print service of this computer, CUPS: which printers there are, what waits for them, and what is wrong.
//!
//! [`Cups`] asks it over its socket, in IPP ([`ipp`]). Each question is a connection of its own, because CUPS ends when nobody
//! is connected and nothing prints, and starts again with the next question. When something changes, it says so on the system
//! bus, and [`Changes`] listens there. So nothing asks again and again, and at rest nobody holds the service awake.
//!
//! What it says has names and titles from strangers in it. They are one short line without control characters by the time they
//! leave this crate. [`words`] has the sentences about them.
//!
//! [`window`] is how an app opens the print window.

mod cups;
pub mod drivers;
#[cfg(feature = "fake")]
pub mod fake;
mod follow;
mod here;
mod http;
pub mod ipp;
mod page;
pub mod queues;
pub mod window;
pub mod words;

pub use cups::{
    Act, Cups, Document, Found, Look, Order, Paper, Printer, Sides, Stage, State, Supply,
    address_of,
};
pub use follow::Changes;
pub use page::test_page;

/// Why the print service didn't do what it was asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trouble {
    /// There is no print service. Printing is off, or it doesn't start.
    Gone,
    /// It is there and says nothing.
    Late,
    /// It said something that isn't an answer.
    Unreadable,
    /// Only somebody who may change the system can do that.
    NotAllowed,
    /// The printer or the document isn't there any more.
    NotFound,
    /// The printer can't be reached, or there is none at this address.
    Unreachable,
    /// The printer can't print without a driver.
    NeedsDriver,
    /// Any other refusal.
    Refused,
}
