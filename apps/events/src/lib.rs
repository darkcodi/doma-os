//! **Event Viewer**: what the system, Doma and apps have written into the journal, line by line, as in Windows 2000.
//!
//! | File | What it does |
//! | --- | --- |
//! | [`line`] | One line of the journal: how bad it is, which log it belongs to, and how text of any program becomes harmless |
//! | [`known`] | Lines that the kernel writes at every start and that mean nothing. The one place for them |
//! | [`journal`] | Asks `journalctl` for one page after the other |
//! | [`rows`] | What the list shows: the same line many times in a row is one row |
//! | [`help`] | The text for whoever helps, and what is left out of it |
//! | [`as_root`] | **As root** and **Protected files**: what the guard has written down |
//! | [`app`], [`view`] | What the windows know and do, and how they look |
//! | [`pretend`] | A made-up journal, which a virtual screen shows in place of the real one |

pub mod app;
pub mod as_root;
pub mod help;
pub mod journal;
pub mod known;
pub mod line;
pub mod pretend;
pub mod rows;
pub mod view;
