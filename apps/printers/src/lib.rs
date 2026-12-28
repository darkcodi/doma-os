//! **Printers**: a folder with an icon for each printer, as in Windows 2000.
//!
//! [`app`] has the state and what a click does. [`outside`] talks to the print service and to the profile. The windows are the
//! folder itself (`view`), **Add Printer** (`add`, with `driver` for a printer that needs one, which `bring` gets), what waits for a printer (`queue`), and its properties (`sheet`).

mod add;
pub mod app;
pub mod bring;
mod driver;
pub mod outside;
mod queue;
mod sheet;
mod view;
