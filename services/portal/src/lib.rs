//! What third-party apps ask of a desktop, behind xdg-desktop-portal: choosing files, screenshots, sharing a screen, and
//! whether the desktop is light or dark.
//!
//! Apps never talk to this program. They ask xdg-desktop-portal, which knows who they are and passes their question on.
//!
//! ```text
//! app ──► xdg-desktop-portal ──► doma-portal ──► a window that asks the owner      (dialogs)
//!                                     │
//!                                     ├──► pictures from Doma's compositor         (screen)
//!                                     └──► a stream in PipeWire, which the app reads (cast)
//! ```
//!
//! | Module | Job |
//! | --- | --- |
//! | [`service`] | The interfaces on the session bus |
//! | [`dialogs`] | The windows, each in a process of its own |
//! | [`screen`] | What can be shared, and pictures of it |
//! | [`cast`] | Pictures as a stream |
//! | [`service::sharing`] | Tells the taskbar who sees something, and lets the owner end it |
//! | [`apps`] | What people call an app |
//! | [`rooms`] | Which isolated app is asking, and what the owner has allowed it |
//!
//! The bus starts it with the first question, and it ends half a minute after the last one.

pub mod apps;
pub mod cast;
pub mod clipboard;
pub mod dialogs;
pub mod rooms;
pub mod screen;
pub mod service;
