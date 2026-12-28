//! Picture Viewer: one picture and a row of buttons below it, as the Picture and Fax Viewer of Windows XP.
//!
//! [`folder`] knows which picture comes next, [`store`] has them read ahead of time, [`sight`] says which part of one shows and
//! draws it, [`canvas`] is the control for that, [`film`] is for pictures that move, and [`Viewer`] puts it together. What is in
//! a file is only ever looked at by another process: see `doma_pictures`.

mod app;
pub mod canvas;
pub mod film;
pub mod folder;
mod outside;
pub mod sight;
pub mod store;
mod view;

pub use app::{APP, MAIN, Msg, Viewer};

/// The places in a home folder that a test made.
#[doc(hidden)]
pub fn places(home: &std::path::Path) -> outside::Places {
    outside::Places {
        home: home.into(),
        data: home.join("data"),
        looks: home.join("explorer.json"),
        apps: doma_explorer::outside::apps::Apps::new(Vec::new(), vec![home.join("data")]),
        print: std::sync::Arc::new(|_| Ok(())),
    }
}
