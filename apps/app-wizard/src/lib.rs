//! **Install an App**: the wizard after a double-click on an AppImage, a `.deb` or a `.rpm`. It installs the app, updates one that is there,
//! and adds it to the profile if the same file is at an address on the internet.
//!
//! | File | What it does |
//! | --- | --- |
//! | [`app`] | What the wizard knows, and what a click does |
//! | [`view`] | Its pages, and the words on them |
//! | [`outside`] | The profile service, which does all the work, and the session, which opens the app |
//!
//! Title, version and the name of the file come from strangers. They go through `doma_ask::words` before they are shown.

pub mod app;
pub mod outside;
pub mod view;
