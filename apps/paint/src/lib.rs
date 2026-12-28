//! Paint: marks what matters on a picture of the screen, and draws, as in Windows 2000.
//!
//! ```text
//! canvas   the paper on the screen: draws only what has changed, and says where the pointer goes
//!    │ Act
//!    ▼
//! sheet    one window: what a tool does with that ──▶ doc      the picture, what is selected, and all steps back
//!    ▲                                                 │
//!    │                                                 ▼
//! app      menus, files, the clipboard, drafts       image    pixels in tiles that copies share
//! ```
//!
//! [`stroke`], [`shapes`] and [`fill`] draw into an [`image`], with [`raster`] for everything that has smooth edges. None of them
//! knows of a window.

mod app;
pub mod canvas;
pub mod dialogs;
pub mod doc;
pub mod drafts;
pub mod files;
pub mod fill;
pub mod image;
pub mod outside;
pub mod raster;
pub mod shapes;
pub mod sheet;
pub mod stroke;
pub mod tools;
mod view;
pub mod writing;

pub use app::{APP, MAIN, MARK, Msg, Paint};
